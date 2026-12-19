//! Shared thumbnail pipeline for the Library grid and the editor filmstrip.
//!
//! Both callers used to decode every capture at full resolution — a 5K
//! screenshot or a very tall scroll capture — just to shrink it to ~120 px,
//! and re-did that work on every scan. Thumbnails are instead decoded once,
//! resized, and stored on disk under `<cache>/quickshort/thumbs/`, keyed by
//! (canonical path, length, mtime, target size): a re-scan hits the cache and
//! never opens the source image. `.qsdoc` documents keep using their embedded
//! preview via `qsdoc::read_thumb`, which is cheaper than decoding the base
//! layer.
//!
//! The cache is bounded (`MAX_CACHED` files, oldest-mtime eviction) and every
//! write goes through a temp file + rename so a crash mid-encode cannot leave
//! a half-written thumbnail that would poison later reads.

use crate::{kind_of, EntryKind};
use image::RgbaImage;
use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

const MAX_CACHED: usize = 512;

#[cfg(test)]
static DECODES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// `size` shrunk to fit inside `max` with its aspect ratio kept; a smaller
/// image keeps its size. The single implementation — the Library grid and the
/// filmstrip share it.
pub fn fit_within((w, h): (u32, u32), (max_w, max_h): (u32, u32)) -> (u32, u32) {
    let scale = (max_w as f32 / w.max(1) as f32)
        .min(max_h as f32 / h.max(1) as f32)
        .min(1.0);
    let tw = ((w as f32 * scale).round() as u32).max(1);
    let th = ((h as f32 * scale).round() as u32).max(1);
    (tw, th)
}

/// The cached thumbnail for `path` at `max` bounding size, decoding and
/// caching it on first request. `None` when the source cannot be decoded.
pub fn thumbnail(path: &Path, is_qsdoc: bool, max: (u32, u32)) -> Option<RgbaImage> {
    let cached = cache_file(path, max);
    if let Some(file) = cached.as_deref() {
        if let Some(img) = image::open(file).ok().map(|i| i.to_rgba8()) {
            return Some(img);
        }
        // corrupt cache entry: drop it and fall through to a re-decode
        let _ = fs::remove_file(file);
    }

    let rgba = decode_source(path, is_qsdoc)?;
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let (tw, th) = fit_within((w, h), max);
    let small = image::imageops::thumbnail(&rgba, tw, th);
    if let Some(file) = cached {
        store(&file, &small);
    }
    Some(small)
}

/// Full-resolution decode of the source — the expensive step the cache is
/// meant to avoid on repeat scans.
fn decode_source(path: &Path, is_qsdoc: bool) -> Option<RgbaImage> {
    #[cfg(test)]
    DECODES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    if is_qsdoc || kind_of(path) == Some(EntryKind::Document) {
        if let Ok(t) = qs_doc::qsdoc::read_thumb(path) {
            return Some(t);
        }
        // old/corrupt .qsdoc may still expose a readable base layer
        return qs_doc::qsdoc::read(path).ok().map(|l| l.base);
    }
    image::open(path).ok().map(|i| i.to_rgba8())
}

/// `<cache>/quickshort/thumbs/<hash>.png` — hash of the inputs that change
/// the result, so an edited file re-thumbnails instead of serving a stale
/// image, while an untouched file always hits the same entry.
fn cache_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("QS_THUMB_CACHE_DIR") {
        return Some(PathBuf::from(dir));
    }
    Some(qs_core::paths::cache_base()?.join("quickshort").join("thumbs"))
}

fn cache_file(path: &Path, max: (u32, u32)) -> Option<PathBuf> {
    let dir = cache_dir()?;
    let meta = fs::metadata(path).ok()?;
    let mut h = DefaultHasher::new();
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()).hash(&mut h);
    meta.len().hash(&mut h);
    if let Ok(mtime) = meta.modified() {
        mtime.hash(&mut h);
    }
    max.hash(&mut h);
    Some(dir.join(format!("{:016x}.png", h.finish())))
}

