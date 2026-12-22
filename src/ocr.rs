use crate::config::ocr_models_dir;
use crate::wayland::capture::encode_png_opaque;
use pure_onnx_ocr::{OcrEngineBuilder, OcrResult};
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use tiny_skia::{Color, FilterQuality, Pixmap, PixmapPaint, Transform};

const HF_PPOCRV5_BASE: &str = "https://huggingface.co/ogkalu/ppocr-v5-onnx/resolve/main";
const DET_REMOTE_NAME: &str = "ch_PP-OCRv5_mobile_det.onnx";
const PACK_PRIORITY: &[&str] = &["eslav", "latin", "cjk", "korean"];
const MIN_ONNX_BYTES: u64 = 100 * 1024;
const MIN_DICT_BYTES: u64 = 100;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct PackSpec {
    name: &'static str,
    rec_remote: &'static str,
    dict_remote: &'static str,
}

const PACK_SPECS: &[PackSpec] = &[
    PackSpec {
        name: "eslav",
        rec_remote: "eslav_PP-OCRv5_rec_mobile_infer.onnx",
        dict_remote: "ppocrv5_eslav_dict.txt",
    },
    PackSpec {
        name: "latin",
        rec_remote: "latin_PP-OCRv5_rec_mobile_infer.onnx",
        dict_remote: "ppocrv5_latin_dict.txt",
    },
    PackSpec {
        name: "cjk",
        rec_remote: "ch_PP-OCRv5_rec_mobile_infer.onnx",
        dict_remote: "ppocrv5_dict.txt",
    },
    PackSpec {
        name: "korean",
        rec_remote: "korean_PP-OCRv5_rec_mobile_infer.onnx",
        dict_remote: "ppocrv5_korean_dict.txt",
    },
];

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[derive(Debug, Clone)]
struct OcrSegment {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
    text: String,
    confidence: f32,
}

impl OcrSegment {
    fn from_result(res: &OcrResult) -> Option<Self> {
        let text = res.text.trim().to_string();
        if text.is_empty() {
            return None;
        }
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        let mut any = false;
        for pt in res.bounding_box.exterior().points() {
            any = true;
            if pt.x() < min_x {
                min_x = pt.x();
            }
            if pt.y() < min_y {
                min_y = pt.y();
            }
            if pt.x() > max_x {
                max_x = pt.x();
            }
            if pt.y() > max_y {
                max_y = pt.y();
            }
        }
        if !any || max_x <= min_x || max_y <= min_y {
            return None;
        }
        Some(Self {
            min_x,
            min_y,
            max_x,
            max_y,
            text,
            confidence: res.confidence,
        })
    }

    fn cy(&self) -> f64 {
        (self.min_y + self.max_y) * 0.5
    }

    fn height(&self) -> f64 {
        (self.max_y - self.min_y).max(1.0)
    }

    fn iou(&self, other: &Self) -> f64 {
        let ix0 = self.min_x.max(other.min_x);
        let iy0 = self.min_y.max(other.min_y);
        let ix1 = self.max_x.min(other.max_x);
        let iy1 = self.max_y.min(other.max_y);
        let iw = (ix1 - ix0).max(0.0);
        let ih = (iy1 - iy0).max(0.0);
        let inter = iw * ih;
        if inter <= 0.0 {
            return 0.0;
        }
        let area_a = (self.max_x - self.min_x).max(0.0) * (self.max_y - self.min_y).max(0.0);
        let area_b = (other.max_x - other.min_x).max(0.0) * (other.max_y - other.min_y).max(0.0);
        let union = area_a + area_b - inter;
        if union <= 0.0 {
            0.0
        } else {
            inter / union
        }
    }
}

fn find_pack_spec(name: &str) -> Option<&'static PackSpec> {
    PACK_SPECS.iter().find(|p| p.name == name)
}

fn file_meets_min(path: &Path, min_bytes: u64) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && m.len() >= min_bytes)
        .unwrap_or(false)
}

fn download_file(url: &str, dest: &Path, min_bytes: u64) -> Result<(), String> {
    if file_meets_min(dest, min_bytes) {
        println!("OCR model already present: {}", dest.display());
        return Ok(());
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    let tmp = dest.with_extension("part");
    println!("Downloading {url} -> {}", dest.display());
    let status = Command::new("curl")
        .args(["-fL", "--retry", "3", "-o"])
        .arg(&tmp)
        .arg(url)
        .status()
        .map_err(|e| format!("failed to run curl: {e}"))?;
    if !status.success() {
        let _ = fs::remove_file(&tmp);
        return Err(format!("curl failed downloading {url} (status {status})"));
    }
    if !file_meets_min(&tmp, min_bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("downloaded file too small: {url}"));
    }
    fs::rename(&tmp, dest).map_err(|e| format!("failed to finalize {}: {e}", dest.display()))?;
    Ok(())
}

