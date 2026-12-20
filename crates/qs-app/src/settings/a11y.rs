//! AccessKit tree for the owner-drawn settings window.
//!
//! The pixels are custom, but the interactive geometry already exists in
//! `hits` after every draw. This module turns those hit rows into a small
//! semantic tree: VoiceOver can navigate the same controls keyboard Tab
//! reaches, and AccessKit press/focus actions are routed back through the
//! ordinary `click` path instead of duplicating settings behavior.

use accesskit::{Action, Node, NodeId, Rect, Role, TreeId, TreeInfo, TreeUpdate, Toggled};

use super::*;

const ROOT_ID: NodeId = NodeId(1);

fn rec_idx(r: Rec) -> u64 {
    match r {
        Rec::Global => 0,
        Rec::GlobalFull => 1,
        Rec::Save => 2,
        Rec::Copy => 3,
        Rec::Ocr => 4,
        Rec::Share => 5,
        Rec::Scroll => 6,
        Rec::Record => 7,
        Rec::Undo => 8,
    }
}

fn drop_idx(d: Drop) -> u64 {
    match d {
        Drop::RecentN => 0,
        Drop::KeepDays => 1,
        Drop::PopupPos => 2,
        Drop::Language => 9,
        Drop::AfterCapture => 3,
        Drop::Theme => 4,
        Drop::RecFps => 5,
        Drop::RecQuality => 6,
        Drop::RecSize => 7,
        Drop::DestKind => 8,
    }
}

/// Stable ids keep AccessKit updates quiet across redraws. Ranges are
/// spaced widely enough that adding another page/control never renumbers
/// an existing control.
fn hit_node_id(h: Hit) -> NodeId {
    let id = match h {
        Hit::Nav(i) => 1_000 + i as u64,
        Hit::Rec(r) => 1_100 + rec_idx(r),
        Hit::Drop(d) => 1_200 + drop_idx(d),
        Hit::DropOpt(i) => 1_300 + i as u64,
        Hit::Browse => 1_400,
        Hit::OpenDir => 1_401,
        Hit::Sw(s) => 1_500 + s.idx() as u64,
        Hit::Swatch(i) => 1_600 + i as u64,
        Hit::Recent(i) => 1_700 + i as u64,
        Hit::OcrAuto => 1_800,
        Hit::Lang(i) => 1_810 + i as u64,
        Hit::OcrInstall => 1_890,
        Hit::ViewAll => 1_900,
        Hit::Update => 1_901,
        Hit::ResetKeys => 1_902,
        Hit::ResetAll => 1_903,
        Hit::Clean => 1_904,
        Hit::CleanCache => 1_905,
        Hit::ClearIndex => 1_906,
        Hit::DestTest => 1_907,
        Hit::ExportDiagnostics => 1_908,
        Hit::OpenConfig => 1_909,
        Hit::ShareAdvanced => 1_910,
        Hit::Link(i) => 2_000 + i as u64,
        Hit::Close => 2_100,
    };
    NodeId(id)
}

fn rect(r: LRect, scale: f64) -> Rect {
    Rect {
        x0: r.0 * scale,
        y0: r.1 * scale,
        x1: (r.0 + r.2) * scale,
        y1: (r.1 + r.3) * scale,
    }
}

fn drop_label(d: Drop) -> &'static str {
    match d {
        Drop::RecentN => "Recent items",
        Drop::KeepDays => "Keep captures",
        Drop::PopupPos => "Popup position",
        Drop::Language => "Interface language",
        Drop::AfterCapture => "After capture",
        Drop::Theme => "Appearance mode",
        Drop::RecFps => "Recording frame rate",
        Drop::RecQuality => "Recording quality",
        Drop::RecSize => "Maximum recording resolution",
        Drop::DestKind => "Upload destination",
    }
}

