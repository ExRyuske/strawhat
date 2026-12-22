use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};
use tiny_skia::Pixmap;
use wayland_client::protocol::{wl_output, wl_shm};

pub fn pick_preferred_shm_format(formats: &[wl_shm::Format]) -> Option<wl_shm::Format> {
    [
        wl_shm::Format::Xrgb8888,
        wl_shm::Format::Argb8888,
        wl_shm::Format::Xbgr8888,
        wl_shm::Format::Abgr8888,
    ]
    .into_iter()
    .find(|pref| formats.contains(pref))
}

pub fn convert_shm_to_pixmap(
    data: &[u8],
    src_w: u32,
    src_h: u32,
    stride: u32,
    format: wl_shm::Format,
    transform: wl_output::Transform,
) -> Option<Pixmap> {
    if src_w == 0 || src_h == 0 {
        return None;
    }
    let min_len = (stride as usize).checked_mul(src_h as usize)?;
    if data.len() < min_len {
        return None;
    }

    let swap_wh = matches!(
        transform,
        wl_output::Transform::_90
            | wl_output::Transform::_270
            | wl_output::Transform::Flipped90
            | wl_output::Transform::Flipped270
    );
    let (dst_w, dst_h) = if swap_wh {
        (src_h, src_w)
    } else {
        (src_w, src_h)
    };

    let mut pixmap = Pixmap::new(dst_w, dst_h)?;
    let out = pixmap.data_mut();
    let stride_u = stride as usize;
    let sw = src_w as usize;
    let sh = src_h as usize;
    let dw = dst_w as usize;

    for sy in 0..sh {
        let row = &data[sy * stride_u..sy * stride_u + sw * 4];
        for sx in 0..sw {
            let p = &row[sx * 4..sx * 4 + 4];
            let (r, g, b, a) = match format {
                wl_shm::Format::Argb8888 => (p[2], p[1], p[0], p[3]),
                wl_shm::Format::Xrgb8888 => (p[2], p[1], p[0], 255),
                wl_shm::Format::Abgr8888 => (p[0], p[1], p[2], p[3]),
                wl_shm::Format::Xbgr8888 => (p[0], p[1], p[2], 255),
                _ => return None,
            };
            // Ensure premultiplied invariant for tiny-skia
            let (pr, pg, pb) = if a == 255 {
                (r, g, b)
            } else {
                (r.min(a), g.min(a), b.min(a))
            };
            let (dx, dy) = map_transform(sx, sy, sw, sh, transform);
            let di = (dy * dw + dx) * 4;
            out[di] = pr;
            out[di + 1] = pg;
            out[di + 2] = pb;
            out[di + 3] = a;
        }
    }
    Some(pixmap)
}

fn map_transform(
    x: usize,
    y: usize,
    w: usize,
    h: usize,
    t: wl_output::Transform,
) -> (usize, usize) {
    match t {
        wl_output::Transform::_90 => (h - 1 - y, x),
        wl_output::Transform::_180 => (w - 1 - x, h - 1 - y),
        wl_output::Transform::_270 => (y, w - 1 - x),
        wl_output::Transform::Flipped => (w - 1 - x, y),
        wl_output::Transform::Flipped90 => (y, x),
        wl_output::Transform::Flipped180 => (x, h - 1 - y),
        wl_output::Transform::Flipped270 => (h - 1 - y, w - 1 - x),
        _ => (x, y),
    }
}

pub fn crop_pixmap(src: &Pixmap, x: i32, y: i32, w: u32, h: u32) -> Option<Pixmap> {
    let sw = src.width() as i32;
    let sh = src.height() as i32;
    let x0 = x.clamp(0, sw);
    let y0 = y.clamp(0, sh);
    let x1 = (x + w as i32).clamp(0, sw);
    let y1 = (y + h as i32).clamp(0, sh);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let cw = (x1 - x0) as u32;
    let ch = (y1 - y0) as u32;
    let mut dst = Pixmap::new(cw, ch)?;
    let sdata = src.data();
    let ddata = dst.data_mut();
    let src_stride = src.width() as usize * 4;
    let row_bytes = cw as usize * 4;
    for row in 0..ch as usize {
        let s_off = (y0 as usize + row) * src_stride + x0 as usize * 4;
        let d_off = row * row_bytes;
        ddata[d_off..d_off + row_bytes].copy_from_slice(&sdata[s_off..s_off + row_bytes]);
    }
    Some(dst)
}

