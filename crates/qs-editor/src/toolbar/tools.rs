//! Tool palette: each functional group on its own track, the bound key
//! drawn as a bottom-right subscript. Narrow windows move the less common
//! shapes into a menu rather than squeezing every button.

use crate::{
    icons,
    theme::*,
};
use eframe::egui::{self, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use qs_edit::{Editor, Tool};

/// Tools by function, in palette order.
const TOOL_GROUPS: &[&[Tool]] = &[
    &[Tool::Select, Tool::SelectRegion, Tool::SmartMove],
    &[Tool::Pen, Tool::Highlighter, Tool::Eraser],
    &[
        Tool::Line,
        Tool::Arrow,
        Tool::Rect,
        Tool::Ellipse,
        Tool::Triangle,
        Tool::Diamond,
        Tool::Star,
        Tool::Hexagon,
        Tool::Fill,
    ],
    &[Tool::Text, Tool::Callout, Tool::Step, Tool::Stamp],
    &[Tool::Blur, Tool::Spotlight, Tool::Magnify, Tool::Cutout],
    &[Tool::Crop],
];

/// Shapes that stay on the bar when it is too narrow for all of them.
const PINNED_SHAPES: [Tool; 3] = [Tool::Arrow, Tool::Rect, Tool::Ellipse];
const SHAPES: usize = 2;

/// Button widths: preferred, and the point below which shapes overflow.
const TOOL_W_MAX: f32 = 32.0;
const TOOL_W_COMFORT: f32 = 28.0;
const TOOL_W_MIN: f32 = 22.0;
const TOOL_H: f32 = 32.0;
const TOOL_GAP: f32 = 2.0;
const TRACK_PAD: f32 = 2.0;
const GROUP_GAP: f32 = 6.0;
/// Kept free at the right for the active tool's name.
const TAG_ROOM: f32 = 76.0;

/// One button on the bar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PaletteSlot {
    Tool(Tool),
    /// opens the menu of shapes that did not fit
    More,
}

/// Horizontal placement, relative to the bar's left edge.
pub struct PaletteLayout {
    pub slots: Vec<(PaletteSlot, f32)>,
    /// left and right edge of each group's track
    pub tracks: Vec<(f32, f32)>,
    pub overflow: Vec<Tool>,
    pub tool_w: f32,
}

/// Where every button goes in a bar `width` wide. The active tool is always
/// on the bar, so its state is never hidden in the menu.
pub fn palette_layout(width: f32, active: Tool) -> PaletteLayout {
    let fit = |groups: &[Vec<PaletteSlot>]| {
        let n: usize = groups.iter().map(Vec::len).sum();
        let groups_n = groups.len() as f32;
        let fixed = 2.0 * CHROME_PAD_X
            + (n as f32 - groups_n) * TOOL_GAP
            + groups_n * 2.0 * TRACK_PAD
            + (groups_n - 1.0) * GROUP_GAP;
        (width - fixed) / n as f32
    };
    let mut groups: Vec<Vec<PaletteSlot>> = TOOL_GROUPS
        .iter()
        .map(|g| g.iter().copied().map(PaletteSlot::Tool).collect())
        .collect();
    let mut overflow = Vec::new();
    if fit(&groups) < TOOL_W_COMFORT {
        let (kept, hidden): (Vec<Tool>, Vec<Tool>) = TOOL_GROUPS[SHAPES]
            .iter()
            .partition(|t| PINNED_SHAPES.contains(t) || **t == active);
        groups[SHAPES] = kept.into_iter().map(PaletteSlot::Tool).collect();
        groups[SHAPES].push(PaletteSlot::More);
        overflow = hidden;
    }
    // buttons give up a little width for the name tag, never below comfort
    let beside_tag = fit(&groups) - TAG_ROOM / groups.iter().map(Vec::len).sum::<usize>() as f32;
    let tool_w = if beside_tag >= TOOL_W_COMFORT { beside_tag } else { fit(&groups) }
        .clamp(TOOL_W_MIN, TOOL_W_MAX);

    let mut slots = Vec::new();
    let mut tracks = Vec::new();
    let mut x = CHROME_PAD_X;
    for group in groups {
        let left = x;
        x += TRACK_PAD;
        for slot in group {
            slots.push((slot, x + tool_w * 0.5));
            x += tool_w + TOOL_GAP;
        }
        x += TRACK_PAD - TOOL_GAP;
        tracks.push((left, x));
        x += GROUP_GAP;
    }
    PaletteLayout { slots, tracks, overflow, tool_w }
}

