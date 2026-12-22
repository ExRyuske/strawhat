use crate::config::{expand_tilde, home_dir};
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

pub struct PrewarmedIcons {
    pub cache: HashMap<(String, u32), Option<Pixmap>>,
    pub paths: HashMap<(String, bool), Option<PathBuf>>,
}

pub struct IconCache {
    cache: HashMap<(String, u32), Option<Pixmap>>,
    path_cache: HashMap<(String, bool), Option<PathBuf>>,
    leaf_dirs_hi: Vec<PathBuf>,
    leaf_dirs_lo: Vec<PathBuf>,
}

impl IconCache {
    pub fn new() -> Self {
        let search_roots = build_icon_roots();
        Self::with_roots(search_roots)
    }

    fn with_roots(search_roots: Vec<PathBuf>) -> Self {
        let leaf_dirs_hi = build_leaf_dirs(&search_roots, true);
        let leaf_dirs_lo = build_leaf_dirs(&search_roots, false);
        Self {
            cache: HashMap::new(),
            path_cache: HashMap::new(),
            leaf_dirs_hi,
            leaf_dirs_lo,
        }
    }

    pub fn prewarm_for_icons(icon_names: Vec<String>, size: u32) -> PrewarmedIcons {
        let mut tmp = Self::new();
        let mut seen = HashSet::new();
        for name in icon_names {
            if seen.insert(name.clone()) {
                let _ = tmp.get(&name, size);
            }
        }
        PrewarmedIcons {
            cache: tmp.cache,
            paths: tmp.path_cache,
        }
    }

    pub fn merge_prewarmed(&mut self, pre: PrewarmedIcons) {
        for (k, v) in pre.paths {
            self.path_cache.entry(k).or_insert(v);
        }
        for (k, v) in pre.cache {
            self.cache.entry(k).or_insert(v);
        }
    }

    pub fn get(&mut self, icon_name: &str, size: u32) -> Option<&Pixmap> {
        let bucket = if size <= 64 {
            64
        } else if size <= 128 {
            128
        } else {
            192
        };
        let key = (icon_name.to_string(), bucket);
        if !self.cache.contains_key(&key) {
            let path_key = (icon_name.to_string(), bucket >= 48);
            let path = if let Some(cached) = self.path_cache.get(&path_key) {
                cached.clone()
            } else {
                let resolved = self.resolve_path(icon_name, bucket);
                self.path_cache.insert(path_key, resolved.clone());
                resolved
            };
            let loaded = path.and_then(|p| load_icon_pixmap(&p, bucket));
            self.cache.insert(key.clone(), loaded);
        }
        self.cache.get(&key).and_then(Option::as_ref)
    }

    fn resolve_path(&self, icon: &str, target_size: u32) -> Option<PathBuf> {
        let cleaned = icon.trim().trim_matches(|c| c == '"' || c == '\'');
        if cleaned.is_empty() {
            return None;
        }
        let direct = expand_tilde(Path::new(cleaned));
        if direct.is_absolute() && direct.is_file() {
            let ext = direct
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext == "png" || ext == "svg" {
                return Some(direct);
            }
        }
        let stem = cleaned
            .strip_suffix(".png")
            .or_else(|| cleaned.strip_suffix(".svg"))
            .unwrap_or(cleaned);

        let mut stems = vec![stem.to_string()];
        let lower = stem.to_ascii_lowercase();
        if lower != stem {
            stems.push(lower.clone());
        }
        if let Some(last) = stem.rsplit('.').next() {
            if last != stem && !last.is_empty() {
                let last_low = last.to_ascii_lowercase();
                if !stems.contains(&last_low) {
                    stems.push(last_low);
                }
            }
        }

        let leaf_dirs = if target_size >= 48 {
            &self.leaf_dirs_hi
        } else {
            &self.leaf_dirs_lo
        };
        for s in &stems {
            for dir in leaf_dirs {
                for ext in ["svg", "png"] {
                    let cand = dir.join(format!("{s}.{ext}"));
                    if cand.is_file() {
                        return Some(cand);
                    }
                }
            }
        }
        None
    }
}

