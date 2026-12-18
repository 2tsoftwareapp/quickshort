//! Visual Diff (#85): perceptual pixel comparison for QA regression —
//! a pixelmatch-style pass over two same-sized captures that ignores
//! anti-aliasing fuzz, then groups changed pixels into bounding boxes.
//!
//! `diff()` scans the raw buffers in row bands across the available
//! cores: a 4K pair lands well under the issue's 300 ms budget without
//! pulling in rayon/SIMD. Automatic re-alignment (phase correlation) is
//! a follow-up.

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

/// A cluster smaller than this can't be a UI change — it's render noise.
const MIN_BOX_PX: u32 = 6;

/// Scaled luma (×1000): `299R + 587G + 114B`. Integer math keeps the
/// hot path in registers; `DELTA_I`/`DELTA` compare the same quantity.
#[inline]
fn luma_s(p: &[u8]) -> i32 {
    299 * p[0] as i32 + 587 * p[1] as i32 + 114 * p[2] as i32
}

/// Is `p` a blend between its darker and lighter neighbours in `img` —
/// the tell-tale of an anti-aliased edge pixel, not a real change?
/// Works on the raw buffer so the scan's candidates don't pay
/// `get_pixel`'s bounds checks and f64 luma per neighbour.
fn is_aa(raw: &[u8], w: u32, h: u32, x: u32, y: u32, p: &[u8; 4]) -> bool {
    let (w, h) = (w as i64, h as i64);
    let stride = w as usize * 4;
    let l = luma_s(p);
    let mut lo = i32::MAX;
    let mut hi = i32::MIN;
    for dy in -1i64..=1 {
        let ny = y as i64 + dy;
        if ny < 0 || ny >= h {
            continue;
        }
        let row = ny as usize * stride;
        for dx in -1i64..=1 {
            if dx == 0 && dy == 0 {
                continue;
            }
            let nx = x as i64 + dx;
            if nx < 0 || nx >= w {
                continue;
            }
            let n = luma_s(&raw[row + nx as usize * 4..row + nx as usize * 4 + 3]);
            lo = lo.min(n);
            hi = hi.max(n);
        }
    }
    // AA pixels sit strictly between their neighbours' extremes.
    hi - lo > DELTA_I && l > lo && l < hi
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
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(8)
        .min(h as usize);
    // Row bands — each worker owns a disjoint mask slice; `is_aa` only
    // ever reads the source images, so bands can overlap neighbours
    // freely. Edge rows go to the first/last band by construction.
    let band = (h as usize).div_ceil(threads);
    let ab = a.as_raw();
    let bb = b.as_raw();
    let mut changed = 0u64;
    std::thread::scope(|s| {
        let mut workers = Vec::new();
        for (i, band_mask) in mask.chunks_mut(band * w as usize).enumerate() {
            let (ab, bb) = (ab, bb);
            let y0 = i * band;
            let rows = band.min(h as usize - y0);
            workers.push(s.spawn(move || scan_band(ab, bb, w, h, y0 as u32, rows as u32, band_mask)));
        }
        for wrk in workers {
            changed += wrk.join().unwrap_or(0);
        }
    });
    let boxes = boxes(&mask, w, h);
    let image = render(b, &mask, &boxes);
    Ok(DiffReport {
        changed_ratio: changed as f64 / (w as f64 * h as f64),
        changed_px: changed,
        boxes,
        image,
    })
}

/// Compare rows `y0..y0+rows`, writing hits into `band_mask` (indexed
/// from the band's first row). Flat-buffer scan: integer luma and a
/// raw u32 equality check keep the common "identical" path at a few ns
/// per pixel; the expensive AA neighbourhood test only runs on real
/// change candidates.
fn scan_band(
    ab: &[u8],
    bb: &[u8],
    w: u32,
    bh: u32,
    y0: u32,
    rows: u32,
    band_mask: &mut [bool],
) -> u64 {
    let mut changed = 0u64;
    let stride = w as usize * 4;
    for y in y0..y0 + rows {
        let base = y as usize * stride;
        for x in 0..w {
            let i = base + x as usize * 4;
            if ab[i..i + 4] == bb[i..i + 4] {
                continue;
            }
            // Scaled-integer luma delta — exactly the f64 `DELTA` test
            // (|Δ| < 32 ⇔ |Δ×1000| < 32000) without the float math.
            let dl = (299 * (ab[i] as i32 - bb[i] as i32)
                + 587 * (ab[i + 1] as i32 - bb[i + 1] as i32)
                + 114 * (ab[i + 2] as i32 - bb[i + 2] as i32))
            .abs();
            if dl < DELTA_I {
                continue;
            }
            let pa: &[u8; 4] = ab[i..i + 4].try_into().unwrap();
            let pb: &[u8; 4] = bb[i..i + 4].try_into().unwrap();
            // Anti-aliasing: the changed pixel is a blend of its own
            // neighbourhood in *either* image → not a real edit.
            if is_aa(ab, w, bh, x, y, pa) || is_aa(bb, w, bh, x, y, pb) {
                continue;
            }
            band_mask[(y - y0) as usize * w as usize + x as usize] = true;
            changed += 1;
        }
    }
    changed
}

/// `DELTA` × 1000 — the luma weights applied before the comparison.
const DELTA_I: i32 = 32_000;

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
/// outlined — one picture that answers "what moved?". The dim pass runs
/// over row bands in parallel for the same reason `diff` does.
fn render(b: &RgbaImage, mask: &[bool], boxes: &[DiffBox]) -> RgbaImage {
    let mut out = b.clone();
    let stride = b.width() as usize * 4;
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(8)
        .min(b.height() as usize)
        .max(1);
    {
        let raw = out.as_mut();
        let rows_per = (b.height() as usize).div_ceil(threads);
        std::thread::scope(|s| {
            for (bi, band) in raw.chunks_mut(rows_per * stride).enumerate() {
                let base = bi * rows_per * b.width() as usize;
                s.spawn(move || {
                    for (i, p) in band.chunks_mut(4).enumerate() {
                        if mask[base + i] {
                            p.copy_from_slice(&[255, 40, 40, 255]);
                        } else {
                            p[0] = (p[0] as u16 * 45 / 100) as u8;
                            p[1] = (p[1] as u16 * 45 / 100) as u8;
                            p[2] = (p[2] as u16 * 45 / 100) as u8;
                            p[3] = 255;
                        }
                    }
                });
            }
        });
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

    #[test]
    fn four_k_diff_stays_fast() {
        use std::time::Instant;
        let (w, h) = (3840u32, 2160u32);
        let a = image::RgbaImage::from_fn(w, h, |x, y| {
            image::Rgba([(x % 251) as u8, (y % 241) as u8, 128, 255])
        });
        let mut b = a.clone();
        // scatter ~1% changed pixels — a worst-case for the AA pass
        for y in (0..h).step_by(10) {
            for x in (0..w).step_by(10) {
                b.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        let t = Instant::now();
        let rep = diff(&a, &b).unwrap();
        let ms = t.elapsed().as_millis();
        eprintln!("4K diff: {ms}ms, boxes={}", rep.boxes.len());
        // The issue's 300 ms budget is about the shipped binary: release
        // asserts it exactly; debug gets a loose bound that still catches
        // a quadratic regression in CI.
        let budget: u128 = if cfg!(debug_assertions) { 1500 } else { 300 };
        assert!(ms < budget, "diff took {ms}ms");
        assert!(rep.changed_px > 0);
    }
}
