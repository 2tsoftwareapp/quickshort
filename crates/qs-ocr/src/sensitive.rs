//! Sensitive-text detection shared by the editor's Auto-Redact and the
//! tray app's Safe Share warning. Pure functions over OCR text — no
//! engine, no geometry (callers map spans back to words themselves).

use std::ops::Range;

/// What kind of sensitive data a span looks like — drives the Safe Share
/// warning ("2 API keys, 1 email") and lets callers treat categories
/// differently.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Vendor credential, labelled secret, JWT or high-entropy key.
    Secret,
    Email,
    /// IPv4 address (optionally with port).
    IpAddress,
    Phone,
    /// Payment card number (Luhn-checked).
    Card,
    /// Vietnamese ID: CCCD (12 digits) or CMND (9 digits after a label).
    GovtId,
    /// Bank account number — only trusted after a label ("STK:",
    /// "Account:"); a bare run of digits is too often a table row.
    BankAccount,
}

/// One sensitive byte range inside an OCR line's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub range: Range<usize>,
    pub kind: Kind,
}

/// Labels whose next token is a secret: `Password: hunter2`.
/// The bool marks labels distinctive enough to not need the colon —
/// "cccd 079..." is written both ways; "pass"/"pin"/"id" are ordinary
/// words and stay colon-gated.
const SECRET_LABELS: [(&str, Kind, bool); 18] = [
    ("password", Kind::Secret, false),
    ("passwd", Kind::Secret, false),
    ("pwd", Kind::Secret, false),
    ("pass", Kind::Secret, false),
    ("pin", Kind::Secret, false),
    ("otp", Kind::Secret, false),
    ("token", Kind::Secret, false),
    ("secret", Kind::Secret, false),
    ("bearer", Kind::Secret, true),
    ("cccd", Kind::GovtId, true),
    ("cmnd", Kind::GovtId, true),
    ("cmt", Kind::GovtId, true),
    ("id", Kind::GovtId, false),
    ("stk", Kind::BankAccount, false),
    ("account", Kind::BankAccount, false),
    ("acc", Kind::BankAccount, false),
    ("taikhoan", Kind::BankAccount, true),
    ("tài", Kind::BankAccount, false),
];

/// `key=value` keys whose value is a secret: `api_key=abc123`.
const SECRET_KEYS: [&str; 11] = [
    "token",
    "apikey",
    "api_key",
    "access_token",
    "password",
    "passwd",
    "secret",
    "key",
    "private_key",
    "client_secret",
    "refresh_token",
];

/// Prefixes that mark a token as a vendor credential when they start it.
const SECRET_PREFIXES: [&str; 17] = [
    "sk-",
    "sk_live_",
    "sk_test_",
    "pk_live_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "github_pat_",
    "xoxb-",
    "xoxp-",
    "xoxs-",
    "xapp-",
    "glpat-",
    "dop_v1_",
    "hf_",
    "npm_",
];

/// Byte ranges of `text` that look sensitive — the editor's redact
/// primitive; kinds aside, this is exactly [`findings`] flattened.
pub fn spans(text: &str) -> Vec<Range<usize>> {
    findings(text).into_iter().map(|f| f.range).collect()
}

