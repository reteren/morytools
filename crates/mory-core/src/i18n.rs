//! The few strings Rust shows itself: the Explorer menu and the quick-action
//! window and notification (docs/ARCHITECTURE.md, "i18n").
//!
//! They come from the same locale files the interface uses
//! (`src/lib/i18n/locales/*.json`), compiled in, so a language never has two
//! translations. `"system"` resolves against the Windows display languages the
//! same way the frontend does: the first one whose primary subtag ships,
//! otherwise English.

use std::collections::HashMap;
use std::sync::OnceLock;

/// Shipped locales, English first. Rebuffer's languages without Arabic (3.3.2).
pub const LOCALES: [&str; 9] = ["en", "zh", "fr", "de", "it", "ja", "pt", "ru", "es"];

fn source(code: &str) -> &'static str {
    match code {
        "zh" => include_str!("../../../src/lib/i18n/locales/zh.json"),
        "fr" => include_str!("../../../src/lib/i18n/locales/fr.json"),
        "de" => include_str!("../../../src/lib/i18n/locales/de.json"),
        "it" => include_str!("../../../src/lib/i18n/locales/it.json"),
        "ja" => include_str!("../../../src/lib/i18n/locales/ja.json"),
        "pt" => include_str!("../../../src/lib/i18n/locales/pt.json"),
        "ru" => include_str!("../../../src/lib/i18n/locales/ru.json"),
        "es" => include_str!("../../../src/lib/i18n/locales/es.json"),
        _ => include_str!("../../../src/lib/i18n/locales/en.json"),
    }
}

type Dict = HashMap<String, String>;

fn dict(code: &str) -> &'static Dict {
    static DICTS: OnceLock<Vec<Dict>> = OnceLock::new();
    let all = DICTS.get_or_init(|| {
        LOCALES.iter().map(|c| serde_json::from_str(source(c)).unwrap_or_default()).collect()
    });
    let i = LOCALES.iter().position(|c| *c == code).unwrap_or(0);
    &all[i]
}

/// The locale for a `general.language` setting: a shipped code as is,
/// anything else (`"system"`, a code that no longer ships) from `system`.
pub fn resolve(setting: &str, system: &[String]) -> &'static str {
    if let Some(code) = LOCALES.iter().find(|c| **c == setting) {
        return code;
    }
    for tag in system {
        let primary = tag.split(['-', '_']).next().unwrap_or("").to_ascii_lowercase();
        if let Some(code) = LOCALES.iter().find(|c| **c == primary) {
            return code;
        }
    }
    "en"
}

/// Strings of one locale, English where a key is missing.
#[derive(Debug, Clone, Copy)]
pub struct Texts {
    code: &'static str,
}

impl Texts {
    pub fn new(code: &str) -> Texts {
        Texts { code: LOCALES.iter().find(|c| **c == code).copied().unwrap_or("en") }
    }

    pub fn english() -> Texts {
        Texts { code: "en" }
    }

    pub fn code(&self) -> &'static str {
        self.code
    }

    /// The text for `key`; the key itself if even English lacks it.
    pub fn get<'a>(&self, key: &'a str) -> &'a str {
        dict(self.code).get(key).or_else(|| dict("en").get(key)).map(String::as_str).unwrap_or(key)
    }

    /// The text for `key` with `{name}` placeholders filled from `params`.
    pub fn fill(&self, key: &str, params: &[(&str, &str)]) -> String {
        let mut out = self.get(key).to_string();
        for (name, value) in params {
            out = out.replace(&format!("{{{name}}}"), value);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(t: &[&str]) -> Vec<String> {
        t.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn every_locale_parses_and_has_every_english_key() {
        let en = dict("en");
        assert!(en.len() > 1000);
        for code in LOCALES {
            let d = dict(code);
            let missing: Vec<_> = en.keys().filter(|k| !d.contains_key(*k)).take(5).collect();
            assert!(missing.is_empty(), "{code} lacks {missing:?}");
        }
    }

    #[test]
    fn placeholders_match_english() {
        let holes = |s: &str| {
            let mut v: Vec<String> = s
                .split('{')
                .skip(1)
                .filter_map(|p| p.split_once('}').map(|(n, _)| n.to_string()))
                .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_'))
                .collect();
            v.sort();
            v
        };
        for code in LOCALES {
            for (k, v) in dict(code) {
                assert_eq!(holes(v), holes(&dict("en")[k]), "{code} {k}");
            }
        }
    }

    #[test]
    fn system_picks_the_first_shipped_language() {
        assert_eq!(resolve("system", &tags(&["ru-RU", "en-US"])), "ru");
        assert_eq!(resolve("system", &tags(&["uk-UA", "de-DE"])), "de");
        assert_eq!(resolve("system", &tags(&["zh-Hans-CN"])), "zh");
        assert_eq!(resolve("system", &tags(&["pt-BR"])), "pt");
        assert_eq!(resolve("system", &tags(&["ar-SA"])), "en");
        assert_eq!(resolve("system", &[]), "en");
    }

    #[test]
    fn a_chosen_language_wins_over_the_system() {
        assert_eq!(resolve("ja", &tags(&["ru-RU"])), "ja");
        // Arabic is not shipped: back to the system language.
        assert_eq!(resolve("ar", &tags(&["fr-FR"])), "fr");
    }

    #[test]
    fn texts_fall_back_to_english_then_the_key() {
        let ru = Texts::new("ru");
        assert_eq!(ru.get("shell.stripAll"), "Удалить всё");
        assert_eq!(Texts::new("xx").get("shell.stripAll"), "Strip all");
        assert_eq!(ru.get("no.such.key"), "no.such.key");
        assert_eq!(Texts::new("de").fill("quick.files", &[("n", "3")]), "3 Dateien");
    }
}