/// Write via a sibling temp file + rename; the cache dir is created with it.
fn store(file: &Path, img: &RgbaImage) {
    let Some(dir) = file.parent() else { return };
    if fs::create_dir_all(dir).is_err() {
        return;
    }
    let tmp = dir.join(format!(
        ".{}-{}.tmp.png",
        file.file_name().and_then(|n| n.to_str()).unwrap_or("thumb"),
        std::process::id()
    ));
    let ok = img.save(&tmp).is_ok() && fs::rename(&tmp, file).is_ok();
    if !ok {
        let _ = fs::remove_file(&tmp);
        return;
    }
    evict(dir);
}

/// Oldest-mtime eviction once the cache passes `MAX_CACHED` entries.
fn evict(dir: &Path) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "png"))
        .filter_map(|e| {
            let mtime = e.metadata().and_then(|m| m.modified()).ok()?;
            Some((mtime, e.path()))
        })
        .collect();
    if files.len() <= MAX_CACHED {
        return;
    }
    files.sort_by_key(|(mtime, _)| *mtime);
    for (_, path) in files.drain(..files.len() - MAX_CACHED) {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(path: &Path, w: u32, h: u32) {
        let img = RgbaImage::from_pixel(w, h, image::Rgba([200, 60, 30, 255]));
        img.save(path).unwrap();
    }

    #[test]
    fn fits_inside_the_box_and_never_upscales() {
        assert_eq!(fit_within((400, 200), (120, 76)), (120, 60));
        assert_eq!(fit_within((60, 40), (120, 76)), (60, 40));
        assert_eq!(fit_within((0, 0), (120, 76)), (1, 1));
    }

    /// The cache tests share one env-var dir and the global DECODES
    /// counter — running them in parallel lets one test's writes fail
    /// the other's entry-count/decode asserts. Serialize them.
    fn cache_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn test_cache_dir() -> &'static Path {
        use std::sync::OnceLock;
        static DIR: OnceLock<PathBuf> = OnceLock::new();
        DIR.get_or_init(|| {
            let d = std::env::temp_dir().join(format!("qs-thumbs-test-{}", std::process::id()));
            let _ = fs::remove_dir_all(&d);
            fs::create_dir_all(&d).unwrap();
            std::env::set_var("QS_THUMB_CACHE_DIR", &d);
            d
        })
    }

    #[test]
    fn a_thumbnail_is_written_to_disk_and_reused() {
        let _lock = cache_lock();
        let cache = test_cache_dir();
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("shot.png");
        png(&src, 640, 480);

        let first = thumbnail(&src, false, (120, 76)).expect("first decode");
        assert_eq!(first.dimensions(), (101, 76));
        let entries = fs::read_dir(cache).unwrap().count();
        assert!(entries >= 1, "cache entry written");

        // second request: served from the cache file — the source is
        // never decoded again
        let before = DECODES.load(std::sync::atomic::Ordering::Relaxed);
        let second = thumbnail(&src, false, (120, 76)).expect("cache hit");
        assert_eq!(second.dimensions(), (101, 76));
        assert_eq!(DECODES.load(std::sync::atomic::Ordering::Relaxed), before);
        assert_eq!(fs::read_dir(cache).unwrap().count(), entries);
    }

    #[test]
    fn a_changed_source_produces_a_new_entry() {
        let _lock = cache_lock();
        test_cache_dir();
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("shot.png");
        png(&src, 640, 480);
        let first = thumbnail(&src, false, (120, 76)).unwrap();

        // rewrite with different bytes + mtime
        std::thread::sleep(std::time::Duration::from_millis(5));
        png(&src, 800, 400);
        let second = thumbnail(&src, false, (120, 76)).unwrap();
        assert_eq!(second.dimensions(), (120, 60));
        assert_ne!(first.dimensions(), second.dimensions());
    }
}