pub fn install_ocr_models(packs: &[String]) -> Result<(), String> {
    let mut resolved: Vec<&str> = Vec::new();
    for item in packs {
        for part in item.split([',', '+']) {
            let key = part.trim().to_ascii_lowercase();
            match key.as_str() {
                "" | "default" => {
                    for p in ["eslav", "latin", "cjk"] {
                        if !resolved.contains(&p) {
                            resolved.push(p);
                        }
                    }
                }
                "all" => {
                    for p in PACK_PRIORITY {
                        if !resolved.contains(p) {
                            resolved.push(p);
                        }
                    }
                }
                "eslav" | "rus" | "ru" | "uk" | "be" | "bg" | "cyrillic" => {
                    if !resolved.contains(&"eslav") {
                        resolved.push("eslav");
                    }
                }
                "latin" | "en" | "eng" | "de" | "fr" | "es" | "it" | "pl" | "tr" => {
                    if !resolved.contains(&"latin") {
                        resolved.push("latin");
                    }
                }
                "cjk" | "zh" | "ja" | "jpn" | "chi" | "ch" => {
                    if !resolved.contains(&"cjk") {
                        resolved.push("cjk");
                    }
                }
                "korean" | "ko" | "kor" => {
                    if !resolved.contains(&"korean") {
                        resolved.push("korean");
                    }
                }
                other => {
                    return Err(format!(
                        "unknown OCR pack '{other}' (expected: default, all, eslav, latin, cjk, korean)"
                    ));
                }
            }
        }
    }
    if resolved.is_empty() {
        resolved.extend_from_slice(&["eslav", "latin", "cjk"]);
    }

    let base = ocr_models_dir();
    fs::create_dir_all(&base)
        .map_err(|e| format!("failed to create OCR dir {}: {e}", base.display()))?;

    let det_url = format!("{HF_PPOCRV5_BASE}/{DET_REMOTE_NAME}");
    let det_dest = base.join("det.onnx");
    download_file(&det_url, &det_dest, MIN_ONNX_BYTES)?;

    for name in resolved {
        let Some(spec) = find_pack_spec(name) else {
            continue;
        };
        let pack_dir = base.join(spec.name);
        download_file(
            &format!("{HF_PPOCRV5_BASE}/{}", spec.rec_remote),
            &pack_dir.join("rec.onnx"),
            MIN_ONNX_BYTES,
        )?;
        download_file(
            &format!("{HF_PPOCRV5_BASE}/{}", spec.dict_remote),
            &pack_dir.join("dict.txt"),
            MIN_DICT_BYTES,
        )?;
    }
    println!("PP-OCRv5 models ready in {}", base.display());
    Ok(())
}

fn installed_packs(models_dir: &Path) -> Vec<String> {
    if !file_meets_min(&models_dir.join("det.onnx"), MIN_ONNX_BYTES) {
        return Vec::new();
    }
    PACK_PRIORITY
        .iter()
        .filter(|name| {
            let dir = models_dir.join(name);
            file_meets_min(&dir.join("rec.onnx"), MIN_ONNX_BYTES)
                && file_meets_min(&dir.join("dict.txt"), MIN_DICT_BYTES)
        })
        .map(|s| (*s).to_string())
        .collect()
}

fn select_candidate_packs(preferred_langs: &str, available: &[String]) -> Vec<String> {
    let trimmed = preferred_langs.trim().to_ascii_lowercase();
    if trimmed.is_empty() || trimmed == "auto" {
        return available.to_vec();
    }
    let mut picked: Vec<String> = Vec::new();
    for tok in trimmed.split(['+', ',']) {
        let mapped = match tok.trim() {
            "eslav" | "rus" | "ru" | "uk" | "be" | "bg" | "cyrillic" => Some("eslav"),
            "latin" | "en" | "eng" | "de" | "fr" | "es" | "it" | "pl" | "tr" => Some("latin"),
            "cjk" | "zh" | "ja" | "jpn" | "chi" | "ch" => Some("cjk"),
            "korean" | "ko" | "kor" => Some("korean"),
            _ => None,
        };
        if let Some(pack) = mapped {
            if available.iter().any(|a| a == pack) && !picked.iter().any(|p| p == pack) {
                picked.push(pack.to_string());
            }
        }
    }
    if picked.is_empty() {
        available.to_vec()
    } else {
        picked
    }
}

