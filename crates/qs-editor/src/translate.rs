//! "Translate in browser": hand the recognized text to Google Translate in
//! the user's browser. Nothing is sent until the browser opens, and the user
//! sees exactly what is being translated, which keeps the privacy promise
//! that captures and OCR stay on the machine unless the user acts.

/// Longest text put in the URL, in chars. Percent-encoding can triple the
/// length and browsers/servers start rejecting URLs around 8 KB.
pub const MAX_CHARS: usize = 1500;

/// Translate URL for `text`, auto-detecting the source language. `target`
/// is a language code such as `vi`; `None` lets Google pick the user's own.
pub fn url(text: &str, target: Option<&str>) -> String {
    let mut u = String::from("https://translate.google.com/?sl=auto");
    if let Some(t) = target {
        u.push_str("&tl=");
        u.push_str(&encode(t));
    }
    u.push_str("&op=translate&text=");
    u.push_str(&encode(text));
    u
}

/// `text` cut to `MAX_CHARS` on a char boundary; true when it was cut.
pub fn clip(text: &str) -> (&str, bool) {
    match text.char_indices().nth(MAX_CHARS) {
        Some((i, _)) => (&text[..i], true),
        None => (text, false),
    }
}

/// Target language from the POSIX locale variables (`vi_VN.UTF-8` -> `vi`).
/// macOS and Windows GUI apps usually have none set; `None` then lets the
/// translator use the language the user browses in.
pub fn target_from_env() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.is_empty())
        .and_then(|v| lang_of(&v))
}

fn lang_of(locale: &str) -> Option<String> {
    let lang: String = locale
        .chars()
        .take_while(|c| c.is_ascii_alphabetic())
        .collect::<String>()
        .to_ascii_lowercase();
    // "C" / "POSIX" name no language
    (lang.len() >= 2 && lang != "posix").then_some(lang)
}

/// RFC 3986 percent-encoding: everything but unreserved characters.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Open `url` in the default browser.
pub fn open(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    std::process::Command::new("open").arg(url).spawn()?;
    #[cfg(target_os = "windows")]
    std::process::Command::new("rundll32")
        .args(["url.dll,FileProtocolHandler", url])
        .spawn()?;
    #[cfg(all(unix, not(target_os = "macos")))]
    std::process::Command::new("xdg-open").arg(url).spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_encodes_text_and_target() {
        assert_eq!(
            url("Xin chào & hi\nok", Some("en")),
            "https://translate.google.com/?sl=auto&tl=en&op=translate&text=Xin%20ch%C3%A0o%20%26%20hi%0Aok"
        );
        assert_eq!(
            url("a", None),
            "https://translate.google.com/?sl=auto&op=translate&text=a"
        );
    }

    #[test]
    fn clip_cuts_long_text_on_a_char_boundary() {
        let short = "ệ".repeat(MAX_CHARS);
        assert_eq!(clip(&short), (short.as_str(), false));
        let long = "ệ".repeat(MAX_CHARS + 5);
        let (cut, was_cut) = clip(&long);
        assert!(was_cut);
        assert_eq!(cut.chars().count(), MAX_CHARS);
    }

    #[test]
    fn language_comes_from_the_locale_name() {
        assert_eq!(lang_of("vi_VN.UTF-8").as_deref(), Some("vi"));
        assert_eq!(lang_of("en_US").as_deref(), Some("en"));
        assert_eq!(lang_of("ja").as_deref(), Some("ja"));
        assert_eq!(lang_of("C.UTF-8"), None);
        assert_eq!(lang_of("POSIX"), None);
    }
}
