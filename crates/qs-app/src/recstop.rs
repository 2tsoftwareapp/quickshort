//! Recording indicator: a tiny always-on-top card showing "● REC 0:07"
//! and a Stop pill. On Wayland the global hotkey can't fire, so the
//! click IS the stop mechanism — it's also the visible proof that a
//! recording is running.

use anyhow::{Context, Result};
use fontdue::Font;
use qs_overlay::sdf::Canvas;
use softbuffer::{Context as SbContext, Surface};
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowId, WindowLevel};

use crate::settings::system_font;
use crate::ui::{card_chrome, disc, pill};
use crate::widgets::Txt;

const W: f64 = 172.0;
const H: f64 = 46.0;
const STOP: (f64, f64, f64, f64) = (108.0, 10.0, 52.0, 26.0);

pub struct RecStop {
    win: Rc<Window>,
    surf: Surface<Rc<Window>, Rc<Window>>,
    font: Font,
    t0: Instant,
    hover_stop: bool,
}

impl RecStop {
    /// Docked at `pos` (a `config::POPUP_POS` key) on the primary monitor —
    /// visible but out of the way.
    pub fn open(el: &ActiveEventLoop, pos: &str) -> Result<Self> {
        let attrs = Window::default_attributes()
            .with_decorations(false)
            .with_transparent(crate::widgets::popup_transparent())
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(LogicalSize::new(W, H));
        let win = Rc::new(el.create_window(attrs).context("rec window")?);
        crate::widgets::round_window(&win, crate::widgets::popup_radius(H / 2.0));
        crate::widgets::place_popup(&win, el, pos, W, H);
        let surf = SbContext::new(win.clone())
            .and_then(|c| Surface::new(&c, win.clone()))
            .map_err(|e| anyhow::anyhow!("rec surface: {e}"))?;
        Ok(Self {
            win,
            surf,
            font: system_font()?,
            t0: Instant::now(),
            hover_stop: false,
        })
    }

    pub fn win_id(&self) -> WindowId {
        self.win.id()
    }

    /// Host's `about_to_wait` hook — the timer redraws twice a second.
    pub fn pump(&mut self) -> Instant {
        self.win.request_redraw();
        Instant::now() + Duration::from_millis(500)
    }

    /// `true` when the user clicked Stop (host flips the stop flag).
    pub fn window_event(&mut self, ev: WindowEvent) -> bool {
        match ev {
            WindowEvent::CloseRequested => true,
            WindowEvent::RedrawRequested => {
                self.draw();
                false
            }
            WindowEvent::CursorMoved { position, .. } => {
                let sf = self.win.scale_factor();
                let (x, y) = (position.x / sf, position.y / sf);
                let (bx, by, bw, bh) = STOP;
                let hot = x >= bx && x <= bx + bw && y >= by && y <= by + bh;
                if hot != self.hover_stop {
                    self.hover_stop = hot;
                    self.win.request_redraw();
                }
                false
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => self.hover_stop,
            _ => false,
        }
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
        let mut cv = Canvas {
            buf: &mut buf,
            w: sw,
            h: sh,
            scale,
        };

        card_chrome(
            &mut cv,
            W,
            H,
            crate::widgets::popup_radius(H / 2.0),
            qs_theme::pal().popover,
            qs_theme::pal().popover_border,
            qs_theme::pal().fringe,
        );

        // pulsing record dot
        let pulse = 0.55 + 0.45 * (self.t0.elapsed().as_secs_f64() * 3.0).sin().abs();
        disc(&mut cv, 14.0, H / 2.0, 5.0, qs_theme::pal().danger, pulse);

        // elapsed time
        let secs = self.t0.elapsed().as_secs();
        let label = format!("REC {}:{:02}", secs / 60, secs % 60);
        let t = Txt {
            font: &self.font,
            scale,
        };
        t.draw(
            &mut cv,
            26.0,
            H / 2.0 + 4.5,
            12.0,
            &label,
            qs_theme::pal().fg,
        );

        // Stop pill
        let (bx, by, bw, _bh) = STOP;
        pill(
            &mut cv,
            STOP,
            7.0,
            if self.hover_stop {
                qs_theme::pal().danger
            } else {
                qs_theme::pal().control
            },
            qs_theme::pal().popover_border,
            1.0,
        );
        let tw = t.width(11.0, "Stop");
        t.draw(
            &mut cv,
            bx + (bw - tw) / 2.0,
            by + 17.5,
            11.0,
            "Stop",
            qs_theme::pal().fg,
        );

        let _ = buf.present();
    }
}
