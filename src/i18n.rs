use std::env;
use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    En,
    Ru,
}

static ACTIVE_LANG: AtomicU8 = AtomicU8::new(0);

pub fn parse_lang_pref(pref: &str) -> Option<Lang> {
    match pref.trim().to_ascii_lowercase().as_str() {
        "ru" | "rus" | "russian" => Some(Lang::Ru),
        "en" | "eng" | "english" => Some(Lang::En),
        _ => None,
    }
}

pub fn detect_env_lang() -> Lang {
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
                if base.eq_ignore_ascii_case("ru") {
                    return Lang::Ru;
                }
                if !base.is_empty() {
                    return Lang::En;
                }
            }
        }
    }
    Lang::En
}

pub fn set_language(pref: &str) {
    let lang = parse_lang_pref(pref).unwrap_or_else(detect_env_lang);
    let code = match lang {
        Lang::En => 1,
        Lang::Ru => 2,
    };
    ACTIVE_LANG.store(code, Ordering::Relaxed);
}

pub fn current() -> Lang {
    match ACTIVE_LANG.load(Ordering::Relaxed) {
        1 => Lang::En,
        2 => Lang::Ru,
        _ => detect_env_lang(),
    }
}

pub fn app_lang_code() -> &'static str {
    match current() {
        Lang::Ru => "ru",
        Lang::En => "en",
    }
}

pub fn tr_for(lang: Lang, ru: &'static str, en: &'static str) -> &'static str {
    match lang {
        Lang::Ru => ru,
        Lang::En => en,
    }
}

pub fn tr(ru: &'static str, en: &'static str) -> &'static str {
    tr_for(current(), ru, en)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_translate_variants() {
        assert_eq!(parse_lang_pref("ru"), Some(Lang::Ru));
        assert_eq!(parse_lang_pref("RU"), Some(Lang::Ru));
        assert_eq!(parse_lang_pref("russian"), Some(Lang::Ru));
        assert_eq!(parse_lang_pref("en"), Some(Lang::En));
        assert_eq!(parse_lang_pref("English"), Some(Lang::En));
        assert_eq!(parse_lang_pref("auto"), None);
        assert_eq!(parse_lang_pref(""), None);

        assert_eq!(tr_for(Lang::Ru, "Настройки", "Settings"), "Настройки");
        assert_eq!(tr_for(Lang::En, "Настройки", "Settings"), "Settings");
    }
}