fn rec_label(r: Rec) -> &'static str {
    match r {
        Rec::Global => "Change capture hotkey",
        Rec::GlobalFull => "Change fullscreen hotkey",
        Rec::Save => "Change Save shortcut",
        Rec::Copy => "Change Done shortcut",
        Rec::Ocr => "Change OCR shortcut",
        Rec::Share => "Change Share shortcut",
        Rec::Scroll => "Change scrolling capture shortcut",
        Rec::Record => "Change screen recording shortcut",
        Rec::Undo => "Change undo and redo shortcut",
    }
}

fn rec_current(cfg: &Config, r: Rec) -> String {
    match r {
        Rec::Global => crate::tray::display_hotkey(&cfg.hotkey),
        Rec::GlobalFull => crate::tray::display_hotkey(&cfg.hotkey_full),
        _ => format!("⌘+{}", key_str(cfg, r).to_uppercase()),
    }
}

fn sw_label(s: Sw) -> &'static str {
    match s {
        Sw::Login => "Launch at login",
        Sw::AutoUpd => "Automatically check for updates",
        Sw::CopySave => "Copy captures after saving",
        Sw::RecordGif => "Also save recordings as GIF",
        Sw::IndexText => "Search inside captures",
    }
}

fn sw_on(cfg: &Config, s: Sw) -> bool {
    match s {
        Sw::Login => cfg.launch_at_login,
        Sw::AutoUpd => cfg.auto_update,
        Sw::CopySave => cfg.copy_after_save,
        Sw::RecordGif => cfg.record_gif,
        Sw::IndexText => cfg.index_text,
    }
}

impl Settings {
    /// Forward platform action/activation requests into the same input
    /// path the mouse uses. Returned events are exactly the events a real
    /// click can produce, so the host needs no accessibility-specific
    /// behavior beyond routing them.
    pub(crate) fn accesskit_event(
        &mut self,
        cfg: &mut Config,
        ev: accesskit_winit::WindowEvent,
    ) -> Option<SettingsEvent> {
        match ev {
            accesskit_winit::WindowEvent::InitialTreeRequested => {
                self.a11y_active = true;
                // The first activation can arrive before the first draw has
                // registered hit geometry; repaint immediately and publish
                // the full tree from that draw.
                self.win.request_redraw();
                None
            }
            accesskit_winit::WindowEvent::AccessibilityDeactivated => {
                self.a11y_active = false;
                None
            }
            accesskit_winit::WindowEvent::ActionRequested(request) => {
                let hit = self
                    .hits
                    .iter()
                    .map(|&(_, h)| h)
                    .find(|&h| hit_node_id(h) == request.target_node)?;
                match request.action {
                    Action::Focus => {
                        self.focus = Some(hit);
                        self.focus_visible = true;
                        self.dirty = true;
                        None
                    }
                    Action::Click => {
                        self.focus = Some(hit);
                        self.focus_visible = true;
                        self.click(cfg, Some(hit))
                    }
                    Action::Expand => {
                        self.focus = Some(hit);
                        self.focus_visible = true;
                        match hit {
                            Hit::Drop(d) if self.drop_open == Some(d) => None,
                            _ => self.click(cfg, Some(hit)),
                        }
                    }
                    Action::Collapse => {
                        self.focus = Some(hit);
                        self.focus_visible = true;
                        match hit {
                            Hit::Drop(d) if self.drop_open == Some(d) => self.click(cfg, Some(hit)),
                            _ => None,
                        }
                    }
                    _ => None,
                }
            }
        }
    }

    /// Publish the tree after a draw, when `hits` matches the pixels on
    /// screen. AccessKit itself suppresses unchanged-node events; rebuilding
    /// the small settings tree each redraw is deliberately simple.
    pub(super) fn update_accessibility(&mut self, cfg: &Config) {
        if !self.a11y_active {
            return;
        }
        let update = self.accessibility_tree(cfg);
        if let Some(a11y) = &mut self.a11y {
            a11y.update_if_active(|| update);
        }
    }

