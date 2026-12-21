//! Overlay: one borderless-fullscreen window per monitor covering the whole
//! virtual screen (works on X11 *and* Wayland — Wayland has no global window
//! positioning). Renders the captured frames dimmed, tracks a drag selection
//! in virtual coords, returns it on mouse release. Pointer grab semantics keep
//! events flowing to the grab window when the cursor crosses monitors.

use anyhow::Result;
use image::imageops;
use qs_core::{
    CapturedFrame, LogicalPoint, LogicalRect, MonitorScale, PhysicalPoint, PhysicalRect, Point,
    Rect,
};
use softbuffer::{Context, Surface};
use std::num::NonZeroU32;
use std::rc::Rc;
use winit::application::ApplicationHandler;
use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::monitor::MonitorHandle;
#[cfg(not(target_os = "macos"))]
use winit::window::Fullscreen;
use winit::window::{Window, WindowId, WindowLevel};

mod a11y;
mod annotate;
#[cfg(target_os = "macos")]
mod macos;
pub mod sdf;
mod snap;
mod toolbar;

pub use annotate::{annotate_image, Annotation, PALETTE, PIX_BLOCK, STEP_R};
pub use toolbar::{Action, Item, Tool};

const MIN_SELECT: u32 = 3;
/// Drawing tool armed last, re-armed on the next capture.
static LAST_TOOL: std::sync::Mutex<Option<Tool>> = std::sync::Mutex::new(None);
/// (w, h) of the last finished capture — the size bar offers it as a
/// one-click preset, same memory-of-last-choice as LAST_TOOL.
static LAST_SIZE: std::sync::Mutex<Option<(i32, i32)>> = std::sync::Mutex::new(None);
/// Shown until the first drag, so the dimmed screen explains itself.
/// Hint shown before a selection; names the copy key, which also copies the
/// colour under the pointer at that point.
fn select_hint(copy_key: char) -> String {
    format!(
        "Drag to select an area  \u{b7}  {} copies the color  \u{b7}  Esc to cancel",
        copy_key.to_ascii_uppercase()
    )
}
/// Fallback accent — `Prefs::default` and the pixelate preview outline.
pub(crate) fn accent_default() -> u32 {
    qs_theme::accent()
}

/// Logical point → the shared draft machine's f32 coords.
fn pf(p: Point) -> qs_doc::PointF {
    qs_doc::PointF::new(p.x as f32, p.y as f32)
}

/// User-tunable overlay behaviour — the host maps its config into this at
/// `spawn` so a session never reads files itself.
#[derive(Clone)]
pub struct Prefs {
    /// Selection frame, caret and highlight colour (0xRRGGBB).
    pub accent: u32,
    pub keys: Keys,
}

/// ⌘+key triggers for the toolbar-phase actions. Case is ignored; the undo
/// key doubles as redo with ⇧ (⌘key / ⌘⇧key).
#[derive(Clone)]
pub struct Keys {
    pub save: char,
    pub copy: char,
    pub ocr: char,
    pub share: char,
    /// scrolling capture — repeated grabs of the selection stitched tall
    pub scroll: char,
    /// screen recording — live frames → ffmpeg until stopped
    pub record: char,
    pub undo: char,
    /// hand the selection (+ annotations, still editable) to the editor
    pub edit: char,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            accent: accent_default(),
            keys: Keys {
                save: 's',
                copy: 'c',
                ocr: 't',
                share: 'k',
                scroll: 'g',
                record: 'r',
                undo: 'z',
                edit: 'e',
            },
        }
    }
}

/// Largest char boundary ≤ `i` — guards stale byte indexes after edits.
fn floor_boundary(text: &str, i: usize) -> usize {
    let mut b = i.min(text.len());
    while !text.is_char_boundary(b) {
        b -= 1;
    }
    b
}

fn prev_boundary(text: &str, i: usize) -> usize {
    let i = floor_boundary(text, i);
    text[..i]
        .char_indices()
        .next_back()
        .map(|(j, _)| j)
        .unwrap_or(0)
}

fn next_boundary(text: &str, i: usize) -> usize {
    let i = floor_boundary(text, i);
    text[i..]
        .chars()
        .next()
        .map(|c| i + c.len_utf8())
        .unwrap_or(i)
}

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
const LOUPE_CELLS: i32 = 15;
/// Logical px per magnified pixel.
const LOUPE_CELL: f64 = 8.0;

/// Paint the loupe beside the surface point `at`: `px(dx, dy)` gives the
/// canvas pixel `dx, dy` away from the one under the pointer. The loupe sits
/// below-right of the pointer and flips to the other side near an edge, so
/// it never covers the pixel being picked. Returns its bottom-left corner in
/// surface px, where the readout goes.
fn paint_loupe(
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
    let ring_rgb = if qs_theme::pal().dark {
        0xFFFFFF
    } else {
        0x000000
    }; // allow-hex: maximal separation from arbitrary screen pixels, not a theme colour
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
    let ring = if luma(px(0, 0)) > 140 {
        0x000000
    } else {
        0xFFFFFF
    }; // allow-hex: contrast with an arbitrary screen pixel, not a theme colour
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
fn hex(rgb: u32) -> String {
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

/// System accessibility display settings, sampled once at overlay spawn.
/// On Reduce Transparency the frosted glass becomes its solid fallback;
/// on Increase Contrast hairlines thicken; on Reduce Motion the intro
/// fades are skipped entirely. Non-macOS platforms report false for all
/// three until someone wires their portal settings up.
pub static REDUCE_TRANSPARENCY: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
pub static INCREASE_CONTRAST: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
pub static REDUCE_MOTION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn sample_display_a11y() {
    use std::sync::atomic::Ordering;
    #[cfg(target_os = "macos")]
    let (rt, ic, rm) = macos::display_a11y();
    #[cfg(not(target_os = "macos"))]
    let (rt, ic, rm) = (false, false, false);
    REDUCE_TRANSPARENCY.store(rt, Ordering::Relaxed);
    INCREASE_CONTRAST.store(ic, Ordering::Relaxed);
    REDUCE_MOTION.store(rm, Ordering::Relaxed);
}

/// Outcome of a finished overlay session.
pub enum OverlayEvent {
    /// User picked an action on `sel`; annotations ride along for baking.
    Done(Rect, Action, Vec<Annotation>),
    /// Esc / click-without-drag / window close.
    Cancelled,
    /// The copy key was pressed before any selection: the `#RRGGBB` of the
    /// pixel under the pointer, for the host to put on the clipboard.
    ColorPicked(String),
}

/// A live overlay session: one borderless window per monitor, created on
/// demand inside the host's event loop. Frame pixels are composited into
/// `Session` canvases at `spawn`, so `frames` may be dropped afterwards.
/// Dropping the session destroys its windows.
pub struct Overlay {
    s: Session,
}

impl Overlay {
    /// Composite `frames` and spawn one overlay window per monitor.
    /// `bounds` = virtual screen bounds (see `qs_core::virtual_bounds`).
    pub fn spawn<T: From<accesskit_winit::Event> + Send + 'static>(
        el: &ActiveEventLoop,
        frames: &[CapturedFrame],
        bounds: Rect,
        prefs: &Prefs,
        proxy: EventLoopProxy<T>,
    ) -> Result<Self> {
        sample_display_a11y();
        let (bright, dim, cscale) = composite(frames, bounds);
        let mut s = Session {
            bounds,
            cscale,
            bright,
            dim,
            prefs: prefs.clone(),
            ..Session::default_state()
        };
        s.spawn_windows(el, proxy)?;
        // debug: QS_SEL=x,y,w,h starts in the toolbar phase with that
        // selection, so a headless QS_SHOT can capture the annotate UI
        if let Some(v) = std::env::var("QS_SEL").ok().and_then(|v| {
            let n: Vec<i32> = v.split(',').filter_map(|p| p.trim().parse().ok()).collect();
            (n.len() == 4).then(|| Rect::new(n[0], n[1], n[2].max(1) as u32, n[3].max(1) as u32))
        }) {
            s.enter_selection(v);
        }
        Ok(Self { s })
    }

    /// Route an AccessKit adapter event — same control logic as the
    /// mouse hit path. Returns `Some` when the session ends.
    pub fn accesskit_event(
        &mut self,
        id: WindowId,
        ev: accesskit_winit::WindowEvent,
    ) -> Option<OverlayEvent> {
        self.s.accesskit_event(id, ev);
        self.s.outcome()
    }

    /// Whether `id` belongs to one of this overlay's windows — hosts
    /// use it to route adapter events without holding window handles.
    pub fn has_window(&self, id: WindowId) -> bool {
        self.s.wins.iter().any(|w| w.win.id() == id)
    }

    /// Route a winit `WindowEvent` into the session. Returns `Some` exactly
    /// once, when the session ends — the host should then drop the overlay.
    pub fn window_event(&mut self, id: WindowId, event: WindowEvent) -> Option<OverlayEvent> {
        self.s.window_event(id, event);
        self.s.outcome()
    }

    /// Coalesce redraws — call from the host's `about_to_wait`.
    pub fn about_to_wait(&mut self) {
        if self.s.dirty && !self.s.done {
            self.s.dirty = false;
            self.s.redraw_dirty();
            self.s.update_accessibility();
        }
    }
}

/// Show the overlay one-shot: own event loop, blocks until the session ends.
/// Used by `--capture` CLI mode. `bounds` = virtual screen bounds.
pub fn select_region(
    frames: &[CapturedFrame],
    bounds: Rect,
    prefs: &Prefs,
) -> Result<Option<(Rect, Action, Vec<Annotation>)>> {
    /// The CLI runner only ever sees adapter events.
    enum CliEv {
        AccessKit(accesskit_winit::Event),
    }
    impl From<accesskit_winit::Event> for CliEv {
        fn from(ev: accesskit_winit::Event) -> Self {
            CliEv::AccessKit(ev)
        }
    }
    struct CliRunner<'a> {
        frames: &'a [CapturedFrame],
        bounds: Rect,
        prefs: &'a Prefs,
        proxy: EventLoopProxy<CliEv>,
        ov: Option<Overlay>,
        out: Option<Option<(Rect, Action, Vec<Annotation>)>>,
    }
    impl ApplicationHandler<CliEv> for CliRunner<'_> {
        fn resumed(&mut self, el: &ActiveEventLoop) {
            match Overlay::spawn(el, self.frames, self.bounds, self.prefs, self.proxy.clone()) {
                Ok(ov) => self.ov = Some(ov),
                Err(e) => {
                    log::warn!("overlay failed: {e:#}");
                    el.exit();
                }
            }
        }
        fn user_event(&mut self, el: &ActiveEventLoop, ev: CliEv) {
            match ev {
                CliEv::AccessKit(ev) => {
                    if let Some(ov) = &mut self.ov {
                        if let Some(out) = ov.accesskit_event(ev.window_id, ev.window_event) {
                            self.out = Some(match out {
                                OverlayEvent::Done(r, a, an) => Some((r, a, an)),
                                OverlayEvent::Cancelled | OverlayEvent::ColorPicked(_) => None,
                            });
                            el.exit();
                        }
                    }
                }
            }
        }
        fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
            if let Some(ov) = &mut self.ov {
                if let Some(ev) = ov.window_event(id, event) {
                    self.out = Some(match ev {
                        OverlayEvent::Done(r, a, an) => Some((r, a, an)),
                        // no host to copy it for: a pick ends the run like Esc
                        OverlayEvent::Cancelled | OverlayEvent::ColorPicked(_) => None,
                    });
                    el.exit();
                }
            }
        }
        fn about_to_wait(&mut self, _el: &ActiveEventLoop) {
            if let Some(ov) = &mut self.ov {
                ov.about_to_wait();
            }
        }
    }

    let el = EventLoop::<CliEv>::with_user_event().build()?;
    el.set_control_flow(ControlFlow::Wait);
    let mut runner = CliRunner {
        frames,
        bounds,
        prefs,
        proxy: el.create_proxy(),
        ov: None,
        out: None,
    };
    el.run_app(&mut runner)?;
    Ok(runner.out.flatten())
}