fn build_leaf_dirs(search_roots: &[PathBuf], prefer_hi: bool) -> Vec<PathBuf> {
    let preferred_sizes: &[&str] = if prefer_hi {
        &[
            "scalable",
            "256x256",
            "128x128",
            "64x64",
            "96x96",
            "48x48",
            "512x512",
            "32x32",
            "24x24",
            "16x16",
            "1024x1024",
        ]
    } else {
        &[
            "scalable", "48x48", "32x32", "64x64", "24x24", "128x128", "256x256", "512x512",
            "96x96", "22x22", "16x16",
        ]
    };
    let alt_sizes: &[&str] = &[
        "scalable", "48", "64", "32", "128", "256", "512", "96", "24", "22", "16", "symbolic",
    ];
    let categories = [
        "apps",
        "devices",
        "categories",
        "mimetypes",
        "places",
        "actions",
        "status",
    ];

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push_dir = |p: PathBuf| {
        if p.is_dir() && seen.insert(p.clone()) {
            out.push(p);
        }
    };

    for root in search_roots {
        if !root.is_dir() {
            continue;
        }
        // Direct flat file check (pixmaps, ~/.icons, /usr/share/icons)
        push_dir(root.clone());
        if root.ends_with("pixmaps") {
            continue;
        }
        // Standard <size>/<category>
        for sz in preferred_sizes {
            for cat in categories {
                push_dir(root.join(sz).join(cat));
            }
        }
        // Breeze / Papirus <category>/<size>
        for cat in categories {
            for sz in alt_sizes {
                push_dir(root.join(cat).join(sz));
            }
        }
        // Any remaining numeric/scaled folders (e.g. 64x64@2x, 256x256@2x)
        if let Ok(entries) = fs::read_dir(root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if !p.is_dir() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                if name == "scalable"
                    || name.starts_with("1024")
                    || name.starts_with("512")
                    || name.starts_with("256")
                    || name.starts_with("128")
                    || name.starts_with("96")
                    || name.starts_with("64")
                    || name.starts_with("48")
                    || name.starts_with("32")
                    || name.starts_with("24")
                    || name.starts_with("22")
                    || name.starts_with("16")
                {
                    for cat in categories {
                        push_dir(p.join(cat));
                    }
                }
            }
        }
    }
    out
}

fn config_home() -> PathBuf {
    env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"))
}

fn detect_system_icon_themes(bases: &[PathBuf]) -> Vec<String> {
    let cfg = config_home();
    let mut initial = Vec::new();
    let mut push_unique = |name: &str| {
        let t = name.trim().trim_matches(|c| c == '"' || c == '\'');
        if !t.is_empty() && !initial.iter().any(|x: &String| x == t) {
            initial.push(t.to_string());
        }
    };

    for rel in ["gtk-4.0/settings.ini", "gtk-3.0/settings.ini"] {
        if let Ok(content) = fs::read_to_string(cfg.join(rel)) {
            for line in content.lines() {
                if let Some(val) = line.trim().strip_prefix("gtk-icon-theme-name=") {
                    push_unique(val);
                }
            }
        }
    }
    if let Ok(content) = fs::read_to_string(cfg.join("kdeglobals")) {
        let mut in_icons = false;
        for line in content.lines() {
            let t = line.trim();
            if t.starts_with('[') && t.ends_with(']') {
                in_icons = t == "[Icons]";
                continue;
            }
            if in_icons {
                if let Some(val) = t.strip_prefix("Theme=") {
                    push_unique(val);
                }
            }
        }
    }
    for rel in ["qt6ct/qt6ct.conf", "qt5ct/qt5ct.conf"] {
        if let Ok(content) = fs::read_to_string(cfg.join(rel)) {
            for line in content.lines() {
                if let Some(val) = line.trim().strip_prefix("icon_theme=") {
                    push_unique(val);
                }
            }
        }
    }

    // Follow `Inherits=` one level deep from each detected theme's index.theme
    let mut out = Vec::new();
    for theme in initial {
        if !out.contains(&theme) {
            out.push(theme.clone());
        }
        for base in bases {
            let idx = base.join(&theme).join("index.theme");
            if let Ok(content) = fs::read_to_string(idx) {
                for line in content.lines() {
                    if let Some(val) = line.trim().strip_prefix("Inherits=") {
                        for parent in val.split(',') {
                            let p = parent.trim();
                            if !p.is_empty() && !out.iter().any(|x| x == p) {
                                out.push(p.to_string());
                            }
                        }
                    }
                }
                break;
            }
        }
    }
    out
}

