use crate::config::home_dir;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemPalette {
    pub is_light: bool,
    pub accent: (u8, u8, u8),
    pub accent_fg: (u8, u8, u8),
    pub bg: (u8, u8, u8),
    pub surface: (u8, u8, u8),
    pub surface_hover: (u8, u8, u8),
    pub surface_selected: (u8, u8, u8),
    pub border: (u8, u8, u8),
    pub text: (u8, u8, u8),
    pub text_muted: (u8, u8, u8),
    pub danger: (u8, u8, u8),
    pub danger_fg: (u8, u8, u8),
}

impl Default for SystemPalette {
    fn default() -> Self {
        Self {
            is_light: false,
            accent: (91, 156, 246),
            accent_fg: (255, 255, 255),
            bg: (24, 25, 31),
            surface: (37, 39, 48),
            surface_hover: (49, 53, 66),
            surface_selected: (44, 62, 96),
            border: (68, 73, 92),
            text: (241, 243, 248),
            text_muted: (158, 165, 184),
            danger: (224, 91, 91),
            danger_fg: (255, 255, 255),
        }
    }
}

#[derive(Default)]
struct RawColors {
    accent: Option<(u8, u8, u8)>,
    accent_fg: Option<(u8, u8, u8)>,
    bg: Option<(u8, u8, u8)>,
    surface: Option<(u8, u8, u8)>,
    text: Option<(u8, u8, u8)>,
    danger: Option<(u8, u8, u8)>,
    danger_fg: Option<(u8, u8, u8)>,
    prefer_light: Option<bool>,
}

type HyprBorderCache = Option<(Instant, Option<(u8, u8, u8)>)>;

static PALETTE: OnceLock<RwLock<SystemPalette>> = OnceLock::new();
static LAST_MTIME: OnceLock<Mutex<Option<u128>>> = OnceLock::new();
static LAST_HYPR_CHECK: OnceLock<Mutex<HyprBorderCache>> = OnceLock::new();

fn palette_cell() -> &'static RwLock<SystemPalette> {
    PALETTE.get_or_init(|| RwLock::new(SystemPalette::default()))
}

fn mtime_cell() -> &'static Mutex<Option<u128>> {
    LAST_MTIME.get_or_init(|| Mutex::new(None))
}

fn hypr_check_cell() -> &'static Mutex<HyprBorderCache> {
    LAST_HYPR_CHECK.get_or_init(|| Mutex::new(None))
}

pub fn invalidate_theme_cache() {
    *mtime_cell().lock().unwrap_or_else(|e| e.into_inner()) = None;
    *hypr_check_cell().lock().unwrap_or_else(|e| e.into_inner()) = None;
}

pub fn current() -> SystemPalette {
    *palette_cell().read().unwrap_or_else(|e| e.into_inner())
}

pub fn rgb_hex((r, g, b): (u8, u8, u8)) -> String {
    format!("{r:02x}{g:02x}{b:02x}")
}

pub fn refresh_system_theme(enabled: bool) -> bool {
    if !enabled {
        let def = SystemPalette::default();
        let mut last = mtime_cell().lock().unwrap_or_else(|e| e.into_inner());
        *last = Some(0);
        let mut cur = palette_cell().write().unwrap_or_else(|e| e.into_inner());
        if *cur != def {
            *cur = def;
            return true;
        }
        return false;
    }

    let fp = theme_files_fingerprint();
    {
        let last = mtime_cell().lock().unwrap_or_else(|e| e.into_inner());
        if *last == Some(fp) {
            return false;
        }
    }

    let next = detect_palette(true);
    {
        let mut last = mtime_cell().lock().unwrap_or_else(|e| e.into_inner());
        *last = Some(fp);
    }
    let mut cur = palette_cell().write().unwrap_or_else(|e| e.into_inner());
    if *cur != next {
        *cur = next;
        true
    } else {
        false
    }
}

