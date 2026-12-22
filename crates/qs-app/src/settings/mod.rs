//! Preferences window — macOS System Settings language: a sidebar of pages,
//! grouped inset cards, keycap glyphs, sliding switches. Same stack as the
//! overlay: winit window, softbuffer pixels, SDF widgets, fontdue text
//! (system font looked up at runtime, no bundled assets).

use anyhow::{Context, Result};
use fontdue::{Font, FontSettings};
use qs_overlay::sdf::Canvas;
use softbuffer::{Context as SbContext, Surface};
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Icon, Window, WindowId};

use crate::actions;
use crate::config::{accent_deep, Config, ACCENTS, AFTER_CAPTURE, POPUP_POS};
use crate::tray;
use crate::ui::{
    check_box, dropdown_btn, ghost, keycaps_w, mark, mix, row_label, Glyph, LRect, Mark, Painter,
    ROW,
};
use qs_theme::{pal, THEMES};

mod about;
mod appearance;
mod capture;
mod general;
mod ocr;
mod share;
mod shortcuts;
mod storage;

const W: f64 = 820.0;
const H: f64 = 720.0;
const SIDE_W: f64 = 200.0;
/// content column: x origin and width
const CX: f64 = SIDE_W + 24.0;
const CW: f64 = W - CX - 24.0;

// colours come from qs-theme tokens (`pal()`); layout metrics stay here

/// What the host needs to know after a settings event.
pub enum SettingsEvent {
    /// Config changed + saved — re-register the hotkey, rebuild the menu.
    Changed,
    /// Hotkey recording toggled on/off — host must suspend the global
    /// grab while recording so the chord reaches this window instead of
    /// firing the capture handler.
    HotkeyRecord,
    /// About page wants a release check.
    CheckUpdates,
    /// About page wants to install the pending update.
    InstallUpdate,
    /// User closed the window.
    Closed,
}

/// Sidebar pages in order.
const PAGES: &[(&str, Glyph)] = &[
    ("Capture", Glyph::Crop),
    ("General", Glyph::Gear),
    ("Shortcuts", Glyph::Keys),
    ("Appearance", Glyph::Drop),
    ("OCR", Glyph::Text),
    ("Storage", Glyph::Folder),
    ("Share", Glyph::Bolt),
    ("About", Glyph::Info),
];

/// Which recordable row is armed. `Global` = the app-wide capture hotkey;
/// the rest are ⌘+key overlay actions.
#[derive(Clone, Copy, PartialEq)]
enum Rec {
    Global,
    /// app-wide fullscreen hotkey — same chord recorder as `Global`
    GlobalFull,
    Save,
    Copy,
    Ocr,
    Share,
    Scroll,
    Record,
    Undo,
}

#[derive(Clone, Copy, PartialEq)]
enum Drop {
    RecentN,
    KeepDays,
    PopupPos,
    Language,
    AfterCapture,
    Theme,
    RecFps,
    RecQuality,
    RecSize,
    /// Share page: [share_dest].kind
    DestKind,
}

#[derive(Clone, Copy, PartialEq)]
enum Sw {
    Login,
    AutoUpd,
    CopySave,
    RecordGif,
    /// Storage page: OCR text index ("search inside captures")
    IndexText,
}

