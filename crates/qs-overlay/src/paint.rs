//! Software painting of the overlay: primitives, loupe and the per-window draw pass.

use super::*;

/// Stroke a `thick`-px rect outline into the physical buffer (clipped).
#[allow(clippy::too_many_arguments)]
fn frame_rect(
    buf: &mut [u32],
    sw: usize,
    sh: usize,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    thick: i32,
    rgb: u32,
) {
    for i in 0..thick {
        for x in x0..x1 {
            for yy in [y0 + i, y1 - 1 - i] {
                if x >= 0 && yy >= 0 && (x as usize) < sw && (yy as usize) < sh {
                    buf[yy as usize * sw + x as usize] = rgb;
                }
            }
        }
        for y in y0..y1 {
            for xx in [x0 + i, x1 - 1 - i] {
                if xx >= 0 && y >= 0 && (xx as usize) < sw && (y as usize) < sh {
                    buf[y as usize * sw + xx as usize] = rgb;
                }
            }
        }
    }
}

/// `frame_rect` with source-over alpha — the selection outline's dark
/// under-stroke is translucent so it reads as a shadow, not a slab.
#[allow(clippy::too_many_arguments)]
fn frame_rect_alpha(
    buf: &mut [u32],
    sw: usize,
    sh: usize,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    thick: i32,
    rgb: u32,
    alpha: f64,
) {
    let put = |buf: &mut [u32], x: i32, y: i32| {
        if x >= 0 && y >= 0 && (x as usize) < sw && (y as usize) < sh {
            let i = y as usize * sw + x as usize;
            let d = buf[i];
            let mix = |s: u32, d: u32| (s as f64 * alpha + d as f64 * (1.0 - alpha)).round() as u32;
            buf[i] = mix((rgb >> 16) & 0xFF, (d >> 16) & 0xFF) << 16
                | mix((rgb >> 8) & 0xFF, (d >> 8) & 0xFF) << 8
                | mix(rgb & 0xFF, d & 0xFF);
        }
    };
    for i in 0..thick {
        for x in x0..x1 {
            put(buf, x, y0 + i);
            put(buf, x, y1 - 1 - i);
        }
        for y in y0..y1 {
            put(buf, x0 + i, y);
            put(buf, x1 - 1 - i, y);
        }
    }
}

/// Magnified pixels per side of the loupe; odd, so one cell is the pixel
/// under the pointer.
pub(super) const LOUPE_CELLS: i32 = 15;
/// Logical px per magnified pixel.
pub(super) const LOUPE_CELL: f64 = 8.0;