fn decode_png_to_pixmap(bytes: &[u8]) -> Result<Pixmap, String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| format!("failed to decode PNG header: {e}"))?;
    let mut buf = vec![
        0u8;
        reader
            .output_buffer_size()
            .ok_or("invalid PNG buffer size")?
    ];
    let info = reader
        .next_frame(&mut buf)
        .map_err(|e| format!("failed to decode PNG frame: {e}"))?;
    let data = &buf[..info.buffer_size()];
    let mut pm =
        Pixmap::new(info.width, info.height).ok_or("failed to allocate pixmap for OCR image")?;
    let px_count = (info.width * info.height) as usize;
    let out = pm.data_mut();
    match info.color_type {
        png::ColorType::Rgba => {
            for i in 0..px_count {
                let s = i * 4;
                out[s] = data[s];
                out[s + 1] = data[s + 1];
                out[s + 2] = data[s + 2];
                out[s + 3] = 255;
            }
        }
        png::ColorType::Rgb => {
            for i in 0..px_count {
                let s = i * 3;
                let d = i * 4;
                out[d] = data[s];
                out[d + 1] = data[s + 1];
                out[d + 2] = data[s + 2];
                out[d + 3] = 255;
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for i in 0..px_count {
                let g = data[i * 2];
                let d = i * 4;
                out[d] = g;
                out[d + 1] = g;
                out[d + 2] = g;
                out[d + 3] = 255;
            }
        }
        png::ColorType::Grayscale => {
            for (i, &g) in data.iter().enumerate().take(px_count) {
                let d = i * 4;
                out[d] = g;
                out[d + 1] = g;
                out[d + 2] = g;
                out[d + 3] = 255;
            }
        }
        other => return Err(format!("unsupported PNG color type for OCR: {other:?}")),
    }
    Ok(pm)
}

fn sample_corner_color(pm: &Pixmap) -> Color {
    let w = pm.width() as usize;
    let h = pm.height() as usize;
    if w == 0 || h == 0 {
        return Color::WHITE;
    }
    let data = pm.data();
    let corners = [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)];
    let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
    for (x, y) in corners {
        let i = (y * w + x) * 4;
        r += data[i] as u32;
        g += data[i + 1] as u32;
        b += data[i + 2] as u32;
    }
    Color::from_rgba8((r / 4) as u8, (g / 4) as u8, (b / 4) as u8, 255)
}

/// For small cropped regions, upscale 2x bilinearly and add a 16px border matching the corners.
/// PP-OCRv5 handles dark and light themes natively, so no color inversion is applied.
fn prepare_neural_input_bytes(raw_png_bytes: &[u8]) -> Result<Vec<u8>, String> {
    let pm = decode_png_to_pixmap(raw_png_bytes)?;
    if pm.width() >= 420 && pm.height() >= 120 {
        return Ok(raw_png_bytes.to_vec());
    }
    let upscale = 2u32;
    let pad = 16u32;
    let out_w = (pm.width() * upscale + pad * 2).max(1);
    let out_h = (pm.height() * upscale + pad * 2).max(1);
    let Some(mut out) = Pixmap::new(out_w, out_h) else {
        return Ok(raw_png_bytes.to_vec());
    };
    out.fill(sample_corner_color(&pm));
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    out.draw_pixmap(
        0,
        0,
        pm.as_ref(),
        &paint,
        Transform::from_scale(upscale as f32, upscale as f32)
            .post_translate(pad as f32, pad as f32),
        None,
    );
    encode_png_opaque(&out)
}

fn run_single_neural_pack(
    models_dir: &Path,
    pack: &str,
    image_bytes: &[u8],
) -> Result<Vec<OcrSegment>, String> {
    let det_path = models_dir.join("det.onnx");
    let rec_path = models_dir.join(pack).join("rec.onnx");
    let dict_path = models_dir.join(pack).join("dict.txt");

    let engine = OcrEngineBuilder::new()
        .det_model_path(&det_path)
        .rec_model_path(&rec_path)
        .dictionary_path(&dict_path)
        .det_limit_side_len(1280)
        .det_unclip_ratio(1.6)
        .det_box_threshold(0.5)
        .rec_batch_size(1)
        .rec_use_space_char(true)
        .build()
        .map_err(|e| format!("failed to init PP-OCRv5 ({pack}): {e}"))?;

    let results = engine
        .run_from_bytes(image_bytes)
        .map_err(|e| format!("PP-OCRv5 ({pack}) inference failed: {e}"))?;

    Ok(results.iter().filter_map(OcrSegment::from_result).collect())
}