    fn accessibility_tree(&self, cfg: &Config) -> TreeUpdate {
        let scale = self.win.scale_factor();
        let mut ordered: Vec<(LRect, Hit)> = Vec::new();
        for &(r, h) in &self.hits {
            if !ordered.iter().any(|&(_, existing)| existing == h) {
                ordered.push((r, h));
            }
        }

        let child_ids: Vec<NodeId> = ordered.iter().map(|&(_, h)| hit_node_id(h)).collect();
        let size = self.win.inner_size();
        let mut root = Node::new(Role::Window);
        root.set_label("Quickshort Settings");
        let page_name = PAGES
            .get(self.page)
            .map(|(name, _)| *name)
            .unwrap_or("Settings");
        root.set_description(format!("{page_name} settings page"));
        root.set_bounds(Rect {
            x0: 0.0,
            y0: 0.0,
            x1: size.width as f64,
            y1: size.height as f64,
        });
        root.set_children(child_ids);

        let mut nodes = Vec::with_capacity(ordered.len() + 1);
        nodes.push((ROOT_ID, root));
        for (r, h) in ordered {
            nodes.push((hit_node_id(h), self.accessibility_node(cfg, r, h, scale)));
        }

        let focus = self.focus.map_or(ROOT_ID, hit_node_id);
        TreeUpdate {
            nodes,
            tree: Some(TreeInfo {
                root: ROOT_ID,
                toolkit_name: Some("quickshort custom softbuffer UI".into()),
                toolkit_version: Some(env!("CARGO_PKG_VERSION").into()),
            }),
            tree_id: TreeId::ROOT,
            focus,
        }
    }

