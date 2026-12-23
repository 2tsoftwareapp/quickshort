//! Quick-access card — a small always-on-top thumbnail popup shown after a
//! resident capture completes. Gives one-click follow-up actions (Copy /
//! Save / Share) without reopening the overlay; auto-dismisses on a
//! countdown that resets whenever the user interacts with it.

use anyhow::{Context, Result};
use fontdue::Font;
use image::RgbaImage;
use qs_overlay::sdf::{fill_cov, rrect_sdf, Canvas};
use softbuffer::{Context as SbContext, Surface};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::window::{Window, WindowId, WindowLevel};

use crate::settings::system_font;
use crate::ui::{card_chrome, disc, pill, strip};
use crate::widgets::{two_lines, Txt};

const W: f64 = 424.0;
const H: f64 = 108.0;
const TTL: Duration = Duration::from_secs(8);
const THUMB: usize = 80;
/// Left edge of the status text, and the width it may use.
const MSG_X: f64 = 104.0;
const MSG_W: f64 = W - MSG_X - 16.0;

/// What the host should do in response to a card click.
#[derive(Clone, Copy)]
pub enum QaAction {
    Copy,
    /// card shows Save (image only exists in memory)
    SaveNow,
    /// card shows Open (image is already on disk)
    Reveal,
    Share,
    /// force the built-in quick link even when `[share_dest]` is set —
    /// the right-click alternative on the Share pill
    ShareBuiltin,
    /// kill the link Share just minted — same pill, flipped label
    Revoke,
    /// pad + gradient + shadow — mutates the image the card holds
    Beautify,
    /// float the image in an always-on-top window (resident app only)
    Pin,
    /// thumbnail click — open the shot in Quickshort Editor
    Edit,
    /// recordings only: put the clip file itself on the clipboard
    CopyFile,
    Close,
}

enum Btn {
    Copy,
    SaveOrReveal,
    Share,
    Beautify,
    Pin,
    /// recordings only: open the clip in the editor's trim view
    Trim,
    /// recordings only: copy the clip file to the clipboard
    CopyFile,
}

impl Btn {
    fn rect(&self) -> (f64, f64, f64, f64) {
        match self {
            Btn::Copy => (104.0, 66.0, 56.0, 26.0),
            Btn::SaveOrReveal => (168.0, 66.0, 56.0, 26.0),
            Btn::Share => (232.0, 66.0, 56.0, 26.0),
            Btn::Beautify => (296.0, 66.0, 68.0, 26.0),
            Btn::Pin => (372.0, 66.0, 44.0, 26.0),
            Btn::Trim => (104.0, 66.0, 56.0, 26.0),
            Btn::CopyFile => (232.0, 66.0, 56.0, 26.0),
        }
    }
    fn label(&self, saved: bool, shared: bool) -> &'static str {
        match self {
            Btn::Copy => "Copy",
            Btn::SaveOrReveal => {
                if saved {
                    "Open"
                } else {
                    "Save"
                }
            }
            Btn::Share => {
                if shared {
                    "Revoke"
                } else {
                    "Share"
                }
            }
            Btn::Beautify => "Beautify",
            Btn::Pin => "Pin",
            Btn::Trim => "Trim",
            Btn::CopyFile => "Copy",
        }
    }
    fn action(&self, saved: bool, shared: bool) -> QaAction {
        match self {
            Btn::Copy => QaAction::Copy,
            Btn::SaveOrReveal => {
                if saved {
                    QaAction::Reveal
                } else {
                    QaAction::SaveNow
                }
            }
            Btn::Share => {
                if shared {
                    QaAction::Revoke
                } else {
                    QaAction::Share
                }
            }
            Btn::Beautify => QaAction::Beautify,
            Btn::Pin => QaAction::Pin,
            Btn::Trim => QaAction::Edit,
            Btn::CopyFile => QaAction::CopyFile,
        }
    }
}

const BTNS_PIN: &[Btn] = &[
    Btn::Copy,
    Btn::SaveOrReveal,
    Btn::Share,
    Btn::Beautify,
    Btn::Pin,
];
/// one-shot mode: no Pin — the process exits and the window would die
const BTNS: &[Btn] = &[Btn::Copy, Btn::SaveOrReveal, Btn::Share, Btn::Beautify];
/// A recording: Copy/Share/Beautify/Pin would act on the thumbnail frame as
/// if it were the capture — the video card trims, opens, or copies the
/// clip file itself.
const BTNS_VIDEO: &[Btn] = &[Btn::Trim, Btn::SaveOrReveal, Btn::CopyFile];
const CLOSE: (f64, f64, f64) = (W - 26.0, 14.0, 9.0); // cx, cy, r

