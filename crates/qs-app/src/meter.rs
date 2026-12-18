//! Audio level meter for the recording bar (#123): while audio sources
//! are requested, a spare ffmpeg child decodes the same input to 8 kHz
//! mono s16le on stdout; a reader thread folds each chunk into an RMS
//! level the RecStop pill polls every repaint. One tap per source —
//! ffmpeg can't split a decoded stream, so mic and system audio each
//! get their own reader and the bar shows the louder one.
//!
//! A refused source (no device, denied permission, no ffmpeg) simply
//! never raises the level — the meter is informational, never fatal.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use crate::record::RecOpts;

/// Level scale: the atomic stores 0..=1000 (per-mille of full scale).
const SCALE: f64 = 1000.0;
/// Reader taps at 8 kHz mono — ~5 chunks a second is plenty for a
/// level bar and keeps the CPU cost near zero.
const RATE: u32 = 8000;

/// Shared level for the RecStop bar; `load() / 1000` is 0.0..=1.0.
pub type Level = Arc<AtomicU32>;

/// Owns the tap children — dropping it kills the ffmpeg readers.
pub struct Meter {
    pub level: Level,
    kids: Mutex<Vec<Child>>,
}

impl Meter {
    /// Start metering the audio sources `opts` asks for. With no audio
    /// requested the meter still exists — it just never rises.
    pub fn start_for(opts: &RecOpts) -> Self {
        let m = Self {
            level: Arc::new(AtomicU32::new(0)),
            kids: Mutex::new(Vec::new()),
        };
        let mut inputs: Vec<Vec<String>> = Vec::new();
        if opts.mic {
            if let Some(i) = crate::record::mic_input_args() {
                inputs.push(i);
            }
        }
        if opts.sysaudio {
            if let Some(i) = crate::record::sysaudio_input_args() {
                inputs.push(i.iter().map(|s| s.to_string()).collect());
            }
        }
        for input in inputs {
            m.spawn_tap(input);
        }
        m
    }

    /// Current smoothed level 0.0..=1.0 — the louder of all live taps.
    pub fn value(&self) -> f32 {
        (self.level.load(Ordering::Relaxed) as f64 / SCALE) as f32
    }

    fn spawn_tap(&self, input: Vec<String>) {
        let mut args: Vec<String> =
            vec!["-hide_banner".into(), "-loglevel".into(), "error".into()];
        args.extend(input.iter().cloned());
        for s in ["-f", "s16le", "-ac", "1", "-ar", "8000", "-"] {
            args.push(s.into());
        }
        let Ok(mut child) = Command::new("ffmpeg")
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        let Some(mut out) = child.stdout.take() else {
            return;
        };
        self.kids.lock().unwrap().push(child);
        let level = self.level.clone();
        std::thread::spawn(move || {
            let mut buf = vec![0u8; (RATE / 5) as usize * 2]; // ~200ms chunks
            let mut smooth = 0.0f64;
            loop {
                match out.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let samples: Vec<i16> = buf[..n]
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|c| i16::from_le_bytes(*c))
                            .collect();
                        let l = rms_level(&samples) as f64;
                        // fast attack, slow release — jump on speech,
                        // fall gracefully instead of jittering
                        smooth = if l > smooth {
                            l
                        } else {
                            smooth * 0.85 + l * 0.15
                        };
                        // Multiple taps share one handle: keep the loudest.
                        level.fetch_max(smooth as u32, Ordering::Relaxed);
                    }
                }
            }
        });
    }
}

impl Drop for Meter {
    fn drop(&mut self) {
        for mut c in self.kids.lock().unwrap().drain(..) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// RMS -> perceptual-ish bar height (sqrt compresses the dynamic range
/// so speech reads in the middle of the bar instead of the bottom).
pub fn rms_level(samples: &[i16]) -> u32 {
    if samples.is_empty() {
        return 0;
    }
    let mean = samples
        .iter()
        .map(|s| (*s as f64) * (*s as f64))
        .sum::<f64>()
        / samples.len() as f64;
    ((mean.sqrt() / 32768.0).sqrt().clamp(0.0, 1.0) * SCALE) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_reads_zero_and_full_scale_reads_one() {
        assert_eq!(rms_level(&[]), 0);
        assert_eq!(rms_level(&[0i16; 400]), 0);
        assert!(rms_level(&[i16::MAX; 400]) >= SCALE as u32 - 5);
    }

    #[test]
    fn speech_level_sits_mid_bar() {
        // ~-18 dBFS amplitude should land mid-bar after the sqrt, not
        // hugging the bottom like a linear meter.
        let s: Vec<i16> = (0..400)
            .map(|i| ((i % 16) as f64 / 8.0 - 1.0).mul_add(4000.0, 0.0) as i16)
            .collect();
        let l = rms_level(&s);
        assert!((200..600).contains(&(l as i32)), "level {l}");
    }
}
