//! Worker outcomes — action/share/scroll/rec/update results
//! landing back on the loop (the CaptureResult arm of user_event).

use super::*;

/// What a finished recording worker means for the live session.
#[derive(Debug, PartialEq, Eq)]
enum RecDoneStep {
    /// superseded worker: leave the newer session alone
    Ignore,
    Discarded,
    Saved,
    Failed,
    /// a take stopped before a newer one began: report it, but leave the
    /// newer session (and its bar) alone
    Background,
}

/// `current` is the live bar's generation — `None` once Stop or Cancel
/// has already closed it, so a `Done` or error arriving then still counts.
fn rec_done_step(
    current: Option<u64>,
    gen: u64,
    res: &Result<crate::record::RecOutcome, String>,
) -> RecDoneStep {
    // a stale worker (replaced via Restart) must not touch the new run
    let stale = current.is_some_and(|c| c != gen);
    match res {
        Ok(crate::record::RecOutcome::Cancelled) if current == Some(gen) => RecDoneStep::Discarded,
        Ok(crate::record::RecOutcome::Cancelled) => RecDoneStep::Ignore,
        _ if stale => RecDoneStep::Ignore,
        Ok(_) => RecDoneStep::Saved,
        Err(_) => RecDoneStep::Failed,
    }
}

/// Classifies a finished worker and releases the session it ended. The
/// session owns the control bar, so dropping it is what closes the bar.
/// `stopped` marks the worker the user stopped and is still encoding.
fn settle_rec<S>(
    slot: &mut Option<S>,
    gen_of: impl Fn(&S) -> u64,
    gen: u64,
    stopped: bool,
    res: &Result<crate::record::RecOutcome, String>,
) -> RecDoneStep {
    let step = rec_done_step(slot.as_ref().map(gen_of), gen, res);
    let finished = !matches!(res, Ok(crate::record::RecOutcome::Cancelled));
    if step == RecDoneStep::Ignore && stopped && finished {
        return RecDoneStep::Background;
    }
    if step != RecDoneStep::Ignore {
        *slot = None;
    }
    step
}

impl Host {
    pub(super) fn on_revoke_done(&mut self, el: &ActiveEventLoop, res: Result<(), String>, e: crate::share::ShareEntry) {

        // a failed revoke leaves the link live: keep its key so the user
        // can try again
        if let Err(err) = res {
            self.toast_done(el, format!("Revoke failed: {err}"), false);
            return;
        }
        crate::share::forget(&e.url);
        if self.card_share.as_ref().is_some_and(|c| c.url == e.url) {
            self.card_share = None;
            if let Some(c) = &mut self.card {
                c.set_shared(false);
            }
        }
        self.rebuild_menu();
        self.toast_done(el, "Link revoked".to_string(), true);
    }

    pub(super) fn on_quick_share(&mut self, _el: &ActiveEventLoop, res: Result<crate::share::SharedLink, String>) {

        let Some(c) = &mut self.card else { return };
        c.set_sharing(false);
        match res {
            Ok(link) => {
                let copied = actions::copy_text(&link.url, false);
                // card shots may be unsaved — the entry then has no path
                let e = crate::share::entry(c.saved_path().unwrap_or_default(), &link);
                self.card_share = Some(e.clone());
                c.set_shared(true);
                if copied {
                    c.notify(&format!("Link copied — {}", link.note()));
                } else {
                    c.notify("Shared, but copying the link failed");
                }
                crate::share::record(e.path, &link);
                self.rebuild_menu();
            }
            Err(e) => c.notify(&format!("Share failed: {e}")),
        }
    }

