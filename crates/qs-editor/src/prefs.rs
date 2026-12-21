//! Quickshort settings used by the standalone editor.

use serde::Deserialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

pub const AFTER_CAPTURE_OPTIONS: &[(&str, &str)] = &[
    #[cfg(target_os = "macos")]
    ("shelf", "Show toast"),
    #[cfg(not(target_os = "macos"))]
    ("shelf", "Show Shelf"),
    ("editor", "Open Editor"),
    ("copy", "Copy to Clipboard"),
];

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct AppPrefs {
    pub theme: String,
    pub accent: String,
    pub after_capture: String,
    pub copy_after_save: bool,
    /// `save_dir` from the shared config, when the user set one. The editor
    /// only reads it to point the Library at the folder captures land in.
    pub save_dir: Option<PathBuf>,
    /// `ocr_lang` from the shared config; the Smart Move hints recognize with
    /// it. `auto` lets the engine detect.
    pub ocr_lang: String,
    /// Saved default watermark text so toggling Watermark on pre-fills it.
    pub watermark_text: String,
    /// Full last-used watermark config as a JSON blob — anchor, opacity,
    /// scale, color and logo survive toggling the effect off (#157:
    /// "toggled off in one click without losing saved settings").
    #[serde(default)]
    pub watermark_cfg: String,
    /// "Search inside captures" — the Library OCRs each capture in the
    /// background into a full-text index the search field also queries.
    /// Off by default: indexing a large library takes a while the first time.
    #[serde(default)]
    pub index_text: bool,
}

impl Default for AppPrefs {
    fn default() -> Self {
        Self {
            theme: "light".into(),
            accent: "blue".into(),
            after_capture: "shelf".into(),
            copy_after_save: true,
            save_dir: None,
            ocr_lang: "auto".into(),
            watermark_text: String::new(),
            watermark_cfg: String::new(),
            index_text: false,
        }
    }
}

impl AppPrefs {
    pub fn load() -> Self {
        match Self::read() {
            Ok(prefs) => prefs,
            Err(error) => {
                log::warn!("editor settings: {error}");
                Self::default()
            }
        }
    }

    pub fn read() -> std::io::Result<Self> {
        match qs_platform::config::read(&qs_platform::config::path()) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            result => result,
        }
    }

    /// The capture folder: what the app config says, else the documented
    /// default (`~/Pictures/quickshort`).
    pub fn capture_dir(&self) -> PathBuf {
        self.save_dir
            .clone()
            .filter(|path| !path.as_os_str().is_empty())
            .or_else(qs_library::default_dir)
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub fn save_theme(theme: &str) -> std::io::Result<()> {
        qs_platform::config::update(
            &qs_platform::config::path(),
            &std::collections::BTreeMap::from([("theme", theme)]),
        )
    }

    pub fn save_watermark(text: &str) -> std::io::Result<()> {
        qs_platform::config::update(
            &qs_platform::config::path(),
            &std::collections::BTreeMap::from([("watermark_text", text)]),
        )
    }

    /// The watermark config to seed when the user toggles the effect on —
    /// the full last-used settings when present, else a default seeded
    /// with the legacy saved text.
    pub fn saved_watermark(&self) -> qs_doc::WatermarkEffect {
        if let Ok(w) = serde_json::from_str::<qs_doc::WatermarkEffect>(&self.watermark_cfg) {
            return w;
        }
        qs_doc::WatermarkEffect {
            text: self.watermark_text.clone(),
            ..Default::default()
        }
    }

    /// Persist the whole watermark config (as JSON under `watermark_cfg`)
    /// so toggling the effect off loses nothing.
    pub fn save_watermark_cfg(w: &qs_doc::WatermarkEffect) -> std::io::Result<()> {
        let json = serde_json::to_string(w).unwrap_or_default();
        qs_platform::config::update(
            &qs_platform::config::path(),
            &std::collections::BTreeMap::from([
                ("watermark_cfg", json.as_str()),
                ("watermark_text", w.text.as_str()),
            ]),
        )
    }

    pub fn save_index_text(on: bool) -> std::io::Result<()> {
        qs_platform::config::update(
            &qs_platform::config::path(),
            &std::collections::BTreeMap::from([("index_text", if on { "true" } else { "false" })]),
        )
    }

    /// Apply live theme + accent to `qs-theme` immediately.
    pub fn apply_live(&self) {
        qs_theme::set_theme(&self.theme);
        qs_theme::set_accent(qs_theme::accent_by_name(&self.accent));
    }
}

/// Watch the shared config.toml on a background thread: when its mtime
/// changes, flip `dirty` and nudge egui. Polling `metadata` off the UI
/// thread (~500ms) keeps the editor at 0 fps while idle — the old design
/// read + parsed the whole file twice a second and forced a repaint
/// every 500ms just to notice a Settings change.
pub fn watch(ctx: eframe::egui::Context, dirty: Arc<AtomicBool>) {
    let path = qs_platform::config::path();
    let mut last = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(500));
        let now = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        if now != last {
            last = now;
            dirty.store(true, Ordering::Release);
            ctx.request_repaint();
        }
    });
}
