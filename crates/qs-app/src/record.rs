//! Screen recording: monitor frames (PipeWire push on Wayland, re-capture
//! polling on macOS/Windows) → crop → rawvideo stdin → ffmpeg mp4. Runs on
//! a worker thread; the UI only holds the stop flag and a RecStop window.

use anyhow::{bail, Context, Result};
use image::RgbaImage;
use qs_platform::process::background_command;
use qs_core::Rect;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender, TrySendError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Recording tunables from Settings → Capture. `Default` reproduces the
/// original fixed behaviour exactly (15 fps, libx264 crf 23, native size),
/// so an upgrade with no config change records bit-for-bit the same way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RecOpts {
    pub fps: u64,
    /// libx264 quality — also the input of the hw-encoder bitrate heuristic.
    pub crf: u32,
    /// Output height cap — scaled down keeping aspect, never up.
    pub max_h: Option<u32>,
    /// Record microphone audio into the mp4 (macOS/Linux; needs the
    /// OS's mic permission for the ffmpeg child).
    pub mic: bool,
    /// Record system audio into the mp4 (Linux: the default sink's
    /// PulseAudio/PipeWire monitor source; macOS: ScreenCaptureKit
    /// audio tap over loopback PCM; Windows: needs a WASAPI-loopback
    /// path — unsupported for now).
    pub sysaudio: bool,
    /// Draw a ring at each click (macOS 15+; other platforms ignore it).
    pub clicks: bool,
    /// Composite a webcam bubble onto every frame (macOS/Linux). When
    /// the camera can't be opened the recording silently goes ahead
    /// without it.
    pub cam: Option<qs_capture::bubble::Bubble>,
    /// Bake keystroke pills bottom-center (macOS; #158).
    pub keyhud: bool,
    /// keyhud labels every key, not just modifier combos.
    pub keyhud_all: bool,
}

impl Default for RecOpts {
    fn default() -> Self {
        Self {
            fps: 15,
            crf: 23,
            max_h: None,
            mic: false,
            sysaudio: false,
            clicks: true,
            cam: None,
            keyhud: false,
            keyhud_all: false,
        }
    }
}

/// The three flags the floating control bar drives (#124): `stop`
/// finalizes, `pause` freezes the timeline, `cancel` discards the file.
#[derive(Clone)]
pub struct RecCtl {
    pub stop: Arc<AtomicBool>,
    pub pause: Arc<AtomicBool>,
    pub cancel: Arc<AtomicBool>,
}

impl RecCtl {
    pub fn new() -> Self {
        Self {
            stop: Arc::new(AtomicBool::new(false)),
            pause: Arc::new(AtomicBool::new(false)),
            cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

/// How a recording ended — `Done` carries (first cropped frame, mp4 path,
/// wall-clock seconds); `Cancelled` means the user threw the take away.
pub enum RecOutcome {
    Done(RgbaImage, PathBuf, u64),
    Cancelled,
}

/// Frames → mp4 in `dir` until `stop` or `cancel` flips. While `pause` is
/// set, captured frames are drained but not written — wallclock pts then
/// freeze-stretches the last frame, so the mp4 keeps honest duration and
/// shows a still during the pause.
pub fn run(sel: Rect, dir: &Path, ctl: RecCtl, opts: RecOpts) -> Result<RecOutcome> {
    let t0 = std::time::Instant::now();
    let live = qs_capture::record_start(
        sel,
        qs_capture::CaptureOptions {
            exclude_own_windows: true,
            show_clicks: opts.clicks,
        },
    )?;
    let crop = crop_px(sel, live.logical, live.scale);
    let enc = Encoder::spawn(dir, crop.2, crop.3, opts, ctl.cancel.clone())?;
    // Screen+Cam (#128): a `None` cam just means "no webcam reached" —
    // the recording continues bubble-free instead of failing.
    let cam = opts.cam.and_then(|_| qs_capture::cam::Cam::start(None));
    let bubble = opts.cam.filter(|_| cam.is_some());
    // Keystroke HUD (#158): a None monitor just leaves frames untouched.
    let keyhud = opts.keyhud.then(|| crate::keyhud::start(opts.keyhud_all));
    let rx = live.frames();

    let mut first = None;
    let mut last = None::<RgbaImage>;
    while !ctl.stop.load(Ordering::Relaxed) && !ctl.cancel.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(1000 / opts.fps.max(1)));
        // drain the queue so only the newest frame counts — stale frames
        // are worse than a repeat
        let mut newest = None;
        let mut capture_died = false;
        loop {
            match rx.try_recv() {
                Ok(img) => newest = Some(img),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                // the producer thread is gone for good (capture error,
                // unplugged display, revoked portal) — without this the
                // loop would stretch the last frame into a silently
                // frozen video; better to end the recording here: the
                // mp4 finishes honestly at the death point
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    capture_died = true;
                    break;
                }
            }
        }
        if capture_died {
            log::error!("capture source died mid-recording — ending at the last honest frame");
            break;
        }
        if ctl.pause.load(Ordering::Relaxed) {
            continue;
        }
        let frame = match newest {
            Some(img) => {
                let mut f = crop_frame(&img, crop);
                // a short frame would desync the rawvideo stream — ffmpeg
                // was told exactly crop.2×crop.3, so bail instead of
                // writing a corrupt packet
                if f.width() != crop.2 || f.height() != crop.3 {
                    bail!(
                        "frame is {}x{} but crop needs {}x{}",
                        f.width(),
                        f.height(),
                        crop.2,
                        crop.3
                    );
                }
                if let (Some(b), Some(c)) = (bubble, cam.as_ref().and_then(|c| c.latest())) {
                    qs_capture::bubble::draw(&mut f, &c, &b);
                }
                if let Some(h) = &keyhud {
                    crate::keyhud::draw(&mut f, h);
                }
                if first.is_none() {
                    first = Some(f.clone());
                }
                last = Some(f.clone());
                f
            }
            // no fresh frame — repeat the previous one to keep wall time
            None => match &last {
                Some(f) => f.clone(),
                None => continue,
            },
        };
        if enc.send(frame).is_err() {
            break; // encoder died — finish() below surfaces the cause
        }
    }
    drop(live); // stops the producer and joins its thread before encode-wrap
    match enc.finish()? {
        Some(path) => match first {
            Some(f) => Ok(RecOutcome::Done(f, path, t0.elapsed().as_secs().max(1))),
            None => bail!("no frames captured before stop"),
        },
        None => Ok(RecOutcome::Cancelled),
    }
}