    fn accessibility_node(&self, cfg: &Config, r: LRect, h: Hit, scale: f64) -> Node {
        let mut node = Node::new(match h {
            Hit::Nav(_) => Role::Tab,
            Hit::Drop(_) => Role::ComboBox,
            Hit::DropOpt(_) => Role::MenuListOption,
            Hit::Sw(_) => Role::Switch,
            Hit::Swatch(_) => Role::RadioButton,
            Hit::OcrAuto | Hit::Lang(_) => Role::CheckBox,
            Hit::Link(_) => Role::Link,
            _ => Role::Button,
        });
        node.add_action(Action::Click);
        node.add_action(Action::Focus);
        node.set_bounds(rect(r, scale));

        match h {
            Hit::Nav(i) => {
                let name = PAGES.get(i).map(|(name, _)| *name).unwrap_or("Settings");
                node.set_label(format!("{name} settings"));
                node.set_selected(self.page == i);
                node.set_description("Settings page");
            }
            Hit::Rec(rec) => {
                node.set_label(rec_label(rec));
                let current = rec_current(cfg, rec);
                let desc = if self.recording == Some(rec) {
                    match rec {
                        Rec::Global | Rec::GlobalFull => {
                            "Press the new global shortcut. Escape cancels.".to_string()
                        }
                        _ => "Press Command or Control plus the new key. Escape cancels.".into(),
                    }
                } else {
                    format!("Current shortcut: {current}. Activate to record a new shortcut.")
                };
                node.set_description(desc);
            }
            Hit::Drop(d) => {
                node.set_label(drop_label(d));
                let (opts, cur) = drop_state(cfg, d);
                if let Some(value) = opts.get(cur) {
                    node.set_value(*value);
                }
                node.set_expanded(self.drop_open == Some(d));
                node.add_action(Action::Expand);
                node.add_action(Action::Collapse);
                node.set_description(drop_description(cfg, d));
            }
            Hit::DropOpt(i) => {
                if let Some(d) = self.drop_open {
                    let (opts, cur) = drop_state(cfg, d);
                    if let Some(value) = opts.get(i) {
                        node.set_label(*value);
                    } else {
                        node.set_label(format!("Option {}", i + 1));
                    }
                    node.set_selected(i == cur);
                    node.set_description(drop_label(d));
                } else {
                    node.set_label(format!("Option {}", i + 1));
                }
            }
            Hit::Browse => {
                node.set_label("Change save folder");
                node.set_description(format!(
                    "Current folder: {}",
                    cfg.save_dir().display()
                ));
            }
            Hit::OpenDir => {
                node.set_label("Open screenshots folder");
                node.set_description(cfg.save_dir().display().to_string());
            }
            Hit::Sw(s) => {
                node.set_label(sw_label(s));
                node.set_toggled(Toggled::from(sw_on(cfg, s)));
                node.set_description(switch_description(s));
            }
            Hit::Swatch(i) => {
                if let Some((name, _)) = ACCENTS.get(i) {
                    node.set_label(format!("{} accent color", accent_display_name(name)));
                    node.set_selected(cfg.accent == *name);
                } else {
                    node.set_label(format!("Accent color {}", i + 1));
                }
                node.set_description("Used for selections and highlights");
            }
            Hit::Recent(i) => {
                let name = self
                    .recents
                    .get(i)
                    .and_then(|p| p.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| format!("Capture {}", i + 1));
                node.set_label(name);
                node.set_description("Open capture");
            }
            Hit::OcrAuto => {
                node.set_label("Auto-detect OCR language");
                node.set_toggled(Toggled::from(cfg.ocr_lang.trim() == "auto"));
                node.set_description("Let the engine identify the script");
            }
            Hit::Lang(i) => {
                if let Some(lang) = qs_ocr::LANGS.get(i) {
                    node.set_label(lang.1);
                    let selected = qs_ocr::lang_codes(&cfg.ocr_lang)
                        .iter()
                        .any(|code| code == lang.0);
                    node.set_toggled(Toggled::from(selected));
                    if !self.ocr_langs.iter().any(|installed| installed == lang.0) {
                        node.set_description("Language pack is not installed");
                    }
                } else {
                    node.set_label(format!("OCR language {}", i + 1));
                }
            }
            Hit::OcrInstall => {
                node.set_label("Install missing OCR language packs");
                node.set_description("Requires the system package installer");
            }
            Hit::ViewAll => {
                node.set_label("Open captures folder");
                node.set_description(cfg.save_dir().display().to_string());
            }
            Hit::Update => {
                if let Some(version) = &self.update_ver {
                    node.set_label(format!("Update to version {version} and restart"));
                } else {
                    node.set_label("Check for updates");
                }
            }
            Hit::ResetKeys => {
                node.set_label(if self.confirm == Some(h) {
                    "Confirm reset shortcuts to defaults"
                } else {
                    "Reset shortcuts to defaults"
                });
                node.set_description("Restore every overlay action shortcut");
            }
            Hit::ResetAll => {
                node.set_label(if self.confirm == Some(h) {
                    "Confirm reset all settings"
                } else {
                    "Reset all settings"
                });
                node.set_description("Restore hotkeys, shortcuts, accent, folders and behavior");
            }
            Hit::Clean => {
                node.set_label(if self.confirm == Some(h) {
                    "Confirm clean old captures now"
                } else {
                    "Clean old captures now"
                });
                node.set_description("Apply the retention policy immediately");
            }
            Hit::CleanCache => {
                node.set_label(if self.confirm == Some(h) {
                    "Confirm clean cache"
                } else {
                    "Clean cache"
                });
                node.set_description("Thumbnails rebuild on demand; recovery copies expire");
            }
            Hit::ClearIndex => {
                node.set_label(if self.confirm == Some(h) {
                    "Confirm clear OCR search index"
                } else {
                    "Clear OCR search index"
                });
                node.set_description("The index rebuilds as you browse captures");
            }
            Hit::DestTest => {
                node.set_label("Test upload destination");
                node.set_description("Send a tiny image through the configured destination");
            }
            Hit::ExportDiagnostics => {
                node.set_label("Export diagnostics");
                node.set_description("Write a redacted diagnostics bundle for support");
            }
            Hit::ShareAdvanced => {
                node.set_label("Advanced sharing options");
                node.set_description("Show or hide custom storage and secrets settings");
            }
            Hit::OpenConfig => {
                node.set_label("Open config.toml");
                node.set_description("Edit custom upload destination settings");
            }
            Hit::Link(i) => {
                if let Some((title, url)) = LINKS.get(i) {
                    node.set_label(*title);
                    node.set_description(*url);
                } else {
                    node.set_label("Quickshort link");
                }
            }
            Hit::Close => {
                node.set_label("Close settings");
            }
        }
        node
    }
}

