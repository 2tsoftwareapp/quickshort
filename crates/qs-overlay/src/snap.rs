//! Smart Snap fallback (#84): find the element under the pointer without
//! any OS accessibility permission by reading edges off the frozen
//! screen pixels.
//!
//! From the pointer position we scan outward for the nearest strong
//! luminance edge in each of the four directions (a window border,
//! panel edge, button outline). The four edges become the suggested
//! rect — on a uniform region nothing qualifies and the caller falls
//! back to plain click behaviour.

use qs_core::Rect;

/// Minimum luma jump across one pixel that counts as an edge.
const EDGE: i32 = 28;
/// How far from the pointer an edge may sit before we give up (px).
const MAX_SCAN: i32 = 800;
/// Smallest snapped rect worth offering.
const MIN_SIDE: i32 = 16;
/// Rows/columns averaged around the pointer to quiet single-pixel noise.
const BAND: i32 = 3;

fn luma(p: u32) -> i32 {
    let r = (p >> 16) & 0xFF;
    let g = (p >> 8) & 0xFF;
    let b = p & 0xFF;
    ((r * 77 + g * 150 + b * 29) >> 8) as i32
}

fn at(px: &[u32], w: i32, h: i32, x: i32, y: i32) -> i32 {
    let x = x.clamp(0, w - 1);
    let y = y.clamp(0, h - 1);
    luma(px[y as usize * w as usize + x as usize])
}

/// Mean luma difference across the vertical edge at column `x` (between
/// x-1 and x), averaged over a ±BAND band around `y`.
fn v_edge(px: &[u32], w: i32, h: i32, x: i32, y: i32) -> i32 {
    let mut sum = 0i32;
    let mut n = 0i32;
    for dy in -BAND..=BAND {
        sum += (at(px, w, h, x, y + dy) - at(px, w, h, x - 1, y + dy)).abs();
        n += 1;
    }
    sum / n
}

fn h_edge(px: &[u32], w: i32, h: i32, x: i32, y: i32) -> i32 {
    let mut sum = 0i32;
    let mut n = 0i32;
    for dx in -BAND..=BAND {
        sum += (at(px, w, h, x + dx, y) - at(px, w, h, x + dx, y - 1)).abs();
        n += 1;
    }
    sum / n
}

/// The rect enclosed by the nearest strong edges around (x, y) in the
/// `w`×`h` 0xRRGGBB image, or `None` on a featureless region.
pub fn snap_rect(px: &[u32], w: i32, h: i32, x: i32, y: i32) -> Option<Rect> {
    if px.len() < (w * h) as usize || w < 4 || h < 4 {
        return None;
    }
    // Nearest edge looking outward — left/top scan backwards from the
    // pointer, right/bottom forwards. An edge at i means px[i-1] is
    // outside and px[i] inside for left/top; for right/bottom it is the
    // first outside px — all four land exactly on the border.
    let find = |range: std::ops::Range<i32>, edge: &dyn Fn(i32) -> i32| {
        range.rev().find(|&i| edge(i) >= EDGE)
    };
    let left = find((x - MAX_SCAN).max(1)..x, &|i| v_edge(px, w, h, i, y))?;
    let right = ((x + 1)..(x + MAX_SCAN).min(w)).find(|&i| v_edge(px, w, h, i, y) >= EDGE)?;
    let top = find((y - MAX_SCAN).max(1)..y, &|i| h_edge(px, w, h, x, i))?;
    let bottom = ((y + 1)..(y + MAX_SCAN).min(h)).find(|&i| h_edge(px, w, h, x, i) >= EDGE)?;

    let r = Rect::new(left, top, (right - left) as u32, (bottom - top) as u32);
    (r.w as i32 >= MIN_SIDE && r.h as i32 >= MIN_SIDE).then_some(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas(w: i32, h: i32, fill: u32) -> Vec<u32> {
        vec![fill; (w * h) as usize]
    }

    fn fill_rect(px: &mut [u32], w: i32, r: (i32, i32, i32, i32), c: u32) {
        for y in r.1..r.1 + r.3 {
            for x in r.0..r.0 + r.2 {
                px[(y * w + x) as usize] = c;
            }
        }
    }

    #[test]
    fn a_bright_window_on_dark_desktop_snaps_to_its_border() {
        let (w, h) = (100, 100);
        let mut px = canvas(w, h, 0x101010);
        fill_rect(&mut px, w, (20, 30, 50, 40), 0xE0E0E0);
        // a click anywhere inside the window lands its exact bounds
        assert_eq!(
            snap_rect(&px, w, h, 40, 50),
            Some(Rect::new(20, 30, 50, 40))
        );
    }

    #[test]
    fn nested_panels_snap_to_the_innermost() {
        let (w, h) = (200, 200);
        let mut px = canvas(w, h, 0x101010);
        fill_rect(&mut px, w, (10, 10, 180, 180), 0x808080); // window
        fill_rect(&mut px, w, (60, 60, 80, 80), 0x202020); // inner panel
                                                           // inside the inner panel → its edges win
        assert_eq!(
            snap_rect(&px, w, h, 100, 100),
            Some(Rect::new(60, 60, 80, 80))
        );
        // between panel edge and window edge → window
        assert_eq!(
            snap_rect(&px, w, h, 30, 30),
            Some(Rect::new(10, 10, 180, 180))
        );
    }

    #[test]
    fn a_featureless_region_offers_nothing() {
        let (w, h) = (100, 100);
        let px = canvas(w, h, 0x808080);
        assert_eq!(snap_rect(&px, w, h, 50, 50), None);
    }

    #[test]
    fn a_thin_line_is_ignored() {
        let (w, h) = (100, 100);
        let mut px = canvas(w, h, 0x101010);
        fill_rect(&mut px, w, (10, 10, 80, 4), 0xFFFFFF); // 4 px tall strip
        assert_eq!(snap_rect(&px, w, h, 50, 12), None);
    }
}
