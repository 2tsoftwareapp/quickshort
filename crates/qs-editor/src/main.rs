//! Standalone Quickshort Editor binary.
//!
//! Usage:
//!     qs-editor [path/to/file.qsdoc | path/to/image.png]
//!
//! If no file is provided, an empty canvas is opened.

// GUI subsystem on Windows — no console window next to the editor when it is
// opened from the tray, Explorer or a file association.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use image::RgbaImage;
use qs_doc::Document;
use std::env;
use std::path::{Path, PathBuf};

enum DocLock {
    Acquired(std::fs::File),
    AlreadyOpen,
    Failed,
}

fn document_lock(path: &Path) -> DocLock {
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let hash = qs_editor::recovery::path_hash(&canonical);
    // per-user runtime/state dir, not shared /tmp: another user squatting
    // on /tmp/quickshort would break the duplicate-open lock for everyone
    let Some(base) = qs_platform::paths::runtime_base() else {
        return DocLock::Failed;
    };
    let dir = base.join("quickshort");
    if qs_platform::fs::ensure_private_dir(&dir).is_err() {
        return DocLock::Failed;
    }
    sweep_stale_locks(&dir);
    let lock_path = dir.join(format!("editor_{:016x}.lock", hash));
    let Ok(f) = std::fs::File::create(lock_path) else {
        return DocLock::Failed;
    };
    match f.try_lock() {
        Ok(()) => DocLock::Acquired(f),
        Err(std::fs::TryLockError::WouldBlock) => DocLock::AlreadyOpen,
        Err(_) => DocLock::Failed,
    }
}

/// Deletes editor lock files that are both older than the recovery-copy
/// retention (`qs_editor::recovery::MAX_AGE`) and no longer locked by any
/// process. Lock files are empty, but one hash-named file per document
/// ever opened would otherwise accumulate in the shared temp dir forever
/// — including after the owning editor was killed, when no cleanup code
/// can run. The age gate makes the check-then-remove race harmless: a
/// live editor locks its file at creation, so anything unlocked and this
/// old belongs to a dead process.
fn sweep_stale_locks(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = std::time::SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !name.starts_with("editor_") || path.extension().and_then(|e| e.to_str()) != Some("lock") {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let Ok(modified) = meta.modified() else { continue };
        if now.duration_since(modified).unwrap_or_default() <= qs_editor::recovery::MAX_AGE {
            continue;
        }
        match std::fs::OpenOptions::new().read(true).write(true).open(&path) {
            Ok(f) if f.try_lock().is_ok() => {
                drop(f);
                let _ = std::fs::remove_file(path);
            }
            _ => {}
        }
    }
}

/// Print temp files outlive the editor (`keep()` so the viewer can open
/// them after we return) — delete day-old leftovers on startup.
fn sweep_print_temps() {
    let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs(24 * 3600);
    if let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) {
        for path in entries.flatten().map(|e| e.path()) {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let old = std::fs::metadata(&path)
                .and_then(|m| m.modified())
                .map(|t| t < cutoff)
                .unwrap_or(false);
            if old && name.starts_with("quickshort_print_") && name.ends_with(".png") {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

fn main() -> anyhow::Result<()> {
    qs_platform::init_log();
    sweep_print_temps();
    let args: Vec<String> = env::args().collect();
    if args.len() > 1 {
        let path = PathBuf::from(&args[1]);
        if path.exists() {
            let lock = document_lock(&path);
            if matches!(lock, DocLock::AlreadyOpen) {
                log::warn!("qs-editor: document is already open: {}", path.display());
                return Ok(());
            }
            let _guard = match lock {
                DocLock::Acquired(f) => Some(f),
                _ => None,
            };
            if qs_editor::trim::is_video(&path) {
                qs_editor::open_video(&path)?;
            } else {
                qs_editor::open_file(&path)?;
            }
            return Ok(());
        }
    }

    // Default: blank 800x600 canvas
    let w = 800;
    let h = 600;
    let doc = Document::new(w, h, 1.0);
    let base = RgbaImage::from_pixel(w, h, image::Rgba([240, 240, 240, 255]));
    qs_editor::run_editor(doc, base, None).map_err(|e| anyhow::anyhow!("Run error: {e:?}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn document_lock_prevents_duplicate_editors_on_same_file() {
        let temp_file = std::env::temp_dir().join(format!("qs_lock_test_{}.png", std::process::id()));
        std::fs::write(&temp_file, b"test").unwrap();
        let guard1 = match document_lock(&temp_file) {
            DocLock::Acquired(f) => f,
            _ => panic!("first lock must be acquired"),
        };
        assert!(matches!(document_lock(&temp_file), DocLock::AlreadyOpen));
        drop(guard1);
        assert!(matches!(document_lock(&temp_file), DocLock::Acquired(_)));
        let _ = std::fs::remove_file(&temp_file);
    }

    #[test]
    fn stale_unlocked_locks_are_swept_but_live_or_fresh_ones_survive() {
        let dir = std::env::temp_dir().join(format!("qs_lock_sweep_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = std::time::SystemTime::now() - qs_editor::recovery::MAX_AGE
            - std::time::Duration::from_secs(60);
        let make = |name: &str, mtime: std::time::SystemTime| -> PathBuf {
            let p = dir.join(name);
            let f = std::fs::File::create(&p).unwrap();
            f.set_times(std::fs::FileTimes::new().set_modified(mtime)).unwrap();
            p
        };
        let stale = make("editor_dead.lock", old);
        let held_path = make("editor_live.lock", old);
        let held = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&held_path)
            .unwrap();
        held.try_lock().unwrap();
        let fresh = make("editor_fresh.lock", std::time::SystemTime::now());
        let other = make("notes.txt", old);

        sweep_stale_locks(&dir);

        assert!(!stale.exists(), "old unlocked lock swept");
        assert!(held_path.exists(), "old but locked file kept");
        assert!(fresh.exists(), "fresh lock kept");
        assert!(other.exists(), "non-lock files untouched");
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
