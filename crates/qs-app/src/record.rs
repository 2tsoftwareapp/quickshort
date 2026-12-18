//! Screen recording: monitor frames (PipeWire push on Wayland, re-capture
//! polling on macOS/Windows) → crop → rawvideo stdin → ffmpeg mp4. Runs on
//! a worker thread; the UI only holds the stop flag and a RecStop window.

use anyhow::{bail, Context, Result};
use image::RgbaImage;
use qs_core::process::background_command;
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecOpts {
    pub fps: u64,
    /// libx264 quality — also the input of the hw-encoder bitrate heuristic.
    pub crf: u32,
    /// Output height cap — scaled down keeping aspect, never up.
    pub max_h: Option<u32>,
}

impl Default for RecOpts {
    fn default() -> Self {
        Self {
            fps: 15,
            crf: 23,
            max_h: None,
        }
    }
}

/// Frames → mp4 in `dir` until `stop` flips. Returns (first cropped
/// frame, path, wall-clock seconds) so the UI can badge the thumb.
pub fn run(
    sel: Rect,
    dir: &Path,
    stop: Arc<AtomicBool>,
    opts: RecOpts,
) -> Result<(RgbaImage, PathBuf, u64)> {
    let t0 = std::time::Instant::now();
    let live = qs_capture::record_start(sel)?;
    let crop = crop_px(sel, live.logical, live.scale);
    let enc = Encoder::spawn(dir, crop.2, crop.3, opts)?;
    let rx = live.frames();

    let mut first = None;
    let mut last = None::<RgbaImage>;
    while !stop.load(Ordering::Relaxed) {
        thread::sleep(Duration::from_millis(1000 / opts.fps.max(1)));
        // drain the queue so only the newest frame counts — stale frames
        // are worse than a repeat
        let mut newest = None;
        while let Ok(img) = rx.try_recv() {
            newest = Some(img);
        }
        let frame = match newest {
            Some(img) => {
                let f = crop_frame(&img, crop);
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
    let path = enc.finish()?;
    match first {
        Some(f) => Ok((f, path, t0.elapsed().as_secs().max(1))),
        None => bail!("no frames captured before stop"),
    }
}

/// The GIF a finished recording asked for: `None` when GIFs are off or the
/// recording itself failed.
pub type GifResult = Option<Result<PathBuf, String>>;

/// Convert `rec`'s mp4 when `want` is set. Runs on the recording worker so
/// the UI thread never waits on ffmpeg.
pub fn gif_for(rec: &Result<(RgbaImage, PathBuf, u64), String>, want: bool) -> GifResult {
    match rec {
        Ok((_, mp4, _)) if want => Some(qs_core::video::gif(mp4, None)),
        _ => None,
    }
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
    worker: JoinHandle<Result<PathBuf>>,
}

/// ffmpeg argv for the encode pipe, split out so tests can read it without
/// a live capture. `hw` is a probed hardware h264 encoder name.
///
/// No input -r: wallclock pts stamps each packet when ffmpeg reads it, so
/// mp4 duration tracks real time no matter the feed rate; `fps=N` resamples
/// to CFR for a normal container.
fn encode_args(path: &Path, w: u32, h: u32, opts: RecOpts, hw: Option<&str>) -> Vec<String> {
    let mut vf = format!("fps={}", opts.fps);
    if let Some(max) = opts.max_h.filter(|&max| h > max) {
        // -2 = width follows the aspect ratio, rounded to even (yuv420p
        // needs even dimensions); only scales down, never up
        vf.push_str(&format!(",scale=-2:{max}"));
    }
    let mut a: Vec<String> = [
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-use_wallclock_as_timestamps",
        "1",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-s",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    a.push(format!("{w}x{h}"));
    a.extend(["-i".into(), "pipe:0".into(), "-vf".into(), vf]);
    match hw {
        Some(enc) => {
            // hw encoders speak bitrate, not crf — derive one from the
            // quality ladder: crf 18/23/28 ≈ 0.2/0.1/0.05 bits per pixel
            // per frame, floor at 1 Mbps so tiny regions stay legible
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
    a.push(path.display().to_string());
    a
}

/// A working hardware h264 encoder, probed once per process. The encoder
/// list ffmpeg prints is compile-time, not hardware reality — h264_nvenc
/// shows up on machines with no NVIDIA GPU — so every candidate has to
/// prove itself on a two-frame test encode.
fn hw_h264() -> Option<&'static str> {
    use std::sync::OnceLock;
    static PROBED: OnceLock<Option<&'static str>> = OnceLock::new();
    *PROBED.get_or_init(|| {
        // videotoolbox first on macOS (always present there), then the
        // GPU vendors in rough install-base order
        for enc in ["h264_videotoolbox", "h264_nvenc", "h264_qsv"] {
            let ok = background_command("ffmpeg")
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc=size=64x64:rate=15:duration=0.2",
                    "-pix_fmt",
                    "yuv420p",
                    "-c:v",
                    enc,
                    "-f",
                    "null",
                    "-",
                ])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|st| st.success())
                .unwrap_or(false);
            if ok {
                log::info!("record: using hardware encoder {enc}");
                return Some(enc);
            }
        }
        None
    })
}

impl Encoder {
    fn spawn(dir: &Path, w: u32, h: u32, opts: RecOpts) -> Result<Self> {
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
        let args = encode_args(&path, w, h, opts, hw);
        let mut child = background_command("ffmpeg")
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("spawn ffmpeg (is it installed?)")?;
        let (tx, rx) = sync_channel::<RgbaImage>(2);
        let worker = thread::spawn(move || {
            let mut stdin = child.stdin.take().context("ffmpeg stdin")?;
            while let Ok(frame) = rx.recv() {
                stdin
                    .write_all(frame.as_raw())
                    .context("write frame to ffmpeg — encoder died?")?;
            }
            drop(stdin); // EOF -> ffmpeg finalizes the mp4
            let st = child.wait().context("wait ffmpeg")?;
            if !st.success() {
                let _ = std::fs::remove_file(&path);
                bail!("ffmpeg exited with {st}");
            }
            log::info!("recorded {}", path.display());
            Ok(path)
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

    /// Close the queue (worker EOFs ffmpeg), then take the worker's result.
    fn finish(self) -> Result<PathBuf> {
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

    #[test]
    fn default_opts_reproduce_the_original_fixed_command() {
        let a = encode_args(Path::new("out.mp4"), 1920, 1080, RecOpts::default(), None);
        let s = a.join(" ");
        assert!(s.contains("-vf fps=15 -c:v libx264 -preset veryfast -crf 23"), "{s}");
        assert!(!s.contains("scale"), "{s}");
    }

    #[test]
    fn fps_quality_and_size_reach_the_command_line() {
        let opts = RecOpts { fps: 60, crf: 18, max_h: Some(720) };
        let a = encode_args(Path::new("out.mp4"), 1920, 1080, opts, None);
        let s = a.join(" ");
        assert!(s.contains("fps=60,scale=-2:720"), "{s}");
        assert!(s.contains("-crf 18"), "{s}");

        // a region already smaller than the cap is left untouched
        let a = encode_args(Path::new("out.mp4"), 640, 480, opts, None);
        assert!(!a.join(" ").contains("scale"), "{}", a.join(" "));
    }

    #[test]
    fn hw_encoder_gets_a_bitrate_derived_from_quality() {
        let opts = RecOpts { fps: 60, crf: 23, max_h: None };
        let a = encode_args(Path::new("out.mp4"), 1920, 1080, opts, Some("h264_nvenc"));
        let s = a.join(" ");
        // 1920·1080·60 px/s · 0.1 bpp ≈ 12.4 Mbps
        assert!(s.contains("-c:v h264_nvenc -b:v 12442k"), "{s}");
        assert!(!s.contains("-crf"), "{s}");

        // tiny regions never drop below the 1 Mbps legibility floor
        let a = encode_args(Path::new("out.mp4"), 100, 100, opts, Some("h264_nvenc"));
        assert!(a.join(" ").contains("-b:v 1000k"), "{}", a.join(" "));
    }

    #[test]
    fn gif_note_keeps_the_recording_apart_from_the_gif() {
        assert_eq!(gif_note(&None), "");
        assert_eq!(gif_note(&Some(Ok(PathBuf::from("a.gif")))), " + GIF");
        assert_eq!(gif_note(&Some(Err("boom".into()))), " (GIF failed: boom)");
    }

    #[test]
    fn no_gif_is_made_when_off_or_when_the_recording_failed() {
        let ok = Ok((RgbaImage::new(1, 1), PathBuf::from("/nonexistent/a.mp4"), 1));
        assert!(gif_for(&ok, false).is_none());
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
        let stop = Arc::new(AtomicBool::new(false));
        let s2 = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(3));
            s2.store(true, Ordering::Relaxed);
        });
        let (_thumb, path, dur) = run(mon, Path::new("/tmp"), stop, RecOpts::default()).unwrap();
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
