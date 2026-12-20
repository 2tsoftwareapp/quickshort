//! Right-hand "Image" panel: whole-image operations (rotate / flip).

use crate::{
    components::{self, TransformIcon},
    theme,
};
use eframe::egui::{self, RichText};
use qs_edit::Editor;
use qs_theme::space;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrientCmd {
    RotateCw,
    RotateCcw,
    FlipH,
    FlipV,
}

/// One undo step per command.
pub fn apply_orient(editor: &mut Editor, cmd: OrientCmd) {
    match cmd {
        OrientCmd::RotateCw => editor.rotate_cw(),
        OrientCmd::RotateCcw => editor.rotate_ccw(),
        OrientCmd::FlipH => editor.flip_h(),
        OrientCmd::FlipV => editor.flip_v(),
    }
}

fn section(ui: &mut egui::Ui, title: &str) {
    components::section_header(ui, title);
}

/// Draw the panel contents; returns true when the document changed.
pub fn render(
    ui: &mut egui::Ui,
    editor: &mut Editor,
    prefs: &mut crate::prefs::AppPrefs,
    lib: &mut crate::styles::Library,
) -> bool {
    let mut changed = false;
    // Paint bucket tolerance only makes sense while that tool (or one of its
    // fills) is in play, and it is a style knob, not a document change.
    let fill_active = editor.tool() == qs_edit::Tool::Fill
        || matches!(
            editor.selected_object().map(|o| &o.kind),
            Some(qs_doc::ObjectKind::Fill { .. })
        );
    if fill_active {
        components::card(ui, |ui| {
            section(ui, "Paint bucket");
            // A full-width slider overflows this 236 px panel and pushed the
            // whole inspector out of the window, so the knob is a compact row.
            let mut tolerance = editor.style.fill_tolerance as i32;
            ui.horizontal(|ui| {
                ui.label("Tolerance");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let resp = ui
                        .add(egui::DragValue::new(&mut tolerance).range(0..=255))
                        .on_hover_text(
                            "How far a colour may differ from the pixel you clicked and still fill",
                        );
                    if resp.changed() {
                        editor.style.fill_tolerance = tolerance.clamp(0, 255) as u8;
                    }
                });
            });
        });
        ui.add_space(space::XS as f32 - 2.0);
    }
    if !editor.selection().is_empty() {
        components::card(ui, |ui| {
            changed |= object_ui(ui, editor);
        });
        ui.add_space(space::XS as f32 - 2.0);
    }
    if matches!(
        editor.selected_object().map(|o| &o.kind),
        Some(qs_doc::ObjectKind::Text { .. } | qs_doc::ObjectKind::Callout { .. })
    ) {
        components::card(ui, |ui| {
            changed |= text_ui(ui, editor);
        });
        ui.add_space(space::XS as f32 - 2.0);
    }
    if let Some(qs_doc::ObjectKind::Step { center, radius, rgb, .. }) =
        editor.selected_object().map(|o| o.kind.clone())
    {
        components::card(ui, |ui| {
            section(ui, "Step badge");
            if components::button(
                ui,
                "Add step caption",
                components::ButtonVariant::Tonal,
                "Place an editable pill label right beside this step badge",
            )
            .clicked()
            {
                let pos = qs_doc::PointF::new(center.x + radius + 10.0, center.y - 10.0);
                let mut st = editor.style.text;
                st.px = 14.0;
                st.bold = true;
                st.rgb = qs_edit::contrast(rgb);
                editor.add_step_caption(
                    pos,
                    "Step note",
                    st,
                    qs_doc::Fill::Solid { rgb, alpha: 0.94 },
                );
                changed = true;
            }
        });
        ui.add_space(space::XS as f32 - 2.0);
    }
    components::card(ui, |ui| {
        changed |= beautify_ui(ui, editor, lib);
    });
    ui.add_space(space::XS as f32 - 2.0);
    components::card(ui, |ui| {
        section(ui, "Transform");
        let cmds = [
            OrientCmd::RotateCcw,
            OrientCmd::RotateCw,
            OrientCmd::FlipH,
            OrientCmd::FlipV,
        ];
        if let Some(idx) = components::segmented_icon_bar(
            ui,
            &[
                (TransformIcon::RotateCcw, "Rotate 90° counter-clockwise (Ctrl+Shift+R)"),
                (TransformIcon::RotateCw, "Rotate 90° clockwise (Ctrl+R)"),
                (TransformIcon::FlipH, "Flip horizontal"),
                (TransformIcon::FlipV, "Flip vertical"),
            ],
        ) {
            apply_orient(editor, cmds[idx]);
            changed = true;
        }
    });
    ui.add_space(space::XS as f32 - 2.0);
    components::card(ui, |ui| {
        changed |= effects_ui(ui, editor, prefs);
    });
    changed
}

