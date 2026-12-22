use crate::config::home_dir;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

pub struct IconCache {
    cache: HashMap<(String, u32), Option<Pixmap>>,
    path_cache: HashMap<(String, bool), Option<PathBuf>>,
    search_roots: Vec<PathBuf>,
}

impl IconCache {
    pub fn new() -> Self {
        Self {
            cache: HashMap::new(),
            path_cache: HashMap::new(),
            search_roots: build_icon_roots(),
        }
    }

    pub fn get(&mut self, icon_name: &str, size: u32) -> Option<&Pixmap> {
        let key = (icon_name.to_string(), size);
        if !self.cache.contains_key(&key) {
            let path_key = (icon_name.to_string(), size >= 48);
            let path = if let Some(cached) = self.path_cache.get(&path_key) {
                cached.clone()
            } else {
                let resolved = self.resolve_path(icon_name, size);
                self.path_cache.insert(path_key, resolved.clone());
                resolved
            };
            let loaded = path.and_then(|p| load_icon_pixmap(&p, size));
            self.cache.insert(key.clone(), loaded);
        }
        self.cache.get(&key).and_then(Option::as_ref)
    }

    fn resolve_path(&self, icon: &str, target_size: u32) -> Option<PathBuf> {
        let direct = Path::new(icon);
        if direct.is_absolute() && direct.is_file() {
            return Some(direct.to_path_buf());
        }
        let stem = icon
            .strip_suffix(".png")
            .or_else(|| icon.strip_suffix(".svg"))
            .unwrap_or(icon);

        let preferred_sizes: &[&str] = if target_size >= 48 {
            &[
                "scalable", "128x128", "64x64", "96x96", "48x48", "256x256", "32x32", "512x512",
            ]
        } else {
            &["scalable", "48x48", "32x32", "64x64", "24x24", "128x128"]
        };
        let categories = [
            "apps",
            "devices",
            "categories",
            "mimetypes",
            "places",
            "actions",
            "status",
        ];

        // Check icon theme hierarchies
        for root in &self.search_roots {
            if !root.is_dir() {
                continue;
            }
            // Flat pixmaps check
            if root.ends_with("pixmaps") {
                for ext in ["svg", "png"] {
                    let cand = root.join(format!("{stem}.{ext}"));
                    if cand.is_file() {
                        return Some(cand);
                    }
                }
                continue;
            }
            for sz in preferred_sizes {
                for cat in categories {
                    for ext in ["svg", "png"] {
                        let cand = root.join(sz).join(cat).join(format!("{stem}.{ext}"));
                        if cand.is_file() {
                            return Some(cand);
                        }
                        // Papirus/Adwaita sometimes have apps/64/... layout
                        let cand_alt = root.join(cat).join(sz).join(format!("{stem}.{ext}"));
                        if cand_alt.is_file() {
                            return Some(cand_alt);
                        }
                    }
                }
            }
            // Numeric folders like 64x64@2x or 48
            if let Ok(entries) = fs::read_dir(root) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if !p.is_dir() {
                        continue;
                    }
                    let name = entry.file_name().to_string_lossy().to_string();
                    if name == "scalable"
                        || name.starts_with("64")
                        || name.starts_with("48")
                        || name.starts_with("128")
                    {
                        for cat in categories {
                            for ext in ["svg", "png"] {
                                let cand = p.join(cat).join(format!("{stem}.{ext}"));
                                if cand.is_file() {
                                    return Some(cand);
                                }
                            }
                        }
                    }
                }
            }
        }
        None
    }
}

fn build_icon_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let home = home_dir();
    let bases = [
        home.join(".local/share/icons"),
        PathBuf::from("/usr/local/share/icons"),
        PathBuf::from("/usr/share/icons"),
        home.join(".local/share/flatpak/exports/share/icons"),
        PathBuf::from("/var/lib/flatpak/exports/share/icons"),
    ];
    let themes = [
        "Papirus-Dark",
        "Papirus",
        "breeze-dark",
        "breeze",
        "Adwaita",
        "hicolor",
    ];
    for base in &bases {
        for theme in themes {
            let p = base.join(theme);
            if p.is_dir() {
                roots.push(p);
            }
        }
    }
    let pixmaps = PathBuf::from("/usr/share/pixmaps");
    if pixmaps.is_dir() {
        roots.push(pixmaps);
    }
    roots
}