/// Everything `render` needs — kept apart from the window/surface so
/// `draw` can borrow `surf` mutably while the state stays immutable.
struct CardState {
    font: Font,
    thumb: Vec<u32>,
    msg: String,
    accent: u32,
    saved: Option<PathBuf>,
    /// a share upload is in flight — Share stays dimmed
    sharing: bool,
    /// a live link exists for this shot — Share pill reads Revoke
    shared: bool,
    deadline: Instant,
    /// which pills to show — Pin only exists where the host outlives it
    btns: &'static [Btn],
    hover: Option<usize>, // index into btns; 99 = close, 98 = thumb, 90/91 = share menu
    /// configured `[share_dest]` label — Share right-click pops a menu
    /// to pick between it and the built-in quick link
    alt_dest: Option<String>,
    /// the Share destination popup is open
    share_menu: bool,
}

pub struct QuickAccess {
    win: Rc<Window>,
    surf: Surface<Rc<Window>, Rc<Window>>,
    img: RgbaImage,
    st: CardState,
    a11y: Option<accesskit_winit::Adapter>,
    a11y_active: bool,
    /// AccessKit must attach before the first show — visible on first pump
    show_after_init: bool,
    /// the entrance runs once, after the first frame is on screen
    entered: bool,
    /// expiry fade in progress; the card is dropped when it ends
    #[cfg(target_os = "macos")]
    closing: Option<Instant>,
}

