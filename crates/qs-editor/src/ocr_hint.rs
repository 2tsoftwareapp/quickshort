//! Smart Move hints from OCR.
//!
//! With the Smart Move tool active, hovering a recognized text line offers that
//! line as the source rectangle, so the common case ("move this label") needs a
//! click instead of a precise drag. Recognition runs on a worker thread and is
//! keyed to the base image, so editing annotations never triggers it again.

use image::RgbaImage;
use qs_doc::{CutoutAxis, Document, Fill, ObjectKind, PointF, RectF};
use std::ops::Range;
use std::sync::mpsc::{self, Receiver};

/// One recognized line, already in document coordinates.
#[derive(Clone, Debug, PartialEq)]
pub struct Hint {
    pub rect: RectF,
    pub text: String,
    /// Word boxes in the same document space — empty when the engine
    /// cannot report word geometry.
    pub words: Vec<(RectF, String)>,
}

/// What a result was computed for. A change means the base image or the way it
/// maps to document units changed, so the lines have to be recognized again.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Key {
    w: u32,
    h: u32,
    scale: f32,
}

#[derive(Default)]
pub struct OcrHints {
    lines: Vec<Hint>,
    key: Option<Key>,
    pending: Option<Key>,
    rx: Option<Receiver<(Vec<Hint>, Option<String>)>>,
    /// Set when the last attempt failed, so the tool can say why it is not
    /// offering anything instead of silently staying empty.
    last_error: Option<String>,
}

