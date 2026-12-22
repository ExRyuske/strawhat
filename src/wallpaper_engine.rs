use crate::config::home_dir;
use serde::Deserialize;
use std::collections::HashSet;
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct WpeItem {
    pub id: String,
    pub dir: PathBuf,
    pub title: String,
    pub kind: String,
    pub preview_path: Option<PathBuf>,
    pub file_path: Option<PathBuf>,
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
                "mp4" | "webm" | "mkv" | "mov"
            )
        })
        .unwrap_or(false)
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

pub fn workshop_dirs() -> Vec<PathBuf> {
    let home = home_dir();
    let steam_roots = [
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".steam/root"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ];
    let mut libs: Vec<PathBuf> = Vec::new();
    for root in steam_roots {
        if root.is_dir() {
            libs.push(root.clone());
            let vdf = root.join("steamapps/libraryfolders.vdf");
            if let Ok(content) = fs::read_to_string(vdf) {
                libs.extend(parse_library_folders_vdf(&content));
            }
        }
    }
    let mut dirs = Vec::new();
    let mut seen = HashSet::new();
    for lib in libs {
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
    Some(WpeItem {
        id,
        dir: dir.to_path_buf(),
        title,
        kind,
        preview_path,
        file_path,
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

pub fn apply_wallpaper(
    bg: &str,
    monitors: &[String],
    fps: u32,
    silent: bool,
    extra_args: &[String],
) -> Result<(), String> {
    if !is_installed() {
        return Err("linux-wallpaperengine not found in PATH".to_string());
    }
    let _ = stop_wallpaper();
    std::thread::sleep(Duration::from_millis(80));
    let target = find_item(bg)
        .map(|it| it.dir.to_string_lossy().to_string())
        .unwrap_or_else(|| bg.to_string());
    let mut cmd = Command::new("linux-wallpaperengine");
    if fps > 0 {
        cmd.args(["--fps", &fps.to_string()]);
    }
    if silent {
        cmd.arg("--silent");
    }
    if monitors.is_empty() {
        cmd.args(["--bg", &target]);
    } else {
        for mon in monitors {
            if !mon.is_empty() {
                cmd.args(["--screen-root", mon, "--bg", &target]);
            }
        }
    }
    for arg in extra_args {
        if !arg.trim().is_empty() {
            cmd.arg(arg);
        }
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        cmd.pre_exec(|| {
            let _ = libc_setsid();
            Ok(())
        });
    }
    cmd.spawn()
        .map_err(|e| format!("failed to launch linux-wallpaperengine: {e}"))?;
    Ok(())
}

fn libc_setsid() -> Result<(), ()> {
    match rustix::process::setsid() {
        Ok(_) => Ok(()),
        Err(_) => Err(()),
    }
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
    fn parses_workshop_project_dir() {
        let dir = env::temp_dir().join(format!("strawhat-wpe-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("project.json"),
            r#"{"title":"Cyber Rain","type":"video","preview":"preview.jpg","file":"scene.mp4"}"#,
        )
        .unwrap();
        fs::write(dir.join("preview.jpg"), b"jpg").unwrap();
        fs::write(dir.join("scene.mp4"), b"mp4").unwrap();

        let item = parse_project_dir(&dir).unwrap();
        assert_eq!(item.title, "Cyber Rain");
        assert_eq!(item.kind, "video");
        assert_eq!(item.preview_path, Some(dir.join("preview.jpg")));
        assert_eq!(item.file_path, Some(dir.join("scene.mp4")));

        let _ = fs::remove_dir_all(&dir);
    }
}