/// Blit all frames into one virtual-space canvas (0xRRGGBB) at the densest
/// monitor's pixel scale — `canvas = logical * cscale`, so a Retina backdrop
/// stays sharp on the physical-res surface instead of upscaling a logical
/// buffer. Returns (bright, dimmed, cscale).
fn composite(frames: &[CapturedFrame], bounds: Rect) -> (Vec<u32>, Vec<u32>, f64) {
    let cscale = frames
        .iter()
        .map(|f| f.geometry.scale)
        .fold(1.0_f64, f64::max);
    // the composite canvas is one virtual monitor: logical origin at
    // `bounds`, physical px per logical px = cscale
    let canvas_scale = MonitorScale::at(cscale, LogicalPoint::from(Point::new(bounds.x, bounds.y)));
    let (w, h) = {
        let br = LogicalRect::from(bounds).to_physical(&canvas_scale);
        (br.w as usize, br.h as usize)
    };
    let mut canvas = vec![0u32; w * h];
    for f in frames {
        // this frame's region in canvas px
        let dst = LogicalRect::from(f.geometry.logical_rect()).to_physical(&canvas_scale);
        let (dx0, dy0) = (dst.x as i64, dst.y as i64);
        let (dw, dh) = (dst.w, dst.h);
        let resized;
        let img = if f.pixels.width() == dw && f.pixels.height() == dh {
            &f.pixels
        } else {
            resized = imageops::resize(&f.pixels, dw, dh, imageops::FilterType::Triangle);
            &resized
        };
        for row in 0..img.height() {
            let dy = dy0 + row as i64;
            if dy < 0 || dy >= h as i64 {
                continue;
            }
            for col in 0..img.width() {
                let dx = dx0 + col as i64;
                if dx < 0 || dx >= w as i64 {
                    continue;
                }
                let p = img.get_pixel(col, row);
                canvas[dy as usize * w + dx as usize] =
                    ((p[0] as u32) << 16) | ((p[1] as u32) << 8) | p[2] as u32;
            }
        }
    }
    let dim = canvas.iter().map(|&p| (p & 0xFEFEFE) >> 1).collect(); // allow-hex: per-channel halving mask, not a colour
    (canvas, dim, cscale)
}

struct WinCtx {
    win: Rc<Window>,
    surf: Surface<Rc<Window>, Rc<Window>>,
    /// this monitor's rect in virtual coords
    vrect: Rect,
    /// AccessKit adapter — attached while the window is still hidden
    a11y: Option<accesskit_winit::Adapter>,
    /// an assistive client has asked for this window's tree
    a11y_active: bool,
    /// physical-res ARGB layer of committed strokes (lazy — allocated on
    /// the first commit so zero-annotation runs cost nothing)
    layer: Option<Vec<u32>>,
    /// dimmed frame for this monitor — rebuilt when the surface resizes;
    /// selection drags only patch the bright rect on top
    base_dim: Option<Vec<u32>>,
}

/// Pixelate undo record: canvas-space rect + the pixels it overwrote.
type PixBackup = (Rect, Vec<u32>);

/// A committed edit, in order — the undo log. Pixelate carries its pixel
/// backup here instead of a parallel stack.
enum Op {
    Add {
        pix: Option<PixBackup>,
    },
    Move {
        idx: usize,
        before: Annotation,
        after: Annotation,
    },
    Remove {
        idx: usize,
        annot: Annotation,
    },
}

/// Inverse data needed to re-apply an undone op.
enum RedoOp {
    Add(Annotation),
    Move { idx: usize, after: Annotation },
    Remove { idx: usize },
}

/// Annotation mid-move: pulled out of `annots` so it rides the preview
/// path; `before` is the pristine copy for cancel + the undo record.
struct Grab {
    idx: usize,
    annot: Annotation,
    before: Annotation,
    start: Point,
    /// last cursor position — the incremental-translate baseline
    last: Point,
}

struct Session {
    bounds: Rect,
    /// canvas px per logical px (= densest monitor's scale)
    cscale: f64,
    bright: Vec<u32>,
    dim: Vec<u32>,
    anchor: Option<Point>, // drag start, virtual coords
    cursor: Point,         // virtual coords (inside the grabbing window)
    sel: Option<Rect>,     // confirmed selection (toolbar phase)
    toolbar: Option<toolbar::Toolbar>,
    /// preset/exact-size pill docked above the selection
    sizebar: Option<toolbar::SizeBar>,
    /// exact W×H type-in in progress: (width digits, height digits,
    /// editing height) — owns the keyboard while live
    size_input: Option<(String, String, bool)>,
    tool: Option<Tool>,         // armed drawing tool
    annots: Vec<Annotation>,    // committed strokes
    active: Option<Annotation>, // stroke in progress
    /// Shared draw-gesture machine (`qs-doc`) — the geometry behind
    /// `active` for shape tools; `None` while the text draft is live.
    draft: Option<qs_doc::draft::Draft>,
    /// committed edits, in order — the undo log. Ops are applied and undone
    /// strictly LIFO, which keeps their `idx` fields valid indexes into
    /// `annots`
    ops: Vec<Op>,
    /// ops popped by Undo, holding what redo needs to re-apply them
    redo: Vec<RedoOp>,
    /// annotation index selected via the Select tool
    selected: Option<usize>,
    /// annotation being dragged — pulled out of `annots` until release
    grabbed: Option<Grab>,
    /// in-flight IME composition, rendered after the draft text
    preedit: String,
    /// editing caret / selection anchor — byte indexes into the draft
    /// text; `caret_anchor` set means [anchor..caret] is selected
    caret: usize,
    caret_anchor: Option<usize>,
    /// whether a space key-down was seen — a release without one means
    /// the IME ate the press as its commit trigger (winit#4526)
    space_down: bool,
    /// any IME event seen while this draft is live — gates the
    /// swallowed-space payback so stray releases don't insert text
    ime_seen: bool,
    /// current stroke size level / palette index / text weight+size
    size: u8,
    color: usize,
    bold: bool,
    /// index into annotate::TEXT_SIZES for the text tool
    font_size: usize,
    mods: winit::keyboard::ModifiersState,
    /// accent + action keys from app config
    prefs: Prefs,
    result: Option<(Rect, Action, Vec<Annotation>)>,
    /// `#RRGGBB` picked with the copy key before a selection existed
    picked: Option<String>,
    /// window index + surface px of the pointer, kept at full precision so
    /// the loupe can pick single pixels on HiDPI monitors
    hover_px: Option<(usize, f64, f64)>,
    done: bool,
    /// outcome already handed out — `outcome` is documented as firing
    /// exactly once; without this guard the trailing events of a finished
    /// session re-read the emptied state as a spurious Cancelled
    reported: bool,
    dirty: bool,
    /// session start — drives the hint/loupe fade-in
    born: std::time::Instant,
    /// first appearance of the toolbar + size bar — drives their fade-in.
    /// Instant-on chrome reads as a system dialog slamming open; 140ms of
    /// ease-out is what makes floating controls feel born rather than
    /// teleported.
    chrome_birth: Option<std::time::Instant>,
    wins: Vec<WinCtx>,
}

impl Session {
    fn default_state() -> Self {
        Self {
            bounds: Rect::default(),
            cscale: 1.0,
            bright: Vec::new(),
            dim: Vec::new(),
            anchor: None,
            cursor: Point::default(),
            sel: None,
            toolbar: None,
            sizebar: None,
            size_input: None,
            tool: None,
            annots: Vec::new(),
            active: None,
            draft: None,
            ops: Vec::new(),
            redo: Vec::new(),
            selected: None,
            grabbed: None,
            preedit: String::new(),
            caret: 0,
            caret_anchor: None,
            space_down: false,
            ime_seen: false,
            size: 1,
            color: 0,
            bold: false,
            font_size: annotate::TEXT_SIZE_DEFAULT,
            mods: winit::keyboard::ModifiersState::empty(),
            prefs: Prefs::default(),
            result: None,
            picked: None,
            hover_px: None,
            done: false,
            reported: false,
            dirty: false,
            born: std::time::Instant::now(),
            chrome_birth: None,
            wins: Vec::new(),
        }
    }

    /// Ease-out cubic over `motion::FAST` — long enough to read as
    /// motion, short enough that fast users never wait on it.
    fn fade_alpha(since: std::time::Instant) -> f64 {
        if REDUCE_MOTION.load(std::sync::atomic::Ordering::Relaxed) {
            return 1.0;
        }
        let t = (since.elapsed().as_secs_f64() / (qs_theme::motion::FAST / 1000.0)).min(1.0);
        let u = 1.0 - t;
        1.0 - u * u * u
    }