impl OcrHints {
    /// Start recognizing when the base image or its mapping changed. Cheap to
    /// call every frame: it returns immediately unless work is needed.
    pub fn ensure(&mut self, doc: &Document, base: &RgbaImage, lang: &str) {
        if self.rx.is_some() {
            return;
        }
        let key = Key {
            w: base.width(),
            h: base.height(),
            scale: doc.scale,
        };
        if self.key == Some(key) {
            return;
        }

        let img = base.clone();
        let lang = lang.to_string();
        let scale = doc.scale;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let sent = match qs_ocr::extract_lines(&img, &lang) {
                Ok(lines) => lines
                    .into_iter()
                    .filter(|l| l.w >= 1.0 && l.h >= 1.0 && !l.text.trim().is_empty())
                    .map(|l| Hint {
                        rect: px_to_doc(l.x, l.y, l.w, l.h, scale),
                        words: l
                            .words
                            .into_iter()
                            .map(|w| {
                                (px_to_doc(w.x, w.y, w.w, w.h, scale), w.text)
                            })
                            .collect(),
                        text: l.text,
                    })
                    .collect(),
                // The engine is a capability, not a guarantee: keep the error so
                // the UI can explain the missing hints, and carry on.
                Err(e) => {
                    let _ = tx.send((Vec::new(), Some(e.to_string())));
                    return;
                }
            };
            let _ = tx.send((sent, None));
        });
        self.rx = Some(rx);
        self.pending = Some(key);
    }

    /// Pick up a finished recognition. Returns true when the line list changed.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else {
            return false;
        };
        match rx.try_recv() {
            Ok((lines, error)) => {
                self.lines = lines;
                self.last_error = error;
                self.key = self.pending.take();
                self.rx = None;
                true
            }
            Err(mpsc::TryRecvError::Empty) => false,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.key = self.pending.take();
                self.rx = None;
                self.last_error = Some("OCR worker stopped unexpectedly".to_string());
                true
            }
        }
    }

    /// True while a recognition is in flight, so the caller can keep repainting.
    pub fn is_scanning(&self) -> bool {
        self.rx.is_some()
    }

    /// The recognized lines, in engine order (reading order).
    pub fn lines(&self) -> &[Hint] {
        &self.lines
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Forget the lines; the next `ensure` recognizes again.
    ///
    /// A scan still in flight is dropped too: it read the previous image,
    /// and a new document of the same size would otherwise accept its lines
    /// (and Auto-Redact would black out the old positions).
    pub fn clear(&mut self) {
        self.lines.clear();
        self.key = None;
        self.last_error = None;
        self.rx = None;
        self.pending = None;
    }

    /// Indices of the lines whose text contains `query`, case-insensitively,
    /// in reading order.
    ///
    /// An empty query matches nothing: an empty find bar that highlighted every
    /// line in the capture would be noise, not feedback.
    pub fn find(&self, query: &str) -> Vec<usize> {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return Vec::new();
        }
        self.lines
            .iter()
            .enumerate()
            .filter(|(_, h)| h.text.to_lowercase().contains(&needle))
            .map(|(i, _)| i)
            .collect()
    }

    /// Word-level rects for the `find` hits, aligned with `find(query)`'s
    /// output: every word whose span intersects a needle occurrence inside
    /// the line. Falls back to the line rect when the engine reported no
    /// word geometry or a word's text can't be mapped back (CJK lines
    /// lose their separator spaces under `tidy`).
    pub fn find_rects(&self, query: &str) -> Vec<Vec<RectF>> {
        let needle = query.trim().to_lowercase();
        self.find(query)
            .iter()
            .map(|&i| {
                let h = &self.lines[i];
                let hay = h.text.to_lowercase();
                let ranges: Vec<Range<usize>> = hay
                    .match_indices(&needle)
                    .map(|(ms, m)| ms..ms + m.len())
                    .collect();
                word_rects_over(h, &hay, str::to_lowercase, &ranges)
            })
            .collect()
    }

    /// The text the output of `doc` still shows, one line per recognized
    /// line in engine (reading) order. `region` keeps only the lines whose
    /// centre falls inside it; `None` means the whole capture.
    ///
    /// Recognition reads the base image, so everything the user redacted,
    /// painted over, cropped or cut out has to be dropped here: this text
    /// goes to the clipboard and to the translation service.
    ///
    /// Centre-based on purpose: a line half outside the selection is either
    /// wanted or not, and splitting it by area gives no better answer while
    /// making the result depend on how the box was dragged.
    pub fn text_in(&self, doc: &Document, region: Option<RectF>) -> String {
        let region = region.map(|r| r.normalized());
        let covers = cover_rects(doc);
        self.lines
            .iter()
            .filter(|h| {
                let centre = PointF::new(h.rect.x + h.rect.w / 2.0, h.rect.y + h.rect.h / 2.0);
                region.is_none_or(|r| r.contains(centre))
            })
            .map(|h| shown_text(doc, &covers, h))
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The line under `p`, preferring the tightest box: a heading recognized
    /// inside a larger block should win over the block.
    pub fn hit(&self, p: PointF) -> Option<&Hint> {
        let tightest = |tol: f32| {
            self.lines
                .iter()
                .filter(|h| h.rect.normalized().inflate(tol).contains(p))
                .min_by(|a, b| area(&a.rect).total_cmp(&area(&b.rect)))
        };
        // A couple of pixels of slack, because clicking the very edge of a
        // glyph box is easy to miss and the user meant it anyway.
        tightest(0.0).or_else(|| tightest(2.0))
    }

    /// Word rects covering sensitive PII / credentials (emails, IPv4
    /// addresses, API keys and tokens, JWTs, labelled passwords, phone and
    /// card numbers) for 1-click Auto-Redact. Only the sensitive words are
    /// covered, so a label such as "Email:" stays readable.
    pub fn sensitive_rects(&self) -> Vec<RectF> {
        self.lines
            .iter()
            .flat_map(|h| {
                let ranges = sensitive_spans(&h.text);
                if ranges.is_empty() {
                    Vec::new()
                } else {
                    word_rects_over(h, &h.text, str::to_string, &ranges)
                }
            })
            .collect()
    }
}

/// Rects of the words of `h` whose span inside `hay` overlaps one of
/// `ranges`. `hay` is the line text after `norm`, and every word goes
/// through the same `norm` so their byte spans agree.
///
/// Falls back to the line rect when the engine reported no word geometry or
/// a word's text can't be mapped back (CJK lines lose their separator spaces
/// under `tidy`): covering too much beats leaving a match visible.
fn word_rects_over(
    h: &Hint,
    hay: &str,
    norm: impl Fn(&str) -> String,
    ranges: &[Range<usize>],
) -> Vec<RectF> {
    if h.words.is_empty() {
        return vec![h.rect];
    }
    let Some(spans) = word_spans(h, hay, norm) else {
        return vec![h.rect];
    };
    let rects: Vec<RectF> = h
        .words
        .iter()
        .zip(&spans)
        .filter(|(_, span)| ranges.iter().any(|m| span.start < m.end && span.end > m.start))
        .map(|((r, _), _)| *r)
        .collect();
    if rects.is_empty() {
        vec![h.rect]
    } else {
        rects
    }
}

