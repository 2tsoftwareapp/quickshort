//! Library view: browse, search, tag and prune the capture folder.
//!
//! Scanning and thumbnail decoding happen on worker threads; this module only
//! paints state it already owns, so no frame ever waits on the filesystem.

use crate::components;
use crate::theme;
use eframe::egui::{
    self, Align2, Color32, ColorImage, CornerRadius, FontId, Pos2, Rect, TextureHandle,
    TextureOptions, Vec2,
};
use qs_library::{
    index, query, scan, DateFilter, EntryKind, FilterState, IndexState, LibraryEntry, LibraryIndex,
    Sort,
};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

/// Box a row's thumbnail is drawn in.
const THUMB_W: u32 = 132;
const THUMB_H: u32 = 84;
/// Tall enough to hold the 84 px thumbnail with breathing room; a shorter
/// row let the thumbnail bleed into the next one.
const ROW_H: f32 = 92.0;
/// Fixed star column, then a gap, then the thumbnail: keeps every row aligned.
const STAR_COL: f32 = 34.0;
const GAP: f32 = 8.0;
/// Footer height assumed until the first frame has measured it.
const FOOTER_H: f32 = 48.0;
/// The list never shrinks below this, even in a tiny window.
const LIST_MIN_H: f32 = 60.0;
/// Thumbnails requested but not yet returned; keeps the worker from being
/// flooded when a 10k-entry folder is filtered to everything.
const MAX_INFLIGHT: usize = 12;

struct ScanOutcome {
    entries: Vec<LibraryEntry>,
    index: Option<LibraryIndex>,
    notice: Option<String>,
    read_only: bool,
    error: Option<String>,
}

/// Background OCR indexer feeding the full-text `Memory` index, so a large
/// library never OCRs on the UI thread. Jobs are whole file paths; results
/// come back as `(path, text)` and are upserted into the index by `show`.
struct Indexer {
    jobs: Sender<PathBuf>,
    done: Receiver<(PathBuf, String)>,
    queued: HashSet<PathBuf>,
}

impl Indexer {
    fn start() -> Self {
        let lang = crate::prefs::AppPrefs::load().ocr_lang;
        let (jobs_tx, jobs_rx) = mpsc::channel::<PathBuf>();
        let (done_tx, done_rx) = mpsc::channel::<(PathBuf, String)>();
        let worker_lang = lang.clone();
        std::thread::spawn(move || {
            for path in jobs_rx {
                let text = index_text(&path, &worker_lang).unwrap_or_default();
                if done_tx.send((path, text)).is_err() {
                    break;
                }
            }
        });
        Self {
            jobs: jobs_tx,
            done: done_rx,
            queued: HashSet::new(),
        }
    }

    fn queue(&mut self, path: PathBuf) {
        if self.queued.contains(&path) {
            return;
        }
        if self.jobs.send(path.clone()).is_ok() {
            self.queued.insert(path);
        }
    }
}

/// Read a capture (qsdoc base or plain image) and run OCR on it. Done on the
/// indexer thread — `qs_ocr` spawns the platform engine per image.
fn index_text(path: &Path, lang: &str) -> Option<String> {
    let img = if qs_library::kind_of(path) == Some(EntryKind::Document) {
        qs_doc::qsdoc::read(path).ok().map(|l| l.base)
    } else {
        image::open(path).ok().map(|d| d.to_rgba8())
    }?;
    qs_ocr::extract_text(&img, lang).ok()
}

fn scan_library(dir: &Path) -> ScanOutcome {
    let (loaded, notice, read_only) = match index::load(dir) {
        IndexState::Ready(idx) => (Some(idx), None, false),
        IndexState::Rebuild { notice } => (None, (!notice.is_empty()).then_some(notice), false),
        IndexState::TooNew { notice, .. } => (None, Some(notice), true),
    };
    match scan::read_dir(dir) {
        Ok(scanned) => {
            let merged = index::merge(loaded.as_ref(), scanned);
            ScanOutcome {
                entries: merged.entries.values().cloned().collect(),
                index: Some(merged),
                notice,
                read_only,
                error: None,
            }
        }
        Err(e) => ScanOutcome {
            entries: Vec::new(),
            index: None,
            notice,
            read_only,
            error: Some(format!("{e:#}")),
        },
    }
}

fn thumb_image(path: &Path) -> Option<ColorImage> {
    let is_doc = scan::kind_of(path) == Some(EntryKind::Document);
    let small = qs_library::thumbs::thumbnail(path, is_doc, (THUMB_W, THUMB_H))?;
    Some(ColorImage::from_rgba_unmultiplied(
        [small.width() as usize, small.height() as usize],
        small.as_raw(),
    ))
}

/// Lazily-started worker that decodes thumbnails off the UI thread.
struct Thumbs {
    jobs: Sender<PathBuf>,
    done: Receiver<(PathBuf, Option<ColorImage>)>,
    inflight: usize,
    /// `None` records "requested and failed" so a broken file is not retried
    /// every frame.
    map: HashMap<PathBuf, Option<TextureHandle>>,
}

impl Thumbs {
    fn start() -> Self {
        let (job_tx, job_rx) = mpsc::channel::<PathBuf>();
        let (res_tx, res_rx) = mpsc::channel();
        std::thread::spawn(move || {
            for path in job_rx {
                let image = thumb_image(&path);
                if res_tx.send((path, image)).is_err() {
                    break;
                }
            }
        });
        Self {
            jobs: job_tx,
            done: res_rx,
            inflight: 0,
            map: HashMap::new(),
        }
    }
}

/// What the view wants the editor to do after this frame.
#[derive(Debug, Clone, PartialEq)]
pub enum LibraryAction {
    Open(PathBuf),
    Reveal(PathBuf),
}

