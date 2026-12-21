//! Secret scrubbing for log lines and the diagnostics bundle.
//!
//! The app logs upload/share flow details for debugging. Some of those
//! details are bearer-style secrets: share delete keys, E2EE URL fragments,
//! OAuth tokens and license keys. Everything the file logger writes passes
//! through [`redact`] first, so a log tail pasted into an issue never
//! carries a live credential.

/// Redact every recognised secret shape in `line`, in place value-for-value
/// (length need not be preserved).
pub fn redact(line: &str) -> String {
    let mut out = line.to_string();
    out = redact_fragments(&out);
    out = redact_key_values(&out);
    out = redact_bearer(&out);
    out = redact_license_keys(&out);
    out
}

/// E2EE share links carry the AES key in the URL fragment
/// (`https://host/s/<id>#<base64url key>`). Fragments never reach the
/// server — that is the point of E2EE — so they must never reach a log
/// either.
fn redact_fragments(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(pos) = rest.find('#') {
        out.push_str(&rest[..pos]);
        rest = &rest[pos..];
        // The fragment runs until whitespace or end of line. Only treat it
        // as a secret when it looks like key material (long enough,
        // base64url-ish); anchors like `#steps` stay readable.
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '"')
            .unwrap_or(rest.len());
        let frag = &rest[..end];
        let body = &frag[1..];
        let keyish = body.len() >= 16
            && body
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '='));
        if keyish {
            out.push_str("#<redacted>");
        } else {
            out.push_str(frag);
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// `name=value` / `name: value` pairs whose name marks them as secret:
/// delete keys, OAuth tokens, keychain aliases already resolved.
fn redact_key_values(line: &str) -> String {
    const NAMES: [&str; 8] = [
        "delete_key",
        "delete-key",
        "x-delete-key",
        "access_token",
        "refresh_token",
        "id_token",
        "client_secret",
        "authorization",
    ];
    let lower = line.to_ascii_lowercase();
    // Collect every secret's value span across all names first, then
    // redact in a single left-to-right pass. Iterating NAMES in fixed
    // order with one shared cursor skipped secrets positioned *after*
    // a different name's value on the same line — the cursor had
    // already advanced past them (#181).
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for name in NAMES {
        let mut search_from = 0usize;
        while let Some(rel) = lower[search_from..].find(name) {
            let pos = search_from + rel;
            let after = pos + name.len();
            // Must be followed by = or : (allow spaces around the separator).
            let rest = &line[after..];
            let trimmed = rest.trim_start();
            if !(trimmed.starts_with('=') || trimmed.starts_with(':')) {
                search_from = after;
                continue;
            }
            let sep_len = rest.len() - trimmed.len() + 1;
            let value_start = after + sep_len;
            let value = line[value_start..].trim_start();
            let vstart = value_start + (line[value_start..].len() - value.len());
            // Strip optional quotes, then the token runs to whitespace/quote.
            let (vstart, value) = if let Some(stripped) = value.strip_prefix('"') {
                (vstart + 1, stripped)
            } else {
                (vstart, value)
            };
            let vend_rel = value
                .find(|c: char| c.is_whitespace() || c == '"' || c == ',')
                .unwrap_or(value.len());
            if vend_rel >= 8 {
                spans.push((vstart, vstart + vend_rel));
            }
            search_from = after;
        }
    }
    spans.sort_unstable();
    let mut out = String::with_capacity(line.len());
    let mut cursor = 0usize;
    for (vstart, vend) in spans {
        if vstart < cursor {
            continue; // overlaps an already-redacted span (x-delete-key vs delete-key)
        }
        out.push_str(&line[cursor..vstart]);
        out.push_str("<redacted>");
        cursor = vend;
    }
    out.push_str(&line[cursor..]);
    out
}

/// `Bearer <token>` in any casing — the value is opaque credential material.
fn redact_bearer(line: &str) -> String {
    let lower = line.to_ascii_lowercase();
    let mut out = String::with_capacity(line.len());
    let mut cursor = 0usize;
    let mut search_from = 0usize;
    while let Some(rel) = lower[search_from..].find("bearer ") {
        let pos = search_from + rel + "bearer ".len();
        let rest = &line[pos..];
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '"')
            .unwrap_or(rest.len());
        if end >= 8 {
            out.push_str(&line[cursor..pos]);
            out.push_str("<redacted>");
            cursor = pos + end;
        }
        search_from = pos;
    }
    out.push_str(&line[cursor..]);
    out
}