impl Sw {
    fn idx(self) -> usize {
        match self {
            Sw::Login => 0,
            Sw::AutoUpd => 1,
            Sw::CopySave => 2,
            Sw::RecordGif => 3,
            Sw::IndexText => 4,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Nav(usize),
    Rec(Rec),
    Drop(Drop),
    /// index into the open dropdown's option list
    DropOpt(usize),
    Browse,
    OpenDir,
    Sw(Sw),
    Swatch(usize),
    Recent(usize),
    /// OCR page: auto-detect row
    OcrAuto,
    /// OCR page: index into qs_ocr::LANGS
    Lang(usize),
    /// OCR page: install the missing packs (linux)
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    OcrInstall,
    ViewAll,
    /// check for updates, or install when `update_ver` is set
    Update,
    ResetKeys,
    ResetAll,
    Clean,
    CleanCache,
    ClearIndex,
    /// Share page: run a live upload through [share_dest]
    DestTest,
    /// About page: write the redacted diagnostics bundle
    ExportDiagnostics,
    /// Share page: reveal config.toml for endpoint/credential editing
    OpenConfig,
    /// Share page: fold/unfold the advanced block
    ShareAdvanced,
    Link(usize),
    Close,
}

const LINKS: &[(&str, &str)] = &[
    ("GitHub", "https://github.com/2tsoftwareapp/quickshort"),
    (
        "Report an issue",
        "https://github.com/2tsoftwareapp/quickshort/issues",
    ),
    (
        "Request a feature",
        "https://2tsoftwareapp.github.io/quickshort/#request",
    ),
    ("Support", "https://2tsoftwareapp.github.io/quickshort/#donate"),
];

const RECENT_N: usize = 4;
const THUMB_W: f64 = 132.0;
const THUMB_H: f64 = 82.0;

pub struct Settings {
    win: Rc<Window>,
    surf: Surface<Rc<Window>, Rc<Window>>,
    font: Font,
    page: usize,
    /// recordable row waiting for input (global chord or ⌘+key)
    recording: Option<Rec>,
    /// open dropdown, if any
    drop_open: Option<Drop>,
    /// destructive action awaiting a second confirming click
    confirm: Option<Hit>,
    hover: Option<Hit>,
    /// keyboard focus target — drawn as a ring only after Tab navigation
    focus: Option<Hit>,
    focus_visible: bool,
    /// outcome of the last "Clean up now" run
    clean_msg: Option<String>,
    /// outcome of the last Share "Test…" upload
    dest_test: Option<String>,
    diag_status: Option<String>,
    share_adv: bool,
    /// clickable rects registered during the last draw — hit() scans them
    /// topmost-first, so popups drawn last naturally win
    hits: Vec<(LRect, Hit)>,
    /// Platform accessibility adapter for this owner-drawn window. The
    /// semantic tree is rebuilt from `hits` after each draw.
    a11y: Option<accesskit_winit::Adapter>,
    /// VoiceOver/AT-SPI/UIA is attached — avoids rebuilding a tree nobody
    /// can consume, and lets the first activation request force a repaint.
    a11y_active: bool,
    /// AccessKit requires attaching before first visibility; winit/macos
    /// only honors a programmatic show after app startup, so the first
    /// about_to_wait performs it.
    show_after_init: bool,
    mods: ModifiersState,
    recents: Vec<PathBuf>,
    thumbs: Vec<Option<image::RgbaImage>>,
    /// (count, bytes) of captures in the save dir
    stats: (usize, u64),
    caches: crate::sweep::Breakdown,
    /// (total, free) bytes of the save dir's volume, for the usage chart
    disk: Option<(u64, u64)>,
    /// pending release version the About page can offer to install
    update_ver: Option<String>,
    last_pos: (f64, f64),
    /// switch knob positions 0..1, eased toward the config values
    sw_t: [f64; 5],
    /// when the knobs were last advanced
    sw_at: std::time::Instant,
    /// recording pulse phase (advanced per frame)
    pulse: f64,
    /// a bare key was pressed while recording — hint a modifier is required
    want_mod: bool,
    /// why the last recorded global chord was refused (unparsable or a
    /// duplicate of the other capture hotkey) — shown in the row instead
    /// of silently staying in "Press shortcut"
    rec_denied: Option<&'static str>,
    /// folder picker is open — guard against re-entry
    dialog_open: bool,
    /// app logo at sidebar size (physical px)
    logo: Option<image::RgbaImage>,
    /// packs the OCR engine can use — feeds the "not installed" badges
    ocr_langs: Vec<String>,
    /// apt install running on a worker thread (pkexec pops the auth UI)
    install: Option<Arc<Mutex<InstallState>>>,
    /// last install's outcome line, shown until the next action
    install_msg: Option<String>,
    /// indexed files in the Library's OCR index (Storage page)
    index_count: i64,
    /// outcome of the last "Clear index" run
    index_msg: Option<String>,
    dirty: bool,
    closed: bool,
}

/// Shared with the install worker — about_to_wait polls it each frame.
#[derive(Clone)]
enum InstallState {
    Running,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Ok(String),
    Failed(String),
}

fn app_logo() -> Option<image::RgbaImage> {
    image::load_from_memory(include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../assets/icon-256.png"
    )))
    .ok()
    .map(|i| i.to_rgba8())
}

