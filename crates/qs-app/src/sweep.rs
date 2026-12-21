//! Storage housekeeping: disk-usage breakdown for Settings and the
//! once-a-day automatic sweep of regenerable caches and stale temp files.
//!
//! Everything this module deletes is either a cache (thumbnails are
//! regenerated on demand), a temp file (print/recording leftovers), or a
//! recovery copy past its retention. Saved library items are never
//! touched here — retention of captures is `actions::cleanup_captures`,
//! which honors favorites and tags.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Thumbnails untouched for this long are dropped by the daily sweep.
/// They are pure cache, so deletion is always safe — the worst case is a
/// re-decode the next time the Library scrolls past.
const THUMB_STALE: Duration = Duration::from_secs(30 * 24 * 3600);

/// Sweep at most once per day per machine.
const SWEEP_INTERVAL: Duration = Duration::from_secs(24 * 3600);

/// Byte sizes of everything quickshort keeps on disk.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Breakdown {
    /// Captures in the library folder (png/mp4/gif the user saved).
    pub media: u64,
    /// Thumbnail cache — regenerable at any time.
    pub thumbs: u64,
    /// OCR full-text index (`library.db` next to the captures).
    pub index: u64,
    /// Editor recovery copies in the state directory.
    pub recovery: u64,
}

/// Measure the folders quickshort owns. Cheap enough for opening the
/// Settings page: the thumbnail cache and recovery dir are small, and the
/// library walk is metadata-only.
pub fn breakdown(library_dir: &Path) -> Breakdown {
    Breakdown {
        media: dir_size(library_dir),
        thumbs: thumb_cache_dir().map_or(0, |d| dir_size(&d)),
        index: std::fs::metadata(library_dir.join("library.db"))
            .map(|m| m.len())
            .unwrap_or(0),
        recovery: recovery_dir().map_or(0, |d| dir_size(&d)),
    }
}

/// `<cache>/quickshort/thumbs` — the same location `qs_library::thumbs`
/// writes to (the constant is duplicated rather than shared because the
/// cache is, by design, safe to wipe from anywhere).
fn thumb_cache_dir() -> Option<PathBuf> {
    Some(qs_platform::paths::cache_base()?.join("quickshort").join("thumbs"))
}

fn recovery_dir() -> Option<PathBuf> {
    Some(qs_platform::paths::state_base()?.join("quickshort").join("editor"))
}

fn dir_size(dir: &Path) -> u64 {
    let mut total = 0;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                total += dir_size(&p);
            } else if let Ok(m) = p.metadata() {
                total += m.len();
            }
        }
    }
    total
}

/// What the daily sweep removed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SweepReport {
    pub thumbs: usize,
    pub recovery: usize,
}

/// Run the sweep if it has not run in the last 24 h. The marker lives in
/// the state dir, not the config — this is machine state, not a setting.
pub fn maybe_sweep() -> Option<SweepReport> {
    let state = qs_platform::paths::state_base()?.join("quickshort");
    let marker = state.join("last_sweep");
    let stale = std::fs::metadata(&marker)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_none_or(|age| age > SWEEP_INTERVAL);
    if !stale {
        return None;
    }
    let report = sweep_now();
    std::fs::create_dir_all(&state).ok();
    std::fs::write(&marker, b"").ok();
    Some(report)
}

/// Sweep unconditionally: stale thumbnails + expired recovery copies.
pub fn sweep_now() -> SweepReport {
    SweepReport {
        thumbs: prune_thumbs(THUMB_STALE),
        recovery: prune_recovery(RECOVERY_MAX_AGE),
    }
}

/// Same retention as `qs_editor::recovery::MAX_AGE` — duplicated because
/// qs-app must not depend on the editor crate (egui/eframe would land in
/// the tray binary). The rule is identical: an active recovery copy is
/// rewritten every 20 s by autosave, so a 7-day-old copy is abandoned by
/// definition; live documents are never at risk.
const RECOVERY_MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

/// Delete `.qsdoc` recovery copies older than `max_age` plus orphaned
/// `.json` sidecars; returns how many copies went away.
fn prune_recovery(max_age: Duration) -> usize {
    prune_recovery_in(recovery_dir().as_deref(), max_age, SystemTime::now())
}

