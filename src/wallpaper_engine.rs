use crate::config::home_dir;
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WpePropertyKind {
    Slider,
    Bool,
    Color,
    Combo,
    Text,
}

#[derive(Debug, Clone)]
pub struct WpeProperty {
    pub key: String,
    pub label: String,
    pub kind: WpePropertyKind,
    pub value: String,
}

#[derive(Debug, Clone)]
pub struct WpeItem {
    pub id: String,
    pub dir: PathBuf,
    pub title: String,
    pub kind: String,
    pub preview_path: Option<PathBuf>,
    pub file_path: Option<PathBuf>,
    pub properties: Vec<WpeProperty>,
}

#[derive(Debug, Clone, Default)]
pub struct SteamWpeState {
    pub selected_bg: Option<String>,
    pub monitors: BTreeMap<String, String>,
    pub fps: Option<u32>,
    pub volume: Option<u32>,
    pub silent: Option<bool>,
    pub pause_on_fullscreen: Option<bool>,
    pub scaling: Option<String>,
    pub properties: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Debug, Deserialize)]
struct ProjectJson {
    #[serde(default)]
    title: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    preview: String,
    #[serde(default)]
    file: String,
    #[serde(default)]
    general: Option<Value>,
}

pub fn is_supported_image(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "gif"
            )
        })
        .unwrap_or(false)
}

pub fn is_supported_video(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "mp4" | "webm" | "mkv" | "mov" | "avi"
            )
        })
        .unwrap_or(false)
}