/// Each word's span inside `hay`, found by scanning forward (robust to
/// separators `tidy` removed). `None` when a word cannot be located.
fn word_spans(h: &Hint, hay: &str, norm: impl Fn(&str) -> String) -> Option<Vec<Range<usize>>> {
    let mut spans = Vec::with_capacity(h.words.len());
    let mut off = 0usize;
    for (_, t) in &h.words {
        let tn = norm(t);
        let ws = off + hay.get(off..)?.find(&tn)?;
        spans.push(ws..ws + tn.len());
        off = ws + tn.len();
    }
    Some(spans)
}

/// A fill at least this opaque (fill alpha times layer opacity) hides the
/// text under it.
const COVERING_ALPHA: f32 = 0.9;

/// Areas of the document where an annotation hides the base image: every
/// blur mode, eraser strokes, moved pixels and opaque filled shapes.
/// Outlines, pen strokes and highlighters are not covers.
fn cover_rects(doc: &Document) -> Vec<RectF> {
    let mut out = Vec::new();
    for o in doc.objects.iter().filter(|o| o.visible && o.opacity > 0.0) {
        let opaque = |fill: &Fill| matches!(fill, Fill::Solid { alpha, .. } if alpha * o.opacity >= COVERING_ALPHA);
        match &o.kind {
            ObjectKind::Blur { r, .. } => out.push(r.normalized()),
            ObjectKind::SmartMove { src, .. } => out.push(src.normalized()),
            ObjectKind::Rect { r, fill, .. }
            | ObjectKind::Ellipse { r, fill, .. }
            | ObjectKind::Polygon { r, fill, .. }
                if opaque(fill) =>
            {
                out.push(r.normalized());
            }
            ObjectKind::Callout { body, fill, .. } if opaque(fill) => out.push(body.normalized()),
            ObjectKind::Eraser { pts, width } => {
                let segment = |a: PointF, b: PointF| {
                    RectF::new(a.x.min(b.x), a.y.min(b.y), (a.x - b.x).abs(), (a.y - b.y).abs())
                        .inflate(width / 2.0)
                };
                match pts.as_slice() {
                    [only] => out.push(segment(*only, *only)),
                    _ => out.extend(pts.windows(2).map(|p| segment(p[0], p[1]))),
                }
            }
            _ => {}
        }
    }
    out
}

/// How far a cover has to reach into a word before the word counts as
/// hidden. Redaction boxes are drawn a couple of units larger than their
/// target, which must not take the neighbouring words and lines with it.
const COVER_SLACK: f32 = 2.0;
const COVER_HEIGHT_SHARE: f32 = 0.3;

/// Share of a word's area that has to be inside the crop for it to be shown.
const IN_VIEW_SHARE: f32 = 0.9;

/// Width and height of the intersection of two normalized rects.
fn overlap(a: &RectF, b: &RectF) -> (f32, f32) {
    let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
    let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
    (w.max(0.0), h.max(0.0))
}

/// Whether the output of `doc` still shows all of `r`.
fn is_shown(doc: &Document, covers: &[RectF], r: RectF) -> bool {
    let r = r.normalized();
    let (w, h) = overlap(&r, &doc.view.normalized());
    if w * h < area(&r) * IN_VIEW_SHARE {
        return false;
    }
    let covered = covers.iter().any(|c| {
        let (ow, oh) = overlap(&r, c);
        ow > COVER_SLACK.min(r.w / 2.0) && oh > r.h * COVER_HEIGHT_SHARE
    });
    !covered && !is_cut_out(doc, r)
}

/// Whether a cutout removes any part of `r`. Cutouts apply one after the
/// other, each in the coordinates the previous ones left behind.
fn is_cut_out(doc: &Document, r: RectF) -> bool {
    let a = doc.to_display(PointF::new(r.x, r.y));
    let b = doc.to_display(PointF::new(r.x + r.w, r.y + r.h));
    let mut x = (a.x.min(b.x), a.x.max(b.x));
    let mut y = (a.y.min(b.y), a.y.max(b.y));
    for cut in &doc.cutouts {
        let span = match cut.axis {
            CutoutAxis::Horizontal => &mut y,
            CutoutAxis::Vertical => &mut x,
        };
        if span.1.min(cut.end) - span.0.max(cut.start) > COVER_SLACK {
            return true;
        }
        if span.0 >= cut.end - COVER_SLACK {
            let removed = (cut.end - cut.start).max(0.0);
            *span = (span.0 - removed, span.1 - removed);
        }
    }
    false
}