impl QuickAccess {
    /// Card docked at `pos` (a `config::POPUP_POS` key) on the primary
    /// monitor. `pin` enables the Pin pill — only the resident host can
    /// keep a pinned window alive. `alt_dest` labels the configured
    /// `[share_dest]` — when set, right-clicking Share pops a
    /// destination picker.
    #[allow(clippy::too_many_arguments)]
    pub fn open<T: From<accesskit_winit::Event> + Send + 'static>(
        el: &ActiveEventLoop,
        img: RgbaImage,
        msg: &str,
        saved: Option<PathBuf>,
        accent: u32,
        pin: bool,
        pos: &str,
        alt_dest: Option<String>,
        proxy: EventLoopProxy<T>,
    ) -> Result<Self> {
        let attrs = Window::default_attributes()
            .with_decorations(false)
            .with_transparent(crate::widgets::popup_transparent())
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(LogicalSize::new(W, H))
            .with_title("Capture actions")
            // AccessKit must attach before the window is first shown.
            .with_visible(false);
        let win = Rc::new(el.create_window(attrs).context("card window")?);
        let a11y = accesskit_winit::Adapter::with_event_loop_proxy(el, &win, proxy);
        crate::widgets::round_window(&win, crate::widgets::popup_radius(qs_theme::radius::XL));
        crate::widgets::place_popup(&win, el, pos, W, H);
        crate::motion::prepare(&win);
        let surf = SbContext::new(win.clone())
            .and_then(|c| Surface::new(&c, win.clone()))
            .map_err(|e| anyhow::anyhow!("card surface: {e}"))?;
        Ok(Self {
            st: CardState {
                font: system_font()?,
                thumb: make_thumb(&img),
                msg: msg.to_string(),
                accent,
                saved,
                sharing: false,
                shared: false,
                deadline: Instant::now() + TTL,
                btns: if pin { BTNS_PIN } else { BTNS },
                hover: None,
                alt_dest,
                share_menu: false,
            },
            img,
            win,
            surf,
            a11y: Some(a11y),
            a11y_active: false,
            show_after_init: true,
            entered: false,
            #[cfg(target_os = "macos")]
            closing: None,
        })
    }

    pub fn win_id(&self) -> WindowId {
        self.win.id()
    }

    /// Pixels for the follow-up actions — the card owns the capture.
    pub fn image(&self) -> &RgbaImage {
        &self.img
    }

    /// Show the recording pills (Trim, Open) instead of the image ones.
    pub fn set_video(&mut self) {
        self.st.btns = BTNS_VIDEO;
    }

    pub fn saved_path(&self) -> Option<PathBuf> {
        self.st.saved.clone()
    }

    /// A Save click landed — swap the button to Open and report success.
    pub fn set_saved(&mut self, p: PathBuf) {
        self.st.saved = Some(p);
        self.win.request_redraw();
    }

    /// Apply the backdrop transform in place — the saved file (if any)
    /// still holds the un-beautified shot, so Save becomes meaningful
    /// again.
    pub fn beautify(&mut self) {
        self.img = qs_core::beautify(&self.img);
        self.st.thumb = make_thumb(&self.img);
        self.st.saved = None;
        self.notify("Background applied — Save to keep it");
    }

    /// New status line + a fresh countdown; used for action feedback.
    pub fn notify(&mut self, msg: &str) {
        self.st.msg = msg.to_string();
        self.st.deadline = Instant::now() + Duration::from_secs(4);
        self.win.request_redraw();
    }

    pub fn set_sharing(&mut self, on: bool) {
        self.st.sharing = on;
        self.win.request_redraw();
    }

    /// A link was minted/killed — flip the Share pill to Revoke/back.
    pub fn set_shared(&mut self, on: bool) {
        self.st.shared = on;
        self.win.request_redraw();
    }

    /// Host's `about_to_wait` hook — `None` means the card expired.
    pub fn pump(&mut self) -> Option<Instant> {
        if self.show_after_init {
            self.show_after_init = false;
            self.win.set_visible(true);
        }
        let now = Instant::now();
        if now >= self.st.deadline {
            #[cfg(target_os = "macos")]
            {
                let end = *self.closing.get_or_insert_with(|| {
                    crate::motion::fade(&self.win, 0.0);
                    now + crate::motion::EXIT
                });
                if now < end {
                    return Some(end);
                }
            }
            return None;
        }
        // an action during the fade restarted the countdown
        #[cfg(target_os = "macos")]
        if self.closing.take().is_some() {
            crate::motion::fade(&self.win, 1.0);
        }
        // the countdown strip animates — repaint every tick
        self.win.request_redraw();
        let tick = if crate::motion::reduced() { 250 } else { 33 };
        Some(now + Duration::from_millis(tick))
    }

    /// Route a window event; `Some(action)` means the host should act on it.
    pub fn window_event(&mut self, ev: WindowEvent) -> Option<QaAction> {
        if let Some(a11y) = &mut self.a11y {
            a11y.process_event(&self.win, &ev);
        }
        match ev {
            WindowEvent::CloseRequested => Some(QaAction::Close),
            WindowEvent::RedrawRequested => {
                self.draw();
                None
            }
            WindowEvent::CursorMoved { position, .. } => {
                let sf = self.win.scale_factor();
                let h = self.st.hit(position.x / sf, position.y / sf);
                if h != self.st.hover {
                    self.st.hover = h;
                    self.win.request_redraw();
                }
                None
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Right,
                ..
            } => {
                // right-click Share pops the destination picker — only
                // when a [share_dest] is configured is there a choice
                if self.st.alt_dest.is_some()
                    && self
                        .st
                        .hover
                        .is_some_and(|i| matches!(self.st.btns.get(i), Some(Btn::Share)))
                {
                    self.st.share_menu = !self.st.share_menu;
                    self.win.request_redraw();
                }
                None
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => match self.st.hover {
                Some(99) => Some(QaAction::Close),
                Some(98) => Some(QaAction::Edit),
                // share-menu rows: 90 = configured dest, 91 = builtin link
                Some(90) => {
                    self.st.share_menu = false;
                    self.win.request_redraw();
                    if self.st.sharing || self.st.shared {
                        None
                    } else {
                        Some(QaAction::Share)
                    }
                }
                Some(91) => {
                    self.st.share_menu = false;
                    self.win.request_redraw();
                    if self.st.sharing || self.st.shared {
                        None
                    } else {
                        Some(QaAction::ShareBuiltin)
                    }
                }
                // a share already in flight must not spawn a second upload
                Some(i) if matches!(self.st.btns[i], Btn::Share) && self.st.sharing => None,
                Some(i) => {
                    if self.st.share_menu {
                        self.st.share_menu = false;
                        self.win.request_redraw();
                    }
                    Some(self.st.btns[i].action(self.st.saved.is_some(), self.st.shared))
                }
                None => {
                    if self.st.share_menu {
                        self.st.share_menu = false;
                        self.win.request_redraw();
                    }
                    None
                }
            },
            _ => None,
        }
    }

    /// VoiceOver/AT actions — node ids mirror the mouse hit-test's
    /// targets. Returns exactly what a click would have returned.
    pub fn accesskit_event(&mut self, ev: accesskit_winit::WindowEvent) -> Option<QaAction> {
        use crate::a11y::{classify, A11yInput};
        match classify(ev) {
            A11yInput::Activated => {
                self.a11y_active = true;
                self.win.request_redraw();
                None
            }
            A11yInput::Deactivated => {
                self.a11y_active = false;
                None
            }
            A11yInput::Focus | A11yInput::Ignore => None,
            A11yInput::Click(id) => self.a11y_click(id),
        }
    }

    fn a11y_click(&mut self, id: accesskit::NodeId) -> Option<QaAction> {
        match id.0 {
            CLOSE_ID => return Some(QaAction::Close),
            THUMB_ID => return Some(QaAction::Edit),
            SHARE_DEST_ID => {
                self.st.share_menu = false;
                self.win.request_redraw();
                if !self.st.sharing && !self.st.shared {
                    return Some(QaAction::Share);
                }
            }
            SHARE_BUILTIN_ID => {
                self.st.share_menu = false;
                self.win.request_redraw();
                if !self.st.sharing && !self.st.shared {
                    return Some(QaAction::ShareBuiltin);
                }
            }
            n if (PILL_BASE..PILL_BASE + self.st.btns.len() as u64).contains(&n) => {
                let i = (n - PILL_BASE) as usize;
                // same double-upload guard the mouse path enforces
                if matches!(self.st.btns[i], Btn::Share) && self.st.sharing {
                    return None;
                }
                if self.st.share_menu {
                    self.st.share_menu = false;
                    self.win.request_redraw();
                }
                return Some(self.st.btns[i].action(self.st.saved.is_some(), self.st.shared));
            }
            _ => {}
        }
        None
    }

    /// Publish the control tree after a draw — the card repaints at ~8Hz
    /// for its countdown strip, but AccessKit drops unchanged nodes, so
    /// the cost is one small tree build per tick while a reader is on.
    fn update_accessibility(&mut self) {
        if !self.a11y_active {
            return;
        }
        let update = self.tree();
        if let Some(a11y) = &mut self.a11y {
            a11y.update_if_active(|| update);
        }
    }

    fn tree(&self) -> accesskit::TreeUpdate {
        use crate::a11y::{popup_tree, Control};
        let mut controls = vec![
            Control::text(STATUS_ID, self.st.msg.clone(), (MSG_X, 10.0, MSG_W, 48.0)),
            Control::button(THUMB_ID, "Open capture in editor", (12.0, (H - THUMB as f64) / 2.0, THUMB as f64, THUMB as f64)),
        ];
        for (i, b) in self.st.btns.iter().enumerate() {
            let label = b.label(self.st.saved.is_some(), self.st.shared);
            let desc = match b {
                Btn::Copy => "Copy the capture image to the clipboard",
                Btn::SaveOrReveal if self.st.saved.is_some() => "Open the saved capture",
                Btn::SaveOrReveal => "Save the capture to disk",
                Btn::Share if self.st.shared => "Revoke the shared link",
                Btn::Share if self.st.sharing => "Share upload in progress",
                Btn::Share => "Share the capture as a link",
                Btn::Beautify => "Add padding, gradient and shadow",
                Btn::Pin => "Float the capture in an always-on-top window",
                Btn::Trim => "Trim the recording in the editor",
                Btn::CopyFile => "Copy the video file to the clipboard",
            };
            let full = if matches!(b, Btn::Share) && self.st.sharing {
                format!("{label} — upload in progress")
            } else {
                label.to_string()
            };
            controls.push(Control::button(PILL_BASE + i as u64, full, b.rect()).described(desc));
        }
        controls.push(
            Control::button(CLOSE_ID, "Dismiss capture card", (W - 35.0, 5.0, 18.0, 18.0)),
        );
        if self.st.share_menu {
            let (mx, my, mw, _) = CardState::share_menu_rect();
            let dest = self.st.alt_dest.clone().unwrap_or_else(|| "configured destination".into());
            controls.push(
                Control::button(SHARE_DEST_ID, format!("Share via {dest}"), (mx, my + 2.0, mw, 28.0)),
            );
            controls.push(
                Control::button(SHARE_BUILTIN_ID, "Share via quick link", (mx, my + 30.0, mw, 28.0)),
            );
        }
        popup_tree(&self.win, "Capture saved", &controls)
    }

    fn draw(&mut self) {
        let size = self.win.inner_size();
        let (sw, sh) = match (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) {
            (Some(w), Some(h)) => (w.get() as usize, h.get() as usize),
            _ => return,
        };
        let _ = self.surf.resize(
            NonZeroU32::new(sw as u32).unwrap(),
            NonZeroU32::new(sh as u32).unwrap(),
        );
        let Ok(mut buf) = self.surf.buffer_mut() else {
            return;
        };
        buf.fill(0);
        let scale = self.win.scale_factor();
        self.st.render(&mut buf, sw, sh, scale);
        let _ = buf.present();
        if !self.entered {
            self.entered = true;
            crate::motion::enter(&self.win);
        }
        self.update_accessibility();
    }
}