/// Paint the loupe beside the surface point `at`: `px(dx, dy)` gives the
/// canvas pixel `dx, dy` away from the one under the pointer. The loupe sits
/// below-right of the pointer and flips to the other side near an edge, so
/// it never covers the pixel being picked. Returns its bottom-left corner in
/// surface px, where the readout goes.
pub(super) fn paint_loupe(
    buf: &mut [u32],
    sw: usize,
    sh: usize,
    at: (f64, f64),
    scale: f64,
    px: impl Fn(i32, i32) -> u32,
) -> (i32, i32) {
    let cell = (LOUPE_CELL * scale).round().max(1.0) as i32;
    let side = cell * LOUPE_CELLS;
    let gap = (20.0 * scale).round() as i32;
    let below = (40.0 * scale).round() as i32; // room for the readout
    let (ax, ay) = (at.0 as i32, at.1 as i32);
    let x0 = if ax + gap + side <= sw as i32 {
        ax + gap
    } else {
        ax - gap - side
    };
    let y0 = if ay + gap + side + below <= sh as i32 {
        ay + gap
    } else {
        ay - gap - side - below
    };
    let half = LOUPE_CELLS / 2;
    // circular loupe — the magnified field is clipped to a disc with a
    // crisp rim, the shape every precision picker's loupe converges on;
    // a bare square of pixels reads as a debug view
    let (ccx, ccy) = (x0 + side / 2, y0 + side / 2);
    let radius = side as f64 / 2.0;
    let rim = (1.5 * scale).round().max(1.0);
    for gy in 0..LOUPE_CELLS {
        for gx in 0..LOUPE_CELLS {
            let c = px(gx - half, gy - half);
            for y in (y0 + gy * cell).max(0)..(y0 + (gy + 1) * cell).min(sh as i32) {
                let row = y as usize * sw;
                for x in (x0 + gx * cell).max(0)..(x0 + (gx + 1) * cell).min(sw as i32) {
                    let d = ((x - ccx) as f64 + 0.5).hypot((y - ccy) as f64 + 0.5);
                    if d <= radius - rim {
                        buf[row + x as usize] = c;
                    }
                }
            }
        }
    }
    // rim ring — light on dark themes, dark on light; antialiased edge so
    // the circle reads machined rather than pixelated
    let ring_rgb = if qs_theme::pal().dark { 0xFFFFFF } else { 0x000000 }; // allow-hex: maximal separation from arbitrary screen pixels, not a theme colour
    for y in (y0 - 2).max(0)..(y0 + side + 2).min(sh as i32) {
        for x in (x0 - 2).max(0)..(x0 + side + 2).min(sw as i32) {
            let d = ((x - ccx) as f64 + 0.5).hypot((y - ccy) as f64 + 0.5);
            let band = radius - d.abs() + 0.5;
            let on_ring = d <= radius + 0.5 && d >= radius - rim;
            if on_ring {
                let a = band.clamp(0.0, 1.0) * 0.9;
                if a > 0.0 {
                    let i = y as usize * sw + x as usize;
                    let dst = buf[i];
                    let mix =
                        |s: u32, dd: u32| (s as f64 * a + dd as f64 * (1.0 - a)).round() as u32;
                    buf[i] = mix((ring_rgb >> 16) & 0xFF, (dst >> 16) & 0xFF) << 16
                        | mix((ring_rgb >> 8) & 0xFF, (dst >> 8) & 0xFF) << 8
                        | mix(ring_rgb & 0xFF, dst & 0xFF);
                }
            }
        }
    }
    // the picked cell gets a ring that reads on both light and dark pixels
    let ring = if luma(px(0, 0)) > 140 { 0x000000 } else { 0xFFFFFF }; // allow-hex: contrast with an arbitrary screen pixel, not a theme colour
    let (cx, cy) = (x0 + half * cell, y0 + half * cell);
    frame_rect(
        buf,
        sw,
        sh,
        cx - 1,
        cy - 1,
        cx + cell + 1,
        cy + cell + 1,
        1,
        ring,
    );
    (x0, y0 + side)
}

fn luma(rgb: u32) -> u32 {
    (((rgb >> 16) & 0xFF) * 299 + ((rgb >> 8) & 0xFF) * 587 + (rgb & 0xFF) * 114) / 1000
}

/// `#RRGGBB` for a canvas pixel.
pub(super) fn hex(rgb: u32) -> String {
    format!("#{:06X}", rgb & 0xFF_FFFF)
}

/// Per-frame surface geometry shared by the paint phases: physical
/// surface size, this monitor's virtual rect, canvas dims and the
/// surface→canvas conversion factors. `colmap`/`rowmap` stay outside
/// because only the selection undim samples through them.
struct SurfGeom {
    sw: usize,
    sh: usize,
    scale: f64,
    k: f64,
    oxc: f64,
    oyc: f64,
    cw: i32,
    ch: i32,
    vrect: Rect,
}