    /// True while any chrome element is still fading in — the draw loop
    /// re-arms itself on this, so the animation needs no timer plumbing.
    fn intro_active(&self) -> bool {
        if self.done {
            return false;
        }
        let chrome_a = self.chrome_birth.map_or(1.0, Self::fade_alpha);
        chrome_a < 1.0 || (self.sel.is_none() && Self::fade_alpha(self.born) < 1.0)
    }

    /// Smart Snap (#84): the window under the cursor from the OS when
    /// the platform can answer (SCK on macOS, hyprctl/swaymsg on
    /// Wayland), else the rect bordered by the nearest strong edges in
    /// the frozen pixels. Virtual (logical) coords either way.
    fn smart_snap(&self) -> Option<Rect> {
        if let Some(r) = qs_capture::os_snap::window_at(self.cursor.x as f64, self.cursor.y as f64)
        {
            // OS answers in screen-global logical coords; keep only the
            // part overlapping the captured canvas — anything else means
            // the coordinate spaces disagree and the edge fallback is
            // the honest answer.
            if let Some(hit) = self.bounds.intersection(&r) {
                if hit.w >= 16 && hit.h >= 16 {
                    return Some(hit);
                }
            }
        }
        if self.bright.is_empty() {
            return None;
        }
        let (cw, ch) = self.canvas_dims();
        let p = LogicalPoint::from(self.cursor).to_physical(&self.canvas_monitor());
        snap::snap_rect(&self.bright, cw as i32, ch as i32, p.x as i32, p.y as i32).map(|pr| {
            let l = PhysicalRect::new(pr.x, pr.y, pr.w, pr.h).to_logical(&self.canvas_monitor());
            Rect::new(l.x, l.y, l.w, l.h)
        })
    }

    /// Enter the post-selection phase: toolbar + armed tool, exactly as a
    /// completed drag would.
    fn enter_selection(&mut self, sel: Rect) {
        let mr = self.sel_monitor(sel);
        self.sel = Some(sel);
        let last = *LAST_TOOL.lock().unwrap();
        let mut tb = toolbar::Toolbar::new(sel, mr, false);
        tb.accent = self.prefs.accent;
        // re-arm the tool from the previous capture so the
        // first stroke needs no click
        if let Some(t) = last {
            self.tool = Some(t);
            tb.tool = Some(t);
            tb.layout(sel, mr, true);
        }
        self.toolbar = Some(tb);
        if self.chrome_birth.is_none() {
            self.chrome_birth = Some(std::time::Instant::now());
        }
        self.relayout_sizebar();
        self.dirty = true;
    }

    /// Rebuild the size bar for the current selection — after enter,
    /// resize, nudge, or the type-in opening/closing.
    fn relayout_sizebar(&mut self) {
        // anchor: the selection, or a zero-size rect at the cursor when
        // typing the size before the first drag
        let anchor = self.sel.or_else(|| {
            self.size_input
                .as_ref()
                .map(|_| Rect::new(self.cursor.x, self.cursor.y, 1, 1))
        });
        self.sizebar = anchor.map(|a| {
            let mr = self.sel_monitor(a);
            let last = *LAST_SIZE.lock().unwrap();
            toolbar::SizeBar::layout(a, mr, self.size_input.as_ref(), last)
        });
    }

    /// Move/resize the confirmed selection and re-anchor both bars.
    fn set_sel(&mut self, ns: Rect) {
        self.sel = Some(ns);
        let mr = self.sel_monitor(ns);
        let armed = self.tool.is_some();
        if let Some(tb) = &mut self.toolbar {
            tb.layout(ns, mr, armed);
            tb.hover = None;
        }
        self.relayout_sizebar();
        self.dirty = true;
    }

    /// Apply an exact size (preset, last-size, or typed W×H), centered on
    /// the current selection — or on the cursor when typing before the
    /// first drag, which also confirms a selection.
    fn apply_size(&mut self, w: i32, h: i32) {
        let center = self
            .sel
            .map(|s| Point::new(s.x + s.w as i32 / 2, s.y + s.h as i32 / 2))
            .unwrap_or(self.cursor);
        let ns = toolbar::fit_size(center, w, h, self.bounds);
        if self.sel.is_some() {
            self.set_sel(ns);
        } else {
            self.enter_selection(ns);
        }
    }

    /// Arrow-key nudge: move the selection by (dx, dy), or resize it
    /// (bottom-right edge) when `resize` — clamped inside the canvas.
    fn nudge_sel(&mut self, dx: i32, dy: i32, resize: bool) {
        let Some(sel) = self.sel else { return };
        let b = self.bounds;
        let ns = if resize {
            let w = (sel.w as i32 + dx).clamp(8, b.w as i32);
            let h = (sel.h as i32 + dy).clamp(8, b.h as i32);
            let x = sel.x.clamp(b.x, (b.right() - w).max(b.x));
            let y = sel.y.clamp(b.y, (b.bottom() - h).max(b.y));
            Rect::new(x, y, w as u32, h as u32)
        } else {
            let x = (sel.x + dx).clamp(b.x, (b.right() - sel.w as i32).max(b.x));
            let y = (sel.y + dy).clamp(b.y, (b.bottom() - sel.h as i32).max(b.y));
            Rect::new(x, y, sel.w, sel.h)
        };
        if ns != sel {
            self.set_sel(ns);
        }
    }

    /// The composite canvas viewed as a monitor: logical origin `bounds`,
    /// `cscale` physical px per logical px.
    fn canvas_monitor(&self) -> MonitorScale {
        MonitorScale::at(
            self.cscale,
            LogicalPoint::from(Point::new(self.bounds.x, self.bounds.y)),
        )
    }

    /// Logical virtual rect -> canvas px rect (canvas = logical * cscale).
    fn canvas_rect(&self, r: Rect) -> Rect {
        let p = LogicalRect::from(r).to_physical(&self.canvas_monitor());
        Rect::new(p.x, p.y, p.w.max(1), p.h.max(1))
    }

    /// Monitor logical rect holding the selection's bottom-right corner —
    /// where the toolbar anchors. Falls back to the first monitor.
    fn sel_monitor(&self, sel: Rect) -> Rect {
        let p = Point::new(sel.right() - 1, sel.bottom() - 1);
        self.wins
            .iter()
            .map(|w| w.vrect)
            .find(|r| p.x >= r.x && p.x < r.right() && p.y >= r.y && p.y < r.bottom())
            .or_else(|| self.wins.first().map(|w| w.vrect))
            .unwrap_or(self.bounds)
    }

    fn finish(&mut self, action: Option<Action>) {
        if action.is_some() {
            if let Some(s) = self.sel {
                *LAST_SIZE.lock().unwrap() = Some((s.w as i32, s.h as i32));
            }
        }
        self.result =
            action.and_then(|a| self.sel.map(|s| (s, a, std::mem::take(&mut self.annots))));
        self.done = true;
        // The overlay activated the application to receive keystrokes;
        // without handing activation back, keystrokes after the overlay
        // closes fall into the void — the previous app never refocuses
        // until the user clicks it. `deactivate` (macOS 14 deployment
        // target) makes the system reactivate the previously active app.
        #[cfg(target_os = "macos")]
        macos::yield_activation();
    }

    /// Activate a toolbar item — shared by the mouse hit-test path and
    /// accessibility press actions so both drive identical behavior.
    /// `i` is the window index the input arrived on.
    fn activate_item(&mut self, item: Item, i: usize) {
        // actions and tool switches end a text edit so it
        // bakes into the result; option clicks (size, color,
        // bold) live-update the draft and keep it open
        if matches!(item, Item::Act(_) | Item::Tool(_)) {
            self.commit_annot();
        }
        match item {
            Item::Act(action) => {
                log::info!("overlay action: {action:?} (toolbar click)");
                self.finish(Some(action));
            }
            Item::Undo => self.undo(),
            Item::Redo => self.redo(),
            Item::Size(s) => {
                self.size = s;
                if let Some(tb) = &mut self.toolbar {
                    tb.size = s;
                }
                self.dirty = true;
            }
            Item::FontSize(s) => {
                self.font_size = s as usize;
                if let Some(tb) = &mut self.toolbar {
                    tb.font_size = s;
                }
                if let Some(Annotation::Text { px, .. }) = &mut self.active {
                    *px = annotate::TEXT_SIZES[s as usize] as f64;
                }
                self.dirty = true;
            }
            Item::Color(c) => {
                self.color = c;
                if let Some(tb) = &mut self.toolbar {
                    tb.color = c;
                }
                if let Some(Annotation::Text { rgb, .. }) = &mut self.active {
                    *rgb = annotate::PALETTE[c];
                }
                self.dirty = true;
            }
            Item::Bold => {
                self.bold = !self.bold;
                if let Some(tb) = &mut self.toolbar {
                    tb.bold = self.bold;
                }
                if let Some(Annotation::Text { bold, .. }) = &mut self.active {
                    *bold = self.bold;
                }
                self.dirty = true;
            }
            Item::Tool(t) => {
                let nt = if self.tool == Some(t) { None } else { Some(t) };
                self.set_tool(nt, i);
            }
            Item::More => {
                let mr = self.sel.map(|s| self.sel_monitor(s));
                let armed = self.tool.is_some() && self.tool != Some(Tool::Select);
                if let Some(tb) = &mut self.toolbar {
                    tb.more = !tb.more;
                    if let (Some(sel), Some(mr)) = (self.sel, mr) {
                        tb.layout(sel, mr, armed);
                    }
                    tb.hover = None;
                }
                self.dirty = true;
            }
        }
    }

    /// Arm `nt` (None = disarm) from a toolbar click or its letter key. The
    /// second row goes back from More to the tool's options.
    fn set_tool(&mut self, nt: Option<Tool>, i: usize) {
        self.tool = nt;
        if let Some(t) = nt.filter(|t| *t != Tool::Select) {
            *LAST_TOOL.lock().unwrap() = Some(t);
        }
        if nt != Some(Tool::Select) {
            self.selected = None;
        }
        let mr = self.sel.map(|s| self.sel_monitor(s));
        if let Some(tb) = &mut self.toolbar {
            tb.tool = nt;
            tb.more = false;
            // Select has no stroke options to show
            if let (Some(sel), Some(mr)) = (self.sel, mr) {
                tb.layout(sel, mr, nt.is_some() && nt != Some(Tool::Select));
            }
            tb.hover = None;
        }
        self.dirty = true;
        // `get` not indexing: a headless session has no windows, and the
        // state machine must not require one — the icon is cosmetic
        if let Some(w) = self.wins.get(i) {
            w.win.set_cursor(self.cursor_icon());
        }
    }