fn needs_secondary_packs(segments: &[OcrSegment]) -> bool {
    let valid: Vec<&OcrSegment> = segments.iter().filter(|s| s.confidence >= 0.40).collect();
    if valid.is_empty() {
        return true;
    }
    let mean_conf: f32 = valid.iter().map(|s| s.confidence).sum::<f32>() / valid.len() as f32;
    let low_count = valid.iter().filter(|s| s.confidence < 0.78).count();
    let low_ratio = low_count as f32 / valid.len() as f32;
    mean_conf < 0.86 || low_ratio > 0.20
}

fn merge_segments(primary: &mut Vec<OcrSegment>, secondary: Vec<OcrSegment>) {
    for sec in secondary {
        if sec.confidence < 0.45 {
            continue;
        }
        let mut best_match: Option<(usize, f64)> = None;
        for (idx, prim) in primary.iter().enumerate() {
            let iou = prim.iou(&sec);
            if iou >= 0.45 && best_match.map(|(_, b)| iou > b).unwrap_or(true) {
                best_match = Some((idx, iou));
            }
        }
        if let Some((idx, _)) = best_match {
            if sec.confidence > primary[idx].confidence + 0.06 {
                primary[idx].text = sec.text;
                primary[idx].confidence = sec.confidence;
            }
        } else if sec.confidence >= 0.80 {
            primary.push(sec);
        }
    }
}

fn format_segments_reading_order(segments: &[OcrSegment]) -> String {
    let mut filtered: Vec<&OcrSegment> = segments
        .iter()
        .filter(|s| !s.text.trim().is_empty() && s.confidence >= 0.45)
        .collect();
    if filtered.is_empty() {
        return String::new();
    }
    filtered.sort_by(|a, b| a.cy().total_cmp(&b.cy()));

    let mut lines: Vec<(f64, f64, f64, Vec<&OcrSegment>)> = Vec::new();
    for seg in filtered {
        let seg_cy = seg.cy();
        let seg_h = seg.height();
        if let Some(line) = lines
            .iter_mut()
            .find(|(line_cy, line_h, _, _)| (seg_cy - *line_cy).abs() <= 0.55 * seg_h.min(*line_h))
        {
            let count = line.3.len() as f64;
            line.0 = (line.0 * count + seg_cy) / (count + 1.0);
            line.1 = (line.1 * count + seg_h) / (count + 1.0);
            if seg.min_y < line.2 {
                line.2 = seg.min_y;
            }
            line.3.push(seg);
        } else {
            lines.push((seg_cy, seg_h, seg.min_y, vec![seg]));
        }
    }

    lines.sort_by(|a, b| a.2.total_cmp(&b.2));

    let mut out_lines: Vec<String> = Vec::with_capacity(lines.len());
    for (_, _, _, mut segs) in lines {
        segs.sort_by(|a, b| a.min_x.total_cmp(&b.min_x));
        let joined = segs
            .iter()
            .flat_map(|s| s.text.split_whitespace())
            .collect::<Vec<_>>()
            .join(" ");
        if !joined.is_empty() {
            out_lines.push(joined);
        }
    }
    out_lines.join("\n")
}

#[allow(dead_code)]
pub fn format_ocr_results(results: &[OcrResult]) -> String {
    let segs: Vec<OcrSegment> = results.iter().filter_map(OcrSegment::from_result).collect();
    format_segments_reading_order(&segs)
}

fn run_neural_ocr(
    models_dir: &Path,
    available: &[String],
    raw_png_bytes: &[u8],
    preferred_langs: &str,
) -> Result<String, String> {
    let candidates = select_candidate_packs(preferred_langs, available);
    let Some(first_pack) = candidates.first() else {
        return Err("no PP-OCRv5 language packs installed".to_string());
    };
    let input_bytes = prepare_neural_input_bytes(raw_png_bytes)?;
    let mut merged = run_single_neural_pack(models_dir, first_pack, &input_bytes)?;
    if candidates.len() > 1 && needs_secondary_packs(&merged) {
        for pack in &candidates[1..] {
            if let Ok(sec) = run_single_neural_pack(models_dir, pack, &input_bytes) {
                merge_segments(&mut merged, sec);
            }
        }
    }
    Ok(format_segments_reading_order(&merged))
}

