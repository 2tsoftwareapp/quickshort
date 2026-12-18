//! Minimal PDF writer for report packs (#83): one text page (title +
//! environment + steps as selectable Helvetica) followed by a page per
//! evidence image. Each image page carries an **invisible OCR text
//! layer** — words drawn with text-render-mode 3 exactly where the
//! engine saw them, so Cmd+F and drag-select find the text in the
//! screenshot like a scanned-document PDF.
//!
//! Hand-rolled instead of pulling `printpdf`/`typst`: a report PDF is
//! pages + JPEG XObjects + base-14 text, which is ~150 lines and keeps
//! the crate dependency-free.

use anyhow::Result;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::Path;

/// A4 in PDF points.
const PAGE_W: f32 = 595.0;
const PAGE_H: f32 = 842.0;
const MARGIN: f32 = 40.0;

/// One OCR'd word positioned in image-pixel space (top-left origin) —
/// the caller maps `qs_ocr::OcrLine`s into these without qs-report
/// needing the OCR crate.
#[derive(Clone, Debug)]
pub struct TextSpan {
    pub text: String,
    pub x: f32,
    pub y: f32,
    /// Word height in image px — becomes the PDF font size.
    pub h: f32,
}

/// One evidence screenshot plus its OCR layer.
pub struct PdfImage {
    /// JPEG bytes (DCTDecode) — encode at whatever quality the caller
    /// likes; the PDF keeps them untouched.
    pub jpeg: Vec<u8>,
    pub w: u32,
    pub h: u32,
    pub words: Vec<TextSpan>,
}

