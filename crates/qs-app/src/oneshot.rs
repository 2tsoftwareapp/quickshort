//! One-shot capture flow. winit allows exactly one event loop per
//! process, so the overlay, the recording stop card, the scroll toast
//! and the result card all live on this single loop — a slim `Host`
//! without tray/hotkeys. `quickshort --capture` runs this.

use anyhow::Result;
use image::RgbaImage;
use qs_core::{CapturedFrame, Rect};
use qs_overlay::{Action, Annotation, Overlay, OverlayEvent};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::WindowId;

use crate::actions::{self, Dispatch, Outcome, SaveTarget};
use crate::config::Config;
use crate::quick_access::{QaAction, QuickAccess};
use crate::recstop::RecStop;
use crate::toast::Toast;

enum Ev {
    Done(Result<Dispatch, String>),
    ScrollDone(Result<RgbaImage, String>),
    RecDone(
        Result<crate::record::RecOutcome, String>,
        crate::record::GifResult,
        u64,
    ),
    ShareDone(Result<crate::share::SharedLink, String>),
    /// Card-share pre-scan found sensitive data — the warning dialog runs
    /// on the loop; the image comes back so a confirmed share can use it.
    ShareGate(RgbaImage, Vec<crate::safe_share::Hit>),
    AccessKit(accesskit_winit::Event),
}

impl From<accesskit_winit::Event> for Ev {
    fn from(ev: accesskit_winit::Event) -> Self {
        Ev::AccessKit(ev)
    }
}

struct Run {
    proxy: EventLoopProxy<Ev>,
    save_dir: PathBuf,
    accent: u32,
    popup_pos: String,
    target: SaveTarget,
    copy_after_save: bool,
    record_gif: bool,
    rec_opts: crate::record::RecOpts,
    /// Settings → After capture = "Open in editor"
    after_editor: bool,
    ocr_lang: String,
    // capture-session inputs
    overlay: Option<Overlay>,
    frames: Option<Vec<CapturedFrame>>,
    bounds: Option<Rect>,
    prefs: qs_overlay::Prefs,
    /// held until the overlay closes so a second --capture can't stack
    lock: Option<std::fs::File>,
    // live windows
    card: Option<QuickAccess>,
    rec: Option<RecState>,
    toast: Option<Toast>,
    /// bumps each recording run so a stale worker's RecDone is ignored
    next_rec_gen: u64,
    /// dispatch/scroll/record workers still running
    workers: u8,
    sm: Arc<crate::share::ShareManager>,
}

/// The control bar + flags for the live recording, plus what its worker
/// was spawned with (Restart re-arms the countdown on the same `sel`).
struct RecState {
    ui: RecStop,
    ctl: crate::record::RecCtl,
    sel: qs_core::Rect,
    /// countdown finished, worker spawned
    started: bool,
    gen: u64,
}

impl Run {
    /// Recording-bar action from either input path — the control flags
    /// are what the worker watches.
    fn rec_action(&mut self, act: crate::recstop::RecAction) {
        let Some(r) = &mut self.rec else { return };
        match act {
            crate::recstop::RecAction::Stop => {
                r.ctl.stop.store(true, Ordering::Relaxed);
                self.rec = None;
            }
            crate::recstop::RecAction::Cancel => {
                r.ctl.cancel.store(true, Ordering::Relaxed);
                self.rec = None;
            }
            crate::recstop::RecAction::PauseToggle => {
                let paused = r.ctl.pause.fetch_xor(true, Ordering::Relaxed);
                r.ui.set_paused(!paused);
            }
            crate::recstop::RecAction::Restart => {
                r.ctl.cancel.store(true, Ordering::Relaxed);
                r.ctl = crate::record::RecCtl::new();
                r.started = false;
                r.ui.back_to_countdown();
                self.next_rec_gen += 1;
                r.gen = self.next_rec_gen;
            }
            crate::recstop::RecAction::None => {}
        }
    }