/// Undim the part of the selection inside this monitor and draw its
/// border — a two-layer adaptive outline: the translucent dark
/// under-stroke one px wider on every side separates the accent edge
/// from same-hue or white content beneath, because a flat accent edge
/// drowns whenever the screen behind it happens to be the accent colour.
fn paint_selection_undim(
    buf: &mut [u32],
    g: &SurfGeom,
    colmap: &[i32],
    rowmap: &[i32],
    sel: Rect,
    bright: &[u32],
    accent: u32,
) {
    let (sw, sh, scale) = (g.sw, g.sh, g.scale);
    let vrect = g.vrect;
    let (cw, ch) = (g.cw, g.ch);
    if let Some(local) = sel
        .intersection(&vrect)
        .map(|r| r.translated(-vrect.x, -vrect.y))
    {
        // selection rect is logical; scale to physical px for drawing
        let x0 = (local.x as f64 * scale).max(0.0) as usize;
        let y0 = (local.y as f64 * scale).max(0.0) as usize;
        let x1 = ((local.right() as f64 * scale) as usize).min(sw);
        let y1 = ((local.bottom() as f64 * scale) as usize).min(sh);
        // same trick: expand the canvas slice once per canvas row
        let mut srow: Vec<u32> = Vec::new();
        let mut srow_cy = -1i32;
        for (y, &cy) in rowmap.iter().enumerate().take(y1).skip(y0) {
            if !(0..ch).contains(&cy) {
                continue;
            }
            if cy != srow_cy {
                srow.clear();
                srow.reserve(x1 - x0);
                let src = cy as usize * cw as usize;
                for &cx in &colmap[x0..x1] {
                    srow.push(if (0..cw).contains(&cx) {
                        bright[src + cx as usize]
                    } else {
                        0
                    });
                }
                srow_cy = cy;
            }
            buf[y * sw + x0..y * sw + x1].copy_from_slice(&srow);
        }
        // accent border around the local rect (1.5 logical px)
        let b = (1.5 * scale).round().max(1.0) as i32;
        let (lx0, ly0) = (
            (local.x as f64 * scale) as i32,
            (local.y as f64 * scale) as i32,
        );
        let (lx1, ly1) = (
            (local.right() as f64 * scale) as i32,
            (local.bottom() as f64 * scale) as i32,
        );
        // two-layer adaptive outline: a translucent dark
        // under-stroke one px wider on every side separates the
        // accent edge from same-hue or white content beneath —
        // a flat accent edge drowns whenever the screen behind it
        // happens to be the accent colour
        let u = (scale).round().max(1.0) as i32;
        frame_rect_alpha(
            buf,
            sw,
            sh,
            lx0 - u,
            ly0 - u,
            lx1 + u,
            ly1 + u,
            b + 2 * u,
            0x000000, // allow-hex: translucent shadow under-stroke, not a theme colour
            if qs_theme::pal().dark { 0.45 } else { 0.28 },
        );
        frame_rect(buf, sw, sh, lx0, ly0, lx1, ly1, b, accent);
    }
}

/// Alpha-composite the committed-stroke layer over the dimmed base,
/// clipped to the strokes' union bbox (canvas-local physical px).
fn composite_layer(buf: &mut [u32], g: &SurfGeom, layer: &[u32], bb: Rect) {
    let (sw, sh, scale) = (g.sw, g.sh, g.scale);
    let vrect = g.vrect;
    if let Some(l) = bb
        .intersection(&vrect)
        .map(|r| r.translated(-vrect.x, -vrect.y))
    {
        let x0 = (l.x as f64 * scale).max(0.0) as usize;
        let y0 = (l.y as f64 * scale).max(0.0) as usize;
        let x1 = ((l.right() as f64 * scale) as usize).min(sw);
        let y1 = ((l.bottom() as f64 * scale) as usize).min(sh);
        for y in y0..y1 {
            for x in x0..x1 {
                let lp = layer[y * sw + x];
                let a = (lp >> 24) & 0xFF;
                if a == 0 {
                    continue;
                }
                let i = y * sw + x;
                let d = buf[i];
                let fa = a as f64 / 255.0;
                let mix = |s: u32, d: u32| (s as f64 * fa + d as f64 * (1.0 - fa)).round() as u32;
                buf[i] = mix((lp >> 16) & 0xFF, (d >> 16) & 0xFF) << 16
                    | mix((lp >> 8) & 0xFF, (d >> 8) & 0xFF) << 8
                    | mix(lp & 0xFF, d & 0xFF);
            }
        }
    }
}