pub struct Library {
    pub open: bool,
    dir: PathBuf,
    index: Option<LibraryIndex>,
    entries: Vec<LibraryEntry>,
    filter: FilterState,
    notice: Option<String>,
    read_only: bool,
    error: Option<String>,
    scanning: bool,
    scan_rx: Option<(PathBuf, Receiver<ScanOutcome>)>,
    thumbs: Thumbs,
    selected: BTreeSet<String>,
    anchor: Option<String>,
    tag_draft: String,
    /// Last persistence failure, shown until the next successful write.
    write_error: Option<String>,
    /// Footer height measured last frame; the list leaves this much free.
    footer_h: f32,
    /// OCR full-text index (`None` until text search is first enabled or a
    /// query with the index on actually needs it).
    memory: Option<qs_library::memory::Memory>,
    indexer: Indexer,
    /// "Search inside captures" — persisted as `index_text` in config.
    index_enabled: bool,
    /// Query the `search_hits` set was built for; re-queried when it changes.
    hits_query: String,
    /// In-flight bulk export, if any: progress so far, total, cancel flag,
    /// worker result channel.
    export: Option<ExportState>,
    /// Draft export options shown in the footer row.
    export_format: qs_library::export::ExportFormat,
    export_quality: u8,
}

/// Shared state of one bulk export running on a worker thread.
struct ExportState {
    progress: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    total: usize,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    rx: Receiver<qs_library::export::ExportOutcome>,
}

impl ExportState {
    fn start(
        files: Vec<PathBuf>,
        out_dir: PathBuf,
        format: qs_library::export::ExportFormat,
        quality: u8,
    ) -> Self {
        let total = files.len();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let progress = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (tx, rx) = mpsc::channel();
        let cancel_worker = cancel.clone();
        let progress_worker = progress.clone();
        std::thread::spawn(move || {
            let outcome = qs_library::export::export_batch(
                &files,
                &out_dir,
                format,
                quality,
                &cancel_worker,
                |done, _| {
                    progress_worker.store(done, std::sync::atomic::Ordering::Relaxed);
                },
            );
            let _ = tx.send(outcome);
        });
        Self {
            progress,
            total,
            cancel,
            rx,
        }
    }