pub fn install_engine() -> Result<(), String> {
    if is_installed() {
        println!("linux-wallpaperengine is already installed.");
        return Ok(());
    }
    for aur in ["paru", "yay"] {
        if find_in_path(aur).is_some() {
            println!("Installing linux-wallpaperengine via {aur}...");
            let status = Command::new(aur)
                .args(["-S", "--needed", "linux-wallpaperengine-git"])
                .status()
                .map_err(|e| format!("{aur} failed: {e}"))?;
            if status.success() && is_installed() {
                println!("linux-wallpaperengine installed successfully.");
                return Ok(());
            }
            return Err(format!(
                "{aur} installation failed; you can also build https://github.com/Almamu/linux-wallpaperengine manually"
            ));
        }
    }
    for req in ["git", "cmake", "g++"] {
        if find_in_path(req).is_none() {
            return Err(format!(
                "missing build dependency '{req}' (install git, cmake, g++, lz4, sdl2, glfw, mpv, glew, ffmpeg or install linux-wallpaperengine-git from AUR)"
            ));
        }
    }
    let tmp = env::temp_dir().join(format!("strawhat-lwe-build-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    println!(
        "Cloning Almamu/linux-wallpaperengine into {}...",
        tmp.display()
    );
    let st = Command::new("git")
        .args([
            "clone",
            "--depth",
            "1",
            "https://github.com/Almamu/linux-wallpaperengine.git",
        ])
        .arg(&tmp)
        .status()
        .map_err(|e| format!("git clone failed: {e}"))?;
    if !st.success() {
        let _ = fs::remove_dir_all(&tmp);
        return Err("failed to clone Almamu/linux-wallpaperengine".to_string());
    }
    let build_dir = tmp.join("build");
    let _ = fs::create_dir_all(&build_dir);
    let prefix = home_dir().join(".local");
    let cfg_ok = Command::new("cmake")
        .args(["-B"])
        .arg(&build_dir)
        .args(["-S"])
        .arg(&tmp)
        .arg(format!("-DCMAKE_INSTALL_PREFIX={}", prefix.display()))
        .args(["-DCMAKE_BUILD_TYPE=Release"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !cfg_ok {
        let _ = fs::remove_dir_all(&tmp);
        return Err(
            "cmake configure failed (check system deps: lz4, sdl2, glfw, mpv, glew, ffmpeg)"
                .to_string(),
        );
    }
    let bld_ok = Command::new("cmake")
        .args(["--build"])
        .arg(&build_dir)
        .args(["-j"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !bld_ok {
        let _ = fs::remove_dir_all(&tmp);
        return Err("cmake build failed for linux-wallpaperengine".to_string());
    }
    let inst_ok = Command::new("cmake")
        .args(["--install"])
        .arg(&build_dir)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let _ = fs::remove_dir_all(&tmp);
    if !inst_ok {
        return Err("cmake install failed for linux-wallpaperengine".to_string());
    }
    println!("Installed linux-wallpaperengine under {}", prefix.display());
    Ok(())
}

pub fn parse_library_folders_vdf(content: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for line in content.lines() {
        let mut parts = Vec::new();
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '"' {
                let mut tok = String::new();
                while let Some(ch) = chars.next() {
                    if ch == '\\' {
                        if let Some(esc) = chars.next() {
                            tok.push(esc);
                        }
                    } else if ch == '"' {
                        break;
                    } else {
                        tok.push(ch);
                    }
                }
                parts.push(tok);
            }
        }
        if parts.len() >= 2 && parts[0].eq_ignore_ascii_case("path") && !parts[1].is_empty() {
            out.push(PathBuf::from(&parts[1]));
        }
    }
    out
}

fn steam_libraries() -> Vec<PathBuf> {
    let home = home_dir();
    let steam_roots = [
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".steam/root"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ];
    let mut libs: Vec<PathBuf> = Vec::new();
    let mut seen = HashSet::new();
    for root in steam_roots {
        if root.is_dir() {
            let key = fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
            if seen.insert(key) {
                libs.push(root.clone());
            }
            let vdf = root.join("steamapps/libraryfolders.vdf");
            if let Ok(content) = fs::read_to_string(vdf) {
                for lib in parse_library_folders_vdf(&content) {
                    if lib.is_dir() {
                        let k = fs::canonicalize(&lib).unwrap_or_else(|_| lib.clone());
                        if seen.insert(k) {
                            libs.push(lib);
                        }
                    }
                }
            }
        }
    }
    libs
}

pub fn workshop_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();
    for lib in steam_libraries() {
        let ws = lib.join("steamapps/workshop/content/431960");
        if ws.is_dir() {
            let key = fs::canonicalize(&ws).unwrap_or_else(|_| ws.clone());
            if seen.insert(key) {
                dirs.push(ws);
            }
        }
    }
    dirs
}

pub fn find_steam_wpe_install_dir() -> Option<PathBuf> {
    for lib in steam_libraries() {
        let cand = lib.join("steamapps/common/wallpaper_engine");
        if cand.is_dir() {
            return Some(cand);
        }
    }
    None
}

pub fn find_steam_wpe_assets_dir() -> Option<PathBuf> {
    let assets = find_steam_wpe_install_dir()?.join("assets");
    assets.is_dir().then_some(assets)
}

pub fn steam_wpe_config_path() -> Option<PathBuf> {
    let cfg = find_steam_wpe_install_dir()?.join("config.json");
    cfg.is_file().then_some(cfg)
}

pub fn launch_steam_wpe_ui() -> Result<(), String> {
    let mut cmd = Command::new("steam");
    cmd.arg("steam://rungameid/431960")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        cmd.pre_exec(|| {
            let _ = rustix::process::setsid();
            Ok(())
        });
    }
    cmd.spawn()
        .map_err(|e| format!("failed to launch Steam Wallpaper Engine UI: {e}"))?;
    Ok(())
}

fn value_to_compact_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

pub fn parse_project_properties(general: Option<&Value>) -> Vec<WpeProperty> {
    let Some(props) = general
        .and_then(|g| g.get("properties"))
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (key, raw) in props {
        let Some(obj) = raw.as_object() else {
            continue;
        };
        let kind_str = obj
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("text")
            .to_ascii_lowercase();
        if kind_str == "group" || key.trim().is_empty() {
            continue;
        }
        let kind = match kind_str.as_str() {
            "slider" => WpePropertyKind::Slider,
            "bool" | "boolean" => WpePropertyKind::Bool,
            "color" => WpePropertyKind::Color,
            "combo" | "combobox" => WpePropertyKind::Combo,
            _ => WpePropertyKind::Text,
        };
        let label = obj
            .get("text")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(key)
            .trim()
            .to_string();
        let value = obj
            .get("value")
            .map(value_to_compact_string)
            .unwrap_or_default();
        out.push(WpeProperty {
            key: key.clone(),
            label,
            kind,
            value,
        });
    }
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

/// Translates Windows/Proton paths from Wallpaper Engine `config.json` into Linux paths or IDs.
pub fn map_proton_path_to_linux(raw: &str, install_dir: &Path) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Some(trimmed.to_string());
    }
    let norm = trimmed.replace('\\', "/");
    let lower = norm.to_ascii_lowercase();

    // Extract workshop content ID directly (works across any drive letter or library)
    if let Some(pos) = lower.find("steamapps/workshop/content/431960/") {
        let rest = &norm[pos + "steamapps/workshop/content/431960/".len()..];
        if let Some(id) = rest.split('/').next().filter(|s| !s.is_empty()) {
            return Some(id.to_string());
        }
    }

    // Z:\home\user\... -> /home/user/...
    if norm.len() >= 3 && norm.as_bytes()[1] == b':' && norm.as_bytes()[2] == b'/' {
        let drive = norm.as_bytes()[0].to_ascii_lowercase();
        let after = &norm[2..];
        if drive == b'z' {
            let p = PathBuf::from(after);
            if p.is_dir() {
                return Some(p.to_string_lossy().to_string());
            }
            if let Some(parent) = p.parent() {
                if parent.join("project.json").is_file() {
                    return Some(parent.to_string_lossy().to_string());
                }
            }
            return Some(after.to_string());
        }
        // C:\Program Files (x86)\Steam\steamapps\common\wallpaper_engine\projects\...
        if let Some(idx) = lower.find("wallpaper_engine/") {
            let rel = &norm[idx + "wallpaper_engine/".len()..];
            let mapped = install_dir.join(rel);
            if mapped.is_dir() {
                return Some(mapped.to_string_lossy().to_string());
            }
            if let Some(parent) = mapped.parent() {
                if parent.join("project.json").is_file() {
                    return Some(parent.to_string_lossy().to_string());
                }
            }
        }
    }

    Some(norm)
}

pub fn parse_steam_wpe_config(config_path: &Path, install_dir: &Path) -> Option<SteamWpeState> {
    let raw = fs::read_to_string(config_path).ok()?;
    let root: Value = serde_json::from_str(&raw).ok()?;
    let obj = root.as_object()?;
    let profile = obj.iter().find_map(|(k, v)| {
        if k.starts_with('?') {
            None
        } else if v
            .as_object()
            .map(|o| o.contains_key("general") || o.contains_key("version"))
            .unwrap_or(false)
        {
            v.as_object()
        } else {
            None
        }
    })?;

    let mut state = SteamWpeState::default();
    if let Some(general) = profile.get("general").and_then(Value::as_object) {
        if let Some(user) = general.get("user").and_then(Value::as_object) {
            if let Some(fps) = user.get("fps").and_then(Value::as_u64) {
                state.fps = Some((fps as u32).clamp(1, 120));
            }
            if let Some(vol_raw) = user.get("volume").and_then(Value::as_f64) {
                let pct = if vol_raw > 0.0 && vol_raw <= 1.0 {
                    (vol_raw * 100.0).round() as u32
                } else {
                    vol_raw.round().clamp(0.0, 100.0) as u32
                };
                state.volume = Some(pct);
                if state.silent.is_none() {
                    state.silent = Some(pct == 0);
                }
            }
            if let Some(mute) = user
                .get("audiomute")
                .or_else(|| user.get("mute"))
                .and_then(Value::as_bool)
            {
                state.silent = Some(mute);
            }
            if user.get("audiooutput").and_then(Value::as_bool) == Some(false) {
                state.silent = Some(true);
            }
            if let Some(pb) = user.get("playbackfullscreen").and_then(Value::as_str) {
                match pb.trim().to_ascii_lowercase().as_str() {
                    "run" | "keep" | "keep_running" | "keeprunning" => {
                        state.pause_on_fullscreen = Some(false);
                    }
                    "pause" | "stop" | "mute" => {
                        state.pause_on_fullscreen = Some(true);
                    }
                    _ => {}
                }
            }
            if let Some(sc) = user
                .get("scaling")
                .or_else(|| user.get("alignment"))
                .and_then(Value::as_str)
            {
                state.scaling = Some(normalize_wpe_scaling(sc).to_string());
            }
        }
        if let Some(sel) = general
            .get("wallpaperconfig")
            .and_then(|w| w.get("selectedwallpapers"))
            .and_then(Value::as_object)
        {
            for (mon_key, entry) in sel {
                let file_str = entry
                    .get("file")
                    .and_then(Value::as_str)
                    .or_else(|| entry.as_str());
                if state.scaling.is_none() {
                    if let Some(align) = entry.get("alignment").and_then(Value::as_str) {
                        state.scaling = Some(normalize_wpe_scaling(align).to_string());
                    }
                }
                if let Some(raw_path) = file_str {
                    if let Some(mapped) = map_proton_path_to_linux(raw_path, install_dir) {
                        if state.selected_bg.is_none() {
                            state.selected_bg = Some(mapped.clone());
                        }
                        state.monitors.insert(mon_key.clone(), mapped);
                    }
                }
            }
        }
        if state.selected_bg.is_none() {
            if let Some(raw_sel) = general
                .get("browser")
                .and_then(|b| b.get("selected"))
                .and_then(Value::as_str)
            {
                state.selected_bg = map_proton_path_to_linux(raw_sel, install_dir);
            }
        }
    }

    if let Some(projects) = profile.get("projects").and_then(Value::as_object) {
        for (proj_path, proj_val) in projects {
            let Some(bg_id) = map_proton_path_to_linux(proj_path, install_dir) else {
                continue;
            };
            if let Some(props) = proj_val.get("properties").and_then(Value::as_object) {
                let mut map = BTreeMap::new();
                for (k, v) in props {
                    let s = value_to_compact_string(v);
                    if !s.is_empty() {
                        map.insert(k.clone(), s);
                    }
                }
                if !map.is_empty() {
                    state.properties.insert(bg_id, map);
                }
            }
        }
    }

    Some(state)
}

pub fn parse_project_dir(dir: &Path) -> Option<WpeItem> {
    let proj_path = dir.join("project.json");
    if !proj_path.is_file() {
        return None;
    }
    let raw = fs::read_to_string(&proj_path).ok()?;
    let proj: ProjectJson = serde_json::from_str(&raw).ok()?;
    let id = dir
        .file_name()
        .and_then(|n| n.to_str())
        .map(String::from)
        .unwrap_or_default();
    if id.is_empty() {
        return None;
    }
    let title = if proj.title.trim().is_empty() {
        id.clone()
    } else {
        proj.title.trim().to_string()
    };
    let kind = if proj.kind.trim().is_empty() {
        "scene".to_string()
    } else {
        proj.kind.trim().to_ascii_lowercase()
    };
    let mut preview_path = None;
    if !proj.preview.trim().is_empty() {
        let p = dir.join(proj.preview.trim());
        if p.is_file() {
            preview_path = Some(p);
        }
    }
    if preview_path.is_none() {
        for ext in ["jpg", "jpeg", "png", "webp", "gif"] {
            let cand = dir.join(format!("preview.{ext}"));
            if cand.is_file() {
                preview_path = Some(cand);
                break;
            }
        }
    }
    let file_path = if !proj.file.trim().is_empty() {
        let p = dir.join(proj.file.trim());
        if p.is_file() {
            Some(p)
        } else {
            None
        }
    } else {
        None
    };
    let properties = parse_project_properties(proj.general.as_ref());
    Some(WpeItem {
        id,
        dir: dir.to_path_buf(),
        title,
        kind,
        preview_path,
        file_path,
        properties,
    })
}

pub fn discover_workshop_items() -> Vec<WpeItem> {
    let mut items = Vec::new();
    let mut seen_ids = HashSet::new();
    for ws_dir in workshop_dirs() {
        let Ok(entries) = fs::read_dir(ws_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_dir() {
                continue;
            }
            if let Some(item) = parse_project_dir(&p) {
                if seen_ids.insert(item.id.clone()) {
                    items.push(item);
                }
            }
        }
    }
    items.sort_by_key(|it| it.title.to_ascii_lowercase());
    items
}

pub fn find_item(id_or_path: &str) -> Option<WpeItem> {
    let trimmed = id_or_path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let direct = PathBuf::from(trimmed);
    if direct.is_dir() {
        if let Some(item) = parse_project_dir(&direct) {
            return Some(item);
        }
    } else if direct.is_file() && (is_supported_image(&direct) || is_supported_video(&direct)) {
        let id = direct
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("wallpaper")
            .to_string();
        let kind = if is_supported_video(&direct) {
            "video".to_string()
        } else {
            "image".to_string()
        };
        return Some(WpeItem {
            id,
            dir: direct.parent().unwrap_or(Path::new(".")).to_path_buf(),
            title: direct
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Wallpaper")
                .to_string(),
            kind,
            preview_path: if is_supported_image(&direct) {
                Some(direct.clone())
            } else {
                None
            },
            file_path: Some(direct),
            properties: Vec::new(),
        });
    }
    for ws_dir in workshop_dirs() {
        let cand = ws_dir.join(trimmed);
        if cand.is_dir() {
            if let Some(item) = parse_project_dir(&cand) {
                return Some(item);
            }
        }
    }
    None
}

pub fn parse_wpe_cmdline(args: &[String], preferred_monitor: Option<&str>) -> Option<String> {
    if args.is_empty() {
        return None;
    }
    let mut cur_screen: Option<String> = None;
    let mut first_bg: Option<String> = None;
    let mut matched_bg: Option<String> = None;
    let mut dir_val: Option<String> = None;
    let mut last_positional: Option<String> = None;

    let mut i = 1usize; // skip argv[0]
    while i < args.len() {
        let a = &args[i];
        if a == "--screen-root" {
            if let Some(v) = args.get(i + 1) {
                cur_screen = Some(v.clone());
                i += 2;
                continue;
            }
        } else if let Some(v) = a.strip_prefix("--screen-root=") {
            cur_screen = Some(v.to_string());
            i += 1;
            continue;
        } else if a == "--bg" || a == "-b" {
            if let Some(v) = args.get(i + 1) {
                if !v.is_empty() {
                    if first_bg.is_none() {
                        first_bg = Some(v.clone());
                    }
                    if let Some(pref) = preferred_monitor {
                        if cur_screen.as_deref() == Some(pref) {
                            matched_bg = Some(v.clone());
                        }
                    }
                }
                i += 2;
                continue;
            }
        } else if let Some(v) = a.strip_prefix("--bg=") {
            if !v.is_empty() {
                if first_bg.is_none() {
                    first_bg = Some(v.to_string());
                }
                if let Some(pref) = preferred_monitor {
                    if cur_screen.as_deref() == Some(pref) {
                        matched_bg = Some(v.to_string());
                    }
                }
            }
            i += 1;
            continue;
        } else if a == "--dir" {
            if let Some(v) = args.get(i + 1) {
                if !v.is_empty() {
                    dir_val = Some(v.clone());
                }
                i += 2;
                continue;
            }
        } else if let Some(v) = a.strip_prefix("--dir=") {
            if !v.is_empty() {
                dir_val = Some(v.to_string());
            }
            i += 1;
            continue;
        } else if matches!(
            a.as_str(),
            "--fps"
                | "--volume"
                | "--scaling"
                | "--clamping"
                | "--window"
                | "--assets-dir"
                | "--set-property"
                | "--dump-structure"
        ) {
            i += 2;
            continue;
        } else if !a.starts_with('-') && !a.is_empty() {
            last_positional = Some(a.clone());
        }
        i += 1;
    }

    matched_bg.or(first_bg).or(dir_val).or(last_positional)
}

pub fn detect_running_bg(preferred_monitor: Option<&str>) -> Option<String> {
    let entries = fs::read_dir("/proc").ok()?;
    for entry in entries.flatten() {
        let fname = entry.file_name();
        let Some(pid_str) = fname.to_str() else {
            continue;
        };
        if !pid_str.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let cmd_path = entry.path().join("cmdline");
        let Ok(bytes) = fs::read(cmd_path) else {
            continue;
        };
        if bytes.is_empty() {
            continue;
        }
        let args: Vec<String> = bytes
            .split(|&b| b == 0)
            .filter(|s| !s.is_empty())
            .map(|s| String::from_utf8_lossy(s).to_string())
            .collect();
        let Some(argv0) = args.first() else {
            continue;
        };
        let exe_name = Path::new(argv0)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(argv0);
        if exe_name == "linux-wallpaperengine" {
            if let Some(bg) = parse_wpe_cmdline(&args, preferred_monitor) {
                return Some(bg);
            }
        }
    }
    None
}

fn find_in_path(bin: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    for dir in env::split_paths(&path_var) {
        let cand = dir.join(bin);
        if let Ok(meta) = fs::metadata(&cand) {
            if meta.is_file() && (meta.permissions().mode() & 0o111 != 0) {
                return Some(cand);
            }
        }
    }
    None
}

pub fn is_installed() -> bool {
    find_in_path("linux-wallpaperengine").is_some()
}

pub fn hd_cache_path(id: &str) -> PathBuf {
    let cache_base = env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".cache"));
    let sanitized: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    cache_base
        .join("strawhat")
        .join(format!("wpe_hd_{sanitized}.png"))
}