/// Write `REPORT.pdf`: page 1 is the visible report body (title +
/// `body_lines`), then one page per image with the OCR layer baked in.
pub fn write(path: &Path, title: &str, body_lines: &[String], images: &[PdfImage]) -> Result<()> {
    let mut pdf = Vec::new();
    let mut offsets: Vec<usize> = Vec::new();
    let push_obj = |pdf: &mut Vec<u8>, offsets: &mut Vec<usize>, body: &str| {
        offsets.push(pdf.len());
        writeln!(pdf, "{} 0 obj\n{body}\nendobj", offsets.len()).unwrap();
    };

    pdf.extend(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".as_slice());

    // Object plan:
    //   1 catalog, 2 pages, 3 font
    //   4 text-page, 5 text-content
    //   per image i: page obj, content obj, image obj
    let n_img = images.len();
    let kids: Vec<String> = (0..=n_img)
        .map(|i| {
            if i == 0 {
                "4 0 R".to_string()
            } else {
                format!("{} 0 R", 6 + (i - 1) * 3)
            }
        })
        .collect();
    push_obj(&mut pdf, &mut offsets, "<< /Type /Catalog /Pages 2 0 R >>");
    push_obj(
        &mut pdf,
        &mut offsets,
        &format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), kids.len()),
    );
    push_obj(&mut pdf, &mut offsets, "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");

    // Page 1: report text.
    push_obj(
        &mut pdf,
        &mut offsets,
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R >> >> /Contents 5 0 R >>",
    );
    let mut c = String::from("BT /F1 18 Tf ");
    let mut y = PAGE_H - MARGIN;
    write!(c, "1 0 0 1 {MARGIN} {y:.1} Tm ").unwrap();
    write!(c, "({}) Tj ", esc(title)).unwrap();
    y -= 26.0;
    for line in body_lines {
        if y < MARGIN {
            break; // one text page is enough for a bug report
        }
        write!(c, "/F1 11 Tf 1 0 0 1 {MARGIN} {y:.1} Tm ({}) Tj ", esc(line)).unwrap();
        y -= 15.0;
    }
    c.push_str("ET");
    push_obj(&mut pdf, &mut offsets, &format!("<< /Length {} >>\nstream\n{c}\nendstream", c.len()));

    // Image pages.
    for (i, img) in images.iter().enumerate() {
        let (content_obj, image_obj) = (7 + i * 3, 8 + i * 3);
        push_obj(
            &mut pdf,
            &mut offsets,
            &format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 3 0 R >> /XObject << /Im{i} {image_obj} 0 R >> >> /Contents {content_obj} 0 R >>"
            ),
        );
        // Fit the image inside the margins, keep aspect.
        let avail_w = PAGE_W - 2.0 * MARGIN;
        let avail_h = PAGE_H - 2.0 * MARGIN;
        let s = (avail_w / img.w as f32).min(avail_h / img.h as f32);
        let (dw, dh) = (img.w as f32 * s, img.h as f32 * s);
        let (ox, oy) = ((PAGE_W - dw) / 2.0, MARGIN);
        let mut c = format!("q {dw:.2} 0 0 {dh:.2} {ox:.2} {oy:.2} cm /Im{i} Do Q\n");
        // Invisible OCR layer: image px → page pt, y flipped.
        if !img.words.is_empty() {
            c.push_str("BT 3 Tr ");
            for w in &img.words {
                let fs = (w.h * s).max(4.0);
                let (px, py) = (ox + w.x * s, oy + (img.h as f32 - w.y - w.h) * s);
                write!(
                    c,
                    "/F1 {fs:.1} Tf 1 0 0 1 {px:.2} {py:.2} Tm ({}) Tj ",
                    esc(&w.text)
                )
                .unwrap();
            }
            c.push_str("ET\n");
        }
        push_obj(&mut pdf, &mut offsets, &format!("<< /Length {} >>\nstream\n{c}\nendstream", c.len()));
        // The JPEG stream is written by hand (binary body) but still
        // needs an object number and an xref entry.
        offsets.push(pdf.len());
        write!(
            pdf,
            "{} 0 obj\n<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            offsets.len(),
            img.w,
            img.h,
            img.jpeg.len()
        )?;
        pdf.extend(&img.jpeg);
        pdf.extend(b"\nendstream\nendobj\n");
    }

    let xref = pdf.len();
    write!(pdf, "xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1)?;
    for off in &offsets {
        writeln!(pdf, "{off:010} 00000 n ")?;
    }
    write!(
        pdf,
        "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF",
        offsets.len() + 1
    )?;
    std::fs::write(path, &pdf)?;
    Ok(())
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)")
        // PDF text is byte-oriented WinAnsi; non-latin-1 bytes would be
        // mojibake, so degrade them rather than corrupt the file.
        .chars()
        .map(|ch| if (ch as u32) < 256 { ch } else { '?' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn jpeg() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(40, 20, image::Rgba([200, 100, 50, 255]));
        let mut buf = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut buf)
            .encode_image(&image::DynamicImage::ImageRgba8(img))
            .unwrap();
        buf
    }

    #[test]
    fn pdf_has_pages_jpeg_and_an_invisible_text_layer() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("r.pdf");
        write(
            &out,
            "Bug: login fails",
            &["Step 1: click Login".into(), "Actual: error 500".into()],
            &[PdfImage {
                jpeg: jpeg(),
                w: 40,
                h: 20,
                words: vec![TextSpan {
                    text: "Login".into(),
                    x: 5.0,
                    y: 6.0,
                    h: 8.0,
                }],
            }],
        )
        .unwrap();
        let pdf = std::fs::read(&out).unwrap();
        let s = String::from_utf8_lossy(&pdf);
        assert!(s.starts_with("%PDF-1.4"));
        assert!(s.contains("/DCTDecode"), "image must embed as JPEG");
        assert!(s.contains("3 Tr"), "OCR layer must use invisible text mode");
        assert!(s.contains("(Login)"), "OCR word must be in the content stream");
        assert!(s.contains("Bug: login fails"));
        assert!(s.contains("startxref\n"), "needs an xref table");
        // rough structural sanity: two pages
        assert_eq!(s.matches("/Type /Page ").count(), 2);
    }

    #[test]
    fn escaping_and_non_latin_degrade_safely() {
        assert_eq!(esc("a(b)c\\d"), "a\\(b\\)c\\\\d");
        assert_eq!(esc("lỗi"), "l?i");
    }
}