    /// VoiceOver/AT actions — same routing as the resident host: each
    /// surface maps node ids onto its native action type.
    fn on_accesskit(&mut self, el: &ActiveEventLoop, ev: accesskit_winit::Event) {
        let id = ev.window_id;
        if self.overlay.as_ref().is_some_and(|o| o.has_window(id)) {
            if let Some(out) = self
                .overlay
                .as_mut()
                .unwrap()
                .accesskit_event(id, ev.window_event)
            {
                self.overlay = None;
                self.on_overlay_done(el, out);
            }
            return;
        }
        let _ = el;
        if self.rec.as_ref().is_some_and(|r| r.ui.win_id() == id) {
            let act = self.rec.as_mut().unwrap().ui.accesskit_event(ev.window_event);
            self.rec_action(act);
            return;
        }
        if self.card.as_ref().is_some_and(|c| c.win_id() == id) {
            let act = self.card.as_mut().unwrap().accesskit_event(ev.window_event);
            if let Some(act) = act {
                self.on_card_action(act);
            }
            return;
        }
        if self.toast.as_ref().is_some_and(|t| t.win_id() == id) {
            self.toast.as_mut().unwrap().accesskit_event(ev.window_event);
        }
    }

    /// Overlay completion — shared by the pointer event path and
    /// AccessKit actions so both end up in the same dispatch.
    fn on_overlay_done(&mut self, el: &ActiveEventLoop, out: OverlayEvent) {
        self.lock = None; // selection done — a new --capture may start
        match out {
            OverlayEvent::Done(sel, action, annots) => {
                self.start_action(el, sel, action, annots)
            }
            OverlayEvent::Cancelled => self.frames = None,
            OverlayEvent::ColorPicked(hex) => {
                self.frames = None;
                // wait: this process exits soon and would take a
                // Linux clipboard selection with it
                let ok = actions::copy_text(&hex, true);
                let verb = if ok { "Copied" } else { "Could not copy" };
                self.notify(el, &format!("{verb} color {hex}"), ok);
            }
        }
    }

}