/// Sensitive byte ranges of `text` with their category. Tokens are
/// whitespace separated, with surrounding punctuation trimmed; phone,
/// card and ID numbers may span several tokens ("0912 345 678").
pub fn findings(text: &str) -> Vec<Finding> {
    let toks = tokens(text);
    let mut out: Vec<Finding> = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let (r, tok) = (toks[i].0.clone(), toks[i].1);
        // A label ("Password:", "Bearer") hides the token after it. The
        // colon is required for the gated labels: "pass"/"pin"/"id" are
        // ordinary words.
        let lower = tok.to_ascii_lowercase();
        if let Some((_, kind, free)) = SECRET_LABELS
            .iter()
            .find(|(l, _, _)| *l == lower.as_str())
        {
            if *free || text[r.end..].starts_with(':') {
                if let Some((next, _)) = toks.get(i + 1) {
                    out.push(Finding {
                        range: next.clone(),
                        kind: *kind,
                    });
                    i += 2;
                    continue;
                }
            }
        }
        if let Some(n) = split_email(text, &toks[i..]) {
            out.push(Finding {
                range: r.start..toks[i + n - 1].0.end,
                kind: Kind::Email,
            });
            i += n;
            continue;
        }
        if let Some(kind) = token_kind(tok) {
            out.push(Finding { range: r, kind });
            i += 1;
            continue;
        }
        // Phone, card and ID numbers: a run of digit-ish tokens read
        // together.
        let mut j = i;
        while j < toks.len() && is_number_piece(toks[j].1) {
            j += 1;
        }
        if j > i {
            let run = &text[toks[i].0.start..toks[j - 1].0.end];
            // A few real digits keep a run of letters from passing as a
            // number.
            let real_digits = run.chars().filter(char::is_ascii_digit).count();
            let number = run.replace(OCR_ZEROS, "0");
            if real_digits >= MIN_REAL_DIGITS {
                let kind = if is_card_number(&number) {
                    Some(Kind::Card)
                } else if is_cccd(&number) {
                    Some(Kind::GovtId)
                } else if is_phone_number(&number) {
                    Some(Kind::Phone)
                } else {
                    None
                };
                if let Some(kind) = kind {
                    out.push(Finding {
                        range: toks[i].0.start..toks[j - 1].0.end,
                        kind,
                    });
                    i = j;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

/// Whitespace-separated tokens with surrounding punctuation trimmed, each
/// with its byte range in `text`.
fn tokens(text: &str) -> Vec<(Range<usize>, &str)> {
    // "|" is a mark OCR adds beside text
    const PUNCT: &str = ",;:\"'()[]{}<>|";
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
        match (c.is_whitespace(), start) {
            (true, Some(s)) => {
                let raw = &text[s..i];
                let lead = raw.len() - raw.trim_start_matches(|c| PUNCT.contains(c)).len();
                // a sentence period is not part of an address or a number
                let trimmed = raw[lead..].trim_end_matches(|c| c == '.' || PUNCT.contains(c));
                if !trimmed.is_empty() {
                    out.push((s + lead..s + lead + trimmed.len(), trimmed));
                }
                start = None;
            }
            (false, None) => start = Some(i),
            _ => {}
        }
    }
    out
}

/// How many leading tokens form an address that OCR broke at the "@"
/// ("name @example.com"). Only whitespace next to the "@" is bridged.
fn split_email(text: &str, toks: &[(Range<usize>, &str)]) -> Option<usize> {
    [3, 2].into_iter().find(|&n| {
        let Some(parts) = toks.get(..n) else {
            return false;
        };
        let broken_at_the_at = parts.windows(2).all(|w| {
            (w[0].1.ends_with('@') || w[1].1.starts_with('@'))
                && text[w[0].0.end..w[1].0.start].trim().is_empty()
        });
        if !broken_at_the_at {
            return false;
        }
        let joined: String = parts.iter().map(|p| p.1).collect();
        let Some((local, domain)) = joined.split_once('@') else {
            return false;
        };
        // stricter than a single token: "@ 5.30pm" is not a domain
        !local.is_empty()
            && local
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._%+-".contains(c))
            && !domain.contains('@')
            && domain.rsplit_once('.').is_some_and(|(host, tld)| {
                !host.is_empty() && tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic())
            })
    })
}

fn token_kind(tok: &str) -> Option<Kind> {
    let lower = tok.to_ascii_lowercase();
    if SECRET_PREFIXES
        .iter()
        .any(|p| lower.starts_with(p) && tok.len() > p.len() + 8)
    {
        return Some(Kind::Secret);
    }
    // AWS access key id / Google API key.
    if (tok.starts_with("AKIA") || tok.starts_with("ASIA"))
        && tok.len() == 20
        && tok.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return Some(Kind::Secret);
    }
    if tok.starts_with("AIza") && tok.len() >= 35 {
        return Some(Kind::Secret);
    }
    // JWT: three base64url segments, the first a JSON header (`eyJ`).
    if tok.starts_with("eyJ") {
        let segs: Vec<&str> = tok.split('.').collect();
        if segs.len() == 3
            && segs.iter().all(|s| {
                !s.is_empty()
                    && s.chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            })
            && tok.len() >= 30
        {
            return Some(Kind::Secret);
        }
    }
    if let Some((k, v)) = tok.split_once('=') {
        if SECRET_KEYS.contains(&k.to_ascii_lowercase().as_str()) && !v.is_empty() {
            return Some(Kind::Secret);
        }
    }
    // Email address: local@domain.tld
    if let Some((local, domain)) = tok.split_once('@') {
        if !local.is_empty()
            && !domain.contains('@')
            && domain.contains('.')
            && domain.len() >= 4
            && !domain.ends_with('.')
        {
            return Some(Kind::Email);
        }
    }
    // IPv4 address: a.b.c.d (optionally with a port)
    let host = tok.split(':').next().unwrap_or(tok);
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.parse::<u8>().is_ok())
    {
        return Some(Kind::IpAddress);
    }
    // Long high-entropy key: >= 24 alnum chars mixing letters and digits.
    if tok.len() >= 24
        && tok
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && tok.chars().any(|c| c.is_ascii_digit())
        && tok.chars().any(|c| c.is_ascii_alphabetic())
    {
        return Some(Kind::Secret);
    }
    None
}

