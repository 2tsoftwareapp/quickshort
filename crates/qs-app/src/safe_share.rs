//! Safe Share: scan an image for sensitive data before it leaves the
//! machine (link share, card share), warn with a count ("2 API keys,
//! 1 email"), and offer to pixelate the hits first.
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
    /// Pixelate the hits, then share.
    Redact,
    /// Share the untouched image.
    Original,
    Cancel,
}

/// Run OCR + the sensitive detector over `img`. Returns an empty vec
/// when nothing looks sensitive — and also when OCR fails: an engine
/// outage must not block sharing (the editor surfaces the same error
/// in its Smart Move hints instead).
pub fn scan(img: &RgbaImage, lang: &str) -> Vec<Hit> {
    let lines = match qs_ocr::extract_lines(img, lang) {
        Ok(l) => l,
        Err(e) => {
            log::warn!("safe share scan: {e:#}");
            return Vec::new();
        }
    };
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
    hits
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

/// Pixelate every hit region in place — a real redaction baked into the
/// pixels before upload/copy, not an overlay. A little padding covers
/// OCR boxes that sit tight on the glyphs.
pub fn pixelate(img: &mut RgbaImage, hits: &[Hit]) {
    const PAD: f32 = 3.0;
    // Block size relative to the region height: glyphs get ~4-6 blocks
    // vertically — unrecognizable, still visibly "this was hidden".
    const BLOCK: f32 = 6.0;
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    for hit in hits {
        let x0 = (hit.x - PAD).max(0.0) as u32;
        let y0 = (hit.y - PAD).max(0.0) as u32;
        let x1 = (hit.x + hit.w + PAD).min(iw) as u32;
        let y1 = (hit.y + hit.h + PAD).min(ih) as u32;
        let (w, h) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
        if w == 0 || h == 0 {
            continue;
        }
        let small_w = ((w as f32 / (hit.h + 2.0 * PAD) * BLOCK).max(1.0)) as u32;
        let small_h = ((h as f32 / (hit.h + 2.0 * PAD) * BLOCK).max(1.0)) as u32;
        let sub = image::imageops::crop_imm(img, x0, y0, w, h).to_image();
        let tiny = image::imageops::resize(&sub, small_w, small_h, image::imageops::FilterType::Nearest);
        let blocky = image::imageops::resize(&tiny, w, h, image::imageops::FilterType::Nearest);
        image::imageops::overlay(img, &blocky, x0 as i64, y0 as i64);
    }
}

/// Blocking warning dialog — must run on the UI thread (rfd/NSAlert).
/// Anything but a clear "Redact"/"Original" pick counts as Cancel.
pub fn confirm(hits: &[Hit]) -> Choice {
    let picked = rfd::MessageDialog::new()
        .set_title("Sensitive data detected")
        .set_description(format!(
            "This capture looks like it contains {}.\n\n\
             \"Redact & share\" pixelates those regions before uploading; \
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

    #[test]
    fn pixelate_blurs_the_region() {
        // gradient: block-resample must not leave pixels as-is
        let mut img = RgbaImage::new(64, 16);
        for y in 0..16u32 {
            for x in 0..64u32 {
                img.put_pixel(x, y, image::Rgba([(x * 4) as u8, (y * 8) as u8, 128, 255]));
            }
        }
        let before = img.clone();
        pixelate(&mut img, &[hit(Kind::Secret)]);
        // a sizeable share of hit pixels changed (nearest resampling can
        // leave a sampled source pixel at its value)
        let changed = (0..13)
            .flat_map(|y| (0..13).map(move |x| (x, y)))
            .filter(|&(x, y)| img.get_pixel(x, y) != before.get_pixel(x, y))
            .count();
        assert!(changed > 40, "only {changed}/169 hit pixels changed");
        // pixels outside it did not
        assert_eq!(img.get_pixel(50, 5), before.get_pixel(50, 5));
    }
}