impl Settings {
    pub fn open<T: From<accesskit_winit::Event> + Send + 'static>(
        el: &ActiveEventLoop,
        cfg: &Config,
        proxy: EventLoopProxy<T>,
    ) -> Result<Self> {
        let logo = app_logo();
        let mut attrs = Window::default_attributes()
            .with_title("Quickshort Settings")
            .with_inner_size(winit::dpi::LogicalSize::new(W, H))
            .with_resizable(false)
            // AccessKit must attach before the window is visible or the
            // platform adapter can miss its activation handshake.
            .with_visible(false);
        if let Some(img) = &logo {
            if let Ok(ic) = Icon::from_rgba(img.as_raw().clone(), img.width(), img.height()) {
                attrs = attrs.with_window_icon(Some(ic));
            }
        }
        let win = Rc::new(el.create_window(attrs).context("settings window")?);
        let a11y = accesskit_winit::Adapter::with_event_loop_proxy(el, &win, proxy);
        sync_window_appearance(&win);
        // an accessory app opened from the tray stays deactivated — without
        // activation the window never gets KeyboardInput, so the hotkey
        // recorder looks dead
        refocus(&win);
        let scale = win.scale_factor();
        let logo_px = (64.0 * scale) as u32;
        let logo = logo.map(|i| {
            image::imageops::resize(&i, logo_px, logo_px, image::imageops::FilterType::Lanczos3)
        });
        win.set_cursor(CursorIcon::Default);
        let surf = SbContext::new(win.clone())
            .and_then(|c| Surface::new(&c, win.clone()))
            .map_err(|e| anyhow::anyhow!("settings surface: {e}"))?;
        let recents = actions::recent_captures(&cfg.save_dir(), RECENT_N);
        let thumbs = load_thumbs(&recents, scale);
        Ok(Self {
            win,
            surf,
            font: system_font()?,
            // QS_PAGE=i jumps straight to a page — dev/screenshot harness
            page: std::env::var("QS_PAGE")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0),
            recording: None,
            drop_open: None,
            confirm: None,
            hover: None,
            focus: None,
            focus_visible: false,
            clean_msg: None,
            dest_test: None,
            diag_status: None,
            share_adv: false,
            hits: Vec::new(),
            a11y: Some(a11y),
            a11y_active: false,
            show_after_init: true,
            mods: ModifiersState::empty(),
            stats: actions::storage_stats(&cfg.save_dir()),
            caches: crate::sweep::breakdown(&cfg.save_dir()),
            disk: actions::disk_stats(&cfg.save_dir()),
            recents,
            thumbs,
            update_ver: None,
            last_pos: (0.0, 0.0),
            sw_at: std::time::Instant::now(),
            sw_t: [
                cfg.launch_at_login as u8 as f64,
                cfg.auto_update as u8 as f64,
                cfg.copy_after_save as u8 as f64,
                cfg.record_gif as u8 as f64,
                cfg.index_text as u8 as f64,
            ],
            index_count: index_count(),
            index_msg: None,
            pulse: 0.0,
            want_mod: false,
            rec_denied: None,
            dialog_open: false,
            logo,
            ocr_langs: qs_ocr::installed_langs(),
            install: None,
            install_msg: None,
            dirty: true,
            closed: false,
        })
    }

    pub fn win_id(&self) -> WindowId {
        self.win.id()
    }

    pub fn win(&self) -> &Window {
        &self.win
    }

    /// Bring the app + window to the front (see `refocus`).
    pub fn focus(&self) {
        refocus(&self.win);
    }

    /// The About page shows "Update to vX" once the host has a pending
    /// release; `None` restores the plain check button.
    pub fn set_update(&mut self, ver: Option<String>) {
        if self.update_ver != ver {
            self.update_ver = ver;
            self.dirty = true;
        }
    }

    /// True while any record button is armed — the host suspends the
    /// global hotkey grab so the chord reaches this window.
    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// True while a pack install is running — the host should wake the
    /// loop periodically so the page polls the worker's result.
    pub fn poll_needed(&self) -> bool {
        self.install.is_some()
    }

    pub fn about_to_wait(&mut self) {
        if self.show_after_init {
            self.show_after_init = false;
            self.win.set_visible(true);
            self.win.request_redraw();
        }
        if let Some(arc) = &self.install {
            let state = arc.lock().unwrap().clone();
            match state {
                InstallState::Running => self.dirty = true,
                InstallState::Ok(m) | InstallState::Failed(m) => {
                    self.install = None;
                    self.install_msg = Some(m);
                    qs_ocr::invalidate_installed_langs();
                    self.ocr_langs = qs_ocr::installed_langs();
                    self.dirty = true;
                }
            }
        }
        if self.dirty {
            self.win.request_redraw();
        }
    }
}