pub fn resolve_preview_for_item(item: &WpeItem) -> Option<PathBuf> {
    let hd = hd_cache_path(&item.id);
    if hd.is_file() {
        return Some(hd);
    }
    if let Some(fp) = &item.file_path {
        if is_supported_image(fp) && fp.is_file() {
            return Some(fp.clone());
        }
    }
    item.preview_path.clone().filter(|p| p.is_file())
}

pub fn extract_hd_frame_if_video(item: &WpeItem) -> Option<PathBuf> {
    let src = item.file_path.as_ref()?;
    if !(item.kind == "video" || is_supported_video(src)) || !src.is_file() {
        return None;
    }
    let out = hd_cache_path(&item.id);
    let src_mtime = fs::metadata(src).ok().and_then(|m| m.modified().ok());
    let out_mtime = fs::metadata(&out).ok().and_then(|m| m.modified().ok());
    if let (Some(sm), Some(om)) = (src_mtime, out_mtime) {
        if om >= sm && out.is_file() {
            return Some(out);
        }
    }
    find_in_path("ffmpeg")?;
    if let Some(parent) = out.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-loglevel",
            "error",
            "-ss",
            "0.5",
            "-i",
            &src.to_string_lossy(),
            "-frames:v",
            "1",
            "-vf",
            "scale=960:-2",
            &out.to_string_lossy(),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()?;
    if status.success() && out.is_file() {
        Some(out)
    } else {
        None
    }
}

