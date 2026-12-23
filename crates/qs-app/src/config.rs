//! `~/.config/quickshort/config.toml` — user-tweakable settings.
//! Missing file / unknown keys fall back to defaults; a corrupt file never
//! kills the app.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    #[default]
    Image,
    Video,
    Ocr,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoEffect {
    #[default]
    None,
    BorderShadow,
    RoundedShadow,
}

/// Snagit-style saved capture preset.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CaptureProfile {
    pub name: String,
    pub mode: CaptureMode,
    pub delay_secs: u8,
    pub include_cursor: bool,
    pub auto_effect: AutoEffect,
}

impl Default for CaptureProfile {
    fn default() -> Self {
        Self {
            name: "Quick Annotation".into(),
            mode: CaptureMode::Image,
            delay_secs: 0,
            include_cursor: false,
            auto_effect: AutoEffect::None,
        }
    }
}

pub fn default_profiles() -> Vec<CaptureProfile> {
    vec![
        CaptureProfile::default(),
        CaptureProfile {
            name: "Delayed Menu (3s)".into(),
            mode: CaptureMode::Image,
            delay_secs: 3,
            include_cursor: true,
            auto_effect: AutoEffect::None,
        },
        CaptureProfile {
            name: "Clean Border & Shadow".into(),
            mode: CaptureMode::Image,
            delay_secs: 0,
            include_cursor: false,
            auto_effect: AutoEffect::BorderShadow,
        },
        CaptureProfile {
            name: "OCR Text Grab".into(),
            mode: CaptureMode::Ocr,
            delay_secs: 0,
            include_cursor: false,
            auto_effect: AutoEffect::None,
        },
    ]
}

