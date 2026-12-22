use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub double_tap_ms: u64,
    pub animation_ms: u64,
    pub zoom_step: f64,
    pub zoom_max: f64,
    pub screenshot_dir: Option<PathBuf>,
    pub show_notifications: bool,
    pub window_mode: String,
    pub window_titlebar: bool,
    pub wallpaper_path: Option<PathBuf>,
    pub snap_gap: i32,
    pub ocr_langs: String,
    pub dock_enabled: bool,
    pub dock_autohide: bool,
    pub pinned_apps: Vec<String>,
    pub dock_pinned_initialized: bool,
    pub hidden_apps: Vec<String>,
    pub ui_scale: Option<f32>,
    pub follow_system_theme: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            double_tap_ms: 450,
            animation_ms: 170,
            zoom_step: 1.18,
            zoom_max: 6.0,
            screenshot_dir: None,
            show_notifications: true,
            window_mode: "floating".to_string(),
            window_titlebar: true,
            wallpaper_path: None,
            snap_gap: 4,
            ocr_langs: "auto".to_string(),
            dock_enabled: true,
            dock_autohide: true,
            pinned_apps: Vec::new(),
            dock_pinned_initialized: false,
            hidden_apps: Vec::new(),
            ui_scale: None,
            follow_system_theme: true,
        }
    }
}

pub fn ocr_models_dir() -> PathBuf {
    if let Ok(xdg) = env::var("XDG_DATA_HOME") {
        if !xdg.is_empty() {
            return PathBuf::from(xdg).join("strawhat").join("ocr");
        }
    }
    home_dir()
        .join(".local")
        .join("share")
        .join("strawhat")
        .join("ocr")
}

impl Config {
    pub fn config_path() -> PathBuf {
        if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return PathBuf::from(xdg).join("strawhat").join("config.json");
            }
        }
        home_dir()
            .join(".config")
            .join("strawhat")
            .join("config.json")
    }

    pub fn load() -> Self {
        let path = Self::config_path();
        let Ok(content) = fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&content).unwrap_or_else(|err| {
            eprintln!(
                "strawhat: warning: failed to parse {}: {err}; using defaults",
                path.display()
            );
            Self::default()
        })
    }

    pub fn save(&self) -> Result<(), String> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create config dir {}: {e}", parent.display()))?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("failed to serialize config: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, format!("{json}\n"))
            .map_err(|e| format!("failed to write {}: {e}", tmp.display()))?;
        fs::rename(&tmp, &path)
            .map_err(|e| format!("failed to finalize {}: {e}", path.display()))?;
        Ok(())
    }

    pub fn is_pinned(&self, app_id: &str) -> bool {
        let needle = app_id.trim().to_lowercase();
        !needle.is_empty()
            && self
                .pinned_apps
                .iter()
                .any(|p| p.trim().to_lowercase() == needle)
    }

    pub fn toggle_pin(&mut self, app_id: &str) -> bool {
        let needle = app_id.trim().to_lowercase();
        if needle.is_empty() {
            return false;
        }
        self.dock_pinned_initialized = true;
        let pinned = if let Some(pos) = self
            .pinned_apps
            .iter()
            .position(|p| p.trim().to_lowercase() == needle)
        {
            self.pinned_apps.remove(pos);
            false
        } else {
            self.pinned_apps.push(app_id.trim().to_string());
            true
        };
        let _ = self.save();
        pinned
    }

    pub fn move_or_insert_pinned(&mut self, app_id: &str, target_idx: usize) {
        let trimmed = app_id.trim();
        let needle = trimmed.to_lowercase();
        if needle.is_empty() {
            return;
        }
        self.dock_pinned_initialized = true;
        self.pinned_apps
            .retain(|p| p.trim().to_lowercase() != needle);
        let idx = target_idx.min(self.pinned_apps.len());
        self.pinned_apps.insert(idx, trimmed.to_string());
        let _ = self.save();
    }

    #[cfg(test)]
    pub fn is_hidden(&self, desktop_id: &str) -> bool {
        let needle = desktop_id.trim().to_lowercase();
        !needle.is_empty()
            && self
                .hidden_apps
                .iter()
                .any(|h| h.trim().to_lowercase() == needle)
    }

    pub fn toggle_hidden(&mut self, desktop_id: &str) -> bool {
        let trimmed = desktop_id.trim();
        let needle = trimmed.to_lowercase();
        if needle.is_empty() {
            return false;
        }
        let hidden = if let Some(pos) = self
            .hidden_apps
            .iter()
            .position(|h| h.trim().to_lowercase() == needle)
        {
            self.hidden_apps.remove(pos);
            false
        } else {
            self.hidden_apps.push(trimmed.to_string());
            true
        };
        let _ = self.save();
        hidden
    }

    pub fn resolved_screenshot_dir(&self) -> PathBuf {
        if let Some(dir) = &self.screenshot_dir {
            return expand_tilde(dir);
        }
        if let Some(pics) = read_xdg_user_dir("XDG_PICTURES_DIR") {
            return pics.join("Screenshots");
        }
        home_dir().join("Pictures").join("Screenshots")
    }
}