/// gradient-stop presets baked into the export backdrop — locked to the
/// mockup's `.grads` row (135° top-left → bottom-right stops).
const BG_PRESETS: &[(&str, u32, u32)] = &[
    ("Sky", 0x38BDF8, 0x2563EB),    // allow-hex: document data
    ("Sunset", 0xFB923C, 0xF43F5E), // allow-hex: document data
    ("Violet", 0xA855F7, 0x6366F1), // allow-hex: document data
    ("Mint", 0x34D399, 0x0D9488),   // allow-hex: document data
    ("Graphite", 0x3F3F46, 0x18181B), // allow-hex: document data
    ("Amber", 0xFBBF24, 0xF97316),  // allow-hex: document data
];

/// Solid fills for the `color` backdrop variant (#129).
const SOLID_PRESETS: &[(&str, u32)] = &[
    ("White", 0xF8FAFC),     // allow-hex: document data
    ("Paper", 0xF1F5F9),     // allow-hex: document data
    ("Ink", 0x0F172A),       // allow-hex: document data
    ("Charcoal", 0x27272A),  // allow-hex: document data
    ("Blush", 0xFEE2E2),     // allow-hex: document data
    ("Sage", 0xDCFCE7),      // allow-hex: document data
];

/// The backdrop styles Beautify offers — maps to `BgVariant`.
const BG_VARIANTS: &[(&str, qs_doc::BgVariant)] = &[
    ("Gradient", qs_doc::BgVariant::Gradient),
    ("Color", qs_doc::BgVariant::Color),
    ("Wallpaper", qs_doc::BgVariant::Wallpaper),
    ("Blur", qs_doc::BgVariant::Blur),
    ("Image", qs_doc::BgVariant::Image),
];

/// Frame presets — `0.0` is Auto (padding-driven); the canvas grows to
/// the ratio without cropping the content (#129).
const ASPECT_PRESETS: &[(&str, f32)] = &[
    ("Auto", 0.0),
    ("16:9", 16.0 / 9.0),
    ("1:1", 1.0),
    ("4:3", 4.0 / 3.0),
    ("9:16", 9.0 / 16.0),
    ("3:4", 3.0 / 4.0),
    ("4:5", 4.0 / 5.0),
];

/// `.sw` chip outline — inner white hairline at rest; selected gets the
/// `--fg-dim` ring offset by a 2px surface gap (mockup `.sw.on`).
fn chip_ring(painter: &egui::Painter, r: egui::Rect, sel: bool) {
    painter.rect_stroke(
        r.shrink(0.5),
        egui::CornerRadius::same(6),
        egui::Stroke::new(1.0, egui::Color32::from_white_alpha(40)),
        egui::StrokeKind::Inside,
    );
    if sel {
        painter.rect_stroke(
            r.expand(2.0),
            egui::CornerRadius::same(8),
            egui::Stroke::new(1.5, theme::text_secondary()),
            egui::StrokeKind::Inside,
        );
    }
}

