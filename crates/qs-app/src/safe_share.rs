//! Safe Share: scan an image for sensitive data before it leaves the
//! machine (link share, card share), warn with a count ("2 API keys,
//! 1 email"), and offer to cover the hits first.
//!
//! The detector is `qs_ocr::sensitive` — the same scan the editor's
//! Auto-Redact applies. Geometry is word-level when the engine reports
//! word boxes, falling back to the whole line: covering too much beats
//! leaving a token visible.

use image::RgbaImage;
use qs_ocr::sensitive::{self, Kind};
use std::ops::Range;

/// One sensitive region in image pixels.
#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub kind: Kind,
}

/// What the user picked in the warning dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Cover the hits, then share.
    Redact,
    /// Share the untouched image.
    Original,
    Cancel,
}

/// [`try_scan`] for the share gate. Returns an empty vec when nothing
/// looks sensitive — and also when OCR fails: an engine outage must not
/// block sharing (the editor surfaces the same error in its Smart Move
/// hints instead).
pub fn scan(img: &RgbaImage, lang: &str) -> Vec<Hit> {
    try_scan(img, lang).unwrap_or_else(|e| {
        log::warn!("safe share scan: {e:#}");
        Vec::new()
    })
}

/// Run OCR + the sensitive detector over `img`. An explicit redaction
/// uses this, so a failed scan never yields an image that looks redacted.
pub fn try_scan(img: &RgbaImage, lang: &str) -> anyhow::Result<Vec<Hit>> {
    let lines = qs_ocr::extract_lines(img, lang)?;
    let mut hits = Vec::new();
    for l in &lines {
        if l.w < 1.0 || l.h < 1.0 || l.text.trim().is_empty() {
            continue;
        }
        for f in sensitive::findings(&l.text) {
            for (x, y, w, h) in word_rects(l, &f.range) {
                hits.push(Hit {
                    x,
                    y,
                    w,
                    h,
                    kind: f.kind,
                });
            }
        }
    }
    Ok(hits)
}

/// Pixel rects of the words overlapping `range` inside the line's text —
/// the same forward-scan mapping the editor uses (robust to separators
/// the engine dropped). Falls back to the line rect when a word cannot
/// be located.
fn word_rects(l: &qs_ocr::OcrLine, range: &Range<usize>) -> Vec<(f32, f32, f32, f32)> {
    let line = (l.x, l.y, l.w, l.h);
    if l.words.is_empty() {
        return vec![line];
    }
    let mut off = 0usize;
    let mut spans = Vec::with_capacity(l.words.len());
    for w in &l.words {
        let Some(rel) = l.text.get(off..).and_then(|s| s.find(&w.text)) else {
            return vec![line];
        };
        let ws = off + rel;
        spans.push(ws..ws + w.text.len());
        off = ws + w.text.len();
    }
    let rects: Vec<(f32, f32, f32, f32)> = l
        .words
        .iter()
        .zip(&spans)
        .filter(|(_, span)| span.start < range.end && span.end > range.start)
        .map(|(w, _)| (w.x, w.y, w.w, w.h))
        .collect();
    if rects.is_empty() { vec![line] } else { rects }
}

/// A human count of what was found: "2 API keys, 1 email".
pub fn describe(hits: &[Hit]) -> String {
    const ORDER: [(Kind, &str, &str); 7] = [
        (Kind::Secret, "API key", "API keys"),
        (Kind::BankAccount, "bank account", "bank accounts"),
        (Kind::Card, "card number", "card numbers"),
        (Kind::GovtId, "ID number", "ID numbers"),
        (Kind::Email, "email", "emails"),
        (Kind::Phone, "phone number", "phone numbers"),
        (Kind::IpAddress, "IP address", "IP addresses"),
    ];
    ORDER
        .iter()
        .filter_map(|(k, one, many)| {
            let n = hits.iter().filter(|h| h.kind == *k).count();
            (n > 0).then(|| format!("{n} {}", if n == 1 { one } else { many }))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Paint every hit region opaque, baked into the pixels before upload or
/// copy. Solid on purpose: a mosaic or blur is computed from the text and
/// can stay readable or be reconstructed. A little padding covers OCR
/// boxes that sit tight on the glyphs.
pub fn cover(img: &mut RgbaImage, hits: &[Hit]) {
    const PAD: f32 = 3.0;
    const FILL: image::Rgba<u8> = image::Rgba([0, 0, 0, 255]);
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    for hit in hits {
        let x0 = (hit.x - PAD).max(0.0).floor() as u32;
        let y0 = (hit.y - PAD).max(0.0).floor() as u32;
        let x1 = (hit.x + hit.w + PAD).min(iw).ceil() as u32;
        let y1 = (hit.y + hit.h + PAD).min(ih).ceil() as u32;
        for y in y0..y1 {
            for x in x0..x1 {
                img.put_pixel(x, y, FILL);
            }
        }
    }
}

/// Blocking warning dialog — must run on the UI thread (rfd/NSAlert).
/// Anything but a clear "Redact"/"Original" pick counts as Cancel.
pub fn confirm(hits: &[Hit]) -> Choice {
    let picked = rfd::MessageDialog::new()
        .set_title("Sensitive data detected")
        .set_description(format!(
            "This capture looks like it contains {}.\n\n\
             \"Redact & share\" blacks out those regions before uploading; \
             \"Share anyway\" publishes the original.",
            describe(hits)
        ))
        .set_level(rfd::MessageLevel::Warning)
        .set_buttons(rfd::MessageButtons::YesNoCancelCustom(
            "Redact & share".to_string(),
            "Share anyway".to_string(),
            "Cancel".to_string(),
        ))
        .show();
    match picked {
        rfd::MessageDialogResult::Custom(s) if s == "Redact & share" => Choice::Redact,
        rfd::MessageDialogResult::Custom(s) if s == "Share anyway" => Choice::Original,
        _ => Choice::Cancel,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(kind: Kind) -> Hit {
        Hit {
            x: 0.0,
            y: 0.0,
            w: 10.0,
            h: 10.0,
            kind,
        }
    }

    #[test]
    fn describe_counts_each_kind() {
        let hits = [
            hit(Kind::Secret),
            hit(Kind::Secret),
            hit(Kind::Email),
        ];
        assert_eq!(describe(&hits), "2 API keys, 1 email");
    }

    /// Nothing inside the covered area may depend on what was there, and
    /// nothing outside it may change.
    #[test]
    fn cover_is_opaque_and_keeps_nothing_of_the_original() {
        let strokes = RgbaImage::from_fn(64, 32, |x, y| {
            image::Rgba([(x % 4 * 60) as u8, (y * 8) as u8, 200, 128])
        });
        let word = Hit {
            x: 10.4,
            y: 8.6,
            w: 20.0,
            h: 10.0,
            kind: Kind::Email,
        };
        let mut img = strokes.clone();
        cover(&mut img, &[word]);
        // PAD 3, rounded outwards: x 7..34, y 5..22
        for (x, y, px) in img.enumerate_pixels() {
            if (7..34).contains(&x) && (5..22).contains(&y) {
                assert_eq!(px.0, [0, 0, 0, 255], "({x},{y})");
            } else {
                assert_eq!(px, strokes.get_pixel(x, y), "({x},{y})");
            }
        }
    }

    #[test]
    fn cover_stays_inside_a_small_image() {
        let mut img = RgbaImage::new(8, 8);
        cover(&mut img, &[hit(Kind::Secret)]);
        assert_eq!(img.get_pixel(7, 7).0, [0, 0, 0, 255]);
    }
}