    /// Pointer shape for the current zone: toolbar button beats annotation
    /// beats armed tool. Shared by tool-arm and hover paths so they agree.
    fn cursor_icon(&self) -> winit::window::CursorIcon {
        use winit::window::CursorIcon as C;
        let over_btn = self
            .toolbar
            .as_ref()
            .and_then(|tb| tb.hit(self.cursor))
            .is_some();
        if over_btn {
            return C::Pointer;
        }
        let over_annot = self.hit_top(self.cursor).is_some();
        match self.tool {
            Some(Tool::Text) if over_annot => C::Text,
            Some(Tool::Text) => C::Crosshair,
            Some(Tool::Select) | None if over_annot => C::Move,
            Some(Tool::Select) | None => C::Default,
            Some(_) => C::Crosshair,
        }
    }

    /// `Some` exactly once when the session has ended (see `OverlayEvent`).
    fn outcome(&mut self) -> Option<OverlayEvent> {
        if !self.done || self.reported {
            return None;
        }
        self.reported = true;
        if let Some(c) = self.picked.take() {
            return Some(OverlayEvent::ColorPicked(c));
        }
        Some(match self.result.take() {
            Some((r, a, an)) => OverlayEvent::Done(r, a, an),
            None => OverlayEvent::Cancelled,
        })
    }

    /// Begin a stroke with the armed tool at the cursor.
    fn begin_annot(&mut self, t: Tool, p: Point) {
        // annotations live inside the captured region only
        let p = self.sel_clamp(p);
        self.draft = match t {
            // the text draft is edited in place (caret/IME), not dragged
            Tool::Text | Tool::Select => None,
            _ => t.gesture().map(|g| qs_doc::draft::Draft::begin(g, pf(p))),
        };
        self.caret = 0;
        self.caret_anchor = None;
        self.ime_seen = false;
        let rgb = annotate::PALETTE[self.color];
        let w = annotate::SIZES[self.size as usize] as f64;
        let next_step = 1 + self
            .annots
            .iter()
            .filter(|a| matches!(a, Annotation::Step { .. }))
            .count() as u32;
        self.active = Some(match t {
            Tool::Step => Annotation::Step {
                c: p,
                n: next_step,
                rgb,
            },
            Tool::Select => return, // armed select grabs, never strokes
            Tool::Pen => Annotation::Pen {
                pts: vec![p],
                w,
                rgb,
            },
            Tool::Highlighter => Annotation::Marker {
                pts: vec![p],
                w: annotate::MARKER_SIZES[self.size as usize] as f64,
                rgb,
            },
            Tool::Arrow => Annotation::Arrow { a: p, b: p, w, rgb },
            Tool::Rect => Annotation::Rect {
                r: Rect::new(p.x, p.y, 0, 0),
                w,
                rgb,
            },
            Tool::Ellipse => Annotation::Ellipse {
                r: Rect::new(p.x, p.y, 0, 0),
                w,
                rgb,
            },
            Tool::Blur => Annotation::Pixelate(Rect::new(p.x, p.y, 0, 0)),
            Tool::Text => Annotation::Text {
                pos: p,
                text: String::new(),
                px: annotate::TEXT_SIZES[self.font_size] as f64,
                bold: self.bold,
                rgb,
            },
            _ => unreachable!("overlay only arms the shared tool subset"),
        });
        self.dirty = true;
    }

    /// Commit the in-progress stroke into the annotation layer / bright canvas.
    fn commit_annot(&mut self) {
        self.preedit.clear();
        self.caret_anchor = None;
        self.ime_seen = false;
        let draft = self.draft.take();
        let Some(an) = self.active.take() else { return };
        let ok = match &an {
            Annotation::Text { text, .. } => !text.trim().is_empty(),
            _ => draft.is_none_or(|d| {
                // arrows keep any nonzero length; boxes need a real area
                let min = if matches!(an, Annotation::Arrow { .. }) {
                    1.0
                } else {
                    MIN_SELECT as f32
                };
                !d.degenerate(min)
            }),
        };
        if !ok {
            return;
        }
        let op = if let Annotation::Pixelate(r) = an {
            let rc = self.canvas_rect(r);
            let (cw, ch) = self.canvas_dims();
            let block = self
                .canvas_monitor()
                .len(annotate::PIX_BLOCK as f64)
                .round()
                .max(2.0) as i32;
            let backup = annotate::pixelate_canvas(&mut self.bright, cw, ch, rc, block);
            Op::Add {
                pix: Some((rc, backup)),
            }
        } else {
            self.blit_to_layers(&an);
            Op::Add { pix: None }
        };
        self.annots.push(an);
        self.ops.push(op);
        self.redo.clear(); // a fresh edit invalidates the redo stack
        self.sync_tb_flags();
        self.dirty = true;
    }

    /// Rasterize a committed stroke into every window's physical-res layer —
    /// the same code path as the drag preview, so what you see while drawing
    /// is exactly what gets committed.
    fn blit_to_layers(&mut self, an: &Annotation) {
        for w in &mut self.wins {
            let s = w.win.inner_size();
            let layer = w
                .layer
                .get_or_insert_with(|| vec![0u32; s.width as usize * s.height as usize]);
            an.render_phys(
                &mut annotate::ArgbLayer {
                    buf: layer,
                    w: s.width as usize,
                    h: s.height as usize,
                },
                w.vrect,
                w.win.scale_factor(),
            );
        }
    }

    /// Rebuild the layer in every window from the annotation list — needed
    /// when Undo removes an overlapping stroke.
    fn rerender_layers(&mut self) {
        for w in &mut self.wins {
            if let Some(l) = &mut w.layer {
                l.fill(0);
            }
        }
        let annots = std::mem::take(&mut self.annots);
        for a in &annots {
            // pixelate lives in `bright`, not the stroke layer — rendering it
            // here would bake its preview border into the committed layer
            if a.movable() {
                self.blit_to_layers(a);
            }
        }
        self.annots = annots;
    }

    /// `annots` changed: layers and toolbar catch up, selection invalidates.
    fn after_edit(&mut self) {
        self.selected = None;
        self.rerender_layers();
        self.sync_tb_flags();
        self.dirty = true;
    }

    /// Index of the topmost annotation under `p` (last-to-first), if any.
    fn hit_top(&self, p: Point) -> Option<usize> {
        self.annots.iter().rposition(|a| a.hit(p))
    }

    /// Point clamped into the confirmed selection — drawing, writing
    /// and moving are confined to the captured region.
    fn sel_clamp(&self, p: Point) -> Point {
        match self.sel {
            Some(s) => Point::new(p.x.clamp(s.x, s.right()), p.y.clamp(s.y, s.bottom())),
            None => p,
        }
    }

    /// Ordered byte range of the draft-text selection, if non-empty.
    fn edit_range(&self) -> Option<(usize, usize)> {
        let a = self.caret_anchor?;
        (a != self.caret).then_some((a.min(self.caret), a.max(self.caret)))
    }

    /// Insert `s` at the caret, replacing any selected text.
    fn edit_insert(&mut self, s: &str) {
        let range = self.edit_range();
        if let Some(Annotation::Text { text, .. }) = &mut self.active {
            if let Some((a, b)) = range {
                text.drain(a..b);
                self.caret = a;
            }
            let c = floor_boundary(text, self.caret);
            text.insert_str(c, s);
            self.caret = c + s.len();
        }
        self.caret_anchor = None;
        self.dirty = true;
    }

    /// Backspace: delete the selection, else the char before the caret.
    fn edit_backspace(&mut self) {
        let range = self.edit_range();
        if let Some(Annotation::Text { text, .. }) = &mut self.active {
            if let Some((a, b)) = range {
                text.drain(a..b);
                self.caret = a;
            } else {
                let c = floor_boundary(text, self.caret);
                let prev = prev_boundary(text, c);
                text.drain(prev..c);
                self.caret = prev;
            }
        }
        self.caret_anchor = None;
        self.dirty = true;
    }

    /// Forward-delete: same, for the char after the caret.
    fn edit_delete(&mut self) {
        let range = self.edit_range();
        if let Some(Annotation::Text { text, .. }) = &mut self.active {
            if let Some((a, b)) = range {
                text.drain(a..b);
                self.caret = a;
            } else {
                let c = floor_boundary(text, self.caret);
                let next = next_boundary(text, c);
                text.drain(c..next);
            }
        }
        self.caret_anchor = None;
        self.dirty = true;
    }

    /// Arrow key: shift extends the selection, ⌘/Ctrl jumps to an end,
    /// plain arrows collapse the selection or step one char.
    fn edit_move(&mut self, left: bool) {
        let Some(Annotation::Text { text, .. }) = &self.active else {
            return;
        };
        if self.mods.shift_key() {
            self.caret_anchor.get_or_insert(self.caret);
        } else if let Some((a, b)) = self.edit_range() {
            self.caret = if left { a } else { b };
            self.caret_anchor = None;
            self.dirty = true;
            return;
        } else {
            self.caret_anchor = None;
        }
        let c = floor_boundary(text, self.caret);
        self.caret = if self.mods.super_key() || self.mods.control_key() {
            if left {
                0
            } else {
                text.len()
            }
        } else if left {
            prev_boundary(text, c)
        } else {
            next_boundary(text, c)
        };
        self.dirty = true;
    }

    /// ⌘A: select the whole draft.
    fn edit_select_all(&mut self) {
        if let Some(Annotation::Text { text, .. }) = &self.active {
            self.caret_anchor = Some(0);
            self.caret = text.len();
            self.dirty = true;
        }
    }

    /// Canvas pixel under the pointer, from the full-brightness frame.
    fn hover_pixel(&self) -> Option<u32> {
        let (wi, hx, hy) = self.hover_px?;
        let w = self.wins.get(wi)?;
        let (x, y) = self.canvas_xy(w, hx, hy);
        let (cw, ch) = self.canvas_dims();
        self.pixel_at(cw, ch, x, y)
    }

