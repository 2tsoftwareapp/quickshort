//! Platform capture backends. Each OS connects straight to its native API:
//! Windows = GDI, macOS = ScreenCaptureKit, Linux/X11 = xcb (x11rb),
//! Linux/Wayland = xdg-desktop-portal (+ wlr-layer-shell for the overlay).

use anyhow::{Context, Result};
use qs_core::{CapturedFrame, Rect};
use std::sync::atomic::{AtomicBool, Ordering};

/// Set while a recording wants every Quickshort window out of the
/// frames (#125). Read by backends that support per-window exclusion
/// (macOS SCK filter, Windows display affinity); still captures are
/// unaffected — the flag only lives for the recording's duration.
static EXCLUDE_OWN_WINDOWS: AtomicBool = AtomicBool::new(false);

// Only macOS reads it per-grab; Windows consumes the flag eagerly via
// display affinity inside begin_/end_excluding_own.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn exclude_own() -> bool {
    EXCLUDE_OWN_WINDOWS.load(Ordering::Acquire)
}

/// Recording start: ask backends to hide our windows from the frames.
/// Windows applies it eagerly to the HWNDs that exist now (a toast
/// created mid-recording is a known gap); macOS re-reads the flag on
/// every grab, so windows appearing later are excluded too.
pub(crate) fn begin_excluding_own() {
    EXCLUDE_OWN_WINDOWS.store(true, Ordering::Release);
    #[cfg(target_os = "windows")]
    windows::apply_display_affinity(true);
}

/// Recording end: back to capturing everything.
pub(crate) fn end_excluding_own() {
    EXCLUDE_OWN_WINDOWS.store(false, Ordering::Release);
    #[cfg(target_os = "windows")]
    windows::apply_display_affinity(false);
}

/// Whether the running recording wants click highlights drawn (#127).
/// macOS reads it per grab (SCK `showsMouseClicks`, 15.0+); other
/// platforms don't have a native equivalent yet and ignore it.
static SHOW_CLICKS: AtomicBool = AtomicBool::new(false);

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn show_clicks() -> bool {
    SHOW_CLICKS.load(Ordering::Acquire)
}

/// Recording streams set/clear this around their lifetime.
pub fn set_show_clicks(on: bool) {
    SHOW_CLICKS.store(on, Ordering::Release);
}

pub mod bubble;
pub mod cam;
pub mod os_snap;
pub mod sysaudio;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
mod poll;
#[cfg(target_os = "windows")]
mod windows;

/// Capture every monitor's raw pixels together with its virtual-space geometry.
/// Sync: `session()` hands out a closure borrowing `&self` that must be
/// Send for the scroll-capture poll thread.
pub trait ScreenCapture: Sync {
    fn capture_all(&self) -> Result<Vec<CapturedFrame>>;

    /// Cheap capability check for the backend router — is this backend
    /// even plausible on the running system (protocol exported, service
    /// owned, tool installed)? No pixel work; `true` means "worth
    /// grabbing with". Backends that can't know cheaply return the
    /// default.
    fn probe(&self) -> bool {
        true
    }

    /// Repeated grabs over one backend session — the scroll stitcher polls
    /// several times a second, and on xdg-desktop-portal each `capture_all`
    /// would re-run the consent flow. Default: re-grab every call.
    fn session(&self) -> Result<Box<dyn FnMut() -> Result<Vec<CapturedFrame>> + Send + '_>> {
        Ok(Box::new(|| self.capture_all()))
    }

    /// The monitor frame overlapping `sel` the most — the recording loop
    /// calls this every tick, so backends may capture just that display
    /// instead of the whole set.
    fn capture_monitor(&self, sel: Rect) -> Result<CapturedFrame> {
        self.capture_all()?
            .into_iter()
            .max_by_key(|f| {
                sel.intersection(&f.geometry.logical_rect())
                    .map(|r| r.w as i64 * r.h as i64)
                    .unwrap_or(0)
            })
            .context("no monitor overlaps the selection")
    }
}

/// Process-wide platform init — must run before both capture and the overlay
/// (Windows DPI awareness changes the monitor geometry winit reports).
pub fn platform_init() {
    #[cfg(target_os = "windows")]
    windows::enable_dpi_awareness();
}

/// Live one-monitor screencast — a PipeWire push stream on Wayland, a
/// re-capture polling loop where the OS has no push API wired in.
#[cfg(target_os = "linux")]
pub use linux::live::{record_start, LiveStream};
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub use poll::{record_start, PollStream};

/// Pick the right backend for the current platform/session.
pub fn backend() -> Result<Box<dyn ScreenCapture>> {
    #[cfg(target_os = "linux")]
    {
        linux::backend()
    }
    #[cfg(target_os = "windows")]
    {
        Ok(Box::new(windows::GdiCapture))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(macos::ScreenCaptureKit))
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        anyhow::bail!("unsupported platform")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn exclusion_flag_lives_only_for_the_recording() {
        assert!(!crate::exclude_own());
        crate::begin_excluding_own();
        assert!(crate::exclude_own());
        crate::end_excluding_own();
        assert!(!crate::exclude_own());
    }

    /// Live capture — needs Screen Recording permission for the test host:
    /// `cargo test -p qs-capture -- --ignored`
    #[test]
    #[ignore]
    fn live_capture_is_physical_res() {
        let frames = crate::backend().unwrap().capture_all().unwrap();
        assert!(!frames.is_empty());
        for f in &frames {
            let g = &f.geometry;
            log::info!(
                "display: {}x{} logical, {}x{} px, scale {}",
                g.size.w,
                g.size.h,
                f.pixels.width(),
                f.pixels.height(),
                g.scale
            );
            let expected = g.size.w as f64 * g.scale;
            assert!(
                (f.pixels.width() as f64 - expected).abs() <= 2.0,
                "captured {} px for {} logical @ {}",
                f.pixels.width(),
                g.size.w,
                g.scale
            );
        }
        // stitched output keeps physical res: a 200x100 logical selection on
        // the first monitor comes out at *its* pixel scale
        let g = frames[0].geometry;
        let sel = qs_core::Rect::new(g.origin.x + 10, g.origin.y + 10, 200, 100);
        let (img, s) = qs_core::stitch(&frames, sel).unwrap();
        log::info!(
            "stitch: 200x100 logical -> {}x{} px (scale {})",
            img.width(),
            img.height(),
            s
        );
        assert_eq!(img.width(), (200.0 * s).round() as u32);
    }
}
