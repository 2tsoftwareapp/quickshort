//! Pin-to-screen: an always-on-top floating window showing a capture for
//! reference while the user works. Undecorated; drag anywhere to move.
//!
//! #159 upgrades: a bottom bar, shown while the pointer is over the pin —
//! Copy (image to clipboard), OCR (extract the pinned text to clipboard),
//! zoom level (click resets), click-through, close. Scroll zooms, Alt/Option+scroll fades the window
//! (20%..100%, macOS). Click-through swallows the bar too — the tray
//! "Pinned windows click-through" item is the external unlock.

use crate::widgets::Txt;
use anyhow::{Context, Result};
use image::RgbaImage;
use qs_overlay::sdf::{fill_cov, rrect_sdf, seg_sdf, stroke_cov, Canvas};
use qs_overlay::{paint_dock, paint_glyph, Action, Item, Tool};
use softbuffer::{Context as SbContext, Surface};
use std::num::NonZeroU32;
use std::rc::Rc;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::keyboard::ModifiersState;
use winit::window::{Window, WindowId, WindowLevel};

const MAX_W: f64 = 560.0;
const MAX_H: f64 = 400.0;
/// Zoom bounds for the scroll wheel; 1.0 = pixel-fit at open.
const ZOOM_MIN: f64 = 0.25;
const ZOOM_MAX: f64 = 4.0;
/// Opacity bounds for Alt+scroll — never fully invisible.
const OPACITY_MIN: f64 = 0.2;

/// Bar buttons, left→right; hovered index is `Option<usize>`.
const TOOLS: &[&str] = &["Copy image", "Copy text (OCR)", "Actual size", "Click-through", "Close"];
const ZOOM: usize = 2;
const THRU: usize = 3;
const CLOSE: usize = 4;
/// Button widths; the zoom one holds a percentage.
const WIDTHS: [f64; 5] = [30.0, 30.0, 46.0, 30.0, 30.0];
const TOOL_H: f64 = 28.0;
const TOOL_GAP: f64 = 2.0;
/// Extra room before Close, for the divider.
const SPLIT: f64 = 9.0;
const DOCK_PAD: f64 = 4.0;
const FRAME: f64 = 2.0;

/// Logical rect of button `i` in a window `lw` × `lh`. The bar narrows with
/// the window, so Close stays reachable on a small or zoomed-out pin.
fn slot(i: usize, lw: f64, lh: f64) -> (f64, f64, f64, f64) {
    let total: f64 = WIDTHS.iter().sum::<f64>() + TOOL_GAP * (WIDTHS.len() - 1) as f64 + SPLIT;
    let k = ((lw - 2.0 * DOCK_PAD) / total).min(1.0);
    let split = if i >= CLOSE { SPLIT } else { 0.0 };
    let before: f64 = WIDTHS[..i].iter().sum::<f64>() + TOOL_GAP * i as f64 + split;
    let x = (lw - total * k) / 2.0 + before * k;
    (x, lh - TOOL_H - DOCK_PAD - 6.0, WIDTHS[i] * k, TOOL_H)
}

/// What the host should do after a pin event — keeps window internals
/// out of the host.
pub enum PinOut {
    Close,
    CopyImage,
    OcrText,
}

pub struct Pin {
    win: Rc<Window>,
    surf: Surface<Rc<Window>, Rc<Window>>,
    font: fontdue::Font,
    /// the original capture — clipboard + OCR work on it, not the
    /// display-scaled blit
    img: RgbaImage,
    /// display-sized ARGB pixels + dims — scaling happens once at open
    px: Vec<u32>,
    pw: usize,
    ph: usize,
    zoom: f64,
    opacity: f64,
    /// click-through: cursor events pass to the window below (#159)
    thru: bool,
    /// the pointer is over the window: the bar shows
    inside: bool,
    hover_tool: Option<usize>,
    alt: bool,
    a11y: Option<accesskit_winit::Adapter>,
    a11y_active: bool,
}

