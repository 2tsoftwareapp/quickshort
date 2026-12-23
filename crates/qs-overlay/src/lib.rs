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
mod paint;
use paint::*;
mod history;
mod input;
mod snap;
mod toolbar;

pub use annotate::{annotate_image, Annotation, PALETTE, PIX_BLOCK, STEP_R};
pub use toolbar::{paint_dock, paint_glyph, Action, Item, Tool};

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
/// A monitor repaints when the selection touches it now, or did last pass.
fn needs_redraw(prev: Option<Rect>, cur: Rect, vrect: Rect) -> bool {
    cur.intersection(&vrect).is_some()
        || prev.is_some_and(|p| p.intersection(&vrect).is_some())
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

    /// Ask before a reset drops this overlay: `false` means strokes are on
    /// screen and this was the first ask, so keep the overlay.
    pub fn confirm_discard(&mut self) -> bool {
        self.s.confirm_discard()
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
    /// a first Esc / repeated capture hotkey asked to throw strokes
    /// away; the second one does it
    discard_armed: bool,
    /// last rect `redraw_dirty` presented — the monitors it left still
    /// show it until they are redrawn
    last_preview: Option<Rect>,
    /// the first-frame timing has been logged
    presented: bool,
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
            discard_armed: false,
            last_preview: None,
            presented: false,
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

    /// Anything a cancel would throw away. A grabbed stroke is out of
    /// `annots` while it moves.
    fn has_strokes(&self) -> bool {
        !self.annots.is_empty() || self.active.is_some() || self.grabbed.is_some()
    }

    /// Whether a cancel may go ahead now. With strokes on screen the first
    /// ask only arms (and shows the hint); the second one confirms.
    fn confirm_discard(&mut self) -> bool {
        if !self.has_strokes() || self.discard_armed {
            return true;
        }
        self.discard_armed = true;
        self.dirty = true;
        false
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

    fn redraw_all(&self) {
        for w in &self.wins {
            w.win.request_redraw();
        }
    }

    /// Coalesced dirty pass — during a selection drag only the monitor(s)
    /// touched by the preview rect need a full present.
    fn redraw_dirty(&mut self) {
        let preview = self
            .anchor
            .map(|a| Rect::from_drag(a, self.cursor))
            .or(self.sel);
        let prev = std::mem::replace(&mut self.last_preview, preview);
        if let Some(r) = preview {
            let mut any = false;
            for w in &self.wins {
                if needs_redraw(prev, r, w.vrect) {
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
    fn a_monitor_the_selection_left_is_repainted_once() {
        let second = Rect::new(100, 0, 100, 100);
        let inside = Rect::new(10, 10, 20, 20);
        let spanning = Rect::new(90, 10, 40, 20);
        assert!(needs_redraw(Some(spanning), inside, second));
        assert!(!needs_redraw(Some(inside), inside, second));
        assert!(!needs_redraw(None, inside, second));
    }

    #[test]
    fn strokes_need_two_asks_before_they_are_discarded() {
        let mut s = Session::default_state();
        assert!(s.confirm_discard(), "nothing drawn: cancel at once");

        s.annots.push(Annotation::Pixelate(Rect::new(0, 0, 4, 4)));
        assert!(!s.confirm_discard());
        assert!(s.confirm_discard());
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
