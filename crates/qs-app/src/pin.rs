//! Pin-to-screen: an always-on-top floating window showing a capture for
//! reference while the user works. Undecorated; drag anywhere to move.
//!
//! #159 upgrades: a bottom pill bar — Copy (image to clipboard), OCR
//! (extract the pinned text to clipboard), 1:1 (zoom reset), Ghost
//! (click-through). Scroll zooms, Alt/Option+scroll fades the window
//! (20%..100%, macOS). Click-through swallows the bar too — the tray
//! "Pinned windows click-through" item is the external unlock.

use crate::ui::{close_button, pill};
use crate::widgets::Txt;
use anyhow::{Context, Result};
use image::RgbaImage;
use qs_overlay::sdf::Canvas;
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
const CLOSE: f64 = 9.0; // × circle radius
const CLOSE_PAD: f64 = 4.0;
/// Zoom bounds for the scroll wheel; 1.0 = pixel-fit at open.
const ZOOM_MIN: f64 = 0.25;
const ZOOM_MAX: f64 = 4.0;
/// Opacity bounds for Alt+scroll — never fully invisible.
const OPACITY_MIN: f64 = 0.2;

/// Toolbar pills, left→right; hovered index is `Option<usize>`.
const TOOLS: &[&str] = &["Copy", "OCR", "1:1", "Thru"];
const TOOL_H: f64 = 22.0;
const TOOL_PAD: f64 = 10.0;
const TOOL_GAP: f64 = 6.0;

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
    hover_close: bool,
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
            hover_close: false,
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

    /// Where the toolbar pill row sits (logical coords).
    fn tool_rect(&self, i: usize, t: &Txt) -> (f64, f64, f64, f64) {
        let (lw, lh) = self.logical();
        let widths: Vec<f64> = TOOLS
            .iter()
            .map(|l| t.width(11.0, l) + TOOL_PAD * 2.0)
            .collect();
        let total: f64 = widths.iter().sum::<f64>() + TOOL_GAP * (TOOLS.len() - 1) as f64;
        let mut x = (lw - total) / 2.0;
        for w in &widths[..i] {
            x += w + TOOL_GAP;
        }
        (x, lh - TOOL_H - 8.0, widths[i], TOOL_H)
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
                let hot = is_close(x, y, self.logical().0);
                let t = Txt {
                    font: &self.font,
                    scale: sf,
                };
                let ti = (0..TOOLS.len()).find(|&i| {
                    let (bx, by, bw, bh) = self.tool_rect(i, &t);
                    x >= bx && x <= bx + bw && y >= by && y <= by + bh
                });
                if hot != self.hover_close || ti != self.hover_tool {
                    self.hover_close = hot;
                    self.hover_tool = ti;
                    self.win.request_redraw();
                }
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
                if self.hover_close {
                    return Some(PinOut::Close);
                }
                if let Some(i) = self.hover_tool {
                    return match i {
                        0 => Some(PinOut::CopyImage),
                        1 => Some(PinOut::OcrText),
                        2 => {
                            self.apply_zoom(1.0);
                            None
                        }
                        3 => {
                            self.set_click_through(!self.thru);
                            None
                        }
                        _ => None,
                    };
                }
                // anywhere but the × and the bar: drag the window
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
        let sf = self.win.scale_factor();
        let t = Txt {
            font: &self.font,
            scale: sf,
        };
        let mut controls = vec![
            Control::text(
                IMAGE_ID,
                format!(
                    "Pinned capture, {} by {} pixels{}",
                    self.img.width(),
                    self.img.height(),
                    if self.thru { ", click-through" } else { "" }
                ),
                (0.0, 0.0, lw, lh - TOOL_H - 8.0),
            ),
            Control::button(CLOSE_ID.0, "Close pinned capture", (lw - 22.0, 4.0, 18.0, 18.0)),
        ];
        for (i, label) in TOOLS.iter().enumerate() {
            let id = [COPY_ID, OCR_ID, ZOOM_ID, THRU_ID][i];
            let desc = match i {
                0 => "Copy the pinned image to the clipboard",
                1 => "Extract text from the pinned image to the clipboard",
                2 => "Reset zoom to actual size",
                _ => {
                    if self.thru {
                        "Disable click-through — the window intercepts clicks again"
                    } else {
                        "Enable click-through — clicks pass to windows below"
                    }
                }
            };
            let name = if i == 1 {
                "OCR to clipboard".to_string()
            } else if i == 2 {
                "Reset zoom".to_string()
            } else if i == 3 {
                if self.thru { "Click-through on" } else { "Click-through off" }.to_string()
            } else {
                label.to_string()
            };
            controls.push(Control::button(id.0, name, self.tool_rect(i, &t)).described(desc));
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
            (0..TOOLS.len()).map(|i| self.tool_rect(i, &t)).collect();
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
        // thin border ring
        for py in 0..sh as i32 {
            for px in 0..sw as i32 {
                let lx = px as f64 / scale;
                let ly = py as f64 / scale;
                if lx < 0.6 || ly < 0.6 || lx >= lw - 0.6 || ly >= lh - 0.6 {
                    cv.blend(px, py, qs_theme::pal().popover_border, 0.9);
                }
            }
        }
        // toolbar pills — dimmed while click-through is on so the state
        // is readable even though nothing is clickable
        let bar_a = if self.thru { 0.45 } else { 0.95 };
        for (i, label) in TOOLS.iter().enumerate() {
            let (bx, by, bw, bh) = tool_rects[i];
            let hot = self.hover_tool == Some(i) && !self.thru;
            let bg = if (i == 3 && self.thru) || hot {
                // hot hover, or "Thru" lit while click-through is engaged
                qs_theme::pal().control_hot
            } else {
                qs_theme::pal().control
            };
            pill(
                &mut cv,
                (bx, by, bw, bh),
                bh / 2.0,
                bg,
                qs_theme::pal().popover_border,
                bar_a,
            );
            t.draw(
                &mut cv,
                bx + TOOL_PAD,
                by + bh - 7.0,
                11.0,
                label,
                qs_theme::pal().fg,
            );
        }
        // zoom % + opacity hint top-left while not 1:1
        if (self.zoom - 1.0).abs() > 0.001 || self.opacity < 0.999 {
            let mut info = format!("{}%", (self.zoom * 100.0).round() as u32);
            if self.opacity < 0.999 {
                info.push_str(&format!("  ·  {}%", (self.opacity * 100.0).round() as u32));
            }
            t.draw(&mut cv, 10.0, lh - 18.0, 11.0, &info, qs_theme::pal().fg);
        }
        // close ×, dim circle + white cross (hot = red tint)
        let (cx, cy) = (lw - CLOSE - CLOSE_PAD, CLOSE + CLOSE_PAD);
        let bg = if self.hover_close && !self.thru {
            qs_theme::danger_deep()
        } else {
            qs_theme::pal().control
        };
        close_button(&mut cv, cx, cy, CLOSE, bg, 0.85, 1.4);
        let _ = buf.present();
        self.update_accessibility();
    }
}

fn is_close(x: f64, y: f64, w: f64) -> bool {
    let (cx, cy) = (w - CLOSE - CLOSE_PAD, CLOSE + CLOSE_PAD);
    (x - cx).powi(2) + (y - cy).powi(2) <= (CLOSE + 2.0) * (CLOSE + 2.0)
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
