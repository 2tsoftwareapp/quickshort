//! macOS overlay specifics. `Fullscreen::Borderless` would transition each
//! window into a *new Space* — useless for a screen-region picker. Instead a
//! plain borderless window is stretched over the monitor and lifted above the
//! menu bar via NSWindow level.

use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplication, NSRunningApplication, NSScreen, NSScreenSaverWindowLevel, NSView, NSWindow,
    NSWindowCollectionBehavior, NSWorkspace,
};
use objc2_foundation::NSString;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::monitor::MonitorHandle;
use winit::platform::macos::MonitorHandleExtMacOS;
use winit::window::Window;

pub fn prepare_overlay_window(win: &Window, m: &MonitorHandle) {
    let Ok(handle) = win.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(h) = handle.as_raw() else {
        return;
    };
    let ns_view: &NSView = unsafe { &*(h.ns_view.as_ptr() as *const NSView) };
    let Some(ns_win) = ns_view.window() else {
        return;
    };
    let ns_win: &NSWindow = &ns_win;

    // The app runs as an accessory (LSUIElement menu-bar agent), so it
    // is never the active application when the hotkey fires — and key
    // windows only exist for the active application. Without this the
    // overlay renders but every keystroke (Esc, action keys, undo) is
    // delivered to whatever app was focused before. `with_active` and
    // user-attention requests cannot cross that line; only activating
    // the application can. `activate` needs macOS 14 — the deployment
    // target exactly. The frontmost app is remembered first so
    // `yield_activation` can hand focus back when the overlay closes.
    if let Some(mtm) = MainThreadMarker::new() {
        // One window spawns per monitor: only the first capture is the
        // user's app — by the second, we are already frontmost, and a
        // None must not clobber the real capture.
        let prev = NSWorkspace::sharedWorkspace()
            .frontmostApplication()
            .filter(|app| {
                app.bundleIdentifier()
                    .is_none_or(|id| id.to_string() != "ai.quickshort")
            });
        if let Some(app) = prev {
            *PREV_FRONTMOST.lock().unwrap() = Some(app);
        }
        NSApplication::sharedApplication(mtm).activate();
    }

    ns_win.setLevel(NSScreenSaverWindowLevel);
    ns_win.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary,
    );
    ns_win.setHasShadow(false);

    // Snap the frame to the matching NSScreen rect (AppKit coords, bottom-left
    // origin) so the window covers the menu bar as well.
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    for screen in NSScreen::screens(mtm).iter() {
        let desc = screen.deviceDescription();
        let key = NSString::from_str("NSScreenNumber");
        let id = desc.objectForKey(&key).and_then(|o| {
            o.downcast_ref::<objc2_foundation::NSNumber>()
                .map(|n| n.as_u32())
        });
        if id == Some(m.native_id()) {
            ns_win.setFrame_display(screen.frame(), true);
            break;
        }
    }
}

/// The app that was frontmost when the overlay activated ours — the
/// one the user was working in and expects keystrokes to return to.
static PREV_FRONTMOST: std::sync::Mutex<Option<objc2::rc::Retained<NSRunningApplication>>> =
    std::sync::Mutex::new(None);

/// Hand activation back after the overlay closes — see the `activate`
/// call in `prepare_overlay_window`. `NSApplication::deactivate` only
/// *offers* to resign activation and keeps the windowless agent in
/// front in practice, so the previously frontmost app is re-activated
/// explicitly; without this every keystroke after a capture falls into
/// the void until the user clicks their own window.
pub fn yield_activation() {
    let prev = PREV_FRONTMOST.lock().unwrap().take();
    if let Some(app) = prev {
        app.activateWithOptions(objc2_app_kit::NSApplicationActivationOptions::empty());
    }
}

/// (reduce transparency, increase contrast, reduce motion) from the
/// system-wide accessibility display settings — read once at overlay
/// spawn; the session is short enough that live updates don't matter.
pub fn display_a11y() -> (bool, bool, bool) {
    let ws = NSWorkspace::sharedWorkspace();
    (
        ws.accessibilityDisplayShouldReduceTransparency(),
        ws.accessibilityDisplayShouldIncreaseContrast(),
        ws.accessibilityDisplayShouldReduceMotion(),
    )
}