/// 1-click Beautify card: gradient backdrop presets + auto rounded corners &
/// soft drop shadow + padding slider.
fn beautify_ui(ui: &mut egui::Ui, editor: &mut Editor, lib: &mut crate::styles::Library) -> bool {
    section(ui, "Beautify");
    let mut effects = editor.doc().effects.clone();
    let active_bg = effects
        .background
        .as_ref()
        .map(|b| (b.color_a, b.color_b, b.variant));

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::new(6.0, 6.0);
        // "None" chip: mockup paints the graphite gradient + a grey slash.
        let off_sel = active_bg.is_none();
        let (off_r, off_resp) =
            ui.allocate_exact_size(egui::Vec2::splat(22.0), egui::Sense::click());
        crate::components::a11y_toggled(
            ui,
            &off_resp,
            egui::Role::RadioButton,
            off_sel,
            "No background",
        );
        theme::paint_grad_chip(
            ui.painter(),
            off_r,
            6.0,
            theme::bg_card(),
            theme::bg_btn_secondary_hover_top(),
            theme::bg_btn_secondary_bot(),
        );
        ui.painter().line_segment(
            [
                off_r.left_top() + egui::Vec2::new(4.0, 4.0),
                off_r.right_bottom() + egui::Vec2::new(-4.0, -4.0),
            ],
            egui::Stroke::new(1.4, theme::text_tertiary()),
        );
        chip_ring(ui.painter(), off_r, off_sel);
        if off_resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if off_resp.on_hover_text("No background").clicked() {
            effects.background = None;
        }

        for &(name, ca, cb) in BG_PRESETS {
            let sel = matches!(active_bg, Some((a, b2, qs_doc::BgVariant::Gradient | qs_doc::BgVariant::Wallpaper)) if a == ca && b2 == cb);
            let (r, resp) =
                ui.allocate_exact_size(egui::Vec2::splat(22.0), egui::Sense::click());
            crate::components::a11y_toggled(
                ui,
                &resp,
                egui::Role::RadioButton,
                sel,
                format!("{name} gradient"),
            );
            let c1 = egui::Color32::from_rgb((ca >> 16) as u8, (ca >> 8) as u8, ca as u8);
            let c2 = egui::Color32::from_rgb((cb >> 16) as u8, (cb >> 8) as u8, cb as u8);
            theme::paint_grad_chip(ui.painter(), r, 6.0, theme::bg_card(), c1, c2);
            chip_ring(ui.painter(), r, sel);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.on_hover_text(format!("{name} gradient")).clicked() {
                let (pad, variant) = effects.background.as_ref().map_or((48.0, qs_doc::BgVariant::Gradient), |b| {
                    // a wallpaper stays wallpaper when the color pair changes
                    if matches!(b.variant, qs_doc::BgVariant::Color | qs_doc::BgVariant::Blur) {
                        (b.padding, qs_doc::BgVariant::Gradient)
                    } else {
                        (b.padding, b.variant)
                    }
                });
                effects.background = Some(qs_doc::BackgroundEffect {
                    padding: pad,
                    color_a: ca,
                    color_b: cb,
                    variant,
                    ..Default::default()
                });
                // Auto-apply clean rounded corners & soft shadow if not set yet.
                if effects.border.is_none() {
                    effects.border = Some(qs_doc::BorderEffect {
                        width: 0.0,
                        color: 0,
                        radius: 12.0,
                        inset: true,
                    });
                }
                if effects.shadow.is_none() {
                    effects.shadow = Some(qs_doc::ShadowEffect {
                        blur_radius: 18.0,
                        offset: qs_doc::PointF::new(0.0, 10.0),
                        opacity: 0.35,
                        color: 0xFF00_0000,
                    });
                }
            }
        }
    });

    if let Some(bg) = &mut effects.background {
        ui.add_space(space::XS as f32);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::new(6.0, 6.0);
            for &(name, variant) in BG_VARIANTS {
                let sel = bg.variant == variant;
                let label = egui::RichText::new(name).color(if sel {
                    theme::text_primary()
                } else {
                    theme::text_tertiary()
                });
                let resp = ui.add(
                    egui::Button::new(label)
                        .fill(if sel {
                            theme::bg_btn_secondary_hover_top()
                        } else {
                            theme::bg_card()
                        })
                        .corner_radius(10.0),
                );
                if resp.on_hover_text(match variant {
                    qs_doc::BgVariant::Gradient => "Two-color diagonal gradient",
                    qs_doc::BgVariant::Color => "Flat color fill",
                    qs_doc::BgVariant::Wallpaper => "Soft color blobs over a base color",
                    qs_doc::BgVariant::Blur => "The screenshot, scaled up and blurred",
                    qs_doc::BgVariant::Image => "An image file as the backdrop",
                }).clicked() {
                    bg.variant = variant;
                }
            }
        });

        // solid swatches only matter to the flat-color variant
        if bg.variant == qs_doc::BgVariant::Color {
            ui.add_space(space::XS as f32);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::new(6.0, 6.0);
                for &(name, c) in SOLID_PRESETS {
                    let sel = bg.color_a == c;
                    let (r, resp) =
                        ui.allocate_exact_size(egui::Vec2::splat(22.0), egui::Sense::click());
                    crate::components::a11y_toggled(
                        ui,
                        &resp,
                        egui::Role::RadioButton,
                        sel,
                        format!("{name} background"),
                    );
                    let cc = egui::Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
                    theme::paint_grad_chip(ui.painter(), r, 6.0, theme::bg_card(), cc, cc);
                    chip_ring(ui.painter(), r, sel);
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.on_hover_text(name).clicked() {
                        bg.color_a = c;
                    }
                }
            });
        }

        // image variant: pick a file + optional blur
        if bg.variant == qs_doc::BgVariant::Image {
            ui.add_space(space::XS as f32);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::new(6.0, 6.0);
                let label = bg
                    .image
                    .as_deref()
                    .and_then(|p| std::path::Path::new(p).file_name())
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Choose image…".into());
                if ui.button(label).clicked() {
                    if let Some(p) = rfd::FileDialog::new()
                        .add_filter("Image", &["png", "jpg", "jpeg", "webp", "bmp"])
                        .pick_file()
                    {
                        bg.image = Some(p.display().to_string());
                    }
                }
                if bg.image.is_some() && ui.small_button("×").on_hover_text("Clear image").clicked()
                {
                    bg.image = None;
                }
            });
            components::slider_row(ui, "Blur", &mut bg.image_blur, 0.0..=120.0, " px", 0);
        }

        // frame presets — widen the canvas, never crop
        ui.add_space(space::XS as f32);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::new(6.0, 6.0);
            ui.label(egui::RichText::new("Frame").color(theme::text_tertiary()));
            for &(name, ratio) in ASPECT_PRESETS {
                let sel = (bg.aspect - ratio).abs() < 0.001;
                let label = egui::RichText::new(name).color(if sel {
                    theme::text_primary()
                } else {
                    theme::text_tertiary()
                });
                let resp = ui.add(
                    egui::Button::new(label)
                        .fill(if sel {
                            theme::bg_btn_secondary_hover_top()
                        } else {
                            theme::bg_card()
                        })
                        .corner_radius(10.0),
                );
                if resp
                    .on_hover_text("Grow the backdrop to this aspect — the image is never cropped")
                    .clicked()
                {
                    bg.aspect = ratio;
                }
            }
        });
    }

    if let Some(bg) = &mut effects.background {
        ui.add_space(space::XS as f32);
        components::slider_row(ui, "Padding", &mut bg.padding, 16.0..=160.0, " px", 0);
    }

    // saved looks (#129): apply swaps bg+border+shadow in one undo step
    ui.add_space(space::XS as f32);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::Vec2::new(6.0, 6.0);
        ui.label(egui::RichText::new("Look").color(theme::text_tertiary()));
        let sel_id = ui.scope_id().with("beautify_look");
        let mut sel = ui
            .ctx()
            .data_mut(|d| d.get_temp::<String>(sel_id))
            .unwrap_or_default();
        let presets = lib.beautify_list();
        egui::ComboBox::from_id_salt(sel_id.with("combo"))
            .selected_text(if sel.is_empty() {
                if presets.is_empty() { "None saved" } else { "Choose…" }
            } else {
                sel.as_str()
            })
            .show_ui(ui, |ui| {
                for p in &presets {
                    if ui.selectable_label(sel == p.name, &p.name).clicked() {
                        sel = p.name.clone();
                    }
                }
            });
        if !sel.is_empty() {
            if ui
                .small_button("Apply")
                .on_hover_text("Apply this look — one undo step")
                .clicked()
            {
                if let Some(p) = lib.beautify_named(&sel) {
                    editor.finish_effects();
                    if crate::styles::beautify_apply(editor, &p) {
                        effects = editor.doc().effects.clone();
                    }
                }
            }
            if ui
                .small_button("×")
                .on_hover_text("Delete this look")
                .clicked()
            {
                lib.remove_beautify(&sel);
                let _ = lib.save();
                sel.clear();
            }
        }
        if ui
            .small_button("Save look")
            .on_hover_text("Save background + border + shadow as a look")
            .clicked()
        {
            let p = crate::styles::beautify_capture(
                editor,
                crate::styles::beautify_suggested_name(lib),
            );
            sel = p.name.clone();
            lib.upsert_beautify(p);
            let _ = lib.save();
        }
        ui.ctx().data_mut(|d| d.insert_temp(sel_id, sel));
    });

    let changed = editor.preview_effects(effects);
    if !ui.input(|i| i.pointer.any_down()) && !ui.ctx().egui_wants_keyboard_input() {
        editor.finish_effects();
    }
    changed
}