    pub(super) fn on_rec_done(&mut self, el: &ActiveEventLoop, res: Result<crate::record::RecOutcome, String>, gif: crate::record::GifResult, sel: qs_core::Rect, gen: u64) {

        let _ = sel;
        let stopped = self.finishing == Some(gen);
        if stopped {
            self.finishing = None;
        }
        match settle_rec(&mut self.rec, |r| r.gen, gen, stopped, &res) {
            RecDoneStep::Ignore => {}
            RecDoneStep::Background => {
                // a toast, not the card: the card would land in the new take
                self.rebuild_menu();
                let (msg, ok) = match res {
                    Ok(crate::record::RecOutcome::Done(_, path, _)) => (format!("Recording saved {}", file_label(&path)), true),
                    Ok(crate::record::RecOutcome::Cancelled) => return,
                    Err(e) => (format!("Recording failed: {e}"), false),
                };
                self.toast_done(el, msg, ok);
            }
            RecDoneStep::Discarded => {
                self.rebuild_menu();
                self.toast_done(el, "Recording discarded".to_string(), true);
            }
            RecDoneStep::Saved => {
                let Ok(crate::record::RecOutcome::Done(img, path, _dur_s)) = res else { return };
                self.rebuild_menu();
                let note = format!("{}{}", crate::record::gif_note(&gif), crate::record::audio_note());
                let msg = format!("Recording saved {}{note}", file_label(&path));
                // the card's Trim opens the clip in the editor's trim view
                self.open_card(el, img, &msg, Some(path));
                if let Some(c) = &mut self.card {
                    c.set_video();
                }
            }
            RecDoneStep::Failed => {
                self.rebuild_menu();
                if let Err(e) = res {
                    self.toast_done(el, format!("Recording failed: {e}"), false);
                }
            }
        }
    }

    pub(super) fn on_scroll_done(&mut self, el: &ActiveEventLoop, res: Result<image::RgbaImage, String>, sel: qs_core::Rect) {
        let _ = sel;
        self.scroll_stop = None;
        match res {
            Ok(img) => {
                // a stitched page is the slowest capture to redo — it
                // goes to disk before any surface can drop it
                let dir = self.cfg.save_dir();
                let (saved, msg) = match actions::save_to_dir(&img, &dir) {
                    Ok(p) => {
                        let prov = actions::provenance_now(qs_library::CaptureMode::Scrolling);
                        actions::record_saved(&dir, &p, prov);
                        self.rebuild_menu();
                        let msg = format!("Saved {}", file_label(&p));
                        (Some(p), msg)
                    }
                    Err(e) => {
                        log::warn!("scroll save: {e:#}");
                        (None, "Captured — pick an action".to_string())
                    }
                };
                self.land_shot(el, img, saved, &msg)
            }
            Err(e) => self.toast_done(el, format!("Scroll failed: {e}"), false),
        }
    }

    pub(super) fn on_done(&mut self, el: &ActiveEventLoop, res: Result<Dispatch, String>) {

        log::info!("done: {:?}", res.as_ref().map(|d| &d.outcome));
        match res {
            Ok(d) => match d.outcome {
                Outcome::Edited(p, doc) => {
                    // the editor opens the `.qsdoc` so annotations stay
                    // editable — the editor window is the confirmation
                    self.card = None;
                    self.toast = None;
                    let _ = p;
                    self.rebuild_menu();
                    actions::open_editor(&doc);
                }
                Outcome::Saved(p) => self.land_saved(el, d.img, p, false, d.copy_failed),
                // Done saved the file too, so it lands like a Save
                Outcome::Copied(Some(p)) => self.land_saved(el, d.img, p, true, d.copy_failed),
                Outcome::Copied(None) => {
                    let msg = if d.copy_failed {
                        "Could not save or copy the capture"
                    } else {
                        "Copied to clipboard"
                    };
                    self.toast_done(el, msg.to_string(), !d.copy_failed);
                }
                Outcome::SensitiveShare(p, hits) => {
                    self.confirm_dispatch_share(el, d.img, p, hits);
                }
                Outcome::Shared(link, path) => {
                    crate::share::record(path.clone(), &link);
                    self.rebuild_menu();
                    let msg = if d.copy_failed {
                        format!("Shared, but copying the link failed: {}", link.url)
                    } else {
                        format!("Link copied — {}", link.note())
                    };
                    self.toast_done(el, msg, !d.copy_failed);
                }
                Outcome::TextCopied(n) => {
                    let msg = if d.copy_failed {
                        format!("Read {n} chars, but copying them failed")
                    } else {
                        format!("Copied {n} chars")
                    };
                    self.toast_done(el, msg, !d.copy_failed);
                }
                Outcome::NoText => {
                    self.toast_done(el, "No text found".to_string(), false);
                }
            },
            Err(e) => self.toast_done(el, format!("Failed: {e}"), false),
        }

    }

