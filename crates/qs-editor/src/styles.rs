//! Quick Styles: named presets that set every style knob of a tool at once.
//!
//! Each creative tool ships eight defaults (colours, widths, sizes, stamp
//! kinds…). The user can save the style of the current selection as a custom
//! preset; those live in `quickshort/styles.json` in the config directory and are
//! listed after the defaults for the same tool.
//!
//! Applying a preset goes through [`qs_edit::Editor::apply_style`], so the
//! whole preset is a single undo step and new objects keep using it.

use crate::theme;
use eframe::egui::{self, Color32, Pos2, RichText, Ui, Vec2};
use qs_doc::{
    Align, ArrowHead, BlurMode, CalloutShape, Fill, MagnifyShape, StampKind, TextStyle, PALETTE,
    PIX_BLOCK,
};
use qs_edit::{Editor, Style, Tool};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Presets kept per tool; custom ones append to the defaults.
pub const PRESETS_PER_TOOL: usize = 8;

/// One named preset. Every field mirrors [`qs_edit::Style`], so a preset can
/// be applied to any kind (knobs a kind does not have are simply ignored).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuickStyle {
    pub name: String,
    pub rgb: u32,
    pub width: f32,
    #[serde(default)]
    pub fill: Fill,
    pub text: TextStyle,
    pub arrow_head: ArrowHead,
    pub callout_shape: CalloutShape,
    pub blur_mode: BlurMode,
    pub blur_strength: f32,
    pub magnify_zoom: f32,
    pub magnify_shape: MagnifyShape,
    pub spot_dim: f32,
    pub spot_blur: f32,
    pub stamp_kind: StampKind,
    pub eraser_width: f32,
    pub step_radius: f32,
    /// Paint-bucket tolerance; `default` keeps older `styles.json` loadable.
    #[serde(default = "default_fill_tolerance")]
    pub fill_tolerance: u8,
    /// Starred presets sort first. `default` keeps older files loadable.
    #[serde(default)]
    pub favorite: bool,
}

fn default_fill_tolerance() -> u8 {
    24
}

impl QuickStyle {
    fn new(name: &str, rgb: u32) -> Self {
        let mut s = Self::from_style(&Style::default());
        s.name = name.to_owned();
        s.rgb = rgb;
        s
    }

    /// Capture a full style (from a selection or the tool defaults).
    pub fn from_style(st: &Style) -> Self {
        Self {
            name: String::new(),
            rgb: st.rgb,
            width: st.width,
            fill: st.fill,
            text: st.text,
            arrow_head: st.arrow_head,
            callout_shape: st.callout_shape,
            blur_mode: st.blur_mode,
            blur_strength: st.blur_strength,
            magnify_zoom: st.magnify_zoom,
            magnify_shape: st.magnify_shape,
            spot_dim: st.spot_dim,
            spot_blur: st.spot_blur,
            stamp_kind: st.stamp_kind,
            eraser_width: st.eraser_width,
            step_radius: st.step_radius,
            fill_tolerance: st.fill_tolerance,
            favorite: false,
        }
    }

    pub fn to_style(&self) -> Style {
        Style {
            rgb: self.rgb,
            width: self.width,
            fill: self.fill,
            text: self.text,
            arrow_head: self.arrow_head,
            callout_shape: self.callout_shape,
            blur_mode: self.blur_mode,
            blur_strength: self.blur_strength,
            magnify_zoom: self.magnify_zoom,
            magnify_shape: self.magnify_shape,
            spot_dim: self.spot_dim,
            spot_blur: self.spot_blur,
            stamp_kind: self.stamp_kind,
            eraser_width: self.eraser_width,
            step_radius: self.step_radius,
            fill_tolerance: self.fill_tolerance,
            ..Style::default()
        }
    }
}

