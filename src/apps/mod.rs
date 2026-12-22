pub mod icons;

use crate::config::home_dir;
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

#[derive(Debug, Clone)]
pub struct DesktopApp {
    pub desktop_id: String,
    pub name: String,
    pub name_en: String,
    pub generic_name: String,
    pub comment: String,
    pub keywords: Vec<String>,
    pub exec: String,
    pub exec_bin: String,
    pub icon: Option<String>,
    pub terminal: bool,
    pub startup_wm_class: Option<String>,
}

pub struct AppRegistry {
    apps: Vec<DesktopApp>,
    last_mtimes: HashMap<PathBuf, SystemTime>,
    lang: String,
}

impl AppRegistry {
    pub fn new() -> Self {
        let lang = detect_lang_prefix();
        let mut reg = Self {
            apps: Vec::new(),
            last_mtimes: HashMap::new(),
            lang,
        };
        reg.refresh_if_needed();
        reg
    }

    pub fn apps(&self) -> &[DesktopApp] {
        &self.apps
    }

    pub fn refresh_if_needed(&mut self) {
        let dirs = app_dirs();
        let mut changed = self.apps.is_empty();
        let mut new_mtimes = HashMap::new();
        for dir in &dirs {
            if let Ok(meta) = fs::metadata(dir) {
                if let Ok(mtime) = meta.modified() {
                    if self.last_mtimes.get(dir) != Some(&mtime) {
                        changed = true;
                    }
                    new_mtimes.insert(dir.clone(), mtime);
                }
            } else if self.last_mtimes.contains_key(dir) {
                changed = true;
            }
        }
        if !changed && new_mtimes.len() == self.last_mtimes.len() {
            return;
        }
        self.last_mtimes = new_mtimes;
        self.apps = scan_desktop_apps(&dirs, &self.lang);
    }

    pub fn search(&self, query: &str) -> Vec<(i32, &DesktopApp)> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return self.apps.iter().map(|a| (0, a)).collect();
        }
        let mut results: Vec<(i32, &DesktopApp)> = self
            .apps
            .iter()
            .filter_map(|app| score_app(app, &q).map(|s| (s, app)))
            .collect();
        results.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase()))
        });
        results
    }

    pub fn find_by_id(&self, id: &str) -> Option<&DesktopApp> {
        let needle = id.trim().to_lowercase();
        if needle.is_empty() {
            return None;
        }
        if let Some(app) = self
            .apps
            .iter()
            .find(|a| a.desktop_id.to_lowercase() == needle)
        {
            return Some(app);
        }
        self.find_for_window(id)
    }

    pub fn find_for_window(&self, app_id: &str) -> Option<&DesktopApp> {
        if app_id.is_empty() {
            return None;
        }
        let needle = app_id.to_lowercase();
        for app in &self.apps {
            if let Some(wm) = &app.startup_wm_class {
                if wm.to_lowercase() == needle {
                    return Some(app);
                }
            }
            if app.desktop_id.to_lowercase() == needle {
                return Some(app);
            }
        }
        let short = needle.rsplit('.').next().unwrap_or(&needle);
        for app in &self.apps {
            if app.exec_bin.to_lowercase() == needle || app.exec_bin.to_lowercase() == short {
                return Some(app);
            }
            let did = app.desktop_id.to_lowercase();
            if did.ends_with(&format!(".{short}")) || did == short {
                return Some(app);
            }
            if app.name_en.to_lowercase() == needle || app.name.to_lowercase() == needle {
                return Some(app);
            }
        }
        let first_tok = needle.split('-').next().unwrap_or(&needle);
        if first_tok.len() >= 3 {
            for app in &self.apps {
                if app.exec_bin.to_lowercase().contains(first_tok)
                    || app.desktop_id.to_lowercase().contains(first_tok)
                {
                    return Some(app);
                }
            }
        }
        None
    }

    pub fn icon_name_for_window(&self, app_id: &str) -> Option<&str> {
        self.find_for_window(app_id).and_then(|a| a.icon.as_deref())
    }
}

