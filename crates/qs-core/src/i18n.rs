//! Interface language. English text is the key: `tr("Save folder")` returns
//! the translation when the active language has one and the same string
//! otherwise, so untranslated or dynamic text simply stays English and a
//! language can be filled in incrementally.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::OnceLock;

mod vi;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En = 0,
    Vi = 1,
}

static ACTIVE: AtomicU8 = AtomicU8::new(Lang::En as u8);

/// Languages the user can pick: (config key, label in that language).
pub const CHOICES: &[(&str, &str)] = &[
    ("system", "System default"),
    ("en", "English"),
    ("vi", "Tiếng Việt"),
];

/// Resolve a config value ("system", "en", "vi") to a language.
pub fn resolve(setting: &str) -> Lang {
    match setting {
        "vi" => Lang::Vi,
        "en" => Lang::En,
        _ => from_locale(&system_locale()),
    }
}

fn from_locale(locale: &str) -> Lang {
    let l = locale.trim().to_ascii_lowercase();
    if l.starts_with("vi") {
        Lang::Vi
    } else {
        Lang::En
    }
}

fn system_locale() -> String {
    for k in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(v) = std::env::var(k) {
            if !v.is_empty() {
                return v;
            }
        }
    }
    // A GUI app launched from Finder has no LANG; ask the system once.
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        if let Some(first) = text.split('"').nth(1) {
            return first.to_string();
        }
    }
    String::new()
}

/// Make `setting` the active language for every window of this process.
pub fn set(setting: &str) {
    ACTIVE.store(resolve(setting) as u8, Ordering::Relaxed);
}

pub fn active() -> Lang {
    if ACTIVE.load(Ordering::Relaxed) == Lang::Vi as u8 {
        Lang::Vi
    } else {
        Lang::En
    }
}

fn table() -> &'static HashMap<&'static str, &'static str> {
    static T: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    T.get_or_init(|| vi::STRINGS.iter().copied().collect())
}

/// Translate `s` into the active language, or return it unchanged.
pub fn tr(s: &str) -> &str {
    match active() {
        Lang::En => s,
        Lang::Vi => table().get(s).copied().unwrap_or(s),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_maps_to_a_language() {
        assert_eq!(from_locale("vi_VN.UTF-8"), Lang::Vi);
        assert_eq!(from_locale("en_US.UTF-8"), Lang::En);
        assert_eq!(from_locale(""), Lang::En);
    }

    #[test]
    fn untranslated_text_falls_back_to_english_and_keys_are_unique() {
        assert_eq!(resolve("vi"), Lang::Vi);
        assert_eq!(table().len(), vi::STRINGS.len(), "duplicate key in the table");
        assert!(vi::STRINGS.iter().all(|(k, v)| !k.is_empty() && !v.is_empty() && k != v));
        // the table is read directly so this test does not race the global
        assert_eq!(table().get("Save folder"), Some(&"Thư mục lưu"));
        assert!(table().get("A string nobody translated").is_none());
    }
}
