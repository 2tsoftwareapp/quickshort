//! Shared SDF primitives and the alpha-blending pixel target used by the
//! toolbar icons and the annotation renderer.

#[inline]
pub fn seg_sdf(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let (dx, dy) = (bx - ax, by - ay);
    let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
    ((px - ax - dx * t).powi(2) + (py - ay - dy * t).powi(2)).sqrt()
}

/// Signed distance to a rounded-rect boundary (negative inside).
#[inline]
pub fn rrect_sdf(px: f64, py: f64, cx: f64, cy: f64, hw: f64, hh: f64, r: f64) -> f64 {
    // clamp: a corner radius past either half-extent no longer rounds a
    // rectangle — the SDF degenerates into a lens/ellipse. Capsule ends
    // want exactly r = hh, not the bulge an unclamped radius produces.
    let r = r.min(hw).min(hh);
    let qx = (px - cx).abs() - (hw - r);
    let qy = (py - cy).abs() - (hh - r);
    let (ox, oy) = (qx.max(0.0), qy.max(0.0));
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

/// Approximate signed distance to an ellipse boundary (negative inside) —
/// Newton step `(k - 1) / |∇k|` on the implicit `x²/rx² + y²/ry² = 1`.
#[inline]
pub fn ellipse_sdf(px: f64, py: f64, cx: f64, cy: f64, rx: f64, ry: f64) -> f64 {
    let dx = px - cx;
    let dy = py - cy;
    let k = dx * dx / (rx * rx) + dy * dy / (ry * ry);
    let gx = 2.0 * dx / (rx * rx);
    let gy = 2.0 * dy / (ry * ry);
    (k - 1.0) / (gx * gx + gy * gy).sqrt().max(1e-6)
}

/// Coverage of a stroke of logical width `w` centered on `sdf` (logical dist).
#[inline]
pub fn stroke_cov(sdf_l: f64, w: f64, scale: f64) -> f64 {
    (w / 2.0 + 0.5 - sdf_l.abs() * scale).clamp(0.0, 1.0)
}

/// Coverage of a fill of the region with `sdf <= 0` (logical dist).
#[inline]
pub fn fill_cov(sdf_l: f64, scale: f64) -> f64 {
    (0.5 - sdf_l * scale).clamp(0.0, 1.0)
}

/// Frosted backdrop — the cheap imitation of a real vibrancy material:
/// the window buffer already holds exactly what the user sees beneath a
/// floating dock, so copying that region and averaging it down to a coarse
/// grid is a blur in everything but name. Sampling it back with bilinear
/// interpolation reads smooth, and a tint pass on top sells the glass.
///
/// Unlike real Liquid Glass this is a still photograph — it does not
/// update when content behind the panel moves — but overlay panels sit
/// over a frozen captured frame, where a still *is* the truth.
pub struct Frost {
    /// coarse grid, row-major, 0xRRGGBB — each cell the mean of STEP²
    /// device pixels of the source region
    cells: Vec<u32>,
    /// grid dimensions in cells
    gw: usize,
    gh: usize,
    /// device-pixel origin of the sampled region in the source buffer
    ox: f64,
    oy: f64,
}

/// device px per grid cell — large enough to read as blur, small enough
/// to keep tint fidelity over gradients
const FROST_STEP: f64 = 10.0;

impl Frost {
    /// Copy the `buf` region under the logical rect `(x, y, w, h)` (plus a
    /// small bleed so the blur does not cut off at the rim) and average it
    /// into the coarse grid. `scale` = device px per logical px.
    pub fn capture(buf: &[u32], sw: usize, sh: usize, r: (f64, f64, f64, f64), scale: f64) -> Self {
        let (x, y, w, h) = r;
        let bleed = FROST_STEP;
        let (px0, py0) = ((x * scale - bleed).max(0.0), (y * scale - bleed).max(0.0));
        let (px1, py1) = (
            ((x + w) * scale + bleed).min(sw as f64),
            ((y + h) * scale + bleed).min(sh as f64),
        );
        let (rw, rh) = (px1 - px0, py1 - py0);
        if rw < 4.0 || rh < 4.0 {
            return Self {
                cells: Vec::new(),
                gw: 0,
                gh: 0,
                ox: px0,
                oy: py0,
            };
        }
        let gw = (rw / FROST_STEP).ceil() as usize;
        let gh = (rh / FROST_STEP).ceil() as usize;
        let mut cells = vec![0u32; gw * gh];
        for gy in 0..gh {
            for gx in 0..gw {
                let (cx0, cy0) = (px0 + gx as f64 * FROST_STEP, py0 + gy as f64 * FROST_STEP);
                let (cx1, cy1) = ((cx0 + FROST_STEP).min(px1), (cy0 + FROST_STEP).min(py1));
                let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
                // strided mean — every 2nd px in each axis is within 4%
                // of the true average and 4x cheaper
                let mut sy = cy0 as usize;
                while sy < cy1 as usize && sy < sh {
                    let mut sx = cx0 as usize;
                    while sx < cx1 as usize && sx < sw {
                        let p = buf[sy * sw + sx];
                        r += ((p >> 16) & 0xFF) as u64;
                        g += ((p >> 8) & 0xFF) as u64;
                        b += (p & 0xFF) as u64;
                        n += 1;
                        sx += 2;
                    }
                    sy += 2;
                }
                let n = n.max(1);
                cells[gy * gw + gx] =
                    (((r / n) as u32) << 16) | (((g / n) as u32) << 8) | (b / n) as u32;
            }
        }
        Self {
            cells,
            gw,
            gh,
            ox: px0,
            oy: py0,
        }
    }

    /// Bilinear sample at device-pixel coords in the source buffer space.
    pub fn sample(&self, px: f64, py: f64) -> Option<u32> {
        if self.gw == 0 || self.gh == 0 {
            return None;
        }
        let fx = (px - self.ox) / FROST_STEP - 0.5;
        let fy = (py - self.oy) / FROST_STEP - 0.5;
        let (x0, y0) = (fx.floor(), fy.floor());
        let (tx, ty) = (fx - x0, fy - y0);
        let at = |x: i32, y: i32| -> u32 {
            let x = x.clamp(0, self.gw as i32 - 1) as usize;
            let y = y.clamp(0, self.gh as i32 - 1) as usize;
            self.cells[y * self.gw + x]
        };
        let (x0i, y0i) = (x0 as i32, y0 as i32);
        let (c00, c10, c01, c11) = (
            at(x0i, y0i),
            at(x0i + 1, y0i),
            at(x0i, y0i + 1),
            at(x0i + 1, y0i + 1),
        );
        let ch = |shift: u32| {
            let v = |c: u32| ((c >> shift) & 0xFF) as f64;
            (v(c00) * (1.0 - tx) * (1.0 - ty)
                + v(c10) * tx * (1.0 - ty)
                + v(c01) * (1.0 - tx) * ty
                + v(c11) * tx * ty)
                .round() as u32
        };
        Some((ch(16) << 16) | (ch(8) << 8) | ch(0))
    }
}

/// Glass card — the Liquid Glass signature baked into pixels: soft drop
/// shadow, a subtle top-to-bottom gradient fill, a hairline rim, and a
/// brighter 1px edge along the top half (edge refraction).
///
/// `top`/`bot` are the fill colors; keep them close for a quiet surface.
pub fn glass_card(cv: &mut Canvas, r: (f64, f64, f64, f64), rad: f64, top: u32, bot: u32) {
    let (x, y, w, h) = r;
    let s = cv.scale;
    let pad = 10.0; // shadow reach, logical px
    let (x0, y0) = (((x - pad) * s) as i32, ((y - pad) * s) as i32);
    let (x1, y1) = (((x + w + pad) * s) as i32, ((y + h + pad) * s) as i32);
    let cy = y + h / 2.0;
    for py in y0.max(0)..y1.min(cv.h as i32) {
        for px in x0.max(0)..x1.min(cv.w as i32) {
            let lx = px as f64 / s + 0.5 / s;
            let ly = py as f64 / s + 0.5 / s;
            let d = rrect_sdf(lx, ly, x + w / 2.0, cy, w / 2.0, h / 2.0, rad);
            if d > 0.0 {
                // soft shadow: offset down 1.5px, alpha falls off with distance
                let sd = rrect_sdf(lx, ly, x + w / 2.0, cy + 1.5, w / 2.0, h / 2.0, rad);
                if sd > 0.0 {
                    let a = 0.32 * (1.0 - sd / pad).clamp(0.0, 1.0);
                    if a > 0.002 {
                        cv.blend(px, py, qs_theme::pal().shadow, a);
                    }
                }
                continue;
            }
            // fill: vertical gradient
            let t = ((ly - y) / h).clamp(0.0, 1.0);
            let rgb = lerp_rgb(top, bot, t);
            let cov = fill_cov(d, s);
            cv.blend(px, py, rgb, cov);
            // rim: hairline all around + stronger light edge on the top half
            let rim = stroke_cov(d, 0.6, s) * 0.10;
            if rim > 0.0 {
                cv.blend(px, py, qs_theme::pal().on_hud, rim);
            }
            if ly < cy {
                let topness = (1.0 - (ly - y) / (h / 2.0)).clamp(0.0, 1.0);
                let glow = stroke_cov(d, 1.0, s) * 0.22 * topness;
                if glow > 0.0 {
                    cv.blend(px, py, qs_theme::pal().on_hud, glow);
                }
            }
        }
    }
}

#[inline]
pub fn lerp_rgb(a: u32, b: u32, t: f64) -> u32 {
    let f = |sh: u32| ((a >> sh) & 0xFF) as f64 * (1.0 - t) + ((b >> sh) & 0xFF) as f64 * t;
    (f(16) as u32) << 16 | (f(8) as u32) << 8 | f(0) as u32
}

/// Physical-px drawing target: alpha-blends packed 0xRRGGBB over opaque
/// pixels (per-channel mix — no cross-channel carry).
pub struct Canvas<'a> {
    pub buf: &'a mut [u32],
    pub w: usize,
    pub h: usize,
    /// logical -> physical ratio
    pub scale: f64,
    /// Global opacity multiplier for the intro fade — every coverage is
    /// scaled by this, so a whole chrome layer can fade in without any
    /// extra compositing passes.
    pub alpha: f64,
}