pub fn stop_wallpaper() -> Result<(), String> {
    let _ = Command::new("pkill")
        .args(["-x", "linux-wallpaperengine"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    Ok(())
}

fn normalize_wpe_scaling(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "contain" | "fit" | "center" => "fit",
        "stretch" => "stretch",
        _ => "fill",
    }
}

fn bg_for_monitor<'a>(
    default_bg: &'a str,
    monitor_name: &str,
    monitor_idx: usize,
    monitor_bgs: &'a BTreeMap<String, String>,
) -> &'a str {
    if let Some(exact) = monitor_bgs.get(monitor_name).filter(|s| !s.is_empty()) {
        return exact.as_str();
    }
    if let Some((_, val)) = monitor_bgs.iter().nth(monitor_idx) {
        if !val.is_empty() {
            return val.as_str();
        }
    }
    default_bg
}

#[allow(clippy::too_many_arguments)]
pub fn build_lwe_args(
    bg: &str,
    monitors: &[String],
    monitor_bgs: &BTreeMap<String, String>,
    fps: u32,
    volume: u32,
    silent: bool,
    scaling: &str,
    pause_on_fullscreen: bool,
    props: &BTreeMap<String, String>,
    extra_args: &[String],
    assets_dir: Option<&Path>,
) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(assets) = assets_dir {
        args.push("--assets-dir".to_string());
        args.push(assets.to_string_lossy().to_string());
    }
    if fps > 0 {
        args.push("--fps".to_string());
        args.push(fps.to_string());
    }
    if silent || volume == 0 {
        args.push("--silent".to_string());
    } else {
        args.push("--volume".to_string());
        args.push(volume.clamp(0, 100).to_string());
    }
    args.push("--scaling".to_string());
    args.push(normalize_wpe_scaling(scaling).to_string());
    if !pause_on_fullscreen {
        args.push("--no-fullscreen-pause".to_string());
    }
    for (k, v) in props {
        if !k.trim().is_empty() {
            args.push("--set-property".to_string());
            args.push(format!("{k}={v}"));
        }
    }
    let target = find_item(bg)
        .map(|it| it.dir.to_string_lossy().to_string())
        .unwrap_or_else(|| bg.to_string());
    if monitors.is_empty() {
        args.push("--bg".to_string());
        args.push(target);
    } else {
        for (idx, mon) in monitors.iter().enumerate() {
            if !mon.is_empty() {
                let mon_bg = bg_for_monitor(bg, mon, idx, monitor_bgs);
                let mon_target = if mon_bg == bg {
                    target.clone()
                } else {
                    find_item(mon_bg)
                        .map(|it| it.dir.to_string_lossy().to_string())
                        .unwrap_or_else(|| mon_bg.to_string())
                };
                args.push("--screen-root".to_string());
                args.push(mon.clone());
                args.push("--bg".to_string());
                args.push(mon_target);
            }
        }
    }
    for arg in extra_args {
        if !arg.trim().is_empty() {
            args.push(arg.clone());
        }
    }
    args
}