fn detect_lang_prefix() -> String {
    for var in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(val) = env::var(var) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && trimmed != "C" && trimmed != "POSIX" {
                let base = trimmed
                    .split('.')
                    .next()
                    .unwrap_or(trimmed)
                    .split('_')
                    .next()
                    .unwrap_or(trimmed);
                if !base.is_empty() {
                    return base.to_lowercase();
                }
            }
        }
    }
    "en".to_string()
}

pub fn app_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let data_home = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home_dir().join(".local/share"));
    dirs.push(data_home.join("applications"));

    let data_dirs = env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_string());
    for part in data_dirs.split(':') {
        if !part.is_empty() {
            dirs.push(PathBuf::from(part).join("applications"));
        }
    }

    dirs.push(home_dir().join(".local/share/flatpak/exports/share/applications"));
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share/applications"));

    let mut seen = HashSet::new();
    dirs.retain(|d| seen.insert(d.clone()));
    dirs
}

fn scan_desktop_apps(dirs: &[PathBuf], lang: &str) -> Vec<DesktopApp> {
    let mut seen_ids = HashSet::new();
    let mut apps = Vec::new();

    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("desktop"))
            .collect();
        paths.sort();

        for path in paths {
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let desktop_id = stem.to_string();
            if !seen_ids.insert(desktop_id.clone()) {
                continue;
            }
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            if let Some(app) = parse_desktop_entry(&desktop_id, &content, lang) {
                apps.push(app);
            }
        }
    }

    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

pub fn parse_desktop_entry(desktop_id: &str, content: &str, lang: &str) -> Option<DesktopApp> {
    let mut in_main = false;
    let mut entry_type = None;
    let mut no_display = false;
    let mut hidden = false;
    let mut name_default = None;
    let mut name_loc = None;
    let mut generic_default = None;
    let mut generic_loc = None;
    let mut comment_default = None;
    let mut comment_loc = None;
    let mut keywords_default = String::new();
    let mut keywords_loc = String::new();
    let mut exec = None;
    let mut icon = None;
    let mut terminal = false;
    let mut startup_wm_class = None;

    let name_loc_key = format!("Name[{lang}]");
    let generic_loc_key = format!("GenericName[{lang}]");
    let comment_loc_key = format!("Comment[{lang}]");
    let keywords_loc_key = format!("Keywords[{lang}]");

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        if key == "Type" {
            entry_type = Some(val.to_string());
        } else if key == "NoDisplay" {
            no_display = val.eq_ignore_ascii_case("true");
        } else if key == "Hidden" {
            hidden = val.eq_ignore_ascii_case("true");
        } else if key == "Name" {
            name_default = Some(val.to_string());
        } else if key == name_loc_key || (name_loc.is_none() && key == "Name[ru]" && lang == "ru") {
            name_loc = Some(val.to_string());
        } else if key == "GenericName" {
            generic_default = Some(val.to_string());
        } else if key == generic_loc_key {
            generic_loc = Some(val.to_string());
        } else if key == "Comment" {
            comment_default = Some(val.to_string());
        } else if key == comment_loc_key {
            comment_loc = Some(val.to_string());
        } else if key == "Keywords" {
            keywords_default = val.to_string();
        } else if key == keywords_loc_key {
            keywords_loc = val.to_string();
        } else if key == "Exec" {
            exec = Some(val.to_string());
        } else if key == "Icon" && !val.is_empty() {
            icon = Some(val.to_string());
        } else if key == "Terminal" {
            terminal = val.eq_ignore_ascii_case("true");
        } else if key == "StartupWMClass" && !val.is_empty() {
            startup_wm_class = Some(val.to_string());
        }
    }

    if entry_type.as_deref() != Some("Application") || no_display || hidden {
        return None;
    }
    let exec_str = exec?;
    if exec_str.is_empty() {
        return None;
    }
    let name_en = name_default
        .clone()
        .unwrap_or_else(|| desktop_id.to_string());
    let name = name_loc.unwrap_or_else(|| name_en.clone());

    let mut keywords = Vec::new();
    for src in [keywords_default.as_str(), keywords_loc.as_str()] {
        for kw in src.split(';') {
            let trimmed = kw.trim();
            if !trimmed.is_empty() {
                keywords.push(trimmed.to_string());
            }
        }
    }

    let args = parse_exec_args(&exec_str);
    let exec_bin = args
        .first()
        .map(|s| {
            Path::new(s)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| s.clone())
        })
        .unwrap_or_default();

    Some(DesktopApp {
        desktop_id: desktop_id.to_string(),
        name,
        name_en,
        generic_name: generic_loc.or(generic_default).unwrap_or_default(),
        comment: comment_loc.or(comment_default).unwrap_or_default(),
        keywords,
        exec: exec_str,
        exec_bin,
        icon,
        terminal,
        startup_wm_class,
    })
}