fn load_icon_pixmap(path: &Path, target_size: u32) -> Option<Pixmap> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let data = fs::read(path).ok()?;
    if ext == "svg" {
        rasterize_svg(&data, target_size)
    } else if ext == "png" {
        decode_and_scale_png(&data, target_size)
    } else {
        None
    }
}

fn rasterize_svg(data: &[u8], target_size: u32) -> Option<Pixmap> {
    let opt = resvg::usvg::Options::default();
    let resolvers = resvg::usvg::Resolvers::default();
    let tree = resvg::usvg::Tree::from_data(data, &opt, &resolvers).ok()?;
    let size = tree.size();
    let sw = size.width();
    let sh = size.height();
    if sw <= 0.0 || sh <= 0.0 {
        return None;
    }
    let scale = (target_size as f32 / sw).min(target_size as f32 / sh);
    let draw_w = sw * scale;
    let draw_h = sh * scale;
    let dx = (target_size as f32 - draw_w) * 0.5;
    let dy = (target_size as f32 - draw_h) * 0.5;

    let mut pixmap = Pixmap::new(target_size, target_size)?;
    let tf = Transform::from_scale(scale, scale).post_translate(dx, dy);
    resvg::render(&tree, tf, &mut pixmap.as_mut());
    Some(pixmap)
}

fn decode_and_scale_png(data: &[u8], target_size: u32) -> Option<Pixmap> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(data));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let bytes = &buf[..info.buffer_size()];
    let src_w = info.width;
    let src_h = info.height;
    if src_w == 0 || src_h == 0 {
        return None;
    }

    let mut src = Pixmap::new(src_w, src_h)?;
    let out = src.data_mut();
    let px_count = (src_w * src_h) as usize;
    match info.color_type {
        png::ColorType::Rgba => {
            if bytes.len() < px_count * 4 {
                return None;
            }
            for i in 0..px_count {
                let r = bytes[i * 4];
                let g = bytes[i * 4 + 1];
                let b = bytes[i * 4 + 2];
                let a = bytes[i * 4 + 3];
                let af = a as u16;
                out[i * 4] = ((r as u16 * af + 127) / 255) as u8;
                out[i * 4 + 1] = ((g as u16 * af + 127) / 255) as u8;
                out[i * 4 + 2] = ((b as u16 * af + 127) / 255) as u8;
                out[i * 4 + 3] = a;
            }
        }
        png::ColorType::Rgb => {
            if bytes.len() < px_count * 3 {
                return None;
            }
            for i in 0..px_count {
                out[i * 4] = bytes[i * 3];
                out[i * 4 + 1] = bytes[i * 3 + 1];
                out[i * 4 + 2] = bytes[i * 3 + 2];
                out[i * 4 + 3] = 255;
            }
        }
        png::ColorType::GrayscaleAlpha => {
            if bytes.len() < px_count * 2 {
                return None;
            }
            for i in 0..px_count {
                let v = bytes[i * 2];
                let a = bytes[i * 2 + 1];
                let p = ((v as u16 * a as u16 + 127) / 255) as u8;
                out[i * 4] = p;
                out[i * 4 + 1] = p;
                out[i * 4 + 2] = p;
                out[i * 4 + 3] = a;
            }
        }
        png::ColorType::Grayscale => {
            if bytes.len() < px_count {
                return None;
            }
            for i in 0..px_count {
                let v = bytes[i];
                out[i * 4] = v;
                out[i * 4 + 1] = v;
                out[i * 4 + 2] = v;
                out[i * 4 + 3] = 255;
            }
        }
        png::ColorType::Indexed => return None,
    }

    if src_w == target_size && src_h == target_size {
        return Some(src);
    }
    let scale = (target_size as f32 / src_w as f32).min(target_size as f32 / src_h as f32);
    let dx = (target_size as f32 - src_w as f32 * scale) * 0.5;
    let dy = (target_size as f32 - src_h as f32 * scale) * 0.5;
    let mut dst = Pixmap::new(target_size, target_size)?;
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    dst.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &paint,
        Transform::from_scale(scale, scale).post_translate(dx, dy),
        None,
    );
    Some(dst)
}
