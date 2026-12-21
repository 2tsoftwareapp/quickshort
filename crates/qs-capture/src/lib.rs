//! Platform capture backends. Each OS connects straight to its native API:
//! Windows = GDI, macOS = ScreenCaptureKit, Linux/X11 = xcb (x11rb),
//! Linux/Wayland = xdg-desktop-portal (+ wlr-layer-shell for the overlay).

use anyhow::{Context, Result};
use qs_core::{CapturedFrame, Rect};

/// Per-recording capture behavior, threaded explicitly from the caller
/// into stream creation — the replacement for the hidden globals that
/// used to couple qs-app to the backends. Each backend applies what its
/// platform can: macOS re-reads its copy on every grab (windows appearing
/// mid-recording are excluded too); Windows consumes exclusion eagerly
/// via display affinity at stream start (a toast created mid-recording
/// is a known gap); Linux has no native equivalent for either yet and
/// ignores them.
#[derive(Clone, Copy, Debug, Default)]
pub struct CaptureOptions {
    /// Keep every Quickshort window out of the frames (#125) — the RecStop
    /// card, toasts and popups must not land in the video.
    pub exclude_own_windows: bool,
    /// Draw a ring at each click while recording (#127) — macOS 15+ only.
    pub show_clicks: bool,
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

/// Pick the right backend for the current platform/session — still
/// captures use this: default options, nothing excluded.
pub fn backend() -> Result<Box<dyn ScreenCapture>> {
    backend_with(CaptureOptions::default())
}

/// Backend carrying a recording's explicit options. Only macOS reads
/// them per grab; Windows exclusion is eager (applied at stream start,
/// not here) and Linux ignores both — see `CaptureOptions`.
pub fn backend_with(opts: CaptureOptions) -> Result<Box<dyn ScreenCapture>> {
    #[cfg(target_os = "linux")]
    {
        let _ = opts;
        linux::backend()
    }
    #[cfg(target_os = "windows")]
    {
        let _ = opts;
        Ok(Box::new(windows::GdiCapture))
    }
    #[cfg(target_os = "macos")]
    {
        Ok(Box::new(macos::ScreenCaptureKit { opts }))
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        anyhow::bail!("unsupported platform")
    }
}

#[cfg(test)]
mod tests {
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