impl CardState {
    /// Hit-test logical coords; 99 marks the close circle.
    /// Where the destination popup sits — over the message area; the
    /// card is too short for a below-the-pill flyout.
    fn share_menu_rect() -> (f64, f64, f64, f64) {
        (104.0, 30.0, 176.0, 60.0)
    }

    fn hit(&self, x: f64, y: f64) -> Option<usize> {
        let (cx, cy, r) = CLOSE;
        if (x - cx).powi(2) + (y - cy).powi(2) <= r * r {
            return Some(99);
        }
        if self.share_menu {
            let (mx, my, mw, _) = Self::share_menu_rect();
            if x >= mx && x <= mx + mw {
                for i in 0..2usize {
                    let ry = my + 2.0 + i as f64 * 28.0;
                    if y >= ry && y <= ry + 28.0 {
                        return Some(90 + i);
                    }
                }
            }
        }
        let ty = (H - THUMB as f64) / 2.0;
        if x >= 12.0 && x <= 12.0 + THUMB as f64 && y >= ty && y <= ty + THUMB as f64 {
            return Some(98);
        }
        self.btns.iter().position(|b| {
            let (bx, by, bw, bh) = b.rect();
            x >= bx && x <= bx + bw && y >= by && y <= by + bh
        })
    }

    /// Paints the whole card into an ARGB buffer — split from `draw` so a
    /// test can render to a file without a window.
    fn render(&self, buf: &mut [u32], sw: usize, sh: usize, scale: f64) {
        let mut cv = Canvas::new(buf, sw, sh, scale);

        // card body + fake shadow fringe (same trick as the toast)
        card_chrome(
            &mut cv,
            W,
            H,
            crate::widgets::popup_radius(qs_theme::radius::XL),
            qs_theme::pal().popover,
            qs_theme::pal().popover_border,
            qs_theme::pal().fringe,
        );

        // thumbnail: cover-cropped square with rounded corners
        let (tx, ty, tr) = (12.0_f64, (H - THUMB as f64) / 2.0, 8.0_f64);
        for py in 0..sh as i32 {
            for px in 0..sw as i32 {
                let lx = px as f64 / scale;
                let ly = py as f64 / scale;
                if lx < tx || ly < ty || lx >= tx + THUMB as f64 || ly >= ty + THUMB as f64 {
                    continue;
                }
                let d = rrect_sdf(
                    lx,
                    ly,
                    tx + THUMB as f64 / 2.0,
                    ty + THUMB as f64 / 2.0,
                    THUMB as f64 / 2.0,
                    THUMB as f64 / 2.0,
                    tr,
                );
                let cov = fill_cov(d, scale);
                if cov <= 0.0 {
                    continue;
                }
                let i = ((ly - ty) as usize) * THUMB + (lx - tx) as usize;
                cv.blend(px, py, self.thumb[i], cov);
            }
        }

        let t = Txt {
            font: &self.font,
            scale,
        };
        // the card is fixed-width: a long status takes a second line, so a
        // suffix such as "+ GIF" stays readable
        let fg = qs_theme::pal().fg;
        match two_lines(&t, 13.0, &self.msg, MSG_W) {
            (line, None) => t.draw(&mut cv, MSG_X, 40.0, 13.0, &line, fg),
            (first, Some(second)) => {
                t.draw(&mut cv, MSG_X, 34.0, 13.0, &first, fg);
                t.draw(&mut cv, MSG_X, 52.0, 13.0, &second, fg);
            }
        }

        // action pills
        for (i, b) in self.btns.iter().enumerate() {
            let (bx, by, bw, bh) = b.rect();
            let hot = self.hover == Some(i);
            let dim = matches!(b, Btn::Share) && self.sharing;
            let alpha = if dim {
                0.5
            } else {
                1.0
            };
            // the first pill is the card's main action (Copy, or Trim for a
            // clip): filled, so it reads before the rest
            let primary = i == 0;
            let (fill, border, fg) = if primary {
                let fill = qs_theme::accent_deep();
                (fill, fill, qs_theme::pal().on_accent)
            } else if hot {
                (qs_theme::pal().control_hot, qs_theme::pal().popover_border, qs_theme::pal().fg)
            } else {
                (qs_theme::pal().control, qs_theme::pal().popover_border, qs_theme::pal().fg)
            };
            // primary keeps its fill on hover and dims a step at rest
            let alpha = if primary && !hot { 0.92 } else { alpha };
            pill(&mut cv, (bx, by, bw, bh), qs_theme::radius::MD, fill, border, alpha);
            let label = if dim {
                "…"
            } else {
                b.label(self.saved.is_some(), self.shared)
            };
            let tw = t.width(12.0, label);
            t.draw(&mut cv, bx + (bw - tw) / 2.0, by + 17.5, 12.0, label, fg);
        }

        // share-destination popup — floats over the message area; ids
        // 90/91 in `hit` give each row its action
        if self.share_menu {
            if let Some(alt) = &self.alt_dest {
                let (mx, my, mw, mh) = Self::share_menu_rect();
                pill(&mut cv, (mx, my, mw, mh), 8.0, qs_theme::pal().control, qs_theme::pal().popover_border, 1.0);
                for (i, (label, tick)) in [
                    (format!("→ {alt}"), true),
                    ("→ Quickshort link".to_string(), false),
                ]
                .iter()
                .enumerate()
                {
                    let ry = my + 2.0 + i as f64 * 28.0;
                    if self.hover == Some(90 + i) {
                        pill(
                            &mut cv,
                            (mx + 2.0, ry, mw - 4.0, 28.0),
                            6.0,
                            qs_theme::pal().control_hot,
                            qs_theme::pal().control_hot,
                            1.0,
                        );
                    }
                    t.draw(&mut cv, mx + 12.0, ry + 19.0, 12.0, label, qs_theme::pal().fg);
                    if *tick {
                        t.draw(&mut cv, mx + mw - 24.0, ry + 19.0, 12.0, "✓", qs_theme::pal().fg);
                    }
                }
            }
        }

        // close: small circle with an ×
        let (cx, cy, r) = CLOSE;
        let hot = self.hover == Some(99);
        disc(
            &mut cv,
            cx,
            cy,
            r,
            if hot {
                qs_theme::pal().control_hot
            } else {
                qs_theme::pal().control
            },
            1.0,
        );
        t.draw(&mut cv, cx - 3.4, cy + 4.6, 11.0, "×", qs_theme::pal().fg);

        // countdown strip along the bottom
        let rem = (self.deadline - Instant::now()).as_secs_f64() / TTL.as_secs_f64();
        strip(
            &mut cv,
            (12.0, H - 4.0, (W - 24.0) * rem.clamp(0.0, 1.0), 2.0),
            self.accent,
            0.8,
        );
    }
}