/// Stable key used in the config file.
pub fn tool_key(tool: Tool) -> &'static str {
    match tool {
        Tool::Select => "select",
        Tool::Pen => "pen",
        Tool::Highlighter => "highlighter",
        Tool::Arrow => "arrow",
        Tool::Line => "line",
        Tool::Rect => "rect",
        Tool::Triangle => "triangle",
        Tool::Diamond => "diamond",
        Tool::Star => "star",
        Tool::Hexagon => "hexagon",
        Tool::Ellipse => "ellipse",
        Tool::Text => "text",
        Tool::Callout => "callout",
        Tool::Step => "step",
        Tool::Blur => "blur",
        Tool::Magnify => "magnify",
        Tool::Spotlight => "spotlight",
        Tool::Stamp => "stamp",
        Tool::Eraser => "eraser",
        Tool::Crop => "crop",
        Tool::Cutout => "cutout",
        Tool::SelectRegion => "region",
        Tool::Fill => "fill",
        Tool::SmartMove => "smart_move",
    }
}

pub fn tool_from_key(key: &str) -> Option<Tool> {
    [
        Tool::Pen,
        Tool::Highlighter,
        Tool::Arrow,
        Tool::Line,
        Tool::Rect,
        Tool::Ellipse,
        Tool::Text,
        Tool::Callout,
        Tool::Step,
        Tool::Blur,
        Tool::Magnify,
        Tool::Spotlight,
        Tool::Stamp,
        Tool::Eraser,
        Tool::Fill,
    ]
    .into_iter()
    .find(|t| tool_key(*t) == key)
}

const PALETTE_NAME: [&str; 8] = [
    "Crimson", "Amber", "Sun", "Mint", "Blue", "Violet", "White", "Ink",
];

/// Eight built-in presets for `tool` (empty for tools that take no style).
pub fn defaults_for(tool: Tool) -> Vec<QuickStyle> {
    let colours = || {
        PALETTE
            .iter()
            .zip(PALETTE_NAME)
            .map(|(&rgb, name)| QuickStyle::new(name, rgb))
            .collect::<Vec<_>>()
    };
    let mut out = match tool {
        Tool::Pen | Tool::Highlighter | Tool::Line | Tool::Arrow | Tool::Fill => colours(),
        // Smart Move carries no style knobs, so it has no presets to offer.
        Tool::SmartMove => Vec::new(),
        Tool::Rect | Tool::Ellipse | Tool::Triangle | Tool::Diamond | Tool::Star | Tool::Hexagon => colours()
            .into_iter()
            .enumerate()
            .map(|(i, mut q)| {
                // alternate outline / filled looks
                if i % 2 == 1 {
                    q.fill = Fill::Solid {
                        rgb: q.rgb,
                        alpha: 0.25,
                    };
                }
                q
            })
            .collect(),
        Tool::Text | Tool::Callout => {
            let sizes = [12.0, 14.0, 18.0, 24.0, 32.0, 48.0];
            sizes
                .iter()
                .map(|&px| {
                    let mut q = QuickStyle::new(&format!("{px:.0} px"), PALETTE[0]);
                    q.text.px = px;
                    q
                })
                .chain(["Title", "Title centred"].iter().map(|name| {
                    let mut q = QuickStyle::new(name, PALETTE[7]);
                    q.text.px = 32.0;
                    q.text.bold = true;
                    if *name == "Title centred" {
                        q.text.align = Align::Center;
                    }
                    q
                }))
                .collect()
        }
        Tool::Step => colours(),
        Tool::Blur => {
            let mut v = Vec::new();
            for (mode, label) in [(BlurMode::Pixelate, "Pixelate"), (BlurMode::Gaussian, "Blur")] {
                for (i, k) in [1.0, 2.0, 3.0, 4.0].iter().enumerate() {
                    let mut q = QuickStyle::new(&format!("{label} {}", i + 1), PALETTE[7]);
                    q.blur_mode = mode;
                    q.blur_strength = PIX_BLOCK * k;
                    v.push(q);
                }
            }
            v
        }
        Tool::Magnify => {
            let mut v = Vec::new();
            for shape in [MagnifyShape::Ellipse, MagnifyShape::Rect] {
                for zoom in [1.5f32, 2.0, 3.0, 4.0] {
                    let mut q = QuickStyle::new(&format!("{zoom:.1}× {shape:?}"), PALETTE[4]);
                    q.magnify_shape = shape;
                    q.magnify_zoom = zoom;
                    v.push(q);
                }
            }
            v
        }
        Tool::Spotlight => [0.4f32, 0.6, 0.75, 0.9]
            .iter()
            .flat_map(|&dim| {
                [0.0f32, 16.0].into_iter().map(move |feather| {
                    let name = if feather > 0.0 {
                        format!("Dim {:.0}% soft", dim * 100.0)
                    } else {
                        format!("Dim {:.0}%", dim * 100.0)
                    };
                    let mut q = QuickStyle::new(&name, PALETTE[7]);
                    q.spot_dim = dim;
                    q.spot_blur = feather;
                    q
                })
            })
            .collect(),
        Tool::Stamp => StampKind::ALL
            .iter()
            .map(|&kind| {
                let mut q = QuickStyle::new(kind.label(), PALETTE[0]);
                q.stamp_kind = kind;
                q
            })
            .collect(),
        Tool::Eraser => [4.0f32, 8.0, 12.0, 16.0, 24.0, 32.0, 48.0, 64.0]
            .iter()
            .map(|&w| {
                let mut q = QuickStyle::new(&format!("{w:.0} px"), PALETTE[7]);
                q.eraser_width = w;
                q
            })
            .collect(),
        Tool::Select | Tool::Crop | Tool::Cutout | Tool::SelectRegion => Vec::new(),
    };
    out.truncate(PRESETS_PER_TOOL);
    out
}