    pub(super) fn on_update_install(&mut self, el: &ActiveEventLoop, res: Result<PathBuf, String>) {
match res {
                Ok(app) => {
                    match update::relaunch(&app) {
                        Ok(()) => el.exit(),
                        // a failed relaunch that still exits strands the
                        // user with no running app and no explanation —
                        // keep this instance alive and say a manual
                        // restart is needed instead
                        Err(e) => {
                            log::warn!("relaunch after update: {e:#}");
                            self.toast_done(
                                el,
                                "Update installed — restart Quickshort to use it".to_string(),
                                false,
                            );
                        }
                    }
                }
                Err(e) => self.toast_done(el, format!("Update failed: {e}"), false),
            }
    }

    pub(super) fn on_update_check(&mut self, el: &ActiveEventLoop, res: Result<Option<Release>, String>, manual: bool) {
match res {
                Ok(Some(rel)) => {
                    let v = rel.version.clone();
                    self.pending_update = Some(rel);
                    if let Some(s) = &mut self.settings {
                        s.set_update(Some(v.clone()));
                    }
                    self.rebuild_menu();
                    self.toast_done(el, format!("v{v} available — Update from the menu"), true);
                }
                Ok(None) => {
                    if let Some(s) = &mut self.settings {
                        s.set_update(None);
                    }
                    if manual {
                        self.toast_done(el, "You're up to date".to_string(), true);
                    }
                }
                Err(e) => {
                    if manual {
                        self.toast_done(el, format!("Update check failed: {e}"), false);
                    } else {
                        log::warn!("update check: {e}");
                    }
                }
            }
    }

    /// Hit GitHub Releases on a worker; `manual` shows a busy toast now and
    /// an "up to date" toast later.
    pub(super) fn check_updates(&mut self, el: &ActiveEventLoop, manual: bool) {
        // `el` is only used by the non-Linux toast path; keep the parameter
        // used on Linux so the build stays warning-free.
        #[cfg(target_os = "linux")]
        let _ = el;
        let before = self.cfg.clone();
        self.cfg.last_update_check = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.cfg.save_changes(&before);
        #[cfg(not(target_os = "linux"))]
        if manual && self.toast.is_none() {
            if let Ok(t) = Toast::open(
                el,
                "Checking for updates…",
                self.cfg.accent_rgb(),
                &self.cfg.popup_pos,
                self.proxy.clone(),
            ) {
                self.toast = Some(t);
            }
        }
        #[cfg(target_os = "linux")]
        if manual {
            crate::linux_notify::send("Checking for updates…", true);
        }
        let px = self.proxy.clone();
        std::thread::spawn(move || {
            let _ = px.send_event(HostEvent::UpdateCheck {
                res: update::check().map_err(|e| format!("{e:#}")),
                manual,
            });
        });
    }

    /// Download + swap the pending release on a worker.
    pub(super) fn install_update(&mut self, el: &ActiveEventLoop, rel: Release) {
        // `el` is only used by the non-Linux toast path.
        #[cfg(target_os = "linux")]
        let _ = el;
        #[cfg(not(target_os = "linux"))]
        if self.toast.is_none() {
            let msg = format!("Updating to v{}…", rel.version);
            if let Ok(t) = Toast::open(el, &msg, self.cfg.accent_rgb(), &self.cfg.popup_pos, self.proxy.clone()) {
                self.toast = Some(t);
            }
        }
        #[cfg(target_os = "linux")]
        crate::linux_notify::send(&format!("Updating to v{}…", rel.version), true);
        let px = self.proxy.clone();
        std::thread::spawn(move || {
            let _ = px.send_event(HostEvent::UpdateInstall(
                update::install(&rel).map_err(|e| format!("{e:#}")),
            ));
        });
    }