pub fn detect_palette(enabled: bool) -> SystemPalette {
    if !enabled {
        return SystemPalette::default();
    }
    let cfg = config_home();
    let mut raw = RawColors::default();

    for rel in ["gtk-4.0/gtk.css", "gtk-3.0/gtk.css"] {
        let path = cfg.join(rel);
        if path.is_file() {
            let mut vars = HashMap::new();
            let mut visited = Vec::new();
            load_gtk_css_recursive(&path, 0, &mut visited, &mut vars);
            apply_gtk_vars(&vars, &mut raw);
        }
    }

    let kde_path = cfg.join("kdeglobals");
    if kde_path.is_file() {
        if let Ok(content) = fs::read_to_string(&kde_path) {
            apply_kdeglobals(&content, &mut raw);
        }
    }

    if raw.accent.is_none() {
        apply_qtct_accent_fallback(&cfg, &mut raw);
    }

    if raw.accent.is_none() || raw.prefer_light.is_none() {
        apply_gsettings_fallback(&mut raw);
    }

    if let Some(border_rgb) = cached_hyprland_border_accent() {
        raw.accent = Some(border_rgb);
        raw.accent_fg = None;
    }

    derive_palette(raw)
}

fn config_home() -> PathBuf {
    env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"))
}

fn theme_files_fingerprint() -> u128 {
    let cfg = config_home();
    let mut hash: u128 = 14695981039346656037;
    for rel in [
        "gtk-4.0/gtk.css",
        "gtk-4.0/noctalia.css",
        "gtk-3.0/gtk.css",
        "gtk-3.0/noctalia.css",
        "kdeglobals",
        "qt6ct/qt6ct.conf",
        "qt5ct/qt5ct.conf",
    ] {
        let p = cfg.join(rel);
        let stamp = fs::metadata(&p)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        hash = hash
            .wrapping_mul(1099511628211)
            .wrapping_add(stamp ^ 0x9e37);
    }
    if let Some((r, g, b)) = cached_hyprland_border_accent() {
        let rgb = ((r as u128) << 16) | ((g as u128) << 8) | b as u128;
        hash = hash.wrapping_mul(1099511628211).wrapping_add(rgb ^ 0x517c);
    }
    hash
}

fn cached_hyprland_border_accent() -> Option<(u8, u8, u8)> {
    let mut cell = hypr_check_cell().lock().unwrap_or_else(|e| e.into_inner());
    if let Some((when, val)) = *cell {
        if when.elapsed() < Duration::from_secs(10) {
            return val;
        }
    }
    let val = detect_hyprland_border_accent();
    *cell = Some((Instant::now(), val));
    val
}

fn detect_hyprland_border_accent() -> Option<(u8, u8, u8)> {
    let runtime = env::var("XDG_RUNTIME_DIR").ok()?;
    let hypr_dir = PathBuf::from(runtime).join("hypr");
    let sock_path = env::var("HYPRLAND_INSTANCE_SIGNATURE")
        .ok()
        .filter(|s| !s.is_empty())
        .map(|sig| hypr_dir.join(sig).join(".socket.sock"))
        .filter(|p| p.exists())
        .or_else(|| {
            let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
            for entry in fs::read_dir(&hypr_dir).ok()?.flatten() {
                let sock = entry.path().join(".socket.sock");
                if sock.exists() {
                    if let Ok(meta) = entry.metadata() {
                        let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
                        if best.as_ref().map(|(t, _)| mtime > *t).unwrap_or(true) {
                            best = Some((mtime, sock));
                        }
                    }
                }
            }
            best.map(|(_, p)| p)
        })?;
    let mut stream = UnixStream::connect(sock_path).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(150)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(150)));
    stream
        .write_all(b"j/getoption general:col.active_border")
        .ok()?;
    let _ = stream.shutdown(Shutdown::Write);
    let mut buf = String::new();
    stream.read_to_string(&mut buf).ok()?;
    parse_hypr_border_accent(&buf)
}

fn parse_hypr_border_accent(json: &str) -> Option<(u8, u8, u8)> {
    #[derive(serde::Deserialize)]
    struct OptResp {
        #[serde(default)]
        gradient: Option<String>,
        #[serde(default, rename = "str")]
        str_val: Option<String>,
        #[serde(default)]
        int: Option<i64>,
        #[serde(default)]
        set: Option<bool>,
    }
    let opt: OptResp = serde_json::from_str(json).ok()?;
    let mut candidates = Vec::new();
    for src in [opt.gradient.as_deref(), opt.str_val.as_deref()]
        .into_iter()
        .flatten()
    {
        for tok in src.split_whitespace() {
            if let Some(c) = parse_hypr_color_token(tok) {
                candidates.push(c);
            }
        }
    }
    if candidates.is_empty() {
        if let Some(v) = opt.int {
            if v != 0 {
                let u = v as u32;
                candidates.push(((u >> 16) as u8, (u >> 8) as u8, u as u8));
            }
        }
    }
    let is_unset = opt.set == Some(false);
    for c in candidates {
        let max_c = c.0.max(c.1).max(c.2);
        let min_c = c.0.min(c.1).min(c.2);
        let luma = rel_luma(c);
        if max_c.saturating_sub(min_c) >= 16 && (0.10..=0.96).contains(&luma) {
            return Some(c);
        }
        if is_unset {
            return None;
        }
    }
    None
}

