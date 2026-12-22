use crate::config::{expand_tilde, home_dir};
use crate::ui::draw::{crop_and_tint_wallpaper, downscale_blur_pixmap};
use crate::wallpaper_engine;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

pub struct PrewarmedWallpaper {
    path: PathBuf,
    mtime: Option<SystemTime>,
    pixmap: Pixmap,
    aspect_milli: u32,
    blur: Option<Pixmap>,
    center: Option<Pixmap>,
    dim: Option<Pixmap>,
}

pub struct WallpaperCache {
    cached_path: Option<PathBuf>,
    cached_mtime: Option<SystemTime>,
    cached_pixmap: Option<Pixmap>,
    cached_aspect_milli: u32,
    cached_center: Option<Pixmap>,
    cached_dim: Option<Pixmap>,
    cached_blur: Option<Pixmap>,
    wall_gen: u64,
    last_resolve_check: Option<Instant>,
    configured_path: Option<PathBuf>,
    wpe_bg_hint: Option<String>,
}

impl WallpaperCache {
    pub fn new(configured_path: Option<PathBuf>) -> Self {
        Self {
            cached_path: None,
            cached_mtime: None,
            cached_pixmap: None,
            cached_aspect_milli: 0,
            cached_center: None,
            cached_dim: None,
            cached_blur: None,
            wall_gen: 0,
            last_resolve_check: None,
            configured_path,
            wpe_bg_hint: None,
        }
    }

    pub fn generation(&self) -> u64 {
        self.wall_gen
    }

    pub fn set_wpe_bg(&mut self, bg: Option<String>) {
        if self.wpe_bg_hint != bg {
            self.wpe_bg_hint = bg;
            self.invalidate();
        }
    }

    pub fn invalidate(&mut self) {
        self.cached_path = None;
        self.cached_mtime = None;
        self.cached_pixmap = None;
        self.cached_aspect_milli = 0;
        self.cached_center = None;
        self.cached_dim = None;
        self.cached_blur = None;
        self.last_resolve_check = None;
        self.wall_gen = self.wall_gen.wrapping_add(1);
    }

    pub fn prewarm_assets(
        configured_path: Option<PathBuf>,
        wpe_bg_hint: Option<String>,
        aspect: f32,
    ) -> Option<PrewarmedWallpaper> {
        let mut tmp = Self::new(configured_path);
        tmp.wpe_bg_hint = wpe_bg_hint;
        let (blur, center, dim) = tmp.get_overview_assets(aspect);
        Some(PrewarmedWallpaper {
            path: tmp.cached_path?,
            mtime: tmp.cached_mtime,
            pixmap: tmp.cached_pixmap?,
            aspect_milli: tmp.cached_aspect_milli,
            blur,
            center,
            dim,
        })
    }

    pub fn apply_prewarmed(&mut self, pre: PrewarmedWallpaper) {
        self.cached_path = Some(pre.path);
        self.cached_mtime = pre.mtime;
        self.cached_pixmap = Some(pre.pixmap);
        self.cached_aspect_milli = pre.aspect_milli;
        self.cached_blur = pre.blur;
        self.cached_center = pre.center;
        self.cached_dim = pre.dim;
        self.wall_gen = self.wall_gen.wrapping_add(1);
        self.last_resolve_check = Some(Instant::now());
    }

    pub fn get(&mut self) -> Option<Pixmap> {
        if self.cached_path.is_some()
            && self
                .last_resolve_check
                .map(|t| t.elapsed() < Duration::from_secs(3))
                .unwrap_or(false)
        {
            return self.cached_pixmap.clone();
        }
        let path = self.resolve_wallpaper_path()?;
        self.last_resolve_check = Some(Instant::now());
        let mtime = fs::metadata(&path).ok().and_then(|m| m.modified().ok());
        if self.cached_path.as_deref() == Some(path.as_path()) && self.cached_mtime == mtime {
            return self.cached_pixmap.clone();
        }
        let pm = load_and_scale_image(&path, 960, 600);
        self.cached_path = Some(path);
        self.cached_mtime = mtime;
        self.cached_pixmap = pm.clone();
        self.cached_aspect_milli = 0;
        self.cached_center = None;
        self.cached_dim = None;
        self.cached_blur = None;
        self.wall_gen = self.wall_gen.wrapping_add(1);
        pm
    }

    pub fn get_overview_assets(
        &mut self,
        aspect: f32,
    ) -> (Option<Pixmap>, Option<Pixmap>, Option<Pixmap>) {
        let Some(base) = self.get() else {
            return (None, None, None);
        };
        let ar = aspect.clamp(1.1, 2.6);
        let milli = (ar * 1000.0).round() as u32;
        if self.cached_aspect_milli != milli || self.cached_center.is_none() {
            self.cached_center = Some(crop_and_tint_wallpaper(
                &base,
                ar,
                1024,
                512,
                (14, 16, 22, 58),
            ));
            self.cached_dim = Some(crop_and_tint_wallpaper(
                &base,
                ar,
                1024,
                512,
                (14, 16, 22, 118),
            ));
            if self.cached_blur.is_none() {
                self.cached_blur = downscale_blur_pixmap(&base, 14).or(Some(base));
            }
            self.cached_aspect_milli = milli;
        }
        (
            self.cached_blur.clone(),
            self.cached_center.clone(),
            self.cached_dim.clone(),
        )
    }

