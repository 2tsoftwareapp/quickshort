//! ffmpeg helpers for finished recordings: duration, preview frames, trim and
//! GIF. Shared by the app (GIF after recording) and the editor (trim view).
//!
//! Only `ffmpeg` is a runtime dependency (the README asks for nothing else),
//! so the duration is read from the banner `ffmpeg -i` prints, not ffprobe.

use crate::process::background_command;
use image::RgbaImage;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// GIF frame rate and maximum width: a GIF holds a full palette image per
/// frame, so the mp4's frame rate at full size would be several times its size.
pub const GIF_FPS: u32 = 10;
pub const GIF_MAX_W: u32 = 960;

/// Seconds in `[start, end)` of a clip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Range {
    pub start: f64,
    pub end: f64,
}

/// Clip length in seconds.
pub fn duration_secs(video: &Path) -> Result<f64, String> {
    // No output file: ffmpeg prints the input banner and exits non-zero,
    // which is expected here.
    let out = background_command("ffmpeg")
        .args(["-hide_banner", "-i"])
        .arg(video)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("spawn ffmpeg (is it installed?): {e}"))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    parse_duration(&stderr).ok_or_else(|| format!("no duration in ffmpeg output: {}", last_line(&stderr)))
}

/// `Duration: HH:MM:SS.ss` from ffmpeg's input banner.
pub fn parse_duration(banner: &str) -> Option<f64> {
    let rest = &banner[banner.find("Duration: ")? + "Duration: ".len()..];
    let stamp = rest.split(',').next()?.trim();
    let mut parts = stamp.split(':');
    let (h, m, s) = (parts.next()?, parts.next()?, parts.next()?);
    let secs = h.parse::<f64>().ok()? * 3600.0 + m.parse::<f64>().ok()? * 60.0 + s.parse::<f64>().ok()?;
    (secs.is_finite() && secs > 0.0).then_some(secs)
}

/// The frame at `t` seconds, scaled down to fit `max_w`×`max_h`. Decoded in
/// memory from a PNG pipe; nothing is written to disk.
pub fn frame_at(video: &Path, t: f64, max_w: u32, max_h: u32) -> Result<RgbaImage, String> {
    let fit = format!(
        "scale=w='min({max_w},iw)':h='min({max_h},ih)':force_original_aspect_ratio=decrease"
    );
    let out = background_command("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-ss", &secs_arg(t), "-i"])
        .arg(video)
        .args(["-frames:v", "1", "-vf", &fit, "-f", "image2pipe", "-vcodec", "png", "pipe:1"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("spawn ffmpeg (is it installed?): {e}"))?;
    if !out.status.success() || out.stdout.is_empty() {
        return Err(format!("no frame at {t:.2}s: {}", last_line(&String::from_utf8_lossy(&out.stderr))));
    }
    image::load_from_memory(&out.stdout)
        .map(|i| i.to_rgba8())
        .map_err(|e| format!("decode frame: {e}"))
}

/// ffmpeg arguments that cut `range` out of `input` into `output`.
///
/// Re-encodes instead of `-c copy`: recordings use x264's default keyframe
/// interval, which at 15fps is one keyframe every ~16s, and a stream copy can
/// only cut on keyframes.
pub fn trim_args(input: &Path, output: &Path, range: Range) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-ss"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    a.push(secs_arg(range.start));
    a.push("-i".into());
    a.push(input.display().to_string());
    a.push("-t".into());
    a.push(secs_arg(range.end - range.start));
    for s in [
        "-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-pix_fmt", "yuv420p",
        "-c:a", "aac", "-movflags", "+faststart",
    ] {
        a.push(s.into());
    }
    a.push(output.display().to_string());
    a
}

/// Cut `range` into a new mp4 next to `video` (`<stem>-trim.mp4`, numbered
/// on a clash). The original recording is never touched.
pub fn trim(video: &Path, range: Range) -> Result<PathBuf, String> {
    let out = unique_sibling(video, "-trim", "mp4");
    run_ffmpeg(&trim_args(video, &out, range), &out)?;
    Ok(out)
}

/// Convert `video` (or `range` of it) to a GIF next to it (`<stem>.gif`,
/// numbered on a clash). One pass builds a palette from the clip and maps
/// every frame onto it, which keeps text in screen recordings crisp.
pub fn gif(video: &Path, range: Option<Range>) -> Result<PathBuf, String> {
    let out = unique_sibling(video, "", "gif");
    let filter = format!(
        "fps={GIF_FPS},scale='min({GIF_MAX_W},iw)':-2:flags=lanczos,split[a][b];\
         [a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=5:diff_mode=rectangle"
    );
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    if let Some(r) = range {
        a.extend(["-ss".into(), secs_arg(r.start)]);
    }
    a.extend(["-i".into(), video.display().to_string()]);
    if let Some(r) = range {
        a.extend(["-t".into(), secs_arg(r.end - r.start)]);
    }
    a.extend(["-filter_complex".into(), filter, "-loop".into(), "0".into()]);
    a.push(out.display().to_string());
    run_ffmpeg(&a, &out)?;
    Ok(out)
}