fn parse_hypr_color_token(tok: &str) -> Option<(u8, u8, u8)> {
    let t = tok.trim();
    if t.ends_with("deg") {
        return None;
    }
    if let Some(c) = parse_css_color(t) {
        return Some(c);
    }
    let hex = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .unwrap_or(t);
    if hex.len() == 8 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        // Hyprland uses AARRGGBB hex format in gradient strings
        let r = u8::from_str_radix(&hex[2..4], 16).ok()?;
        let g = u8::from_str_radix(&hex[4..6], 16).ok()?;
        let b = u8::from_str_radix(&hex[6..8], 16).ok()?;
        return Some((r, g, b));
    }
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return parse_hex_color(hex);
    }
    None
}

fn apply_qtct_accent_fallback(cfg: &Path, raw: &mut RawColors) {
    for rel in ["qt6ct/qt6ct.conf", "qt5ct/qt5ct.conf"] {
        let conf_path = cfg.join(rel);
        let Ok(conf) = fs::read_to_string(&conf_path) else {
            continue;
        };
        let Some(scheme_path) = conf.lines().find_map(|line| {
            let t = line.trim();
            t.strip_prefix("color_scheme_path=").map(str::trim)
        }) else {
            continue;
        };
        let sp = if scheme_path.is_empty() {
            continue;
        } else if Path::new(scheme_path).is_absolute() {
            PathBuf::from(scheme_path)
        } else {
            cfg.join(scheme_path)
        };
        let Ok(scheme) = fs::read_to_string(&sp) else {
            continue;
        };
        let mut in_section = false;
        for line in scheme.lines() {
            let t = line.trim();
            if t.starts_with('[') && t.ends_with(']') {
                in_section = t == "[ColorScheme]";
                continue;
            }
            if !in_section {
                continue;
            }
            if let Some(val) = t.strip_prefix("active_colors=") {
                if let Some(entry) = val.split(',').nth(12) {
                    if let Some(c) = parse_hypr_color_token(entry.trim().trim_start_matches('#')) {
                        raw.accent = Some(c);
                        return;
                    }
                }
            }
        }
    }
}

fn load_gtk_css_recursive(
    path: &Path,
    depth: u8,
    visited: &mut Vec<PathBuf>,
    vars: &mut HashMap<String, String>,
) {
    if depth > 3 {
        return;
    }
    let canon = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if visited.contains(&canon) {
        return;
    }
    visited.push(canon);
    let Ok(content) = fs::read_to_string(path) else {
        return;
    };
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    parse_gtk_css_text(&content, parent, depth, visited, vars);
}