    /// Surface px in window `w` -> canvas px, the mapping `draw` uses.
    fn canvas_xy(&self, w: &WinCtx, hx: f64, hy: f64) -> (i32, i32) {
        let o = LogicalPoint::new(w.vrect.x, w.vrect.y).to_physical(&self.canvas_monitor());
        let k = self.cscale / w.win.scale_factor();
        ((o.x + hx * k) as i32, (o.y + hy * k) as i32)
    }

    fn pixel_at(&self, cw: usize, ch: usize, x: i32, y: i32) -> Option<u32> {
        (x >= 0 && y >= 0 && (x as usize) < cw && (y as usize) < ch)
            .then(|| self.bright[y as usize * cw + x as usize] & 0xFF_FFFF)
    }

    /// Physical dims of the `bright` canvas, for pixel-edit ops.
    fn canvas_dims(&self) -> (usize, usize) {
        {
            let p = LogicalRect::from(self.bounds).to_physical(&self.canvas_monitor());
            (p.w as usize, p.h as usize)
        }
    }

    fn sync_tb_flags(&mut self) {
        if let Some(tb) = &mut self.toolbar {
            tb.can_undo = !self.ops.is_empty();
            tb.has_redo = !self.redo.is_empty();
        }
    }

    fn undo(&mut self) {
        // while an annot is detached in `grabbed`, op indexes into `annots`
        // would desync — no undo until the drag settles
        if self.grabbed.is_some() {
            return;
        }
        let Some(op) = self.ops.pop() else { return };
        match op {
            Op::Add { pix } => {
                let an = self.annots.pop().expect("Add op without annotation");
                if let Some((rc, back)) = pix {
                    let (cw, ch) = self.canvas_dims();
                    annotate::restore_canvas(&mut self.bright, cw, ch, rc, &back);
                }
                self.redo.push(RedoOp::Add(an));
            }
            Op::Move { idx, before, after } => {
                self.annots[idx] = before;
                self.redo.push(RedoOp::Move { idx, after });
            }
            Op::Remove { idx, annot } => {
                self.annots.insert(idx, annot);
                self.redo.push(RedoOp::Remove { idx });
            }
        }
        self.after_edit();
    }

    fn redo(&mut self) {
        if self.grabbed.is_some() {
            return;
        }
        let Some(op) = self.redo.pop() else {
            return;
        };
        match op {
            RedoOp::Add(an) => {
                let pix = if let Annotation::Pixelate(r) = an {
                    // deterministic: re-pixelating the restored pixels
                    // reproduces both the edit and the backup it had
                    let rc = self.canvas_rect(r);
                    let (cw, ch) = self.canvas_dims();
                    let block = self
                        .canvas_monitor()
                        .len(annotate::PIX_BLOCK as f64)
                        .round()
                        .max(2.0) as i32;
                    let nb = annotate::pixelate_canvas(&mut self.bright, cw, ch, rc, block);
                    Some((rc, nb))
                } else {
                    None
                };
                self.annots.push(an);
                self.ops.push(Op::Add { pix });
            }
            RedoOp::Move { idx, after } => {
                let before = std::mem::replace(&mut self.annots[idx], after.clone());
                self.ops.push(Op::Move { idx, before, after });
            }
            RedoOp::Remove { idx } => {
                let annot = self.annots.remove(idx);
                self.ops.push(Op::Remove { idx, annot });
            }
        }
        self.after_edit();
    }

    /// Reset annotation state when the user starts a fresh selection.
    fn clear_annots(&mut self) {
        self.annots.clear();
        self.redo.clear();
        self.active = None;
        self.draft = None;
        self.tool = None;
        self.selected = None;
        self.grabbed = None;
        for w in &mut self.wins {
            w.layer = None;
        }
        // newest-first: overlapping pixelate backups must peel back in LIFO
        // order or the newer backup re-stamps scrambled pixels over the
        // older one's originals
        let (cw, ch) = self.canvas_dims();
        for op in self.ops.drain(..).rev() {
            if let Op::Add {
                pix: Some((rc, back)),
            } = op
            {
                annotate::restore_canvas(&mut self.bright, cw, ch, rc, &back);
            }
        }
        self.preedit.clear();
        self.ime_seen = false;
    }

    fn redraw_all(&self) {
        for w in &self.wins {
            w.win.request_redraw();
        }
    }

    /// Coalesced dirty pass — during a selection drag only the monitor(s)
    /// touched by the preview rect need a full present.
    fn redraw_dirty(&self) {
        let preview = self
            .anchor
            .map(|a| Rect::from_drag(a, self.cursor))
            .or(self.sel);
        if let Some(r) = preview {
            let mut any = false;
            for w in &self.wins {
                if r.intersection(&w.vrect).is_some() {
                    w.win.request_redraw();
                    any = true;
                }
            }
            if !any {
                self.redraw_all();
            }
        } else {
            self.redraw_all();
        }
    }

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
    fn vrect_of(m: &MonitorHandle) -> Rect {
        let p = m.position();
        let sz = m.size();
        PhysicalRect::new(p.x, p.y, sz.width, sz.height)
            .to_logical(&MonitorScale::new(m.scale_factor()))
            .into()
    }

    fn draw(&mut self, id: WindowId) {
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
    }
}