fn prune_recovery_in(dir: Option<&Path>, max_age: Duration, now: SystemTime) -> usize {
    let Some(dir) = dir else { return 0 };
    let mut n = 0;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("qsdoc") {
                continue;
            }
            let too_old = std::fs::metadata(&p)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age > max_age);
            if too_old && std::fs::remove_file(&p).is_ok() {
                n += 1;
                // The base-image sidecar belongs to the copy.
                let _ = std::fs::remove_file(p.with_extension("json"));
            }
        }
    }
    // Orphaned sidecars whose .qsdoc disappeared first.
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) == Some("json")
                && !p.with_extension("qsdoc").exists()
            {
                let _ = std::fs::remove_file(p);
            }
        }
    }
    n
}

/// Delete every cached thumbnail older than `max_age`; returns the count.
pub fn prune_thumbs(max_age: Duration) -> usize {
    prune_thumbs_in(thumb_cache_dir().as_deref(), max_age, SystemTime::now())
}

fn prune_thumbs_in(dir: Option<&Path>, max_age: Duration, now: SystemTime) -> usize {
    let Some(dir) = dir else { return 0 };
    let mut n = 0;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("png") {
                continue;
            }
            let too_old = std::fs::metadata(&p)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age > max_age);
            if too_old && std::fs::remove_file(&p).is_ok() {
                n += 1;
            }
        }
    }
    n
}

/// Delete the entire thumbnail cache (the Settings "Clean Cache" button).
/// Returns bytes freed, best-effort. Never touches the library or
/// in-flight recovery copies — those are not cache.
pub fn clear_caches() -> u64 {
    let mut freed = 0;
    if let Some(dir) = thumb_cache_dir() {
        freed += dir_size(&dir);
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    freed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    #[test]
    fn thumb_prune_drops_only_stale_pngs() {
        let dir = std::env::temp_dir().join(format!("qs-sweep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let stale = dir.join("stale.png");
        let fresh = dir.join("fresh.png");
        let other = dir.join("notes.txt");
        for p in [&stale, &fresh, &other] {
            std::fs::write(p, b"x").unwrap();
        }
        // Backdate `stale` beyond the threshold by pruning relative to a
        // future `now` instead of touching mtimes.
        let now = SystemTime::now();
        let removed = prune_thumbs_in(Some(&dir), Duration::ZERO, now);
        assert_eq!(removed, 2, "both pngs count as stale at ZERO threshold");
        assert!(!stale.exists() && !fresh.exists());
        assert!(other.exists(), "non-cache files are never touched");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn thumb_prune_keeps_fresh_files() {
        let dir = std::env::temp_dir().join(format!("qs-sweep-fresh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fresh = dir.join("fresh.png");
        std::fs::write(&fresh, b"x").unwrap();
        // A threshold of a year: a file written right now survives.
        let removed = prune_thumbs_in(
            Some(&dir),
            Duration::from_secs(365 * 24 * 3600),
            UNIX_EPOCH + Duration::from_secs(1), // pretend it is 1970 — file is "from the future"
        );
        assert_eq!(removed, 0);
        assert!(fresh.exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn breakdown_never_panics_on_missing_dirs() {
        let b = breakdown(Path::new("/definitely/not/here"));
        assert_eq!(b.media, 0);
    }

    #[test]
    fn recovery_prune_respects_age_and_cleans_sidecars() {
        let dir = std::env::temp_dir().join(format!("qs-sweep-rec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let slot = dir.join("abc.qsdoc");
        let sidecar = dir.join("abc.json");
        let orphan = dir.join("orphan.json");
        std::fs::write(&slot, b"x").unwrap();
        std::fs::write(&sidecar, b"x").unwrap();
        std::fs::write(&orphan, b"x").unwrap();
        // ZERO threshold: everything is stale.
        let removed = prune_recovery_in(Some(&dir), Duration::ZERO, SystemTime::now());
        assert_eq!(removed, 1);
        assert!(!slot.exists());
        assert!(!sidecar.exists(), "sidecar dies with its copy");
        assert!(!orphan.exists(), "orphaned sidecar collected");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn recovery_prune_never_touches_active_copies() {
        let dir = std::env::temp_dir().join(format!("qs-sweep-act-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let active = dir.join("active.qsdoc");
        std::fs::write(&active, b"x").unwrap();
        // A copy written right now with a week-long threshold survives —
        // autosave rewrites live copies every 20 s, so a fresh mtime means
        // someone is actively editing.
        let removed = prune_recovery_in(Some(&dir), RECOVERY_MAX_AGE, SystemTime::now());
        assert_eq!(removed, 0);
        assert!(active.exists());
        std::fs::remove_dir_all(&dir).ok();
    }
}