fn parse_gtk_css_text(
    content: &str,
    base_dir: &Path,
    depth: u8,
    visited: &mut Vec<PathBuf>,
    vars: &mut HashMap<String, String>,
) {
    for raw_line in content.lines() {
        let line = strip_css_comment_inline(raw_line).trim();
        if line.is_empty() {
            continue;
        }
        if let Some(target) = parse_css_import(line) {
            let imp_path = if Path::new(&target).is_absolute() {
                PathBuf::from(target)
            } else {
                base_dir.join(target)
            };
            if imp_path.is_file() {
                load_gtk_css_recursive(&imp_path, depth + 1, visited, vars);
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("@define-color ") {
            let rest = rest.trim_end_matches(';').trim();
            if let Some((name, val)) = rest.split_once(char::is_whitespace) {
                let k = name.trim().to_ascii_lowercase();
                let v = val.trim().to_string();
                if !k.is_empty() && !v.is_empty() {
                    vars.insert(k, v);
                }
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("--") {
            if let Some((name, val)) = rest.split_once(':') {
                let k = name.trim().replace('-', "_").to_ascii_lowercase();
                let v = val.trim().trim_end_matches(';').trim().to_string();
                if !k.is_empty() && !v.is_empty() {
                    vars.entry(k).or_insert(v);
                }
            }
        }
    }
}

fn strip_css_comment_inline(line: &str) -> &str {
    match line.find("/*") {
        Some(idx) => &line[..idx],
        None => line,
    }
}

fn parse_css_import(line: &str) -> Option<String> {
    let rest = line.strip_prefix("@import")?.trim();
    if let Some(after_url) = rest.strip_prefix("url(") {
        let inner = after_url.split(')').next()?.trim();
        let unquoted = inner.trim_matches(|c| c == '"' || c == '\'');
        if !unquoted.is_empty() && !unquoted.starts_with("http") {
            return Some(unquoted.to_string());
        }
        return None;
    }
    let unquoted = rest
        .trim_end_matches(';')
        .trim()
        .trim_matches(|c| c == '"' || c == '\'');
    if !unquoted.is_empty() && !unquoted.starts_with("http") {
        Some(unquoted.to_string())
    } else {
        None
    }
}

fn resolve_gtk_color(vars: &HashMap<String, String>, keys: &[&str]) -> Option<(u8, u8, u8)> {
    for &key in keys {
        if let Some(c) = resolve_var_value(vars, key, 0) {
            return Some(c);
        }
    }
    None
}

fn resolve_var_value(vars: &HashMap<String, String>, key: &str, depth: u8) -> Option<(u8, u8, u8)> {
    if depth > 4 {
        return None;
    }
    let val = vars.get(&key.to_ascii_lowercase())?.trim();
    if let Some(alias) = val.strip_prefix('@') {
        return resolve_var_value(vars, alias.trim(), depth + 1);
    }
    parse_css_color(val)
}

fn parse_css_color(raw: &str) -> Option<(u8, u8, u8)> {
    let s = raw.trim();
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex_color(hex);
    }
    let lower = s.to_ascii_lowercase();
    let inner = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.len() < 3 {
        return None;
    }
    let r = parts[0].parse::<f32>().ok()?.round().clamp(0.0, 255.0) as u8;
    let g = parts[1].parse::<f32>().ok()?.round().clamp(0.0, 255.0) as u8;
    let b = parts[2].parse::<f32>().ok()?.round().clamp(0.0, 255.0) as u8;
    Some((r, g, b))
}

fn parse_hex_color(hex: &str) -> Option<(u8, u8, u8)> {
    match hex.len() {
        3 | 4 => {
            let mut it = hex.chars();
            let r = it.next()?.to_digit(16)? as u8;
            let g = it.next()?.to_digit(16)? as u8;
            let b = it.next()?.to_digit(16)? as u8;
            Some((r * 17, g * 17, b * 17))
        }
        6 | 8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some((r, g, b))
        }
        _ => None,
    }
}

fn apply_gtk_vars(vars: &HashMap<String, String>, raw: &mut RawColors) {
    if raw.accent.is_none() {
        raw.accent = resolve_gtk_color(
            vars,
            &["accent_bg_color", "accent_color", "theme_selected_bg_color"],
        );
    }
    if raw.accent_fg.is_none() {
        raw.accent_fg = resolve_gtk_color(vars, &["accent_fg_color", "theme_selected_fg_color"]);
    }
    if raw.bg.is_none() {
        raw.bg = resolve_gtk_color(
            vars,
            &["window_bg_color", "view_bg_color", "theme_bg_color"],
        );
    }
    if raw.surface.is_none() {
        raw.surface = resolve_gtk_color(
            vars,
            &[
                "card_bg_color",
                "popover_bg_color",
                "overview_bg_color",
                "headerbar_bg_color",
            ],
        );
    }
    if raw.text.is_none() {
        raw.text = resolve_gtk_color(
            vars,
            &["window_fg_color", "view_fg_color", "theme_fg_color"],
        );
    }
    if raw.danger.is_none() {
        raw.danger = resolve_gtk_color(vars, &["destructive_bg_color", "error_bg_color"]);
    }
    if raw.danger_fg.is_none() {
        raw.danger_fg = resolve_gtk_color(vars, &["destructive_fg_color", "error_fg_color"]);
    }
}

fn apply_kdeglobals(content: &str, raw: &mut RawColors) {
    let mut section = String::new();
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
            continue;
        }
        if let Some(sec) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = sec.trim().to_string();
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match (section.as_str(), key) {
            ("General", "AccentColor") if raw.accent.is_none() => {
                raw.accent = parse_kde_rgb(val);
            }
            ("Colors:Selection", "BackgroundNormal") if raw.accent.is_none() => {
                raw.accent = parse_kde_rgb(val);
            }
            ("Colors:Selection", "ForegroundNormal") if raw.accent_fg.is_none() => {
                raw.accent_fg = parse_kde_rgb(val);
            }
            ("Colors:View", "BackgroundNormal") | ("Colors:Window", "BackgroundNormal")
                if raw.bg.is_none() =>
            {
                raw.bg = parse_kde_rgb(val);
            }
            ("Colors:Button", "BackgroundNormal") if raw.surface.is_none() => {
                raw.surface = parse_kde_rgb(val);
            }
            ("Colors:Window", "ForegroundNormal") if raw.text.is_none() => {
                raw.text = parse_kde_rgb(val);
            }
            _ => {}
        }
    }
}