impl Session {
    /// Create one borderless window per monitor (was `ApplicationHandler::resumed`).
    fn spawn_windows<T: From<accesskit_winit::Event> + Send + 'static>(
        &mut self,
        el: &ActiveEventLoop,
        proxy: EventLoopProxy<T>,
    ) -> Result<()> {
        for m in el.available_monitors() {
            let attrs = Window::default_attributes()
                .with_title("Capture overlay")
                .with_decorations(false)
                .with_resizable(false)
                .with_active(true)
                .with_window_level(WindowLevel::AlwaysOnTop)
                // AccessKit must attach before the window is first shown.
                .with_visible(false);
            // macOS: Borderless fullscreen enters a *new Space* — wrong for an
            // overlay. Cover the monitor with a plain borderless window whose
            // level/frame are set post-creation instead.
            #[cfg(target_os = "macos")]
            let attrs = attrs.with_position(m.position()).with_inner_size(m.size());
            #[cfg(not(target_os = "macos"))]
            let attrs = attrs.with_fullscreen(Some(Fullscreen::Borderless(Some(m.clone()))));
            let win = match el.create_window(attrs) {
                Ok(w) => w,
                Err(e) => {
                    log::warn!("overlay window creation failed: {e}");
                    continue;
                }
            };
            let win = Rc::new(win);
            let a11y = accesskit_winit::Adapter::with_event_loop_proxy(el, &win, proxy.clone());
            #[cfg(target_os = "macos")]
            macos::prepare_overlay_window(&win, &m);
            // launched via global hotkey -> no activation token; nudge the
            // compositor so keyboard focus lands on us (Esc must reach us)
            win.request_user_attention(Some(winit::window::UserAttentionType::Critical));
            // without this winit never routes keys through the input context,
            // so IME-composed text (Vietnamese Telex, CJK) cannot arrive
            win.set_ime_allowed(true);
            let surf = Context::new(win.clone()).and_then(|c| Surface::new(&c, win.clone()));
            match surf {
                Ok(surf) => self.wins.push(WinCtx {
                    win,
                    surf,
                    vrect: Self::vrect_of(&m),
                    a11y: Some(a11y),
                    a11y_active: false,
                    layer: None,
                    base_dim: None,
                }),
                Err(e) => log::warn!("overlay surface creation failed: {e}"),
            }
        }
        if self.wins.is_empty() {
            anyhow::bail!("could not create any overlay window");
        }
        // adapters are attached on every window — safe to reveal them all
        for w in &self.wins {
            w.win.set_visible(true);
        }
        self.redraw_all();
        Ok(())
    }

    /// Adapter events for one of the overlay windows. Click actions map
    /// back onto the same item activation the mouse hit-test uses —
    /// focus-only navigation never fires anything.
    fn accesskit_event(&mut self, id: WindowId, ev: accesskit_winit::WindowEvent) {
        let Some(i) = self.wins.iter().position(|w| w.win.id() == id) else {
            return;
        };
        match ev {
            accesskit_winit::WindowEvent::InitialTreeRequested => {
                self.wins[i].a11y_active = true;
                self.publish_tree(i);
            }
            accesskit_winit::WindowEvent::AccessibilityDeactivated => {
                self.wins[i].a11y_active = false;
            }
            accesskit_winit::WindowEvent::ActionRequested(req) => {
                if req.action != accesskit::Action::Click {
                    // Focus in particular must never activate — a VoiceOver
                    // user landing on Done is browsing, not confirming
                    return;
                }
                if self.done {
                    return;
                }
                if let Some(item) = a11y::item_from_node_id(req.target_node) {
                    // option items are meaningless before the toolbar
                    // exists; guard like the mouse path, which can only
                    // hit items that are laid out
                    let laid_out = self
                        .toolbar
                        .as_ref()
                        .is_some_and(|tb| tb.buttons.iter().any(|(it, _)| *it == item));
                    if laid_out {
                        self.activate_item(item, i);
                    }
                } else if let Some(sb) = &self.sizebar {
                    if let Some(seg) = a11y::seg_lookup(req.target_node, sb) {
                        match seg {
                            toolbar::SegKind::Size(w, h) => self.apply_size(w, h),
                            toolbar::SegKind::Custom => {
                                self.size_input = Some((String::new(), String::new(), false));
                                self.relayout_sizebar();
                                self.dirty = true;
                            }
                            toolbar::SegKind::Current => {}
                        }
                    }
                }
            }
        }
    }

    /// Push fresh trees to the windows an assistive client is listening
    /// on. Called after redraw coalescing — tree state derives from the
    /// same session state the pixels do, so one cadence serves both.
    fn update_accessibility(&mut self) {
        for i in 0..self.wins.len() {
            if self.wins[i].a11y_active {
                self.publish_tree(i);
            }
        }
    }

    fn publish_tree(&mut self, i: usize) {
        let hint = select_hint(self.prefs.keys.copy);
        let tb = self.toolbar.as_ref();
        let sel = self.sel;
        let sb = self.sizebar.as_ref();
        let (vrect, scale) = {
            let w = &self.wins[i];
            (w.vrect, w.win.scale_factor())
        };
        let size = self.wins[i].win.inner_size();
        let geo = a11y::WinGeo {
            vrect,
            scale,
            ww: size.width,
            wh: size.height,
        };
        let update = a11y::overlay_tree(tb, sel, &hint, &geo, sb);
        if let Some(a11y) = &mut self.wins[i].a11y {
            a11y.update_if_active(|| update);
        }
    }

    /// Drag motion for the active gesture — grabbed annotations ride the
    /// pointer with incremental integer deltas (no drift, no per-frame
    /// clone of `before`); in-progress strokes feed the draft machine.
    /// Pure over session state: headless tests drive this directly.
    fn drag_motion(&mut self) {
        if let Some(g) = &mut self.grabbed {
            // incremental integer delta — no drift, no per-frame
            // clone of `before`
            let dx = self.cursor.x - g.last.x;
            let dy = self.cursor.y - g.last.y;
            if dx != 0 || dy != 0 {
                g.annot.translate(dx, dy);
                // blocks stay inside the captured region
                if let Some(s) = self.sel {
                    let b = g.annot.bbox();
                    let fx = if b.x < s.x {
                        s.x - b.x
                    } else if b.right() > s.right() {
                        s.right() - b.right()
                    } else {
                        0
                    };
                    let fy = if b.y < s.y {
                        s.y - b.y
                    } else if b.bottom() > s.bottom() {
                        s.bottom() - b.bottom()
                    } else {
                        0
                    };
                    g.annot.translate(fx, fy);
                }
                g.last = self.cursor;
                self.dirty = true;
            }
        } else if self.anchor.is_some() || self.active.is_some() {
            let p = self.sel_clamp(self.cursor);
            if let Some(d) = &mut self.draft {
                d.update(pf(p), 0.0);
                let shape = d.shape();
                if let Some(an) = &mut self.active {
                    an.apply_draft(&shape);
                }
            }
            self.dirty = true;
        }
    }

    /// Pointer moved over window `i` (position in its physical px) — tracks the
    /// virtual cursor, feeds the pre-selection loupe, drags grabbed annotations
    /// and in-progress strokes, and hovers the toolbar/sizebar.
    fn on_cursor_moved(&mut self, i: usize, position: PhysicalPosition<f64>) {
        // position is physical px; virtual coords are logical
        let v = self.wins[i].vrect;
        let l = PhysicalPoint::new(position.x, position.y)
            .to_logical(&MonitorScale::new(self.wins[i].win.scale_factor()));
        self.cursor = Point::new(v.x + l.x, v.y + l.y);
        // before a selection the loupe follows the pointer: repaint
        // the monitor it is on, and the one it just left
        let prev = self.hover_px.map(|h| h.0);
        self.hover_px = Some((i, position.x, position.y));
        if self.sel.is_none() && self.anchor.is_none() {
            self.wins[i].win.request_redraw();
            if let Some(p) = prev.filter(|&p| p != i) {
                if let Some(w) = self.wins.get(p) {
                    w.win.request_redraw();
                }
            }
        }
        if self.grabbed.is_some() || self.anchor.is_some() || self.active.is_some() {
            self.drag_motion();
        } else if let Some(tb) = &mut self.toolbar {
            let h = tb.hit(self.cursor);
            if h != tb.hover {
                tb.hover = h;
                self.dirty = true;
            }
            let sh = self
                .sizebar
                .as_ref()
                .and_then(|sb| sb.seg_at(self.cursor))
                .filter(|_| self.size_input.is_none());
            if let Some(sb) = &mut self.sizebar {
                if sh != sb.hover {
                    sb.hover = sh;
                    self.dirty = true;
                }
            }
            let icon = self.cursor_icon();
            self.wins[i].win.set_cursor(icon);
        }
    }

    /// Mouse press/release over window `i` — the click state machine: selection
    /// drag, exact-size type-in, toolbar clicks, stroke start/commit, grab moves.
    fn on_mouse_input(&mut self, i: usize, state: ElementState) {
        match state {
            ElementState::Pressed => {
                // the size bar sits above the toolbar in z-order
                let sb_seg = self.sizebar.as_ref().and_then(|sb| sb.hit(self.cursor));
                if let Some(seg) = sb_seg {
                    match seg {
                        toolbar::SegKind::Size(w, h) => self.apply_size(w, h),
                        toolbar::SegKind::Custom => {
                            self.size_input = Some((String::new(), String::new(), false));
                            self.relayout_sizebar();
                            self.dirty = true;
                        }
                        toolbar::SegKind::Current => {}
                    }
                    return;
                }
                // clicks while the type-in is live: on the bar do nothing,
                // anywhere else cancel it, then fall through normally
                if self.size_input.is_some() {
                    if self
                        .sizebar
                        .as_ref()
                        .is_some_and(|sb| sb.contains(self.cursor))
                    {
                        return;
                    }
                    self.size_input = None;
                    self.relayout_sizebar();
                    self.dirty = true;
                }
                if self
                    .sizebar
                    .as_ref()
                    .is_some_and(|sb| sb.contains(self.cursor))
                {
                    // padding inside the pill but off every segment
                    return;
                }
                // resolve the toolbar hit first so the borrows below are
                // free to mutate the whole App
                let hit_item = self
                    .toolbar
                    .as_ref()
                    .and_then(|tb| tb.hit(self.cursor).map(|bi| tb.buttons[bi].0));
                if let Some(item) = hit_item {
                    self.activate_item(item, i);
                    return;
                }
                if let Some(tb) = &self.toolbar {
                    if tb.contains(self.cursor) {
                        return; // padding area: swallow, don't start a drag
                    }
                    // armed tool: a click outside the toolbar starts a
                    // stroke — or moves the text caret when typing
                    if let Some(t) = self.tool {
                        if t == Tool::Select {
                            // grab the topmost picked annotation: it
                            // leaves `annots` and rides the preview path
                            if let Some(i) = self.hit_top(self.cursor) {
                                let an = self.annots.remove(i);
                                self.grabbed = Some(Grab {
                                    idx: i,
                                    before: an.clone(),
                                    annot: an,
                                    start: self.cursor,
                                    last: self.cursor,
                                });
                                self.selected = None;
                                self.rerender_layers();
                            } else {
                                self.selected = None;
                            }
                            self.dirty = true;
                            return;
                        }
                        // click inside the live draft moves the caret
                        // instead of ending the edit
                        if t == Tool::Text
                            && self.active.as_ref().is_some_and(|a| a.hit(self.cursor))
                        {
                            if let Some(i) = self
                                .active
                                .as_ref()
                                .and_then(|a| a.text_index_at(self.cursor))
                            {
                                self.caret = i;
                                self.caret_anchor = None;
                                self.dirty = true;
                            }
                            return;
                        }
                        self.commit_annot();
                        self.begin_annot(t, self.cursor);
                        return;
                    }
                    // No tool armed: clicking an existing annotation grabs
                    // and moves it instead of wiping the whole selection.
                    if let Some(hit_i) = self.hit_top(self.cursor) {
                        let an = self.annots.remove(hit_i);
                        self.grabbed = Some(Grab {
                            idx: hit_i,
                            before: an.clone(),
                            annot: an,
                            start: self.cursor,
                            last: self.cursor,
                        });
                        self.selected = None;
                        self.rerender_layers();
                        self.dirty = true;
                        return;
                    }
                    // clicked outside the toolbar and outside any annotation:
                    // start a fresh selection
                    self.toolbar = None;
                    self.sel = None;
                    self.clear_annots();
                    self.dirty = true;
                }
                // anchor-only change paints nothing yet; the first
                // motion event will redraw — skip the sync fullscreen
                // redraw here (it stalls the drag start)
                self.anchor = Some(self.cursor);
            }
            ElementState::Released => {
                if let Some(g) = self.grabbed.take() {
                    // a drag is a Move op; a bare click just selects
                    if self.cursor != g.start {
                        self.ops.push(Op::Move {
                            idx: g.idx,
                            before: g.before,
                            after: g.annot.clone(),
                        });
                        self.redo.clear();
                    }
                    self.annots.insert(g.idx, g.annot);
                    self.after_edit();
                    if self.cursor == g.start {
                        self.selected = Some(g.idx);
                    }
                    return;
                }
                if self.active.is_some() {
                    // text stays live for keyboard input until Enter /
                    // the next click — strokes commit on release
                    if !matches!(self.active, Some(Annotation::Text { .. })) {
                        self.commit_annot();
                    }
                    return;
                }
                let Some(a) = self.anchor.take() else { return };
                let sel = Rect::from_drag(a, self.cursor);
                if sel.w >= MIN_SELECT && sel.h >= MIN_SELECT {
                    self.enter_selection(sel);
                } else if let Some(snap) = self.smart_snap() {
                    // Smart Snap: a bare click on the frozen screen
                    // takes the rect bordered by its nearest edges —
                    // the accessibility-free way to hit a window's
                    // pixel-perfect bounds in one click (#84).
                    self.enter_selection(snap);
                } else {
                    self.finish(None);
                }
            }
        }
    }

    /// Key release — only the IME-swallowed-space payback cares about releases
    /// (winit#4526); everything else acts on presses.
    fn on_key_release(&mut self, event: &winit::event::KeyEvent) {
        let swallowed =
            matches!(event.logical_key, Key::Named(NamedKey::Space)) && !self.space_down;
        self.space_down = false;
        if swallowed
            && self.ime_seen
            && self.preedit.is_empty()
            && !self.mods.super_key()
            && !self.mods.control_key()
        {
            if let Some(Annotation::Text { text, .. }) = &mut self.active {
                // a commit that already carried the space isn't
                // owed a second one
                let c = floor_boundary(text, self.caret);
                if !text[..c].ends_with(' ') {
                    text.insert(c, ' ');
                    self.caret = c + 1;
                    self.dirty = true;
                }
            }
        }
    }

    /// Key press — the text editor owns the keyboard while a Text draft is live,
    /// then the exact-size type-in, then selection nudges and tool/action shortcuts.
    fn on_key_press(&mut self, i: usize, event: &winit::event::KeyEvent) {
        if matches!(event.logical_key, Key::Named(NamedKey::Space)) {
            self.space_down = true;
        }
        // text tool owns the keyboard while a Text annotation is
        // live: a real editing box — caret, selection, arrows,
        // ⌘A; Enter commits, Esc drops the draft
        if matches!(self.active, Some(Annotation::Text { .. })) {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => {
                    self.active = None;
                    self.draft = None;
                    self.preedit.clear();
                    self.ime_seen = false;
                }
                Key::Named(NamedKey::Enter) => self.commit_annot(),
                Key::Named(NamedKey::Backspace) => self.edit_backspace(),
                Key::Named(NamedKey::Delete) => self.edit_delete(),
                Key::Named(NamedKey::ArrowLeft) => self.edit_move(true),
                Key::Named(NamedKey::ArrowRight) => self.edit_move(false),
                Key::Named(NamedKey::Space) => self.edit_insert(" "),
                Key::Character(c)
                    if (self.mods.super_key() || self.mods.control_key()) && c.as_str() == "a" =>
                {
                    self.edit_select_all()
                }
                Key::Character(s) if !self.mods.super_key() && !self.mods.control_key() => {
                    self.edit_insert(s.as_str());
                }
                _ => {}
            }
            self.dirty = true;
            return;
        }
        // exact-size type-in owns the keyboard while live: digits
        // fill W then H, X/Tab hops fields, Enter applies, Esc drops
        if self.size_input.is_some() {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => {
                    self.size_input = None;
                }
                Key::Named(NamedKey::Enter) => {
                    // incomplete input stays open rather than
                    // vanishing — losing typed digits is worse
                    let parsed = self
                        .size_input
                        .as_ref()
                        .and_then(|(w, h, _)| toolbar::parse_size(w, h));
                    if let Some((w, h)) = parsed {
                        self.size_input = None;
                        self.apply_size(w, h);
                    }
                }
                Key::Named(NamedKey::Backspace) => {
                    if let Some((w, h, on_h)) = &mut self.size_input {
                        if *on_h {
                            if h.pop().is_none() {
                                *on_h = false;
                            }
                        } else {
                            w.pop();
                        }
                    }
                }
                Key::Named(NamedKey::Tab) => {
                    if let Some((w, _, on_h)) = &mut self.size_input {
                        if !w.is_empty() {
                            *on_h = true;
                        }
                    }
                }
                Key::Character(c) if !self.mods.super_key() && !self.mods.control_key() => {
                    if let Some((w, h, on_h)) = &mut self.size_input {
                        for ch in c.chars() {
                            if ch.is_ascii_digit() {
                                let f = if *on_h { &mut *h } else { &mut *w };
                                // 5 digits is past any real screen
                                if f.len() < 5 {
                                    f.push(ch);
                                }
                            } else if matches!(ch, 'x' | 'X' | '\u{d7}' | '*' | ' ')
                                && !w.is_empty()
                            {
                                *on_h = true;
                            }
                        }
                    }
                }
                _ => {}
            }
            self.relayout_sizebar();
            self.dirty = true;
            return;
        }
        // arrows nudge the selection 1px (Shift = 10px); Alt+arrows
        // resize it at the bottom-right edge instead of moving it
        if self.sel.is_some() && !self.mods.super_key() && !self.mods.control_key() {
            let step = if self.mods.shift_key() { 10 } else { 1 };
            let resize = self.mods.alt_key();
            let delta = match &event.logical_key {
                Key::Named(NamedKey::ArrowLeft) => Some((-step, 0)),
                Key::Named(NamedKey::ArrowRight) => Some((step, 0)),
                Key::Named(NamedKey::ArrowUp) => Some((0, -step)),
                Key::Named(NamedKey::ArrowDown) => Some((0, step)),
                _ => None,
            };
            if let Some((dx, dy)) = delta {
                self.nudge_sel(dx, dy, resize);
                return;
            }
        }
        // a digit starts the exact-size type-in (digits are free of
        // every tool and action binding)
        if !self.mods.super_key() && !self.mods.control_key() && !self.mods.alt_key() {
            if let Key::Character(c) = &event.logical_key {
                if c.chars().all(|ch| ch.is_ascii_digit()) && !c.is_empty() {
                    self.size_input = Some((c.to_string(), String::new(), false));
                    self.relayout_sizebar();
                    self.dirty = true;
                    return;
                }
            }
        }
        // Esc mid-grab: cancel the move, keep the annotation
        if matches!(event.logical_key, Key::Named(NamedKey::Escape)) && self.grabbed.is_some() {
            if let Some(g) = self.grabbed.take() {
                self.annots.insert(g.idx, g.before);
                self.after_edit();
            }
            return;
        }
        // Select tool: Esc deselects, Delete/Backspace removes it
        if let Some(i) = self.selected {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => {
                    self.selected = None;
                    self.dirty = true;
                    return;
                }
                Key::Named(NamedKey::Backspace) | Key::Named(NamedKey::Delete) => {
                    let annot = self.annots.remove(i);
                    self.ops.push(Op::Remove { idx: i, annot });
                    self.redo.clear();
                    self.after_edit();
                    return;
                }
                _ => {}
            }
        }
        if matches!(event.logical_key, Key::Named(NamedKey::Escape)) {
            self.finish(None);
            return;
        }
        // Copy key before any selection: copy the colour under the
        // pointer. No tool or action key is live yet, so it can't
        // shadow one.
        if self.sel.is_none() && self.anchor.is_none() {
            if let Key::Character(c) = &event.logical_key {
                let ch = c.chars().next().map(|c| c.to_ascii_lowercase());
                let plain = !self.mods.super_key() && !self.mods.control_key();
                if ch == Some(self.prefs.keys.copy) && plain {
                    if let Some(rgb) = self.hover_pixel() {
                        self.picked = Some(hex(rgb));
                        self.done = true;
                    }
                    return;
                }
            }
        }
        // Enter = Done, the highlighted primary button (copy + save)
        if matches!(event.logical_key, Key::Named(NamedKey::Enter))
            && self.sel.is_some()
            && self.toolbar.is_some()
        {
            self.commit_annot();
            self.finish(Some(Action::Copy));
            return;
        }
        // Toolbar actions — same keys as the buttons. Ctrl/⌘+key is
        // the documented path; plain keys (S/C/…) work too so Linux
        // users aren't stuck when they skip the modifier.
        if self.sel.is_some() && self.toolbar.is_some() {
            if let Key::Character(c) = &event.logical_key {
                let Some(ch) = c.chars().next().map(|c| c.to_ascii_lowercase()) else {
                    return;
                };
                let modded = self.mods.super_key() || self.mods.control_key();
                if modded && ch == self.prefs.keys.undo {
                    if self.mods.shift_key() {
                        self.redo();
                    } else {
                        self.undo();
                    }
                    return;
                }
                // save/copy: plain S/C or Ctrl/⌘+key; rest need modifier
                let k = &self.prefs.keys;
                let act = if ch == k.save {
                    Some(Action::Save)
                } else if ch == k.copy {
                    Some(Action::Copy)
                } else if ch == k.edit {
                    Some(Action::Edit)
                } else if modded {
                    match ch {
                        x if x == k.ocr => Some(Action::Ocr),
                        x if x == k.share => Some(Action::Share),
                        x if x == k.scroll => Some(Action::Scroll),
                        x if x == k.record => Some(Action::Record),
                        _ => None,
                    }
                } else {
                    None
                };
                if let Some(a) = act {
                    log::info!("overlay action: {a:?} (key '{ch}')");
                    self.finish(Some(a));
                } else if let Some(t) = toolbar::tool_from_key(ch).filter(|_| !modded) {
                    self.commit_annot();
                    self.set_tool(Some(t), i);
                }
            }
        }
    }

    fn window_event(&mut self, id: WindowId, event: WindowEvent) {
        if self.done {
            return;
        }
        let Some(i) = self.wins.iter().position(|w| w.win.id() == id) else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => self.finish(None),
            WindowEvent::RedrawRequested => self.draw(id),
            WindowEvent::CursorMoved { position, .. } => self.on_cursor_moved(i, position),
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => self.on_mouse_input(i, state),
            // IME-composed text (Vietnamese Telex/VNI, dead keys) arrives as
            // Commit strings, not KeyboardInput; Preedit is the in-flight
            // composition — shown so the user can see what is being typed
            WindowEvent::Ime(winit::event::Ime::Preedit(s, _)) => {
                if matches!(self.active, Some(Annotation::Text { .. })) {
                    self.preedit = s;
                    self.ime_seen = true;
                    self.dirty = true;
                }
            }
            WindowEvent::Ime(winit::event::Ime::Commit(s)) => {
                self.preedit.clear();
                if matches!(self.active, Some(Annotation::Text { .. })) {
                    self.ime_seen = true;
                    self.edit_insert(&s);
                }
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            // a space the IME ate as its commit trigger leaks its release
            // without a press — pay it back, once (winit#4526)
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Released => {
                self.on_key_release(&event)
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.on_key_press(i, &event)
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn char_boundaries_are_unicode_safe() {
        // 'ệ' is 3 UTF-8 bytes — index arithmetic must never split it
        let s = "việt"; // v=0, i=1, ệ=2..5, t=5
        assert_eq!(s.len(), 6);
        // inside the 'ệ': floor snaps back to its first byte
        assert_eq!(floor_boundary(s, 3), 2);
        assert_eq!(floor_boundary(s, 99), s.len());
        // prev/next walk whole chars, not bytes
        assert_eq!(prev_boundary(s, 4), 1);
        assert_eq!(prev_boundary(s, 5), 2);
        assert_eq!(next_boundary(s, 1), 2);
        assert_eq!(next_boundary(s, 2), 5);
        assert_eq!(next_boundary(s, s.len()), s.len());
        assert_eq!(prev_boundary(s, 0), 0);
    }

    #[test]
    fn hex_drops_the_alpha_byte() {
        assert_eq!(hex(0xFF1E90FF), "#1E90FF");
        assert_eq!(hex(0x000000), "#000000");
    }

    /// Loupe on a 1x surface: cells are LOUPE_CELL px, the centre cell shows
    /// the pixel under the pointer and gets a contrasting ring.
    #[test]
    fn the_loupe_magnifies_the_pixel_under_the_pointer() {
        let (sw, sh) = (400usize, 400usize);
        let mut buf = vec![0u32; sw * sh];
        let px = |dx: i32, dy: i32| {
            if (dx, dy) == (0, 0) {
                0xFF0000
            } else {
                0x00FF00
            }
        };
        let (lx, ly) = paint_loupe(&mut buf, sw, sh, (50.0, 50.0), 1.0, px);
        let cell = LOUPE_CELL as i32;
        let side = cell * LOUPE_CELLS;
        // below-right of the pointer, readout corner under it
        assert_eq!((lx, ly), (70, 70 + side));
        let at = |x: i32, y: i32| buf[y as usize * sw + x as usize];
        let centre = 70 + (LOUPE_CELLS / 2) * cell + cell / 2;
        assert_eq!(at(centre, centre), 0xFF0000);
        // a cell one step off-centre stays inside the disc; the square's
        // corners deliberately do not — the loupe is circular
        assert_eq!(at(centre + cell, centre), 0x00FF00);
        assert_eq!(at(70 + cell / 2, 70 + cell / 2), 0);
        // red is dark by luma, so the ring is white
        let ring = 70 + (LOUPE_CELLS / 2) * cell - 1;
        assert_eq!(at(ring, centre), 0xFFFFFF);
    }

    #[test]
    fn the_loupe_flips_to_stay_on_the_surface() {
        let (sw, sh) = (400usize, 400usize);
        let mut buf = vec![0u32; sw * sh];
        let side = LOUPE_CELL as i32 * LOUPE_CELLS;
        let (lx, ly) = paint_loupe(&mut buf, sw, sh, (390.0, 390.0), 1.0, |_, _| 0x123456);
        assert_eq!(lx, 390 - 20 - side);
        assert_eq!(ly, 390 - 20 - side - 40 + side);
        // nothing was drawn right of or below the pointer
        assert!(buf[395 * sw + 395] == 0);
    }
    // ---- headless interaction-machine tests (R1 slice 3) ----
    // The input state machine (on_mouse_input / editing / undo) never
    // touches windows, so a Session with `wins: vec![]` is fully
    // driveable from tests — no event loop, no monitor, no GPU.

    fn headless() -> Session {
        let mut s = Session::default_state();
        // a non-empty bounds gives sel_monitor a sane fallback rect
        s.bounds = Rect::new(0, 0, 1920, 1080);
        s
    }

    fn press(s: &mut Session, x: i32, y: i32) {
        s.cursor = Point::new(x, y);
        s.on_mouse_input(0, ElementState::Pressed);
    }

    fn release(s: &mut Session, x: i32, y: i32) {
        s.cursor = Point::new(x, y);
        s.on_mouse_input(0, ElementState::Released);
    }

    fn drag(s: &mut Session, x0: i32, y0: i32, x1: i32, y1: i32) {
        press(s, x0, y0);
        release(s, x1, y1);
    }

    #[test]
    fn drag_of_min_size_enters_toolbar_phase() {
        let mut s = headless();
        drag(&mut s, 100, 100, 200, 200);
        assert_eq!(s.sel, Some(Rect::new(100, 100, 100, 100)));
        assert!(s.toolbar.is_some());
        assert!(!s.done);
    }

    #[test]
    fn step_badges_commit_on_click_and_count_up() {
        let mut s = headless();
        drag(&mut s, 100, 100, 400, 400);
        s.tool = Some(Tool::Step);
        // a click well inside the selection, away from the chrome edges
        drag(&mut s, 200, 200, 200, 200);
        assert_eq!(s.annots.len(), 1);
        assert!(matches!(s.annots[0], Annotation::Step { n: 1, .. }));
        drag(&mut s, 250, 250, 250, 250);
        assert_eq!(s.annots.len(), 2);
        assert!(matches!(s.annots[1], Annotation::Step { n: 2, .. }));
    }

    #[test]
    fn pen_stroke_with_real_motion_commits() {
        let mut s = headless();
        drag(&mut s, 100, 100, 400, 400);
        s.tool = Some(Tool::Pen);
        press(&mut s, 200, 200);
        for (x, y) in [(210, 205), (220, 210), (230, 220)] {
            s.cursor = Point::new(x, y);
            s.drag_motion();
        }
        release(&mut s, 230, 220);
        assert_eq!(s.annots.len(), 1);
        match &s.annots[0] {
            Annotation::Pen { pts, .. } => assert!(pts.len() >= 2),
            _ => panic!("expected pen stroke"),
        }
        assert_eq!(s.ops.len(), 1);
    }

    #[test]
    fn degenerate_pen_stroke_is_dropped_on_commit() {
        let mut s = headless();
        drag(&mut s, 100, 100, 400, 400);
        s.tool = Some(Tool::Pen);
        // no motion between press and release — a zero-length stroke
        // is noise, not ink: the commit must reject it
        drag(&mut s, 200, 200, 200, 200);
        assert!(s.annots.is_empty());
        assert!(s.ops.is_empty());
    }

    #[test]
    fn undo_pops_add_and_redo_replays_it() {
        let mut s = headless();
        drag(&mut s, 100, 100, 400, 400);
        s.tool = Some(Tool::Step);
        drag(&mut s, 200, 200, 200, 200);
        assert_eq!(s.annots.len(), 1);
        s.undo();
        assert!(s.annots.is_empty());
        assert_eq!(s.redo.len(), 1);
        s.redo();
        assert_eq!(s.annots.len(), 1);
        assert!(matches!(s.annots[0], Annotation::Step { n: 1, .. }));
        // redo re-applied as a fresh op — undo history stays consistent
        assert_eq!(s.ops.len(), 1);
    }

    #[test]
    fn a_fresh_edit_invalidates_the_redo_stack() {
        let mut s = headless();
        drag(&mut s, 100, 100, 400, 400);
        s.tool = Some(Tool::Step);
        drag(&mut s, 200, 200, 200, 200);
        s.undo();
        assert_eq!(s.redo.len(), 1);
        drag(&mut s, 250, 250, 250, 250);
        assert!(s.redo.is_empty());
    }

    #[test]
    fn dragging_an_annotation_records_a_move_op() {
        let mut s = headless();
        drag(&mut s, 100, 100, 400, 400);
        s.tool = Some(Tool::Step);
        drag(&mut s, 200, 200, 200, 200);
        s.tool = None;
        // grab the badge at its centre and drag it 30px right/down —
        // the motion itself goes through drag_motion exactly like the
        // production cursor_moved path drives it
        press(&mut s, 200, 200);
        assert!(s.grabbed.is_some());
        // it leaves `annots` while dragged so the preview path owns it
        assert!(s.annots.is_empty());
        s.cursor = Point::new(230, 230);
        s.drag_motion();
        release(&mut s, 230, 230);
        assert_eq!(s.annots.len(), 1);
        match &s.annots[0] {
            Annotation::Step { c, .. } => assert_eq!(*c, Point::new(230, 230)),
            _ => panic!("expected step"),
        }
        assert!(matches!(s.ops.last(), Some(Op::Move { .. })));
    }

    #[test]
    fn a_bare_click_on_an_annotation_selects_without_a_move_op() {
        let mut s = headless();
        drag(&mut s, 100, 100, 400, 400);
        s.tool = Some(Tool::Step);
        drag(&mut s, 200, 200, 200, 200);
        s.tool = None;
        let ops_before = s.ops.len();
        drag(&mut s, 200, 200, 200, 200);
        assert_eq!(s.selected, Some(0));
        assert_eq!(s.ops.len(), ops_before, "bare click must not record ops");
    }

    #[test]
    fn undo_is_blocked_while_an_annotation_is_grabbed() {
        let mut s = headless();
        drag(&mut s, 100, 100, 400, 400);
        s.tool = Some(Tool::Step);
        drag(&mut s, 200, 200, 200, 200);
        s.tool = None;
        press(&mut s, 200, 200);
        // mid-drag the op indexes into `annots` would desync — the
        // undo must refuse rather than corrupt the log
        s.undo();
        release(&mut s, 200, 200);
        assert_eq!(s.annots.len(), 1);
    }

    #[test]
    fn text_editing_is_unicode_safe_end_to_end() {
        let mut s = headless();
        drag(&mut s, 100, 100, 400, 400);
        s.tool = Some(Tool::Text);
        press(&mut s, 200, 200);
        assert!(matches!(s.active, Some(Annotation::Text { .. })));
        s.edit_insert("việt");
        s.edit_insert(" nam");
        if let Some(Annotation::Text { text, .. }) = &s.active {
            assert_eq!(text, "việt nam");
        } else {
            panic!("text draft lost");
        }
        // caret sits at end; backspace eats a whole char, never half of 'ệ'
        s.caret = 5; // after 'ệ' (v,i,ệ = bytes 0,1,2..5)
        s.edit_backspace();
        if let Some(Annotation::Text { text, .. }) = &s.active {
            assert_eq!(text, "vit nam");
        } else {
            panic!("text draft lost");
        }
        assert_eq!(s.caret, 2);
    }

    #[test]
    fn selected_text_is_replaced_as_a_whole() {
        let mut s = headless();
        drag(&mut s, 100, 100, 400, 400);
        s.tool = Some(Tool::Text);
        press(&mut s, 200, 200);
        s.edit_insert("hello");
        s.edit_select_all();
        s.edit_insert("bye");
        if let Some(Annotation::Text { text, .. }) = &s.active {
            assert_eq!(text, "bye");
        } else {
            panic!("text draft lost");
        }
    }

    #[test]
    fn empty_text_drops_on_commit_but_real_text_stays() {
        let mut s = headless();
        drag(&mut s, 100, 100, 400, 400);
        s.tool = Some(Tool::Text);
        press(&mut s, 200, 200);
        // whitespace-only drafts are noise — committing must drop them
        s.edit_insert("   ");
        s.commit_annot();
        assert!(s.annots.is_empty());
        // a second draft with real content survives the same path
        s.begin_annot(Tool::Text, Point::new(200, 200));
        s.edit_insert("note");
        s.commit_annot();
        assert_eq!(s.annots.len(), 1);
    }

    #[test]
    fn clicking_outside_chrome_restarts_the_selection() {
        let mut s = headless();
        drag(&mut s, 100, 100, 400, 400);
        assert!(s.toolbar.is_some());
        // a press far outside the selection wipes the phase and re-anchors
        press(&mut s, 900, 900);
        assert!(s.toolbar.is_none());
        assert!(s.sel.is_none());
        assert!(s.annots.is_empty());
        assert_eq!(s.anchor, Some(Point::new(900, 900)));
    }
}