    fn done(&self) -> usize {
        self.progress.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Default for Library {
    fn default() -> Self {
        Self {
            open: false,
            dir: PathBuf::new(),
            index: None,
            entries: Vec::new(),
            filter: FilterState::default(),
            notice: None,
            read_only: false,
            error: None,
            scanning: false,
            scan_rx: None,
            thumbs: Thumbs::start(),
            selected: BTreeSet::new(),
            anchor: None,
            tag_draft: String::new(),
            write_error: None,
            footer_h: FOOTER_H,
            memory: None,
            indexer: Indexer::start(),
            index_enabled: crate::prefs::AppPrefs::load().index_text,
            hits_query: String::new(),
            export: None,
            export_format: qs_library::export::ExportFormat::Png,
            export_quality: 90,
        }
    }
}

impl Library {
    pub fn toggle(&mut self) {
        self.open = !self.open;
        if self.open && self.entries.is_empty() && !self.scanning {
            self.refresh();
        }
    }

    /// Point the view at a capture folder, rescanning when it changes.
    pub fn set_dir(&mut self, dir: PathBuf) {
        if self.dir == dir {
            return;
        }
        self.dir = dir;
        self.entries.clear();
        self.index = None;
        self.thumbs.map.clear();
        self.selected.clear();
        self.anchor = None;
        if self.open {
            self.refresh();
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Entries currently indexed (before the search/type/date filters).
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn is_scanning(&self) -> bool {
        self.scanning
    }

    /// File names currently selected, sorted for a stable assertion.
    pub fn selected_names(&self) -> Vec<String> {
        self.selected.iter().cloned().collect()
    }

    /// Notice shown under the toolbar (corrupt index, newer index, …).
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// True when the index on disk belongs to a newer build and must not be
    /// overwritten.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Folder-level failure (unreadable directory), if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub fn refresh(&mut self) {
        let dir = self.dir.clone();
        if dir.as_os_str().is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let scan_dir = dir.clone();
        std::thread::spawn(move || {
            let _ = tx.send(scan_library(&scan_dir));
        });
        self.scan_rx = Some((dir, rx));
        self.scanning = true;
    }

    fn poll_scan(&mut self) {
        let Some((_, rx)) = &self.scan_rx else {
            return;
        };
        match rx.try_recv() {
            Ok(outcome) => {
                self.scan_rx = None;
                self.scanning = false;
                self.notice = outcome.notice;
                self.read_only = outcome.read_only;
                self.error = outcome.error;
                self.index = outcome.index;
                self.entries = outcome.entries;
                let present: BTreeSet<String> =
                    self.entries.iter().map(|e| e.file_name.clone()).collect();
                self.selected.retain(|n| present.contains(n));
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => {
                self.scan_rx = None;
                self.scanning = false;
                self.error = Some("Capture folder scan stopped unexpectedly.".to_string());
            }
        }
        if !self.scanning {
            self.queue_stale();
        }
    }

    /// The OCR index, opened lazily so the disabled path never touches disk.
    fn memory(&mut self) -> Option<&mut qs_library::memory::Memory> {
        if self.memory.is_none() {
            match qs_library::memory::Memory::open_default() {
                Ok(mem) => self.memory = Some(mem),
                Err(e) => {
                    self.error = Some(format!("Could not open the text index: {e:#}"));
                    return None;
                }
            }
        }
        self.memory.as_mut()
    }

    /// Queue every entry whose index record is missing or stale. Runs once
    /// per scan (and when the toggle flips on) — `stale` is one indexed
    /// lookup per file, off the OCR path entirely.
    fn queue_stale(&mut self) {
        if !self.index_enabled {
            return;
        }
        let paths: Vec<PathBuf> = self
            .entries
            .iter()
            .map(|e| e.path(&self.dir))
            .collect();
        let mut stale = Vec::new();
        if let Some(mem) = self.memory() {
            for path in paths {
                if mem.stale(&path).unwrap_or(false) {
                    stale.push(path);
                }
            }
        }
        for path in stale {
            self.indexer.queue(path);
        }
    }

    fn poll_indexer(&mut self, ctx: &egui::Context) {
        let mut indexed_any = false;
        while let Ok((path, text)) = self.indexer.done.try_recv() {
            self.indexer.queued.remove(&path);
            if let Some(mem) = self.memory() {
                let _ = mem.upsert(&path, &text);
            }
            indexed_any = true;
        }
        if indexed_any {
            // New text can change which entries a query hits.
            self.hits_query.clear();
        }
        if !self.indexer.queued.is_empty() {
            // Keep draining without burning frames — OCR takes seconds per image.
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
    }

    /// Fill `filter.content_hits` from the index when text search is on and
    /// the query is non-empty; re-queries only when the query or the index
    /// changed (an FTS lookup stays under a few ms at library sizes).
    fn refresh_hits(&mut self) {
        let needle = self.filter.search.trim().to_string();
        if !self.index_enabled || needle.is_empty() {
            self.filter.content_hits = None;
            self.hits_query.clear();
            return;
        }
        if self.hits_query != needle {
            self.hits_query = needle.clone();
            let hits = self.memory().and_then(|mem| mem.search(&needle).ok());
            self.filter.content_hits = hits.map(|paths| {
                paths
                    .iter()
                    .filter_map(|p| Path::new(p).file_name().map(|n| n.to_string_lossy().into_owned()))
                    .collect()
            });
        }
    }

    fn poll_thumbs(&mut self, ctx: &egui::Context) {
        while let Ok((path, image)) = self.thumbs.done.try_recv() {
            self.thumbs.inflight = self.thumbs.inflight.saturating_sub(1);
            match image {
                Some(image) => {
                    let name = format!("lib_thumb:{}", path.display());
                    let texture = ctx.load_texture(name, image, TextureOptions::LINEAR);
                    self.thumbs.map.insert(path, Some(texture));
                }
                None => {
                    self.thumbs.map.insert(path, None);
                }
            }
        }
    }

    fn request_thumb(&mut self, path: &Path) {
        if self.thumbs.inflight >= MAX_INFLIGHT || self.thumbs.map.contains_key(path) {
            return;
        }
        if self.thumbs.jobs.send(path.to_path_buf()).is_ok() {
            self.thumbs.inflight += 1;
        }
    }

    /// Write annotations back. Refused when the on-disk index belongs to a newer
    /// build, so this build never destroys annotations it cannot read.
    fn persist(&mut self) -> bool {
        if self.read_only {
            self.write_error = Some(
                "Library index was written by a newer quickshort; changes are not saved."
                    .to_string(),
            );
            return false;
        }
        let Some(index) = &self.index else {
            self.write_error = Some("No library index to save yet.".to_string());
            return false;
        };
        match index::save(&self.dir, index) {
            Ok(()) => {
                self.write_error = None;
                true
            }
            Err(e) => {
                self.write_error = Some(format!("Could not save library index: {e:#}"));
                false
            }
        }
    }

    /// The mutable entry the footer edits, when exactly one row is selected.
    fn sole_selection(&self) -> Option<&str> {
        if self.selected.len() != 1 {
            return None;
        }
        self.selected.iter().next().map(String::as_str)
    }

    /// Apply one annotation change and write it out. `change` reports whether
    /// it did anything; the index is updated *after* it runs, so what lands
    /// on disk is what the view shows.
    fn update_entry(&mut self, name: &str, change: impl FnOnce(&mut LibraryEntry) -> bool) {
        let Some(entry) = self.entries.iter_mut().find(|e| e.file_name == name) else {
            return;
        };
        if !change(entry) {
            return;
        }
        if let Some(index) = &mut self.index {
            index.entries.insert(name.to_string(), entry.clone());
        }
        self.persist();
    }

    /// The Library takes over the editor's canvas area (Esc or "Back to
    /// image" returns) instead of floating as a window over it.
    pub fn show(&mut self, ui: &mut egui::Ui) -> Option<LibraryAction> {
        if !self.open {
            return None;
        }
        let ctx = ui.ctx().clone();
        self.poll_scan();
        self.poll_thumbs(&ctx);
        self.poll_indexer(&ctx);
        self.refresh_hits();
        egui::Frame::NONE
            .fill(theme::bg_inspector_bot())
            .inner_margin(egui::Margin::same(qs_theme::space::LG as i8))
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Library")
                            .size(qs_theme::font::TITLE as f32)
                            .strong(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if components::pill_button(ui, "Back to image", "Return to the editor (Esc)") {
                            self.open = false;
                        }
                    });
                });
                ui.add_space(qs_theme::space::SM as f32);
                self.body(ui)
            })
            .inner
    }

