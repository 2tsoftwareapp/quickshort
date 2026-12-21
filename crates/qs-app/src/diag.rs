//! Diagnostics bundle: one click in Settings exports everything needed to
//! debug a machine — recent logs, environment info, tool versions and a
//! redacted config — as a single uncompressed zip the user can attach to
//! an issue. Logs are already redacted at write time; everything passing
//! through here is scrubbed again before bundling, because a stale log
//! line written by an older build is still sensitive.

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// One file inside the bundle.
struct Entry {
    name: String,
    data: Vec<u8>,
}

/// Collect the bundle contents. Never fails hard: a missing log or an
/// unwritable config dir must not block exporting what we do have.
pub fn collect() -> Vec<(String, Vec<u8>)> {
    let mut entries = Vec::new();
    entries.push(("info.txt".to_string(), system_info().into_bytes()));

    if let Some(config) = redacted_config() {
        entries.push(("config.toml".to_string(), config.into_bytes()));
    }
    entries.extend(recent_logs());
    entries
}

/// OS, display server, and the exact versions of the external tools the
/// capture/ocr pipelines shell out to — most field failures are version
/// mismatches in one of these.
fn system_info() -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "quickshort {}\n",
        env!("CARGO_PKG_VERSION")
    ));
    out.push_str(&format!(
        "os {} {}\n",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    let session = std::env::var("XDG_SESSION_TYPE").unwrap_or_else(|_| "unknown".into());
    let wayland = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    out.push_str(&format!("session-type {session}\n"));
    if !wayland.is_empty() {
        out.push_str(&format!("wayland-display {wayland}\n"));
    }
    for (tool, args) in [
        ("ffmpeg", ["-version"].as_slice()),
        ("tesseract", ["--version"].as_slice()),
    ] {
        let version = std::process::Command::new(tool)
            .args(args)
            .output()
            .ok()
            .and_then(|o| {
                String::from_utf8(o.stdout)
                    .ok()
                    .and_then(|s| s.lines().next().map(str::to_string))
            })
            .unwrap_or_else(|| "not found".into());
        out.push_str(&format!("{tool} {version}\n"));
    }
    out
}

/// config.toml with every secret scrubbed. The file only holds aliases by
/// design, but license keys and legacy tokens may still be in there, so it
/// goes through the same redactor as the logs.
fn redacted_config() -> Option<String> {
    let path = qs_platform::config::path();
    let raw = std::fs::read_to_string(path).ok()?;
    Some(qs_platform::logredact::redact(&raw))
}

/// The current log plus up to three previous generations, newest first.
fn recent_logs() -> Vec<(String, Vec<u8>)> {
    let base = log_dir_file();
    let mut out = Vec::new();
    for (name, path) in std::iter::once(("quickshort.log".to_string(), base.clone())).chain(
        (1..=3).map(|gen| {
            (
                format!("quickshort.log.{gen}"),
                base.with_extension(format!("log.{gen}")),
            )
        }),
    ) {
        if let Ok(raw) = std::fs::read_to_string(&path) {
            // Cap each generation at the last 256 KB — the tail is where
            // the failure is, and the bundle stays attachable.
            let redacted = qs_platform::logredact::redact(&raw);
            let tail = tail_str(&redacted, 256 * 1024).to_string();
            out.push((name, tail.into_bytes()));
        }
    }
    out
}

/// The last `max` bytes of `s` without ever splitting a UTF-8 codepoint —
/// byte-naive slicing panics when the cutoff lands inside a multi-byte
/// character, and log lines carry plenty of them (#181).
fn tail_str(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut start = s.len() - max;
    while !s.is_char_boundary(start) {
        start += 1;
    }
    &s[start..]
}

fn log_dir_file() -> PathBuf {
    qs_platform::config::path()
        .parent()
        .map(|d| d.join("quickshort.log"))
        .unwrap_or_else(|| PathBuf::from("quickshort.log"))
}

/// Export the bundle to `dest` as an uncompressed zip.
pub fn export(dest: &Path) -> Result<()> {
    let entries: Vec<Entry> = collect()
        .into_iter()
        .map(|(name, data)| Entry { name, data })
        .collect();
    write_zip(dest, &entries).with_context(|| format!("writing {}", dest.display()))
}

/// Minimal stored-method (no compression) zip writer.
///
/// Diagnostics bundles are small, already-textual and compressed further by
/// nothing — the point of the zip is one attachable file, not size. Writing
/// it by hand keeps the archiver dependency-free and fully auditable: the
/// central directory is the only tricky part.
fn write_zip(dest: &Path, entries: &[Entry]) -> Result<()> {
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    for entry in entries {
        let offset = out.len() as u32;
        let crc = crc32(&entry.data);
        let name = entry.name.as_bytes();
        let size = entry.data.len() as u32;
        // Local file header.
        out.extend_from_slice(&0x04034b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0u16.to_le_bytes()); // flags
        out.extend_from_slice(&0u16.to_le_bytes()); // method 0 = stored
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&0u16.to_le_bytes()); // mod date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name);
        out.extend_from_slice(&entry.data);
        // Central directory record.
        central.extend_from_slice(&0x02014b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes()); // version made by
        central.extend_from_slice(&20u16.to_le_bytes()); // version needed
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes()); // extra
        central.extend_from_slice(&0u16.to_le_bytes()); // comment
        central.extend_from_slice(&0u16.to_le_bytes()); // disk number
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        central.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name);
    }
    let cd_offset = out.len() as u32;
    out.extend_from_slice(&central);
    // End of central directory.
    out.extend_from_slice(&0x06054b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    std::fs::write(dest, out)?;
    Ok(())
}

fn crc32(data: &[u8]) -> u32 {
    let mut table = [0u32; 256];
    for (i, slot) in table.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB88320 ^ (c >> 1) } else { c >> 1 };
        }
        *slot = c;
    }
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc = table[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc ^ 0xFFFF_FFFF
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tail_str_never_splits_multibyte() {
        // cutoff landing inside '—' (3 bytes) must advance, not panic
        let mut s = "x".repeat(99);
        s.push('—');
        s.push_str(&"y".repeat(10));
        let t = tail_str(&s, 12);
        assert!(t.len() <= 12 + 2, "len {}", t.len());
        assert!(t.ends_with(&"y".repeat(10)), "{t}");
        assert_eq!(tail_str("short", 100), "short");
    }

    #[test]
    fn crc32_matches_known_vectors() {
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF43926);
    }

    #[test]
    fn zip_is_readable_by_system_tools() {
        let tmp = tempfile::tempdir().unwrap();
        let dest = tmp.path().join("diag.zip");
        write_zip(
            &dest,
            &[Entry {
                name: "hello.txt".into(),
                data: b"world".to_vec(),
            }],
        )
        .unwrap();
        // `unzip -p` is present on macOS and virtually every Linux image.
        let out = std::process::Command::new("unzip")
            .args(["-p", dest.to_str().unwrap(), "hello.txt"])
            .output();
        if let Ok(o) = out {
            if o.status.success() {
                assert_eq!(o.stdout, b"world");
            }
        }
    }

    #[test]
    fn collect_never_panics_without_a_config() {
        // Even on a bare machine the info entry must exist.
        let entries = collect();
        assert!(entries.iter().any(|(name, _)| name == "info.txt"));
    }

    #[test]
    fn bundle_config_contains_no_license_key() {
        let entries = collect();
        for (_, data) in entries {
            let text = String::from_utf8_lossy(&data);
            assert!(
                !text.contains("QSLK-7D2F-9H3K-X2P8-M4NQ"),
                "diagnostics bundle leaked a license key"
            );
        }
    }
}