/// `[share_dest]` — a custom upload destination for Share (#155).
/// Secrets are never stored here: `headers` values are `$alias` names
/// resolved from the OS keychain (see `destsecret`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShareDest {
    /// "" / "default" = built-in share worker; "webhook" | "s3".
    #[serde(default)]
    pub kind: String,
    /// Webhook endpoint (https) or, for S3, unused (AWS_ENDPOINT env).
    #[serde(default)]
    pub url: String,
    /// Webhook verb: "post" (multipart field `file`) or "put" (raw).
    #[serde(default)]
    pub method: String,
    /// "Name:$secret_alias" pairs, comma-separated.
    #[serde(default)]
    pub headers: String,
    /// Dotted JSON field to extract the public URL from the response.
    #[serde(default)]
    pub url_field: String,
    /// S3 bucket + object key (`{name}` = upload filename).
    #[serde(default)]
    pub bucket: String,
    #[serde(default)]
    pub key: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Global hotkey in `global-hotkey` syntax, e.g. "CmdOrCtrl+Shift+S".
    pub hotkey: String,
    /// Global hotkey that captures the whole virtual screen without the
    /// region overlay — "CmdOrCtrl+Shift+F" by default. Empty string
    /// disables the second grab.
    pub hotkey_full: String,
    /// Screenshot folder override; `None` = `~/Pictures/quickshort`.
    pub save_dir: Option<PathBuf>,
    pub launch_at_login: bool,
    /// Once-a-day release check from GitHub.
    pub auto_update: bool,
    /// How many recent captures the tray menu lists.
    pub recent_max: u8,
    /// Selection/highlight accent preset name (see `accent_rgb`).
    pub accent: String,
    /// Also put the PNG on the clipboard after a Save.
    pub copy_after_save: bool,
    /// Also convert each screen recording to a GIF next to the mp4.
    pub record_gif: bool,
    /// Recording frame rate — 15/24/30/60 from the Capture page; anything
    /// outside 1..=120 falls back to 15 at encode time.
    pub record_fps: u32,
    /// Recording quality ladder: "small" (crf 28), "balanced" (crf 23,
    /// the original fixed value) or "high" (crf 18).
    pub record_quality: String,
    /// Output height cap: "native" (no scaling), "1080p" or "720p" —
    /// scaled down keeping the region's aspect, never up.
    pub record_size: String,
    /// "Search inside captures" — the Library OCRs each capture into a
    /// full-text index (also read by qs-editor's prefs).
    #[serde(default)]
    pub index_text: bool,
    /// Record the microphone into the mp4 (macOS/Linux; ffmpeg needs
    /// the OS's mic permission).
    pub record_mic: bool,
    /// Mic source: "" = platform default; otherwise an id from
    /// `quickshort devices` (avfoundation index on macOS, pulse source
    /// name on Linux).
    #[serde(default)]
    pub record_mic_device: String,
    /// Record system audio into the mp4 (Linux: PulseAudio/PipeWire
    /// monitor of the default sink; macOS: ScreenCaptureKit audio tap;
    /// Windows unsupported for now).
    #[serde(default)]
    pub record_sysaudio: bool,
    /// Draw a ring at each click in recordings (macOS 15+; ignored
    /// elsewhere).
    pub record_clicks: bool,
    /// Composite a webcam bubble into recordings (macOS/Linux; ffmpeg
    /// opens the default camera — no camera just records without it).
    #[serde(default)]
    pub record_cam: bool,
    /// Bubble corner: "br" (default), "bl", "tr" or "tl".
    #[serde(default)]
    pub record_cam_corner: String,
    /// Bubble shape: "rounded" (default), "circle" or "squircle".
    #[serde(default)]
    pub record_cam_shape: String,
    /// Bake a keystroke HUD into recordings (#158): pills fade bottom-
    /// center showing shortcut combos. macOS only for now.
    #[serde(default)]
    pub record_keyhud: bool,
    /// Label every keystroke instead of only ⌘/⌃/⌥ combos — off by
    /// default so plain typing (and passwords) never reach the video.
    #[serde(default)]
    pub record_keyhud_all: bool,
    /// Share uploads to the user's own Google Drive instead of the
    /// 3-day quick-link worker (needs a build with a Drive OAuth client).
    pub share_to_drive: bool,
    /// Custom upload destination — S3-compatible or webhook (#155).
    #[serde(default)]
    pub share_dest: ShareDest,
    /// Encrypt share uploads end-to-end (AES-256-GCM): the worker only
    /// ever stores ciphertext and the key travels in the URL fragment.
    #[serde(default)]
    pub share_e2ee: bool,
    /// Hard lifetime for share links in seconds; 0 = worker default
    /// retention. Capped server-side at the 90-day meta TTL.
    #[serde(default)]
    pub share_ttl_s: u64,
    /// Delete the share server-side after its first successful read.
    #[serde(default)]
    pub share_burn: bool,
    /// Auto-delete captures older than this many days; 0 = keep forever.
    pub keep_days: u32,
    /// Overlay ⌘+key triggers — single chars (see `overlay_prefs`).
    pub key_save: String,
    pub key_copy: String,
    pub key_ocr: String,
    pub key_share: String,
    pub key_scroll: String,
    pub key_record: String,
    /// ⌘+key = undo, ⌘⇧+key = redo — one field drives both.
    pub key_undo: String,
    /// Overlay key that hands the selection to the editor.
    pub key_edit: String,
    /// What the overlay's Save (and the fullscreen grab) leads to — a key
    /// from `AFTER_CAPTURE`: "shelf" (the quick-access card), "editor" (open
    /// Quickshort Editor, Snagit-style) or "copy" (clipboard + toast).
    pub after_capture: String,
    /// Colour theme — a key from `qs_theme::THEMES`.
    pub theme: String,
    /// tesseract language list, e.g. "eng", "eng+jpn", "eng+vie".
    pub ocr_lang: String,
    /// Where floating popups (toast, capture card, REC pill) dock —
    /// a key from `POPUP_POS`, e.g. "top-right".
    pub popup_pos: String,
    /// Unix ts of the last update check (auto-checks once a day).
    #[serde(default)]
    pub last_update_check: u64,
    /// Saved Snagit-style capture profiles.
    #[serde(default = "default_profiles")]
    pub profiles: Vec<CaptureProfile>,
    /// Index of the active capture profile.
    #[serde(default)]
    pub active_profile: usize,
    /// Generation of the shipped defaults this file was created under.
    /// Files from before generation 2 keep their ⌘⇧S / ⌘⇧F hotkeys (see
    /// `pin_legacy_hotkeys`) — new installs get ⌃⌥S / ⌃⌥F.
    #[serde(default)]
    pub defaults_gen: u32,
    /// Interface language: "system", "en" or "vi".
    #[serde(default = "default_language")]
    pub language: String,
}

fn default_language() -> String {
    "system".into()
}

const DEFAULTS_GEN: i64 = 2;

/// The hotkeys shipped before defaults generation 2 (⌘⇧S / ⌘⇧F clash with
/// the system's Save As and Full Screen).
fn legacy_hotkeys() -> (&'static str, &'static str) {
    (
        if cfg!(windows) { "PrintScreen" } else { "CmdOrCtrl+Shift+S" },
        "CmdOrCtrl+Shift+F",
    )
}