    fn body(&mut self, ui: &mut egui::Ui) -> Option<LibraryAction> {
        let action = None;
        self.toolbar(ui);
        ui.add_space(qs_theme::space::SM as f32);

        if let Some(err) = &self.error {
            self.banner(ui, err, theme::danger_red());
        }
        if let Some(note) = &self.notice {
            self.banner(ui, note, theme::amber_orange());
        }
        if let Some(err) = &self.write_error {
            self.banner(ui, err, theme::danger_red());
        }

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let total = self.entries.len();
        let names: Vec<String> = self
            .filter
            .apply(self.entries.iter(), now)
            .into_iter()
            .map(|e| e.file_name.clone())
            .collect();

        // Keyboard route through the library. Without it the view is
        // mouse-only, which is both an accessibility gap and the reason this
        // feature could not be exercised on a machine where synthetic clicks
        // are blocked. Typing in the search or tag field takes precedence.
        let mut action = action;
        if ui.memory(|m| m.focused().is_none()) {
            let (down, up, enter, esc, delete, select_all) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::ArrowDown),
                    i.key_pressed(egui::Key::ArrowUp),
                    i.key_pressed(egui::Key::Enter),
                    i.key_pressed(egui::Key::Escape),
                    i.modifiers.command && i.key_pressed(egui::Key::Backspace),
                    i.modifiers.command && i.key_pressed(egui::Key::A),
                )
            });
            if select_all {
                // Select-all is scoped to what the filter shows, so a searched
                // batch ("all of tag:client-x") is one keystroke away.
                self.selected = names.iter().cloned().collect();
                self.anchor = names.first().cloned();
            }
            if esc {
                self.open = false;
            }
            if (down || up) && !names.is_empty() {
                let current = self
                    .selected
                    .iter()
                    .next()
                    .and_then(|n| names.iter().position(|x| x == n));
                let next = match current {
                    Some(i) if down => (i + 1).min(names.len() - 1),
                    Some(i) => i.saturating_sub(1),
                    None => 0,
                };
                self.selected.clear();
                self.selected.insert(names[next].clone());
                self.anchor = Some(names[next].clone());
            }
            if enter && self.selected.len() == 1 {
                if let Some(name) = self.selected.iter().next() {
                    if let Some(entry) = self.entries.iter().find(|e| &e.file_name == name) {
                        action = Some(LibraryAction::Open(entry.path(&self.dir)));
                    }
                }
            }
            if delete && !self.read_only && !self.selected.is_empty() {
                self.trash_selected();
            }
        }

        ui.horizontal(|ui| {
            let summary = if self.scanning {
                "Scanning…".to_string()
            } else if self.filter.search.trim().is_empty()
                && self.filter.kind.is_none()
                && self.filter.tag.is_none()
                && !self.filter.favorites_only
                && self.filter.date == DateFilter::All
            {
                format!("{total} captures")
            } else {
                format!("{} of {total} captures", names.len())
            };
            ui.label(
                egui::RichText::new(summary)
                    .size(qs_theme::font::SMALL as f32)
                    .color(theme::text_tertiary()),
            );
            if let Some(dir) = self.dir.to_str() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // A long folder path is cut short rather than written over
                    // the count and past the window edge.
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(dir)
                                .size(qs_theme::font::CAPTION as f32)
                                .color(theme::text_tertiary()),
                        )
                        .truncate(),
                    );
                });
            }
        });
        ui.add_space(qs_theme::space::XS as f32);
        if names.is_empty() {
            components::empty_state(
                ui,
                if self.scanning {
                    "Scanning the capture folder…"
                } else if total == 0 {
                    "No captures yet"
                } else {
                    "Nothing matches these filters"
                },
                "New captures appear here automatically.",
                None,
            );
        } else {
            let mut clicked: Option<(String, bool, bool)> = None;
            let mut open_row: Option<PathBuf> = None;
            let mut star_hit: Option<String> = None;
            let footer_h = if self.selected.is_empty() {
                0.0
            } else {
                self.footer_h
            };
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                // measured from what is left, not from the window: tag chips
                // and banners above must shorten the list, not push the
                // footer out of view
                .max_height((ui.available_height() - footer_h).max(LIST_MIN_H))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for name in &names {
                        let Some(entry) = self.entries.iter().find(|e| &e.file_name == name) else {
                            continue;
                        };
                        let path = entry.path(&self.dir);
                        let selected = self.selected.contains(name);
                        let thumb = self.thumbs.map.get(&path).and_then(|t| t.as_ref());
                        let hit = self.row(ui, entry, selected, thumb);
                        match hit {
                            RowHit::None => {}
                            RowHit::Click { cmd, shift } => {
                                clicked = Some((name.clone(), cmd, shift))
                            }
                            RowHit::Star => star_hit = Some(name.clone()),
                            RowHit::Open => open_row = Some(path.clone()),
                        }
                        if thumb.is_none() && !self.thumbs.map.contains_key(&path) {
                            self.request_thumb(&path);
                        }
                    }
                });
            if let Some(name) = star_hit {
                self.update_entry(&name, |entry| {
                    entry.favorite = !entry.favorite;
                    true
                });
            }
            if let Some((name, cmd, shift)) = clicked {
                self.select(&name, cmd, shift, &names);
            }
            if let Some(path) = open_row {
                action = Some(LibraryAction::Open(path));
            }
        }

        // An empty footer is just a hairline eating 90 px of list space.
        if !self.selected.is_empty() {
            let top = ui.cursor().top();
            ui.separator();
            if let Some(act) = self.footer(ui) {
                action = Some(act);
            }
            let used = ui.min_rect().bottom() - top;
            if (used - self.footer_h).abs() > 0.5 {
                self.footer_h = used;
                ui.ctx().request_repaint();
            }
        }
        action
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        // Two deliberate rows instead of one wrapping row: a separator inside a
        // wrapped row leaves a stray `|` at the start of the next line.
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Search")
                    .size(qs_theme::font::SMALL as f32)
                    .color(theme::text_secondary()),
            );
            // The field takes the slack and Refresh sits on the far edge, so
            // the row has no dead gap at any width.
            let field_w = (ui.available_width() - 96.0).max(150.0);
            ui.add(
                egui::TextEdit::singleline(&mut self.filter.search)
                    .hint_text("name or tag")
                    .desired_width(field_w),
            );
            if self.scanning {
                ui.label(
                    egui::RichText::new("Scanning…")
                        .size(qs_theme::font::SMALL as f32)
                        .color(theme::text_tertiary()),
                );
            } else if components::pill_button(ui, "Refresh", "Rescan the folder") {
                self.refresh();
            }
        });

        ui.add_space(qs_theme::space::MD as f32);
        ui.horizontal(|ui| {
            let mut kind = self.filter.kind;
            if components::status_pill(ui, "All", kind.is_none(), "Every file type") {
                kind = None;
            }
            if components::status_pill(ui, "Images", kind == Some(EntryKind::Image), "") {
                kind = Some(EntryKind::Image);
            }
            if components::status_pill(ui, "Docs", kind == Some(EntryKind::Document), "") {
                kind = Some(EntryKind::Document);
            }
            self.filter.kind = kind;
            if components::status_pill(
                ui,
                "Text",
                self.index_enabled,
                "Search text inside captures — background OCR index",
            ) {
                self.index_enabled = !self.index_enabled;
                let _ = crate::prefs::AppPrefs::save_index_text(self.index_enabled);
                if self.index_enabled {
                    self.queue_stale();
                } else {
                    self.filter.content_hits = None;
                    self.hits_query.clear();
                }
            }
            if self.index_enabled {
                if components::pill_button(
                    ui,
                    "Clear index",
                    "Erase the OCR text index; the next scan rebuilds it",
                ) {
                    if let Some(mem) = self.memory() {
                        let _ = mem.clear();
                    }
                    self.queue_stale();
                }
                if !self.indexer.queued.is_empty() {
                    ui.label(
                        egui::RichText::new(format!("Indexing {}…", self.indexer.queued.len()))
                            .size(qs_theme::font::SMALL as f32)
                            .color(theme::text_tertiary()),
                    );
                }
            }

            ui.add_space(qs_theme::space::LG as f32);
            let mut date = self.filter.date;
            for option in [
                DateFilter::All,
                DateFilter::Today,
                DateFilter::Last7Days,
                DateFilter::Last30Days,
            ] {
                if components::status_pill(ui, option.label(), date == option, "") {
                    date = option;
                }
            }
            self.filter.date = date;
        });

        ui.add_space(qs_theme::space::SM as f32);
        ui.horizontal(|ui| {
            let mut sort = self.filter.sort;
            for option in [Sort::Newest, Sort::Oldest, Sort::Name] {
                if components::status_pill(ui, option.label(), sort == option, "") {
                    sort = option;
                }
            }
            self.filter.sort = sort;

            ui.add_space(qs_theme::space::XL as f32);
            if components::status_pill(
                ui,
                "Favourites",
                self.filter.favorites_only,
                "Only favourites",
            ) {
                self.filter.favorites_only = !self.filter.favorites_only;
            }
        });

        let tags = index::all_tags(self.entries.iter());
        if !tags.is_empty() {
            ui.add_space(qs_theme::space::SM as f32);
            ui.horizontal_wrapped(|ui| {
                if components::status_pill(ui, "All tags", self.filter.tag.is_none(), "") {
                    self.filter.tag = None;
                }
                for tag in tags {
                    let active = self.filter.tag.as_deref() == Some(tag.as_str());
                    if components::status_pill(ui, &tag, active, "") {
                        self.filter.tag = if active { None } else { Some(tag) };
                    }
                }
            });
        }
    }

    fn banner(&self, ui: &mut egui::Ui, text: &str, color: Color32) {
        ui.label(
            egui::RichText::new(text)
                .size(qs_theme::font::SMALL as f32)
                .color(color),
        );
    }

    fn select(&mut self, name: &str, cmd: bool, shift: bool, order: &[String]) {
        if shift {
            let from = self
                .anchor
                .as_ref()
                .and_then(|a| order.iter().position(|n| n == a))
                .unwrap_or(0);
            let to = order.iter().position(|n| n == name).unwrap_or(from);
            let (lo, hi) = if from <= to { (from, to) } else { (to, from) };
            for n in &order[lo..=hi] {
                self.selected.insert(n.clone());
            }
            return;
        }
        if cmd {
            if !self.selected.remove(name) {
                self.selected.insert(name.to_string());
            }
            self.anchor = Some(name.to_string());
            return;
        }
        self.selected.clear();
        self.selected.insert(name.to_string());
        self.anchor = Some(name.to_string());
    }

    fn row(
        &self,
        ui: &mut egui::Ui,
        entry: &LibraryEntry,
        selected: bool,
        thumb: Option<&TextureHandle>,
    ) -> RowHit {
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, ROW_H), egui::Sense::hover());
        let resp = ui.interact(
            rect,
            ui.make_persistent_id(("lib_row", &entry.file_name)),
            egui::Sense::click(),
        );

        let painter = ui.painter();
        // A solid accent fill made the row name and meta line unreadable; the
        // selected state is a light wash plus an accent edge instead.
        let fill = if selected {
            // 36/255 disappears on the dark card fill.
            theme::accent_alpha(if qs_theme::pal().dark { 72 } else { 36 })
        } else if resp.hovered() {
            theme::bg_pill_hover()
        } else {
            theme::bg_card()
        };
        painter.rect_filled(rect, CornerRadius::same(8), fill);
        painter.rect_stroke(
            rect,
            CornerRadius::same(8),
            egui::Stroke::new(
                if selected { 1.5 } else { 1.0 },
                if selected {
                    theme::accent_blue()
                } else {
                    theme::border_subtle()
                },
            ),
            egui::StrokeKind::Inside,
        );

        // Favourite marker, on its own fixed column so the thumbnails line up.
        let star_center = Pos2::new(rect.left() + 20.0, rect.center().y);
        let star_color = if entry.favorite {
            theme::amber_orange()
        } else {
            // Tertiary was nearly invisible on the card fill.
            theme::text_secondary()
        };
        paint_star(painter, star_center, 6.0, star_color, entry.favorite);

        // Thumbnail.
        let thumb_rect = Rect::from_min_size(
            Pos2::new(
                rect.left() + STAR_COL + GAP,
                rect.center().y - THUMB_H as f32 / 2.0,
            ),
            Vec2::new(THUMB_W as f32, THUMB_H as f32),
        );
        match thumb {
            Some(texture) => {
                let size = texture.resolution_vec2();
                let scale = (thumb_rect.width() / size.x).min(thumb_rect.height() / size.y);
                let fitted = Rect::from_center_size(thumb_rect.center(), size * scale);
                // Keep the decoded pixels inside the row box.
                painter.rect_filled(thumb_rect, CornerRadius::same(4), theme::bg_status());
                painter.image(
                    texture.id(),
                    fitted,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    Color32::WHITE,
                );
                painter.rect_stroke(
                    thumb_rect,
                    CornerRadius::same(4),
                    egui::Stroke::new(1.0, theme::border_subtle()),
                    egui::StrokeKind::Inside,
                );
            }
            None => {
                painter.rect_filled(thumb_rect, CornerRadius::same(4), theme::bg_status());
                painter.text(
                    thumb_rect.center(),
                    Align2::CENTER_CENTER,
                    entry.kind.label(),
                    FontId::proportional(qs_theme::font::CAPTION as f32),
                    theme::text_tertiary(),
                );
            }
        }

        let text_left = thumb_rect.right() + 12.0;
        let right_edge = rect.right() - 76.0;
        let clipped = painter.with_clip_rect(Rect::from_min_max(
            Pos2::new(text_left, rect.top()),
            Pos2::new(right_edge, rect.bottom()),
        ));
        clipped.text(
            Pos2::new(text_left, rect.center().y - 9.0),
            Align2::LEFT_CENTER,
            &entry.file_name,
            FontId::proportional(qs_theme::font::BODY as f32),
            theme::text_primary(),
        );
        let mut meta = vec![query::format_date(entry.modified_unix)];
        if entry.width > 0 && entry.height > 0 {
            meta.push(format!("{}×{}", entry.width, entry.height));
        }
        meta.push(entry.mode.label().to_string());
        if let Some(app) = &entry.source_app {
            meta.push(app.clone());
        }
        if !entry.tags.is_empty() {
            meta.push(entry.tags.join(", "));
        }
        clipped.text(
            Pos2::new(text_left, rect.center().y + 10.0),
            Align2::LEFT_CENTER,
            meta.join(" · "),
            FontId::proportional(qs_theme::font::SMALL as f32),
            theme::text_tertiary(),
        );

        // Open is a pill like every other affordance in the app, not bare text.
        let open_rect = Rect::from_center_size(
            Pos2::new(rect.right() - 16.0 - 30.0, rect.center().y),
            Vec2::new(60.0, 26.0),
        );
        let open_hovered = ui.rect_contains_pointer(open_rect);
        painter.rect_filled(
            open_rect,
            CornerRadius::same(7),
            if open_hovered {
                theme::bg_btn_secondary_hover_top()
            } else {
                theme::bg_btn_secondary_top()
            },
        );
        painter.rect_stroke(
            open_rect,
            CornerRadius::same(7),
            egui::Stroke::new(1.0, theme::border_subtle()),
            egui::StrokeKind::Inside,
        );
        painter.text(
            open_rect.center(),
            Align2::CENTER_CENTER,
            "Open",
            FontId::proportional(qs_theme::font::SMALL as f32),
            theme::text_primary(),
        );
        // `interact`, not `put`: a placed widget moves the layout cursor back to
        // its own bottom edge, and the next row would be painted over this one.
        let open = ui
            .interact(
                open_rect,
                ui.make_persistent_id(("lib_open", &entry.file_name)),
                egui::Sense::click(),
            )
            .on_hover_text("Open in the editor");

        // Clicking the star area toggles the favourite; everything else selects.
        let star_rect = Rect::from_center_size(star_center, Vec2::splat(24.0));
        let star_click =
            resp.clicked() && star_rect.contains(resp.interact_pointer_pos().unwrap_or(Pos2::ZERO));
        if open.clicked() || resp.double_clicked() {
            return RowHit::Open;
        }
        if star_click {
            return RowHit::Star;
        }
        if resp.clicked() {
            let (cmd, shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
            return RowHit::Click { cmd, shift };
        }
        RowHit::None
    }

    fn footer(&mut self, ui: &mut egui::Ui) -> Option<LibraryAction> {
        let mut action = None;
        let sole = self.sole_selection().map(str::to_string);
        // Snapshot the editable entry so the widgets below can borrow `self`.
        let sole_tags: Vec<String> = sole
            .as_ref()
            .and_then(|n| self.entries.iter().find(|e| &e.file_name == n))
            .map(|e| e.tags.clone())
            .unwrap_or_default();
        let sole_path: Option<PathBuf> = sole
            .as_ref()
            .and_then(|n| self.entries.iter().find(|e| &e.file_name == n))
            .map(|e| e.path(&self.dir));
        let count = self.selected.len();
        let read_only = self.read_only;
        let mut add_tag = false;
        let mut drop_tag: Option<String> = None;
        let mut copy_paths = false;
        let mut export_row = false;
        let mut bulk_tag = false;

        ui.horizontal_wrapped(|ui| {
            if sole.is_some() {
                ui.label(
                    egui::RichText::new("Tags")
                        .size(qs_theme::font::SMALL as f32)
                        .color(theme::text_secondary()),
                );
                for tag in &sole_tags {
                    if ui
                        .add(egui::Button::new(format!("{tag} ×")).frame(false))
                        .on_hover_text("Remove tag")
                        .clicked()
                    {
                        drop_tag = Some(tag.clone());
                    }
                }
                ui.add_enabled(
                    !read_only,
                    egui::TextEdit::singleline(&mut self.tag_draft)
                        .hint_text("add tag")
                        .desired_width(96.0),
                );
                add_tag = (!read_only && components::pill_button(ui, "Add", "Attach this tag"))
                    || (ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && !self.tag_draft.trim().is_empty());
            } else if count > 1 {
                ui.label(
                    egui::RichText::new(format!("{count} selected"))
                        .size(qs_theme::font::SMALL as f32)
                        .color(theme::text_secondary()),
                );
                ui.add_enabled(
                    !read_only,
                    egui::TextEdit::singleline(&mut self.tag_draft)
                        .hint_text("tag all")
                        .desired_width(96.0),
                );
                bulk_tag = (!read_only && components::pill_button(ui, "Tag", "Attach this tag to every selected capture"))
                    || (ui.input(|i| i.key_pressed(egui::Key::Enter))
                        && !self.tag_draft.trim().is_empty());
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if count > 0 {
                    if !read_only
                        && components::pill_button_colored(
                            ui,
                            &format!("Move {count} to Trash"),
                            "Files go to the system trash",
                            theme::danger_red(),
                        )
                    {
                        self.trash_selected();
                    }
                    if count == 1
                        && components::pill_button(ui, "Reveal", "Show in the file manager")
                    {
                        action = sole_path.clone().map(LibraryAction::Reveal);
                    }
                    if components::pill_button(
                        ui,
                        "Copy paths",
                        "Copy the selected file paths to the clipboard, one per line",
                    ) {
                        copy_paths = true;
                    }
                }
            });
        });

        // Second footer row: batch export with format conversion. It lives in
        // the footer rather than the toolbar because it only makes sense with
        // a non-empty selection, and the conversion runs on a worker thread
        // with a cancel button — never on the UI thread.
        if count > 0 {
            export_row = true;
        }

        if add_tag {
            if let Some(target) = sole.clone() {
                let typed = self.tag_draft.trim().to_string();
                self.update_entry(&target, |e| e.add_tag(&typed));
                self.tag_draft.clear();
            }
        }
        if bulk_tag {
            let typed = self.tag_draft.trim().to_string();
            if !typed.is_empty() {
                let names: Vec<String> = self.selected.iter().cloned().collect();
                let mut changed = 0usize;
                for name in &names {
                    let typed = typed.clone();
                    let already = self
                        .entries
                        .iter()
                        .find(|e| &e.file_name == name)
                        .map(|e| e.has_tag(&typed))
                        .unwrap_or(true);
                    if !already {
                        self.update_entry(name, |e| e.add_tag(&typed));
                        changed += 1;
                    }
                }
                self.tag_draft.clear();
                if changed > 0 {
                    self.notice = Some(format!(
                        "Tagged {changed} capture{}.",
                        if changed == 1 { "" } else { "s" }
                    ));
                }
            }
        }
        if let Some(tag) = drop_tag {
            if let Some(target) = sole.clone() {
                self.update_entry(&target, |e| e.remove_tag(&tag));
            }
        }
        if copy_paths {
            let paths: Vec<String> = self
                .selected
                .iter()
                .map(|name| self.dir.join(name).display().to_string())
                .collect();
            let joined = paths.join("\n");
            match crate::clipboard::copy_text(&joined) {
                Ok(()) => {
                    self.notice = Some(format!(
                        "Copied {} path{} to the clipboard.",
                        paths.len(),
                        if paths.len() == 1 { "" } else { "s" }
                    ));
                }
                Err(e) => {
                    self.write_error = Some(format!("Could not copy paths: {e}"));
                }
            }
        }
        if export_row {
            self.export_ui(ui);
        }
        action
    }

    /// Batch-export controls and progress, shown below the footer tag row.
    fn export_ui(&mut self, ui: &mut egui::Ui) {
        use qs_library::export::ExportFormat;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Export as")
                    .size(qs_theme::font::SMALL as f32)
                    .color(theme::text_secondary()),
            );
            for format in ExportFormat::ALL {
                let selected = self.export_format == format;
                let label = if selected {
                    egui::RichText::new(format.label()).strong()
                } else {
                    egui::RichText::new(format.label())
                };
                if ui
                    .add(egui::Button::new(label.size(qs_theme::font::SMALL as f32)).frame(false))
                    .clicked()
                {
                    self.export_format = format;
                }
            }
            if self.export_format.takes_quality() {
                ui.add(
                    egui::Slider::new(&mut self.export_quality, 50..=100)
                        .text("quality")
                        .max_decimals(0),
                );
            }

            let exporting = self.export.is_some();
            ui.add_enabled_ui(!exporting, |ui| {
                if components::pill_button(
                    ui,
                    "Export…",
                    "Pick a folder and convert the selected captures",
                ) {
                    if let Some(out_dir) = rfd::FileDialog::new().pick_folder() {
                        let files: Vec<PathBuf> = self
                            .selected
                            .iter()
                            .map(|name| self.dir.join(name))
                            .collect();
                        self.export = Some(ExportState::start(
                            files,
                            out_dir,
                            self.export_format,
                            self.export_quality,
                        ));
                    }
                }
            });

            if let Some(state) = &self.export {
                let done = state.done();
                let total = state.total.max(1);
                ui.add(
                    egui::ProgressBar::new(done as f32 / total as f32)
                        .desired_width(120.0)
                        .text(format!("{done}/{total}")),
                );
                if components::pill_button(ui, "Cancel", "Stop after the current file") {
                    state
                        .cancel
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
                ui.ctx().request_repaint();
            }
        });

        // Collect the worker once it finishes.
        let mut finished = None;
        if let Some(state) = &self.export {
            if let Ok(outcome) = state.rx.try_recv() {
                finished = Some(outcome);
            }
        }
        if let Some(outcome) = finished {
            self.export = None;
            let written = outcome.written.len();
            let failed = outcome.failed.len();
            if outcome.cancelled {
                self.notice = Some(format!(
                    "Export cancelled after {written} file{}.",
                    if written == 1 { "" } else { "s" }
                ));
            } else if failed == 0 {
                self.notice = Some(format!(
                    "Exported {written} file{}.",
                    if written == 1 { "" } else { "s" }
                ));
            } else {
                self.write_error = Some(format!(
                    "Exported {written}, but {failed} file{} could not be converted.",
                    if failed == 1 { "" } else { "s" }
                ));
            }
        }
    }

    /// Moves the selection to the system trash right away: the OS trash is
    /// the undo, so no confirmation dialog stands in the way.
    fn trash_selected(&mut self) {
        let paths: Vec<PathBuf> = self
            .selected
            .iter()
            .map(|name| self.dir.join(name))
            .collect();
        if paths.is_empty() {
            return;
        }
        let outcomes = qs_library::trash::move_all(&paths);
        let failed = outcomes.iter().filter(|o| o.error.is_some()).count();
        if failed > 0 {
            self.write_error = Some(format!(
                "{failed} of {} captures could not be moved to the trash.",
                outcomes.len()
            ));
        }
        for outcome in outcomes.iter().filter(|o| o.error.is_none()) {
            if let Some(name) = outcome.path.file_name().and_then(|n| n.to_str()) {
                self.entries.retain(|e| e.file_name != name);
                if let Some(index) = &mut self.index {
                    index.entries.remove(name);
                }
                // The OCR full-text index must drop the same file in the same
                // pass, otherwise search hits point at trashed files.
                if let Some(memory) = &mut self.memory {
                    let _ = memory.remove(&outcome.path);
                }
            }
        }
        let moved = outcomes.len() - failed;
        if moved > 0 {
            self.notice = Some(format!(
                "Moved {moved} capture{} to the system Trash \u{2014} restore from there if needed.",
                if moved == 1 { "" } else { "s" }
            ));
        }
        let _ = self.persist();
        self.selected.clear();
    }
}