mod a11y;
mod common;
mod input;
pub(crate) use common::*;

impl Settings {

    fn draw(&mut self, cfg: &Config) {
        // advance animations; keep repainting while anything is moving
        let targets = [
            cfg.launch_at_login as u8 as f64,
            cfg.auto_update as u8 as f64,
            cfg.copy_after_save as u8 as f64,
            cfg.record_gif as u8 as f64,
            cfg.index_text as u8 as f64,
        ];
        let mut animating = self.recording.is_some();
        let now = std::time::Instant::now();
        let step = crate::motion::ease_step((now - self.sw_at).as_secs_f64());
        self.sw_at = now;
        let still = crate::motion::reduced();
        for (t, &want) in self.sw_t.iter_mut().zip(&targets) {
            if (*t - want).abs() > 0.001 {
                animating = true;
            }
            *t = if still {
                want
            } else {
                *t + (want - *t) * step
            };
        }
        self.pulse += 0.08;
        self.dirty = animating;

        let size = self.win.inner_size();
        let (sw, sh) = match (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) {
            (Some(w), Some(h)) => (w.get() as usize, h.get() as usize),
            _ => return,
        };
        if self
            .surf
            .resize(
                NonZeroU32::new(sw as u32).unwrap(),
                NonZeroU32::new(sh as u32).unwrap(),
            )
            .is_err()
        {
            return;
        }
        // snapshot state — buffer_mut holds &mut self.surf for the rest
        // of the fn, so only disjoint field borrows are allowed below
        let v = View {
            cfg,
            page: self.page,
            hover: self.hover,
            recording: self.recording,
            pulse: self.pulse,
            want_mod: self.want_mod,
            rec_denied: self.rec_denied,
            drop_open: self.drop_open,
            confirm: self.confirm,
            sw_t: self.sw_t,
            stats: self.stats,
            caches: self.caches,
            index_count: self.index_count,
            index_msg: self.index_msg.as_deref(),
            disk: self.disk,
            update_ver: self.update_ver.as_deref(),
            recents: &self.recents,
            thumbs: &self.thumbs,
            logo: self.logo.as_ref(),
            ocr_langs: &self.ocr_langs,
            installing: self.install.is_some(),
            install_msg: self.install_msg.as_deref(),
            clean_msg: self.clean_msg.as_deref(),
            dest_test: self.dest_test.as_deref(),
            diag_status: self.diag_status.as_deref(),
            share_adv: self.share_adv,
        };
        let Ok(mut buf) = self.surf.buffer_mut() else {
            return;
        };
        // window backdrop: faint vertical gradient, brighter at the top
        for (row, px) in buf.iter_mut().enumerate() {
            let t = (row / sw) as f64 / sh.max(1) as f64;
            *px = mix(pal().bg_top, pal().bg_bottom, t);
        }
        let scale = self.win.scale_factor();
        let mut cv = Canvas::new(&mut buf, sw, sh, scale);
        let p = Painter {
            font: &self.font,
            scale,
            accent: cfg.accent_rgb(),
            accent_deep: accent_deep(&cfg.accent),
        };
        let mut hits = std::mem::take(&mut self.hits);
        hits.clear();

        // sidebar: darker panel + nav, separator hairline
        p.fill(&mut cv, (0.0, 0.0, SIDE_W, H), 0.0, pal().sidebar, 1.0);
        for py in 0..sh {
            cv.blend((SIDE_W * scale) as i32, py as i32, pal().border, 1.0);
        }
        if let Some(logo) = v.logo {
            let (ox, oy) = ((18.0 * scale) as i32, (22.0 * scale) as i32);
            for (px, py, c) in logo.enumerate_pixels() {
                let a = c[3] as f64 / 255.0;
                if a > 0.0 {
                    let rgb = ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | c[2] as u32;
                    cv.blend(ox + px as i32, oy + py as i32, rgb, a);
                }
            }
            p.stroke(
                &mut cv,
                (18.0, 22.0, 64.0, 64.0),
                16.0,
                pal().border_strong,
                0.7,
                1.0,
            );
        } else {
            p.icon(&mut cv, 18.0, 22.0, 64.0);
        }
        p.text(&mut cv, 18.0, 106.0, 17.0, "Quickshort", pal().fg);
        p.text(
            &mut cv,
            18.0,
            124.0,
            11.0,
            concat!("v", env!("CARGO_PKG_VERSION")),
            pal().fg_faint,
        );
        let mut ny = 152.0;
        for (i, (name, g)) in PAGES.iter().enumerate() {
            let r = (10.0, ny, SIDE_W - 20.0, 36.0);
            let sel = v.page == i;
            if sel {
                p.fill(&mut cv, r, 9.0, p.accent_deep, 1.0);
            } else if v.hover == Some(Hit::Nav(i)) {
                p.fill(&mut cv, r, 9.0, pal().surface_hover, 1.0);
            }
            p.glyph(
                &mut cv,
                *g,
                r.0 + 9.0,
                r.1 + 10.0,
                16.0,
                if sel { pal().on_accent } else { pal().fg_dim },
            );
            p.text(
                &mut cv,
                r.0 + 34.0,
                r.1 + 24.0,
                13.0,
                name,
                if sel { pal().on_accent } else { pal().fg },
            );
            hits.push((r, Hit::Nav(i)));
            ny += 40.0;
        }
        p.text(
            &mut cv,
            18.0,
            H - 18.0,
            10.5,
            "Preferences save automatically",
            pal().fg_faint,
        );

        match v.page {
            0 => capture::draw(&p, &mut cv, &v, &mut hits),
            1 => general::draw(&p, &mut cv, &v, &mut hits),
            2 => shortcuts::draw(&p, &mut cv, &v, &mut hits),
            3 => appearance::draw(&p, &mut cv, &v, &mut hits),
            4 => ocr::draw(&p, &mut cv, &v, &mut hits),
            5 => storage::draw(&p, &mut cv, &v, &mut hits),
            6 => share::draw(&p, &mut cv, &v, &mut hits),
            _ => about::draw(&p, &mut cv, &v, &mut hits),
        }

        // Top-right close button (essential on tiling WMs without titlebars).
        let close_r = (W - 24.0 - 28.0, 24.0, 28.0, 28.0);
        let close_hot = v.hover == Some(Hit::Close);
        if close_hot {
            p.fill(&mut cv, close_r, 7.0, qs_theme::danger_deep(), 0.92);
        } else {
            p.fill(&mut cv, close_r, 7.0, pal().surface, 0.90);
            p.stroke(&mut cv, close_r, 7.0, pal().border, 1.0, 1.0);
        }
        mark(
            &mut cv,
            Mark::Cross,
            close_r.0 + close_r.2 * 0.5,
            close_r.1 + close_r.3 * 0.5,
            if close_hot { 1.5 } else { 1.4 },
            if close_hot {
                pal().on_accent
            } else {
                pal().fg_dim
            },
        );
        hits.push((close_r, Hit::Close));

        // open dropdown popup floats above the page — drawn last so its
        // hit rects win the topmost scan. Anchored to the button rect the
        // page registered in `hits`, so it can't drift from the control.
        if let Some(d) = v.drop_open {
            let (opts, cur) = drop_state(v.cfg, d);
            if let Some(&btn) = hits
                .iter()
                .find(|(_, h)| *h == Hit::Drop(d))
                .map(|(r, _)| r)
            {
                let ph = opts.len() as f64 * 30.0 + 8.0;
                // flip upward when the list would spill past the window edge
                let py = if btn.1 + btn.3 + 4.0 + ph > H - 8.0 {
                    (btn.1 - 4.0 - ph).max(8.0)
                } else {
                    btn.1 + btn.3 + 4.0
                };
                let pop = (btn.0, py, btn.2.max(160.0), ph);
                p.card(&mut cv, pop);
                for (i, o) in opts.iter().enumerate() {
                    let ir = (
                        pop.0 + 4.0,
                        pop.1 + 4.0 + i as f64 * 30.0,
                        pop.2 - 8.0,
                        30.0,
                    );
                    if v.hover == Some(Hit::DropOpt(i)) {
                        p.fill(&mut cv, ir, 6.0, pal().surface_hover, 1.0);
                    }
                    if i == cur {
                        p.text(&mut cv, ir.0 + 10.0, ir.1 + 20.0, 12.0, "✓", p.accent_deep);
                        p.text(&mut cv, ir.0 + 26.0, ir.1 + 20.0, 12.0, o, pal().fg);
                    } else {
                        p.text(&mut cv, ir.0 + 26.0, ir.1 + 20.0, 12.0, o, pal().fg);
                    }
                    hits.push((ir, Hit::DropOpt(i)));
                }
            }
        }

        // keyboard focus ring — white halo + accent keeps it legible on
        // both white cards and the accent-filled nav pill
        if self.focus_visible {
            if let Some(f) = self.focus {
                if let Some(&(r, _)) = hits.iter().find(|(_, h)| *h == f) {
                    p.stroke(
                        &mut cv,
                        (r.0 - 3.0, r.1 - 3.0, r.2 + 6.0, r.3 + 6.0),
                        10.0,
                        pal().fringe,
                        0.6,
                        3.0,
                    );
                    p.stroke(
                        &mut cv,
                        (r.0 - 1.0, r.1 - 1.0, r.2 + 2.0, r.3 + 2.0),
                        9.0,
                        p.accent,
                        1.0,
                        1.5,
                    );
                }
            }
        }

        self.hits = hits;
        // debug: QS_SHOT=<png path> dumps the first rendered frame
        if let Ok(path) = std::env::var("QS_SHOT") {
            std::env::remove_var("QS_SHOT");
            let mut rgba = Vec::with_capacity(sw * sh * 4);
            for &px in buf.iter() {
                rgba.extend_from_slice(&[
                    ((px >> 16) & 0xFF) as u8,
                    ((px >> 8) & 0xFF) as u8,
                    (px & 0xFF) as u8,
                    255,
                ]);
            }
            let _ = image::save_buffer(&path, &rgba, sw as u32, sh as u32, image::ColorType::Rgba8);
            if std::env::var("QS_EXIT").is_ok() {
                std::process::exit(0);
            }
        }
        let _ = buf.present();
        self.update_accessibility(cfg);
    }
}

