//! Visual Diff (#85): perceptual pixel comparison for QA regression —
//! a pixelmatch-style pass over two same-sized captures that ignores
//! anti-aliasing fuzz, then groups changed pixels into bounding boxes.
//!
//! `diff()` is O(w*h) single-threaded: a 4K pair lands well under the
//! issue's 300 ms budget, so there is no rayon/SIMD yet. Automatic
//! re-alignment (phase correlation) is a follow-up.

use image::{Rgba, RgbaImage};
use qs_core::Rect;

/// One changed region, in image pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct DiffBox {
    pub rect: Rect,
    /// changed pixels inside the box (for ranking / sorting)
    pub pixels: u32,
}

#[derive(Debug)]
pub struct DiffReport {
    /// fraction of compared pixels that changed (0.0..=1.0)
    pub changed_ratio: f64,
    /// changed pixels total
    pub changed_px: u64,
    /// merged bounding boxes of the changed regions, sorted by area desc
    pub boxes: Vec<DiffBox>,
    /// visualization: `b` dimmed, changed pixels highlighted red,
    /// boxes outlined — ready to save or attach to a report
    pub image: RgbaImage,
}

/// Per-pixel Y-space delta that counts as a change (pixelmatch's 0.1
/// is ~26/255; slightly tighter because screenshots are flat-coloured).
const DELTA: f64 = 32.0;
/// A cluster smaller than this can't be a UI change — it's render noise.
const MIN_BOX_PX: u32 = 6;

fn px_luma(p: &Rgba<u8>) -> f64 {
    0.299 * p[0] as f64 + 0.587 * p[1] as f64 + 0.114 * p[2] as f64
}

/// Is `p` a blend between its darker and lighter neighbours in `img` —
/// the tell-tale of an anti-aliased edge pixel, not a real change?
fn is_aa(img: &RgbaImage, x: u32, y: u32, p: &Rgba<u8>) -> bool {
    let l = px_luma(p);
    let mut lo = f64::MAX;
    let mut hi = f64::MIN;
    for dy in -1i64..=1 {
        for dx in -1i64..=1 {
            if dx == 0 && dy == 0 {
                continue;
            }
            let nx = x as i64 + dx;
            let ny = y as i64 + dy;
            if nx < 0 || ny < 0 || nx >= img.width() as i64 || ny >= img.height() as i64 {
                continue;
            }
            let n = px_luma(img.get_pixel(nx as u32, ny as u32));
            lo = lo.min(n);
            hi = hi.max(n);
        }
    }
    // AA pixels sit strictly between their neighbours' extremes.
    hi - lo > DELTA && l > lo && l < hi
}

/// Compare `a` (before) with `b` (after). They must match in size —
/// the caller re-captures the same region.
pub fn diff(a: &RgbaImage, b: &RgbaImage) -> anyhow::Result<DiffReport> {
    anyhow::ensure!(
        a.dimensions() == b.dimensions(),
        "diff needs same-sized images ({}x{} vs {}x{})",
        a.width(), a.height(), b.width(), b.height()
    );
    let (w, h) = (a.width(), a.height());
    let mut mask = vec![false; (w * h) as usize];
    let mut changed = 0u64;
    for y in 0..h {
        for x in 0..w {
            let pa = a.get_pixel(x, y);
            let pb = b.get_pixel(x, y);
            if pa == pb {
                continue;
            }
            if (px_luma(pa) - px_luma(pb)).abs() < DELTA {
                continue;
            }
            // Anti-aliasing: the changed pixel is a blend of its own
            // neighbourhood in *either* image → not a real edit.
            if is_aa(a, x, y, pa) || is_aa(b, x, y, pb) {
                continue;
            }
            mask[y as usize * w as usize + x as usize] = true;
            changed += 1;
        }
    }
    let boxes = boxes(&mask, w, h);
    let image = render(b, &mask, &boxes);
    Ok(DiffReport {
        changed_ratio: changed as f64 / (w as f64 * h as f64),
        changed_px: changed,
        boxes,
        image,
    })
}