/// One-shot harness: `quickshort --capture` exits after dispatch, so it
/// runs the card on a private event loop — the card's actions then behave
/// exactly like the resident app's, with the blocking clipboard variant.
pub fn standalone(
    img: RgbaImage,
    msg: &str,
    saved: Option<PathBuf>,
    save_dir: PathBuf,
    accent: u32,
    wait_clipboard: bool,
) -> Result<()> {
    use winit::application::ApplicationHandler;
    use winit::event_loop::{ControlFlow, EventLoop, EventLoopProxy};

    enum Ev {
        ShareDone(Result<crate::share::SharedLink, String>),
        AccessKit(accesskit_winit::Event),
    }
    impl From<accesskit_winit::Event> for Ev {
        fn from(ev: accesskit_winit::Event) -> Self {
            Ev::AccessKit(ev)
        }
    }
    struct Run {
        card: Option<QuickAccess>,
        sm: std::sync::Arc<crate::share::ShareManager>,
        proxy: EventLoopProxy<Ev>,
        save_dir: PathBuf,
        wait: bool,
        img: Option<RgbaImage>,
        msg: String,
        saved: Option<PathBuf>,
        accent: u32,
    }
    impl ApplicationHandler<Ev> for Run {
        fn resumed(&mut self, el: &ActiveEventLoop) {
            let img = self.img.take().expect("card opened twice");
            match QuickAccess::open(
                el,
                img,
                &self.msg,
                self.saved.take(),
                self.accent,
                false,
                "top-right",
                crate::dest::config_label(&crate::config::Config::load().share_dest)
                    .map(str::to_string),
                self.proxy.clone(),
            ) {
                Ok(c) => self.card = Some(c),
                Err(e) => {
                    log::warn!("card: {e:#}");
                    el.exit();
                }
            }
        }
        fn window_event(&mut self, _el: &ActiveEventLoop, id: WindowId, ev: WindowEvent) {
            let act = match &mut self.card {
                Some(c) if c.win_id() == id => c.window_event(ev),
                _ => None,
            };
            if matches!(act, Some(QaAction::Close)) {
                self.card = None;
                return;
            }
            if let Some(act) = act {
                self.card_action(act);
            }
        }
        fn user_event(&mut self, _el: &ActiveEventLoop, ev: Ev) {
            match ev {
                Ev::ShareDone(res) => {
                    let Some(c) = &mut self.card else { return };
                    c.set_sharing(false);
                    match res {
                        Ok(l) => {
                            crate::share::record(c.saved_path().unwrap_or_default(), &l);
                            if crate::actions::copy_text(&l.url, self.wait) {
                                c.notify(&format!("Link copied — {}", l.note()));
                            } else {
                                c.notify("Shared, but copying the link failed");
                            }
                        }
                        Err(e) => c.notify(&format!("Share failed: {e}")),
                    }
                }
                Ev::AccessKit(ev) => {
                    let matches = self
                        .card
                        .as_ref()
                        .is_some_and(|c| c.win_id() == ev.window_id);
                    if matches {
                        let act = self
                            .card
                            .as_mut()
                            .unwrap()
                            .accesskit_event(ev.window_event);
                        if let Some(act) = act {
                            self.card_action(act);
                        }
                    }
                }
            }
        }
        fn about_to_wait(&mut self, el: &ActiveEventLoop) {
            match self.card.as_mut().and_then(|c| c.pump()) {
                Some(wake) => el.set_control_flow(ControlFlow::WaitUntil(wake)),
                None => el.exit(),
            }
        }
    }
    impl Run {
        fn card_action(&mut self, act: QaAction) {
            // Close arrives here from the accessibility path — the mouse
            // path intercepts it earlier, but both must be safe
            if matches!(act, QaAction::Close) {
                self.card = None;
                return;
            }
            let Some(c) = &mut self.card else { return };
            match act {
                QaAction::Copy => {
                    if crate::actions::copy_image(c.image(), self.wait) {
                        c.notify("Copied to clipboard");
                    } else {
                        c.notify("Copy failed");
                    }
                }
                QaAction::CopyFile => {
                    if let Some(p) = c.saved_path() {
                        if crate::actions::copy_file(&p, self.wait) {
                            c.notify("Video copied to clipboard");
                        } else {
                            c.notify("Could not copy the video file");
                        }
                    } else {
                        c.notify("No saved video yet");
                    }
                }
                QaAction::SaveNow => match crate::actions::save_to_dir(c.image(), &self.save_dir) {
                    Ok(p) => {
                        c.set_saved(p);
                        c.notify("Screenshot saved");
                    }
                    Err(e) => c.notify(&format!("Save failed: {e}")),
                },
                QaAction::Reveal => {
                    if let Some(p) = c.saved_path() {
                        crate::actions::open_path(&p);
                    }
                }
                QaAction::Beautify => c.beautify(),
                // Pin is resident-only — the pill isn't rendered here
                QaAction::Pin => unreachable!(),
                QaAction::Edit => {
                    let p = c
                        .saved_path()
                        .or_else(|| crate::actions::save_to_dir(c.image(), &self.save_dir).ok());
                    if let Some(p) = p {
                        crate::actions::open_editor(&p);
                    }
                }
                QaAction::Close => {}
                QaAction::Share | QaAction::ShareBuiltin | QaAction::Revoke => {
                    // Share is all this card offers: Revoke can't be produced
                    // (shared stays false), the resident app's menu does that
                    let builtin = matches!(act, QaAction::ShareBuiltin);
                    let (sm, img, px) = (self.sm.clone(), c.image().clone(), self.proxy.clone());
                    c.set_sharing(true);
                    std::thread::spawn(move || {
                        let res = if builtin {
                            sm.share_builtin(&img)
                        } else {
                            sm.share(&img)
                        }
                        .map_err(|e| e.to_string());
                        let _ = px.send_event(Ev::ShareDone(res));
                    });
                }
            }
        }
    }
    let el = EventLoop::<Ev>::with_user_event().build()?;
    let mut run = Run {
        card: None,
        sm: crate::share::ShareManager::new(),
        proxy: el.create_proxy(),
        save_dir,
        wait: wait_clipboard,
        img: Some(img),
        msg: msg.to_string(),
        saved,
        accent,
    };
    el.run_app(&mut run)?;
    Ok(())
}