    /// Post-capture feedback: the quick-access card with the thumbnail
    /// and its actions. Pure confirmations (copy/OCR/errors) go through
    /// toast_done instead — there is nothing left to act on.
    pub(super) fn land_shot(&mut self, el: &ActiveEventLoop, img: image::RgbaImage, path: Option<PathBuf>, msg: &str) {
        self.toast = None;
        self.open_card(el, img, msg, path);
    }

    /// A capture that is on disk — from Save, or Done (`copied`: already on
    /// the clipboard).
    pub(super) fn land_saved(
        &mut self,
        el: &ActiveEventLoop,
        img: image::RgbaImage,
        p: PathBuf,
        copied: bool,
        mut copy_failed: bool,
    ) {
        self.card = None;
        self.toast = None;
        self.rebuild_menu();
        let name = file_label(&p);
        let failed = format!("Copy failed — saved {name}");
        match self.cfg.after_capture() {
            AfterCapture::Editor => actions::open_editor(&p),
            AfterCapture::Copy => {
                if !copied && !self.cfg.copy_after_save {
                    copy_failed = !actions::copy_image(&img, false);
                }
                let msg = if copy_failed { failed } else { "Copied to clipboard".to_string() };
                self.toast_done(el, msg, !copy_failed);
                return;
            }
            AfterCapture::Shelf => {}
        }
        let msg = if copy_failed {
            failed
        } else if copied {
            format!("Copied · saved {name}")
        } else {
            format!("Saved {name}")
        };
        self.land_shot(el, img, Some(p), &msg);
    }

    /// Mirror a finished action into the toast (opened for OCR; lazily
    /// created for failures so errors are visible even for fast actions).
    pub(super) fn toast_done(&mut self, el: &ActiveEventLoop, msg: String, ok: bool) {
        #[cfg(target_os = "linux")]
        {
            let _ = el;
            self.toast = None;
            crate::linux_notify::send(&msg, ok);
        }
        #[cfg(not(target_os = "linux"))]
        match &mut self.toast {
            Some(t) => t.done(msg, ok),
            None => match Toast::open(el, &msg, self.cfg.accent_rgb(), &self.cfg.popup_pos, self.proxy.clone()) {
                Ok(mut t) => {
                    t.done(msg, ok);
                    self.toast = Some(t);
                }
                Err(e) => log::warn!("toast: {e:#}"),
            },
        }
    }