fn run_ffmpeg(args: &[String], output: &Path) -> Result<(), String> {
    let out = background_command("ffmpeg")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("spawn ffmpeg (is it installed?): {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let _ = std::fs::remove_file(output);
        Err(format!(
            "ffmpeg exited with {}: {}",
            out.status,
            last_line(&String::from_utf8_lossy(&out.stderr))
        ))
    }
}

/// `<dir>/<stem><suffix>.<ext>`, or `<stem><suffix>-2.<ext>`, `-3`… when taken.
pub fn unique_sibling(path: &Path, suffix: &str, ext: &str) -> PathBuf {
    let dir = path.parent().unwrap_or(Path::new("."));
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("clip");
    let first = dir.join(format!("{stem}{suffix}.{ext}"));
    if !first.exists() {
        return first;
    }
    (2..)
        .map(|n| dir.join(format!("{stem}{suffix}-{n}.{ext}")))
        .find(|p| !p.exists())
        .expect("an unused name exists")
}

fn secs_arg(t: f64) -> String {
    format!("{:.3}", t.max(0.0))
}

fn last_line(s: &str) -> &str {
    s.trim().lines().last().unwrap_or("").trim()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_is_read_from_the_ffmpeg_banner() {
        let banner = "Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'a.mp4':\n  Duration: 00:01:02.50, start: 0.000000, bitrate: 85 kb/s\n";
        assert_eq!(parse_duration(banner), Some(62.5));
        assert_eq!(parse_duration("  Duration: N/A, bitrate: N/A"), None);
        assert_eq!(parse_duration("no banner"), None);
    }

    #[test]
    fn trim_reencodes_the_range() {
        let a = trim_args(Path::new("in.mp4"), Path::new("out.mp4"), Range { start: 1.25, end: 3.5 });
        let s = a.join(" ");
        assert!(s.contains("-ss 1.250 -i in.mp4 -t 2.250"), "{s}");
        assert!(s.contains("-c:v libx264"), "{s}");
        assert!(!s.contains("copy"), "{s}");
        assert!(s.ends_with("out.mp4"), "{s}");
    }

    #[test]
    fn sibling_names_never_reuse_an_existing_file() {
        let dir = std::env::temp_dir().join(format!("qs-video-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("rec.mp4");
        let first = unique_sibling(&clip, "-trim", "mp4");
        std::fs::write(&first, b"x").unwrap();
        let second = unique_sibling(&clip, "-trim", "mp4");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(first.file_name().unwrap(), "rec-trim.mp4");
        assert_eq!(second.file_name().unwrap(), "rec-trim-2.mp4");
    }

    /// ffmpeg's synthetic source → 3s mp4 → trim/GIF/frame. Needs ffmpeg:
    /// `cargo test -p qs-platform video -- --ignored`
    #[test]
    #[ignore]
    fn ffmpeg_round_trip() {
        let dir = std::env::temp_dir().join(format!("qs-video-rt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("clip.mp4");
        let made = background_command("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg("testsrc=size=1280x720:rate=15:duration=3")
            .args(["-pix_fmt", "yuv420p"])
            .arg(&clip)
            .status()
            .unwrap();
        let result = std::panic::catch_unwind(|| {
            assert!(made.success());
            let d = duration_secs(&clip).unwrap();
            assert!((d - 3.0).abs() < 0.1, "duration {d}");
            let cut = trim(&clip, Range { start: 1.0, end: 2.0 }).unwrap();
            let cd = duration_secs(&cut).unwrap();
            assert!((cd - 1.0).abs() < 0.15, "trimmed duration {cd}");
            let f = frame_at(&clip, 1.5, 320, 240).unwrap();
            assert_eq!((f.width(), f.height()), (320, 180));
            let g = gif(&clip, Some(Range { start: 0.5, end: 1.5 })).unwrap();
            let bytes = std::fs::read(&g).unwrap();
            assert_eq!(&bytes[..6], b"GIF89a");
            assert_eq!(u16::from_le_bytes([bytes[6], bytes[7]]) as u32, GIF_MAX_W);
        });
        let _ = std::fs::remove_dir_all(&dir);
        result.unwrap();
    }
}