fn drop_description(cfg: &Config, d: Drop) -> String {
    match d {
        Drop::RecentN => "Captures listed in the tray menu".into(),
        Drop::KeepDays => {
            if cfg.keep_days == 0 {
                "Files stay until you remove them".into()
            } else {
                "Older files are removed automatically".into()
            }
        }
        Drop::PopupPos => "Where toasts, capture cards and the recording control appear".into(),
        Drop::Language => "Language of menus, settings and messages".into(),
        Drop::AfterCapture => "What happens once a capture is saved".into(),
        Drop::Theme => "Light or dark appearance".into(),
        Drop::RecFps => "Higher is smoother motion and larger files".into(),
        Drop::RecQuality => "Higher quality means larger files".into(),
        Drop::RecSize => "Scale the video down while keeping its aspect".into(),
        Drop::DestKind => "Where Share uploads captures".into(),
    }
}

fn switch_description(s: Sw) -> &'static str {
    match s {
        Sw::Login => "Start Quickshort when you log in",
        Sw::AutoUpd => "Check once a day in the background",
        Sw::CopySave => "Saved screenshots also go to the clipboard",
        Sw::RecordGif => "Save a GIF next to each mp4",
        Sw::IndexText => "Index capture text for library search",
    }
}

fn accent_display_name(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => "Custom".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn control_node_ids_are_unique() {
        let hits = [
            Hit::Nav(0),
            Hit::Nav(7),
            Hit::Rec(Rec::Global),
            Hit::Rec(Rec::Undo),
            Hit::Drop(Drop::RecentN),
            Hit::Drop(Drop::DestKind),
            Hit::DropOpt(0),
            Hit::DropOpt(8),
            Hit::Browse,
            Hit::OpenDir,
            Hit::Sw(Sw::Login),
            Hit::Sw(Sw::IndexText),
            Hit::Swatch(0),
            Hit::Swatch(5),
            Hit::Recent(0),
            Hit::OcrAuto,
            Hit::Lang(0),
            Hit::OcrInstall,
            Hit::ViewAll,
            Hit::Update,
            Hit::ResetKeys,
            Hit::ResetAll,
            Hit::Clean,
            Hit::CleanCache,
            Hit::ClearIndex,
            Hit::DestTest,
            Hit::ExportDiagnostics,
            Hit::OpenConfig,
            Hit::ShareAdvanced,
            Hit::Link(0),
            Hit::Close,
        ];
        let ids: HashSet<_> = hits.into_iter().map(hit_node_id).collect();
        assert_eq!(ids.len(), hits.len(), "accessibility node id collision");
    }

    #[test]
    fn every_control_family_has_a_voiceover_label() {
        for r in [
            Rec::Global,
            Rec::GlobalFull,
            Rec::Save,
            Rec::Copy,
            Rec::Ocr,
            Rec::Share,
            Rec::Scroll,
            Rec::Record,
            Rec::Undo,
        ] {
            assert!(!rec_label(r).is_empty());
        }
        for d in [
            Drop::RecentN,
            Drop::KeepDays,
            Drop::PopupPos,
            Drop::Language,
            Drop::AfterCapture,
            Drop::Theme,
            Drop::RecFps,
            Drop::RecQuality,
            Drop::RecSize,
            Drop::DestKind,
        ] {
            assert!(!drop_label(d).is_empty());
        }
        for s in [Sw::Login, Sw::AutoUpd, Sw::CopySave, Sw::RecordGif, Sw::IndexText] {
            assert!(!sw_label(s).is_empty());
            assert!(!switch_description(s).is_empty());
        }
    }
}