/// Immutable snapshot of everything the page renderers need — `draw`
/// builds this before `buffer_mut` so page fns stay free functions and
/// never touch `&mut self` while the surface is borrowed.
struct View<'a> {
    cfg: &'a Config,
    page: usize,
    hover: Option<Hit>,
    recording: Option<Rec>,
    pulse: f64,
    want_mod: bool,
    rec_denied: Option<&'static str>,
    drop_open: Option<Drop>,
    confirm: Option<Hit>,
    sw_t: [f64; 5],
    stats: (usize, u64),
    caches: crate::sweep::Breakdown,
    index_count: i64,
    index_msg: Option<&'a str>,
    disk: Option<(u64, u64)>,
    update_ver: Option<&'a str>,
    recents: &'a [PathBuf],
    thumbs: &'a [Option<image::RgbaImage>],
    logo: Option<&'a image::RgbaImage>,
    ocr_langs: &'a [String],
    /// a pack install is running — the Install button locks + pulses
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    installing: bool,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    install_msg: Option<&'a str>,
    /// outcome of the last manual clean-up
    clean_msg: Option<&'a str>,
    /// outcome of the last Share "Test…" upload
    dest_test: Option<&'a str>,
    diag_status: Option<&'a str>,
    share_adv: bool,
}

// layout helpers ------------------------------------------------------------