/// Selection-level object controls: grouping and opacity.
fn object_ui(ui: &mut egui::Ui, editor: &mut Editor) -> bool {
    if editor.selection().is_empty() {
        return false;
    }
    section(ui, "Object");
    let mut changed = false;

    let count = editor.selection().len();
    ui.label(
        RichText::new(if count == 1 {
            "1 object selected".to_owned()
        } else {
            format!("{count} objects selected")
        })
        .color(theme::text_tertiary()),
    );
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(count >= 2, egui::Button::new("Group"))
            .on_hover_text(components::platform_shortcut("Ctrl+G"))
            .clicked()
        {
            editor.group_selected();
        }
        if ui
            .add_enabled(editor.selection_grouped(), egui::Button::new("Ungroup"))
            .on_hover_text(components::platform_shortcut("Ctrl+Shift+G"))
            .clicked()
        {
            editor.ungroup_selected();
        }
    });

    let mut pct = (editor.selected_opacity() * 100.0).round();
    if components::slider_row(ui, "Opacity", &mut pct, 0.0..=100.0, "%", 0)
        && editor.preview_opacity(pct / 100.0)
    {
        changed = true;
    }
    if !ui.input(|i| i.pointer.any_down()) {
        editor.finish_opacity();
    }
    changed
}

/// Typography for the selected text / callout: outline width and colour.
fn text_ui(ui: &mut egui::Ui, editor: &mut Editor) -> bool {
    let style = match editor.selected_object().map(|o| &o.kind) {
        Some(qs_doc::ObjectKind::Text { style, .. })
        | Some(qs_doc::ObjectKind::Callout { style, .. }) => *style,
        _ => return false,
    };
    section(ui, "Text");
    let mut changed = false;
    let mut current = style;
    let mut on = current.outline.is_some();
    if components::switch_row(ui, &mut on, "Outline") {
        current.outline = on.then(|| qs_doc::TextOutline {
            width: (style.px * 0.14).clamp(1.0, 6.0),
            rgb: qs_edit::contrast(style.rgb),
        });
        editor.set_text_outline(current.outline);
        changed = true;
    }
    if let Some(mut outline) = current.outline {
        let mut dirty = false;
        let mut rgb = outline.rgb;
        components::effect_group(ui, |ui| {
            if components::slider_row(ui, "Width", &mut outline.width, 0.5..=12.0, " px", 1) {
                dirty = true;
            }
            let mut swatch = egui::Color32::from_rgb(
                (rgb >> 16) as u8,
                (rgb >> 8) as u8,
                rgb as u8,
            );
            if components::prop_row(ui, "Colour", true, |ui| {
                ui.color_edit_button_srgba(&mut swatch).changed()
            }) {
                let [r, g, b, _] = swatch.to_srgba_unmultiplied();
                rgb = ((r as u32) << 16) | ((g as u32) << 8) | b as u32;
                dirty = true;
            }
        });
        if dirty {
            current.outline = Some(qs_doc::TextOutline {
                width: outline.width,
                rgb,
            });
            changed |= editor.preview_text_style(current);
        }
        if !ui.input(|i| i.pointer.any_down()) {
            editor.finish_text_style();
        }
    }
    changed
}

