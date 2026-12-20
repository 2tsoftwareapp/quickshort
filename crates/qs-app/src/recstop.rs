//! Recording control bar: an always-on-top pill that counts down before
//! the capture starts, then shows "● REC 0:07" with Cancel, Restart,
//! Pause/Resume and Stop pills. On Wayland the global hotkey can't fire,
//! so the bar IS the control mechanism — it's also the visible proof
//! that a recording is running.

use anyhow::{Context, Result};
use fontdue::Font;
use qs_overlay::sdf::Canvas;
use softbuffer::{Context as SbContext, Surface};
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::window::{Window, WindowId, WindowLevel};

use crate::meter::Meter;
use crate::settings::system_font;
use crate::ui::{card_chrome, disc, pill};
use crate::widgets::Txt;

const W: f64 = 376.0;
const H: f64 = 46.0;
/// 3-2-1 before the capture starts — the "get ready" beat from #124.
const COUNTDOWN_S: u64 = 3;
const CANCEL: (f64, f64, f64, f64) = (8.0, 10.0, 52.0, 26.0);
const RESTART: (f64, f64, f64, f64) = (64.0, 10.0, 58.0, 26.0);
const PAUSE: (f64, f64, f64, f64) = (126.0, 10.0, 54.0, 26.0);
const DOT_X: f64 = 194.0;
const LABEL_X: f64 = 206.0;
const STOP: (f64, f64, f64, f64) = (316.0, 10.0, 52.0, 26.0);
/// Audio level bar between the clock and Stop — 10×22 px track.
const METER: (f64, f64, f64, f64) = (294.0, 12.0, 10.0, 22.0);

/// What a click on the bar asked for — the host maps it onto the
/// recording control flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecAction {
    None,
    Stop,
    PauseToggle,
    Restart,
    Cancel,
}

/// `pump()` result: when to wake next, and whether the countdown just
/// finished (the host spawns the capture worker then, not before).
pub struct Pump {
    pub wake: Instant,
    pub start: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Countdown { until: Instant },
    Recording,
    Paused,
}

pub struct RecStop {
    win: Rc<Window>,
    surf: Surface<Rc<Window>, Rc<Window>>,
    font: Font,
    t0: Instant,
    phase: Phase,
    /// 1=Cancel 2=Restart 3=Pause 4=Stop
    hover: u8,
    /// live audio level taps (#123); dropped (ffmpeg killed) with the bar
    meter: Meter,
    a11y: Option<accesskit_winit::Adapter>,
    a11y_active: bool,
    /// AccessKit must attach before the first show — visible on first pump
    show_after_init: bool,
}