/// Second chrome row: the grouped tool palette, with the active tool's name
/// at the right edge when there is room. Returns true when a tool was picked.
pub fn render_tool_palette(ui: &mut Ui, editor: &mut Editor) -> bool {
    let avail = ui.available_rect_before_wrap();
    let bar_rect = Rect::from_min_size(avail.min, Vec2::new(avail.width(), PALETTE_HEIGHT));
    ui.allocate_rect(bar_rect, Sense::hover());
    paint_chrome_bar(
        ui.painter(),
        bar_rect,
        bg_toolbar_top(),
        bg_toolbar_bot(),
        false,
    );

    let cur_tool = editor.tool();
    let cy = bar_rect.center().y;
    let layout = palette_layout(bar_rect.width(), cur_tool);
    let tool_w = layout.tool_w;
    let icon_size = if tool_w < 24.0 { 13.0 } else { 17.0 };

    for &(l, r) in &layout.tracks {
        ui.painter().rect(
            Rect::from_min_max(
                Pos2::new(bar_rect.left() + l, cy - TOOL_H * 0.5 - TRACK_PAD),
                Pos2::new(bar_rect.left() + r, cy + TOOL_H * 0.5 + TRACK_PAD),
            ),
            9.0,
            bg_card(),
            Stroke::new(1.0, border_subtle()),
            egui::StrokeKind::Inside,
        );
    }

    let mut clicked = None;
    for &(slot, x) in &layout.slots {
        let r = Rect::from_center_size(
            Pos2::new(bar_rect.left() + x, cy),
            Vec2::new(tool_w, TOOL_H),
        );
        match slot {
            PaletteSlot::Tool(t) => {
                let active = cur_tool == t;
                let tip = t.tooltip();
                let resp = ui
                    .interact(r, ui.auto_id_with(("pal_tool", t)), Sense::click())
                    .on_hover_text(tip.clone());
                crate::components::a11y_toggled(
                    ui,
                    &resp,
                    egui::Role::RadioButton,
                    active,
                    tip,
                );
                paint_tool_segment(ui.painter(), r, active, hot_t(&resp));
                if resp.has_focus() {
                    paint_focus(ui.painter(), r);
                }
                let icon_col = if active {
                    Color32::WHITE
                } else if resp.hovered() {
                    text_primary()
                } else {
                    text_secondary()
                };
                icons::draw_tool_icon_sz(ui.painter(), r.center(), t, icon_col, icon_size);
                // Shortcut subscript — same source as the key dispatch chain.
                ui.painter().text(
                    Pos2::new(r.right() - 2.0, r.bottom() - 1.0),
                    egui::Align2::RIGHT_BOTTOM,
                    t.key().to_ascii_uppercase().to_string(),
                    FontId::monospace(8.5),
                    if active { Color32::WHITE } else { text_tertiary() },
                );
                if resp.clicked() {
                    clicked = Some(t);
                }
            }
            PaletteSlot::More => {
                let resp = ui
                    .interact(r, ui.auto_id_with("pal_more"), Sense::click())
                    .on_hover_text("More shape tools");
                crate::components::a11y_button(ui, &resp, "More shape tools");
                paint_tool_segment(ui.painter(), r, false, hot_t(&resp));
                if resp.has_focus() {
                    paint_focus(ui.painter(), r);
                }
                for dx in [-5.0, 0.0, 5.0] {
                    ui.painter().circle_filled(
                        r.center() + Vec2::new(dx, 0.0),
                        1.6,
                        text_secondary(),
                    );
                }
                egui::Popup::menu(&resp).show(|ui| {
                    for &t in &layout.overflow {
                        if ui.button(t.tooltip()).clicked() {
                            clicked = Some(t);
                        }
                    }
                });
            }
        }
    }
    let tools_end = bar_rect.left() + layout.tracks.last().map_or(0.0, |t| t.1);

    // Active-tool name tag at the row's right edge, skipped when it would
    // collide with the buttons on narrow windows.
    let tag = cur_tool.label();
    let galley = ui.painter().layout_no_wrap(
        tag.to_owned(),
        FontId::proportional(qs_theme::font::SMALL as f32),
        text_secondary(),
    );
    let tag_right = bar_rect.right() - CHROME_PAD_X;
    if tag_right - galley.size().x > tools_end + 8.0 {
        ui.painter().galley(
            Pos2::new(tag_right - galley.size().x, cy - galley.size().y * 0.5),
            galley,
            text_secondary(),
        );
    }

    if let Some(t) = clicked {
        editor.set_tool(t);
        return true;
    }
    false
}

/// The active tool is a solid accent fill; hover is a soft wash.
fn paint_tool_segment(painter: &egui::Painter, rect: Rect, active: bool, hot: f32) {
    if active {
        painter.rect_filled(rect, 7.0, accent_deep());
    } else if hot > 0.0 {
        let hov = bg_btn_secondary_hover_top();
        painter.rect_filled(
            rect,
            7.0,
            Color32::from_rgba_unmultiplied(
                hov.r(),
                hov.g(),
                hov.b(),
                (hov.a() as f32 * hot) as u8,
            ),
        );
    }
}

/// Keyboard focus ring: the painted buttons get none from egui.
fn paint_focus(painter: &egui::Painter, rect: Rect) {
    painter.rect_stroke(
        rect.expand(1.0),
        8.0,
        Stroke::new(1.5, accent_hi()),
        egui::StrokeKind::Outside,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tool_stays_reachable_at_every_width() {
        let all: Vec<Tool> = TOOL_GROUPS.concat();
        for width in [640.0, 700.0, 785.0, 900.0, 1180.0, 1600.0] {
            for &active in &all {
                let l = palette_layout(width, active);
                let mut shown: Vec<Tool> = l
                    .slots
                    .iter()
                    .filter_map(|(s, _)| match s {
                        PaletteSlot::Tool(t) => Some(*t),
                        PaletteSlot::More => None,
                    })
                    .collect();
                assert!(shown.contains(&active), "{active:?} hidden at {width}");
                let has_more = l.slots.iter().any(|(s, _)| *s == PaletteSlot::More);
                assert_eq!(has_more, !l.overflow.is_empty());
                shown.extend(&l.overflow);
                assert_eq!(shown.len(), all.len(), "lost or doubled a tool at {width}");
                assert!(all.iter().all(|t| shown.contains(t)));
                assert!(l.tool_w >= 24.0, "{} px buttons at {width}", l.tool_w);
                assert!(l.tracks.last().unwrap().1 <= width - CHROME_PAD_X + 0.5);
            }
        }
        assert!(palette_layout(1180.0, Tool::Select).overflow.is_empty());
    }
}