fn color(ui: &mut egui::Ui, label: &str, value: &mut u32) {
    let mut c = egui::Color32::from_rgba_unmultiplied(
        (*value >> 16) as u8,
        (*value >> 8) as u8,
        *value as u8,
        (*value >> 24) as u8,
    );
    components::prop_row(ui, label, true, |ui| {
        if ui.color_edit_button_srgba(&mut c).changed() {
            let [r, g, b, a] = c.to_srgba_unmultiplied();
            *value = ((a as u32) << 24) | ((r as u32) << 16) | ((g as u32) << 8) | b as u32;
        }
    });
}

/// `color()` edits an ARGB value; document effects store plain RGB. The alpha
/// byte is padded on the way in (so the picker opens opaque) and dropped on the
/// way out.
fn rgb_color(ui: &mut egui::Ui, label: &str, value: &mut u32) {
    let mut argb = *value | ((u8::MAX as u32) << 24);
    color(ui, label, &mut argb);
    *value = argb & 0x00FF_FFFF; // allow-hex: bit mask, not a colour
}

fn toggle<T: Default>(ui: &mut egui::Ui, label: &str, effect: &mut Option<T>) {
    let mut on = effect.is_some();
    if components::switch_row(ui, &mut on, label) {
        *effect = on.then(T::default);
    }
}