/// Selection highlight + caret at the text-editing position — the only
/// visible marker while the draft text is still empty. Returns the IME
/// candidate popup anchor (caret rect in surface px) so the caller can
/// point the window's IME cursor area at it.
fn paint_text_edit(
    buf: &mut [u32],
    g: &SurfGeom,
    active: &Option<Annotation>,
    sel_range: Option<(usize, usize)>,
    caret: usize,
    preedit: &str,
    accent: u32,
) -> Option<(i32, i32, i32, i32)> {
    let (sw, sh, scale) = (g.sw, g.sh, g.scale);
    let vrect = g.vrect;
    if let Some(Annotation::Text {
        pos,
        text,
        px,
        bold,
        rgb,
    }) = active
    {
        if let Some((a, b)) = sel_range {
            let (wa, _) = annotate::text_extent(&text[..a], *px, *bold);
            let (wb, _) = annotate::text_extent(&text[..b], *px, *bold);
            let x0 = ((pos.x - vrect.x) as f64 * scale + wa * scale) as i32;
            let x1 = ((pos.x - vrect.x) as f64 * scale + wb * scale) as i32;
            let y0 = ((pos.y - vrect.y) as f64 * scale) as i32;
            let y1 = y0 + (*px * scale) as i32;
            for x in x0..x1 {
                for y in y0..y1 {
                    if x >= 0 && y >= 0 && (x as usize) < sw && (y as usize) < sh {
                        let i = y as usize * sw + x as usize;
                        let d = buf[i];
                        let f = 0.35;
                        let mix =
                            |s: u32, d: u32| (s as f64 * f + d as f64 * (1.0 - f)).round() as u32;
                        let acc = accent;
                        buf[i] = mix((acc >> 16) & 0xFF, (d >> 16) & 0xFF) << 16
                            | mix((acc >> 8) & 0xFF, (d >> 8) & 0xFF) << 8
                            | mix(acc & 0xFF, d & 0xFF);
                    }
                }
            }
        }
        let c = floor_boundary(text, caret);
        let (wc, _) = annotate::text_extent(&text[..c], *px, *bold);
        let (wp, _) = annotate::text_extent(preedit, *px, *bold);
        let x0 = ((pos.x - vrect.x) as f64 * scale + (wc + wp) * scale + scale) as i32;
        let y0 = ((pos.y - vrect.y) as f64 * scale) as i32;
        let y1 = y0 + (*px * scale) as i32;
        let cw = (1.6 * scale).round().max(1.0) as i32;
        for x in x0..x0 + cw {
            for y in y0..y1 {
                if x >= 0 && y >= 0 && (x as usize) < sw && (y as usize) < sh {
                    buf[y as usize * sw + x as usize] = *rgb;
                }
            }
        }
        // keep the IME candidate popup anchored under the caret
        return Some((x0 + cw, y0, cw, y1 - y0));
    }
    None
}

/// Loupe + colour/size readout while placing the selection's corners.
/// Only the monitor under the pointer draws it.
fn paint_loupe_readout(
    buf: &mut [u32],
    g: &SurfGeom,
    hover: Option<(usize, f64, f64)>,
    bright: &[u32],
    anchor: Option<Point>,
    cursor: Point,
    born_a: f64,
) {
    let (sw, sh, scale) = (g.sw, g.sh, g.scale);
    let (oxc, oyc, k) = (g.oxc, g.oyc, g.k);
    let vrect = g.vrect;
    let (cw, ch) = (g.cw, g.ch);
    if let Some((_, hx, hy)) = hover {
        let (ccx, ccy) = ((oxc + hx * k) as i32, (oyc + hy * k) as i32);
        let (cw, ch) = (cw.max(0) as usize, ch.max(0) as usize);
        let at = |dx: i32, dy: i32| {
            let (x, y) = (ccx + dx, ccy + dy);
            if x >= 0 && y >= 0 && (x as usize) < cw && (y as usize) < ch {
                bright[y as usize * cw + x as usize] & 0xFF_FFFF
            } else {
                qs_theme::pal().popover
            }
        };
        let (lx, ly) = paint_loupe(buf, sw, sh, (hx, hy), scale, at);
        let v = vrect;
        let text = match anchor {
            // physical px on this monitor = the saved image's size
            Some(a) => {
                let r = Rect::from_drag(a, cursor);
                format!(
                    "{} \u{d7} {}",
                    (r.w as f64 * scale).round(),
                    (r.h as f64 * scale).round()
                )
            }
            None => format!("{}   {}, {}", hex(at(0, 0)), hx.round(), hy.round()),
        };
        let badge_at = Point::new(
            v.x + (lx as f64 / scale).round() as i32,
            v.y + (ly as f64 / scale).round() as i32 + 6,
        );
        toolbar::paint_badge(buf, sw, sh, v, scale, badge_at, &text, born_a);
    }
}