/// The GIF a finished recording asked for: `None` when GIFs are off or the
/// recording itself failed or was cancelled.
pub type GifResult = Option<Result<PathBuf, String>>;

/// Convert `rec`'s mp4 when `want` is set. Runs on the recording worker so
/// the UI thread never waits on ffmpeg.
pub fn gif_for(rec: &Result<RecOutcome, String>, want: bool) -> GifResult {
    match rec {
        Ok(RecOutcome::Done(_, mp4, _)) if want => Some(qs_platform::video::gif(mp4, None)),
        _ => None,
    }
}

/// Audio sources that were requested but could not be used for the current
/// recording; surfaced next to the "Recording saved" message so a silent
/// video is never a surprise.
static AUDIO_DEGRADED: std::sync::Mutex<Vec<&'static str>> = std::sync::Mutex::new(Vec::new());

fn note_audio_degraded(what: &'static str) {
    if let Ok(mut v) = AUDIO_DEGRADED.lock() {
        if !v.contains(&what) {
            v.push(what);
        }
    }
}

/// " (no microphone)" style suffix for sources that dropped out; clears.
pub fn audio_note() -> String {
    let Ok(mut v) = AUDIO_DEGRADED.lock() else { return String::new() };
    let note = if v.is_empty() { String::new() } else { format!(" (no {})", v.join(", ")) };
    v.clear();
    note
}

/// Suffix for the "Recording saved" message: a failed GIF must not read as
/// a failed recording, so it is reported next to the saved mp4.
pub fn gif_note(gif: &GifResult) -> String {
    match gif {
        None => String::new(),
        Some(Ok(_)) => " + GIF".to_string(),
        Some(Err(e)) => {
            log::warn!("gif: {e}");
            format!(" (GIF failed: {e})")
        }
    }
}

/// Selection (logical) → pixel rect inside the monitor's frames.
fn crop_px(sel: Rect, mon: Rect, scale: f64) -> (u32, u32, u32, u32) {
    let i = sel
        .intersection(&mon)
        .unwrap_or(Rect::new(mon.x, mon.y, 1, 1));
    let w = ((i.w as f64 * scale) as u32).max(2) & !1;
    let h = ((i.h as f64 * scale) as u32).max(2) & !1;
    (
        ((i.x - mon.x).max(0) as f64 * scale) as u32,
        ((i.y - mon.y).max(0) as f64 * scale) as u32,
        w,
        h,
    )
}