fn parse_kde_rgb(val: &str) -> Option<(u8, u8, u8)> {
    if let Some(hex) = val.strip_prefix('#') {
        return parse_hex_color(hex);
    }
    let parts: Vec<&str> = val.split(',').map(str::trim).collect();
    if parts.len() < 3 {
        return None;
    }
    Some((
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
    ))
}

fn apply_gsettings_fallback(raw: &mut RawColors) {
    if raw.accent.is_none() {
        if let Some(name) = run_gsettings(&["get", "org.gnome.desktop.interface", "accent-color"]) {
            raw.accent = match name.as_str() {
                "blue" => Some((53, 132, 228)),
                "teal" => Some((33, 144, 164)),
                "green" => Some((58, 148, 74)),
                "yellow" => Some((200, 136, 0)),
                "orange" => Some((237, 91, 0)),
                "red" => Some((230, 45, 66)),
                "pink" => Some((213, 97, 153)),
                "purple" => Some((145, 65, 172)),
                "slate" => Some((111, 131, 150)),
                _ => None,
            };
        }
    }
    if raw.prefer_light.is_none() {
        if let Some(scheme) = run_gsettings(&["get", "org.gnome.desktop.interface", "color-scheme"])
        {
            if scheme == "prefer-light" {
                raw.prefer_light = Some(true);
            } else if scheme == "prefer-dark" {
                raw.prefer_light = Some(false);
            }
        }
    }
}

fn run_gsettings(args: &[&str]) -> Option<String> {
    let out = Command::new("gsettings").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout)
        .trim()
        .trim_matches('\'')
        .to_ascii_lowercase();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

fn derive_palette(raw: RawColors) -> SystemPalette {
    let def = SystemPalette::default();
    let default_bg = if raw.prefer_light == Some(true) {
        (244, 245, 248)
    } else {
        def.bg
    };
    let bg = raw.bg.unwrap_or(default_bg);
    let is_light = rel_luma(bg) > 0.50;
    let accent = raw.accent.unwrap_or(def.accent);
    let surface = raw.surface.unwrap_or_else(|| {
        if is_light {
            (255, 255, 255)
        } else {
            shift_luma(bg, 14)
        }
    });
    let text = raw
        .text
        .unwrap_or(if is_light { (28, 30, 38) } else { def.text });
    let surface_hover = if is_light {
        shift_luma(surface, -14)
    } else {
        shift_luma(surface, 14)
    };
    let surface_selected = blend(surface, accent, 0.25);
    let border = blend(surface, text, 0.22);
    let text_muted = blend(text, surface, 0.38);
    let danger = raw.danger.unwrap_or(def.danger);
    let accent_fg = raw.accent_fg.unwrap_or_else(|| auto_contrast_fg(accent));
    let danger_fg = raw.danger_fg.unwrap_or_else(|| auto_contrast_fg(danger));
    SystemPalette {
        is_light,
        accent,
        accent_fg,
        bg,
        surface,
        surface_hover,
        surface_selected,
        border,
        text,
        text_muted,
        danger,
        danger_fg,
    }
}

fn rel_luma((r, g, b): (u8, u8, u8)) -> f32 {
    (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) / 255.0
}

fn auto_contrast_fg(bg: (u8, u8, u8)) -> (u8, u8, u8) {
    if rel_luma(bg) > 0.56 {
        (20, 22, 30)
    } else {
        (255, 255, 255)
    }
}