pub fn run_ocr_file(png_path: &Path, preferred_langs: &str) -> Result<String, String> {
    let raw_bytes =
        fs::read(png_path).map_err(|e| format!("failed to read {}: {e}", png_path.display()))?;
    let models_dir = ocr_models_dir();
    let available = installed_packs(&models_dir);
    if !available.is_empty() {
        return run_neural_ocr(&models_dir, &available, &raw_bytes, preferred_langs);
    }
    let pm = decode_png_to_pixmap(&raw_bytes)?;
    run_tesseract_ocr(&pm, preferred_langs)
}

pub fn run_ocr(pixmap: &Pixmap, preferred_langs: &str) -> Result<String, String> {
    let png_bytes = encode_png_opaque(pixmap)?;
    let base_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = base_dir.join(format!("strawhat-ocr-{}-{seq}.png", std::process::id()));
    fs::write(&tmp_path, &png_bytes)
        .map_err(|e| format!("failed to write temp OCR PNG {}: {e}", tmp_path.display()))?;
    let _guard = TempFileGuard(tmp_path.clone());

    let exe = std::env::current_exe()
        .map_err(|e| format!("failed to locate strawhat binary for OCR worker: {e}"))?;
    let output = Command::new(exe)
        .arg("ocr-worker")
        .arg(&tmp_path)
        .arg(preferred_langs)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("failed to spawn ocr-worker: {e}"))?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ocr-worker failed: {}", err.trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

// ---------- Tesseract fallback (used only if PP-OCRv5 models are not installed) ----------

pub fn preprocess_for_ocr(src: &Pixmap) -> Pixmap {
    let data = src.data();
    let px_count = (src.width() * src.height()).max(1) as f64;
    let mut luma_sum = 0.0f64;
    for px in data.as_chunks::<4>().0 {
        luma_sum += 0.299 * px[0] as f64 + 0.587 * px[1] as f64 + 0.114 * px[2] as f64;
    }
    let invert = (luma_sum / px_count) < 128.0;

    let mut norm = src.clone();
    if invert {
        for px in norm.data_mut().as_chunks_mut::<4>().0 {
            px[0] = 255 - px[0];
            px[1] = 255 - px[1];
            px[2] = 255 - px[2];
            px[3] = 255;
        }
    }

    let upscale = if norm.width() < 1000 || norm.height() < 300 {
        2u32
    } else {
        1u32
    };
    let scaled_w = (norm.width() * upscale).max(1);
    let scaled_h = (norm.height() * upscale).max(1);
    let pad = 16u32;

    let Some(mut out) = Pixmap::new(scaled_w + pad * 2, scaled_h + pad * 2) else {
        return norm;
    };
    out.fill(Color::WHITE);
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    out.draw_pixmap(
        0,
        0,
        norm.as_ref(),
        &paint,
        Transform::from_scale(upscale as f32, upscale as f32)
            .post_translate(pad as f32, pad as f32),
        None,
    );
    out
}

pub fn pick_tesseract_langs(preferred: &str) -> Result<String, String> {
    let out = Command::new("tesseract")
        .arg("--list-langs")
        .output()
        .map_err(|_| {
            crate::i18n::tr(
                "ни PP-OCRv5 модели, ни tesseract не найдены. Запустите: strawhat ocr-install default",
                "neither PP-OCRv5 models nor tesseract were found. Run: strawhat ocr-install default",
            )
            .to_string()
        })?;
    let listing = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let available: Vec<&str> = listing
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("List of available"))
        .collect();

    let trimmed = preferred.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        let mut chosen: Vec<&str> = Vec::new();
        for pri in ["rus", "eng"] {
            if available.contains(&pri) {
                chosen.push(pri);
            }
        }
        for lang in &available {
            if *lang != "osd" && *lang != "equ" && !chosen.contains(lang) {
                chosen.push(lang);
            }
        }
        if !chosen.is_empty() {
            return Ok(chosen.join("+"));
        }
    } else {
        let matched: Vec<&str> = trimmed
            .split(['+', ','])
            .map(str::trim)
            .filter(|req| !req.is_empty() && available.contains(req))
            .collect();
        if !matched.is_empty() {
            return Ok(matched.join("+"));
        }
    }
    if available.contains(&"rus") && available.contains(&"eng") {
        return Ok("rus+eng".to_string());
    }
    if available.contains(&"rus") {
        return Ok("rus".to_string());
    }
    if available.contains(&"eng") {
        return Ok("eng".to_string());
    }
    available
        .first()
        .map(|s| (*s).to_string())
        .ok_or_else(|| {
            crate::i18n::tr(
                "у tesseract не установлены языковые пакеты (или запустите `strawhat ocr-install default`)",
                "tesseract has no language packs installed (or run `strawhat ocr-install default`)",
            )
            .to_string()
        })
}