fn build_icon_roots() -> Vec<PathBuf> {
    let home = home_dir();
    let data_home = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".local/share"));
    let data_dirs = env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_string());

    let mut bases = vec![
        data_home.join("icons"),
        home.join(".local/share/icons"),
        home.join(".icons"),
    ];
    for part in data_dirs.split(':') {
        if !part.is_empty() {
            bases.push(PathBuf::from(part).join("icons"));
        }
    }
    bases.push(PathBuf::from("/usr/local/share/icons"));
    bases.push(PathBuf::from("/usr/share/icons"));
    bases.push(home.join(".local/share/flatpak/exports/share/icons"));
    bases.push(PathBuf::from("/var/lib/flatpak/exports/share/icons"));
    let mut seen_bases = HashSet::new();
    bases.retain(|b| seen_bases.insert(b.clone()));

    let mut themes = detect_system_icon_themes(&bases);
    for fallback in [
        "Papirus-Dark",
        "Papirus",
        "breeze-dark",
        "breeze",
        "Adwaita",
        "hicolor",
    ] {
        if !themes.iter().any(|t| t == fallback) {
            themes.push(fallback.to_string());
        }
    }

    let mut roots = Vec::new();
    let mut seen = HashSet::new();
    let mut push_dir = |p: PathBuf| {
        if p.is_dir() && seen.insert(p.clone()) {
            roots.push(p);
        }
    };

    for base in &bases {
        for theme in &themes {
            push_dir(base.join(theme));
        }
    }
    // Include any remaining installed icon themes
    for base in &bases {
        if let Ok(entries) = fs::read_dir(base) {
            let mut extra: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            extra.sort();
            for p in extra {
                push_dir(p);
            }
        }
    }
    // Flat pixmaps and flat icon bases (e.g. /usr/share/pixmaps/discord.png or ~/.icons/discord.png)
    push_dir(home.join(".local/share/pixmaps"));
    push_dir(PathBuf::from("/usr/local/share/pixmaps"));
    push_dir(PathBuf::from("/usr/share/pixmaps"));
    for part in data_dirs.split(':') {
        if !part.is_empty() {
            push_dir(PathBuf::from(part).join("pixmaps"));
        }
    }
    for flat_base in [
        home.join(".icons"),
        home.join(".local/share/icons"),
        PathBuf::from("/usr/share/icons"),
    ] {
        push_dir(flat_base);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_256x256_only_breeze_and_rdns_icons() {
        let base = env::temp_dir().join(format!("strawhat-icons-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let hicolor_256 = base.join("hicolor/256x256/apps");
        let breeze_48 = base.join("breeze/apps/48");
        fs::create_dir_all(&hicolor_256).unwrap();
        fs::create_dir_all(&breeze_48).unwrap();

        let disc_png = hicolor_256.join("discord.png");
        fs::write(&disc_png, b"fake").unwrap();
        let breeze_svg = breeze_48.join("vesktop.svg");
        fs::write(&breeze_svg, b"<svg/>").unwrap();

        let cache = IconCache::with_roots(vec![base.join("breeze"), base.join("hicolor")]);
        assert_eq!(cache.resolve_path("discord", 24), Some(disc_png.clone()));
        assert_eq!(cache.resolve_path("discord", 64), Some(disc_png.clone()));
        assert_eq!(cache.resolve_path("Discord", 32), Some(disc_png.clone()));
        assert_eq!(
            cache.resolve_path("com.discordapp.Discord", 32),
            Some(disc_png)
        );
        assert_eq!(cache.resolve_path("vesktop", 32), Some(breeze_svg));

        let _ = fs::remove_dir_all(&base);
    }
}