impl Session {
    fn fill_base_dim(
        vrect: Rect,
        bounds: Rect,
        dim: &[u32],
        cscale: f64,
        sw: usize,
        sh: usize,
        scale: f64,
    ) -> Vec<u32> {
        let k = cscale / scale;
        let cs = MonitorScale::at(cscale, LogicalPoint::from(Point::new(bounds.x, bounds.y)));
        let o = LogicalPoint::new(vrect.x, vrect.y).to_physical(&cs);
        let (oxc, oyc) = (o.x, o.y);
        let cb = LogicalRect::from(bounds).to_physical(&cs);
        let (cw, ch) = (cb.w as i32, cb.h as i32);
        let colmap: Vec<i32> = (0..sw).map(|x| (oxc + x as f64 * k) as i32).collect();
        let rowmap: Vec<i32> = (0..sh).map(|y| (oyc + y as f64 * k) as i32).collect();
        let mut buf = vec![0u32; sw * sh];
        let mut rowbuf: Vec<u32> = Vec::new();
        let mut rowbuf_cy = -1i32;
        for (y, &cy) in rowmap.iter().enumerate() {
            if !(0..ch).contains(&cy) {
                continue;
            }
            if cy != rowbuf_cy {
                rowbuf.clear();
                rowbuf.reserve(sw);
                let src = cy as usize * cw as usize;
                for &cx in &colmap {
                    rowbuf.push(if (0..cw).contains(&cx) {
                        dim[src + cx as usize]
                    } else {
                        0
                    });
                }
                rowbuf_cy = cy;
            }
            buf[y * sw..y * sw + sw].copy_from_slice(&rowbuf);
        }
        buf
    }

    /// MonitorHandle -> monitor rect in virtual coords.
    /// winit reports position/size in physical px; divide by scale_factor.
    pub(super) fn vrect_of(m: &MonitorHandle) -> Rect {
        let p = m.position();
        let sz = m.size();
        PhysicalRect::new(p.x, p.y, sz.width, sz.height)
            .to_logical(&MonitorScale::new(m.scale_factor()))
            .into()
    }

