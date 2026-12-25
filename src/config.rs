use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwitcherHoldMod {
    Alt,
    Super,
    Ctrl,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ShortcutsConfig {
    pub overview: String,
    pub switcher_next: String,
    pub switcher_prev: String,
    pub app_switcher_next: String,
    pub app_switcher_prev: String,
    pub ai_assistant: String,
    pub screenshot_region: String,
    pub screenshot_ocr: String,
    pub close_window: String,
    pub snap_left: String,
    pub snap_right: String,
    pub maximize: String,
    pub minimize_or_restore: String,
}

impl Default for ShortcutsConfig {
    fn default() -> Self {
        Self {
            overview: "SUPER + Super_L".to_string(),
            switcher_next: "ALT + Tab".to_string(),
            switcher_prev: "ALT + SHIFT + Tab".to_string(),
            app_switcher_next: "SUPER + Grave".to_string(),
            app_switcher_prev: "SUPER + SHIFT + Grave".to_string(),
            ai_assistant: "CTRL + Space".to_string(),
            screenshot_region: "SUPER + SHIFT + S".to_string(),
            screenshot_ocr: "SUPER + SHIFT + T".to_string(),
            close_window: "SUPER + Q".to_string(),
            snap_left: "SUPER + Left".to_string(),
            snap_right: "SUPER + Right".to_string(),
            maximize: "SUPER + Up".to_string(),
            minimize_or_restore: "SUPER + Down".to_string(),
        }
    }
}

impl ShortcutsConfig {
    pub fn entries(&self) -> Vec<(&'static str, &'static str, &str)> {
        use crate::i18n::tr;
        vec![
            (
                "switcher_next",
                tr("Переключение окон (вперёд)", "Switch windows (next)"),
                &self.switcher_next,
            ),
            (
                "switcher_prev",
                tr("Переключение окон (назад)", "Switch windows (previous)"),
                &self.switcher_prev,
            ),
            (
                "app_switcher_next",
                tr("Окна одного приложения (вперёд)", "Same-app windows (next)"),
                &self.app_switcher_next,
            ),
            (
                "app_switcher_prev",
                tr(
                    "Окна одного приложения (назад)",
                    "Same-app windows (previous)",
                ),
                &self.app_switcher_prev,
            ),
            (
                "ai_assistant",
                tr("ИИ-ассистент", "AI assistant"),
                &self.ai_assistant,
            ),
            (
                "overview",
                tr("Обзор рабочих столов", "Workspace overview"),
                &self.overview,
            ),
            (
                "close_window",
                tr("Закрыть окно", "Close window"),
                &self.close_window,
            ),
            (
                "screenshot_region",
                tr("Скриншот области", "Region screenshot"),
                &self.screenshot_region,
            ),
            (
                "screenshot_ocr",
                tr("Распознавание текста (OCR)", "Text recognition (OCR)"),
                &self.screenshot_ocr,
            ),
            (
                "snap_left",
                tr("Окно к левому краю", "Snap window left"),
                &self.snap_left,
            ),
            (
                "snap_right",
                tr("Окно к правому краю", "Snap window right"),
                &self.snap_right,
            ),
            (
                "maximize",
                tr("Развернуть окно", "Maximize window"),
                &self.maximize,
            ),
            (
                "minimize_or_restore",
                tr("Свернуть / восстановить", "Minimize / restore"),
                &self.minimize_or_restore,
            ),
        ]
    }

    pub fn set_by_id(&mut self, id: &str, binding: String) -> bool {
        let trimmed = binding.trim().to_string();
        if trimmed.is_empty() {
            return false;
        }
        match id {
            "switcher_next" => self.switcher_next = trimmed,
            "switcher_prev" => self.switcher_prev = trimmed,
            "app_switcher_next" => self.app_switcher_next = trimmed,
            "app_switcher_prev" => self.app_switcher_prev = trimmed,
            "ai_assistant" => self.ai_assistant = trimmed,
            "overview" => self.overview = trimmed,
            "close_window" => self.close_window = trimmed,
            "screenshot_region" => self.screenshot_region = trimmed,
            "screenshot_ocr" => self.screenshot_ocr = trimmed,
            "snap_left" => self.snap_left = trimmed,
            "snap_right" => self.snap_right = trimmed,
            "maximize" => self.maximize = trimmed,
            "minimize_or_restore" => self.minimize_or_restore = trimmed,
            _ => return false,
        }
        true
    }

    pub fn hold_mod_for(binding: &str, default: SwitcherHoldMod) -> SwitcherHoldMod {
        let first = binding
            .split('+')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase();
        match first.as_str() {
            "SUPER" | "META" | "MOD4" => SwitcherHoldMod::Super,
            "CTRL" | "CONTROL" => SwitcherHoldMod::Ctrl,
            "ALT" | "MOD1" => SwitcherHoldMod::Alt,
            _ => default,
        }
    }

    pub fn switcher_hold_mod(&self) -> SwitcherHoldMod {
        Self::hold_mod_for(&self.switcher_next, SwitcherHoldMod::Alt)
    }

    pub fn app_switcher_hold_mod(&self) -> SwitcherHoldMod {
        Self::hold_mod_for(&self.app_switcher_next, SwitcherHoldMod::Super)
    }

    pub fn split_mods_key(binding: &str) -> (Vec<String>, String) {
        let parts: Vec<String> = binding
            .split('+')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(String::from)
            .collect();
        if parts.is_empty() {
            return (Vec::new(), String::new());
        }
        if parts.len() == 1 {
            return (Vec::new(), parts[0].clone());
        }
        (
            parts[..parts.len() - 1].to_vec(),
            parts[parts.len() - 1].clone(),
        )
    }

    fn map_hypr_key(key: &str) -> String {
        if key.eq_ignore_ascii_case("Grave") || key == "`" || key == "~" {
            "code:49".to_string()
        } else {
            key.to_string()
        }
    }

    pub fn format_hypr_lua(binding: &str) -> String {
        let (mods, key) = Self::split_mods_key(binding);
        if key.is_empty() {
            return String::new();
        }
        let k = Self::map_hypr_key(&key);
        if mods.is_empty() {
            k
        } else {
            format!("{} + {k}", mods.join(" + "))
        }
    }

    pub fn format_hypr_conf(binding: &str) -> (String, String) {
        let (mods, key) = Self::split_mods_key(binding);
        (mods.join(" "), Self::map_hypr_key(&key))
    }

    pub fn format_sway(binding: &str) -> String {
        let (mods, key) = Self::split_mods_key(binding);
        let mut out: Vec<String> = mods
            .into_iter()
            .map(|m| match m.to_ascii_uppercase().as_str() {
                "SUPER" | "META" => "Mod4".to_string(),
                "ALT" => "Mod1".to_string(),
                "CTRL" | "CONTROL" => "Control".to_string(),
                "SHIFT" => "Shift".to_string(),
                other => other.to_string(),
            })
            .collect();
        let k = match key.as_str() {
            "Grave" | "`" | "~" => "grave".to_string(),
            "Comma" => "comma".to_string(),
            "Period" => "period".to_string(),
            "Slash" => "slash".to_string(),
            "Minus" => "minus".to_string(),
            "Equal" => "equal".to_string(),
            other if other.len() == 1 => other.to_ascii_lowercase(),
            other => other.to_string(),
        };
        if !k.is_empty() {
            out.push(k);
        }
        out.join("+")
    }

    pub fn format_niri(binding: &str) -> String {
        let (mods, key) = Self::split_mods_key(binding);
        let mut out: Vec<String> = mods
            .into_iter()
            .map(|m| match m.to_ascii_uppercase().as_str() {
                "SUPER" | "META" => "Mod".to_string(),
                "ALT" => "Alt".to_string(),
                "CTRL" | "CONTROL" => "Ctrl".to_string(),
                "SHIFT" => "Shift".to_string(),
                other => other.to_string(),
            })
            .collect();
        if !key.is_empty() {
            out.push(key);
        }
        out.join("+")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct WallpaperEngineConfig {
    pub enabled: bool,
    pub bg: String,
    pub fps: u32,
    pub volume: u32,
    pub silent: bool,
    pub scaling: String,
    pub pause_on_fullscreen: bool,
    pub sync_steam_ui: bool,
    pub properties: BTreeMap<String, BTreeMap<String, String>>,
    pub monitors: BTreeMap<String, String>,
    pub extra_args: Vec<String>,
}

impl Default for WallpaperEngineConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bg: String::new(),
            fps: 30,
            volume: 50,
            silent: true,
            scaling: "fill".to_string(),
            pause_on_fullscreen: true,
            sync_steam_ui: true,
            properties: BTreeMap::new(),
            monitors: BTreeMap::new(),
            extra_args: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AiConfig {
    pub provider: String,
    pub model: String,
    pub base_url: String,
    pub api_key: String,
    pub custom_cli_cmd: String,
    pub computer_use_enabled: bool,
    pub restore_cursor: bool,
    pub allow_shell_tool: bool,
    pub max_steps: u32,
    pub screenshot_max_width: u32,
    pub hud_text_enabled: bool,
    pub voice_enabled: bool,
    pub wake_word_enabled: bool,
    pub wake_words: Vec<String>,
    pub stt_backend: String,
    pub stt_api_url: String,
    pub stt_api_key: String,
    pub stt_model: String,
    pub system_prompt: String,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            provider: "openai".to_string(),
            model: "gpt-4o".to_string(),
            base_url: String::new(),
            api_key: String::new(),
            custom_cli_cmd: String::new(),
            computer_use_enabled: true,
            restore_cursor: true,
            allow_shell_tool: false,
            max_steps: 12,
            screenshot_max_width: 1280,
            hud_text_enabled: true,
            voice_enabled: false,
            wake_word_enabled: true,
            wake_words: vec![
                "strawhat".to_string(),
                "страухат".to_string(),
                "строухэт".to_string(),
                "шляпа".to_string(),
                "ассистент".to_string(),
                "эй ассистент".to_string(),
            ],
            stt_backend: "gigaam-v4".to_string(),
            stt_api_url: String::new(),
            stt_api_key: String::new(),
            stt_model: "whisper-1".to_string(),
            system_prompt: String::new(),
        }
    }
}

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
    pub csd_skip_classes: Vec<String>,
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
    pub opaque_windows: bool,
    pub focus_on_activate: bool,
    pub language: String,
    pub wallpaper_engine: WallpaperEngineConfig,
    pub ai: AiConfig,
    pub shortcuts: ShortcutsConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            double_tap_ms: 450,
            animation_ms: 125,
            zoom_step: 1.18,
            zoom_max: 6.0,
            screenshot_dir: None,
            show_notifications: true,
            window_mode: "floating".to_string(),
            window_titlebar: true,
            csd_skip_classes: Vec::new(),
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
            opaque_windows: true,
            focus_on_activate: true,
            language: "auto".to_string(),
            wallpaper_engine: WallpaperEngineConfig::default(),
            ai: AiConfig::default(),
            shortcuts: ShortcutsConfig::default(),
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

    pub fn toggle_items(&self) -> Vec<(&'static str, &'static str, bool)> {
        use crate::i18n::tr;
        vec![
            (
                "floating_mode",
                tr(
                    "Плавающие окна (режим Windows)",
                    "Floating windows (Windows mode)",
                ),
                self.window_mode.eq_ignore_ascii_case("floating"),
            ),
            (
                "window_titlebar",
                tr(
                    "Заголовки окон (кнопки управления)",
                    "Window titlebars (window buttons)",
                ),
                self.window_titlebar,
            ),
            (
                "opaque_windows",
                tr("Отключить прозрачность окон", "Disable window transparency"),
                self.opaque_windows,
            ),
            (
                "focus_on_activate",
                tr(
                    "Поднимать окна при открытии файлов",
                    "Focus & raise apps on activation",
                ),
                self.focus_on_activate,
            ),
            (
                "dock_enabled",
                tr("Нижняя панель (док)", "Bottom dock"),
                self.dock_enabled,
            ),
            (
                "dock_autohide",
                tr("Автоскрытие нижней панели", "Dock auto-hide"),
                self.dock_autohide,
            ),
            (
                "follow_system_theme",
                tr("Системная тема и акцент", "Follow system theme & accent"),
                self.follow_system_theme,
            ),
            (
                "show_notifications",
                tr(
                    "Уведомления скриншотов и OCR",
                    "Screenshot & OCR notifications",
                ),
                self.show_notifications,
            ),
        ]
    }

    pub fn toggle_by_id(&mut self, id: &str) -> Option<bool> {
        match id {
            "floating_mode" => {
                let next_floating = !self.window_mode.eq_ignore_ascii_case("floating");
                self.window_mode = if next_floating {
                    "floating".to_string()
                } else {
                    "tiling".to_string()
                };
                Some(next_floating)
            }
            "window_titlebar" => {
                self.window_titlebar = !self.window_titlebar;
                Some(self.window_titlebar)
            }
            "opaque_windows" => {
                self.opaque_windows = !self.opaque_windows;
                Some(self.opaque_windows)
            }
            "focus_on_activate" => {
                self.focus_on_activate = !self.focus_on_activate;
                Some(self.focus_on_activate)
            }
            "dock_enabled" => {
                self.dock_enabled = !self.dock_enabled;
                Some(self.dock_enabled)
            }
            "dock_autohide" => {
                self.dock_autohide = !self.dock_autohide;
                Some(self.dock_autohide)
            }
            "follow_system_theme" => {
                self.follow_system_theme = !self.follow_system_theme;
                Some(self.follow_system_theme)
            }
            "show_notifications" => {
                self.show_notifications = !self.show_notifications;
                Some(self.show_notifications)
            }
            _ => None,
        }
    }

    pub fn reset_general_defaults(&mut self) {
        let def = Self::default();
        self.language = def.language;
        self.window_mode = def.window_mode;
        self.window_titlebar = def.window_titlebar;
        self.opaque_windows = def.opaque_windows;
        self.focus_on_activate = def.focus_on_activate;
        self.dock_enabled = def.dock_enabled;
        self.dock_autohide = def.dock_autohide;
        self.follow_system_theme = def.follow_system_theme;
        self.show_notifications = def.show_notifications;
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
        assert_eq!(cfg.animation_ms, 125);
        assert!(cfg.zoom_step > 1.0 && cfg.zoom_step < 2.0);
        assert!(cfg.zoom_max >= 2.0);
        assert!(cfg.show_notifications);
        assert!(cfg.dock_autohide);
    }

    #[test]
    fn partial_json_keeps_defaults() {
        let cfg: Config = serde_json::from_str(r#"{"double_tap_ms": 300}"#).unwrap();
        assert_eq!(cfg.double_tap_ms, 300);
        assert_eq!(cfg.animation_ms, 125);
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

    #[test]
    fn shortcuts_defaults_and_formatting() {
        let mut sc = ShortcutsConfig::default();
        assert_eq!(sc.switcher_next, "ALT + Tab");
        assert_eq!(sc.switcher_prev, "ALT + SHIFT + Tab");
        assert_eq!(sc.switcher_hold_mod(), SwitcherHoldMod::Alt);
        assert_eq!(
            ShortcutsConfig::format_hypr_conf(&sc.switcher_prev),
            ("ALT SHIFT".to_string(), "Tab".to_string())
        );
        assert_eq!(ShortcutsConfig::format_sway(&sc.close_window), "Mod4+q");
        assert_eq!(ShortcutsConfig::format_niri(&sc.switcher_next), "Alt+Tab");
        assert!(sc.set_by_id("switcher_next", "SUPER + Tab".to_string()));
        assert_eq!(sc.switcher_hold_mod(), SwitcherHoldMod::Super);
    }

    #[test]
    fn general_toggles_and_reset_work() {
        let mut cfg = Config::default();
        let items = cfg.toggle_items();
        assert_eq!(items.len(), 8);
        assert!(cfg.opaque_windows);
        assert!(cfg.focus_on_activate);

        assert_eq!(cfg.toggle_by_id("floating_mode"), Some(false));
        assert_eq!(cfg.window_mode, "tiling");
        assert_eq!(cfg.toggle_by_id("opaque_windows"), Some(false));
        assert!(!cfg.opaque_windows);
        assert_eq!(cfg.toggle_by_id("focus_on_activate"), Some(false));
        assert!(!cfg.focus_on_activate);
        assert_eq!(cfg.toggle_by_id("unknown"), None);

        cfg.language = "en".to_string();
        cfg.pinned_apps = vec!["keep-me".to_string()];
        cfg.reset_general_defaults();
        assert_eq!(cfg.language, "auto");
        assert_eq!(cfg.window_mode, "floating");
        assert!(cfg.opaque_windows);
        assert!(cfg.focus_on_activate);
        assert_eq!(cfg.pinned_apps, vec!["keep-me".to_string()]);
    }
}