impl ApplicationHandler<Ev> for Run {
    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, ev: WindowEvent) {
        if let Some(ov) = &mut self.overlay {
            if let Some(out) = ov.window_event(id, ev) {
                self.overlay = None; // dropping destroys the overlay windows
                self.on_overlay_done(el, out);
            }
            return;
        }
        if let Some(c) = &mut self.card {
            if c.win_id() == id {
                if let Some(act) = c.window_event(ev) {
                    self.on_card_action(act);
                }
                return;
            }
        }
        if self.rec.as_ref().is_some_and(|r| r.ui.win_id() == id) {
            let act = self.rec.as_mut().unwrap().ui.window_event(ev);
            self.rec_action(act);
            return;
        }
        if let Some(t) = &mut self.toast {
            if t.win_id() == id && t.window_event(ev) {
                self.toast = None;
            }
        }
    }

    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.overlay.is_some() || self.frames.is_none() {
            return;
        }
        let res = match self.frames.as_ref().zip(self.bounds) {
            Some((f, b)) => Overlay::spawn(el, f, b, &self.prefs, self.proxy.clone()),
            None => return,
        };
        match res {
            Ok(ov) => self.overlay = Some(ov),
            Err(e) => {
                log::warn!("overlay failed: {e:#}");
                el.exit();
            }
        }
    }


    fn user_event(&mut self, el: &ActiveEventLoop, ev: Ev) {
        match ev {
            Ev::AccessKit(ev) => self.on_accesskit(el, ev),
            Ev::Done(res) => {
                self.workers -= 1;
                match res {
                    Ok(d) => self.on_done(el, d),
                    Err(e) => self.notify(el, &e, false),
                }
            }
            Ev::ScrollDone(res) => {
                self.workers -= 1;
                self.toast = None;
                match res {
                    Ok(img) => {
                        // saved before the card so a timeout can't lose it
                        let saved = match actions::save_to_dir(&img, &self.save_dir) {
                            Ok(p) => {
                                let prov =
                                    actions::provenance_now(qs_library::CaptureMode::Scrolling);
                                actions::record_saved(&self.save_dir, &p, prov);
                                Some(p)
                            }
                            Err(e) => {
                                #[cfg(target_os = "macos")]
                                {
                                    self.notify(el, &format!("Could not save scrolling capture: {e}"), false);
                                    return;
                                }
                                #[cfg(not(target_os = "macos"))]
                                {
                                    log::warn!("scroll save: {e:#}");
                                    None
                                }
                            }
                        };
                        #[cfg(target_os = "macos")]
                        let msg = "Scrolling capture saved";
                        #[cfg(not(target_os = "macos"))]
                        let msg = if cfg!(target_os = "linux") {
                            "Scrolling capture saved"
                        } else if saved.is_some() {
                            "Saved — pick an action"
                        } else {
                            "Captured — pick an action"
                        };
                        self.show_capture_feedback(el, img, msg, saved)
                    }
                    Err(e) => self.notify(el, &format!("Scroll failed: {e}"), false),
                }
            }
            Ev::RecDone(res, gif, gen) => {
                self.workers -= 1;
                let current = self.rec.as_ref().map(|r| r.gen);
                let stale = current.is_some() && Some(gen) != current;
                match res {
                    Ok(crate::record::RecOutcome::Done(img, path, _dur)) if !stale => {
                        self.rec = None;
                        let title = format!(
                            "Recording saved{}{}",
                            crate::record::gif_note(&gif),
                            crate::record::audio_note()
                        );
                        self.show_capture_feedback(el, img, &title, Some(path));
                        if let Some(c) = &mut self.card {
                            c.set_video();
                        }
                    }
                    Ok(crate::record::RecOutcome::Cancelled) => {
                        if Some(gen) == current {
                            self.rec = None;
                        }
                    }
                    Err(e) if !stale => {
                        self.rec = None;
                        self.notify(el, &format!("Recording failed: {e}"), false);
                    }
                    _ => {}
                }
            }
            Ev::ShareDone(res) => {
                let Some(c) = &mut self.card else { return };
                c.set_sharing(false);
                match res {
                    Ok(l) => {
                        crate::share::record(c.saved_path().unwrap_or_default(), &l);
                        if actions::copy_text(&l.url, true) {
                            c.notify(&format!("Link copied — {}", l.note()));
                        } else {
                            c.notify("Shared, but copying the link failed");
                        }
                    }
                    Err(e) => c.notify(&format!("Share failed: {e}")),
                }
            }
            Ev::ShareGate(img, hits) => {
                use crate::safe_share::Choice;
                match crate::safe_share::confirm(&hits) {
                    Choice::Cancel => {
                        if let Some(c) = &mut self.card {
                            c.set_sharing(false);
                            c.notify("Share cancelled");
                        }
                    }
                    choice => {
                        let (sm, px) = (self.sm.clone(), self.proxy.clone());
                        std::thread::spawn(move || {
                            let mut img = img;
                            if choice == Choice::Redact {
                                crate::safe_share::cover(&mut img, &hits);
                            }
                            let res = sm.share(&img).map_err(|e| e.to_string());
                            let _ = px.send_event(Ev::ShareDone(res));
                        });
                    }
                }
            }
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if let Some(ov) = &mut self.overlay {
            ov.about_to_wait();
        }
        let mut wake: Option<Instant> = None;
        if let Some(c) = &mut self.card {
            match c.pump() {
                Some(w) => wake = Some(w),
                None => self.card = None,
            }
        }
        if let Some(r) = &mut self.rec {
            let out = r.ui.pump();
            wake = Some(wake.map_or(out.wake, |x| x.min(out.wake)));
            // countdown just hit zero — start the capture now, not before
            if out.start && !r.started {
                r.started = true;
                let px = self.proxy.clone();
                let dir = self.save_dir.clone();
                let ctl = r.ctl.clone();
                let sel = r.sel;
                let gen = r.gen;
                let want_gif = self.record_gif;
                let opts = self.rec_opts;
                let missing = crate::record::missing_audio(
                    opts.mic && cfg!(not(target_os = "macos")),
                    opts.sysaudio,
                );
                if !missing.is_empty() {
                    let msg = format!("{} unavailable — recording video only", missing.join(" and "));
                    // a critical banner would stay up and be recorded
                    #[cfg(target_os = "linux")]
                    crate::linux_notify::send(&msg, true);
                    #[cfg(not(target_os = "linux"))]
                    eprintln!("{msg}");
                }
                self.workers += 1;
                std::thread::spawn(move || {
                    let res = crate::record::run(sel, &dir, ctl, opts).map_err(|e| e.to_string());
                    let gif = crate::record::gif_for(&res, want_gif);
                    let _ = px.send_event(Ev::RecDone(res, gif, gen));
                });
            }
        }
        if let Some(t) = &mut self.toast {
            match t.pump() {
                Some(w) => wake = Some(wake.map_or(w, |x| x.min(w))),
                None => self.toast = None,
            }
        }
        // the session is over once nothing is on screen and no worker
        // is still out — card countdown, esc-cancel and plain outcomes
        // (Shared/Ocr) all funnel through here
        if self.frames_consumed()
            && self.overlay.is_none()
            && self.card.is_none()
            && self.rec.is_none()
            && self.toast.is_none()
            && self.workers == 0
        {
            // the clipboard holder and notification threads end on their
            // own — poll until they have, the process owns their data
            #[cfg(target_os = "linux")]
            let lingering = actions::clipboard_held() || crate::linux_notify::in_flight();
            #[cfg(not(target_os = "linux"))]
            let lingering = actions::clipboard_held();
            if !lingering {
                el.exit();
                return;
            }
            let poll = Instant::now() + std::time::Duration::from_millis(200);
            wake = Some(wake.map_or(poll, |w| w.min(poll)));
        }
        el.set_control_flow(match wake {
            Some(w) => ControlFlow::WaitUntil(w),
            None => ControlFlow::Wait,
        });
    }
}