/// A token that can be part of a phone or card number: digits and the
/// separators people type between digit groups.
/// Letters OCR reads in place of a zero.
const OCR_ZEROS: [char; 2] = ['O', 'o'];

/// Fewest real digits a card or phone run needs next to misread zeros.
const MIN_REAL_DIGITS: usize = 4;

fn is_number_piece(tok: &str) -> bool {
    let zero = |c: char| OCR_ZEROS.contains(&c);
    // A lone "o" is usually a list bullet; "OOO" is a misread digit group.
    let has_digit = tok.chars().any(|c| c.is_ascii_digit())
        || (tok.len() > 1 && tok.chars().all(zero));
    has_digit
        && tok
            .chars()
            .all(|c| c.is_ascii_digit() || zero(c) || "+-().".contains(c))
}

fn digits_of(run: &str) -> Vec<u32> {
    run.chars().filter_map(|c| c.to_digit(10)).collect()
}

/// 13–19 digits in a card layout (one block, 4-4-4-4 with a short last
/// group, or Amex 4-6-5) that pass the Luhn check, so order numbers and
/// rows of dates are left alone.
fn is_card_number(run: &str) -> bool {
    let d = digits_of(run);
    if !(13..=19).contains(&d.len()) || run.contains('.') {
        return false;
    }
    let groups: Vec<usize> = run
        .split([' ', '-'])
        .filter(|g| !g.is_empty())
        .map(str::len)
        .collect();
    // OCR often merges printed groups ("41111111 11111111"), so a break
    // counts when it falls on a group boundary of either card layout.
    let breaks: Vec<usize> = groups
        .iter()
        .scan(0, |at, len| {
            *at += len;
            Some(*at)
        })
        .take(groups.len().saturating_sub(1))
        .collect();
    let fours = breaks.iter().all(|b| b % 4 == 0);
    let amex = d.len() == 15 && breaks.iter().all(|&b| b == 4 || b == 10);
    if !(fours || amex) || groups.iter().sum::<usize>() != d.len() {
        return false;
    }
    let sum: u32 = d
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &x)| {
            if i % 2 == 1 {
                let y = x * 2;
                if y > 9 { y - 9 } else { y }
            } else {
                x
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

/// 9–15 digits written the way phone numbers are: with a leading `+`, `0`
/// or `(`, or with `-` / parentheses between the groups. Space-separated
/// numbers without one of those are table rows ("Qty 120 450 980") more
/// often than phone numbers, and a bare run of digits is usually an ID.
fn is_phone_number(run: &str) -> bool {
    let n = digits_of(run).len();
    if !(9..=15).contains(&n) || run.contains('.') {
        return false;
    }
    let punctuated = run.chars().any(|c| "-()".contains(c));
    run.starts_with('+') || run.starts_with('0') || punctuated
}

/// CCCD: one bare token of exactly 12 digits starting with 0 — the
/// province code (001–096) means every CCCD starts with 0. Checked
/// before `is_phone_number` because the same shape also satisfies the
/// phone pattern; VN mobiles are 10 digits, so 12 digits is the ID.
/// Grouped or non-zero-leading digit rows are table data, not IDs —
/// they only flag via a label ("CCCD 079 201 001 234").
fn is_cccd(run: &str) -> bool {
    run.len() == 12
        && run.starts_with('0')
        && run.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<Kind> {
        findings(text).into_iter().map(|f| f.kind).collect()
    }

    #[test]
    fn vendor_tokens_are_secret() {
        // Slack-shaped tokens are built at runtime — a literal would trip
        // secret scanning on push.
        let slackish = [
            format!("xoxb-{}-{}-{}", "1".repeat(10), "2".repeat(12), "a".repeat(24)),
            format!("xoxs-{}-{}-{}", "1".repeat(12), "2".repeat(12), "a".repeat(14)),
        ];
        for t in [
            "ghp_aBcDeFgHiJkLmNoPqRsTuVwXyZ0123456789",
            "github_pat_11ABCDEFGHIJKLMNOPQRSTUV",
            "sk-proj-abcdefghijklmnop1234567890",
            "AKIAIOSFODNN7EXAMPLE",
            "AIzaSyD4iE2xVSpkLLORe9V3m8EjU4fKpVzFVeI",
            "hf_AbCdEfGhIjKlMnOpQrStUvWxYz1234567890",
            slackish[0].as_str(),
            slackish[1].as_str(),
        ] {
            assert_eq!(kinds(t), [Kind::Secret], "{t}");
        }
    }

    #[test]
    fn labelled_secret_hides_the_next_token() {
        assert_eq!(kinds("Password: hunter2"), [Kind::Secret]);
        assert_eq!(kinds("Bearer abc.def.ghi"), [Kind::Secret]);
        // no colon: "pass" is an ordinary word
        assert!(kinds("pass the salt").is_empty());
    }

    #[test]
    fn vietnamese_ids_flag_where_plain_digits_do_not() {
        assert_eq!(kinds("CCCD 079201001234"), [Kind::GovtId]);
        assert_eq!(kinds("CCCD: 079201001234"), [Kind::GovtId]);
        assert_eq!(kinds("CMND 123456789"), [Kind::GovtId]);
        assert_eq!(kinds("079201001234"), [Kind::GovtId]);
        // negatives: shorter/longer digit runs and digit rows are not IDs
        assert!(kinds("12345678").is_empty());
        assert!(kinds("12345678901").is_empty());
        assert!(kinds("order 123456789").is_empty());
        assert!(kinds("100 200 300 400 500").is_empty());
        assert!(kinds("123456789012").is_empty());
        // a 10-digit VN mobile stays Phone, not GovtId
        assert_eq!(kinds("0912345678"), [Kind::Phone]);
    }

    #[test]
    fn bank_accounts_need_a_label() {
        assert_eq!(kinds("STK: 0123456789"), [Kind::BankAccount]);
        assert_eq!(kinds("Account: 9988776655"), [Kind::BankAccount]);
        assert_eq!(kinds("taikhoan 0123456789"), [Kind::BankAccount]);
    }

    #[test]
    fn cards_phones_emails_ips_keep_their_kinds() {
        assert_eq!(kinds("4111 1111 1111 1111"), [Kind::Card]);
        assert_eq!(kinds("+84 912 345 678"), [Kind::Phone]);
        assert_eq!(kinds("a@b.co"), [Kind::Email]);
        assert_eq!(kinds("10.0.0.7:8080"), [Kind::IpAddress]);
        assert_eq!(kinds("api_key=abcdef123"), [Kind::Secret]);
    }

    /// OCR merges printed digit groups; these are lines Vision returned for
    /// "4111 1111 1111 1111".
    #[test]
    fn cards_with_merged_digit_groups_are_still_cards() {
        for t in [
            "41111111 11111111",
            "4111 1111 11111111",
            "411111111111 1111",
            "4111-11111111-1111",
            "378282246310005",
            "3782 82246310005",
            "3782822463 10005",
        ] {
            assert_eq!(kinds(t), [Kind::Card], "{t}");
        }
        // a break that is not a group boundary is not a card layout
        assert!(kinds("411 1111111111111").is_empty());
        // same layout, failed checksum
        assert!(kinds("41111111 11111112").is_empty());
    }

    /// OCR adds spaces around the "@"; the whole address must be covered.
    #[test]
    fn emails_split_at_the_at_sign_are_covered_whole() {
        for t in [
            "alice.tester @examble.com",
            "alice.tester@ example.com",
            "alice.tester @ example.com",
        ] {
            let f = findings(t);
            assert_eq!(kinds(t), [Kind::Email], "{t}");
            assert_eq!(f[0].range, 0..t.len(), "{t}");
        }
        assert!(kinds("meet me @ 5.30pm").is_empty());
        assert!(kinds("size @ 2x").is_empty());
    }

    #[test]
    fn stray_marks_and_sentence_periods_do_not_hide_a_value() {
        // the first is a line Vision returned
        assert_eq!(kinds("4111 1111 1111 1111|"), [Kind::Card]);
        assert_eq!(kinds("paid with 4111 1111 1111 1111."), [Kind::Card]);
        assert_eq!(kinds("write to alice@example.com."), [Kind::Email]);
        assert_eq!(kinds("server 10.0.0.7."), [Kind::IpAddress]);
        assert!(kinds("version 3.14. Done.").is_empty());
    }
}
