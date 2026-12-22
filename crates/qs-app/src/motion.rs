//! Popup motion: a short rise-and-fade on the way in, a fade on the way
//! out. AppKit drives the animation, so it stays smooth while the main
//! thread is busy. Other platforms show and hide popups without it.

use winit::window::Window;

/// How far below its resting place a popup starts, logical px.
#[cfg(target_os = "macos")]
const RISE: f64 = 8.0;

/// The user asked the OS to reduce motion: nothing may travel. Read on
/// every use so a change applies without a restart.
pub fn reduced() -> bool {
    #[cfg(target_os = "macos")]
    {
        objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Fraction of the remaining distance an eased value covers in `dt`
/// seconds — the same speed at any frame rate.
pub fn ease_step(dt: f64) -> f64 {
    // a long idle gap must not turn the first frame into a jump
    1.0 - (-dt.clamp(0.0, 1.0 / 30.0) / 0.045).exp()
}

#[cfg(target_os = "macos")]
fn ns_window(win: &Window) -> Option<objc2::rc::Retained<objc2_app_kit::NSWindow>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::AppKit(h) = win.window_handle().ok()?.as_raw() else {
        return None;
    };
    // SAFETY: winit's AppKit handle is a live NSView for as long as `win`
    let view: &objc2_app_kit::NSView = unsafe { &*(h.ns_view.as_ptr() as *const _) };
    view.window()
}

#[cfg(target_os = "macos")]
fn animate(secs: f64, change: impl Fn() + 'static) {
    use objc2_app_kit::NSAnimationContext;
    let block = block2::RcBlock::new(move |ctx: std::ptr::NonNull<NSAnimationContext>| {
        // SAFETY: AppKit passes the current context, valid for this call
        unsafe { ctx.as_ref() }.setDuration(secs);
        change();
    });
    NSAnimationContext::runAnimationGroup(&block);
}

/// Make the window invisible before its first frame is rendered.
pub fn prepare(win: &Window) {
    #[cfg(target_os = "macos")]
    if let Some(w) = ns_window(win) {
        w.setAlphaValue(0.0);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = win;
}

/// Reveal a prepared window, once its first frame is on screen.
pub fn enter(win: &Window) {
    #[cfg(target_os = "macos")]
    if let Some(w) = ns_window(win) {
        use objc2_app_kit::NSAnimatablePropertyContainer;
        let rest = w.frame();
        if !reduced() {
            let mut from = rest;
            // AppKit's origin is bottom-left: lower y is further down
            from.origin.y -= RISE;
            w.setFrame_display(from, false);
        }
        let secs = qs_theme::motion::SLOW / 1000.0;
        animate(secs, move || {
            let a = w.animator();
            a.setAlphaValue(1.0);
            a.setFrame_display(rest, true);
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = win;
}

/// Fade to `alpha`. A fade is not travel, so reduced motion keeps it.
#[cfg(target_os = "macos")]
pub fn fade(win: &Window, alpha: f64) {
    use objc2_app_kit::NSAnimatablePropertyContainer;
    if let Some(w) = ns_window(win) {
        let secs = qs_theme::motion::FAST / 1000.0;
        animate(secs, move || w.animator().setAlphaValue(alpha));
    }
}

/// How long [`fade`] takes, plus a frame of slack before dropping a window.
#[cfg(target_os = "macos")]
pub const EXIT: std::time::Duration = std::time::Duration::from_millis(140);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_does_not_depend_on_frame_rate() {
        // two 8 ms frames land where one 16 ms frame does
        let two = 1.0 - (1.0 - ease_step(0.008)).powi(2);
        assert!((two - ease_step(0.016)).abs() < 1e-9);
    }

    #[test]
    fn a_stalled_frame_cannot_jump_to_the_end() {
        assert!(ease_step(5.0) < 0.6);
    }
}