impl Run {
    /// `frames` is Some until the overlay consumed them into a dispatch
    /// worker — before that, the exit check must wait for `resumed`.
    fn frames_consumed(&self) -> bool {
        self.frames.is_none()
    }

    fn start_action(
        &mut self,
        el: &ActiveEventLoop,
        sel: Rect,
        action: Action,
        annots: Vec<Annotation>,
    ) {
        // frames are only needed by dispatch — drop them either way so
        // the exit check can fire and the memory is freed early
        let frames = self.frames.take();
        match action {
            Action::Scroll => {
                #[cfg(not(target_os = "linux"))]
                match Toast::open(el, crate::scroll::HINT, self.accent, &self.popup_pos, self.proxy.clone()) {
                    Ok(t) => self.toast = Some(t),
                    Err(e) => log::warn!("toast: {e:#}"),
                }
                #[cfg(target_os = "linux")]
                crate::linux_notify::send_quiet(crate::scroll::HINT);
                let px = self.proxy.clone();
                self.workers += 1;
                std::thread::spawn(move || {
                    let res = crate::scroll::run(sel, &Default::default()).map_err(|e| e.to_string());
                    let _ = px.send_event(Ev::ScrollDone(res));
                });
            }
            Action::Record => {
                // without the control bar there'd be no way to end the
                // recording — refuse to start instead of capturing forever
                let meter = crate::meter::Meter::start_for(&self.rec_opts);
                let r = match RecStop::open(el, &self.popup_pos, meter, self.proxy.clone()) {
                    Ok(r) => r,
                    Err(e) => {
                        self.notify(el, &format!("Recording failed: {e:#}"), false);
                        return;
                    }
                };
                self.next_rec_gen += 1;
                self.rec = Some(RecState {
                    ui: r,
                    ctl: crate::record::RecCtl::new(),
                    sel,
                    started: false,
                    gen: self.next_rec_gen,
                });
            }
            _ => {
                let px = self.proxy.clone();
                let Some(frames) = frames else { return };
                let target = self.target.clone();
                let share = (action == Action::Share).then(|| self.sm.clone());
                let (copy, lang) = (self.copy_after_save, self.ocr_lang.clone());
                let prov = actions::provenance_now(qs_library::CaptureMode::Region);
                self.workers += 1;
                std::thread::spawn(move || {
                    let res = actions::dispatch(actions::DispatchArgs {
                        frames,
                        sel,
                        action,
                        annots: &annots,
                        target: &target,
                        wait_clipboard: true,
                        share,
                        copy_after_save: copy,
                        ocr_lang: &lang,
                        provenance: prov,
                    })
                    .map_err(|e| e.to_string());
                    let _ = px.send_event(Ev::Done(res));
                });
            }
        }
    }

    /// Errors and plain-text outcomes land on a toast — one-shot mode
    /// has no tray, and an eprintln dies unseen in a GUI session.
    fn notify(&mut self, el: &ActiveEventLoop, msg: &str, ok: bool) {
        #[cfg(target_os = "linux")]
        {
            let _ = el;
            self.toast = None;
            crate::linux_notify::send(msg, ok);
        }
        #[cfg(not(target_os = "linux"))]
        match &mut self.toast {
            Some(t) => t.done(msg.to_string(), ok),
            None => match Toast::open(el, msg, self.accent, &self.popup_pos, self.proxy.clone()) {
                Ok(mut t) => {
                    t.done(msg.to_string(), ok);
                    self.toast = Some(t);
                }
                Err(e) => log::warn!("toast: {e:#}"),
            },
        }
    }