/// 4-connected flood fill over the mask → bounding boxes, small clusters
/// dropped as noise.
fn boxes(mask: &[bool], w: u32, h: u32) -> Vec<DiffBox> {
    let mut seen = vec![false; mask.len()];
    let mut out = Vec::new();
    for y0 in 0..h {
        for x0 in 0..w {
            let i0 = (y0 * w + x0) as usize;
            if !mask[i0] || seen[i0] {
                continue;
            }
            let (mut l, mut r, mut t, mut btm, mut n) = (x0, x0, y0, y0, 0u32);
            let mut stack = vec![(x0, y0)];
            seen[i0] = true;
            while let Some((x, y)) = stack.pop() {
                l = l.min(x);
                r = r.max(x);
                t = t.min(y);
                btm = btm.max(y);
                n += 1;
                for (nx, ny) in [(x + 1, y), (x.wrapping_sub(1), y), (x, y + 1), (x, y.wrapping_sub(1))] {
                    if nx >= w || ny >= h {
                        continue;
                    }
                    let i = (ny * w + nx) as usize;
                    if mask[i] && !seen[i] {
                        seen[i] = true;
                        stack.push((nx, ny));
                    }
                }
            }
            if n >= MIN_BOX_PX {
                out.push(DiffBox {
                    rect: Rect::new(l as i32, t as i32, r - l + 1, btm - t + 1),
                    pixels: n,
                });
            }
        }
    }
    out.sort_by_key(|b| std::cmp::Reverse(b.pixels));
    out
}

/// The after-image darkened, changed pixels in saturated red, each box
/// outlined — one picture that answers "what moved?".
fn render(b: &RgbaImage, mask: &[bool], boxes: &[DiffBox]) -> RgbaImage {
    let mut out = b.clone();
    for (i, p) in out.pixels_mut().enumerate() {
        *p = if mask[i] {
            Rgba([255, 40, 40, 255])
        } else {
            Rgba([
                (p[0] as u16 * 45 / 100) as u8,
                (p[1] as u16 * 45 / 100) as u8,
                (p[2] as u16 * 45 / 100) as u8,
                255,
            ])
        };
    }
    for d in boxes {
        let r = &d.rect;
        let (x0, y0) = (r.x.max(0) as u32, r.y.max(0) as u32);
        let (x1, y1) = (
            (r.x + r.w as i32).max(0).min(b.width() as i32) as u32,
            (r.y + r.h as i32).max(0).min(b.height() as i32) as u32,
        );
        for x in x0..x1 {
            if y0 < b.height() {
                out.put_pixel(x, y0, Rgba([255, 200, 0, 255]));
            }
            if y1 > 0 {
                out.put_pixel(x, y1 - 1, Rgba([255, 200, 0, 255]));
            }
        }
        for y in y0..y1 {
            if x0 < b.width() {
                out.put_pixel(x0, y, Rgba([255, 200, 0, 255]));
            }
            if x1 > 0 {
                out.put_pixel(x1 - 1, y, Rgba([255, 200, 0, 255]));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(w: u32, h: u32, c: [u8; 4]) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba(c))
    }

    #[test]
    fn identical_images_report_zero() {
        let a = img(64, 64, [10, 20, 30, 255]);
        let r = diff(&a, &a).unwrap();
        assert_eq!(r.changed_px, 0);
        assert!(r.boxes.is_empty());
    }

    #[test]
    fn a_changed_block_becomes_one_box() {
        let a = img(100, 100, [200, 200, 200, 255]);
        let mut b = a.clone();
        for y in 30..50 {
            for x in 30..60 {
                b.put_pixel(x, y, Rgba([0, 0, 200, 255]));
            }
        }
        let r = diff(&a, &b).unwrap();
        assert_eq!(r.boxes.len(), 1);
        assert_eq!(r.boxes[0].rect, Rect::new(30, 30, 30, 20));
        assert!(r.changed_ratio > 0.05);
    }

    #[test]
    fn anti_aliased_text_shift_is_not_a_change() {
        // a "glyph": dark core with a soft ramp on both sides; shifting
        // the ramp by a step still reads as AA, not an edit
        let mut a = img(20, 20, [255, 255, 255, 255]);
        let mut b = img(20, 20, [255, 255, 255, 255]);
        for y in 5..15 {
            a.put_pixel(5, y, Rgba([150, 150, 150, 255]));
            a.put_pixel(6, y, Rgba([20, 20, 20, 255]));
            a.put_pixel(7, y, Rgba([150, 150, 150, 255]));
            // same glyph, ramp one step different
            b.put_pixel(5, y, Rgba([170, 170, 170, 255]));
            b.put_pixel(6, y, Rgba([20, 20, 20, 255]));
            b.put_pixel(7, y, Rgba([170, 170, 170, 255]));
        }
        let r = diff(&a, &b).unwrap();
        assert_eq!(r.changed_px, 0, "AA-only shifts must not count");
    }
}