#[allow(clippy::too_many_arguments)]
pub fn apply_wallpaper_plan(
    bg: &str,
    monitors: &[String],
    monitor_bgs: &BTreeMap<String, String>,
    fps: u32,
    volume: u32,
    silent: bool,
    scaling: &str,
    pause_on_fullscreen: bool,
    props: &BTreeMap<String, String>,
    extra_args: &[String],
) -> Result<u32, String> {
    let _ = stop_wallpaper();
    std::thread::sleep(Duration::from_millis(60));

    if !is_installed() {
        return Err(
            "linux-wallpaperengine not found in PATH (install via `strawhat wallpaper install-engine`)"
                .to_string(),
        );
    }

    let assets = find_steam_wpe_assets_dir();
    let args = build_lwe_args(
        bg,
        monitors,
        monitor_bgs,
        fps,
        volume,
        silent,
        scaling,
        pause_on_fullscreen,
        props,
        extra_args,
        assets.as_deref(),
    );
    let mut cmd = Command::new("linux-wallpaperengine");
    cmd.args(&args);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        cmd.pre_exec(|| {
            let _ = rustix::process::setsid();
            Ok(())
        });
    }
    let child = cmd
        .spawn()
        .map_err(|e| format!("failed to launch linux-wallpaperengine: {e}"))?;
    Ok(child.id())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_library_folders_vdf_with_escapes() {
        let vdf = r#"
"libraryfolders"
{
    "0"
    {
        "path" "/home/user/.local/share/Steam"
    }
    "1"
    {
        "path" "/mnt/games/Steam\\Library"
    }
}
"#;
        let libs = parse_library_folders_vdf(vdf);
        assert_eq!(libs.len(), 2);
        assert_eq!(libs[0], PathBuf::from("/home/user/.local/share/Steam"));
        assert_eq!(libs[1], PathBuf::from("/mnt/games/Steam\\Library"));
    }

    #[test]
    fn parses_wpe_cmdline_variants() {
        let a = vec![
            "linux-wallpaperengine".into(),
            "--fps".into(),
            "30".into(),
            "--screen-root".into(),
            "DP-1".into(),
            "--bg".into(),
            "123456789".into(),
            "--screen-root".into(),
            "HDMI-A-1".into(),
            "--bg".into(),
            "987654321".into(),
        ];
        assert_eq!(parse_wpe_cmdline(&a, None), Some("123456789".into()));
        assert_eq!(
            parse_wpe_cmdline(&a, Some("HDMI-A-1")),
            Some("987654321".into())
        );

        let b = vec![
            "linux-wallpaperengine".into(),
            "--silent".into(),
            "--dir=/tmp/wall".into(),
        ];
        assert_eq!(parse_wpe_cmdline(&b, None), Some("/tmp/wall".into()));

        let c = vec![
            "linux-wallpaperengine".into(),
            "--fps".into(),
            "60".into(),
            "55555".into(),
        ];
        assert_eq!(parse_wpe_cmdline(&c, None), Some("55555".into()));
    }

    #[test]
    fn parses_workshop_project_dir_and_properties() {
        let dir = env::temp_dir().join(format!("strawhat-wpe-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("project.json"),
            r#"{
                "title": "Cyber Rain",
                "type": "video",
                "preview": "preview.jpg",
                "file": "scene.mp4",
                "general": {
                    "properties": {
                        "rain": { "type": "bool", "text": "Rain", "value": true },
                        "speed": { "type": "slider", "text": "Speed", "value": 1.5, "min": 0.5, "max": 3.0, "step": 0.5 },
                        "theme": { "type": "combo", "text": "Theme", "value": "dark", "options": [{"label":"Dark","value":"dark"},{"label":"Neon","value":"neon"}] },
                        "header": { "type": "group", "text": "Section" }
                    }
                }
            }"#,
        )
        .unwrap();
        fs::write(dir.join("preview.jpg"), b"jpg").unwrap();
        fs::write(dir.join("scene.mp4"), b"mp4").unwrap();

        let item = parse_project_dir(&dir).unwrap();
        assert_eq!(item.title, "Cyber Rain");
        assert_eq!(item.kind, "video");
        assert_eq!(item.preview_path, Some(dir.join("preview.jpg")));
        assert_eq!(item.file_path, Some(dir.join("scene.mp4")));
        assert_eq!(item.properties.len(), 3);
        assert_eq!(item.properties[0].key, "rain");
        assert_eq!(item.properties[0].kind, WpePropertyKind::Bool);
        assert_eq!(item.properties[1].key, "speed");
        assert_eq!(item.properties[1].kind, WpePropertyKind::Slider);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn builds_linux_wallpaperengine_args() {
        let mut mon_bgs = BTreeMap::new();
        mon_bgs.insert("DP-1".to_string(), "111".to_string());
        mon_bgs.insert("HDMI-A-1".to_string(), "222".to_string());
        let mut props = BTreeMap::new();
        props.insert("rain".to_string(), "1".to_string());
        let extra = vec![
            "--clamping".to_string(),
            "clamp".to_string(),
            "".to_string(),
        ];

        let args = build_lwe_args(
            "111",
            &["DP-1".to_string(), "HDMI-A-1".to_string()],
            &mon_bgs,
            60,
            40,
            false,
            "contain",
            false,
            &props,
            &extra,
            Some(Path::new("/steam/wpe/assets")),
        );
        assert_eq!(
            args,
            vec![
                "--assets-dir",
                "/steam/wpe/assets",
                "--fps",
                "60",
                "--volume",
                "40",
                "--scaling",
                "fit",
                "--no-fullscreen-pause",
                "--set-property",
                "rain=1",
                "--screen-root",
                "DP-1",
                "--bg",
                "111",
                "--screen-root",
                "HDMI-A-1",
                "--bg",
                "222",
                "--clamping",
                "clamp",
            ]
        );

        let silent_args = build_lwe_args(
            "333",
            &[],
            &BTreeMap::new(),
            30,
            50,
            true,
            "fill",
            true,
            &BTreeMap::new(),
            &[],
            None,
        );
        assert_eq!(
            silent_args,
            vec![
                "--fps",
                "30",
                "--silent",
                "--scaling",
                "fill",
                "--bg",
                "333"
            ]
        );
    }

    #[test]
    fn translates_proton_paths_and_parses_steam_config() {
        let install = PathBuf::from("/home/u/.local/share/Steam/steamapps/common/wallpaper_engine");
        assert_eq!(
            map_proton_path_to_linux(
                r"Z:\home\u\.local\share\Steam\steamapps\workshop\content\431960\2918273645\scene.pkg",
                &install
            ),
            Some("2918273645".to_string())
        );
        assert_eq!(
            map_proton_path_to_linux(
                r"C:\Program Files (x86)\Steam\steamapps\workshop\content\431960\111222333\project.json",
                &install
            ),
            Some("111222333".to_string())
        );

        let tmp = env::temp_dir().join(format!("strawhat-wpe-cfg-{}", std::process::id()));
        fs::write(
            &tmp,
            r#"{
                "?installdirectory": "C:/Program Files (x86)/Steam/steamapps/common/wallpaper_engine",
                "proxmox": {
                    "general": {
                        "user": {
                            "fps": 60,
                            "volume": 35,
                            "audiooutput": false,
                            "audiomute": false,
                            "playbackfullscreen": "run",
                            "alignment": "contain"
                        },
                        "wallpaperconfig": {
                            "selectedwallpapers": {
                                "Monitor0": { "file": "Z:/home/u/.local/share/Steam/steamapps/workshop/content/431960/2918273645/project.json" },
                                "Monitor1": { "file": "Z:/home/u/.local/share/Steam/steamapps/workshop/content/431960/111222333/project.json" }
                            }
                        }
                    },
                    "projects": {
                        "Z:/home/u/.local/share/Steam/steamapps/workshop/content/431960/2918273645/project.json": {
                            "properties": { "rain": true, "speed": 2.0 }
                        }
                    }
                }
            }"#,
        )
        .unwrap();
        let st = parse_steam_wpe_config(&tmp, &install).unwrap();
        assert_eq!(st.selected_bg.as_deref(), Some("2918273645"));
        assert_eq!(
            st.monitors.get("Monitor0").map(String::as_str),
            Some("2918273645")
        );
        assert_eq!(
            st.monitors.get("Monitor1").map(String::as_str),
            Some("111222333")
        );
        assert_eq!(st.fps, Some(60));
        assert_eq!(st.volume, Some(35));
        assert_eq!(st.silent, Some(true));
        assert_eq!(st.pause_on_fullscreen, Some(false));
        assert_eq!(st.scaling.as_deref(), Some("fit"));
        assert_eq!(
            st.properties
                .get("2918273645")
                .and_then(|m| m.get("rain"))
                .map(String::as_str),
            Some("true")
        );
        let _ = fs::remove_file(&tmp);
    }
}