/// The part of a line's text that `doc` still shows. A line without usable
/// word geometry is kept or dropped as a whole.
fn shown_text(doc: &Document, covers: &[RectF], h: &Hint) -> String {
    let whole = || h.text.trim().to_string();
    let shown: Vec<bool> = h.words.iter().map(|(r, _)| is_shown(doc, covers, *r)).collect();
    if !h.words.is_empty() && shown.iter().all(|s| *s) {
        return whole();
    }
    let spans = (!h.words.is_empty())
        .then(|| word_spans(h, &h.text, str::to_string))
        .flatten();
    let Some(spans) = spans else {
        return if is_shown(doc, covers, h.rect) { whole() } else { String::new() };
    };
    // Rebuild from the shown words only, keeping the engine's separator
    // between neighbours (CJK words have none).
    let mut out = String::new();
    let mut previous_end = None;
    for (span, shown) in spans.iter().zip(&shown) {
        if !shown {
            previous_end = None;
            continue;
        }
        if !out.is_empty() {
            match previous_end {
                Some(end) => out.push_str(&h.text[end..span.start]),
                None => out.push(' '),
            }
        }
        out.push_str(&h.text[span.clone()]);
        previous_end = Some(span.end);
    }
    out.trim().to_string()
}

/// Labels whose next token is a secret: `Password: hunter2`.
const SECRET_LABELS: [&str; 9] = [
    "password", "passwd", "pwd", "pass", "pin", "otp", "token", "secret", "bearer",
];

/// `key=value` keys whose value is a secret: `api_key=abc123`.
const SECRET_KEYS: [&str; 8] = [
    "token", "apikey", "api_key", "access_token", "password", "passwd", "secret", "key",
];

/// Prefixes that mark a token as a vendor credential when they start it.
const SECRET_PREFIXES: [&str; 12] = [
    "sk-", "sk_live_", "sk_test_", "pk_live_", "ghp_", "gho_", "ghu_", "ghs_", "github_pat_",
    "xoxb-", "xoxp-", "glpat-",
];

/// Byte ranges of `text` that look sensitive. Tokens are whitespace
/// separated, with surrounding punctuation trimmed; phone and card numbers
/// may span several tokens ("0912 345 678").
fn sensitive_spans(text: &str) -> Vec<Range<usize>> {
    let toks = tokens(text);
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let (r, tok) = (toks[i].0.clone(), toks[i].1);
        // A label ("Password:", "Bearer") hides the token after it. The colon
        // is required for the others: "pass" and "pin" are ordinary words.
        let lower = tok.to_ascii_lowercase();
        let labelled = SECRET_LABELS.contains(&lower.as_str())
            && (lower == "bearer" || text[r.end..].starts_with(':'));
        if labelled {
            if let Some((next, _)) = toks.get(i + 1) {
                out.push(next.clone());
                i += 2;
                continue;
            }
        }
        if is_sensitive_token(tok) {
            out.push(r);
            i += 1;
            continue;
        }
        // Phone and card numbers: a run of digit-ish tokens read together.
        let mut j = i;
        while j < toks.len() && is_number_piece(toks[j].1) {
            j += 1;
        }
        if j > i {
            let run = &text[toks[i].0.start..toks[j - 1].0.end];
            // A few real digits keep a run of letters from passing as a number.
            let real_digits = run.chars().filter(char::is_ascii_digit).count();
            let number = run.replace(OCR_ZEROS, "0");
            if real_digits >= MIN_REAL_DIGITS
                && (is_card_number(&number) || is_phone_number(&number))
            {
                out.push(toks[i].0.start..toks[j - 1].0.end);
                i = j;
                continue;
            }
        }
        i += 1;
    }
    out
}