impl Pin {
    pub fn open<T: From<accesskit_winit::Event> + Send + 'static>(
        el: &ActiveEventLoop,
        img: &RgbaImage,
        proxy: EventLoopProxy<T>,
    ) -> Result<Self> {
        let (iw, ih) = (img.width() as f64, img.height() as f64);
        let s = (MAX_W / iw).min(MAX_H / ih).min(1.0);
        let (pw, ph) = ((iw * s).max(40.0) as usize, (ih * s).max(40.0) as usize);
        let attrs = Window::default_attributes()
            .with_decorations(false)
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(LogicalSize::new(pw as f64, ph as f64))
            .with_title("Pinned capture")
            // AccessKit must attach before the window is first shown.
            .with_visible(false);
        let win = Rc::new(el.create_window(attrs).context("pin window")?);
        let a11y = accesskit_winit::Adapter::with_event_loop_proxy(el, &win, proxy);
        // Adapter attached — showing now is the documented flow, and the
        // pin is event-driven so there is no pump() to defer visibility to.
        win.set_visible(true);
        // centre of the primary monitor — stacking more pins is the
        // compositor's business
        if let Some(m) = el
            .primary_monitor()
            .or_else(|| el.available_monitors().next())
        {
            let p = m.position();
            let ms = m.size();
            let x = p.x as f64 + (ms.width as f64 - pw as f64) / 2.0;
            let y = p.y as f64 + (ms.height as f64 - ph as f64) / 2.0;
            win.set_outer_position(winit::dpi::PhysicalPosition::new(x, y));
        }
        let surf = SbContext::new(win.clone())
            .and_then(|c| Surface::new(&c, win.clone()))
            .map_err(|e| anyhow::anyhow!("pin surface: {e}"))?;
        Ok(Self {
            px: scale_argb(img, pw, ph),
            img: img.clone(),
            pw,
            ph,
            win,
            surf,
            font: crate::settings::system_font()?,
            zoom: 1.0,
            opacity: 1.0,
            thru: false,
            inside: false,
            hover_tool: None,
            alt: false,
            a11y: Some(a11y),
            a11y_active: false,
        })
    }

    pub fn win_id(&self) -> WindowId {
        self.win.id()
    }

    pub fn image(&self) -> &RgbaImage {
        &self.img
    }

    /// Click-through state — the tray menu offers it as the unlock path.
    pub fn click_through(&self) -> bool {
        self.thru
    }
    pub fn set_click_through(&mut self, on: bool) {
        self.thru = on;
        let _ = self.win.set_cursor_hittest(!on);
        self.win.request_redraw();
    }

    /// The window's logical size at the current zoom.
    fn logical(&self) -> (f64, f64) {
        (self.pw as f64 * self.zoom, self.ph as f64 * self.zoom)
    }

    fn apply_zoom(&mut self, z: f64) {
        self.zoom = z.clamp(ZOOM_MIN, ZOOM_MAX);
        let (w, h) = self.logical();
        let _ = self.win.request_inner_size(LogicalSize::new(w, h));
        self.win.request_redraw();
    }

    fn apply_opacity(&mut self, a: f64) {
        self.opacity = a.clamp(OPACITY_MIN, 1.0);
        set_window_alpha(&self.win, self.opacity);
    }

    fn tool_rect(&self, i: usize) -> (f64, f64, f64, f64) {
        let (lw, lh) = self.logical();
        slot(i, lw, lh)
    }

    /// `Some(action)` when the host should act; `None` = handled/absorbed.
    pub fn window_event(&mut self, ev: WindowEvent) -> Option<PinOut> {
        if let Some(a11y) = &mut self.a11y {
            a11y.process_event(&self.win, &ev);
        }
        match ev {
            WindowEvent::CloseRequested => return Some(PinOut::Close),
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::CursorMoved { position, .. } => {
                let sf = self.win.scale_factor();
                let (x, y) = (position.x / sf, position.y / sf);
                let ti = (0..TOOLS.len()).find(|&i| {
                    let (bx, by, bw, bh) = self.tool_rect(i);
                    x >= bx && x <= bx + bw && y >= by && y <= by + bh
                });
                if !self.inside || ti != self.hover_tool {
                    self.inside = true;
                    self.hover_tool = ti;
                    self.win.request_redraw();
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.inside = false;
                self.hover_tool = None;
                self.win.request_redraw();
            }
            WindowEvent::ModifiersChanged(m) => {
                self.alt = m.state().contains(ModifiersState::ALT);
            }
            WindowEvent::KeyboardInput { event, .. } => {
                // Esc always backs out of click-through — the tray item
                // is the menu path; this is the muscle-memory path.
                if event.state == ElementState::Pressed && self.thru {
                    if let winit::keyboard::PhysicalKey::Code(
                        winit::keyboard::KeyCode::Escape,
                    ) = event.physical_key
                    {
                        self.set_click_through(false);
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let d = match delta {
                    MouseScrollDelta::LineDelta(_, dy) => dy as f64,
                    MouseScrollDelta::PixelDelta(p) => p.y / 40.0,
                };
                if self.alt {
                    self.apply_opacity(self.opacity + d * 0.1);
                } else {
                    self.apply_zoom(self.zoom * (1.0 + d * 0.12));
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(i) = self.hover_tool {
                    return match i {
                        0 => Some(PinOut::CopyImage),
                        1 => Some(PinOut::OcrText),
                        ZOOM => {
                            self.apply_zoom(1.0);
                            None
                        }
                        THRU => {
                            self.set_click_through(!self.thru);
                            None
                        }
                        CLOSE => Some(PinOut::Close),
                        _ => None,
                    };
                }
                // anywhere but the bar: drag the window
                let _ = self.win.drag_window();
            }
            _ => {}
        }
        None
    }

    /// VoiceOver/AT actions. Copy/OCR bubble up to the host exactly as a
    /// click would; zoom reset and click-through are local state and are
    /// applied right here, mirroring the mouse path.
    pub fn accesskit_event(&mut self, ev: accesskit_winit::WindowEvent) -> Option<PinOut> {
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
            A11yInput::Click(id) => match id {
                CLOSE_ID => Some(PinOut::Close),
                COPY_ID => Some(PinOut::CopyImage),
                OCR_ID => Some(PinOut::OcrText),
                ZOOM_ID => {
                    self.apply_zoom(1.0);
                    None
                }
                THRU_ID => {
                    self.set_click_through(!self.thru);
                    None
                }
                _ => None,
            },
        }
    }

    /// Publish after a draw — zoom/opacity changes repaint anyway, so the
    /// tree simply follows the pixels.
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
        let (lw, lh) = self.logical();
        let mut controls = vec![Control::text(
            IMAGE_ID,
            format!(
                "Pinned capture, {} by {} pixels{}",
                self.img.width(),
                self.img.height(),
                if self.thru { ", click-through" } else { "" }
            ),
            (0.0, 0.0, lw, (lh - TOOL_H - DOCK_PAD * 2.0).max(0.0)),
        )];
        let ids = [COPY_ID, OCR_ID, ZOOM_ID, THRU_ID, CLOSE_ID];
        for (i, label) in TOOLS.iter().enumerate() {
            let (name, desc) = match i {
                0 => ("Copy image", "Copy the pinned image to the clipboard"),
                1 => ("OCR to clipboard", "Extract text from the pinned image to the clipboard"),
                ZOOM => ("Reset zoom", "Reset zoom to actual size"),
                THRU if self.thru => ("Click-through on", "Disable click-through — the window intercepts clicks again"),
                THRU => ("Click-through off", "Enable click-through — clicks pass to windows below"),
                _ => (*label, "Close pinned capture"),
            };
            controls.push(Control::button(ids[i].0, name.to_string(), self.tool_rect(i)).described(desc));
        }
        popup_tree(&self.win, "Pinned capture", &controls)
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
        // pre-compute hit/paint geometry — `tool_rect` borrows self and
        // `buffer_mut` takes it mutably below
        let scale = self.win.scale_factor();
        let (lw, lh) = self.logical();
        let t = Txt {
            font: &self.font,
            scale,
        };
        let tool_rects: Vec<(f64, f64, f64, f64)> =
            (0..TOOLS.len()).map(|i| self.tool_rect(i)).collect();
        let Ok(mut buf) = self.surf.buffer_mut() else {
            return;
        };
        // image blit — the physical buffer maps back to logical px coords
        let z = self.zoom * scale;
        for y in 0..sh {
            let sy = ((y as f64 / z) as usize).min(self.ph - 1);
            for x in 0..sw {
                let sx = ((x as f64 / z) as usize).min(self.pw - 1);
                buf[y * sw + x] = self.px[sy * self.pw + sx];
            }
        }
        let mut cv = Canvas::new(&mut buf, sw, sh, scale);
        // a frame in the accent colour, so the pin stands apart from whatever
        // is behind it
        for py in 0..sh as i32 {
            for px in 0..sw as i32 {
                let lx = px as f64 / scale;
                let ly = py as f64 / scale;
                if lx < FRAME || ly < FRAME || lx >= lw - FRAME || ly >= lh - FRAME {
                    cv.blend(px, py, qs_theme::accent(), 1.0);
                }
            }
        }
        // zoom/opacity readout top-left, only for what the bar can't show
        if self.opacity < 0.999 {
            let info = format!("opacity {}%", (self.opacity * 100.0).round() as u32);
            t.draw(&mut cv, 10.0, 18.0, 11.0, &info, qs_theme::pal().fg);
        }
        // click-through takes no pointer events, so the dimmed bar stays up
        // to show the state
        if self.inside || self.thru {
            paint_bar(&mut cv, &t, &tool_rects, self.hover_tool, self.zoom, self.thru, lw);
        }
        let _ = buf.present();
        self.update_accessibility();
    }
}

fn paint_bar(
    cv: &mut Canvas,
    t: &Txt,
    rects: &[(f64, f64, f64, f64)],
    hover: Option<usize>,
    zoom: f64,
    thru: bool,
    width: f64,
) {
    let p = qs_theme::pal();
    let (x0, y, _, h) = rects[0];
    let (last_x, _, last_w, _) = rects[CLOSE];
    paint_dock(cv, x0 - DOCK_PAD, y - DOCK_PAD, last_x + last_w - x0 + 2.0 * DOCK_PAD, h + 2.0 * DOCK_PAD);
    let alpha = if thru { 0.45 } else { 1.0 };
    for (i, &r) in rects.iter().enumerate() {
        let (bx, by, bw, bh) = r;
        let (cx, cy) = (bx + bw / 2.0, by + bh / 2.0);
        let lit = i == THRU && thru;
        if lit || (hover == Some(i) && !thru) {
            let bg = if i == CLOSE { qs_theme::danger_deep() } else { p.control_hot };
            fill_rrect(cv, r, 8.0, bg);
        }
        match i {
            0 => paint_glyph(cv, Item::Act(Action::Copy), cx, cy, p.fg, alpha),
            1 => paint_glyph(cv, Item::Act(Action::Ocr), cx, cy, p.fg, alpha),
            ZOOM => {
                let label = format!("{}%", (zoom * 100.0).round() as u32);
                t.draw(cv, cx - t.width(11.0, &label) / 2.0, cy + 4.0, 11.0, &label, p.fg);
            }
            THRU => paint_glyph(cv, Item::Tool(Tool::Select), cx, cy, p.fg, 1.0),
            _ if hover == Some(CLOSE) && !thru => paint_cross(cv, cx, cy, p.on_accent, alpha),
            _ => paint_cross(cv, cx, cy, p.fg, alpha),
        }
    }
    // divider before Close
    let dx = last_x - SPLIT / 2.0 - TOOL_GAP / 2.0;
    fill_rrect(cv, (dx, y + 5.0, 1.0, h - 10.0), 0.0, p.popover_border);
    // the hovered button's name, above the bar
    if let Some(i) = hover.filter(|_| !thru) {
        let (bx, _, bw, _) = rects[i];
        let label = TOOLS[i];
        let tw = t.width(11.0, label) + 16.0;
        let lw = width;
        let tx = (bx + bw / 2.0 - tw / 2.0).clamp(2.0, (lw - tw - 2.0).max(2.0));
        let ty = y - DOCK_PAD - 26.0;
        paint_dock(cv, tx, ty, tw, 22.0);
        t.draw(cv, tx + 8.0, ty + 15.0, 11.0, label, p.fg);
    }
}

fn fill_rrect(cv: &mut Canvas, (x, y, w, h): (f64, f64, f64, f64), rad: f64, rgb: u32) {
    let s = cv.scale;
    for py in (y * s).floor() as i32..((y + h) * s).ceil() as i32 {
        for px in (x * s).floor() as i32..((x + w) * s).ceil() as i32 {
            let (lx, ly) = ((px as f64 + 0.5) / s, (py as f64 + 0.5) / s);
            let d = rrect_sdf(lx, ly, x + w / 2.0, y + h / 2.0, w / 2.0, h / 2.0, rad);
            cv.blend(px, py, rgb, fill_cov(d, s));
        }
    }
}

fn paint_cross(cv: &mut Canvas, cx: f64, cy: f64, rgb: u32, alpha: f64) {
    let s = cv.scale;
    for py in ((cy - 7.0) * s) as i32..((cy + 7.0) * s).ceil() as i32 {
        for px in ((cx - 7.0) * s) as i32..((cx + 7.0) * s).ceil() as i32 {
            let (lx, ly) = ((px as f64 + 0.5) / s - cx, (py as f64 + 0.5) / s - cy);
            let d = seg_sdf(lx, ly, -4.5, -4.5, 4.5, 4.5).min(seg_sdf(lx, ly, -4.5, 4.5, 4.5, -4.5));
            cv.blend(px, py, rgb, stroke_cov(d, 1.6, s) * alpha);
        }
    }
}

/// Window opacity via `NSWindow.setAlphaValue` — softbuffer windows are
/// opaque to the compositor, so pixel alpha can't do it. Non-macOS
/// keeps the value for future backends (Wayland has no global API).
fn set_window_alpha(win: &Window, a: f64) {
    #[cfg(target_os = "macos")]
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(h) = win.window_handle() else { return };
        let RawWindowHandle::AppKit(h) = h.as_raw() else { return };
        let view: &objc2_app_kit::NSView =
            unsafe { &*(h.ns_view.as_ptr() as *const objc2_app_kit::NSView) };
        if let Some(w) = view.window() {
            w.setAlphaValue(a);
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (win, a);
}

/// Nearest-neighbour downscale to display size, ARGB without alpha.
fn scale_argb(img: &RgbaImage, w: usize, h: usize) -> Vec<u32> {
    let (iw, ih) = (img.width() as usize, img.height() as usize);
    let mut out = vec![0u32; w * h];
    for y in 0..h {
        for x in 0..w {
            let p = img.get_pixel((x * iw / w) as u32, (y * ih / h) as u32);
            out[y * w + x] = ((p[0] as u32) << 16) | ((p[1] as u32) << 8) | p[2] as u32;
        }
    }
    out
}


/// Dev harness: `quickshort --pin` floats a generated test image so the
/// toolbar layout and the accessibility tree can be inspected live.
/// Float `img` as an always-on-top pin; `None` shows a synthetic demo image.
pub fn standalone(img: Option<RgbaImage>) -> Result<()> {
    use winit::application::ApplicationHandler;
    use winit::event_loop::EventLoop;

    enum Ev {
        AccessKit(accesskit_winit::Event),
    }
    impl From<accesskit_winit::Event> for Ev {
        fn from(ev: accesskit_winit::Event) -> Self {
            Ev::AccessKit(ev)
        }
    }
    struct Run {
        pin: Option<Pin>,
        img: RgbaImage,
        proxy: winit::event_loop::EventLoopProxy<Ev>,
    }
    impl ApplicationHandler<Ev> for Run {
        fn resumed(&mut self, el: &ActiveEventLoop) {
            match Pin::open(el, &self.img, self.proxy.clone()) {
                Ok(p) => self.pin = Some(p),
                Err(e) => {
                    log::warn!("pin: {e:#}");
                    el.exit();
                }
            }
        }
        fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, ev: WindowEvent) {
            if let Some(p) = &mut self.pin {
                if p.win_id() == id && matches!(p.window_event(ev), Some(PinOut::Close)) {
                    self.pin = None;
                    el.exit();
                }
            }
        }
        fn user_event(&mut self, el: &ActiveEventLoop, ev: Ev) {
            let Ev::AccessKit(ev) = ev;
            if self.pin.as_ref().is_some_and(|p| p.win_id() == ev.window_id) {
                let out = self.pin.as_mut().unwrap().accesskit_event(ev.window_event);
                if matches!(out, Some(PinOut::Close)) {
                    self.pin = None;
                    el.exit();
                }
            }
        }
    }
    let el = EventLoop::<Ev>::with_user_event().build()?;
    let img = img.unwrap_or_else(|| {
        RgbaImage::from_fn(800, 500, |x, y| {
            image::Rgba([(x % 255) as u8, (y % 255) as u8, 160, 255])
        })
    });
    let mut run = Run {
        pin: None,
        img,
        proxy: el.create_proxy(),
    };
    el.run_app(&mut run)?;
    Ok(())
}

const IMAGE_ID: u64 = 2;
const CLOSE_ID: accesskit::NodeId = accesskit::NodeId(3);
const COPY_ID: accesskit::NodeId = accesskit::NodeId(4);
const OCR_ID: accesskit::NodeId = accesskit::NodeId(5);
const ZOOM_ID: accesskit::NodeId = accesskit::NodeId(6);
const THRU_ID: accesskit::NodeId = accesskit::NodeId(7);

#[cfg(test)]
mod bar_tests {
    use super::*;

    #[test]
    fn buttons_stay_inside_the_window_and_apart() {
        for lw in [60.0, 120.0, 560.0] {
            let mut right = 0.0;
            for i in 0..TOOLS.len() {
                let (x, _, w, _) = slot(i, lw, 300.0);
                assert!(x >= right && x + w <= lw, "button {i} at width {lw}");
                right = x + w;
            }
        }
    }
}