/// Fixed-size crop — ffmpeg declared exactly (w,h), so an overhang near
/// the monitor edge shifts the origin instead of shrinking the frame.
fn crop_frame(img: &RgbaImage, (x, y, w, h): (u32, u32, u32, u32)) -> RgbaImage {
    let x = x.min(img.width().saturating_sub(w));
    let y = y.min(img.height().saturating_sub(h));
    image::imageops::crop_imm(img, x, y, w.min(img.width()), h.min(img.height())).to_image()
}

/// ffmpeg runs on a worker behind a bounded queue: the tick loop stays at
/// the tick rate and drops frames when the encode lags — wallclock input pts keep
/// the mp4's duration honest regardless.
struct Encoder {
    tx: SyncSender<RgbaImage>,
    /// `Some(path)` = saved, `None` = the take was cancelled and deleted.
    worker: JoinHandle<Result<Option<PathBuf>>>,
}

/// A hardware h264 encode path that proved itself on a test encode.
enum Hw {
    /// Drop-in replacement for the libx264 position (videotoolbox /
    /// nvenc / qsv) — same socket input, quality as a bitrate.
    Simple(&'static str),
    /// Linux VAAPI render node. Needs the device up front and a hwupload
    /// at the end of the filter chain; quality as -qp because the iHD
    /// generations commonly found on desktops (e.g. Comet Lake) only
    /// implement the CQP rate-control mode, and CQP is the one mode the
    /// VA-API spec mandates everywhere — a bitrate would fail the probe
    /// on exactly the machines VAAPI is the fallback for.
    Vaapi(PathBuf),
}

/// The mic as an ffmpeg input, per platform (#123). macOS captures it
/// through avfoundation's audio device index, Linux through a PulseAudio/
/// pipewire-pulse source; `record_mic_device` selects a non-default
/// device (ids come from `quickshort devices`). Windows captures
/// through dshow, which needs the device *name* — the empty/default
/// case resolves to the first enumerated input.
pub(crate) fn mic_input_args() -> Option<Vec<String>> {
    let dev = crate::config::Config::load().record_mic_device;
    #[cfg(target_os = "windows")]
    let dev = if dev.is_empty() {
        // dshow has no "default input" alias — use the first
        // enumerated capture device as the platform default.
        windows_audio_devices()
            .first()
            .map(|m| m.id.clone())
            .unwrap_or_default()
    } else {
        dev
    };
    mic_input_args_for(&dev)
}

/// dshow audio devices, enumerated once per session — listing spawns
/// ffmpeg, and both the probe and the per-recording meter setup ask.
#[cfg(target_os = "windows")]
fn windows_audio_devices() -> &'static [crate::audiodev::MicDevice] {
    use std::sync::OnceLock;
    static DEVS: OnceLock<Vec<crate::audiodev::MicDevice>> = OnceLock::new();
    DEVS.get_or_init(|| crate::audiodev::list_mics().unwrap_or_default())
}