fn anchor_label(a: qs_doc::Anchor) -> &'static str {
    use qs_doc::Anchor::*;
    match a {
        TopLeft => "Top Left",
        Top => "Top",
        TopRight => "Top Right",
        Left => "Left",
        Center => "Center",
        Right => "Right",
        BottomLeft => "Bottom Left",
        Bottom => "Bottom",
        BottomRight => "Bottom Right",
    }
}

fn effects_ui(ui: &mut egui::Ui, editor: &mut Editor, prefs: &mut crate::prefs::AppPrefs) -> bool {
    section(ui, "Effects");
    let mut effects = editor.doc().effects.clone();
    toggle(ui, "Border", &mut effects.border);
    if let Some(b) = &mut effects.border {
        components::effect_group(ui, |ui| {
            components::slider_row(ui, "Width", &mut b.width, 0.0..=256.0, " px", 0);
            components::slider_row(ui, "Radius", &mut b.radius, 0.0..=1024.0, " px", 0);
            components::switch_row(ui, &mut b.inset, "Inside image");
            color(ui, "Color", &mut b.color);
        });
    }
    toggle(ui, "Drop shadow", &mut effects.shadow);
    if let Some(s) = &mut effects.shadow {
        components::effect_group(ui, |ui| {
            components::slider_row(ui, "Blur", &mut s.blur_radius, 0.0..=128.0, " px", 0);
            components::slider_row(ui, "Offset X", &mut s.offset.x, -256.0..=256.0, " px", 0);
            components::slider_row(ui, "Offset Y", &mut s.offset.y, -256.0..=256.0, " px", 0);
        });
    }
    let mut filter = effects.color_filter.unwrap_or(qs_doc::ColorFilter::None);
    components::prop_row(ui, "Filter", filter != qs_doc::ColorFilter::None, |ui| {
        egui::ComboBox::from_id_salt("effect_color_filter")
            .width(66.0)
            .selected_text(format!("{filter:?}"))
            .show_ui(ui, |ui| {
                use qs_doc::ColorFilter::*;
                for f in [None, Grayscale, Sepia, Invert] {
                    ui.selectable_value(&mut filter, f, format!("{f:?}"));
                }
            });
    });
    effects.color_filter = (filter != qs_doc::ColorFilter::None).then_some(filter);

    let has_more_active = effects.color_adjust.is_some()
        || effects.colorize.is_some()
        || effects.page_curl.is_some()
        || effects.reflection.is_some()
        || effects.watermark.is_some()
        || effects.edge.is_some();
    egui::CollapsingHeader::new(
        RichText::new("More effects")
            .size(qs_theme::font::SMALL as f32)
            .color(theme::text_secondary()),
    )
    .id_salt("inspector_more_effects")
    .default_open(has_more_active)
    .show(ui, |ui| {
        if let Some(s) = &mut effects.shadow {
            let mut opacity = (s.opacity * 100.0).round();
            if components::slider_row(ui, "Shadow opacity", &mut opacity, 0.0..=100.0, "%", 0) {
                s.opacity = (opacity / 100.0).clamp(0.0, 1.0);
            }
            color(ui, "Shadow color", &mut s.color);
        }
        toggle(ui, "Color adjustments", &mut effects.color_adjust);
        if let Some(c) = &mut effects.color_adjust {
            components::effect_group(ui, |ui| {
                let mut br = (c.brightness * 100.0).round();
                if components::slider_row(ui, "Brightness", &mut br, -100.0..=100.0, "%", 0) {
                    c.brightness = (br / 100.0).clamp(-1.0, 1.0);
                }
                let mut ct = (c.contrast * 100.0).round();
                if components::slider_row(ui, "Contrast", &mut ct, -100.0..=100.0, "%", 0) {
                    c.contrast = (ct / 100.0).clamp(-1.0, 1.0);
                }
                let mut sat = (c.saturation * 100.0).round();
                if components::slider_row(ui, "Saturation", &mut sat, 0.0..=200.0, "%", 0) {
                    c.saturation = (sat / 100.0).clamp(0.0, 2.0);
                }
            });
        }
        toggle(ui, "Colorize", &mut effects.colorize);
        if let Some(cz) = &mut effects.colorize {
            components::effect_group(ui, |ui| {
                rgb_color(ui, "Replace", &mut cz.target);
                rgb_color(ui, "With", &mut cz.replacement);
                let mut tol = cz.tolerance as f32;
                if components::slider_row(ui, "Tolerance", &mut tol, 0.0..=128.0, "", 0) {
                    cz.tolerance = tol.round().clamp(0.0, 128.0) as u8;
                }
                let mut st_pct = (cz.strength * 100.0).round();
                if components::slider_row(ui, "Strength", &mut st_pct, 0.0..=100.0, "%", 0) {
                    cz.strength = (st_pct / 100.0).clamp(0.0, 1.0);
                }
            });
        }
        toggle(ui, "Page curl", &mut effects.page_curl);
        if let Some(pc) = &mut effects.page_curl {
            components::effect_group(ui, |ui| {
                components::prop_row(ui, "Corner", true, |ui| {
                    egui::ComboBox::from_id_salt("effect_page_curl_corner")
                        .width(108.0)
                        .selected_text(anchor_label(pc.corner))
                        .show_ui(ui, |ui| {
                            use qs_doc::Anchor::*;
                            for a in [TopLeft, TopRight, BottomLeft, BottomRight] {
                                ui.selectable_value(&mut pc.corner, a, anchor_label(a));
                            }
                        });
                });
                components::slider_row(ui, "Size", &mut pc.size, 8.0..=160.0, " px", 0);
                let mut sh_pct = (pc.shadow * 100.0).round();
                if components::slider_row(ui, "Shadow", &mut sh_pct, 0.0..=100.0, "%", 0) {
                    pc.shadow = (sh_pct / 100.0).clamp(0.0, 1.0);
                }
            });
        }
        toggle(ui, "Reflection", &mut effects.reflection);
        if let Some(rf) = &mut effects.reflection {
            components::effect_group(ui, |ui| {
                components::slider_row(ui, "Height", &mut rf.height, 8.0..=256.0, " px", 0);
                let mut op_pct = (rf.opacity * 100.0).round();
                if components::slider_row(ui, "Opacity", &mut op_pct, 0.0..=100.0, "%", 0) {
                    rf.opacity = (op_pct / 100.0).clamp(0.0, 1.0);
                }
                components::slider_row(ui, "Gap", &mut rf.gap, 0.0..=32.0, " px", 0);
            });
        }
        let mut wm_on = effects.watermark.is_some();
        if components::switch_row(ui, &mut wm_on, "Watermark") {
            if wm_on {
                // restore the full last-used config — the switch loses nothing
                effects.watermark = Some(prefs.saved_watermark());
            } else if let Some(w) = effects.watermark.take() {
                if let Err(error) = crate::prefs::AppPrefs::save_watermark_cfg(&w) {
                    log::warn!("could not save watermark settings: {error}");
                } else {
                    prefs.watermark_cfg = serde_json::to_string(&w).unwrap_or_default();
                    prefs.watermark_text.clone_from(&w.text);
                }
            }
        }
        if let Some(w) = &mut effects.watermark {
            components::effect_group(ui, |ui| {
                let txt_resp = ui.add(
                    egui::TextEdit::singleline(&mut w.text)
                        .hint_text("Watermark text…")
                        .desired_width(f32::INFINITY),
                );
                let watermark_edit = txt_resp.id.with("watermark_changed");
                if txt_resp.changed() {
                    ui.data_mut(|data| data.insert_temp(watermark_edit, true));
                }
                if txt_resp.lost_focus() {
                    let edited = ui.data_mut(|data| data.remove_temp::<bool>(watermark_edit));
                    if edited == Some(true) && w.text != prefs.watermark_text {
                        match crate::prefs::AppPrefs::save_watermark(&w.text) {
                            Ok(()) => prefs.watermark_text.clone_from(&w.text),
                            Err(error) => log::warn!("could not save default watermark: {error}"),
                        }
                    }
                }
                components::prop_row(ui, "Logo", true, |ui| {
                    if w.image.is_empty() {
                        ui.weak("none");
                    } else {
                        let name = std::path::Path::new(&w.image)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(&w.image);
                        ui.label(egui::RichText::new(name).small());
                        if ui.small_button("×").on_hover_text("Remove logo").clicked() {
                            w.image.clear();
                        }
                    }
                    if ui.small_button("Choose…").on_hover_text("PNG or JPEG logo").clicked() {
                        if let Some(p) = rfd::FileDialog::new()
                            .add_filter("Image", &["png", "jpg", "jpeg", "webp"])
                            .pick_file()
                        {
                            w.image = p.display().to_string();
                        }
                    }
                });
                components::prop_row(ui, "Position", true, |ui| {
                    egui::ComboBox::from_id_salt("effect_watermark_pos")
                        .width(108.0)
                        .selected_text(anchor_label(w.anchor))
                        .show_ui(ui, |ui| {
                            use qs_doc::Anchor::*;
                            for a in [
                                TopLeft, Top, TopRight, Left, Center, Right, BottomLeft, Bottom,
                                BottomRight,
                            ] {
                                ui.selectable_value(&mut w.anchor, a, anchor_label(a));
                            }
                        });
                });
                components::slider_row(ui, "Size", &mut w.font_scale, 0.25..=6.0, "×", 2);
                let mut op_pct = (w.opacity * 100.0).round();
                if components::slider_row(ui, "Opacity", &mut op_pct, 0.0..=100.0, "%", 0) {
                    w.opacity = (op_pct / 100.0).clamp(0.0, 1.0);
                }
                color(ui, "Color", &mut w.color);
            });
        }
        toggle(ui, "Torn edge", &mut effects.edge);
        if let Some(e) = &mut effects.edge {
            components::effect_group(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = space::XS as f32;
                    components::toggle_chip(ui, &mut e.top, "Top");
                    components::toggle_chip(ui, &mut e.bottom, "Bottom");
                    components::toggle_chip(ui, &mut e.left, "Left");
                    components::toggle_chip(ui, &mut e.right, "Right");
                });
                components::slider_row(ui, "Depth", &mut e.amplitude, 0.0..=128.0, " px", 0);
                let mut seed = e.seed;
                components::prop_row(ui, "Seed", true, |ui| {
                    if ui.add(egui::DragValue::new(&mut seed)).changed() {
                        e.seed = seed;
                    }
                });
            });
        }
    });
    let changed = editor.preview_effects(effects);
    if !ui.input(|i| i.pointer.any_down()) && !ui.ctx().egui_wants_keyboard_input() { editor.finish_effects(); }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use qs_doc::{Document, Orientation};

    #[test]
    fn each_command_is_one_undo_step_in_output_space() {
        let mut e = Editor::new(Document::new(40, 20, 1.0));
        apply_orient(&mut e, OrientCmd::RotateCw);
        apply_orient(&mut e, OrientCmd::FlipV);
        assert_eq!(e.doc().orientation, Orientation::Transverse);
        apply_orient(&mut e, OrientCmd::FlipH);
        apply_orient(&mut e, OrientCmd::RotateCcw);
        assert!(e.undo());
        assert!(e.undo());
        assert!(e.undo());
        assert_eq!(e.doc().orientation, Orientation::Rotate90);
    }
}