/// Whitespace-separated tokens with surrounding punctuation trimmed, each
/// with its byte range in `text`.
fn tokens(text: &str) -> Vec<(Range<usize>, &str)> {
    const PUNCT: &str = ",;:\"'()[]{}<>";
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in text.char_indices().chain(std::iter::once((text.len(), ' '))) {
        match (c.is_whitespace(), start) {
            (true, Some(s)) => {
                let raw = &text[s..i];
                let lead = raw.len() - raw.trim_start_matches(|c| PUNCT.contains(c)).len();
                let trimmed = raw[lead..].trim_end_matches(|c| PUNCT.contains(c));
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

fn is_sensitive_token(tok: &str) -> bool {
    let lower = tok.to_ascii_lowercase();
    if SECRET_PREFIXES.iter().any(|p| lower.starts_with(p) && tok.len() > p.len() + 8) {
        return true;
    }
    // AWS access key id / Google API key.
    if (tok.starts_with("AKIA") || tok.starts_with("ASIA"))
        && tok.len() == 20
        && tok.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return true;
    }
    if tok.starts_with("AIza") && tok.len() >= 35 {
        return true;
    }
    // JWT: three base64url segments, the first a JSON header (`eyJ`).
    if tok.starts_with("eyJ") {
        let segs: Vec<&str> = tok.split('.').collect();
        if segs.len() == 3
            && segs.iter().all(|s| {
                !s.is_empty()
                    && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
            })
            && tok.len() >= 30
        {
            return true;
        }
    }
    if let Some((k, v)) = tok.split_once('=') {
        if SECRET_KEYS.contains(&k.to_ascii_lowercase().as_str()) && !v.is_empty() {
            return true;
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
            return true;
        }
    }
    // IPv4 address: a.b.c.d (optionally with a port)
    let host = tok.split(':').next().unwrap_or(tok);
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() == 4 && parts.iter().all(|p| !p.is_empty() && p.len() <= 3 && p.parse::<u8>().is_ok()) {
        return true;
    }
    // Long high-entropy key: >= 24 alnum chars mixing letters and digits.
    tok.len() >= 24
        && tok.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && tok.chars().any(|c| c.is_ascii_digit())
        && tok.chars().any(|c| c.is_ascii_alphabetic())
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
/// group, or Amex 4-6-5) that pass the Luhn check, so order numbers and rows
/// of dates are left alone.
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
    let layout = match groups.as_slice() {
        [_] => true,
        [4, 6, 5] => true,
        [first @ .., last] => first.iter().all(|&g| g == 4) && (1..=4).contains(last),
        [] => false,
    };
    if !layout || groups.iter().sum::<usize>() != d.len() {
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
/// numbers without one of those are table rows ("Qty 120 450 980") more often
/// than phone numbers, and a bare run of digits is usually an ID.
fn is_phone_number(run: &str) -> bool {
    let n = digits_of(run).len();
    if !(9..=15).contains(&n) || run.contains('.') {
        return false;
    }
    let punctuated = run.chars().any(|c| "-()".contains(c));
    run.starts_with('+') || run.starts_with('0') || punctuated
}

fn area(r: &RectF) -> f32 {
    r.w.abs() * r.h.abs()
}

/// Rect in base-image pixels to document coordinates.
///
/// The base image sits at the document origin whatever the crop (`view`)
/// is: the renderer draws it at `-view * scale`. This is the only place the
/// conversion lives.
pub(crate) fn px_to_doc(x: f32, y: f32, w: f32, h: f32, scale: f32) -> RectF {
    let s = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    RectF::new(x / s, y / s, w / s, h / s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_rects_map_into_document_space() {
        // scale 2: base pixel (40, 60) is document (20, 30).
        let r = px_to_doc(40.0, 60.0, 20.0, 10.0, 2.0);
        assert_eq!(r, RectF::new(20.0, 30.0, 10.0, 5.0));
    }

    #[test]
    fn a_broken_scale_falls_back_to_one_to_one() {
        let r = px_to_doc(10.0, 10.0, 5.0, 5.0, 0.0);
        assert_eq!(r, RectF::new(10.0, 10.0, 5.0, 5.0));
    }

    fn doc() -> Document {
        Document::new(1000, 1000, 1.0)
    }

    fn hint(x: f32, y: f32, w: f32, h: f32, text: &str) -> Hint {
        Hint {
            rect: RectF::new(x, y, w, h),
            text: text.to_string(),
            words: Vec::new(),
        }
    }

    #[test]
    fn hit_prefers_the_tightest_box_under_the_pointer() {
        let hints = OcrHints {
            lines: vec![
                hint(0.0, 0.0, 200.0, 60.0, "block"),
                hint(10.0, 10.0, 80.0, 20.0, "heading"),
            ],
            ..OcrHints::default()
        };
        let picked = hints.hit(PointF::new(20.0, 15.0)).unwrap();
        assert_eq!(picked.text, "heading");
    }

    #[test]
    fn hit_is_none_outside_every_line() {
        let hints = OcrHints {
            lines: vec![hint(0.0, 0.0, 40.0, 10.0, "x")],
            ..OcrHints::default()
        };
        assert!(hints.hit(PointF::new(200.0, 200.0)).is_none());
    }

    #[test]
    fn hit_allows_two_pixels_of_slop() {
        let hints = OcrHints {
            lines: vec![hint(10.0, 10.0, 20.0, 10.0, "x")],
            ..OcrHints::default()
        };
        assert!(hints.hit(PointF::new(9.0, 10.5)).is_some(), "just outside");
        assert!(hints.hit(PointF::new(4.0, 10.5)).is_none(), "far outside");
    }

    #[test]
    fn polling_without_work_is_a_no_op() {
        let mut hints = OcrHints::default();
        assert!(!hints.poll());
        assert!(hints.is_empty());
    }
    #[test]
    fn text_in_keeps_only_the_lines_inside_the_region() {
        let hints = OcrHints {
            lines: vec![
                hint(0.0, 0.0, 100.0, 20.0, "first"),
                hint(0.0, 40.0, 100.0, 20.0, "second"),
                hint(0.0, 200.0, 100.0, 20.0, "outside"),
            ],
            ..OcrHints::default()
        };
        let picked = hints.text_in(&doc(), Some(RectF::new(0.0, 0.0, 120.0, 100.0)));
        assert_eq!(picked, "first\nsecond", "reading order, outside line dropped");
    }

    #[test]
    fn text_in_a_region_with_nothing_is_empty_not_an_error() {
        let hints = OcrHints {
            lines: vec![hint(0.0, 0.0, 10.0, 10.0, "x")],
            ..OcrHints::default()
        };
        assert!(hints.text_in(&doc(), Some(RectF::new(500.0, 500.0, 20.0, 20.0))).is_empty());
    }

    #[test]
    fn text_in_uses_the_line_centre_not_any_overlap() {
        // The line starts inside the region but its centre is outside it.
        let hints = OcrHints {
            lines: vec![hint(90.0, 0.0, 100.0, 20.0, "mostly outside")],
            ..OcrHints::default()
        };
        assert!(hints.text_in(&doc(), Some(RectF::new(0.0, 0.0, 100.0, 50.0))).is_empty());
    }
    #[test]
    fn find_rects_picks_only_the_matched_words() {
        let mut h = hint(0.0, 0.0, 300.0, 20.0, "General Settings Page");
        h.words = vec![
            (RectF::new(0.0, 0.0, 80.0, 20.0), "General".to_string()),
            (RectF::new(90.0, 0.0, 100.0, 20.0), "Settings".to_string()),
            (RectF::new(200.0, 0.0, 60.0, 20.0), "Page".to_string()),
        ];
        let hints = OcrHints {
            lines: vec![h],
            ..OcrHints::default()
        };
        let groups = hints.find_rects("settings");
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0], vec![RectF::new(90.0, 0.0, 100.0, 20.0)]);
        // a needle spanning a space covers both words
        let groups = hints.find_rects("settings page");
        assert_eq!(groups[0].len(), 2);
    }

    #[test]
    fn find_rects_falls_back_to_the_line_when_words_cant_be_mapped() {
        let mut h = hint(0.0, 0.0, 100.0, 20.0, "你好世界");
        // CJK line text lost its separator spaces under tidy — a stored
        // word that no longer appears in the text falls back to the line.
        h.words = vec![
            (RectF::new(0.0, 0.0, 50.0, 20.0), "你好".to_string()),
            (RectF::new(50.0, 0.0, 50.0, 20.0), "missing".to_string()),
        ];
        let hints = OcrHints {
            lines: vec![h],
            ..OcrHints::default()
        };
        assert_eq!(
            hints.find_rects("世界"),
            vec![vec![RectF::new(0.0, 0.0, 100.0, 20.0)]]
        );
        // and a line with no word geometry at all
        let hints = OcrHints {
            lines: vec![hint(5.0, 5.0, 50.0, 10.0, "abc")],
            ..OcrHints::default()
        };
        assert_eq!(
            hints.find_rects("abc"),
            vec![vec![RectF::new(5.0, 5.0, 50.0, 10.0)]]
        );
    }

    #[test]
    fn find_matches_case_insensitively_in_reading_order() {
        let hints = OcrHints {
            lines: vec![
                hint(0.0, 0.0, 10.0, 10.0, "General Settings"),
                hint(0.0, 20.0, 10.0, 10.0, "Shortcuts"),
                hint(0.0, 40.0, 10.0, 10.0, "SETTINGS again"),
            ],
            ..OcrHints::default()
        };
        assert_eq!(hints.find("settings"), vec![0, 2]);
        assert_eq!(hints.find("SHORT"), vec![1]);
        assert!(hints.find("missing").is_empty());
    }

    #[test]
    fn an_empty_query_matches_nothing() {
        let hints = OcrHints {
            lines: vec![hint(0.0, 0.0, 10.0, 10.0, "x")],
            ..OcrHints::default()
        };
        assert!(hints.find("").is_empty());
        assert!(hints.find("   ").is_empty());
    }

    /// The sensitive substrings `sensitive_spans` reports for `text`.
    fn flagged(text: &str) -> Vec<&str> {
        sensitive_spans(text).into_iter().map(|r| &text[r]).collect()
    }

    #[test]
    fn sensitive_values_are_flagged_without_their_labels() {
        let cases: &[(&str, &[&str])] = &[
            ("Email: an.nguyen@example.com", &["an.nguyen@example.com"]),
            ("server 10.0.12.7:8080 is up", &["10.0.12.7:8080"]),
            ("Phone: 0912 345 678", &["0912 345 678"]),
            ("Call +84 912 345 678 now", &["+84 912 345 678"]),
            ("(415) 555-2671", &["415) 555-2671"]),
            // OCR reads zeros as the letter O.
            ("+84 912 OOO 111", &["+84 912 OOO 111"]),
            ("Phone: O912 000 111", &["O912 000 111"]),
            ("Card 4111 1111 1111 1111 or 5105 1O51 O510 51OO", &["4111 1111 1111 1111", "5105 1O51 O510 51OO"]),
            ("Card 4111 1111 1111 1111 exp 12/29", &["4111 1111 1111 1111"]),
            ("Password: hunter2", &["hunter2"]),
            ("Authorization: Bearer abc.def.ghi", &["abc.def.ghi"]),
            ("export API_KEY=s3cr3t", &["API_KEY=s3cr3t"]),
            ("key sk-proj-abcdefghij123", &["sk-proj-abcdefghij123"]),
            ("ghp_abcdefghijklmnop1234 pushed", &["ghp_abcdefghijklmnop1234"]),
            ("id AKIAIOSFODNN7EXAMPLE", &["AKIAIOSFODNN7EXAMPLE"]),
            (
                "jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2lnbmF0dXJl",
                &["eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2lnbmF0dXJl"],
            ),
        ];
        for (text, want) in cases {
            assert_eq!(&flagged(text), want, "for {text:?}");
        }
    }

    #[test]
    fn ordinary_text_is_not_flagged() {
        for text in [
            "Release v1.0.0 build 2026-12-04 10:30:00",
            "Order #100234567 shipped",
            "Invoice 4111111111111112 total 12.50",
            "Hey Jude, nakia keyword passes the pin test",
            "Token count: 12",
            "Version 1.2.3.4567",
            "see docs at example.com",
            "Qty 120 450 980",
            "100 200 300 400 500",
            "2026 1204 2026 1205 0001",
            "o 120 450 980",
            "OO OO OO OOO",
        ] {
            assert!(flagged(text).is_empty(), "{text:?} flagged {:?}", flagged(text));
        }
    }

    #[test]
    fn sensitive_rects_cover_only_the_sensitive_words() {
        let r = |x: f32| RectF::new(x, 0.0, 10.0, 10.0);
        let hints = OcrHints {
            lines: vec![Hint {
                rect: RectF::new(0.0, 0.0, 100.0, 10.0),
                text: "Phone: 0912 345 678".to_string(),
                words: vec![
                    (r(0.0), "Phone:".to_string()),
                    (r(20.0), "0912".to_string()),
                    (r(40.0), "345".to_string()),
                    (r(60.0), "678".to_string()),
                ],
            }],
            ..OcrHints::default()
        };
        assert_eq!(hints.sensitive_rects(), vec![r(20.0), r(40.0), r(60.0)]);
    }

    #[test]
    fn sensitive_rects_fall_back_to_the_line_without_word_geometry() {
        let hints = OcrHints {
            lines: vec![
                hint(0.0, 0.0, 100.0, 10.0, "mail me: a@b.io"),
                hint(0.0, 20.0, 100.0, 10.0, "nothing here"),
            ],
            ..OcrHints::default()
        };
        assert_eq!(hints.sensitive_rects(), vec![RectF::new(0.0, 0.0, 100.0, 10.0)]);
    }

    #[test]
    fn clear_drops_a_scan_of_the_previous_image() {
        let key = Key {
            w: 10,
            h: 10,
            scale: 1.0,
        };
        let (tx, rx) = mpsc::channel();
        let mut hints = OcrHints {
            rx: Some(rx),
            pending: Some(key),
            ..OcrHints::default()
        };
        hints.clear();
        let _ = tx.send((vec![hint(0.0, 0.0, 5.0, 5.0, "a@b.io")], None));
        assert!(!hints.poll());
        assert!(!hints.is_scanning());
        assert!(hints.lines().is_empty());
        assert!(hints.sensitive_rects().is_empty());
    }

    /// "Email: a@b.com" over "second line", with word boxes on the first.
    fn contact_lines() -> OcrHints {
        let mut first = hint(10.0, 10.0, 160.0, 20.0, "Email: a@b.com");
        first.words = vec![
            (RectF::new(10.0, 10.0, 60.0, 20.0), "Email:".to_string()),
            (RectF::new(80.0, 10.0, 90.0, 20.0), "a@b.com".to_string()),
        ];
        OcrHints {
            lines: vec![first, hint(10.0, 34.0, 120.0, 20.0, "second line")],
            ..OcrHints::default()
        }
    }

    fn blur(r: RectF) -> ObjectKind {
        ObjectKind::Blur { r, mode: qs_doc::BlurMode::Solid, strength: 12.0 }
    }

    #[test]
    fn redacted_words_never_leave_in_the_text() {
        let mut d = doc();
        // The box Auto-Redact draws: the word, 2 units larger on every side.
        d.push(blur(RectF::new(80.0, 10.0, 90.0, 20.0).inflate(2.0)));
        assert_eq!(contact_lines().text_in(&d, None), "Email:\nsecond line");
    }

    #[test]
    fn a_line_without_word_boxes_is_dropped_whole_when_covered() {
        let mut d = doc();
        d.push(blur(RectF::new(60.0, 34.0, 30.0, 20.0)));
        assert_eq!(contact_lines().text_in(&d, None), "Email: a@b.com");
    }

    #[test]
    fn a_hidden_blur_layer_covers_nothing() {
        let mut d = doc();
        let id = d.push(blur(RectF::new(0.0, 0.0, 400.0, 100.0)));
        assert!(contact_lines().text_in(&d, None).is_empty());
        d.get_mut(id).unwrap().visible = false;
        assert_eq!(contact_lines().text_in(&d, None), "Email: a@b.com\nsecond line");
    }

    #[test]
    fn only_opaque_fills_count_as_covers() {
        let filled = |alpha: f32| {
            let mut d = doc();
            d.push(ObjectKind::Rect {
                r: RectF::new(75.0, 5.0, 100.0, 28.0),
                stroke: qs_doc::Stroke::new(0, 1.0),
                fill: Fill::Solid { rgb: 0, alpha },
                radius: 0.0,
            });
            contact_lines().text_in(&d, None)
        };
        assert_eq!(filled(1.0), "Email:\nsecond line");
        assert_eq!(filled(0.3), "Email: a@b.com\nsecond line");
    }

    #[test]
    fn cropped_and_cut_out_text_is_left_behind() {
        let mut d = doc();
        d.view = RectF::new(0.0, 0.0, 75.0, 100.0);
        assert_eq!(contact_lines().text_in(&d, None), "Email:");

        let mut d = doc();
        d.cutouts.push(qs_doc::Cutout {
            axis: CutoutAxis::Horizontal,
            start: 36.0,
            end: 50.0,
            seam: Default::default(),
        });
        assert_eq!(contact_lines().text_in(&d, None), "Email: a@b.com");
    }

    #[test]
    fn a_crop_does_not_shift_recognized_boxes() {
        // The renderer shows base pixel (40, 30) at output (40 - view.x, ..),
        // so recognized boxes must stay in base-image coordinates.
        let mut base = RgbaImage::from_pixel(100, 80, image::Rgba([255, 255, 255, 255]));
        base.put_pixel(40, 30, image::Rgba([255, 0, 0, 255]));
        let mut d = Document::new(100, 80, 1.0);
        d.view = RectF::new(20.0, 10.0, 60.0, 60.0);
        let out = qs_render::render(&d, &base);
        let found = px_to_doc(40.0, 30.0, 1.0, 1.0, d.scale);
        let shown = d.to_display(PointF::new(found.x, found.y));
        assert_eq!(out.get_pixel(shown.x as u32, shown.y as u32).0, [255, 0, 0, 255]);
    }
}
