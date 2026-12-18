//! Mic device enumeration for `quickshort devices` + the
//! `record_mic_device` config key (#123). macOS asks ffmpeg's
//! avfoundation driver (`-list_devices`), Linux asks `pactl` for
//! non-monitor sources. Windows dshow naming is unsupported for now.

use anyhow::Result;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MicDevice {
    /// What goes in `record_mic_device` — the avfoundation audio index
    /// on macOS, the pulse source name on Linux.
    pub id: String,
    /// Human name for pickers and `devices` output.
    pub label: String,
}

pub fn list_mics() -> Result<Vec<MicDevice>> {
    imp::list()
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{MicDevice, Result};
    use anyhow::Context;

    pub fn list() -> Result<Vec<MicDevice>> {
        // ffmpeg prints the device list on stderr and exits non-zero —
        // both expected here.
        let out = qs_core::process::background_command("ffmpeg")
            .args(["-hide_banner", "-f", "avfoundation", "-list_devices", "true", "-i", ""])
            .output()
            .context("spawn ffmpeg to list devices")?;
        Ok(parse_avfoundation(&String::from_utf8_lossy(&out.stderr)))
    }

    /// `[AVFoundation audio devices:]` section → `[N] Name` lines.
    pub(super) fn parse_avfoundation(stderr: &str) -> Vec<MicDevice> {
        let mut in_audio = false;
        let mut out = Vec::new();
        for line in stderr.lines() {
            if line.contains("AVFoundation audio devices:") {
                in_audio = true;
                continue;
            }
            if line.contains("devices:") && !line.contains("audio devices:") {
                in_audio = false;
            }
            if !in_audio {
                continue;
            }
            // "[AVFoundation indev @ 0x…] [0] MacBook Pro Microphone"
            if let Some(rest) = line.split_once("] ").map(|(_, r)| r) {
                let rest = rest.trim();
                if let Some(close) = rest.strip_prefix('[').and_then(|r| r.find(']')) {
                    let idx_str = &rest[1..close + 1];
                    if let Ok(idx) = idx_str.trim().parse::<u32>() {
                        let name = rest[close + 2..]
                            .split("[uid:")
                            .next()
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        out.push(MicDevice {
                            id: idx.to_string(),
                            label: name,
                        });
                    }
                }
            }
        }
        out
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{MicDevice, Result};
    use anyhow::Context;

    pub fn list() -> Result<Vec<MicDevice>> {
        // `pactl list short sources` → index\tname\tmodule\tsample\tstate;
        // monitor sources are the sinks' loopback (system audio), not
        // microphones — skip them so the picker lists real inputs.
        let out = qs_core::process::background_command("pactl")
            .args(["list", "short", "sources"])
            .output()
            .context("spawn pactl to list sources")?;
        Ok(parse_pactl(&String::from_utf8_lossy(&out.stdout)))
    }

    pub(super) fn parse_pactl(stdout: &str) -> Vec<MicDevice> {
        stdout
            .lines()
            .filter_map(|l| {
                let name = l.split('\t').nth(1)?.to_string();
                (!name.ends_with(".monitor")).then_some(MicDevice {
                    label: name.clone(),
                    id: name,
                })
            })
            .collect()
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod imp {
    use super::{MicDevice, Result};

    pub fn list() -> Result<Vec<MicDevice>> {
        anyhow::bail!("device listing unsupported on this platform")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn avfoundation_output_parses_audio_section() {
        let s = "[AVFoundation indev @ 0x1] AVFoundation video devices:\n\
                 [AVFoundation indev @ 0x1] [0] FaceTime HD Camera\n\
                 [AVFoundation indev @ 0x1] [1] Capture screen 0\n\
                 [AVFoundation indev @ 0x1] AVFoundation audio devices:\n\
                 [AVFoundation indev @ 0x1] [0] MacBook Pro Microphone  [uid:BuiltIn]\n\
                 [AVFoundation indev @ 0x1] [1] AirPods  [uid:F0-BC]\n";
        let d = imp::parse_avfoundation(s);
        assert_eq!(d.len(), 2);
        assert_eq!(d[0].id, "0");
        assert_eq!(d[0].label, "MacBook Pro Microphone");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn pactl_sources_skip_monitors() {
        let s = "0\talsa_output.pci.analog-stereo.monitor\tmodule\tspec\tIDLE\n\
                 1\talsa_input.pci.analog-stereo\tmodule\tspec\tRUNNING\n";
        let d = imp::parse_pactl(s);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].id, "alsa_input.pci.analog-stereo");
    }
}