/// Cover-crop `img` down to a THUMB×THUMB ARGB square (nearest neighbour —
/// it's a preview, not the shipped asset).
fn make_thumb(img: &RgbaImage) -> Vec<u32> {
    let (iw, ih) = (img.width() as usize, img.height() as usize);
    let s = iw.max(ih) as f64 / THUMB as f64;
    let (ox, oy) = (
        (iw as f64 - THUMB as f64 * s).max(0.0) / 2.0,
        (ih as f64 - THUMB as f64 * s).max(0.0) / 2.0,
    );
    let mut t = vec![0u32; THUMB * THUMB];
    for y in 0..THUMB {
        for x in 0..THUMB {
            let sx = (ox + x as f64 * s) as usize;
            let sy = (oy + y as f64 * s) as usize;
            let p = img.get_pixel(sx.min(iw - 1) as u32, sy.min(ih - 1) as u32);
            t[y * THUMB + x] =
                ((p[3] as u32) << 24) | ((p[0] as u32) << 16) | ((p[1] as u32) << 8) | p[2] as u32;
        }
    }
    t
}

const STATUS_ID: u64 = 2;
const THUMB_ID: u64 = 3;
const CLOSE_ID: u64 = 4;
const PILL_BASE: u64 = 10;
const SHARE_DEST_ID: u64 = 20;
const SHARE_BUILTIN_ID: u64 = 21;