/// Changing a default must not silently move a keybinding under someone
/// who never set one: a config file written before generation 2 gets the
/// old chords written out explicitly; a fresh install is stamped as
/// generation 2 so it takes the new defaults.
fn pin_legacy_hotkeys() {
    let (region, full) = legacy_hotkeys();
    if let Err(error) = qs_platform::config::stamp_defaults(
        &Config::path(),
        "defaults_gen",
        DEFAULTS_GEN,
        &[("hotkey", region), ("hotkey_full", full)],
    ) {
        log::warn!("config write: {error}");
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            // Windows reserves Win+Shift+S for Snipping Tool — the dedicated
            // PrintScreen key is the next best thing (registration still
            // falls back to Ctrl+Shift+S if the shell owns it)
            hotkey: if cfg!(windows) {
                "PrintScreen"
            } else {
                "Ctrl+Alt+S"
            }
            .into(),
            // same chord, F for "full screen" — free on all three desktops
            hotkey_full: "Ctrl+Alt+F".into(),
            save_dir: None,
            launch_at_login: false,
            auto_update: true,
            recent_max: 8,
            accent: "blue".into(),
            copy_after_save: true,
            record_gif: false,
            record_fps: 15,
            record_quality: "balanced".into(),
            record_size: "native".into(),
            index_text: false,
            record_mic: false,
            record_mic_device: String::new(),
            record_sysaudio: false,
            record_clicks: true,
            record_cam: false,
            record_cam_corner: String::new(),
            record_cam_shape: String::new(),
            record_keyhud: false,
            record_keyhud_all: false,
            share_to_drive: false,
            share_dest: ShareDest::default(),
            share_e2ee: false,
            share_ttl_s: 0,
            share_burn: false,
            keep_days: 0,
            key_save: "s".into(),
            key_copy: "c".into(),
            key_ocr: "t".into(),
            // ⌘L is the editor's Library — one key, one meaning
            key_share: "k".into(),
            key_scroll: "g".into(),
            key_record: "r".into(),
            key_undo: "z".into(),
            key_edit: "e".into(),
            after_capture: "shelf".into(),
            theme: "light".into(),
            ocr_lang: "auto".into(),
            popup_pos: "top-right".into(),
            last_update_check: 0,
            profiles: default_profiles(),
            active_profile: 0,
            defaults_gen: 0,
            language: default_language(),
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        qs_platform::config::path()
    }

    pub fn read() -> std::io::Result<Self> {
        match qs_platform::config::read(&Self::path()) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            result => result,
        }
    }

    pub fn load() -> Self {
        Self::load_with_status().0
    }

    /// Load the config plus user-actionable startup warnings.
    ///
    /// Migration runs first (backing up the legacy file); a malformed
    /// config is never overwritten — the app boots on defaults and the
    /// warning tells the user exactly where the TOML error is. Unknown
    /// keys are logged once: they are how a hand-edit typo like
    /// `recrod_fps` otherwise silently does nothing.
    pub fn load_with_status() -> (Self, Vec<String>) {
        let mut warnings = Vec::new();
        match qs_platform::config::migrate(&Self::path()) {
            Ok(Some(backup)) => {
                log::info!("config migrated to current schema; backup at {}", backup.display());
            }
            Ok(None) => {}
            Err(error) => {
                log::warn!("config migration: {error}");
                warnings.push(format!("{error}"));
            }
        }
        pin_legacy_hotkeys();
        warn_unknown_keys();
        let cfg = Self::read().unwrap_or_else(|error| {
            log::warn!("config read: {error}");
            warnings.push(format!(
                "config.toml could not be parsed ({error}) — running on defaults; the file was left untouched"
            ));
            Self::default()
        });
        cfg.apply_appearance();
        (cfg, warnings)
    }

    pub fn apply_appearance(&self) {
        qs_theme::set_theme(&self.theme);
        qs_theme::set_accent(self.accent_rgb());
        qs_core::i18n::set(&self.language);
    }

    /// Apply appearance changes made by another Quickshort process.
    pub fn refresh_appearance(&mut self) -> bool {
        let Ok(current) = Self::read() else {
            return false;
        };
        if current.theme == self.theme && current.accent == self.accent {
            return false;
        }
        current.apply_appearance();
        self.theme = current.theme;
        self.accent = current.accent;
        true
    }

    pub fn save_changes(&self, before: &Self) {
        if let Err(error) = qs_platform::config::save_changes(&Self::path(), before, self) {
            log::warn!("config write: {error}");
        }
    }

    /// Recording tunables for `record::run` — out-of-range or unknown
    /// values degrade to the original fixed behaviour rather than failing.
    pub fn record_opts(&self) -> crate::record::RecOpts {
        let fps = if (1..=120).contains(&self.record_fps) {
            self.record_fps as u64
        } else {
            15
        };
        let crf = match self.record_quality.as_str() {
            "small" => 28,
            "high" => 18,
            _ => 23,
        };
        let max_h = match self.record_size.as_str() {
            "1080p" => Some(1080),
            "720p" => Some(720),
            _ => None,
        };
        let cam = self.record_cam.then(|| qs_capture::bubble::Bubble {
            corner: match self.record_cam_corner.as_str() {
                "bl" => qs_capture::bubble::Corner::BottomLeft,
                "tr" => qs_capture::bubble::Corner::TopRight,
                "tl" => qs_capture::bubble::Corner::TopLeft,
                _ => qs_capture::bubble::Corner::BottomRight,
            },
            shape: match self.record_cam_shape.as_str() {
                "circle" => qs_capture::bubble::Shape::Circle,
                "squircle" => qs_capture::bubble::Shape::Squircle,
                _ => qs_capture::bubble::Shape::Rounded,
            },
            ..Default::default()
        });
        crate::record::RecOpts {
            fps,
            crf,
            max_h,
            mic: self.record_mic,
            sysaudio: self.record_sysaudio,
            clicks: self.record_clicks,
            cam,
            keyhud: self.record_keyhud,
            keyhud_all: self.record_keyhud_all,
        }
    }

    /// Effective screenshot folder (default `~/Pictures/quickshort`).
    pub fn save_dir(&self) -> PathBuf {
        self.save_dir.clone().unwrap_or_else(|| {
            dirs::picture_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_else(|| PathBuf::from("."))
                .join("quickshort")
        })
    }

    /// Accent preset name -> 0xRRGGBB. Unknown names fall back to blue.
    pub fn accent_rgb(&self) -> u32 {
        accent_rgb(&self.accent)
    }

    /// Overlay prefs mapped from config (accent + ⌘+key triggers).
    pub fn overlay_prefs(&self) -> qs_overlay::Prefs {
        let key = |s: &str, d: char| s.chars().next().unwrap_or(d).to_ascii_lowercase();
        qs_overlay::Prefs {
            accent: self.accent_rgb(),
            keys: qs_overlay::Keys {
                save: key(&self.key_save, 's'),
                copy: key(&self.key_copy, 'c'),
                ocr: key(&self.key_ocr, 't'),
                share: key(&self.key_share, 'k'),
                scroll: key(&self.key_scroll, 'g'),
                record: key(&self.key_record, 'r'),
                undo: key(&self.key_undo, 'z'),
                edit: key(&self.key_edit, 'e'),
            },
        }
    }
}