/// A saved Beautify look (#129): the backdrop plus the frame chrome it is
/// meant to be applied with. Applying one replaces background, border and
/// shadow and watermark in the document — other effects are left alone.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BeautifyPreset {
    pub name: String,
    #[serde(default)]
    pub background: Option<qs_doc::BackgroundEffect>,
    #[serde(default)]
    pub border: Option<qs_doc::BorderEffect>,
    #[serde(default)]
    pub shadow: Option<qs_doc::ShadowEffect>,
    /// Branding layer saved with the look — toggling a preset can also
    /// switch a watermark/footer on or off in one click.
    #[serde(default)]
    pub watermark: Option<qs_doc::WatermarkEffect>,
    #[serde(default)]
    pub favorite: bool,
}

/// Custom presets, one list per tool key.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Library {
    #[serde(default)]
    pub custom: Vec<(String, QuickStyle)>,
    /// Saved Beautify looks. `default` keeps older `styles.json` loadable.
    #[serde(default)]
    pub beautify: Vec<BeautifyPreset>,
}

fn config_dir() -> Option<PathBuf> {
    Some(qs_platform::paths::config_base()?.join("quickshort"))
}

/// `quickshort/styles.json` in the user's config directory.
pub fn library_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("styles.json"))
}

impl Library {
    /// Load from disk; a missing or unreadable file is an empty library.
    pub fn load() -> Self {
        library_path().map(|p| Self::load_from(&p)).unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Self {
        std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// Write the library, creating the config directory when needed.
    pub fn save_to(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self)?)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let path = library_path()
            .ok_or_else(|| anyhow::anyhow!("no config directory for this user"))?;
        self.save_to(&path)
    }

    /// Custom presets for `tool`, oldest first.
    pub fn for_tool(&self, tool: Tool) -> Vec<QuickStyle> {
        let key = tool_key(tool);
        self.custom
            .iter()
            .filter(|(k, _)| k == key)
            .map(|(_, q)| q.clone())
            .collect()
    }

    /// Star / unstar a saved preset. Returns false when no such preset exists
    /// (built-ins are regenerated each launch and are not persisted).
    pub fn toggle_favorite(&mut self, tool: Tool, name: &str) -> bool {
        let key = tool_key(tool);
        let Some(slot) = self
            .custom
            .iter_mut()
            .find(|(k, q)| k == key && q.name == name)
        else {
            return false;
        };
        slot.1.favorite = !slot.1.favorite;
        true
    }

    /// Add or replace a preset of the same name for `tool`.
    pub fn upsert(&mut self, tool: Tool, quick: QuickStyle) {
        let key = tool_key(tool).to_owned();
        if let Some(slot) = self
            .custom
            .iter_mut()
            .find(|(k, q)| *k == key && q.name == quick.name)
        {
            slot.1 = quick;
        } else {
            self.custom.push((key, quick));
        }
    }

    pub fn remove(&mut self, tool: Tool, name: &str) {
        let key = tool_key(tool);
        self.custom
            .retain(|(k, q)| !(k == key && q.name == name));
    }