    fn on_done(&mut self, el: &ActiveEventLoop, d: Dispatch) {
        // the editor is its own process — it outlives this one-shot
        match &d.outcome {
            Outcome::Edited(_, doc) => crate::actions::open_editor(doc),
            Outcome::Saved(p) | Outcome::Copied(Some(p)) if self.after_editor => {
                crate::actions::open_editor(p)
            }
            _ => {}
        }
        let (msg, saved) = match &d.outcome {
            Outcome::Saved(p) | Outcome::Edited(p, _) => (
                format!(
                    "Saved {}",
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                ),
                Some(p.clone()),
            ),
            Outcome::Copied(Some(p)) => (
                format!(
                    "{} · saved {}",
                    if d.copy_failed { "Copy failed" } else { "Copied" },
                    p.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default()
                ),
                Some(p.clone()),
            ),
            Outcome::Copied(None) if d.copy_failed => {
                ("Could not copy to clipboard".to_string(), None)
            }
            Outcome::Copied(None) => ("Copied to clipboard".to_string(), None),
            Outcome::SensitiveShare(p, hits) => {
                use crate::safe_share::Choice;
                match crate::safe_share::confirm(hits) {
                    Choice::Cancel => {
                        self.notify(el, "Share cancelled", false);
                        return;
                    }
                    choice => {
                        let (sm, px) = (self.sm.clone(), self.proxy.clone());
                        let (p, hits) = (p.clone(), hits.clone());
                        let mut img = d.img;
                        self.workers += 1;
                        std::thread::spawn(move || {
                            if choice == Choice::Redact {
                                crate::safe_share::cover(&mut img, &hits);
                            }
                            let res = sm
                                .share(&img)
                                .map(|link| {
                                    let copy_failed = !actions::copy_text(&link.url, true);
                                    Dispatch {
                                        outcome: Outcome::Shared(link, p),
                                        img,
                                        copy_failed,
                                    }
                                })
                                .map_err(|e| e.to_string());
                            let _ = px.send_event(Ev::Done(res));
                        });
                        return;
                    }
                }
            }
            Outcome::Shared(l, path) => {
                let head = if d.copy_failed {
                    "shared — copying the link failed"
                } else {
                    "shared — link copied"
                };
                self.notify(el, &format!("{head} ({})\n{}", l.note(), l.url), !d.copy_failed);
                // the resident app's Revoke menu reads this ledger
                crate::share::record(path.clone(), l);
                return;
            }
            Outcome::TextCopied(n) => {
                let msg = if d.copy_failed {
                    format!("read {n} chars, but copying them failed")
                } else {
                    format!("copied {n} chars")
                };
                self.notify(el, &msg, !d.copy_failed);
                return;
            }
            Outcome::NoText => {
                self.notify(el, "No text found", false);
                return;
            }
        };
        // Linux hotkeys relay to the resident app for the corner album.
        // When relay misses, show a native notification and skip the
        // one-shot card (GNOME/Hyprland shows it centered like a toast).
        #[cfg(target_os = "linux")]
        {
            let _ = (d, saved);
            self.notify(el, &msg, true);
        }
        #[cfg(not(target_os = "linux"))]
        self.show_capture_feedback(el, d.img, &msg, saved);
    }

    fn show_capture_feedback(
        &mut self,
        el: &ActiveEventLoop,
        img: RgbaImage,
        msg: &str,
        saved: Option<PathBuf>,
    ) {
        #[cfg(target_os = "macos")]
        {
            let _ = (img, saved);
            self.notify(el, msg, true);
        }
        #[cfg(not(target_os = "macos"))]
        if cfg!(target_os = "linux") {
            // Wayland would center the card over the user's work
            if saved.is_some() {
                self.notify(el, msg, true);
            } else {
                let msg = if actions::copy_image(&img, true) {
                    "Could not save — copied to clipboard"
                } else {
                    "Could not save or copy the capture"
                };
                self.notify(el, msg, false);
            }
            return;
        }
        #[cfg(not(target_os = "macos"))]
        match QuickAccess::open(
            el,
            img,
            msg,
            saved,
            self.accent,
            false,
            &self.popup_pos,
            crate::dest::config_label(&crate::config::Config::load().share_dest)
                .map(str::to_string),
            self.proxy.clone(),
        ) {
            Ok(c) => self.card = Some(c),
            Err(e) => {
                log::warn!("card: {e:#}");
                self.notify(el, msg, true);
            }
        }
    }