fn shift_luma((r, g, b): (u8, u8, u8), delta: i16) -> (u8, u8, u8) {
    (
        (r as i16 + delta).clamp(0, 255) as u8,
        (g as i16 + delta).clamp(0, 255) as u8,
        (b as i16 + delta).clamp(0, 255) as u8,
    )
}

fn blend(a: (u8, u8, u8), b: (u8, u8, u8), t: f32) -> (u8, u8, u8) {
    let inv = 1.0 - t;
    (
        ((a.0 as f32 * inv + b.0 as f32 * t).round()).clamp(0.0, 255.0) as u8,
        ((a.1 as f32 * inv + b.1 as f32 * t).round()).clamp(0.0, 255.0) as u8,
        ((a.2 as f32 * inv + b.2 as f32 * t).round()).clamp(0.0, 255.0) as u8,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_noctalia_gtk4_css_import() {
        let dir = env::temp_dir().join(format!("strawhat-theme-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let noct = dir.join("noctalia.css");
        let main_css = dir.join("gtk.css");
        fs::write(
            &noct,
            r#"
@define-color accent_color #bdc2ff;
@define-color accent_bg_color #bdc2ff;
@define-color accent_fg_color #262b61;
@define-color destructive_bg_color #ffb4ab;
@define-color destructive_fg_color #690005;
@define-color window_bg_color #131318;
@define-color window_fg_color #e4e1e9;
@define-color card_bg_color #1f1f25;
@define-color theme_selected_bg_color @accent_bg_color;
"#,
        )
        .unwrap();
        fs::write(&main_css, "@import url(\"noctalia.css\");\n").unwrap();

        let mut vars = HashMap::new();
        let mut visited = Vec::new();
        load_gtk_css_recursive(&main_css, 0, &mut visited, &mut vars);
        let mut raw = RawColors::default();
        apply_gtk_vars(&vars, &mut raw);
        let pal = derive_palette(raw);

        assert!(!pal.is_light);
        assert_eq!(pal.accent, (0xbd, 0xc2, 0xff));
        assert_eq!(pal.accent_fg, (0x26, 0x2b, 0x61));
        assert_eq!(pal.bg, (0x13, 0x13, 0x18));
        assert_eq!(pal.surface, (0x1f, 0x1f, 0x25));
        assert_eq!(pal.text, (0xe4, 0xe1, 0xe9));
        assert_eq!(rgb_hex(pal.accent), "bdc2ff");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_kdeglobals_palette() {
        let kde = r#"
[General]
ColorScheme=noctalia

[Colors:Selection]
BackgroundNormal=189,194,255
ForegroundNormal=38,43,97

[Colors:Window]
BackgroundNormal=31,31,37
ForegroundNormal=228,225,233

[Colors:Button]
BackgroundNormal=42,41,47
"#;
        let mut raw = RawColors::default();
        apply_kdeglobals(kde, &mut raw);
        let pal = derive_palette(raw);
        assert_eq!(pal.accent, (189, 194, 255));
        assert_eq!(pal.accent_fg, (38, 43, 97));
        assert_eq!(pal.bg, (31, 31, 37));
        assert_eq!(pal.surface, (42, 41, 47));
        assert_eq!(pal.text, (228, 225, 233));
        assert!(!pal.is_light);
    }

    #[test]
    fn derives_light_theme_luminance_and_contrast() {
        let raw = RawColors {
            accent: Some((53, 132, 228)),
            bg: Some((246, 245, 244)),
            surface: Some((255, 255, 255)),
            text: Some((36, 31, 49)),
            ..RawColors::default()
        };
        let pal = derive_palette(raw);
        assert!(pal.is_light);
        assert!(pal.surface_hover.0 < pal.surface.0);
        assert_eq!(pal.accent_fg, (255, 255, 255));
    }

    #[test]
    fn parses_hyprland_border_accent_gradient_and_ignores_gray() {
        let grad = r#"{"option":"general:col.active_border","gradient":"ff82dccc ff007d6f 45deg","set":true}"#;
        assert_eq!(parse_hypr_border_accent(grad), Some((0x82, 0xdc, 0xcc)));

        let single =
            r#"{"option":"general:col.active_border","gradient":"ff26a269 0deg","set":true}"#;
        assert_eq!(parse_hypr_border_accent(single), Some((0x26, 0xa2, 0x69)));

        let gray =
            r#"{"option":"general:col.active_border","gradient":"ff595959 0deg","set":false}"#;
        assert_eq!(parse_hypr_border_accent(gray), None);
    }
}