pub fn parse_exec_args(exec: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escape = false;

    for ch in exec.chars() {
        if escape {
            cur.push(ch);
            escape = false;
            continue;
        }
        match quote {
            Some(q) => {
                if ch == '\\' && q == '"' {
                    escape = true;
                } else if ch == q {
                    quote = None;
                } else {
                    cur.push(ch);
                }
            }
            None => match ch {
                '\\' => escape = true,
                '"' | '\'' => quote = Some(ch),
                c if c.is_whitespace() => {
                    if !cur.is_empty() {
                        args.push(std::mem::take(&mut cur));
                    }
                }
                c => cur.push(c),
            },
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }

    // Strip Freedesktop Exec field codes (%u, %U, %f, %F, %i, %c, %k, etc.), keeping literal %%
    args.into_iter()
        .filter_map(|arg| {
            if matches!(
                arg.as_str(),
                "%f" | "%F"
                    | "%u"
                    | "%U"
                    | "%d"
                    | "%D"
                    | "%n"
                    | "%N"
                    | "%i"
                    | "%c"
                    | "%k"
                    | "%v"
                    | "%m"
            ) {
                None
            } else {
                Some(arg.replace("%%", "%"))
            }
        })
        .collect()
}

pub fn score_app(app: &DesktopApp, query_lower: &str) -> Option<i32> {
    if query_lower.is_empty() {
        return Some(0);
    }
    let name_l = app.name.to_lowercase();
    let name_en_l = app.name_en.to_lowercase();
    let generic_l = app.generic_name.to_lowercase();
    let bin_l = app.exec_bin.to_lowercase();
    let wm_l = app.startup_wm_class.as_deref().unwrap_or("").to_lowercase();
    let comment_l = app.comment.to_lowercase();

    if name_l == query_lower || name_en_l == query_lower {
        return Some(1000);
    }
    if name_l.starts_with(query_lower) || name_en_l.starts_with(query_lower) {
        return Some(850 - (name_l.len().min(60) as i32));
    }
    if name_l
        .split_whitespace()
        .any(|w| w.starts_with(query_lower))
        || name_en_l
            .split_whitespace()
            .any(|w| w.starts_with(query_lower))
    {
        return Some(720);
    }
    if bin_l == query_lower || wm_l == query_lower {
        return Some(700);
    }
    if bin_l.starts_with(query_lower) || wm_l.starts_with(query_lower) {
        return Some(640);
    }
    if name_l.contains(query_lower) || name_en_l.contains(query_lower) {
        return Some(560);
    }
    if generic_l.contains(query_lower) {
        return Some(480);
    }
    if app
        .keywords
        .iter()
        .any(|kw| kw.to_lowercase().contains(query_lower))
    {
        return Some(440);
    }
    if bin_l.contains(query_lower) || wm_l.contains(query_lower) {
        return Some(380);
    }
    if comment_l.contains(query_lower) {
        return Some(280);
    }
    if let Some(sub) = fuzzy_subsequence(&name_l, query_lower)
        .or_else(|| fuzzy_subsequence(&name_en_l, query_lower))
    {
        return Some(120 + sub);
    }
    None
}

pub fn score_window(title: &str, app_id: &str, query_lower: &str) -> Option<i32> {
    if query_lower.is_empty() {
        return Some(0);
    }
    let title_l = title.to_lowercase();
    let app_l = app_id.to_lowercase();
    if title_l.starts_with(query_lower) || app_l.starts_with(query_lower) {
        return Some(900);
    }
    if title_l.contains(query_lower) {
        return Some(680);
    }
    if app_l.contains(query_lower) {
        return Some(620);
    }
    fuzzy_subsequence(&title_l, query_lower).map(|s| 150 + s)
}

fn fuzzy_subsequence(haystack: &str, needle: &str) -> Option<i32> {
    let mut h_chars = haystack.chars().enumerate();
    let mut score = 0i32;
    let mut prev_idx: Option<usize> = None;
    for nc in needle.chars() {
        let found = h_chars.find(|(_, hc)| *hc == nc)?;
        if let Some(pi) = prev_idx {
            if found.0 == pi + 1 {
                score += 12;
            } else {
                score += 2;
            }
        } else {
            score += 6;
        }
        prev_idx = Some(found.0);
    }
    Some(score.min(100))
}

pub fn launch_app(app: &DesktopApp) -> Result<(), String> {
    let args = parse_exec_args(&app.exec);
    if args.is_empty() {
        return Err(format!("empty Exec for {}", app.name));
    }
    let mut cmd = if app.terminal {
        let term = find_terminal();
        let mut c = Command::new(&term);
        if term.contains("gnome-terminal") {
            c.arg("--");
        } else {
            c.arg("-e");
        }
        c.args(&args);
        c
    } else {
        let mut c = Command::new(&args[0]);
        c.args(&args[1..]);
        c
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // Detach into its own session so launched apps outlive strawhat.
    unsafe {
        cmd.pre_exec(|| {
            let _ = rustix::process::setsid();
            Ok(())
        });
    }
    cmd.spawn()
        .map_err(|e| format!("failed to launch '{}': {e}", app.name))?;
    Ok(())
}

fn find_terminal() -> String {
    if let Ok(term) = env::var("TERMINAL") {
        if !term.is_empty() {
            return term;
        }
    }
    for cand in [
        "alacritty",
        "kitty",
        "foot",
        "wezterm",
        "ghostty",
        "gnome-terminal",
        "konsole",
        "xterm",
    ] {
        if which_exists(cand) {
            return cand.to_string();
        }
    }
    "xterm".to_string()
}

fn which_exists(bin: &str) -> bool {
    let Ok(path_var) = env::var("PATH") else {
        return false;
    };
    path_var
        .split(':')
        .any(|dir| !dir.is_empty() && Path::new(dir).join(bin).is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cyrillic_desktop_entry_and_strips_exec_codes() {
        let sample = r#"
[Desktop Entry]
Type=Application
Name=Web Browser
Name[ru]=Веб-браузер
GenericName=Browser
Keywords=internet;web;
Keywords[ru]=интернет;браузер;
Exec=/usr/bin/brave --new-window %U
Icon=brave-browser
StartupWMClass=brave-browser
Terminal=false
"#;
        let app = parse_desktop_entry("brave-browser", sample, "ru").unwrap();
        assert_eq!(app.name, "Веб-браузер");
        assert_eq!(app.name_en, "Web Browser");
        assert_eq!(app.exec_bin, "brave");
        assert_eq!(app.startup_wm_class.as_deref(), Some("brave-browser"));
        assert!(score_app(&app, "брауз").unwrap() > 0);
        assert!(score_app(&app, "веб").unwrap() > 700);
        assert!(score_app(&app, "brave").unwrap() > 0);
        assert_eq!(
            parse_exec_args("/usr/bin/foo \"hello world\" %F %u %%"),
            vec!["/usr/bin/foo", "hello world", "%"]
        );
    }

    #[test]
    fn skips_nodisplay_and_hidden() {
        let hidden = "[Desktop Entry]\nType=Application\nName=Hidden\nExec=foo\nNoDisplay=true\n";
        assert!(parse_desktop_entry("hidden", hidden, "en").is_none());
        let h2 = "[Desktop Entry]\nType=Application\nName=H2\nExec=foo\nHidden=true\n";
        assert!(parse_desktop_entry("h2", h2, "en").is_none());
    }
}
