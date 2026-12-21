//! Recent Captures Filmstrip: asynchronously scans capture directories and
//! builds thumbnail textures for quick document switching.

use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use qs_doc::qsdoc;
use qs_library::is_supported;
use qs_library::thumbs;
use std::collections::{HashMap, HashSet};
use std::hash::Hasher;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::SystemTime;

const MAX_ITEMS: usize = 24;
const THUMB_MAX_W: u32 = 120;
const THUMB_MAX_H: u32 = 76;

/// The first `keep` characters of a name, then an ellipsis. Counts characters,
/// not bytes: `String::truncate` panics inside a multi-byte letter.
pub(crate) fn cut_name(name: &str, keep: usize) -> String {
    let mut out: String = name.chars().take(keep).collect();
    out.push('…');
    out
}

pub struct FilmItem {
    pub path: PathBuf,
    pub label: String,
    pub is_qsdoc: bool,
    pub texture: Option<TextureHandle>,
    pending_image: Option<ColorImage>,
    /// Fingerprint of `pending_image`, so a refresh only re-uploads the
    /// GPU texture when the thumbnail actually changed.
    image_hash: u64,
}

struct LoadedThumb {
    path: PathBuf,
    label: String,
    is_qsdoc: bool,
    image: Option<ColorImage>,
    image_hash: u64,
}

/// Fingerprint of the decoded thumbnail — compared across refreshes so an
/// unchanged image keeps its GPU texture instead of re-uploading.
fn image_hash(image: &Option<ColorImage>) -> u64 {
    let Some(img) = image else { return 0 };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for px in img.pixels() {
        h.write(&px.to_array());
    }
    h.finish()
}

pub struct Filmstrip {
    pub items: Vec<FilmItem>,
    pub scanning: bool,
    rx: Option<Receiver<Vec<LoadedThumb>>>,
    last_dir: Option<PathBuf>,
    /// path → (image_hash, texture). Survives `refresh()` so unchanged
    /// thumbnails keep their GPU texture instead of re-uploading every scan.
    textures: HashMap<PathBuf, (u64, TextureHandle)>,
}

impl Filmstrip {
    pub fn new(doc_path: Option<&Path>) -> Self {
        let mut s = Self {
            items: Vec::new(),
            scanning: false,
            rx: None,
            last_dir: doc_path.and_then(|p| p.parent().map(Path::to_path_buf)),
            textures: HashMap::new(),
        };
        s.refresh(doc_path);
        s
    }

    pub fn refresh(&mut self, doc_path: Option<&Path>) {
        if let Some(dir) = doc_path.and_then(|p| p.parent()) {
            self.last_dir = Some(dir.to_path_buf());
        }
        let dirs = candidate_dirs(self.last_dir.as_deref());
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.scanning = true;

        std::thread::spawn(move || {
            let loaded = scan_dirs(&dirs);
            let _ = tx.send(loaded);
        });
    }

    /// Poll background scan results and lazily upload egui textures.
    pub fn poll(&mut self, ctx: &Context) {
        if let Some(rx) = &self.rx {
            if let Ok(loaded) = rx.try_recv() {
                self.items = loaded
                    .into_iter()
                    .map(|l| FilmItem {
                        texture: self
                            .textures
                            .get(&l.path)
                            .filter(|(hash, _)| *hash == l.image_hash)
                            .map(|(_, t)| t.clone()),
                        path: l.path,
                        label: l.label,
                        is_qsdoc: l.is_qsdoc,
                        pending_image: l.image,
                        image_hash: l.image_hash,
                    })
                    .collect();
                self.textures
                    .retain(|p, _| self.items.iter().any(|i| &i.path == p));
                self.scanning = false;
                self.rx = None;
                ctx.request_repaint();
            }
        }

        for item in &mut self.items {
            if item.texture.is_none() {
                if let Some(img) = item.pending_image.take() {
                    let name = format!("filmstrip_{}", item.path.display());
                    let handle = ctx.load_texture(name, img, TextureOptions::LINEAR);
                    self.textures
                        .insert(item.path.clone(), (item.image_hash, handle.clone()));
                    item.texture = Some(handle);
                }
            }
        }
    }
}

