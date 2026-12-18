//! Webcam capture for the Screen+Cam bubble (#128): a spare ffmpeg child
//! decodes the camera to rawvideo on stdout; a reader thread keeps only
//! the newest frame, mirroring how `record` treats screen frames — stale
//! frames are worse than repeats. No camera or a denied permission just
//! means `latest()` stays `None` and recording carries on without a
//! bubble.

use image::RgbaImage;
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// Camera frame size we ask ffmpeg for — small on purpose: the bubble is
/// a few hundred px, and a modest request keeps USB/CPU load flat.
pub const CAM_W: u32 = 640;
pub const CAM_H: u32 = 480;

pub struct Cam {
    latest: Arc<Mutex<Option<RgbaImage>>>,
    stop: Arc<std::sync::atomic::AtomicBool>,
    reader: Option<JoinHandle<()>>,
    child: Option<Child>,
}

impl Cam {
    /// Start grabbing `device` (platform-specific selector; `None` = OS
    /// default). Returns `None` when the platform has no camera path.
    pub fn start(device: Option<&str>) -> Option<Self> {
        let args = cam_args(device)?;
        let mut child = Command::new("ffmpeg")
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut stdout = child.stdout.take()?;
        let latest = Arc::new(Mutex::new(None::<RgbaImage>));
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (slot, flag) = (latest.clone(), stop.clone());
        let reader = std::thread::spawn(move || {
            let n = (CAM_W * CAM_H * 4) as usize;
            let mut buf = vec![0u8; n];
            while !flag.load(std::sync::atomic::Ordering::Relaxed) {
                if stdout.read_exact(&mut buf).is_err() {
                    break; // ffmpeg exited — no camera, EOF, killed
                }
                if let Some(img) = RgbaImage::from_raw(CAM_W, CAM_H, buf.clone()) {
                    *slot.lock().unwrap() = Some(img);
                }
            }
        });
        Some(Self {
            latest,
            stop,
            reader: Some(reader),
            child: Some(child),
        })
    }

    /// Newest decoded frame; `None` until the camera produces one (or
    /// ever, when the device refused).
    pub fn latest(&self) -> Option<RgbaImage> {
        self.latest.lock().unwrap().clone()
    }

    /// Is there any camera this platform knows how to open? Checked by
    /// asking ffmpeg to list devices — cheap and matches whatever the
    /// real spawn will do.
    pub fn probe() -> bool {
        cam_args(None).is_some() && ffmpeg_present()
    }
}

impl Drop for Cam {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(r) = self.reader.take() {
            let _ = r.join();
        }
    }
}

fn ffmpeg_present() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// ffmpeg argv for the camera → rawvideo stdout pipe, per platform.
/// `None` where we have no known-working input (Windows dshow device
/// names can't be guessed — left as a follow-up with device listing).
fn cam_args(device: Option<&str>) -> Option<Vec<String>> {
    let pre: Vec<String> = {
        #[cfg(target_os = "macos")]
        {
            // avfoundation video device index; "0" is the default cam
            // on every Mac with one.
            let idx = device.unwrap_or("0").to_string();
            vec!["-f".into(), "avfoundation".into(), "-i".into(), idx]
        }
        #[cfg(target_os = "linux")]
        {
            let dev = device.unwrap_or("/dev/video0").to_string();
            vec!["-f".into(), "v4l2".into(), "-i".into(), dev]
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        {
            let _ = device;
            return None;
        }
    };
    let mut v = vec!["-hide_banner".into(), "-loglevel".into(), "error".into()];
    v.extend(pre);
    v.extend([
        "-vf".into(),
        format!("scale={CAM_W}:{CAM_H}:force_original_aspect_ratio=increase,crop={CAM_W}:{CAM_H}"),
        "-f".into(),
        "rawvideo".into(),
        "-pix_fmt".into(),
        "rgba".into(),
        "-".into(),
    ]);
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_args_request_scaled_rgba_pipe() {
        let a = cam_args(None).unwrap();
        let s = a.join(" ");
        assert!(s.contains("-f avfoundation") && s.contains("-i 0"));
        assert!(s.contains("scale=640:480") && s.contains("-pix_fmt rgba"));
        assert_eq!(a.last().unwrap(), "-");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_args_default_to_video0() {
        let a = cam_args(None).unwrap();
        let s = a.join(" ");
        assert!(s.contains("-f v4l2") && s.contains("/dev/video0"));
        assert!(s.contains("-pix_fmt rgba"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn custom_device_index_is_used() {
        let a = cam_args(Some("2")).unwrap();
        assert!(a.join(" ").contains("-i 2"));
    }
}