/// License keys are groups of uppercase alphanumeric separated by dashes
/// (`XXXX-XXXX-XXXX-XXXX`). Redact them wherever they appear.
fn redact_license_keys(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    loop {
        // Find a run of KEYISH-DASH-KEYISH-DASH-KEYISH at least 3 groups.
        let bytes = rest.as_bytes();
        let mut found: Option<(usize, usize)> = None;
        for start in 0..bytes.len() {
            // Byte-wise scanning can land mid-codepoint in non-ASCII text
            // (log lines carry em-dashes and the like) — slicing there
            // panics, and key material is pure ASCII anyway.
            if !rest.is_char_boundary(start) {
                continue;
            }
            if start > 0 && is_keyish(bytes[start - 1]) {
                continue; // inside a longer word — not a key boundary
            }
            let mut end = start;
            while end < bytes.len() && (is_keyish(bytes[end]) || bytes[end] == b'-') {
                end += 1;
            }
            let span = &rest[start..end];
            let dashes = span.bytes().filter(|&b| b == b'-').count();
            let alnum = span.bytes().filter(|b| is_keyish(*b)).count();
            if dashes >= 2 && alnum >= 12 && end < bytes.len() + 1 {
                // Boundary check on the right too.
                if end == bytes.len() || !is_keyish(bytes[end]) {
                    found = Some((start, end));
                    break;
                }
            }
        }
        match found {
            Some((start, end)) => {
                out.push_str(&rest[..start]);
                out.push_str("<license-key>");
                rest = &rest[end..];
            }
            None => {
                out.push_str(rest);
                return out;
            }
        }
    }
}

fn is_keyish(b: u8) -> bool {
    b.is_ascii_uppercase() || b.is_ascii_digit()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_redacted_regardless_of_position_order() {
        // #181: delete_key sits earlier in NAMES than access_token —
        // when the line has them in the opposite order the shared cursor
        // used to skip the access_token entirely.
        let line = "access_token=tok123456789abc then delete_key=del123456789xyz end";
        let out = redact(line);
        assert!(!out.contains("tok123456789abc"), "{out}");
        assert!(!out.contains("del123456789xyz"), "{out}");
        assert!(out.contains("then"), "{out}");
    }

    #[test]
    fn non_ascii_text_never_panics_and_survives() {
        // Regression: byte-wise license-key scanning used to slice at
        // non-char boundaries — any log line with an em-dash or accented
        // text crashed the whole app inside the logger.
        let line = "config migrated — backup at /tmp/cấu hình/config.toml ✓ done";
        assert_eq!(redact(line), line);
        // A real key surrounded by multibyte text is still caught.
        let keyed = "x — ABCD1EFG2HJK3-LMN4OPQ5RST6-UVW7XYZ8ABC9 end";
        let out = redact(keyed);
        assert!(out.contains("<license-key>"), "{out}");
        assert!(out.starts_with("x — "), "{out}");
    }

    #[test]
    fn e2ee_fragment_is_redacted() {
        let line = "share url https://share.2tsoftware.app/s/abc123#k9Zm2xVvQ0w8rT5yU1iO3pA-sD6fG7hJ== copied";
        let out = redact(line);
        assert!(out.contains("#<redacted>"), "{out}");
        assert!(!out.contains("k9Zm2xVv"));
    }

    #[test]
    fn short_anchor_fragments_survive() {
        let line = "see docs#install for details";
        assert_eq!(redact(line), line);
    }

    #[test]
    fn delete_key_is_redacted() {
        for line in [
            "delete_key=sk_live_abcdef1234567890",
            "delete_key: abcdef1234567890",
            "X-Delete-Key: abcdef1234567890abcd",
        ] {
            let out = redact(line);
            assert!(out.contains("<redacted>"), "{line} -> {out}");
            assert!(!out.contains("abcdef1234567890"), "{line} -> {out}");
        }
    }

    #[test]
    fn oauth_tokens_are_redacted() {
        let line = "access_token=ya29.a0AfH6SMBx123456789 refresh_token: 1//0gAbCdEfGh12345";
        let out = redact(line);
        assert!(!out.contains("ya29.a0AfH6SMBx123456789"), "{out}");
        assert!(!out.contains("1//0gAbCdEfGh12345"), "{out}");
    }

    #[test]
    fn bearer_token_is_redacted() {
        let line = "header Bearer sk-ant-api03-ZZ99xxYY77vv copied";
        let out = redact(line);
        assert!(!out.contains("sk-ant-api03-ZZ99xxYY77vv"), "{out}");
        assert!(out.contains("Bearer <redacted>"), "{out}");
    }

    #[test]
    fn license_key_is_redacted() {
        let line = "activated with QSLK-7D2F-9H3K-X2P8-M4NQ ok";
        let out = redact(line);
        assert!(!out.contains("QSLK-7D2F-9H3K-X2P8-M4NQ"), "{out}");
        assert!(out.contains("<license-key>"), "{out}");
    }

    #[test]
    fn ordinary_lines_pass_through() {
        let line = "capture saved to /Users/alice/Pictures/quickshort/shot-2026.png";
        assert_eq!(redact(line), line);
    }

    #[test]
    fn lowercase_hex_tokens_are_not_license_keys() {
        let line = "commit 3d3c42e5-aac5-ba80 merged";
        assert_eq!(redact(line), line);
    }
}