    /// Saved Beautify looks, starred first with stable order inside groups.
    pub fn beautify_list(&self) -> Vec<BeautifyPreset> {
        let mut out = self.beautify.clone();
        out.sort_by_key(|p| !p.favorite);
        out
    }

    pub fn beautify_named(&self, name: &str) -> Option<BeautifyPreset> {
        self.beautify.iter().find(|p| p.name == name).cloned()
    }

    /// Add or replace the Beautify look of the same name.
    pub fn upsert_beautify(&mut self, preset: BeautifyPreset) {
        if let Some(slot) = self.beautify.iter_mut().find(|p| p.name == preset.name) {
            *slot = preset;
        } else {
            self.beautify.push(preset);
        }
    }

    pub fn remove_beautify(&mut self, name: &str) {
        self.beautify.retain(|p| p.name != name);
    }
}

/// Capture the document's current background/border/shadow as a look.
pub fn beautify_capture(editor: &Editor, name: String) -> BeautifyPreset {
    let fx = &editor.doc().effects;
    BeautifyPreset {
        name,
        background: fx.background.clone(),
        border: fx.border.clone(),
        shadow: fx.shadow.clone(),
        watermark: fx.watermark.clone(),
        favorite: false,
    }
}

/// Apply a saved look — swaps background/border/shadow in a single undo
/// step (`set_effects` records the whole effects draft as one entry).
pub fn beautify_apply(editor: &mut Editor, preset: &BeautifyPreset) -> bool {
    let mut fx = editor.doc().effects.clone();
    fx.background = preset.background.clone();
    fx.border = preset.border.clone();
    fx.shadow = preset.shadow.clone();
    fx.watermark = preset.watermark.clone();
    editor.set_effects(fx)
}

/// A readable default name for "save current look as…".
pub fn beautify_suggested_name(library: &Library) -> String {
    format!("Look {}", library.beautify.len() + 1)
}

/// Cheap zero-allocation check for whether the quick-style bar has any presets
/// for the active tool.
pub fn has_presets_for(editor: &Editor, library: &Library) -> bool {
    let tool = editor.tool();
    let has_defaults = !matches!(
        tool,
        Tool::Select | Tool::SmartMove | Tool::Crop | Tool::Cutout | Tool::SelectRegion
    );
    has_defaults || !library.for_tool(tool).is_empty()
}

/// Everything the quick-style bar shows for the current tool.
pub fn presets_for(editor: &Editor, library: &Library) -> Vec<QuickStyle> {
    let tool = editor.tool();
    let mut out = defaults_for(tool);
    out.extend(library.for_tool(tool));
    // Stable partition: starred presets first, original order kept inside each
    // group so the bar does not reshuffle as the user stars things.
    out.sort_by_key(|q| !q.favorite);
    out
}

/// Presets matching the bar's filter text (case-insensitive substring on the
/// name). An empty query keeps everything.
pub fn filter_presets(presets: Vec<QuickStyle>, query: &str) -> Vec<QuickStyle> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return presets;
    }
    presets
        .into_iter()
        .filter(|q| q.name.to_lowercase().contains(&needle))
        .collect()
}

/// Star or unstar a saved preset. Built-in presets are regenerated on every
/// launch, so they are not persisted and cannot be favourited.
pub fn toggle_favorite(library: &mut Library, tool: Tool, name: &str) -> bool {
    library.toggle_favorite(tool, name)
}

/// Apply one preset: tool defaults plus the whole selection, one undo step.
pub fn apply(editor: &mut Editor, quick: &QuickStyle) -> bool {
    editor.apply_style(quick.to_style())
}

/// A readable default name for "save current style as…".
pub fn suggested_name(editor: &Editor) -> String {
    let count = editor.selection().len();
    let base = if count > 1 {
        format!("{} ×{count}", tool_label(editor.tool()))
    } else {
        tool_label(editor.tool()).to_owned()
    };
    format!("{base} custom")
}

/// Keep the current style as a custom preset of the active tool and return
/// its name. The caller persists the library.
pub fn add_current(editor: &Editor, library: &mut Library) -> String {
    let mut quick = QuickStyle::from_style(&editor.current_style());
    quick.name = suggested_name(editor);
    let name = quick.name.clone();
    library.upsert(editor.tool(), quick);
    name
}