impl RecStop {
    /// Docked at `pos` (a `config::POPUP_POS` key) on the primary monitor,
    /// starting in the countdown phase — `pump()` reports `start` when it
    /// reaches zero.
    pub fn open<T: From<accesskit_winit::Event> + Send + 'static>(
        el: &ActiveEventLoop,
        pos: &str,
        meter: Meter,
        proxy: EventLoopProxy<T>,
    ) -> Result<Self> {
        let attrs = Window::default_attributes()
            .with_decorations(false)
            .with_transparent(crate::widgets::popup_transparent())
            .with_resizable(false)
            .with_window_level(WindowLevel::AlwaysOnTop)
            .with_inner_size(LogicalSize::new(W, H))
            .with_title("Screen recording")
            // AccessKit must attach before the window is first shown.
            .with_visible(false);
        let win = Rc::new(el.create_window(attrs).context("rec window")?);
        let a11y = accesskit_winit::Adapter::with_event_loop_proxy(el, &win, proxy);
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
            phase: Phase::Countdown {
                until: Instant::now() + Duration::from_secs(COUNTDOWN_S),
            },
            hover: 0,
            meter,
            a11y: Some(a11y),
            a11y_active: false,
            show_after_init: true,
        })
    }

    pub fn win_id(&self) -> WindowId {
        self.win.id()
    }

    /// Back into the countdown (Restart) — the clock and pulse restart.
    pub fn back_to_countdown(&mut self) {
        self.phase = Phase::Countdown {
            until: Instant::now() + Duration::from_secs(COUNTDOWN_S),
        };
        self.t0 = Instant::now();
        self.win.request_redraw();
    }

    /// Pause/Resume toggling — the dot goes amber and the pill relabels.
    pub fn set_paused(&mut self, paused: bool) {
        self.phase = if paused { Phase::Paused } else { Phase::Recording };
        self.win.request_redraw();
    }

    /// Host's `about_to_wait` hook — the timer redraws twice a second,
    /// the countdown ticks at ~4Hz so the numbers feel live.
    pub fn pump(&mut self) -> Pump {
        if self.show_after_init {
            self.show_after_init = false;
            self.win.set_visible(true);
        }
        let mut start = false;
        if let Phase::Countdown { until } = self.phase {
            if Instant::now() >= until {
                self.phase = Phase::Recording;
                self.t0 = Instant::now();
                start = true;
            }
        }
        self.win.request_redraw();
        let every = if matches!(self.phase, Phase::Countdown { .. }) { 250 } else { 500 };
        Pump {
            wake: Instant::now() + Duration::from_millis(every),
            start,
        }
    }

    /// What the click asked for; `None` = nothing actionable.
    pub fn window_event(&mut self, ev: WindowEvent) -> RecAction {
        if let Some(a11y) = &mut self.a11y {
            a11y.process_event(&self.win, &ev);
        }
        match ev {
            WindowEvent::CloseRequested => RecAction::Stop,
            WindowEvent::RedrawRequested => {
                self.draw();
                RecAction::None
            }
            WindowEvent::CursorMoved { position, .. } => {
                let sf = self.win.scale_factor();
                let (x, y) = (position.x / sf, position.y / sf);
                let hot = if matches!(self.phase, Phase::Countdown { .. }) {
                    u8::from(in_rect(CANCEL, x, y))
                } else {
                    for (i, r) in [CANCEL, RESTART, PAUSE, STOP].iter().enumerate() {
                        if in_rect(*r, x, y) {
                            let h = (i + 1) as u8;
                            if h != self.hover {
                                self.hover = h;
                                self.win.request_redraw();
                            }
                            return RecAction::None;
                        }
                    }
                    0
                };
                if hot != self.hover {
                    self.hover = hot;
                    self.win.request_redraw();
                }
                RecAction::None
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => match self.hover {
                1 => RecAction::Cancel,
                2 => RecAction::Restart,
                3 => RecAction::PauseToggle,
                4 => RecAction::Stop,
                _ => RecAction::None,
            },
            _ => RecAction::None,
        }
    }

    /// VoiceOver/AT actions — node ids map back onto the same outcomes
    /// as the mouse hit-test. Returns the action the host should apply.
    pub fn accesskit_event(&mut self, ev: accesskit_winit::WindowEvent) -> RecAction {
        use crate::a11y::{classify, A11yInput};
        match classify(ev) {
            A11yInput::Activated => {
                self.a11y_active = true;
                self.win.request_redraw();
                RecAction::None
            }
            A11yInput::Deactivated => {
                self.a11y_active = false;
                RecAction::None
            }
            A11yInput::Click(id) => match id {
                CANCEL_ID => RecAction::Cancel,
                RESTART_ID => RecAction::Restart,
                PAUSE_ID => RecAction::PauseToggle,
                STOP_ID => RecAction::Stop,
                _ => RecAction::None,
            },
            // focus-only navigation must never fire — a VoiceOver user
            // landing on Stop is browsing, not confirming
            A11yInput::Focus | A11yInput::Ignore => RecAction::None,
        }
    }

    /// Publish the control tree after a draw — same rhythm as settings.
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
        let countdown = matches!(self.phase, Phase::Countdown { .. });
        let paused = self.phase == Phase::Paused;
        let status = if countdown {
            "Recording is about to start"
        } else if paused {
            "Recording paused"
        } else {
            "Recording in progress"
        };
        let mut controls = vec![
            Control::text(2, status, (LABEL_X - 12.0, 10.0, 90.0, 26.0))
                .described("Screen recording control bar"),
            Control::button(CANCEL_ID.0, "Cancel recording", CANCEL)
                .described("Discard this recording"),
        ];
        if !countdown {
            controls.push(
                Control::button(RESTART_ID.0, "Restart recording", RESTART)
                    .described("Discard this take and count down again"),
            );
            controls.push(Control::button(
                PAUSE_ID.0,
                if paused { "Resume recording" } else { "Pause recording" },
                PAUSE,
            ));
            controls.push(
                Control::button(STOP_ID.0, "Stop recording", STOP)
                    .described("Finish and save the recording"),
            );
        }
        popup_tree(&self.win, "Screen recording controls", &controls)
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
        let mut cv = Canvas::new(&mut buf, sw, sh, scale);

        card_chrome(
            &mut cv,
            W,
            H,
            crate::widgets::popup_radius(H / 2.0),
            qs_theme::pal().popover,
            qs_theme::pal().popover_border,
            qs_theme::pal().fringe,
        );

        let t = Txt {
            font: &self.font,
            scale,
        };

        if let Phase::Countdown { until } = self.phase {
            let left = until.saturating_duration_since(Instant::now()).as_secs() + 1;
            let label = format!("Recording in {left}");
            // countdown digit is live — tabular so the centered label
            // doesn't wander sideways as it counts down
            let tw = t.width_tnum(12.0, &label);
            t.draw_tnum(
                &mut cv,
                (W - tw) / 2.0,
                H / 2.0 + 4.5,
                12.0,
                &label,
                qs_theme::pal().fg,
            );
            // Cancel is the only live button before the capture starts
            Self::button(&mut cv, &t, CANCEL, "Cancel", 1, self.hover, false);
            let _ = buf.present();
            self.update_accessibility();
            return;
        }

        let paused = self.phase == Phase::Paused;
        // pulsing record dot — amber while paused
        let pulse = if paused {
            1.0
        } else {
            0.55 + 0.45 * (self.t0.elapsed().as_secs_f64() * 3.0).sin().abs()
        };
        let dot = if paused {
            qs_theme::pal().warning
        } else {
            qs_theme::pal().danger
        };
        disc(&mut cv, DOT_X, H / 2.0, 5.0, dot, pulse);

        // elapsed wall time — wallclock pts stamps keep the mp4 duration
        // honest across a pause, so the clock honestly keeps counting
        let secs = self.t0.elapsed().as_secs();
        let label = if paused {
            format!("PAUSED {}:{:02}", secs / 60, secs % 60)
        } else {
            format!("REC {}:{:02}", secs / 60, secs % 60)
        };
        // tabular digits — the clock must not shift width every second
        t.draw_tnum(&mut cv, LABEL_X, H / 2.0 + 4.5, 12.0, &label, qs_theme::pal().fg);

        // level meter (#123): quiet bar that fills bottom-up; a frozen
        // empty bar while audio is on tells the user the source is dead
        let lv = self.meter.value();
        let track = qs_theme::pal().control;
        pill(&mut cv, METER, METER.3 / 2.0, track, track, 1.0);
        if lv > 0.01 {
            let fh = (METER.3 * lv as f64).max(3.0);
            let fr = (METER.0, METER.1 + METER.3 - fh, METER.2, fh);
            let fg = qs_theme::accent();
            pill(&mut cv, fr, (METER.2 / 2.0).min(fh / 2.0), fg, fg, 1.0);
        }

        let hover = self.hover;
        Self::button(&mut cv, &t, CANCEL, "Cancel", 1, hover, false);
        Self::button(&mut cv, &t, RESTART, "Restart", 2, hover, false);
        Self::button(
            &mut cv,
            &t,
            PAUSE,
            if paused { "Resume" } else { "Pause" },
            3,
            hover,
            false,
        );
        Self::button(&mut cv, &t, STOP, "Stop", 4, hover, true);
        let _ = buf.present();
        self.update_accessibility();
    }

    fn button(
        cv: &mut Canvas,
        t: &Txt,
        r: (f64, f64, f64, f64),
        label: &str,
        idx: u8,
        hover: u8,
        primary: bool,
    ) {
        let hot = hover == idx;
        let fill = if primary && hot {
            qs_theme::danger_deep()
        } else {
            qs_theme::pal().control
        };
        pill(
            cv,
            r,
            7.0,
            fill,
            qs_theme::pal().popover_border,
            1.0,
        );
        let tw = t.width(11.0, label);
        t.draw(
            cv,
            r.0 + (r.2 - tw) / 2.0,
            r.1 + 17.5,
            11.0,
            label,
            qs_theme::pal().fg,
        );
    }
}