    fn resolve_wallpaper_path(&self) -> Option<PathBuf> {
        // 1. Explicitly configured static wallpaper
        if let Some(cfg) = &self.configured_path {
            let p = expand_tilde(cfg);
            if p.is_file() && wallpaper_engine::is_supported_image(&p) {
                return Some(p);
            }
        }

        // 2. Active Wallpaper Engine (running process or configured bg hint)
        let wpe_ref =
            wallpaper_engine::detect_running_bg(None).or_else(|| self.wpe_bg_hint.clone());
        if let Some(bg) = wpe_ref {
            if let Some(item) = wallpaper_engine::find_item(&bg) {
                if let Some(p) = wallpaper_engine::resolve_preview_for_item(&item) {
                    return Some(p);
                }
            }
        }

        let home = home_dir();

        // 3. Noctalia log (latest wallpaper path)
        if let Some(p) = scan_noctalia_log(&home.join(".cache/noctalia/noctalia.log")) {
            if p.is_file() {
                return Some(p);
            }
        }
        let noct_default = PathBuf::from("/usr/share/noctalia/assets/noctalia-wallpaper.png");
        if noct_default.is_file() {
            return Some(noct_default);
        }

        // 4. swww / awww cache
        for cache_name in ["swww", "awww"] {
            if let Some(p) = scan_swww_cache(&home.join(".cache").join(cache_name)) {
                return Some(p);
            }
        }

        // 5. Hyprpaper config
        if let Some(p) = scan_key_val_path(&home.join(".config/hypr/hyprpaper.conf"), "wallpaper") {
            if p.is_file() {
                return Some(p);
            }
        }

        // 6. Waypaper config
        if let Some(p) = scan_key_val_path(&home.join(".config/waypaper/config.ini"), "wallpaper") {
            if p.is_file() {
                return Some(p);
            }
        }

        // 7. Generic Hyprland bundled wallpaper fallback
        let hypr_wall = PathBuf::from("/usr/share/hypr/wall0.png");
        if hypr_wall.is_file() {
            return Some(hypr_wall);
        }

        None
    }
}

fn scan_noctalia_log(log_path: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(log_path).ok()?;
    for line in text.lines().rev() {
        if !line.contains("[wallpaper]") {
            continue;
        }
        if let Some(idx) = line.find("path=") {
            let raw = line[idx + 5..]
                .split([',', ' ', '\t'])
                .next()
                .unwrap_or("")
                .trim();
            let pb = PathBuf::from(raw);
            if wallpaper_engine::is_supported_image(&pb) {
                return Some(pb);
            }
        }
    }
    None
}

fn scan_swww_cache(dir: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let Ok(content) = fs::read_to_string(&p) else {
            continue;
        };
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let cand = PathBuf::from(trimmed);
            if cand.is_file() && wallpaper_engine::is_supported_image(&cand) {
                return Some(cand);
            }
        }
    }
    None
}

fn scan_key_val_path(path: &Path, key: &str) -> Option<PathBuf> {
    let text = fs::read_to_string(path).ok()?;
    for line in text.lines().rev() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once('=') {
            if k.trim().eq_ignore_ascii_case(key) {
                let raw = v.trim();
                // hyprpaper uses "monitor,path"
                let candidate = raw.rsplit(',').next().unwrap_or(raw).trim();
                let expanded = expand_tilde(&PathBuf::from(candidate));
                if wallpaper_engine::is_supported_image(&expanded) {
                    return Some(expanded);
                }
            }
        }
    }
    None
}

pub fn load_and_scale_image(path: &Path, max_w: u32, max_h: u32) -> Option<Pixmap> {
    let reader = image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?;
    let decoded = reader.decode().ok()?;
    let rgba = decoded.to_rgba8();
    let sw = rgba.width();
    let sh = rgba.height();
    if sw == 0 || sh == 0 {
        return None;
    }

    let step = ((sw / max_w.max(1)).max(sh / max_h.max(1))).max(1) as usize;
    let tw = ((sw as usize) / step).max(1) as u32;
    let th = ((sh as usize) / step).max(1) as u32;

    let mut small = Pixmap::new(tw, th)?;
    let bytes = rgba.as_raw();
    let out = small.data_mut();
    let sw_u = sw as usize;

    for y in 0..th as usize {
        let sy = (y * step).min(sh as usize - 1);
        for x in 0..tw as usize {
            let sx = (x * step).min(sw_u - 1);
            let si = (sy * sw_u + sx) * 4;
            let di = (y * tw as usize + x) * 4;
            let a = bytes[si + 3] as u16;
            out[di] = ((bytes[si] as u16 * a + 127) / 255) as u8;
            out[di + 1] = ((bytes[si + 1] as u16 * a + 127) / 255) as u8;
            out[di + 2] = ((bytes[si + 2] as u16 * a + 127) / 255) as u8;
            out[di + 3] = a as u8;
        }
    }

    let scale = (max_w as f32 / tw as f32)
        .min(max_h as f32 / th as f32)
        .min(1.0);
    if (scale - 1.0).abs() < 0.01 {
        return Some(small);
    }
    let dw = (tw as f32 * scale).round().max(1.0) as u32;
    let dh = (th as f32 * scale).round().max(1.0) as u32;
    let mut dst = Pixmap::new(dw, dh)?;
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    dst.draw_pixmap(
        0,
        0,
        small.as_ref(),
        &paint,
        Transform::from_scale(scale, scale),
        None,
    );
    Some(dst)
}