pub fn tool_label(tool: Tool) -> &'static str {
    match tool {
        Tool::Select => "Select",
        Tool::Pen => "Pen",
        Tool::Highlighter => "Highlighter",
        Tool::Arrow => "Arrow",
        Tool::Line => "Line",
        Tool::Rect => "Rect",
        Tool::Triangle => "Triangle",
        Tool::Diamond => "Diamond",
        Tool::Star => "Star",
        Tool::Hexagon => "Hexagon",
        Tool::Ellipse => "Ellipse",
        Tool::Text => "Text",
        Tool::Callout => "Callout",
        Tool::Step => "Step",
        Tool::Blur => "Blur",
        Tool::Magnify => "Magnify",
        Tool::Spotlight => "Spotlight",
        Tool::Stamp => "Stamp",
        Tool::Eraser => "Eraser",
        Tool::Crop => "Crop",
        Tool::Cutout => "Cutout",
        Tool::SelectRegion => "Region",
        Tool::Fill => "Fill",
        Tool::SmartMove => "Smart Move",
    }
}

/// Swatch colour of a preset, for the chip.
fn swatch(quick: &QuickStyle) -> Color32 {
    Color32::from_rgb(
        (quick.rgb >> 16) as u8,
        (quick.rgb >> 8) as u8,
        quick.rgb as u8,
    )
}

/// Chips under the properties bar: one click applies the whole preset.
/// Returns true when the document changed.
pub fn render_bar(
    ui: &mut Ui,
    editor: &mut Editor,
    library: &mut Library,
    filter: &mut String,
) -> bool {
    let tool = editor.tool();
    let all = presets_for(editor, library);
    let presets = filter_presets(all, filter);
    let mut changed = false;
    let mut save_current = false;

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Quick Styles")
                .color(theme::text_tertiary())
                .size(qs_theme::font::CAPTION as f32),
        );
        ui.add_space(qs_theme::space::XS as f32);
        if presets.is_empty() {
            let msg = if filter.trim().is_empty() {
                "No presets for this tool"
            } else {
                "No preset matches"
            };
            ui.label(
                RichText::new(msg)
                    .color(theme::text_disabled())
                    .size(qs_theme::font::SMALL as f32),
            );
        }
        egui::ScrollArea::horizontal()
            .id_salt("quick_styles")
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for quick in &presets {
                        let response = chip(ui, quick);
                        if response.clicked() && apply(editor, quick) {
                            changed = true;
                        }
                        response.context_menu(|ui| {
                            if library.for_tool(tool).iter().any(|q| q.name == quick.name) {
                                let label = if quick.favorite {
                                    "Remove from favourites"
                                } else {
                                    "Add to favourites"
                                };
                                if ui.button(label).clicked() {
                                    library.toggle_favorite(tool, &quick.name);
                                    let _ = library.save();
                                }
                                if ui.button("Delete preset").clicked() {
                                    library.remove(tool, &quick.name);
                                    let _ = library.save();
                                }
                            } else {
                                ui.label(
                                    RichText::new("Built-in preset")
                                        .color(theme::text_tertiary()),
                                );
                                ui.label(
                                    RichText::new("Save it as a preset to favourite it")
                                        .color(theme::text_tertiary())
                                        .size(qs_theme::font::CAPTION as f32),
                                );
                            }
                        });
                    }
                });
            });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if crate::components::pill_button(
                ui,
                "Save style",
                "Save the current style as a custom preset",
            ) {
                save_current = true;
            }
            ui.add_sized(
                [96.0, 24.0],
                egui::TextEdit::singleline(filter).hint_text("Filter"),
            );
        });
    });

    if save_current {
        add_current(editor, library);
        let _ = library.save();
    }
    changed
}