/// Notices writes to the settings file, so the resident app also sees the
/// changes made by another process: the Settings window opened from the editor.
pub struct ConfigWatch {
    path: PathBuf,
    /// File contents at the last successful read.
    seen: Option<String>,
}

impl ConfigWatch {
    pub fn new(path: PathBuf) -> Self {
        Self { path, seen: None }
    }

    /// The settings on disk, if the file changed since the last call. A
    /// missing or unreadable file reports nothing, so it is never mistaken
    /// for a reset to the defaults.
    pub fn poll(&mut self) -> Option<Config> {
        let text = std::fs::read_to_string(&self.path).ok()?;
        if self.seen.as_ref() == Some(&text) {
            return None;
        }
        let config = qs_platform::config::read(&self.path).ok()?;
        self.seen = Some(text);
        Some(config)
    }
}

/// Post-capture behaviours offered by the Appearance page — (key, label).
/// Unknown keys fall back to the first entry.
pub const AFTER_CAPTURE: &[(&str, &str)] = &[
    // Linux reports captures through a notification, not a card
    #[cfg(target_os = "linux")]
    ("shelf", "Notification with actions"),
    #[cfg(not(target_os = "linux"))]
    ("shelf", "Show actions card"),
    ("editor", "Open in editor"),
    ("copy", "Copy to clipboard"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AfterCapture {
    Shelf,
    Editor,
    Copy,
}

impl Config {
    pub fn after_capture(&self) -> AfterCapture {
        match self.after_capture.as_str() {
            "editor" => AfterCapture::Editor,
            "copy" => AfterCapture::Copy,
            _ => AfterCapture::Shelf,
        }
    }
}

/// Popup dock positions offered by the Appearance page — (key, label).
/// Unknown keys fall back to the first entry.
pub const POPUP_POS: &[(&str, &str)] = &[
    ("top-right", "Top right"),
    ("top-left", "Top left"),
    ("top-center", "Top center"),
    ("bottom-right", "Bottom right"),
    ("bottom-left", "Bottom left"),
    ("bottom-center", "Bottom center"),
];

/// Accent presets offered by the Appearance page — (name, rgb), shared from `qs-theme`.
pub const ACCENTS: &[(&str, u32)] = qs_theme::ACCENTS;

pub fn accent_rgb(name: &str) -> u32 {
    qs_theme::accent_by_name(name)
}

/// Accent variant that can carry white text or glyphs — the raw presets
/// are tuned for vibrancy, not legibility (white on orange is 2.0:1).
/// Applies the dark-appearance remap before deepening, matching what
/// the surface actually renders.
pub fn accent_deep(name: &str) -> u32 {
    let rgb = accent_rgb(name);
    let remapped = if qs_theme::pal().dark {
        qs_theme::dark_variant(rgb)
    } else {
        rgb
    };
    qs_theme::deepen(remapped)
}

/// Log every key present in config.toml that this build does not know.
/// Deliberately warn-only: keys written by a newer build must survive.
fn warn_unknown_keys() {
    for key in qs_platform::config::unknown_keys(&Config::path(), &Config::default()) {
        log::warn!("config.toml: unknown key `{key}` — typo or written by a newer build?");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watch_reports_each_write_once_and_ignores_unreadable_files() {
        let dir = std::env::temp_dir().join(format!("qs-config-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let mut watch = ConfigWatch::new(path.clone());
        assert!(watch.poll().is_none(), "no file yet");

        std::fs::write(&path, "record_gif = false\n").unwrap();
        assert!(!watch.poll().unwrap().record_gif);
        assert!(watch.poll().is_none(), "unchanged");

        std::fs::write(&path, "record_gif = true\n").unwrap();
        assert!(watch.poll().unwrap().record_gif);

        std::fs::write(&path, "record_gif = [").unwrap();
        assert!(watch.poll().is_none(), "invalid");
        std::fs::remove_file(&path).unwrap();
        assert!(watch.poll().is_none(), "removed");

        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recording_defaults_reproduce_the_original_fixed_behaviour() {
        let cfg = Config::default();
        let opts = cfg.record_opts();
        assert_eq!(opts, crate::record::RecOpts { fps: 15, crf: 23, max_h: None, mic: false, sysaudio: false, clicks: true, cam: None, keyhud: false, keyhud_all: false });

        // a config written before the keys existed parses to the same defaults
        let cfg: Config = toml_edit::de::from_str("theme = \"light\"\n").unwrap();
        assert_eq!(cfg.record_fps, 15);
        assert_eq!(cfg.record_quality, "balanced");
        assert_eq!(cfg.record_size, "native");
    }

    #[test]
    fn recording_values_map_to_encoder_options() {
        let cfg: Config = toml_edit::de::from_str(
            "record_fps = 60\nrecord_quality = \"high\"\nrecord_size = \"720p\"\n",
        )
        .unwrap();
        assert_eq!(
            cfg.record_opts(),
            crate::record::RecOpts { fps: 60, crf: 18, max_h: Some(720), mic: false, sysaudio: false, clicks: true, cam: None, keyhud: false, keyhud_all: false }
        );

        // out-of-range fps and unknown keys degrade instead of failing
        let cfg: Config =
            toml_edit::de::from_str("record_fps = 500\nrecord_quality = \"ultra\"\n").unwrap();
        assert_eq!(cfg.record_opts().fps, 15);
        assert_eq!(cfg.record_opts().crf, 23);
    }

    #[test]
    fn every_accent_carries_white_content() {
        for (name, _) in ACCENTS {
            let d = accent_deep(name);
            let ratio = qs_theme::contrast(0xFFFFFF, d);
            assert!(ratio >= 4.5, "{name}: {ratio:.2}:1");
        }
    }
}