fn run_tesseract_ocr(pixmap: &Pixmap, preferred_langs: &str) -> Result<String, String> {
    let langs = pick_tesseract_langs(preferred_langs)?;
    let prep = preprocess_for_ocr(pixmap);
    let png_bytes = encode_png_opaque(&prep)?;

    let mut child = Command::new("tesseract")
        .args(["stdin", "stdout", "-l", &langs, "--psm", "6"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to launch tesseract: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(&png_bytes)
            .map_err(|e| format!("failed writing PNG to tesseract: {e}"))?;
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("tesseract wait failed: {e}"))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("tesseract failed ({langs}): {}", err.trim()));
    }

    let raw = String::from_utf8_lossy(&output.stdout);
    let cleaned = raw
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string();
    Ok(cleaned)
}

pub fn notify_ocr(text: &str) {
    let summary = if text.is_empty() {
        crate::i18n::tr("Текст не найден", "No text found")
    } else {
        crate::i18n::tr("Текст скопирован (OCR)", "Text copied (OCR)")
    };
    let preview: String = if text.is_empty() {
        crate::i18n::tr(
            "В выделенной области не удалось распознать текст",
            "Could not recognize any text in the selected region",
        )
        .to_string()
    } else {
        let one_line = text.replace('\n', " ");
        let mut s: String = one_line.chars().take(110).collect();
        if one_line.chars().count() > 110 {
            s.push('…');
        }
        s
    };
    let _ = Command::new("notify-send")
        .args(["-a", "Strawhat", "-i", "edit-copy", summary, &preview])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_seg(text: &str, confidence: f32, x0: f64, y0: f64, x1: f64, y1: f64) -> OcrSegment {
        OcrSegment {
            min_x: x0,
            min_y: y0,
            max_x: x1,
            max_y: y1,
            text: text.to_string(),
            confidence,
        }
    }

    #[test]
    fn preprocess_inverts_dark_mode_upscales_and_pads() {
        let mut src = Pixmap::new(100, 40).unwrap();
        src.fill(Color::from_rgba8(20, 20, 24, 255));
        let out = preprocess_for_ocr(&src);
        assert_eq!(out.width(), 232);
        assert_eq!(out.height(), 112);
        assert_eq!(&out.data()[0..4], &[255, 255, 255, 255]);
        let ci =
            ((out.height() as usize / 2) * out.width() as usize + out.width() as usize / 2) * 4;
        assert!(out.data()[ci] > 200);
    }

    #[test]
    fn format_ocr_results_groups_lines_and_filters_noise() {
        let segments = vec![
            make_seg("CachyOS!", 0.99, 120.0, 12.0, 220.0, 32.0),
            make_seg("Добро пожаловать в", 0.97, 10.0, 10.0, 115.0, 30.0),
            make_seg("garbage", 0.22, 10.0, 40.0, 80.0, 60.0),
            make_seg("мир", 0.96, 80.0, 52.0, 120.0, 72.0),
            make_seg("Привет", 0.98, 10.0, 50.0, 70.0, 70.0),
        ];
        assert_eq!(
            format_segments_reading_order(&segments),
            "Добро пожаловать в CachyOS!\nПривет мир"
        );
    }

    #[test]
    fn merge_segments_prefers_higher_confidence_and_keeps_unique_high_conf() {
        let mut primary = vec![OcrSegment {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 100.0,
            max_y: 20.0,
            text: "G??ten".to_string(),
            confidence: 0.65,
        }];
        let secondary = vec![
            OcrSegment {
                min_x: 2.0,
                min_y: 0.0,
                max_x: 98.0,
                max_y: 20.0,
                text: "Grüße".to_string(),
                confidence: 0.96,
            },
            OcrSegment {
                min_x: 0.0,
                min_y: 50.0,
                max_x: 80.0,
                max_y: 70.0,
                text: "日本語".to_string(),
                confidence: 0.94,
            },
        ];
        merge_segments(&mut primary, secondary);
        assert_eq!(primary.len(), 2);
        assert_eq!(format_segments_reading_order(&primary), "Grüße\n日本語");
    }
}