pub fn home_dir() -> PathBuf {
    env::var_os("HOME")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
}

pub fn expand_tilde(path: &std::path::Path) -> PathBuf {
    let s = path.to_string_lossy();
    if s == "~" {
        return home_dir();
    }
    if let Some(rest) = s.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    path.to_path_buf()
}

fn read_xdg_user_dir(key: &str) -> Option<PathBuf> {
    let user_dirs = env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".config"))
        .join("user-dirs.dirs");
    let content = fs::read_to_string(user_dirs).ok()?;
    let prefix = format!("{key}=");
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            continue;
        }
        if let Some(val) = trimmed.strip_prefix(&prefix) {
            let unquoted = val.trim().trim_matches('"');
            if unquoted.is_empty() {
                return None;
            }
            let home = home_dir();
            let expanded = unquoted.replace("$HOME", &home.to_string_lossy());
            let pb = PathBuf::from(expanded);
            if pb != home {
                return Some(pb);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_sanity() {
        let cfg = Config::default();
        assert_eq!(cfg.double_tap_ms, 450);
        assert_eq!(cfg.animation_ms, 170);
        assert!(cfg.zoom_step > 1.0 && cfg.zoom_step < 2.0);
        assert!(cfg.zoom_max >= 2.0);
        assert!(cfg.show_notifications);
        assert!(cfg.dock_autohide);
    }

    #[test]
    fn partial_json_keeps_defaults() {
        let cfg: Config = serde_json::from_str(r#"{"double_tap_ms": 300}"#).unwrap();
        assert_eq!(cfg.double_tap_ms, 300);
        assert_eq!(cfg.animation_ms, 170);
        assert_eq!(cfg.zoom_max, 6.0);
        assert!(cfg.dock_autohide);
        assert!(cfg.hidden_apps.is_empty());
        assert!(cfg.ui_scale.is_none());
    }

    #[test]
    fn hidden_apps_and_pin_reorder_work() {
        let mut cfg = Config {
            pinned_apps: vec!["a".into(), "b".into(), "c".into()],
            ..Config::default()
        };
        assert!(!cfg.is_hidden("foo.desktop"));
        assert!(cfg.toggle_hidden("foo.desktop"));
        assert!(cfg.is_hidden("FOO.DESKTOP"));
        assert!(!cfg.toggle_hidden("foo.desktop"));
        assert!(!cfg.is_hidden("foo.desktop"));

        cfg.move_or_insert_pinned("c", 0);
        assert_eq!(cfg.pinned_apps, vec!["c", "a", "b"]);
        cfg.move_or_insert_pinned("d", 1);
        assert_eq!(cfg.pinned_apps, vec!["c", "d", "a", "b"]);
    }
}
