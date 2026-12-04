//! QR code reading. Pure Rust (`rqrr`), so it works the same on every
//! platform and needs no OCR engine.

use image::RgbaImage;

/// Payloads of every QR code found in `img`, in detection order, without
/// duplicates. Codes that are found but fail to decode are skipped.
///
/// Dark-themed pages often draw light modules on a dark background, which
/// the detector does not look for, so an inverted pass runs when the normal
/// one finds nothing.
pub fn decode(img: &RgbaImage) -> Vec<String> {
    let found = decode_luma(img, false);
    if found.is_empty() {
        decode_luma(img, true)
    } else {
        found
    }
}

fn decode_luma(img: &RgbaImage, invert: bool) -> Vec<String> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let mut prepared = rqrr::PreparedImage::prepare_from_greyscale(w, h, |x, y| {
        let p = img.get_pixel(x as u32, y as u32).0;
        // Transparent pixels read as white: a QR pasted on a transparent
        // canvas still needs its quiet zone.
        let a = p[3] as u32;
        let luma = (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000;
        let v = (luma * a + 255 * (255 - a)) / 255;
        if invert {
            255 - v as u8
        } else {
            v as u8
        }
    });
    let mut out: Vec<String> = Vec::new();
    for grid in prepared.detect_grids() {
        if let Ok((_, text)) = grid.decode() {
            if !out.contains(&text) {
                out.push(text);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    /// `text` as a QR code, `scale` px per module, with a 4-module quiet
    /// zone, drawn dark-on-light or light-on-dark.
    fn qr_image(text: &str, scale: u32, inverted: bool) -> RgbaImage {
        let code = qrcode::QrCode::new(text.as_bytes()).unwrap();
        let n = code.width() as u32;
        let colors = code.to_colors();
        let side = (n + 8) * scale;
        let (dark, light) = if inverted {
            (Rgba([240, 240, 240, 255]), Rgba([20, 20, 30, 255]))
        } else {
            (Rgba([0, 0, 0, 255]), Rgba([255, 255, 255, 255]))
        };
        RgbaImage::from_fn(side, side, |x, y| {
            let (mx, my) = (x / scale, y / scale);
            let inside = (4..n + 4).contains(&mx) && (4..n + 4).contains(&my);
            if inside && colors[((my - 4) * n + (mx - 4)) as usize] == qrcode::Color::Dark {
                dark
            } else {
                light
            }
        })
    }

    #[test]
    fn reads_a_qr_code() {
        let img = qr_image("https://quickshort.app/?q=1", 4, false);
        assert_eq!(decode(&img), vec!["https://quickshort.app/?q=1".to_string()]);
    }

    #[test]
    fn reads_a_light_on_dark_qr_code() {
        let img = qr_image("WIFI:S:office;T:WPA;P:secret;;", 4, true);
        assert_eq!(decode(&img), vec!["WIFI:S:office;T:WPA;P:secret;;".to_string()]);
    }

    #[test]
    fn reads_a_qr_code_inside_a_larger_screenshot() {
        let code = qr_image("hello", 3, false);
        let mut img = RgbaImage::from_pixel(640, 400, Rgba([245, 245, 250, 255]));
        image::imageops::overlay(&mut img, &code, 300, 120);
        assert_eq!(decode(&img), vec!["hello".to_string()]);
    }

    #[test]
    fn an_image_without_a_code_decodes_to_nothing() {
        let img = RgbaImage::from_pixel(120, 80, Rgba([200, 200, 200, 255]));
        assert!(decode(&img).is_empty());
        assert!(decode(&RgbaImage::new(0, 0)).is_empty());
    }
}