pub fn encode_png_opaque(pixmap: &Pixmap) -> Result<Vec<u8>, String> {
    let w = pixmap.width();
    let h = pixmap.height();
    let src = pixmap.data();
    let mut rgb = Vec::with_capacity((w as usize) * (h as usize) * 3);
    for px in src.as_chunks::<4>().0 {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(Cursor::new(&mut out), w, h);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| format!("png header error: {e}"))?;
        writer
            .write_image_data(&rgb)
            .map_err(|e| format!("png write error: {e}"))?;
    }
    Ok(out)
}

pub fn save_screenshot_file(dir: &Path, png_bytes: &[u8]) -> Result<PathBuf, String> {
    fs::create_dir_all(dir)
        .map_err(|e| format!("failed to create screenshot dir {}: {e}", dir.display()))?;
    let stamp = local_timestamp();
    let mut path = dir.join(format!("screenshot_{stamp}.png"));
    let mut seq = 1u32;
    while path.exists() {
        path = dir.join(format!("screenshot_{stamp}_{seq}.png"));
        seq += 1;
    }
    fs::write(&path, png_bytes)
        .map_err(|e| format!("failed to save screenshot {}: {e}", path.display()))?;
    Ok(path)
}

pub fn notify_screenshot(path: &Path) {
    let fname = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.display().to_string());
    let _ = Command::new("notify-send")
        .args([
            "-a",
            "Strawhat",
            "-i",
            "camera-photo",
            crate::i18n::tr("Скриншот сохранён", "Screenshot saved"),
            &format!(
                "{fname}\n{}",
                crate::i18n::tr("Скопировано в буфер обмена", "Copied to clipboard")
            ),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

fn local_timestamp() -> String {
    if let Ok(out) = Command::new("date").arg("+%Y-%m-%d_%H-%M-%S").output() {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                return s;
            }
        }
    }
    // Pure-Rust UTC fallback (Howard Hinnant civil_from_days)
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86400) as i64;
    let tod = secs % 86400;
    let h = tod / 3600;
    let m = (tod % 3600) / 60;
    let s = tod % 60;
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let yr = y + if mo <= 2 { 1 } else { 0 };
    format!("{yr:04}-{mo:02}-{d:02}_{h:02}-{m:02}-{s:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_xrgb8888_and_encodes_png() {
        // 2x1 XRGB8888 (LE bytes: B, G, R, X)
        let data = [
            0u8, 0, 255, 0, // red
            255, 0, 0, 0, // blue
        ];
        let pm = convert_shm_to_pixmap(
            &data,
            2,
            1,
            8,
            wl_shm::Format::Xrgb8888,
            wl_output::Transform::Normal,
        )
        .unwrap();
        assert_eq!(pm.data()[0..4], [255, 0, 0, 255]);
        assert_eq!(pm.data()[4..8], [0, 0, 255, 255]);

        let cropped = crop_pixmap(&pm, 1, 0, 1, 1).unwrap();
        assert_eq!(cropped.width(), 1);
        assert_eq!(cropped.data()[0..4], [0, 0, 255, 255]);

        let png = encode_png_opaque(&cropped).unwrap();
        assert_eq!(&png[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
    }

    #[test]
    fn converts_xbgr8888_and_argb8888() {
        let xbgr = [255u8, 128, 0, 0]; // R=255, G=128, B=0
        let pm = convert_shm_to_pixmap(
            &xbgr,
            1,
            1,
            4,
            wl_shm::Format::Xbgr8888,
            wl_output::Transform::Normal,
        )
        .unwrap();
        assert_eq!(pm.data()[0..4], [255, 128, 0, 255]);

        let argb = [10u8, 20, 30, 128]; // B=10, G=20, R=30, A=128
        let pm2 = convert_shm_to_pixmap(
            &argb,
            1,
            1,
            4,
            wl_shm::Format::Argb8888,
            wl_output::Transform::Normal,
        )
        .unwrap();
        assert_eq!(pm2.data()[0..4], [30, 20, 10, 128]);
    }
}