fn chip(ui: &mut Ui, quick: &QuickStyle) -> egui::Response {
    let label_w = (quick.name.chars().count() as f32 * 6.2).clamp(18.0, 96.0);
    let star_w = if quick.favorite { 11.0 } else { 0.0 };
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(24.0 + star_w + label_w, 26.0), egui::Sense::click());
    let hovered = response.hovered();
    let painter = ui.painter();
    // Same fill/border language as `components::pill_button`: an inactive chip
    // used to be invisible until hovered.
    painter.rect_filled(
        rect,
        egui::CornerRadius::same(6),
        if hovered {
            theme::bg_btn_secondary_hover_top()
        } else {
            theme::bg_btn_secondary_top()
        },
    );
    painter.rect_stroke(
        rect,
        egui::CornerRadius::same(6),
        egui::Stroke::new(
            1.0,
            if hovered {
                theme::border_hot()
            } else {
                theme::border_subtle()
            },
        ),
        egui::StrokeKind::Inside,
    );
    if quick.favorite {
        // A dot, not a star glyph: the bundled fonts have no U+2605.
        painter.circle_filled(
            Pos2::new(rect.left() + 8.0, rect.center().y),
            3.0,
            theme::amber_orange(),
        );
    }
    let dot = Pos2::new(rect.left() + 13.0 + star_w, rect.center().y);
    painter.circle_filled(dot, 6.0, swatch(quick));
    painter.circle_stroke(
        dot,
        6.0,
        egui::Stroke::new(1.0, theme::border_subtle()),
    );
    painter.text(
        Pos2::new(dot.x + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        &quick.name,
        egui::FontId::proportional(qs_theme::font::SMALL as f32),
        if hovered {
            theme::text_primary()
        } else {
            theme::text_secondary()
        },
    );
    response.on_hover_text(&quick.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_tool() -> Vec<Tool> {
        [
            Tool::Pen,
            Tool::Highlighter,
            Tool::Arrow,
            Tool::Line,
            Tool::Rect,
            Tool::Ellipse,
            Tool::Text,
            Tool::Callout,
            Tool::Step,
            Tool::Blur,
            Tool::Magnify,
            Tool::Spotlight,
            Tool::Stamp,
            Tool::Eraser,
        ]
        .into_iter()
        .collect()
    }

    #[test]
    fn every_creative_tool_ships_eight_named_presets() {
        for tool in every_tool() {
            let presets = defaults_for(tool);
            assert_eq!(
                presets.len(),
                PRESETS_PER_TOOL,
                "{} has {} presets",
                tool_key(tool),
                presets.len()
            );
            let mut names = presets.iter().map(|p| p.name.clone()).collect::<Vec<_>>();
            names.sort();
            names.dedup();
            assert_eq!(
                names.len(),
                PRESETS_PER_TOOL,
                "{} has duplicate preset names",
                tool_key(tool)
            );
        }
        assert!(defaults_for(Tool::Select).is_empty());
        assert!(defaults_for(Tool::Crop).is_empty());
    }

    #[test]
    fn presets_round_trip_through_the_style_struct() {
        for tool in every_tool() {
            for quick in defaults_for(tool) {
                // `Style` carries no name, so compare the knobs and re-attach it
                let mut back = QuickStyle::from_style(&quick.to_style());
                back.name = quick.name.clone();
                assert_eq!(back, quick, "{} preset lost a knob", tool_key(tool));
            }
        }
    }

    #[test]
    fn custom_presets_persist_and_replace_by_name() {
        let dir = std::env::temp_dir().join(format!("qs-styles-{}", std::process::id()));
        let path = dir.join("styles.json");
        let _ = std::fs::remove_dir_all(&dir);

        let mut lib = Library::default();
        let mut mine = QuickStyle::from_style(&Style::default());
        mine.name = "Mine".to_owned();
        mine.rgb = 0x123456;
        lib.upsert(Tool::Rect, mine.clone());
        lib.save_to(&path).unwrap();

        let mut back = Library::load_from(&path);
        assert_eq!(back.for_tool(Tool::Rect), vec![mine.clone()]);
        assert!(back.for_tool(Tool::Pen).is_empty());

        mine.rgb = 0x654321;
        back.upsert(Tool::Rect, mine.clone());
        assert_eq!(back.for_tool(Tool::Rect).len(), 1, "same name replaces");
        assert_eq!(back.for_tool(Tool::Rect)[0].rgb, 0x654321);

        back.remove(Tool::Rect, "Mine");
        assert!(back.for_tool(Tool::Rect).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tool_keys_round_trip_and_ignore_junk() {
        for tool in every_tool() {
            assert_eq!(tool_from_key(tool_key(tool)), Some(tool));
        }
        assert_eq!(tool_from_key("nope"), None);
    }

    #[test]
    fn applying_a_preset_styles_the_selection_in_one_step() {
        use qs_doc::Document;
        let mut e = Editor::new(Document::new(80, 60, 1.0));
        e.set_tool(Tool::Rect);
        e.pointer_down(qs_doc::PointF::new(10.0, 10.0));
        e.pointer_move(qs_doc::PointF::new(40.0, 30.0), false);
        e.pointer_up(qs_doc::PointF::new(40.0, 30.0));
        e.set_tool(Tool::Select);
        e.select(Some(e.doc().objects[0].id));

        let solid = defaults_for(Tool::Rect)
            .into_iter()
            .find(|q| q.fill != Fill::None)
            .expect("a filled default");
        assert!(apply(&mut e, &solid));
        let kind = &e.doc().objects[0].kind;
        match kind {
            qs_doc::ObjectKind::Rect { stroke, fill, .. } => {
                assert_eq!(stroke.rgb, solid.rgb);
                assert_eq!(*fill, solid.fill);
            }
            k => panic!("{k:?}"),
        }
        assert!(e.undo());
        match &e.doc().objects[0].kind {
            qs_doc::ObjectKind::Rect { fill, .. } => assert_eq!(*fill, Fill::None),
            k => panic!("{k:?}"),
        }
    }

    #[test]
    fn suggested_names_mention_the_tool_and_count() {
        use qs_doc::Document;
        let mut e = Editor::new(Document::new(20, 20, 1.0));
        e.set_tool(Tool::Arrow);
        assert_eq!(suggested_name(&e), "Arrow custom");
        assert_eq!(qs_doc::SIZES.len(), 3, "sizes stay the documented S/M/L");
    }
    #[test]
    fn saving_the_current_style_gives_the_tool_its_first_preset() {
        let mut lib = Library::default();
        let mut editor = Editor::new(qs_doc::Document::new(80, 60, 1.0));
        editor.set_tool(Tool::Rect);
        assert!(lib.for_tool(Tool::Rect).is_empty());

        let name = add_current(&editor, &mut lib);
        assert_eq!(name, "Rect custom");
        assert_eq!(lib.for_tool(Tool::Rect).len(), 1, "the bar is shown from now on");
    }

    #[test]
    fn favourites_sort_first_without_reshuffling_the_rest() {
        let mut lib = Library::default();
        let mut a = QuickStyle::new("Alpha", 0x112233);
        let mut b = QuickStyle::new("Beta", 0x445566);
        let c = QuickStyle::new("Gamma", 0x778899);
        b.favorite = true;
        a.favorite = true;
        lib.upsert(Tool::Rect, a);
        lib.upsert(Tool::Rect, b);
        lib.upsert(Tool::Rect, c);

        let mut editor = Editor::new(qs_doc::Document::new(80, 60, 1.0));
        editor.set_tool(Tool::Rect);
        let names: Vec<String> = presets_for(&editor, &lib)
            .into_iter()
            .filter(|q| q.favorite)
            .map(|q| q.name)
            .collect();
        assert_eq!(names, vec!["Alpha".to_string(), "Beta".to_string()]);

        let all = presets_for(&editor, &lib);
        // Every favourite precedes every non-favourite, and the defaults keep
        // their order among themselves.
        let first_plain = all.iter().position(|q| !q.favorite).unwrap();
        assert!(all[..first_plain].iter().all(|q| q.favorite));
        assert!(all[first_plain..].iter().all(|q| !q.favorite));
    }

    #[test]
    fn favouriting_needs_a_saved_preset() {
        let mut lib = Library::default();
        assert!(
            !lib.toggle_favorite(Tool::Rect, "Crimson"),
            "built-in presets are regenerated each launch, so they cannot hold a flag"
        );

        let mut mine = QuickStyle::new("Mine", 0x123456);
        mine.favorite = false;
        lib.upsert(Tool::Rect, mine);
        assert!(lib.toggle_favorite(Tool::Rect, "Mine"));
        assert!(lib.for_tool(Tool::Rect)[0].favorite);
        assert!(lib.toggle_favorite(Tool::Rect, "Mine"));
        assert!(!lib.for_tool(Tool::Rect)[0].favorite);
    }

    #[test]
    fn a_styles_file_without_the_favourite_field_still_loads() {
        let dir = std::env::temp_dir().join(format!("qs_styles_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("styles.json");

        let mut lib = Library::default();
        let mut preset = QuickStyle::new("Old preset", 0x0A0B0C);
        preset.favorite = true;
        lib.upsert(Tool::Pen, preset);
        lib.save_to(&path).unwrap();

        // Strip the key, exactly as a file written by the previous release.
        let raw = std::fs::read_to_string(&path).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        fn strip(v: &mut serde_json::Value) {
            match v {
                serde_json::Value::Object(map) => {
                    map.remove("favorite");
                    for (_, child) in map.iter_mut() {
                        strip(child);
                    }
                }
                serde_json::Value::Array(items) => {
                    for item in items {
                        strip(item);
                    }
                }
                _ => {}
            }
        }
        strip(&mut value);
        std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();

        let back = Library::load_from(&path);
        let loaded = back.for_tool(Tool::Pen);
        assert_eq!(loaded.len(), 1, "preset survived");
        assert!(!loaded[0].favorite, "absent flag defaults to off");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn filter_matches_preset_names_case_insensitively() {
        let presets = defaults_for(Tool::Rect);
        assert_eq!(filter_presets(presets.clone(), "").len(), presets.len());
        assert_eq!(filter_presets(presets.clone(), "   ").len(), presets.len());

        let hit = filter_presets(presets.clone(), "crim");
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].name, "Crimson");

        assert!(filter_presets(presets, "no-such-preset").is_empty());
    }

    #[test]
    fn beautify_looks_round_trip_and_apply_in_one_undo_step() {
        use qs_doc::{BackgroundEffect, BgVariant, BorderEffect, Document, ShadowEffect};
        use qs_edit::Editor;

        let dir = std::env::temp_dir().join(format!("qs_beautify_lib_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("styles.json");

        // capture a look from a doc, persist, reload
        let mut ed = Editor::new(Document::new(100, 60, 1.0));
        let mut fx = ed.doc().effects.clone();
        fx.background = Some(BackgroundEffect {
            variant: BgVariant::Color,
            color_a: 0x0F172A,
            aspect: 1.0,
            ..Default::default()
        });
        fx.border = Some(BorderEffect::default());
        fx.shadow = Some(ShadowEffect::default());
        fx.watermark = Some(qs_doc::WatermarkEffect {
            text: "@demo".into(),
            opacity: 0.4,
            ..Default::default()
        });
        assert!(ed.set_effects(fx));

        let mut lib = Library::default();
        let preset = beautify_capture(&ed, beautify_suggested_name(&lib));
        lib.upsert_beautify(preset);
        lib.save_to(&path).unwrap();
        let lib = Library::load_from(&path);
        let look = lib.beautify_named("Look 1").expect("saved look");

        // apply onto a bare doc: bg+border+shadow land in a single undo step
        let mut ed2 = Editor::new(Document::new(50, 50, 1.0));
        assert!(beautify_apply(&mut ed2, &look));
        let got = &ed2.doc().effects;
        assert_eq!(got.background.as_ref().unwrap().variant, BgVariant::Color);
        assert_eq!(got.background.as_ref().unwrap().aspect, 1.0);
        assert!(got.border.is_some() && got.shadow.is_some());
        // the watermark rides the preset too (#157: branding saved per look)
        assert_eq!(got.watermark.as_ref().unwrap().text, "@demo");
        assert_eq!(got.watermark.as_ref().unwrap().opacity, 0.4);
        assert!(ed2.undo(), "apply must be undoable");
        assert!(ed2.doc().effects.background.is_none(), "one undo reverts the whole look");
        assert!(!ed2.undo());

        // delete + a styles.json without the beautify key still loads
        let mut lib = lib;
        lib.remove_beautify("Look 1");
        assert!(lib.beautify_named("Look 1").is_none());
        std::fs::write(&path, "{\"custom\":[]}").unwrap();
        assert!(Library::load_from(&path).beautify.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