#[cfg(test)]
mod tests {
    use super::*;

    /// `cargo test -p qs-app card_png -- --ignored` writes a full-card
    /// render to the temp dir so layout changes can be eyeballed without a display.
    #[test]
    #[ignore]
    fn card_png() {
        let img = RgbaImage::from_fn(800, 500, |x, y| {
            image::Rgba([(x % 255) as u8, (y % 255) as u8, 160, 255])
        });
        let st = CardState {
            font: system_font().unwrap(),
            thumb: make_thumb(&img),
            msg: "Saved quickshort-demo.png".into(),
            accent: 0x1677DF,
            saved: Some("/tmp/x.png".into()),
            sharing: false,
            shared: false,
            deadline: Instant::now() + Duration::from_secs(6),
            btns: BTNS_PIN,
            hover: Some(0),
            alt_dest: None,
            share_menu: false,
        };
        let (w, h) = (W as usize, H as usize);
        let mut buf = vec![0u32; w * h];
        st.render(&mut buf, w, h, 1.0);
        let mut out = RgbaImage::new(w as u32, h as u32);
        for (i, px) in buf.iter().enumerate() {
            out.put_pixel(
                (i % w) as u32,
                (i / w) as u32,
                image::Rgba([(px >> 16) as u8, (px >> 8) as u8, *px as u8, 255]),
            );
        }
        out.save(std::env::temp_dir().join("quickshort-card.png")).unwrap();
        qs_theme::set_theme("light");
        st.render(&mut buf, w, h, 1.0);
        for (i, px) in buf.iter().enumerate() {
            out.put_pixel((i % w) as u32, (i / w) as u32, image::Rgba([(px >> 16) as u8, (px >> 8) as u8, *px as u8, 255]));
        }
        out.save(std::env::temp_dir().join("quickshort-card-light.png")).unwrap();
        qs_theme::set_theme("dark");
    }
}