    pub(super) fn draw(&mut self, id: WindowId) {
        let Some(i) = self.wins.iter().position(|w| w.win.id() == id) else {
            return;
        };
        // resolved before the `wins` borrow below — caret state is a
        // plain field, the range helper needs `&self`
        let sel_range = self.edit_range();
        let cs = self.canvas_monitor();
        // computed before the wins borrow — the inputs don't move mid-draw
        let intro = self.intro_active();
        let wctx = &mut self.wins[i];
        let size = wctx.win.inner_size();
        let (sw, sh) = match (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) {
            (Some(w), Some(h)) => (w, h),
            _ => return,
        };
        if wctx.surf.resize(sw, sh).is_err() {
            return;
        }
        let (sw, sh) = (sw.get() as usize, sh.get() as usize);
        // Surface coords and canvas coords are both *physical* px — the
        // canvas is `logical * cscale`; the window surface is `logical *
        // scale_factor` (2.0 on Retina). `k` converts between them.
        let scale = wctx.win.scale_factor();
        let k = self.cscale / scale;
        // canvas offset of this monitor (canvas px)
        let o = LogicalPoint::new(wctx.vrect.x, wctx.vrect.y).to_physical(&cs);
        let (oxc, oyc) = (o.x, o.y);
        let cb = LogicalRect::from(self.bounds).to_physical(&cs);
        let (cw, ch) = (cb.w as i32, cb.h as i32);
        // surface (x,y) -> canvas (cx, cy); precompute per-row/col mapping
        let colmap: Vec<i32> = (0..sw).map(|x| (oxc + x as f64 * k) as i32).collect();
        let rowmap: Vec<i32> = (0..sh).map(|y| (oyc + y as f64 * k) as i32).collect();
        let vrect = wctx.vrect;
        if wctx.base_dim.as_ref().is_none_or(|b| b.len() != sw * sh) {
            wctx.base_dim = Some(Self::fill_base_dim(
                vrect,
                self.bounds,
                &self.dim,
                self.cscale,
                sw,
                sh,
                scale,
            ));
        }
        let g = SurfGeom {
            sw,
            sh,
            scale,
            k,
            oxc,
            oyc,
            cw,
            ch,
            vrect,
        };
        // softbuffer's buffer_mut() borrows `surf`; clone so we don't also
        // hold an imm borrow of `base_dim` on the same WinCtx.
        let base_dim = wctx.base_dim.clone().unwrap_or_default();
        let Ok(mut buf) = wctx.surf.buffer_mut() else {
            return;
        };
        if base_dim.len() == sw * sh {
            buf.copy_from_slice(&base_dim);
        }
        // undim the part of the selection inside this monitor + border;
        // dragging preview takes priority over the confirmed selection
        let sel = self
            .anchor
            .map(|a| Rect::from_drag(a, self.cursor))
            .or(self.sel);
        if let Some(sel) = sel {
            paint_selection_undim(
                &mut buf,
                &g,
                &colmap,
                &rowmap,
                sel,
                &self.bright,
                self.prefs.accent,
            );
        }
        // committed annotation layer (physical-res ARGB, 1:1 with buf) —
        // clip compositing to the strokes' union bbox
        if let Some(layer) = &mut wctx.layer {
            // window resized / layer from a stale surface size: rebuild it
            if layer.len() != sw * sh {
                *layer = vec![0u32; sw * sh];
                let mut al = annotate::ArgbLayer {
                    buf: layer,
                    w: sw,
                    h: sh,
                };
                // same filter as rerender_layers: pixelate lives in `bright`
                for a in self.annots.iter().filter(|a| a.movable()) {
                    a.render_phys(&mut al, wctx.vrect, scale);
                }
            }
        }
        if let (Some(layer), Some(bb)) = (&wctx.layer, annotate::annots_bbox(&self.annots)) {
            composite_layer(&mut buf, &g, layer, bb);
        }
        // in-flight IME composition spliced at the caret — built once,
        // shared by the preview render and the caret position below
        let composed = match &self.active {
            Some(Annotation::Text {
                pos,
                text,
                px,
                bold,
                rgb,
            }) if !self.preedit.is_empty() => {
                let c = floor_boundary(text, self.caret);
                Some(Annotation::Text {
                    pos: *pos,
                    text: format!("{}{}{}", &text[..c], self.preedit, &text[c..]),
                    px: *px,
                    bold: *bold,
                    rgb: *rgb,
                })
            }
            _ => None,
        };
        // in-progress stroke preview at physical res
        if let Some(an) = &self.active {
            composed.as_ref().unwrap_or(an).render_phys(
                &mut sdf::Canvas::new(&mut buf, sw, sh, scale),
                wctx.vrect,
                scale,
            );
        }
        // selection highlight + caret at the editing position — the only
        // visible marker while the draft text is still empty
        if let Some((ix, iy, iw, ih)) = paint_text_edit(
            &mut buf,
            &g,
            &self.active,
            sel_range,
            self.caret,
            &self.preedit,
            self.prefs.accent,
        ) {
            wctx.win.set_ime_cursor_area(
                PhysicalPosition::new(ix, iy),
                PhysicalSize::new(iw as u32, ih as u32),
            );
        }
        // grabbed annotation rides the preview path — it left `annots` and
        // the window layers on grab, so it needs live rendering
        if let Some(g) = &self.grabbed {
            g.annot.render_phys(
                &mut sdf::Canvas::new(&mut buf, sw, sh, scale),
                wctx.vrect,
                scale,
            );
        }
        // accent outline on the selected or grabbed annotation
        let outlined = self
            .grabbed
            .as_ref()
            .map(|g| &g.annot)
            .or_else(|| self.selected.and_then(|i| self.annots.get(i)));
        if let Some(an) = outlined {
            if let Some(l) = an
                .bbox()
                .intersection(&wctx.vrect)
                .map(|r| r.translated(-wctx.vrect.x, -wctx.vrect.y))
            {
                let b = (1.2 * scale).round().max(1.0) as i32;
                let (x0, y0) = ((l.x as f64 * scale) as i32, (l.y as f64 * scale) as i32);
                let (x1, y1) = (
                    (l.right() as f64 * scale) as i32,
                    (l.bottom() as f64 * scale) as i32,
                );
                frame_rect(&mut buf, sw, sh, x0, y0, x1, y1, b, self.prefs.accent);
            }
        }
        let chrome_a = self.chrome_birth.map_or(1.0, Self::fade_alpha);
        let born_a = Self::fade_alpha(self.born);
        if let Some(tb) = &self.toolbar {
            tb.paint(&mut buf, sw, sh, wctx.vrect, scale, chrome_a);
            if let Some((item, r)) = tb.hover.and_then(|i| tb.buttons.get(i)) {
                if let Some(text) = toolbar::item_tooltip(*item) {
                    let above = r.y - wctx.vrect.y > 48;
                    let at = Point::new(r.x, if above { r.y - 30 } else { r.bottom() + 8 });
                    toolbar::paint_badge(&mut buf, sw, sh, wctx.vrect, scale, at, &text, chrome_a);
                }
            }
        }
        if let Some(sb) = &self.sizebar {
            sb.paint(&mut buf, sw, sh, wctx.vrect, scale, chrome_a);
        }
        // Loupe + colour readout while placing the selection's corners, and
        // the output size while dragging. Only the monitor under the pointer
        // draws them.
        if self.sel.is_none() {
            paint_loupe_readout(
                &mut buf,
                &g,
                self.hover_px.filter(|h| h.0 == i),
                &self.bright,
                self.anchor,
                self.cursor,
                born_a,
            );
        }
        let v = wctx.vrect;
        let c = self.cursor;
        if self.sel.is_none()
            && self.anchor.is_none()
            && c.x >= v.x
            && c.x < v.right()
            && c.y >= v.y
            && c.y < v.bottom()
        {
            toolbar::paint_hint(
                &mut buf,
                sw,
                sh,
                v,
                scale,
                &select_hint(self.prefs.keys.copy),
                born_a,
            );
        }
        if self.discard_armed {
            toolbar::paint_hint(
                &mut buf,
                sw,
                sh,
                v,
                scale,
                "Drawing not saved  \u{b7}  press Esc to discard",
                1.0,
            );
        }
        // keep the frame loop alive while any fade is still rising — the
        // next about_to_wait coalesces this into one more redraw, which is
        // all the timer a 140ms animation needs
        if intro {
            self.dirty = true;
        }
        // debug: QS_SHOT=<png path> dumps the first frame after the intro
        // animation settles; QS_EXIT=1 then quits
        if !intro {
            if let Ok(path) = std::env::var("QS_SHOT") {
                std::env::remove_var("QS_SHOT");
                let mut rgba = Vec::with_capacity(sw * sh * 4);
                for &px in buf.iter() {
                    rgba.extend_from_slice(&[
                        ((px >> 16) & 0xFF) as u8,
                        ((px >> 8) & 0xFF) as u8,
                        (px & 0xFF) as u8,
                        255,
                    ]);
                }
                let _ =
                    image::save_buffer(&path, &rgba, sw as u32, sh as u32, image::ColorType::Rgba8);
                if std::env::var("QS_EXIT").is_ok() {
                    std::process::exit(0);
                }
            }
        }
        let _ = buf.present();
        if !self.presented {
            self.presented = true;
            log::info!("timing: first overlay frame {} ms after spawn", self.born.elapsed().as_millis());
        }
    }
}