/// Five-point star drawn as a path.
///
/// The bundled fonts have no U+2605/U+2606, so a text star rendered as nothing at
/// all — the favourite marker was invisible until this.
fn paint_star(
    painter: &egui::Painter,
    centre: Pos2,
    radius: f32,
    color: Color32,
    filled: bool,
) {
    let mut points = Vec::with_capacity(10);
    for i in 0..10 {
        let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
        let r = if i % 2 == 0 { radius } else { radius * 0.45 };
        points.push(Pos2::new(
            centre.x + angle.cos() * r,
            centre.y + angle.sin() * r,
        ));
    }
    let stroke = egui::Stroke::new(1.2, color);
    if filled {
        painter.add(egui::Shape::convex_polygon(points, color, egui::Stroke::NONE));
    } else {
        painter.add(egui::Shape::closed_line(points, stroke));
    }
}

enum RowHit {
    None,
    Click { cmd: bool, shift: bool },
    Star,
    Open,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("qs-lib-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("scratch dir");
        dir
    }

    #[test]
    fn row_thumbnails_are_not_stretched() {
        let dir = scratch("aspect");
        let wide = dir.join("wide.png");
        image::RgbaImage::new(614, 173)
            .save(&wide)
            .expect("write sample");
        let thumb = thumb_image(&wide).expect("thumbnail");
        assert_eq!(thumb.resolution(), [132, 37]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_annotation_change_reaches_disk_at_once() {
        let dir = scratch("annotate");
        image::RgbaImage::new(4, 4)
            .save(dir.join("shot.png"))
            .expect("png");
        let mut library = Library {
            dir: dir.clone(),
            ..Library::default()
        };
        let scanned = scan_library(&dir);
        library.index = scanned.index;
        library.entries = scanned.entries;

        let on_disk = || match index::load(&dir) {
            IndexState::Ready(i) => i.entries["shot.png"].clone(),
            other => panic!("index not written: {other:?}"),
        };

        library.update_entry("shot.png", |e| {
            e.favorite = true;
            true
        });
        assert!(on_disk().favorite);
        library.update_entry("shot.png", |e| e.add_tag("one"));
        assert_eq!(on_disk().tags, ["one"]);
        library.update_entry("shot.png", |e| e.add_tag("two"));
        assert_eq!(on_disk().tags, ["one", "two"]);
        library.update_entry("shot.png", |e| e.remove_tag("two"));
        assert_eq!(on_disk().tags, ["one"]);
        assert!(on_disk().favorite);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_row_takes_its_full_height_in_the_list() {
        let dir = scratch("rows");
        image::RgbaImage::new(4, 4)
            .save(dir.join("shot.png"))
            .expect("png");
        let library = Library::default();
        let entry = scan_library(&dir).entries.remove(0);

        let ctx = egui::Context::default();
        let mut advanced = 0.0;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            let top = ui.cursor().top();
            library.row(ui, &entry, false, None);
            advanced = ui.cursor().top() - top;
        });
        output.textures_delta.clear();
        // Anything less and the next row is painted over this one.
        assert_eq!(advanced, ROW_H + 4.0);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
