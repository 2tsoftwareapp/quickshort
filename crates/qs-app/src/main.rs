//! quickshort — region screenshot tool.
//!
//! `quickshort`            resident tray app (menu + global hotkey)
//! `quickshort --capture`  one-shot: capture -> overlay -> action -> exit

// GUI subsystem on Windows — no console window when launched from Explorer,
// the Start Menu, or the installer "Launch" checkbox.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod a11y;
mod actions;
mod audiodev;
mod cli;
mod cli_doc;
mod cli_ops;
mod frontmost;
mod config;
mod diag;
mod evidence;
mod gdrive;
mod host;
mod http;
#[cfg(target_os = "linux")]
mod hotkey_linux;
#[cfg(target_os = "linux")]
mod ipc_linux;
#[cfg(target_os = "linux")]
mod linux_notify;
mod keyhud;
mod oneshot;
mod mcp;
mod dest;
mod destsecret;
mod macperm;
mod meter;
mod motion;
mod pin;
mod quick_access;
mod record;
mod safe_share;
mod recstop;
mod report;
mod scroll;
mod settings;
mod sweep;
mod share;
mod share_crypto;
mod to_doc;
mod toast;
mod tray;
mod ui;
mod update;
mod widgets;

use actions::SaveTarget;
use anyhow::{Context, Result};

/// quickshort [--capture|--capture-full] [--delay SECS] [--out FILE.png]
struct Args {
    capture_now: bool,
    /// stitch the whole virtual screen and save — no overlay
    capture_full: bool,
    settings_only: bool,
    toast_demo: bool,
    card_demo: bool,
    recstop_demo: bool,
    pin_demo: bool,
    /// `quickshort pin FILE` — float an existing image
    pin_file: Option<std::path::PathBuf>,
    overlay_demo: bool,
    delay_secs: f64,
    out: Option<std::path::PathBuf>,
}

fn parse_args() -> Result<Args> {
    let mut args = Args {
        capture_now: false,
        capture_full: false,
        settings_only: false,
        toast_demo: false,
        card_demo: false,
        recstop_demo: false,
        pin_demo: false,
        pin_file: None,
        overlay_demo: false,
        delay_secs: 0.0,
        out: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--capture" => args.capture_now = true,
            "--capture-full" => args.capture_full = true,
            "--settings" | "settings" => args.settings_only = true,
            "pin" => {
                args.pin_file = Some(std::path::PathBuf::from(
                    it.next().context("pin needs a FILE")?,
                ));
            }
            "--toast" => args.toast_demo = true,
            "--card" => args.card_demo = true,
            "--recstop" => args.recstop_demo = true,
            "--pin" => args.pin_demo = true,
            "--overlay" => args.overlay_demo = true,
            "--delay" => {
                let v = it.next().context("--delay needs SECS")?;
                args.delay_secs = v.parse().context("--delay: not a number")?;
            }
            "--out" => {
                args.out = Some(std::path::PathBuf::from(
                    it.next().context("--out needs FILE.png")?,
                ));
            }
            "-h" | "--help" => {
                println!("{}", cli::USAGE);
                std::process::exit(0);
            }
            other => anyhow::bail!("unknown arg {other:?} (see --help)"),
        }
    }
    Ok(args)
}

fn main() -> Result<()> {
    qs_platform::init_log();
    // `quickshort report <dir> …` is pure CLI — no window, no event loop.
    let argv: Vec<String> = std::env::args().collect();
    if argv.get(1).is_some_and(|a| a == "report") {
        return report::run(&argv[2..]);
    }
    // Headless automation subcommands (#86) — still before platform_init:
    // they never open a window. `mcp` is a long-running stdio server.
    if let Some(cmd) = argv.get(1) {
        if cmd == "mcp" {
            return mcp::run();
        }
        if matches!(cmd.as_str(), "ocr" | "redact" | "share" | "capture" | "diff" | "qr" | "devices" | "dest" | "record" | "annotate" | "export" | "info" | "config" | "list" | "help" | "trim" | "gif" | "evidence" | "scroll" | "translate" | "library" | "edit" | "update") {
            return cli::run(cmd, &argv[2..]);
        }
    }
    qs_capture::platform_init();
    let args = parse_args()?;
    if args.settings_only {
        return settings::standalone();
    }
    if args.toast_demo {
        return toast::standalone();
    }
    if args.recstop_demo {
        return recstop::standalone();
    }
    if let Some(p) = &args.pin_file {
        let img = image::open(p)
            .with_context(|| format!("open {}", p.display()))?
            .to_rgba8();
        return pin::standalone(Some(img));
    }
    if args.pin_demo {
        return pin::standalone(None);
    }
    if args.overlay_demo {
        // synthetic backdrop — the point is inspecting the toolbar's
        // accessibility tree, not the pixels, so no capture grant needed
        let img = image::RgbaImage::from_fn(2560, 1440, |x, y| {
            image::Rgba([(x / 10 % 255) as u8, (y / 10 % 255) as u8, 120, 255])
        });
        let frames = vec![qs_core::CapturedFrame {
            geometry: qs_core::MonitorGeometry {
                origin: qs_core::Point::new(0, 0),
                size: qs_core::Size { w: 1280, h: 720 },
                scale: 2.0,
            },
            pixels: img,
        }];
        let bounds = qs_core::virtual_bounds(&frames);
        let cfg = config::Config::load();
        let out = qs_overlay::select_region(&frames, bounds, &cfg.overlay_prefs())?;
        log::info!("overlay demo result: {:?}", out.map(|(r, a, _)| (r, a)));
        return Ok(());
    }
    if args.card_demo {
        let img = image::RgbaImage::from_fn(800, 500, |x, y| {
            image::Rgba([(x % 255) as u8, (y % 255) as u8, 160, 255])
        });
        return quick_access::standalone(
            img,
            "Saved quickshort-demo.png",
            None,
            std::path::PathBuf::from("/tmp"),
            0x1677DF,
            false,
        );
    }
    if !(args.capture_now || args.capture_full) {
        // one resident app per user — a second launch (LaunchAgent plus a
        // manual `open`, etc.) would double-register the global hotkey and
        // stack two overlays on every press
        let Some(_guard) = app_lock()? else {
            return Ok(());
        };
        let (cfg, warnings) = config::Config::load_with_status();
        return host::run(cfg, warnings);
    }
    run_one_shot(args)
}