    /// Card pill clicks — same semantics as `quick_access::standalone`
    /// (blocking clipboard variant, no Pin in one-shot).
    fn on_card_action(&mut self, act: QaAction) {
        if matches!(act, QaAction::Close) {
            self.card = None;
            return;
        }
        let Some(c) = &mut self.card else { return };
        match act {
            QaAction::Copy => {
                if actions::copy_image(c.image(), true) {
                    c.notify("Copied to clipboard");
                } else {
                    c.notify("Copy failed");
                }
            }
            QaAction::CopyFile => {
                if let Some(p) = c.saved_path() {
                    if actions::copy_file(&p, true) {
                        c.notify("Video copied to clipboard");
                    } else {
                        c.notify("Could not copy the video file");
                    }
                } else {
                    c.notify("No saved video yet");
                }
            }
            QaAction::SaveNow => match actions::save_to_dir(c.image(), &self.save_dir) {
                Ok(p) => {
                    c.set_saved(p);
                    c.notify("Screenshot saved");
                }
                Err(e) => c.notify(&format!("Save failed: {e}")),
            },
            QaAction::Reveal => {
                if let Some(p) = c.saved_path() {
                    actions::open_path(&p);
                }
            }
            QaAction::Beautify => c.beautify(),
            QaAction::Pin => unreachable!(),
            QaAction::Edit => {
                let p = c
                    .saved_path()
                    .or_else(|| actions::save_to_dir(c.image(), &self.save_dir).ok());
                if let Some(p) = p {
                    actions::open_editor(&p);
                }
            }
            QaAction::Share | QaAction::ShareBuiltin | QaAction::Revoke => {
                // one-shot keeps no revoke ledger — Share is all it
                // offers; Revoke can't be produced (shared stays false)
                let builtin = matches!(act, QaAction::ShareBuiltin);
                let (sm, img, px) = (self.sm.clone(), c.image().clone(), self.proxy.clone());
                let lang = self.ocr_lang.clone();
                c.set_sharing(true);
                std::thread::spawn(move || {
                    let hits = crate::safe_share::scan(&img, &lang);
                    if hits.is_empty() {
                        let res = if builtin {
                            sm.share_builtin(&img)
                        } else {
                            sm.share(&img)
                        }
                        .map_err(|e| e.to_string());
                        let _ = px.send_event(Ev::ShareDone(res));
                    } else {
                        let _ = px.send_event(Ev::ShareGate(img, hits));
                    }
                });
            }
            QaAction::Close => unreachable!(),
        }
    }
}

/// `quickshort --capture` — overlay, action workers and result card on
/// the process's single event loop. `lock` (the capture singleton file)
/// is held until the overlay closes so a second --capture can't stack.
pub fn run(
    frames: Vec<CapturedFrame>,
    bounds: Rect,
    target: SaveTarget,
    cfg: &Config,
    lock: Option<std::fs::File>,
) -> Result<()> {
    let el = EventLoop::<Ev>::with_user_event().build()?;
    let mut run = Run {
        proxy: el.create_proxy(),
        save_dir: cfg.save_dir(),
        accent: cfg.accent_rgb(),
        popup_pos: cfg.popup_pos.clone(),
        target,
        copy_after_save: cfg.copy_after_save,
        record_gif: cfg.record_gif,
        rec_opts: cfg.record_opts(),
        after_editor: cfg.after_capture() == crate::config::AfterCapture::Editor,
        ocr_lang: cfg.ocr_lang.clone(),
        overlay: None,
        frames: Some(frames),
        bounds: Some(bounds),
        prefs: cfg.overlay_prefs(),
        lock,
        card: None,
        rec: None,
        toast: None,
        next_rec_gen: 0,
        workers: 0,
        sm: crate::share::ShareManager::new(),
    };
    el.run_app(&mut run)?;
    Ok(())
}