fn card(x: f64, y: f64, rows: usize) -> LRect {
    (x, y, CW, ROW * rows.max(1) as f64)
}

/// Right-aligned control slot inside a card row.
fn slot(y: f64, w: f64) -> LRect {
    (CX + CW - 14.0 - w, y + (ROW - 30.0) / 2.0, w, 30.0)
}

pub fn standalone() -> Result<()> {
    enum StandaloneEvent {
        AccessKit(accesskit_winit::Event),
    }
    impl From<accesskit_winit::Event> for StandaloneEvent {
        fn from(ev: accesskit_winit::Event) -> Self {
            Self::AccessKit(ev)
        }
    }
    struct Run {
        cfg: Config,
        s: Option<Settings>,
        proxy: EventLoopProxy<StandaloneEvent>,
        next_appearance_poll: Option<std::time::Instant>,
    }
    impl winit::application::ApplicationHandler<StandaloneEvent> for Run {
        fn resumed(&mut self, el: &ActiveEventLoop) {
            match Settings::open(el, &self.cfg, self.proxy.clone()) {
                Ok(s) => self.s = Some(s),
                Err(e) => {
                    log::warn!("settings: {e:#}");
                    el.exit();
                }
            }
        }
        fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, ev: WindowEvent) {
            let Some(s) = &mut self.s else { return };
            if s.win_id() != id {
                return;
            }
            let before = self.cfg.clone();
            if let Some(e) = s.window_event(&mut self.cfg, ev) {
                match e {
                    SettingsEvent::Changed => self.cfg.save_changes(&before),
                    SettingsEvent::HotkeyRecord
                    | SettingsEvent::CheckUpdates
                    | SettingsEvent::InstallUpdate => {} // standalone: no host
                    SettingsEvent::Closed => el.exit(),
                }
            }
        }
        fn user_event(&mut self, el: &ActiveEventLoop, ev: StandaloneEvent) {
            let StandaloneEvent::AccessKit(ev) = ev;
            let Some(s) = &mut self.s else { return };
            if s.win_id() != ev.window_id {
                return;
            }
            let before = self.cfg.clone();
            if let Some(e) = s.accesskit_event(&mut self.cfg, ev.window_event) {
                match e {
                    SettingsEvent::Changed => self.cfg.save_changes(&before),
                    SettingsEvent::HotkeyRecord
                    | SettingsEvent::CheckUpdates
                    | SettingsEvent::InstallUpdate => {}
                    SettingsEvent::Closed => el.exit(),
                }
            }
        }
        fn about_to_wait(&mut self, el: &ActiveEventLoop) {
            let Some(s) = &mut self.s else { return };
            let now = std::time::Instant::now();
            if let Some(deadline) = &mut self.next_appearance_poll {
                if now >= *deadline {
                    if self.cfg.refresh_appearance() {
                        s.win().request_redraw();
                    }
                    *deadline = now + std::time::Duration::from_millis(500);
                }
            }
            s.about_to_wait();
            let mut wake = self.next_appearance_poll;
            if s.poll_needed() {
                let poll = now + std::time::Duration::from_millis(250);
                wake = Some(wake.map_or(poll, |next| next.min(poll)));
            }
            el.set_control_flow(wake.map_or(
                winit::event_loop::ControlFlow::Wait,
                winit::event_loop::ControlFlow::WaitUntil,
            ));
        }
    }
    let el = winit::event_loop::EventLoop::<StandaloneEvent>::with_user_event().build()?;
    let mut cfg = Config::load();
    // QS_ACCENT=name recolors the snapshot without touching saved prefs
    if let Ok(a) = std::env::var("QS_ACCENT") {
        cfg.accent = a;
    }
    // QS_THEME=dark|light previews a theme without touching saved prefs
    if let Ok(t) = std::env::var("QS_THEME") {
        cfg.theme = t;
        qs_theme::set_theme(&cfg.theme);
    }
    let preview = std::env::var_os("QS_THEME").is_some() || std::env::var_os("QS_ACCENT").is_some();
    let mut run = Run {
        cfg,
        s: None,
        proxy: el.create_proxy(),
        next_appearance_poll: (!preview).then(std::time::Instant::now),
    };
    el.run_app(&mut run)?;
    Ok(())
}

/// Files in the Library's full-text index — 0 when there's no index or
/// it can't be opened (first launch, cleared, corrupt).
fn index_count() -> i64 {
    qs_library::memory::Memory::open_default()
        .and_then(|m| m.count())
        .unwrap_or(0)
}