fn in_rect(r: (f64, f64, f64, f64), x: f64, y: f64) -> bool {
    x >= r.0 && x <= r.0 + r.2 && y >= r.1 && y <= r.1 + r.3
}


/// Dev harness: `quickshort --recstop` shows the bar mid-recording so the
/// layout and the accessibility tree can be inspected without a capture.
pub fn standalone() -> Result<()> {
    use winit::application::ApplicationHandler;
    use winit::event_loop::{ControlFlow, EventLoop};

    enum Ev {
        AccessKit(accesskit_winit::Event),
    }
    impl From<accesskit_winit::Event> for Ev {
        fn from(ev: accesskit_winit::Event) -> Self {
            Ev::AccessKit(ev)
        }
    }
    struct Run {
        r: Option<RecStop>,
        proxy: winit::event_loop::EventLoopProxy<Ev>,
    }
    impl ApplicationHandler<Ev> for Run {
        fn resumed(&mut self, el: &ActiveEventLoop) {
            let cfg = crate::config::Config::load();
            let meter = crate::meter::Meter::start_for(&crate::record::RecOpts::default());
            match RecStop::open(el, &cfg.popup_pos, meter, self.proxy.clone()) {
                Ok(mut r) => {
                    // skip the countdown — the harness inspects the live bar
                    r.back_to_countdown();
                    r.set_paused(false);
                    self.r = Some(r);
                }
                Err(e) => {
                    log::warn!("recstop: {e:#}");
                    el.exit();
                }
            }
        }
        fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, ev: WindowEvent) {
            if let Some(r) = &mut self.r {
                if r.win_id() == id {
                    match r.window_event(ev) {
                        RecAction::Stop | RecAction::Cancel => {
                            self.r = None;
                            el.exit();
                        }
                        RecAction::PauseToggle => {}
                        RecAction::Restart => {}
                        RecAction::None => {}
                    }
                }
            }
        }
        fn user_event(&mut self, _el: &ActiveEventLoop, ev: Ev) {
            let Ev::AccessKit(ev) = ev;
            if self.r.as_ref().is_some_and(|r| r.win_id() == ev.window_id) {
                let act = self.r.as_mut().unwrap().accesskit_event(ev.window_event);
                if matches!(act, RecAction::Stop | RecAction::Cancel) {
                    std::process::exit(0);
                }
            }
        }
        fn about_to_wait(&mut self, el: &ActiveEventLoop) {
            match self.r.as_mut() {
                Some(r) => {
                    let out = r.pump();
                    el.set_control_flow(ControlFlow::WaitUntil(out.wake));
                }
                None => el.exit(),
            }
        }
    }
    let el = EventLoop::<Ev>::with_user_event().build()?;
    let mut run = Run {
        r: None,
        proxy: el.create_proxy(),
    };
    el.run_app(&mut run)?;
    Ok(())
}

const CANCEL_ID: accesskit::NodeId = accesskit::NodeId(3);
const RESTART_ID: accesskit::NodeId = accesskit::NodeId(4);
const PAUSE_ID: accesskit::NodeId = accesskit::NodeId(5);
const STOP_ID: accesskit::NodeId = accesskit::NodeId(6);