/// argv for a specific mic id — split out so tests don't touch Config.
fn mic_input_args_for(device: &str) -> Option<Vec<String>> {
    let owned = |v: Vec<&str>| v.iter().map(|s| s.to_string()).collect();
    #[cfg(target_os = "macos")]
    {
        let idx = if device.is_empty() { "0" } else { device };
        Some(owned(vec!["-f", "avfoundation", "-i", &format!(":{idx}")]))
    }
    #[cfg(target_os = "linux")]
    {
        let src = if device.is_empty() { "default" } else { device };
        Some(owned(vec!["-f", "pulse", "-i", src]))
    }
    #[cfg(target_os = "windows")]
    {
        // dshow capture — the only stock-ffmpeg input device on
        // Windows. It matches devices by friendly name, so ids here
        // are the names from `quickshort devices`. Empty means the
        // caller couldn't resolve a default: no mic input.
        if device.is_empty() {
            None
        } else {
            Some(owned(vec!["-f", "dshow", "-i", &format!("audio={device}")]))
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

/// The system-audio input, per platform (#123). Linux taps the default
/// sink's monitor source — PulseAudio has always exposed one and
/// pipewire-pulse keeps the same convention, so both servers work.
/// macOS has no ffmpeg-visible system source — it gets one through the
/// SCK→TCP tap in `sysaudio_source()` instead. Windows is the weak
/// spot: ffmpeg upstream never merged a WASAPI input device, so true
/// loopback capture is impossible with stock ffmpeg. The fallback is
/// the driver's own loopback capture device — "Stereo Mix" — when the
/// machine exposes one (often disabled or absent); otherwise system
/// audio degrades off and the user gets a toast.
pub(crate) fn sysaudio_input_args() -> Option<Vec<String>> {
    #[cfg(target_os = "linux")]
    {
        Some(
            ["-f", "pulse", "-i", "default.monitor"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
        )
    }
    #[cfg(target_os = "windows")]
    {
        // No WASAPI loopback in stock ffmpeg — use "Stereo Mix" if the
        // driver publishes it as a dshow capture device.
        let mix = windows_audio_devices()
            .iter()
            .find(|m| m.label.to_ascii_lowercase().contains("stereo mix"))?;
        Some(vec![
            "-f".to_string(),
            "dshow".to_string(),
            "-i".to_string(),
            format!("audio={}", mix.id),
        ])
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        None
    }
}

/// ffmpeg argv for the macOS system-audio TCP input — pure so tests
/// can pin the shape without a live SCK stream.
#[cfg(target_os = "macos")]
fn tap_input_args(port: u16) -> Vec<String> {
    let mut a: Vec<String> = qs_capture::sysaudio::PCM_FORMAT_ARGS
        .iter()
        .map(|s| s.to_string())
        .collect();
    a.extend(["-i".to_string(), format!("tcp://127.0.0.1:{port}")]);
    a
}

/// Encoder argv + the live tap handle for the system-audio source.
/// macOS streams SCK f32 PCM over loopback TCP (the returned tap must
/// stay alive for the recording); Linux is a plain ffmpeg input with
/// no handle. `Ok(None)` = no usable source on this platform.
fn sysaudio_source() -> Result<(Vec<String>, Option<qs_capture::sysaudio::SysAudioTap>)> {
    #[cfg(target_os = "macos")]
    {
        let (tap, port) = qs_capture::sysaudio::start()
            .context("system audio tap (screen-recording permission)")?;
        Ok((tap_input_args(port), Some(tap)))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let args: Vec<String> = sysaudio_input_args()
            .map(|v| v.iter().map(|s| s.to_string()).collect())
            .unwrap_or_default();
        Ok((args, None))
    }
}

/// Can ffmpeg actually open an audio input? A denied TCC permission or
/// a missing pulse server must degrade to silent video, not fail the
/// recording — so each source is probed before it joins the argv.
fn probe_audio(input: Option<Vec<String>>) -> bool {
    match input {
        Some(input) => {
            let mut a = probe_input();
            a.extend(input.iter().cloned());
            for s in ["-t", "0.1", "-f", "null", "-"] {
                a.push(s.into());
            }
            probe_encode(&a)
        }
        None => false,
    }
}

/// The requested audio sources that would not open, for the warning before a
/// recording starts.
pub(crate) fn missing_audio(mic: bool, sysaudio: bool) -> Vec<&'static str> {
    let mut missing = Vec::new();
    if mic && !probe_mic() {
        missing.push("microphone");
    }
    if sysaudio && !probe_sysaudio() {
        missing.push("system audio");
    }
    missing
}

pub(crate) fn probe_mic() -> bool {
    // Deliberately not OnceLock-cached, unlike probe_sysaudio: mic grants
    // apply to the live process the moment the user answers the TCC
    // prompt (screen-recording grants need a restart, so the sysaudio
    // probe can never change mid-session). Caching a pre-permission
    // failure would mute the mic for the rest of the session even after
    // the user grants access.
    probe_audio(mic_input_args())
}

pub(crate) fn probe_sysaudio() -> bool {
    use std::sync::OnceLock;
    static PROBED: OnceLock<bool> = OnceLock::new();
    PROBED
        .get_or_init(|| {
            #[cfg(target_os = "macos")]
            {
                qs_capture::sysaudio::supported()
            }
            #[cfg(not(target_os = "macos"))]
            {
                probe_audio(sysaudio_input_args())
            }
        })
        .to_owned()
}

/// ffmpeg argv for the encode pipe, split out so tests can read it without
/// a live capture.
///
/// No input -r: wallclock pts stamps each packet when ffmpeg reads it, so
/// mp4 duration tracks real time no matter the feed rate; `fps=N` resamples
/// to CFR for a normal container.
fn encode_args(
    path: &Path,
    w: u32,
    h: u32,
    opts: RecOpts,
    hw: Option<&Hw>,
    audio: &[Vec<String>],
) -> Vec<String> {
    let mut vf = format!("fps={}", opts.fps);
    if let Some(max) = opts.max_h.filter(|&max| h > max) {
        // -2 = width follows the aspect ratio, rounded to even (yuv420p
        // needs even dimensions); only scales down, never up
        vf.push_str(&format!(",scale=-2:{max}"));
    }
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    if let Some(Hw::Vaapi(node)) = hw {
        a.extend(["-vaapi_device".into(), node.display().to_string()]);
    }
    for s in [
        "-use_wallclock_as_timestamps",
        "1",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-s",
    ] {
        a.push(s.into());
    }
    a.push(format!("{w}x{h}"));
    if matches!(hw, Some(Hw::Vaapi(_))) {
        // scale in software while the frames are still in system memory,
        // then upload — same result as scale_vaapi without the extra caps
        vf.push_str(",format=nv12,hwupload");
    }
    a.extend(["-i".into(), "pipe:0".into()]);
    for input in audio {
        for s in input {
            a.push(s.clone());
        }
    }
    if audio.len() == 1 {
        a.extend(["-map".into(), "0:v".into(), "-map".into(), "1:a".into()]);
    } else if audio.len() > 1 {
        // Mic + system land on one mixed AAC track — players usually
        // only play an mp4's first audio track, so separate "stems"
        // would silently drop the second source for most viewers.
        a.extend([
            "-filter_complex".into(),
            format!("[1:a][2:a]amix=inputs={}:duration=longest[a]", audio.len()),
            "-map".into(),
            "0:v".into(),
            "-map".into(),
            "[a]".into(),
        ]);
    }
    a.extend(["-vf".into(), vf]);
    match hw {
        Some(Hw::Simple(enc)) => {
            // these hw encoders speak bitrate, not crf — derive one from
            // the quality ladder: crf 18/23/28 ≈ 0.2/0.1/0.05 bits per
            // pixel per frame, floor at 1 Mbps so tiny regions stay legible
            let bpp = if opts.crf <= 20 {
                0.2
            } else if opts.crf <= 25 {
                0.1
            } else {
                0.05
            };
            let bits = (w as u64 * h as u64 * opts.fps) as f64 * bpp;
            let kbps = (bits / 1000.0).max(1000.0).round() as u64;
            for s in ["-c:v", enc, "-b:v"] {
                a.push(s.into());
            }
            a.push(format!("{kbps}k"));
        }
        Some(Hw::Vaapi(_)) => {
            // crf and qp are the same 0-51 logarithmic ladder, so the
            // quality setting carries over unchanged
            for s in ["-c:v", "h264_vaapi", "-qp"] {
                a.push(s.into());
            }
            a.push(opts.crf.to_string());
        }
        None => {
            for s in ["-c:v", "libx264", "-preset", "veryfast", "-crf"] {
                a.push(s.into());
            }
            a.push(opts.crf.to_string());
        }
    }
    for s in ["-pix_fmt", "yuv420p", "-movflags", "+faststart"] {
        a.push(s.into());
    }
    if !audio.is_empty() {
        // AAC audio track(s); -shortest keeps streams aligned at the
        // stop point
        for s in ["-c:a", "aac", "-b:a", "128k", "-shortest"] {
            a.push(s.into());
        }
    }
    a.push(path.display().to_string());
    a
}

/// One two-frame test encode — the exact production arg shape, because an
/// encoder that only works with different flags is worse than none.
fn probe_encode(args: &[String]) -> bool {
    background_command("ffmpeg")
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|st| st.success())
        .unwrap_or(false)
}

fn probe_input() -> Vec<String> {
    [
        "-hide_banner",
        "-loglevel",
        "error",
        "-f",
        "lavfi",
        "-i",
        "testsrc=size=64x64:rate=15:duration=0.2",
        "-pix_fmt",
        "yuv420p",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect()
}

/// A working hardware h264 encoder, probed once per process. The encoder
/// list ffmpeg prints is compile-time, not hardware reality — h264_nvenc
/// shows up on machines with no NVIDIA GPU — so every candidate has to
/// prove itself on a two-frame test encode.
fn hw_h264() -> Option<Hw> {
    use std::sync::OnceLock;
    static PROBED: OnceLock<Option<Hw>> = OnceLock::new();
    PROBED
        .get_or_init(|| {
            // videotoolbox first on macOS (always present there), then the
            // GPU vendors in rough install-base order
            for enc in ["h264_videotoolbox", "h264_nvenc", "h264_qsv"] {
                let mut a = probe_input();
                for s in ["-c:v", enc, "-f", "null", "-"] {
                    a.push(s.into());
                }
                if probe_encode(&a) {
                    log::info!("record: using hardware encoder {enc}");
                    return Some(Hw::Simple(enc));
                }
            }
            // VAAPI: walk the render nodes — the numbered one depends on
            // which GPU the machine boots with
            let mut nodes: Vec<PathBuf> = std::fs::read_dir("/dev/dri")
                .map(|rd| {
                    rd.filter_map(|e| e.ok())
                        .map(|e| e.path())
                        .filter(|p| {
                            p.file_name()
                                .is_some_and(|n| n.to_string_lossy().starts_with("renderD"))
                        })
                        .collect()
                })
                .unwrap_or_default();
            nodes.sort();
            for node in nodes {
                let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error"]
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
                a.extend(["-vaapi_device".into(), node.display().to_string()]);
                a.extend(probe_input().into_iter().skip(3));
                // hw frames come out of hwupload, not the raw testsrc —
                // mirror the production filter chain exactly
                a.extend([
                    "-vf".into(),
                    "fps=15,format=nv12,hwupload".into(),
                    "-c:v".into(),
                    "h264_vaapi".into(),
                    "-qp".into(),
                    "23".into(),
                    "-f".into(),
                    "null".into(),
                    "-".into(),
                ]);
                if probe_encode(&a) {
                    log::info!("record: using hardware encoder h264_vaapi on {}", node.display());
                    return Some(Hw::Vaapi(node));
                }
            }
            None
        })
        .as_ref()
        .map(|hw| match hw {
            Hw::Simple(enc) => Hw::Simple(enc),
            Hw::Vaapi(node) => Hw::Vaapi(node.clone()),
        })
}

impl Encoder {
    fn spawn(
        dir: &Path,
        w: u32,
        h: u32,
        opts: RecOpts,
        cancel: Arc<AtomicBool>,
    ) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(format!(
            "quickshort-{}.mp4",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs()
        ));
        // 60fps on veryfast libx264 pegs a core per 1080p stream — prefer
        // hardware when it can actually encode on this machine
        let hw = if opts.fps >= 60 { hw_h264() } else { None };
        // Audio permission/availability is probed once per source — a
        // denied TCC or missing pulse server degrades to silent video,
        // not a failed run
        let mut audio: Vec<Vec<String>> = Vec::new();
        if opts.mic && probe_mic() {
            audio.push(mic_input_args().unwrap());
        } else if opts.mic {
            log::warn!("record: mic requested but probe failed — recording without it");
            note_audio_degraded("microphone");
        }
        // The macOS SCK tap must stay alive until ffmpeg exits, so it
        // moves into the encoder worker below — dropping it in this
        // scope would kill the audio stream the moment spawn returns
        // (and a stop() join on a tap whose ffmpeg never connected
        // deadlocks the spawn outright).
        let mut sys_tap: Option<qs_capture::sysaudio::SysAudioTap> = None;
        if opts.sysaudio && probe_sysaudio() {
            match sysaudio_source() {
                Ok((args, tap)) if !args.is_empty() => {
                    sys_tap = tap;
                    audio.push(args);
                }
                Ok(_) => {
                    log::warn!("record: no system-audio source on this platform — silent video");
                    note_audio_degraded("system audio");
                }
                Err(e) => {
                    log::warn!("record: system audio unavailable ({e:#}) — recording without it");
                    note_audio_degraded("system audio");
                }
            }
        } else if opts.sysaudio {
            log::warn!("record: system audio requested but probe failed — recording without it");
            note_audio_degraded("system audio");
        }
        let args = encode_args(&path, w, h, opts, hw.as_ref(), &audio);
        let mut child = background_command("ffmpeg")
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("spawn ffmpeg (is it installed?)")?;
        let (tx, rx) = sync_channel::<RgbaImage>(2);
        let worker = thread::spawn(move || {
            // Keep the tap alive for the whole encode: bound first so
            // it drops last, after the ffmpeg wait below — closing the
            // PCM socket early would truncate the audio track.
            let _sys_tap = sys_tap;
            let mut stdin = child.stdin.take().context("ffmpeg stdin")?;
            while let Ok(frame) = rx.recv() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                stdin
                    .write_all(frame.as_raw())
                    .context("write frame to ffmpeg — encoder died?")?;
            }
            drop(stdin);
            // A cancelled take skips the mp4 finalize entirely — kill the
            // encoder and drop the partial file instead of EOF-ing it.
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_file(&path);
                return Ok(None);
            }
            let st = child.wait().context("wait ffmpeg")?;
            if !st.success() {
                let _ = std::fs::remove_file(&path);
                bail!("ffmpeg exited with {st}");
            }
            log::info!("recorded {}", path.display());
            Ok(Some(path))
        });
        Ok(Self { tx, worker })
    }

    /// Queue one frame — a full queue drops it, which is harmless: the
    /// wallclock pts + fps filter stretch the previous frame across the
    /// gap, so duration and freshness both survive a slow encode. Err
    /// means the worker is gone; `finish` has the cause.
    fn send(&self, frame: RgbaImage) -> Result<()> {
        match self.tx.try_send(frame) {
            Ok(()) | Err(TrySendError::Full(_)) => Ok(()),
            Err(TrySendError::Disconnected(_)) => bail!("encoder thread is gone"),
        }
    }

    /// Close the queue (worker EOFs ffmpeg, or kills it when cancelled),
    /// then take the worker's result — `None` = discarded take.
    fn finish(self) -> Result<Option<PathBuf>> {
        let Self { tx, worker } = self;
        drop(tx);
        worker
            .join()
            .map_err(|_| anyhow::anyhow!("encoder thread panicked"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fake audio inputs standing in for the platform ones — encode_args
    /// only needs the argv shape, not a live device.
    fn fake_audio() -> Vec<Vec<String>> {
        vec![["-f", "pulse", "-i", "default"]
            .iter()
            .map(|s| s.to_string())
            .collect()]
    }

    #[test]
    fn mic_adds_an_audio_input_and_track() {
        let a = encode_args(
            Path::new("out.mp4"),
            1920,
            1080,
            RecOpts {
                mic: true,
                ..RecOpts::default()
            },
            None,
            &fake_audio(),
        );
        let s = a.join(" ");
        assert!(s.contains("-f pulse -i default"), "{s}");
        assert!(s.contains("-map 0:v -map 1:a"), "{s}");
        assert!(s.contains("-c:a aac -b:a 128k -shortest"), "{s}");
        // mic off → no audio args at all
        let s = encode_args(
            Path::new("out.mp4"),
            1920,
            1080,
            RecOpts::default(),
            None,
            &[],
        )
        .join(" ");
        assert!(!s.contains("-map") && !s.contains("-c:a"), "{s}");
    }

    #[test]
    fn two_audio_sources_mix_to_one_track() {
        let audio: Vec<Vec<String>> = [
            vec!["-f", "pulse", "-i", "default"],
            vec!["-f", "pulse", "-i", "default.monitor"],
        ]
        .iter()
        .map(|v| v.iter().map(|s| s.to_string()).collect())
        .collect();
        let a = encode_args(
            Path::new("out.mp4"),
            1920,
            1080,
            RecOpts::default(),
            None,
            &audio,
        );
        let s = a.join(" ");
        assert!(s.contains("-i default -f pulse -i default.monitor"), "{s}");
        assert!(s.contains("amix=inputs=2"), "{s}");
        assert!(s.contains("-map [a]"), "{s}");
        assert!(s.contains("-c:a aac"), "{s}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_tap_input_args_shape() {
        let a = tap_input_args(49999).join(" ");
        assert_eq!(a, "-f f32le -ar 48000 -ac 2 -i tcp://127.0.0.1:49999");
    }

    #[test]
    fn platform_audio_inputs_match_the_os() {
        #[cfg(target_os = "macos")]
        {
            assert_eq!(
                mic_input_args_for("").unwrap(),
                vec!["-f", "avfoundation", "-i", ":0"]
            );
            assert_eq!(
                mic_input_args_for("1").unwrap(),
                vec!["-f", "avfoundation", "-i", ":1"]
            );
            assert!(sysaudio_input_args().is_none());
        }
        #[cfg(target_os = "linux")]
        {
            assert_eq!(
                mic_input_args_for("").unwrap(),
                vec!["-f", "pulse", "-i", "default"]
            );
            assert_eq!(
                mic_input_args_for("alsa_input.pci.x").unwrap(),
                vec!["-f", "pulse", "-i", "alsa_input.pci.x"]
            );
            assert_eq!(
                sysaudio_input_args().unwrap(),
                vec!["-f", "pulse", "-i", "default.monitor"]
            );
        }
        #[cfg(target_os = "windows")]
        {
            // Pure-fn shape: empty device never resolves on its own
            // (the impure wrapper substitutes the first enumerated
            // input); a concrete name becomes a dshow input.
            assert!(mic_input_args_for("").is_none());
            assert_eq!(
                mic_input_args_for("Microphone (Realtek)").unwrap(),
                vec!["-f", "dshow", "-i", "audio=Microphone (Realtek)"]
            );
        }
    }

    #[test]
    fn default_opts_reproduce_the_original_fixed_command() {
        let a = encode_args(Path::new("out.mp4"), 1920, 1080, RecOpts::default(), None, &[]);
        let s = a.join(" ");
        assert!(s.contains("-vf fps=15 -c:v libx264 -preset veryfast -crf 23"), "{s}");
        assert!(!s.contains("scale"), "{s}");
    }

    #[test]
    fn fps_quality_and_size_reach_the_command_line() {
        let opts = RecOpts { fps: 60, crf: 18, max_h: Some(720), ..RecOpts::default() };
        let a = encode_args(Path::new("out.mp4"), 1920, 1080, opts, None, &[]);
        let s = a.join(" ");
        assert!(s.contains("fps=60,scale=-2:720"), "{s}");
        assert!(s.contains("-crf 18"), "{s}");

        // a region already smaller than the cap is left untouched
        let a = encode_args(Path::new("out.mp4"), 640, 480, opts, None, &[]);
        assert!(!a.join(" ").contains("scale"), "{}", a.join(" "));
    }

    #[test]
    fn hw_encoder_gets_a_bitrate_derived_from_quality() {
        let opts = RecOpts { fps: 60, crf: 23, max_h: None, ..RecOpts::default() };
        let nvenc = Hw::Simple("h264_nvenc");
        let a = encode_args(Path::new("out.mp4"), 1920, 1080, opts, Some(&nvenc), &[]);
        let s = a.join(" ");
        // 1920·1080·60 px/s · 0.1 bpp ≈ 12.4 Mbps
        assert!(s.contains("-c:v h264_nvenc -b:v 12442k"), "{s}");
        assert!(!s.contains("-crf"), "{s}");

        // tiny regions never drop below the 1 Mbps legibility floor
        let a = encode_args(Path::new("out.mp4"), 100, 100, opts, Some(&nvenc), &[]);
        assert!(a.join(" ").contains("-b:v 1000k"), "{}", a.join(" "));
    }

    #[test]
    fn vaapi_uploads_after_scaling_and_carries_crf_as_qp() {
        let opts = RecOpts { fps: 60, crf: 18, max_h: Some(720), ..RecOpts::default() };
        let vaapi = Hw::Vaapi(PathBuf::from("/dev/dri/renderD128"));
        let a = encode_args(Path::new("out.mp4"), 1920, 1080, opts, Some(&vaapi), &[]);
        let s = a.join(" ");
        assert!(s.contains("-vaapi_device /dev/dri/renderD128"), "{s}");
        assert!(s.contains("fps=60,scale=-2:720,format=nv12,hwupload"), "{s}");
        assert!(s.contains("-c:v h264_vaapi -qp 18"), "{s}");
        assert!(!s.contains("-b:v"), "{s}");
    }

    #[test]
    fn gif_note_keeps_the_recording_apart_from_the_gif() {
        assert_eq!(gif_note(&None), "");
        assert_eq!(gif_note(&Some(Ok(PathBuf::from("a.gif")))), " + GIF");
        assert_eq!(gif_note(&Some(Err("boom".into()))), " (GIF failed: boom)");
    }

    #[test]
    fn no_gif_is_made_when_off_or_when_the_recording_failed() {
        let ok: Result<RecOutcome, String> = Ok(RecOutcome::Done(
            RgbaImage::new(1, 1),
            PathBuf::from("/nonexistent/a.mp4"),
            1,
        ));
        assert!(gif_for(&ok, false).is_none());
        let cancelled: Result<RecOutcome, String> = Ok(RecOutcome::Cancelled);
        assert!(gif_for(&cancelled, true).is_none());
        assert!(gif_for(&Err("no frames".into()), true).is_none());
    }

    /// Real capture → ffmpeg round-trip: ~3s of the primary monitor into
    /// /tmp, then ffprobe validates the container. Needs a live session,
    /// screen-recording permission and ffmpeg on PATH:
    /// `cargo test -p qs-app records_a_real_mp4 -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn records_a_real_mp4() {
        let mon = qs_capture::backend()
            .unwrap()
            .capture_all()
            .unwrap()
            .remove(0)
            .geometry
            .logical_rect();
        let ctl = RecCtl::new();
        let s2 = ctl.stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(3));
            s2.store(true, Ordering::Relaxed);
        });
        // QS_TEST_FPS=60 exercises the hw-encoder probe + high-rate tick
        let fps = std::env::var("QS_TEST_FPS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(15);
        let RecOutcome::Done(_thumb, path, dur) =
            run(mon, Path::new("/tmp"), ctl, RecOpts { fps, ..RecOpts::default() }).unwrap()
        else {
            panic!("recording was cancelled")
        };
        assert!(dur >= 2);
        let out = std::process::Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "format=duration",
                "-of",
                "csv=p=0",
            ])
            .arg(&path)
            .output()
            .unwrap();
        log::info!("ffprobe: {}", String::from_utf8_lossy(&out.stdout));
        assert!(out.status.success() && out.stdout[0].is_ascii_digit());
    }
}