    /// A button on a capture notification. The file may have been moved or
    /// deleted since the notification was posted.
    #[cfg(target_os = "linux")]
    pub(super) fn on_notify_action(&mut self, el: &ActiveEventLoop, action: &str, capture: PathBuf) {
        if !capture.exists() {
            let msg = format!("{} is no longer there", file_label(&capture));
            self.toast_done(el, msg, false);
            return;
        }
        let px = self.proxy.clone();
        match action {
            "default" if actions::is_video(&capture) => actions::open_path(&capture),
            "default" | "trim" => actions::open_editor(&capture),
            "reveal" => {
                if let Some(dir) = capture.parent() {
                    actions::open_path(dir);
                }
            }
            "pin" => {
                let pin = image::open(&capture)
                    .map_err(anyhow::Error::from)
                    .and_then(|i| crate::pin::Pin::open(el, &i.to_rgba8(), px));
                match pin {
                    Ok(p) => {
                        self.pins.push(p);
                        self.rebuild_menu();
                    }
                    Err(e) => self.toast_done(el, format!("Pin failed: {e}"), false),
                }
            }
            "share" => {
                crate::linux_notify::send_progress("Publishing link…");
                let sm = self
                    .share
                    .get_or_insert_with(crate::share::ShareManager::new)
                    .clone();
                let lang = self.cfg.ocr_lang.clone();
                std::thread::spawn(move || {
                    let res = actions::share_file(capture, &sm, &lang).map_err(|e| e.to_string());
                    let _ = px.send_event(HostEvent::Done(res));
                });
            }
            "beautify" => {
                std::thread::spawn(move || {
                    let res = actions::beautify_file(&capture)
                        .map(|(dest, copied)| {
                            let head = if copied { "Copied" } else { "Copy failed" };
                            (format!("{head} · saved {}", file_label(&dest)), Some(dest))
                        })
                        .map_err(|e| format!("Beautify failed: {e:#}"));
                    let _ = px.send_event(HostEvent::Announce(res));
                });
            }
            "copyfile" => {
                std::thread::spawn(move || {
                    let res = if actions::copy_file(&capture, false) {
                        Ok(("Video copied to clipboard".to_string(), None))
                    } else {
                        Err("Could not copy the video file".to_string())
                    };
                    let _ = px.send_event(HostEvent::Announce(res));
                });
            }
            other => log::warn!("unknown notification action {other}"),
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn on_announce(&mut self, res: Result<(String, Option<PathBuf>), String>) {
        match res {
            Ok((msg, Some(path))) => {
                self.rebuild_menu();
                crate::linux_notify::send_capture(&msg, &path);
            }
            Ok((msg, None)) => crate::linux_notify::send(&msg, true),
            Err(e) => crate::linux_notify::send(&e, false),
        }
    }

    /// Safe Share for a `Done`/`Action::Share` dispatch: warn, then share
    /// the redacted or original image on a worker — the result re-enters
    /// as `Done(Shared)` so the ledger and toast stay in one place.
    pub(super) fn confirm_dispatch_share(
        &mut self,
        el: &ActiveEventLoop,
        img: image::RgbaImage,
        path: PathBuf,
        hits: Vec<crate::safe_share::Hit>,
    ) {
        use crate::safe_share::Choice;
        match crate::safe_share::confirm(&hits) {
            Choice::Cancel => {
                self.toast_done(el, "Share cancelled".to_string(), false);
            }
            choice => {
                let sm = self
                    .share
                    .get_or_insert_with(crate::share::ShareManager::new)
                    .clone();
                let px = self.proxy.clone();
                std::thread::spawn(move || {
                    let mut img = img;
                    if choice == Choice::Redact {
                        crate::safe_share::cover(&mut img, &hits);
                    }
                    let res = sm
                        .share(&img)
                        .map(|link| {
                            let copy_failed = !actions::copy_text(&link.url, false);
                            Dispatch {
                                outcome: Outcome::Shared(link, path),
                                img,
                                copy_failed,
                            }
                        })
                        .map_err(|e| e.to_string());
                    let _ = px.send_event(HostEvent::Done(res));
                });
            }
        }
    }

    /// Safe Share for a card share: the scan already ran on the worker;
    /// the dialog decides which image goes up. `QuickShare` keeps the
    /// card notify + ledger entry.
    pub(super) fn on_share_gate(
        &mut self,
        img: image::RgbaImage,
        hits: Vec<crate::safe_share::Hit>,
    ) {
        use crate::safe_share::Choice;
        match crate::safe_share::confirm(&hits) {
            Choice::Cancel => {
                if let Some(c) = &mut self.card {
                    c.set_sharing(false);
                    c.notify("Share cancelled");
                }
            }
            choice => {
                let sm = self
                    .share
                    .get_or_insert_with(crate::share::ShareManager::new)
                    .clone();
                let px = self.proxy.clone();
                std::thread::spawn(move || {
                    let mut img = img;
                    if choice == Choice::Redact {
                        crate::safe_share::cover(&mut img, &hits);
                    }
                    let res = sm.share(&img).map_err(|e| e.to_string());
                    let _ = px.send_event(HostEvent::QuickShare(res));
                });
            }
        }
    }

    /// Kill a live share link off-thread. The ledger entry drops once the
    /// service confirms the image is gone (`on_revoke_done`).
    pub(super) fn revoke(
        &mut self,
        _el: &ActiveEventLoop,
        e: crate::share::ShareEntry,
    ) {
        let sm = self
            .share
            .get_or_insert_with(crate::share::ShareManager::new)
            .clone();
        let px = self.proxy.clone();
        std::thread::spawn(move || {
            let res = sm.revoke(&e).map_err(|err| format!("{err:#}"));
            let _ = px.send_event(HostEvent::RevokeDone(res, e));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::RecOutcome;

    fn done() -> Result<RecOutcome, String> {
        Ok(RecOutcome::Done(image::RgbaImage::new(1, 1), PathBuf::from("a.mp4"), 1))
    }

    fn failed() -> Result<RecOutcome, String> {
        Err("write frame to ffmpeg".into())
    }

    #[test]
    fn current_failure_closes_the_bar() {
        assert_eq!(rec_done_step(Some(1), 1, &failed()), RecDoneStep::Failed);
    }

    #[test]
    fn stale_completion_leaves_the_newer_session_alone() {
        let cancelled = Ok(RecOutcome::Cancelled);
        for res in [failed(), done(), cancelled] {
            assert_eq!(rec_done_step(Some(2), 1, &res), RecDoneStep::Ignore);
        }
    }

    #[test]
    fn retry_after_a_failure_completes_normally() {
        // gen 1 fails and clears the session, gen 2 is the retry
        assert_eq!(rec_done_step(Some(1), 1, &failed()), RecDoneStep::Failed);
        assert_eq!(rec_done_step(Some(2), 2, &done()), RecDoneStep::Saved);
    }

    #[test]
    fn completion_after_stop_still_reports() {
        assert_eq!(rec_done_step(None, 1, &done()), RecDoneStep::Saved);
        assert_eq!(rec_done_step(None, 1, &failed()), RecDoneStep::Failed);
    }

    #[test]
    fn only_the_live_session_reports_a_discard() {
        let cancelled = Ok(RecOutcome::Cancelled);
        assert_eq!(rec_done_step(Some(1), 1, &cancelled), RecDoneStep::Discarded);
        assert_eq!(rec_done_step(None, 1, &cancelled), RecDoneStep::Ignore);
    }

    /// Stands in for `RecState`, whose bar needs a live event loop.
    struct Session {
        gen: u64,
        /// held only so the test can see the session being dropped
        _bar: std::rc::Rc<()>,
    }

    fn session(gen: u64) -> (Option<Session>, std::rc::Weak<()>) {
        let owned = std::rc::Rc::new(());
        let alive = std::rc::Rc::downgrade(&owned);
        (Some(Session { gen, _bar: owned }), alive)
    }

    #[test]
    fn a_finished_recording_closes_its_bar_but_not_a_newer_one() {
        // the capture source can die with no Stop click to drop the bar
        let (mut slot, first) = session(1);
        assert_eq!(settle_rec(&mut slot, |s| s.gen, 1, false, &done()), RecDoneStep::Saved);
        assert!(slot.is_none() && first.upgrade().is_none());

        let (mut slot, newer) = session(2);
        assert_eq!(settle_rec(&mut slot, |s| s.gen, 1, false, &done()), RecDoneStep::Ignore);
        assert!(slot.is_some() && newer.upgrade().is_some());
    }

    #[test]
    fn current_failure_drops_the_session_and_a_retry_keeps_its_own() {
        let (mut slot, first) = session(1);
        assert_eq!(settle_rec(&mut slot, |s| s.gen, 1, false, &failed()), RecDoneStep::Failed);
        assert!(slot.is_none() && first.upgrade().is_none());

        let (mut slot, retry) = session(2);
        // a late report from the failed worker must not close the retry
        assert_eq!(settle_rec(&mut slot, |s| s.gen, 1, false, &failed()), RecDoneStep::Ignore);
        assert!(slot.is_some() && retry.upgrade().is_some());
    }

    #[test]
    fn a_stopped_take_finishing_during_a_new_one_reports_without_closing_it() {
        let cancelled = Ok(RecOutcome::Cancelled);
        for res in [done(), failed()] {
            let (mut slot, newer) = session(2);
            assert_eq!(settle_rec(&mut slot, |s| s.gen, 1, true, &res), RecDoneStep::Background);
            assert!(slot.is_some() && newer.upgrade().is_some());
        }
        let (mut slot, newer) = session(2);
        assert_eq!(settle_rec(&mut slot, |s| s.gen, 1, true, &cancelled), RecDoneStep::Ignore);
        assert!(slot.is_some() && newer.upgrade().is_some());
    }

    #[test]
    fn a_stopped_take_with_no_newer_session_reports_normally() {
        let mut slot: Option<Session> = None;
        assert_eq!(settle_rec(&mut slot, |s| s.gen, 1, true, &done()), RecDoneStep::Saved);
    }
}
