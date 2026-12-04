//! Crash-recovery copies of the document being edited.
//!
//! A recovery copy lives in the user's state directory ([`state_dir`])
//! and only exists while the document holds edits that are not on disk yet.
//! It is rewritten during editing and removed as soon as the document is
//! saved or the edits are discarded, so a leftover copy after a restart means
//! the previous session died before it could reach the real file.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Minimum delay between two autosave writes.
pub const AUTOSAVE_INTERVAL: Duration = Duration::from_secs(20);

/// Recovery copies older than this are deleted on startup.
pub const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

const UNTITLED_PREFIX: &str = "untitled-";

/// `quickshort/editor` in the user's state directory, holding recovery copies.
pub fn state_dir() -> Option<PathBuf> {
    Some(qs_core::paths::state_base()?.join("quickshort").join("editor"))
}

/// Recovery-copy path for `doc_path` inside `dir`.
///
/// A document with a path is keyed by the hash of its absolute path, so the
/// same file reopened always finds the same slot. A document without a path
/// has no stable name and gets a process-scoped slot instead.
pub fn slot_in(dir: &Path, doc_path: Option<&Path>) -> PathBuf {
    match doc_path {
        Some(p) => {
            let mut h = DefaultHasher::new();
            stable_path(p).to_string_lossy().hash(&mut h);
            dir.join(format!("{:016x}.qsdoc", h.finish()))
        }
        None => dir.join(format!("{UNTITLED_PREFIX}{}.qsdoc", std::process::id())),
    }
}

/// The absolute spelling of `p`, the same before and after the file exists: a
/// document opened from an image has no `.qsdoc` until its first save, and the
/// copy made before that save must be the one the save removes.
fn stable_path(p: &Path) -> PathBuf {
    if let Ok(abs) = fs::canonicalize(p) {
        return abs;
    }
    let dir = p
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    match (fs::canonicalize(dir), p.file_name()) {
        (Ok(dir), Some(name)) => dir.join(name),
        _ => p.to_path_buf(),
    }
}

/// [`slot_in`] for the real state directory, `None` when the OS gives us no
/// place to write.
pub fn slot_path(doc_path: Option<&Path>) -> Option<PathBuf> {
    state_dir().map(|d| slot_in(&d, doc_path))
}

/// Removes the recovery copy; a missing file is not an error.
pub fn clear(slot: &Path) {
    let _ = fs::remove_file(slot);
    let _ = fs::remove_file(slot.with_extension("tmp"));
}

fn modified(p: &Path) -> Option<SystemTime> {
    fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// True when the recovery copy holds edits the saved file does not have.
///
/// An unsaved document has no file to compare against, so any copy counts.
pub fn is_newer(slot: &Path, doc: Option<&Path>) -> bool {
    let Some(copy_m) = modified(slot) else {
        return false;
    };
    match doc.and_then(modified) {
        Some(doc_m) => copy_m > doc_m,
        None => true,
    }
}

/// Every recovery copy in `dir`.
fn copies_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("qsdoc"))
        .collect()
}

/// Deletes the copies in `dir` last written more than `max_age` before `now`.
fn prune_in(dir: &Path, max_age: Duration, now: SystemTime) -> usize {
    copies_in(dir)
        .into_iter()
        .filter(|p| {
            now.duration_since(modified(p).unwrap_or(now))
                .map(|age| age > max_age)
                .unwrap_or(false)
        })
        .inspect(|p| clear(p))
        .count()
}

/// Deletes recovery copies older than `max_age`; returns how many went away.
///
/// A copy holds the unredacted base image, so none may stay behind for good,
/// whichever document it belongs to.
pub fn prune_old(max_age: Duration) -> usize {
    state_dir().map_or(0, |dir| prune_in(&dir, max_age, SystemTime::now()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("qs-recovery-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn same_document_always_maps_to_the_same_slot() {
        let dir = scratch("stable");
        let doc = dir.join("capture.qsdoc");
        fs::write(&doc, b"x").unwrap();
        assert_eq!(slot_in(&dir, Some(&doc)), slot_in(&dir, Some(&doc)));
        // a relative and an absolute spelling of the same file must agree
        let cwd = std::env::current_dir().unwrap();
        if let Ok(rel) = doc.strip_prefix(&cwd) {
            assert_eq!(slot_in(&dir, Some(&doc)), slot_in(&dir, Some(rel)));
        }
    }

    /// A document opened from an image has no `.qsdoc` until its first save;
    /// the copy made before that save must be the one the save removes.
    #[test]
    fn first_save_keeps_the_slot() {
        let dir = scratch("first-save");
        let real = dir.join("real");
        fs::create_dir_all(&real).unwrap();
        // a path whose canonical spelling differs from the one given
        let doc = dir.join("real").join("..").join("real").join("capture.qsdoc");
        let before = slot_in(&dir, Some(&doc));
        fs::write(&doc, b"x").unwrap();
        assert_eq!(before, slot_in(&dir, Some(&doc)));
    }

    #[test]
    fn different_documents_get_different_slots() {
        let dir = scratch("distinct");
        let a = dir.join("a.qsdoc");
        let b = dir.join("b.qsdoc");
        assert_ne!(slot_in(&dir, Some(&a)), slot_in(&dir, Some(&b)));
    }

    #[test]
    fn untitled_slots_are_per_process() {
        let dir = scratch("untitled");
        let slot = slot_in(&dir, None);
        let name = slot.file_name().unwrap().to_str().unwrap().to_string();
        assert!(name.starts_with(UNTITLED_PREFIX));
        assert!(name.contains(&std::process::id().to_string()));
    }

    #[test]
    fn copy_without_a_saved_file_counts_as_newer() {
        let dir = scratch("newer-none");
        let slot = dir.join("s.qsdoc");
        fs::write(&slot, b"x").unwrap();
        assert!(is_newer(&slot, None));
    }

    #[test]
    fn copy_is_only_newer_when_it_beat_the_file() {
        let dir = scratch("newer-cmp");
        let slot = dir.join("s.qsdoc");
        let doc = dir.join("d.qsdoc");
        fs::write(&doc, b"x").unwrap();
        std::thread::sleep(Duration::from_millis(20));
        fs::write(&slot, b"y").unwrap();
        assert!(is_newer(&slot, Some(&doc)));
        std::thread::sleep(Duration::from_millis(20));
        fs::write(&doc, b"z").unwrap();
        assert!(!is_newer(&slot, Some(&doc)));
    }

    #[test]
    fn missing_copy_is_never_recovered() {
        let dir = scratch("missing");
        assert!(!is_newer(&dir.join("nope.qsdoc"), None));
    }

    #[test]
    fn old_copies_are_pruned_whether_or_not_the_document_was_saved() {
        let dir = scratch("prune");
        let untitled = slot_in(&dir, None);
        let saved = dir.join("0123456789abcdef.qsdoc");
        let other = dir.join("notes.txt");
        for p in [&untitled, &saved, &other] {
            fs::write(p, b"x").unwrap();
        }
        let now = SystemTime::now();
        assert_eq!(prune_in(&dir, MAX_AGE, now), 0);
        let later = now + MAX_AGE + Duration::from_secs(60);
        assert_eq!(prune_in(&dir, MAX_AGE, later), 2);
        assert!(!untitled.exists() && !saved.exists() && other.exists());
    }

    #[test]
    fn clear_is_idempotent() {
        let dir = scratch("clear");
        let slot = dir.join("s.qsdoc");
        fs::write(&slot, b"x").unwrap();
        clear(&slot);
        clear(&slot);
        assert!(!slot.exists());
    }
}