/// Whole-file lock in the runtime dir: released on process exit, even on
/// SIGKILL. `try_lock` is flock on Unix, LockFileEx on Windows.
fn lock_file(name: &str, busy_msg: &str) -> Result<Option<std::fs::File>> {
    let dir = dirs::runtime_dir()
        .or_else(dirs::cache_dir)
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"))
        .join("quickshort");
    std::fs::create_dir_all(&dir)?;
    let f = std::fs::File::create(dir.join(name))?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(std::fs::TryLockError::WouldBlock) => {
            log::warn!("{busy_msg}");
            Ok(None)
        }
        Err(std::fs::TryLockError::Error(e)) => Err(e.into()),
    }
}

/// Singleton for the resident tray app, held for the process lifetime.
fn app_lock() -> Result<Option<std::fs::File>> {
    lock_file("app.lock", "quickshort is already running")
}

/// Held for the duration of a capture — a second --capture while an
/// overlay is up exits quietly instead of stacking another layer.
fn capture_lock() -> Result<Option<std::fs::File>> {
    lock_file("capture.lock", "a capture is already in progress")
}

/// One-shot pipeline: capture all monitors to RAM -> overlay selection ->
/// worker-thread stitch -> action.
fn run_one_shot(args: Args) -> Result<()> {
    // Wayland desktops spawn this binary for hotkeys — hand off to the
    // resident app when it's up so post-save chrome matches macOS.
    #[cfg(target_os = "linux")]
    if args.delay_secs == 0.0 && args.out.is_none() {
        use ipc_linux::{try_delegate, Request};
        let req = if args.capture_full {
            Request::Full
        } else {
            Request::Region
        };
        if try_delegate(req) {
            return Ok(());
        }
        log::info!("relay: tray app not reachable — running one-shot capture");
    }

    // one capture at a time — a second --capture while an overlay is up
    // exits quietly instead of stacking another fullscreen layer
    let lock = capture_lock()?;
    if args.delay_secs > 0.0 {
        std::thread::sleep(std::time::Duration::from_secs_f64(args.delay_secs));
    }
    let backend = qs_capture::backend()?;
    let frames = backend.capture_all()?;
    if frames.is_empty() {
        anyhow::bail!("no monitors captured");
    }
    let bounds = qs_core::virtual_bounds(&frames);
    log::info!(
        "captured {} monitor(s), virtual bounds {}x{} at ({},{})",
        frames.len(),
        bounds.w,
        bounds.h,
        bounds.x,
        bounds.y
    );

    let cfg = config::Config::load();

    // An explicit --out is a scripted capture: it must not clobber the
    // user's clipboard, which copy_after_save would do.
    let scripted = args.out.is_some();
    let target = match args.out {
        Some(p) => SaveTarget::File(p),
        None => SaveTarget::Dir(cfg.save_dir()),
    };

    if args.capture_full {
        // no overlay: stitch the whole virtual screen and save — what
        // the compositor bindings spawn for the fullscreen hotkey. No
        // event loop needed; wait_clipboard covers copy_after_save.
        let d = actions::dispatch(actions::DispatchArgs {
            frames,
            sel: bounds,
            action: qs_overlay::Action::Save,
            annots: &[],
            target: &target,
            wait_clipboard: true,
            share: None,
            copy_after_save: cfg.copy_after_save && !scripted,
            ocr_lang: &cfg.ocr_lang,
            provenance: actions::provenance_now(qs_library::CaptureMode::Fullscreen),
        })?;
        log::info!("fullscreen saved, {:?} outcome", d.outcome);
        while actions::clipboard_held() {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if let actions::Outcome::Saved(p) = &d.outcome {
            if cfg.after_capture() == config::AfterCapture::Editor {
                actions::open_editor(p);
            }
        }
        return Ok(());
    }

    // winit permits one event loop per process, so overlay + action
    // workers + result card all share the oneshot loop; the capture
    // lock rides along and drops when the overlay closes
    oneshot::run(frames, bounds, target, &cfg, lock)
}