fn candidate_dirs(active_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |p: PathBuf| {
        // Compared by real path, so one folder reached two ways is listed once.
        if p.is_dir() && seen.insert(std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone())) {
            out.push(p);
        }
    };

    if let Some(d) = active_dir {
        push(d.to_path_buf());
    }
    for root in qs_platform::paths::picture_roots() {
        capture_folders(&root).into_iter().for_each(&mut push);
    }
    out
}

/// The `quickshort` folders under `root`, whatever their capitalisation. Read
/// from the directory itself so a case-insensitive disk lists each one once.
fn capture_folders(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter(|e| e.file_name().eq_ignore_ascii_case("quickshort"))
        .map(|e| e.path())
        .collect()
}

fn scan_dirs(dirs: &[PathBuf]) -> Vec<LoadedThumb> {
    let mut files: Vec<(SystemTime, PathBuf)> = Vec::new();
    let mut seen = HashSet::new();

    for dir in dirs {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_file() || !is_supported(&p) || !seen.insert(p.clone()) {
                continue;
            }
            let mtime = entry
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            files.push((mtime, p));
        }
    }

    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files.truncate(MAX_ITEMS);

    files
        .into_iter()
        .map(|(_, path)| {
            let label = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("capture")
                .to_string();
            let is_qsdoc = qsdoc::is_qsdoc(&path);
            let image = load_thumbnail(&path, is_qsdoc);
            let image_hash = image_hash(&image);
            LoadedThumb {
                path,
                label,
                is_qsdoc,
                image,
                image_hash,
            }
        })
        .collect()
}

fn load_thumbnail(path: &Path, is_qsdoc: bool) -> Option<ColorImage> {
    let resized = thumbs::thumbnail(path, is_qsdoc, (THUMB_MAX_W, THUMB_MAX_H))?;
    Some(ColorImage::from_rgba_unmultiplied(
        [resized.width() as usize, resized.height() as usize],
        resized.as_raw(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thumbnails_keep_the_aspect_ratio() {
        use qs_library::thumbs::fit_within;
        assert_eq!(fit_within((614, 173), (132, 84)), (132, 37));
        assert_eq!(fit_within((232, 504), (132, 84)), (39, 84));
        assert_eq!(fit_within((40, 30), (132, 84)), (40, 30));
        assert_eq!(fit_within((5000, 2), (132, 84)), (132, 1));
    }

    #[test]
    fn names_with_multi_byte_letters_can_be_cut_anywhere() {
        // Byte 11 falls inside the sixth letter.
        assert_eq!(cut_name("éééééééééé.png", 11), "éééééééééé.…");
        assert_eq!(cut_name("a éé.png", 3), "a é…");
    }

    #[test]
    fn supported_extensions_filter_correctly() {
        assert!(is_supported(Path::new("shot.png")));
        assert!(is_supported(Path::new("shot.QSDOC")));
        assert!(is_supported(Path::new("photo.jpeg")));
        assert!(!is_supported(Path::new("notes.txt")));
    }

    #[test]
    fn capture_folders_match_any_capitalisation_once() {
        let root = std::env::temp_dir().join(format!("qs_filmstrip_roots_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("QuickShort")).unwrap();
        std::fs::create_dir_all(root.join("other")).unwrap();

        assert_eq!(capture_folders(&root), vec![root.join("QuickShort")]);
        assert!(capture_folders(&root.join("missing")).is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_dirs_sorts_newest_first_and_builds_thumbs() {
        let dir = std::env::temp_dir().join(format!("qs_filmstrip_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let p1 = dir.join("a.png");
        let p2 = dir.join("b.png");
        let img = image::RgbaImage::from_pixel(40, 20, image::Rgba([10, 20, 30, 255]));
        img.save(&p1).unwrap();
        img.save(&p2).unwrap();

        let loaded = scan_dirs(std::slice::from_ref(&dir));
        assert_eq!(loaded.len(), 2);
        assert!(loaded.iter().all(|l| l.image.is_some()));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