impl<'a> Canvas<'a> {
    pub fn new(buf: &'a mut [u32], w: usize, h: usize, scale: f64) -> Self {
        Self {
            buf,
            w,
            h,
            scale,
            alpha: 1.0,
        }
    }
}

impl Canvas<'_> {
    #[inline]
    pub fn blend(&mut self, x: i32, y: i32, rgb: u32, a: f64) {
        let a = a * self.alpha;
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 || a <= 0.0 {
            return;
        }
        let i = y as usize * self.w + x as usize;
        let d = self.buf[i];
        let mix = |s: u8, d: u8| (s as f64 * a + d as f64 * (1.0 - a)).round() as u32;
        self.buf[i] = mix((rgb >> 16) as u8, (d >> 16) as u8) << 16
            | mix((rgb >> 8) as u8, (d >> 8) as u8) << 8
            | mix(rgb as u8, d as u8);
    }

    /// Source-over onto a **premultiplied-alpha** destination — the chrome
    /// layer's pixel format. `buf` holds `A<<24 | B<<16 | G<<8 | R` so the
    /// little-endian byte order is R,G,B,A (what NSBitmapImageRep/wl_shm
    /// ARGB8888 want); `rgb` is a straight 0xRRGGBB color at coverage `a`.
    /// Chrome surfaces must start fully transparent (`buf` = 0).
    #[inline]
    pub fn blend_over(&mut self, x: i32, y: i32, rgb: u32, a: f64) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 || a <= 0.0 {
            return;
        }
        let a = a.min(1.0);
        let i = y as usize * self.w + x as usize;
        let d = self.buf[i];
        let ia = 1.0 - a;
        let oa = a * 255.0 + (d >> 24) as f64 * ia;
        let or_ = ((rgb >> 16) & 0xFF) as f64 * a + (d & 0xFF) as f64 * ia;
        let og = ((rgb >> 8) & 0xFF) as f64 * a + ((d >> 8) & 0xFF) as f64 * ia;
        let ob = (rgb & 0xFF) as f64 * a + ((d >> 16) & 0xFF) as f64 * ia;
        self.buf[i] = (oa.round() as u32) << 24
            | (ob.round() as u32) << 16
            | (og.round() as u32) << 8
            | or_.round() as u32;
    }
}
