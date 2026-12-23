//! Resident tray app: one persistent winit event loop; the overlay is
//! spawned on demand (tray menu click or global hotkey) and torn down when
//! the selection phase ends.

use anyhow::Result;
use global_hotkey::{hotkey::HotKey, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use muda::{MenuEvent, MenuId};
use qs_overlay::{Overlay, OverlayEvent};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::WindowId;

use crate::actions::{self, Dispatch, Outcome, SaveTarget};
use crate::config::{AfterCapture, Config, ConfigWatch};
use crate::pin::Pin;
use crate::quick_access::{QaAction, QuickAccess};
use crate::settings::{Settings, SettingsEvent};
use crate::toast::Toast;
use crate::tray;
use crate::update::{self, Release};

/// Everything that wakes the loop besides window events.
pub(crate) enum HostEvent {
    /// Tray "Capture Region" or the region global hotkey.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))] // Wayland-only sender
    Trigger,
    /// Tray "Capture Full Screen" or the fullscreen global hotkey —
    /// stitches the whole virtual screen and saves without the overlay.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))] // Wayland-only sender
    TriggerFull,
    /// A `global-hotkey` manager press, identified by the HotKey's id —
    /// routed to Trigger/TriggerFull against the registered chords.
    Hotkey(u32),
    Menu(MenuId),
    /// Action worker finished — refresh the menu, open the result card.
    Done(Result<Dispatch, String>),
    /// A share upload kicked off from the quick-access card finished.
    QuickShare(Result<crate::share::SharedLink, String>),
    /// Card-share pre-scan found sensitive data — the dialog runs on the
    /// loop; the image comes back so a confirmed share can use it.
    ShareGate(image::RgbaImage, Vec<crate::safe_share::Hit>),
    /// A revoke finished — Ok carries the share URL so the ledger +
    /// the shot's ↗ chip can both drop it.
    RevokeDone(Result<(), String>, crate::share::ShareEntry),
    /// A pin's OCR button finished — the extracted text for the
    /// clipboard, or the extraction error (#159).
    PinOcr(Result<String, String>),
    /// Scroll-capture worker finished — the stitched tall image or error,
    /// plus the selection for the fly-in origin.
    ScrollDone(Result<image::RgbaImage, String>, qs_core::Rect),
    /// Recording worker finished — (first frame, mp4 path) or error, plus
    /// the selection.
    RecDone(
        Result<crate::record::RecOutcome, String>,
        crate::record::GifResult,
        qs_core::Rect,
        u64,
    ),
    /// Release check finished — `manual` gates the "up to date" toast.
    UpdateCheck {
        res: Result<Option<Release>, String>,
        manual: bool,
    },
    /// Update install finished — relaunch on success.
    UpdateInstall(Result<PathBuf, String>),
    /// AccessKit activation/action request for an owner-drawn window.
    AccessKit(accesskit_winit::Event),
    /// A button on a capture notification: (action key, capture file).
    #[cfg(target_os = "linux")]
    NotifyAction(String, PathBuf),
    /// A worker behind such a button finished: what to tell the user, and the
    /// new file when it made one.
    #[cfg(target_os = "linux")]
    Announce(Result<(String, Option<PathBuf>), String>),
}

impl From<accesskit_winit::Event> for HostEvent {
    fn from(ev: accesskit_winit::Event) -> Self {
        HostEvent::AccessKit(ev)
    }
}

/// Run the resident tray app. Blocks until Quit.
pub fn run(cfg: Config, startup_warnings: Vec<String>) -> Result<()> {
    let el = EventLoop::<HostEvent>::with_user_event().build()?;
    el.set_control_flow(ControlFlow::Wait);
    let proxy = el.create_proxy();

    #[cfg(target_os = "linux")]
    let clicks = proxy.clone();
    #[cfg(target_os = "linux")]
    if let Err(e) = crate::linux_notify::listen(move |action, capture| {
        let _ = clicks.send_event(HostEvent::NotifyAction(action, capture));
    }) {
        log::warn!("notification buttons unavailable: {e:#}");
    }
    #[cfg(target_os = "linux")]
    if let Err(e) = crate::ipc_linux::spawn_listener(proxy.clone()) {
        log::warn!("ipc listener: {e:#} — hotkeys will use one-shot capture");
    }

    // Menu clicks arrive on an mpsc channel — pump them into the event loop.
    let px = proxy.clone();
    std::thread::spawn(move || {
        while let Ok(e) = MenuEvent::receiver().recv() {
            if px.send_event(HostEvent::Menu(e.id().clone())).is_err() {
                return;
            }
        }
    });
    // Hotkey events: forward the HotKey id — the host maps it to the
    // region or fullscreen chord (ids are per-registration, so they
    // can't be baked in here).
    let px = proxy.clone();
    GlobalHotKeyEvent::set_event_handler(Some(Box::new(move |e: GlobalHotKeyEvent| {
        if e.state == HotKeyState::Pressed {
            let _ = px.send_event(HostEvent::Hotkey(e.id));
        }
    })));

    let mut host = Host::new(cfg, proxy, startup_warnings);
    el.run_app(&mut host)?;
    Ok(())
}

mod hotkeys;
mod menus;
mod results;

struct Host {
    cfg: Config,
    /// Running evidence session — numbers saved captures per test case.
    evidence: Option<crate::evidence::Session>,
    proxy: EventLoopProxy<HostEvent>,
    overlay: Option<Overlay>,
    /// Frames captured for the active overlay session — kept for stitching.
    frames: Option<Vec<qs_core::CapturedFrame>>,
    /// Linux: gtk pins the tray to its own thread — the handle is a channel
    #[cfg(target_os = "linux")]
    tray: Option<tray::TrayHandle>,
    #[cfg(not(target_os = "linux"))]
    tray: Option<tray_icon::TrayIcon>,
    hotkeys: Option<GlobalHotKeyManager>,
    hotkey: Option<HotKey>,
    /// the fullscreen-capture chord, registered beside `hotkey`
    hotkey_full: Option<HotKey>,
    /// hotkey unregistered while the settings recorder is armed
    hotkey_suspended: bool,
    /// Wayland compositor/portal binding — gsettings custom keybinding,
    /// KDE GlobalShortcuts session, sway/hyprland IPC. Present only when
    /// hotkey_linux::register found a desktop mechanism.
    #[cfg(target_os = "linux")]
    hotkey_guard: Option<crate::hotkey_linux::Guard>,
    settings: Option<Settings>,
    config_watch: ConfigWatch,
    next_config_poll: Instant,
    toast: Option<Toast>,
    /// Post-capture thumbnail card with the quick actions.
    card: Option<QuickAccess>,
    /// Floating always-on-top reference images.
    pins: Vec<Pin>,
    /// Recording control bar + the flags its worker watches. The window
    /// is dropped on Stop/Cancel; the flags live on until the encoder
    /// finishes.
    rec: Option<RecState>,
    /// set while a scrolling capture runs; the capture hotkey raises it
    scroll_stop: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    /// generation of a stopped recording that is still being encoded — only
    /// that worker's RecDone may clear it, not a cancelled or stale one
    finishing: Option<u64>,
    /// Monotonic id for each recording worker — a stale worker's RecDone
    /// (replaced by Restart) must not clear the new run's state.
    next_rec_gen: u64,
    /// Newer release found, waiting for the user to click Update.
    pending_update: Option<Release>,
    /// Lazy — the listener + ssh tunnel only spawn on the first Share.
    share: Option<std::sync::Arc<crate::share::ShareManager>>,
    /// The link the open card just minted — what its Revoke pill kills.
    startup_warnings: Vec<String>,
    startup_warnings_shown: bool,
    card_share: Option<crate::share::ShareEntry>,
}

/// Everything the host keeps about a live recording: the control bar,
/// the flags its worker watches, and what the worker was spawned with
/// (Restart re-arms the countdown and respawns with the same `sel`).
struct RecState {
    ui: crate::recstop::RecStop,
    ctl: crate::record::RecCtl,
    sel: qs_core::Rect,
    /// countdown finished, worker spawned
    started: bool,
    gen: u64,
}

impl Host {
    fn new(cfg: Config, proxy: EventLoopProxy<HostEvent>, startup_warnings: Vec<String>) -> Self {
        Self {
            cfg,
            proxy,
            overlay: None,
            frames: None,
            tray: None,
            evidence: None,
            hotkeys: None,
            hotkey: None,
            hotkey_full: None,
            hotkey_suspended: false,
            #[cfg(target_os = "linux")]
            hotkey_guard: None,
            settings: None,
            config_watch: ConfigWatch::new(Config::path()),
            next_config_poll: Instant::now(),
            toast: None,
            card: None,
            pins: Vec::new(),
            rec: None,
            scroll_stop: None,
            finishing: None,
            next_rec_gen: 0,
            pending_update: None,
            share: None,
            card_share: None,
            startup_warnings,
            startup_warnings_shown: false,
        }
    }

    /// (url, label) rows for the tray's "Revoke Shared Link" submenu.
    fn revocable_links(&self) -> Vec<(String, String)> {
        // read from disk each time: one-shot runs add links too
        crate::share::ShareStore::load()
            .revocable()
            .take(tray::REVOKE_MENU_MAX)
            .map(|e| (e.url.clone(), e.label()))
            .collect()
    }

    fn rebuild_menu(&self) {
        let shares = self.revocable_links();
        let recording = self.rec.is_some();
        let mut recents = actions::recent_captures(&self.cfg.save_dir(), self.cfg.recent_max as usize);
        // the take being written is not playable yet
        if recording || self.finishing.is_some() {
            recents.retain(|p| !actions::is_video(p));
        }
        let update = self.pending_update.as_ref().map(|r| r.version.clone());
        let evidence = self.evidence.as_ref().map(|s| s.label());
        let pins_thru =
            (!self.pins.is_empty()).then(|| self.pins.iter().any(|p| p.click_through()));
        #[cfg(target_os = "linux")]
        if let Some(t) = &self.tray {
            t.set_menu(self.cfg.clone(), recents, update, evidence, shares, pins_thru, recording);
        }
        #[cfg(not(target_os = "linux"))]
        if let Some(t) = &self.tray {
            t.set_menu(Some(Box::new(tray::build_menu(
                &self.cfg,
                &recents,
                update.as_deref(),
                evidence.as_deref(),
                &shares,
                pins_thru,
                recording,
            ))));
        }
    }

    /// Where a capture is written: the next numbered evidence file while a
    /// session runs (saving actions only), else the capture folder.
    fn save_target(&mut self, action: qs_overlay::Action) -> SaveTarget {
        use qs_overlay::Action as A;
        match &mut self.evidence {
            Some(s) if matches!(action, A::Copy | A::Save | A::Edit) => {
                let p = s.next_path();
                self.rebuild_menu();
                SaveTarget::File(p)
            }
            _ => SaveTarget::Dir(self.cfg.save_dir()),
        }
    }




    /// Our own toast and notifications must not end up in the next shot.
    fn clear_own_popups(&mut self) {
        self.toast = None;
        #[cfg(target_os = "linux")]
        if crate::linux_notify::dismiss_all() {
            // give the notification server a frame to unmap the popup
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }

    /// Apply settings saved by another Quickshort process.
    /// Apply the outcome of any settings input — mouse, keyboard or an
    /// AccessKit action — without coupling the accessibility path to host
    /// plumbing. `before` is the config snapshot from before the input.
    fn settings_outcome(
        &mut self,
        el: &ActiveEventLoop,
        ev: Option<SettingsEvent>,
        recording: bool,
        before: Config,
    ) {
        match ev {
            Some(SettingsEvent::Changed) => {
                // resume the grab only when the chord actually ended
                // recording — a Browse/login change while still armed
                // must keep it suspended or the next chord fires capture
                self.suspend_hotkey(recording);
                self.apply_cfg(el, &before);
            }
            Some(SettingsEvent::HotkeyRecord) => self.suspend_hotkey(recording),
            Some(SettingsEvent::CheckUpdates) => self.check_updates(el, true),
            Some(SettingsEvent::InstallUpdate) => {
                if let Some(rel) = self.pending_update.take() {
                    self.install_update(el, rel);
                }
            }
            Some(SettingsEvent::Closed) => {
                self.suspend_hotkey(false);
                self.settings = None;
            }
            None => {}
        }
    }

    /// What a pin click — pointer or accessibilty action — asks the host
    /// to do. `i` is the pin's index in `self.pins` at event time.
    fn pin_action(&mut self, i: usize, out: Option<crate::pin::PinOut>) {
        match out {
            Some(crate::pin::PinOut::Close) => {
                self.pins.remove(i);
            }
            Some(crate::pin::PinOut::CopyImage) => {
                crate::actions::copy_image(self.pins[i].image(), false);
            }
            Some(crate::pin::PinOut::OcrText) => {
                let img = self.pins[i].image().clone();
                let lang = self.cfg.ocr_lang.clone();
                let px = self.proxy.clone();
                std::thread::spawn(move || {
                    let res = qs_ocr::extract_text(&img, &lang).map_err(|e| e.to_string());
                    let _ = px.send_event(HostEvent::PinOcr(res));
                });
            }
            None => {}
        }
    }

    /// Recording-bar action — pointer or accessibility. The control flags
    /// are what the worker watches; the bar itself is just a remote.
    fn rec_action(&mut self, act: crate::recstop::RecAction) {
        use std::sync::atomic::Ordering::Relaxed;
        let Some(r) = &mut self.rec else { return };
        match act {
            crate::recstop::RecAction::Stop => {
                r.ctl.stop.store(true, Relaxed);
                // encoding takes a moment; nothing else shows it
                if r.started {
                    self.finishing = Some(r.gen);
                    #[cfg(target_os = "linux")]
                    crate::linux_notify::send_progress("Saving recording…");
                }
                self.rec = None; // encoder finalizes → RecDone follows
                self.rebuild_menu();
            }
            crate::recstop::RecAction::Cancel => {
                r.ctl.cancel.store(true, Relaxed);
                self.rec = None; // worker discards → RecDone(Cancelled) ignored
                self.rebuild_menu();
            }
            crate::recstop::RecAction::PauseToggle => {
                let paused = r.ctl.pause.fetch_xor(true, Relaxed);
                r.ui.set_paused(!paused);
            }
            crate::recstop::RecAction::Restart => {
                // throw the take away and re-arm the countdown —
                // the stale worker's RecDone is ignored via gen
                r.ctl.cancel.store(true, Relaxed);
                r.ctl = crate::record::RecCtl::new();
                r.started = false;
                r.ui.back_to_countdown();
                self.next_rec_gen += 1;
                r.gen = self.next_rec_gen;
            }
            crate::recstop::RecAction::None => {}
        }
    }

    /// Stop from the tray or the capture hotkey. A countdown has no worker
    /// yet, so it is cancelled. Returns whether a recording was running.
    fn stop_recording(&mut self) -> bool {
        let Some(r) = &self.rec else { return false };
        self.rec_action(stop_for(r.started));
        true
    }

    /// Overlay completion — action dispatch, recording and scrolling
    /// handoff. Shared by the mouse/keyboard event path and AccessKit
    /// actions so a VoiceOver press lands exactly where a click does.
    fn on_overlay_done(&mut self, el: &ActiveEventLoop, out: OverlayEvent) {
        let Some(frames) = self.frames.take() else {
            return;
        };
        if let OverlayEvent::ColorPicked(hex) = &out {
            let ok = actions::copy_text(hex, false);
            let verb = if ok { "Copied" } else { "Could not copy" };
            self.toast_done(el, format!("{verb} color {hex}"), ok);
            return;
        }
        if let OverlayEvent::Done(sel, action, annots) = out {
            // scrolling capture drives its own capture loop and reports
            // the stitched image through ScrollDone
            if action == qs_overlay::Action::Scroll {
                #[cfg(not(target_os = "linux"))]
                match Toast::open(
                    el,
                    crate::scroll::HINT_RESIDENT,
                    self.cfg.accent_rgb(),
                    &self.cfg.popup_pos,
                    self.proxy.clone(),
                ) {
                    Ok(t) => self.toast = Some(t),
                    Err(e) => log::warn!("toast: {e:#}"),
                }
                #[cfg(target_os = "linux")]
                // quiet: a banner would land in the grabbed pixels
                crate::linux_notify::send_quiet(crate::scroll::HINT_RESIDENT);
                let px = self.proxy.clone();
                let stop = std::sync::Arc::<std::sync::atomic::AtomicBool>::default();
                self.scroll_stop = Some(stop.clone());
                std::thread::spawn(move || {
                    let res = crate::scroll::run(sel, &stop).map_err(|e| e.to_string());
                    let _ = px.send_event(HostEvent::ScrollDone(res, sel));
                });
                return;
            }
            // recording keeps its own stream open and stops via the
            // floating control bar — RecDone carries (thumb, path)
            if action == qs_overlay::Action::Record {
                // without the control bar there'd be no way to end the
                // recording — refuse to start instead of capturing forever
                let meter = crate::meter::Meter::start_for(&self.cfg.record_opts());
                let r = match crate::recstop::RecStop::open(
                    el,
                    &self.cfg.popup_pos,
                    meter,
                    self.proxy.clone(),
                ) {
                    Ok(r) => r,
                    Err(e) => {
                        self.toast_done(el, format!("Recording failed: {e:#}"), false);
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
                self.rebuild_menu();
                return;
            }
            // slow actions get a live toast while the worker runs
            let wait_msg = match action {
                qs_overlay::Action::Ocr => Some("Extracting text…"),
                qs_overlay::Action::Share => Some("Publishing link…"),
                _ => None,
            };
            #[cfg(not(target_os = "linux"))]
            if self.toast.is_none() {
                if let Some(m) = wait_msg {
                    match Toast::open(el, m, self.cfg.accent_rgb(), &self.cfg.popup_pos, self.proxy.clone()) {
                        Ok(t) => self.toast = Some(t),
                        Err(e) => log::warn!("toast: {e:#}"),
                    }
                }
            }
            #[cfg(target_os = "linux")]
            if let Some(m) = wait_msg {
                crate::linux_notify::send_progress(m);
            }
            // stitch + encode off the UI thread; Done updates menu/toast later
            let px = self.proxy.clone();
            let target = self.save_target(action);
            let share = (action == qs_overlay::Action::Share).then(|| {
                self.share
                    .get_or_insert_with(crate::share::ShareManager::new)
                    .clone()
            });
            let copy = self.cfg.copy_after_save;
            let lang = self.cfg.ocr_lang.clone();
            let prov = actions::provenance_now(qs_library::CaptureMode::Region);
            std::thread::spawn(move || {
                let res = actions::dispatch(actions::DispatchArgs {
                    frames,
                    sel,
                    action,
                    annots: &annots,
                    target: &target,
                    wait_clipboard: false,
                    share,
                    copy_after_save: copy,
                    ocr_lang: &lang,
                    provenance: prov,
                })
                .map_err(|e| e.to_string());
                let _ = px.send_event(HostEvent::Done(res));
            });
        }
    }

    /// Route VoiceOver/AT-SPI/UIA actions for every owner-drawn window
    /// through the same paths as pointer input — each surface maps node
    /// ids back onto its native action type, the host only dispatches.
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
        if self.settings.as_ref().is_some_and(|s| s.win_id() == id) {
            let before = self.cfg.clone();
            let s = self.settings.as_mut().unwrap();
            let out = s.accesskit_event(&mut self.cfg, ev.window_event);
            let recording = s.is_recording();
            self.settings_outcome(el, out, recording, before);
            return;
        }
        if self.rec.as_ref().is_some_and(|r| r.ui.win_id() == id) {
            let act = self.rec.as_mut().unwrap().ui.accesskit_event(ev.window_event);
            self.rec_action(act);
            return;
        }
        if self.card.as_ref().is_some_and(|c| c.win_id() == id) {
            let act = self
                .card
                .as_mut()
                .unwrap()
                .accesskit_event(ev.window_event);
            if let Some(act) = act {
                self.on_card_action(el, act);
            }
            return;
        }
        if let Some(i) = self.pins.iter().position(|p| p.win_id() == id) {
            let out = self.pins[i].accesskit_event(ev.window_event);
            self.pin_action(i, out);
            return;
        }
        if self.toast.as_ref().is_some_and(|t| t.win_id() == id) {
            self.toast.as_mut().unwrap().accesskit_event(ev.window_event);
        }
    }

    fn reload_config(&mut self, el: &ActiveEventLoop) {
        let Some(current) = self.config_watch.poll() else {
            return;
        };
        if current == self.cfg {
            return; // our own write
        }
        let before = std::mem::replace(&mut self.cfg, current);
        self.cfg.apply_appearance();
        // only on a real change: re-registering an untouched chord would
        // retry one the system already refused
        if self.cfg.hotkey != before.hotkey || self.cfg.hotkey_full != before.hotkey_full {
            self.rebind_hotkeys(el);
        }
        self.rebuild_menu();
        if let Some(settings) = &self.settings {
            settings.win().request_redraw();
        }
    }






    /// Persist config, (re)register the hotkeys, refresh the tray menu —
    /// called after the settings window mutates `cfg`.
    fn apply_cfg(&mut self, el: &ActiveEventLoop, before: &Config) {
        self.cfg.save_changes(before);
        self.rebind_hotkeys(el);
        self.rebuild_menu();
    }

    fn rebind_hotkeys(&mut self, el: &ActiveEventLoop) {
        let (region, full) = (self.cfg.hotkey.clone(), self.cfg.hotkey_full.clone());
        self.rebind_slot(el, &region, false);
        self.rebind_slot(el, &full, true);
        // Wayland: re-issue the compositor/portal bindings for the new
        // chords (re-BindShortcuts for KDE, gsettings/swaymsg/hyprctl
        // overwrite)
        #[cfg(target_os = "linux")]
        if let Some(g) = &mut self.hotkey_guard {
            if let Err(e) = g.rebind(&region, &full) {
                log::warn!("hotkey rebind failed: {e:#}");
            }
            // a Changed event while the recorder is still armed must not
            // leave the binding live
            g.suspend(self.hotkey_suspended);
        }
    }
}

impl ApplicationHandler<HostEvent> for Host {
    fn resumed(&mut self, _el: &ActiveEventLoop) {
        // Tray-only app — hide the Dock icon (macOS only; elsewhere no-op).
        #[cfg(target_os = "macos")]
        {
            use objc2::MainThreadMarker;
            use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
            if let Some(mtm) = MainThreadMarker::new() {
                NSApplication::sharedApplication(mtm)
                    .setActivationPolicy(NSApplicationActivationPolicy::Accessory);
            }
        }

        // On Wayland the X11 grabs below never fire — register through the
        // compositor's own mechanism (gsettings / portal / swaymsg /
        // hyprctl) and skip the manager entirely when that works.
        #[cfg(target_os = "linux")]
        let try_manager = if crate::hotkey_linux::is_wayland() {
            match crate::hotkey_linux::register(
                self.proxy.clone(),
                &self.cfg.hotkey,
                &self.cfg.hotkey_full,
            ) {
                Ok(guard) => {
                    self.hotkey_guard = guard;
                    if self.hotkey_guard.is_none() {
                        log::info!(
                            "note: no hotkey mechanism for this Wayland desktop — \
                             bind `quickshort --capture` in your compositor config"
                        );
                    }
                    false
                }
                Err(e) => {
                    log::warn!(
                        "hotkey: compositor registration failed: {e:#} — \
                               bind `quickshort --capture` in your compositor config"
                    );
                    true
                }
            }
        } else {
            true
        };
        #[cfg(not(target_os = "linux"))]
        let try_manager = true;

        let recents = actions::recent_captures(&self.cfg.save_dir(), self.cfg.recent_max as usize);
        #[cfg(target_os = "linux")]
        match tray::linux_tray::spawn(&self.cfg, &recents, &self.revocable_links()) {
            Ok(t) => self.tray = Some(t),
            Err(e) => log::warn!("tray icon failed: {e:#}"),
        }
        #[cfg(not(target_os = "linux"))]
        {
            let builder = tray_icon::TrayIcon::builder()
                .with_tooltip("Quickshort — region screenshot")
                .with_menu(Box::new(tray::build_menu(
                    &self.cfg,
                    &recents,
                    None,
                    None,
                    &self.revocable_links(),
                    None,
                    false,
                )))
                .with_icon(tray::tray_icon(44));
            match builder.build() {
                Ok(t) => self.tray = Some(t),
                Err(e) => log::warn!("tray icon failed: {e:#}"),
            }
        }

        if try_manager {
            // the manager survives a failed grab — register both chords on
            // one instance so a fallback for the region chord doesn't
            // strand the fullscreen one on a dead manager
            let manager = GlobalHotKeyManager::new().ok();
            match self.cfg.hotkey.parse::<HotKey>() {
                Ok(hk) => {
                    let res = manager.as_ref().map(|m| m.register(hk)).unwrap_or(Err(
                        global_hotkey::Error::FailedToRegister("manager unavailable".into()),
                    ));
                    match res {
                        Ok(()) => self.hotkey = Some(hk),
                        Err(e) => {
                            log::warn!("hotkey register failed: {e:#}");
                            // the configured chord may be shell-owned (Windows
                            // claims PrintScreen for Snipping on fresh installs)
                            // — fall back to a chord that is always free
                            const FALLBACK: &str = "Ctrl+Shift+S";
                            if self.cfg.hotkey != FALLBACK {
                                if let Ok(fbk) = FALLBACK.parse::<HotKey>() {
                                    match manager.as_ref().map(|m| m.register(fbk)) {
                                        Some(Ok(())) => {
                                            log::info!("hotkey fell back to {FALLBACK}");
                                            self.hotkey = Some(fbk);
                                        }
                                        _ => {
                                            log::warn!("fallback register failed")
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                Err(e) => log::warn!("bad hotkey {:?}: {e}", self.cfg.hotkey),
            }
            // fullscreen chord — skipped silently when unset or a
            // duplicate of the region chord
            let full = self.cfg.hotkey_full.trim();
            if !full.is_empty() {
                match full.parse::<HotKey>() {
                    Ok(hk)
                        if self
                            .hotkey
                            .is_some_and(|r| r.key == hk.key && r.mods == hk.mods) =>
                    {
                        log::info!("fullscreen hotkey {full:?} duplicates the region hotkey");
                    }
                    Ok(hk) => match manager.as_ref().map(|m| m.register(hk)) {
                        Some(Ok(())) => self.hotkey_full = Some(hk),
                        Some(Err(e)) => log::warn!("fullscreen hotkey register failed: {e:#}"),
                        None => log::warn!("fullscreen hotkey: manager unavailable"),
                    },
                    Err(e) => log::warn!("bad fullscreen hotkey {full:?}: {e}"),
                }
            }
            self.hotkeys = manager;
        }

        // honor the retention policy, then the once-a-day update check
        let gone = actions::cleanup_captures(&self.cfg.save_dir(), self.cfg.keep_days);
        if gone > 0 {
            log::info!("retention sweep removed {gone} old captures");
        }
        // caches and recovery copies sweep themselves once a day (#165) —
        // everything removed here is regenerable or expired by definition
        if let Some(report) = crate::sweep::maybe_sweep() {
            if report.thumbs + report.recovery > 0 {
                log::info!(
                    "cache sweep: {} stale thumbnails, {} expired recovery copies",
                    report.thumbs,
                    report.recovery
                );
            }
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if self.cfg.auto_update && now.saturating_sub(self.cfg.last_update_check) > 24 * 3600 {
            self.check_updates(_el, false);
        }

        // Config problems surfaced at load time become a visible toast now
        // that an event loop exists — before this point there is nowhere to
        // show them. `resumed` fires once on startup on every platform we
        // target.
        if !self.startup_warnings_shown && !self.startup_warnings.is_empty() {
            self.startup_warnings_shown = true;
            let warnings = std::mem::take(&mut self.startup_warnings);
            let msg = if warnings.len() == 1 {
                warnings.into_iter().next().unwrap()
            } else {
                format!(
                    "{} — and {} more config warnings (see log)",
                    warnings[0],
                    warnings.len() - 1
                )
            };
            self.toast_done(_el, msg, false);
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, ev: HostEvent) {
        match ev {
            HostEvent::Trigger => self.on_capture_trigger(el, false),
            HostEvent::TriggerFull => self.on_capture_trigger(el, true),
            HostEvent::Hotkey(id) => self.on_hotkey(el, id),
            HostEvent::Menu(id) => self.on_menu(el, id),
            HostEvent::AccessKit(ev) => self.on_accesskit(el, ev),
            HostEvent::UpdateCheck { res, manual } => self.on_update_check(el, res, manual),
            HostEvent::UpdateInstall(res) => self.on_update_install(el, res),
            HostEvent::Done(res) => self.on_done(el, res),
            HostEvent::ScrollDone(res, sel) => self.on_scroll_done(el, res, sel),
            HostEvent::RecDone(res, gif, sel, gen) => self.on_rec_done(el, res, gif, sel, gen),
            HostEvent::QuickShare(res) => self.on_quick_share(el, res),
            HostEvent::ShareGate(img, hits) => self.on_share_gate(img, hits),
            HostEvent::RevokeDone(res, e) => self.on_revoke_done(el, res, e),
            #[cfg(target_os = "linux")]
            HostEvent::NotifyAction(action, capture) => self.on_notify_action(el, &action, capture),
            #[cfg(target_os = "linux")]
            HostEvent::Announce(res) => self.on_announce(res),
            HostEvent::PinOcr(res) => match res {
                Ok(t) => {
                    let ok = crate::actions::copy_text(&t, false);
                    let msg = if ok {
                        format!("{} characters copied", t.len())
                    } else {
                        "Could not copy the text".to_string()
                    };
                    self.toast_done(el, msg, ok);
                }
                Err(e) => self.toast_done(el, format!("OCR failed: {e}"), false),
            },
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(i) = self.pins.iter().position(|p| p.win_id() == id) {
            let out = self.pins[i].window_event(event);
            self.pin_action(i, out);
            return;
        }
        if let Some(c) = &mut self.card {
            if c.win_id() == id {
                if let Some(act) = c.window_event(event) {
                    self.on_card_action(el, act);
                }
                return;
            }
        }
        if let Some(t) = &mut self.toast {
            if t.win_id() == id {
                if t.window_event(event) {
                    self.toast = None;
                }
                return;
            }
        }
        if self.rec.as_ref().is_some_and(|r| r.ui.win_id() == id) {
            let act = self.rec.as_mut().unwrap().ui.window_event(event);
            self.rec_action(act);
            return;
        }
        let is_settings = self.settings.as_ref().is_some_and(|s| s.win_id() == id);
        if is_settings {
            let s = self.settings.as_mut().unwrap();
            let before = self.cfg.clone();
            let ev = s.window_event(&mut self.cfg, event);
            let recording = s.is_recording();
            self.settings_outcome(el, ev, recording, before);
            return;
        }
        let Some(ov) = &mut self.overlay else { return };
        let Some(out) = ov.window_event(id, event) else {
            return;
        };
        self.overlay = None; // dropping destroys the overlay windows
        self.on_overlay_done(el, out);
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if let Some(ov) = &mut self.overlay {
            ov.about_to_wait();
        }
        // earliest wake wins — the settings poll (pack install) must not
        // be starved by a longer toast timeout, and vice versa
        let now = Instant::now();
        if now >= self.next_config_poll {
            self.reload_config(el);
            // quicker while Settings is open, so both windows stay in step
            let every = if self.settings.is_some() { 500 } else { 1000 };
            self.next_config_poll = now + Duration::from_millis(every);
        }
        let mut wake = Some(self.next_config_poll);
        if let Some(s) = &mut self.settings {
            s.about_to_wait();
            if s.poll_needed() {
                let poll = Instant::now() + Duration::from_millis(250);
                wake = Some(wake.map_or(poll, |next| next.min(poll)));
            }
        }
        if let Some(t) = &mut self.toast {
            match t.pump() {
                Some(w) => wake = Some(wake.map_or(w, |x| x.min(w))),
                None => self.toast = None,
            }
        }
        if let Some(c) = &mut self.card {
            match c.pump() {
                Some(w) => wake = Some(wake.map_or(w, |x| x.min(w))),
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
                let dir = self.cfg.save_dir();
                let ctl = r.ctl.clone();
                let sel = r.sel;
                let gen = r.gen;
                let want_gif = self.cfg.record_gif;
                let opts = self.cfg.record_opts();
                // Surface audio degradation before the capture starts —
                // the alternative is discovering a silent mp4 after the
                // fact (#123 criterion: missing permission/device must be
                // a visible notice, not just a log line). On macOS the
                // microphone decision starts from the TCC authorization
                // status, not the ffmpeg probe — only the OS can tell
                // "never asked" apart from "user said no", and the two
                // need opposite UX.
                let mut missing: Vec<&str> = Vec::new();
                // Only macOS can produce the denied state — the mutation
                // lives behind cfg(macos), so the binding is mut there
                // and immutable elsewhere (Linux clippy: unused_mut).
                #[cfg(target_os = "macos")]
                let mut mic_denied = false;
                #[cfg(not(target_os = "macos"))]
                let mic_denied = false;
                #[cfg(target_os = "macos")]
                let mut ask_mic_in_worker = false;
                if opts.mic {
                    #[cfg(target_os = "macos")]
                    {
                        match crate::macperm::mic_status() {
                            crate::macperm::MicPerm::Authorized => {
                                if !crate::record::probe_mic() {
                                    missing.push("microphone");
                                }
                            }
                            crate::macperm::MicPerm::NotDetermined => {
                                // No toast here — the system prompt *is*
                                // the notice. The worker asks and waits;
                                // a live grant still makes this recording.
                                ask_mic_in_worker = true;
                            }
                            crate::macperm::MicPerm::Denied => {
                                missing.push("microphone");
                                mic_denied = true;
                            }
                        }
                    }
                }
                // macOS asked TCC about the microphone above
                let probe_mic = opts.mic && cfg!(not(target_os = "macos"));
                missing.extend(crate::record::missing_audio(probe_mic, opts.sysaudio));
                if !missing.is_empty() {
                    let mut msg = format!(
                        "{} unavailable — recording video only",
                        missing.join(" and ")
                    );
                    if mic_denied {
                        msg.push_str(" (mic permission denied: System Settings > Privacy & Security > Microphone)");
                    }
                    // Linux: a failure banner is critical and stays up,
                    // which would put it in the recording
                    self.toast_done(el, msg, cfg!(target_os = "linux"));
                }
                std::thread::spawn(move || {
                    #[cfg(target_os = "macos")]
                    if ask_mic_in_worker {
                        // Blocks until the user answers the TCC prompt
                        // (60 s cap) — worker thread, so the UI never
                        // hitches; capture simply starts after the answer.
                        crate::macperm::request_mic();
                    }
                    let res = crate::record::run(sel, &dir, ctl, opts).map_err(|e| e.to_string());
                    let gif = crate::record::gif_for(&res, want_gif);
                    let _ = px.send_event(HostEvent::RecDone(res, gif, sel, gen));
                });
            }
        }
        el.set_control_flow(match wake {
            Some(w) => ControlFlow::WaitUntil(w),
            None => ControlFlow::Wait,
        });
    }

}

fn stop_for(started: bool) -> crate::recstop::RecAction {
    if started {
        crate::recstop::RecAction::Stop
    } else {
        crate::recstop::RecAction::Cancel
    }
}

/// File name for toasts and notifications.
fn file_label(p: &std::path::Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::stop_for;
    use crate::recstop::RecAction;

    #[test]
    fn stopping_a_countdown_cancels_it() {
        assert!(matches!(stop_for(false), RecAction::Cancel));
        assert!(matches!(stop_for(true), RecAction::Stop));
    }
}
