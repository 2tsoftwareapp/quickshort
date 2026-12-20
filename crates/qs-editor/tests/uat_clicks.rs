//! Click-through UAT for Beautify (#129): real pointer clicks against the
//! inspector panel via egui_kittest/AccessKit — no synthetic struct edits.

use eframe::egui;
use egui_kittest::{kittest::Queryable, Harness};
use image::{Rgba, RgbaImage};
use qs_doc::{BgVariant, Document};
use qs_edit::Editor;
use qs_editor::{image_panel, prefs::AppPrefs, theme};

type Panel = (Editor, AppPrefs, qs_editor::styles::Library);

fn panel_of<'a>(h: &'a Harness<'a, Panel>) -> &'a Editor {
    &h.state().0
}

#[test]
fn clicking_variant_and_frame_chips_updates_the_document() {
    let mut ed = Editor::new(Document::new(400, 200, 1.0));
    let ctx = egui::Context::default();
    theme::sync_egui_visuals(&ctx);
    // a background must exist before variant/frame chips show — simulate
    // having picked a preset (preset chips are icon-only, no labels)
    let mut fx = ed.doc().effects.clone();
    fx.background = Some(qs_doc::BackgroundEffect::default());
    assert!(ed.preview_effects(fx));
    ed.finish_effects();

    // the panel has a pre-existing nameless ComboBox (not part of #129) —
    // disable the strict a11y gate for this click-through test
    let mut h = Harness::builder()
        .with_accessibility_check(false)
        .build_ui_state(
            |ui, (ed, prefs, lib)| {
                let _ = image_panel::render(ui, ed, prefs, lib);
            },
            (ed, AppPrefs::default(), qs_editor::styles::Library::default()),
        );
    h.set_size(egui::Vec2::new(300.0, 700.0));
    h.run();

    // click each labeled variant chip and confirm the doc follows
    for (label, want) in [
        ("Color", BgVariant::Color),
        ("Wallpaper", BgVariant::Wallpaper),
        ("Blur", BgVariant::Blur),
        ("Image", BgVariant::Image),
        ("Gradient", BgVariant::Gradient),
    ] {
        h.get_by_label(label).click();
        h.run();
        let got = panel_of(&h).doc().effects.background.as_ref().unwrap().variant;
        assert_eq!(got, want, "clicked {label}");
    }

    // frame preset chips: 9:16 on a 400x200 shot must heighten the canvas;
    // Auto returns to padding-driven sizing
    h.get_by_label("9:16").click();
    h.run();
    let bg = panel_of(&h).doc().effects.background.as_ref().unwrap();
    assert!((bg.aspect - 9.0 / 16.0).abs() < 0.001);
    h.get_by_label("Auto").click();
    h.run();
    assert_eq!(panel_of(&h).doc().effects.background.as_ref().unwrap().aspect, 0.0);
    h.get_by_label("9:16").click();
    h.run();

    // save the current look, change it, apply the look back — all by click
    h.get_by_label("Save look").click();
    h.run();
    h.get_by_label("Color").click();
    h.run();
    assert_eq!(
        panel_of(&h).doc().effects.background.as_ref().unwrap().variant,
        BgVariant::Color
    );
    h.get_by_label("Apply").click();
    h.run();
    {
        let bg = panel_of(&h).doc().effects.background.as_ref().unwrap();
        assert_eq!(bg.variant, BgVariant::Gradient);
        assert!((bg.aspect - 9.0 / 16.0).abs() < 0.001);
    }
    // and the apply is a single undo step
    {
        let (ed, _, _) = h.state_mut();
        assert!(ed.undo());
        assert_eq!(
            ed.doc().effects.background.as_ref().unwrap().variant,
            BgVariant::Color
        );
        ed.undo(); // restore for the export check
    }

    // export matches preview: portrait output, content uncropped
    let base = RgbaImage::from_pixel(400, 200, Rgba([9, 9, 9, 255]));
    let out = qs_render::render(panel_of(&h).doc(), &base);
    let (w, h2) = out.dimensions();
    assert!(
        ((w as f32 / h2 as f32) - 9.0 / 16.0).abs() < 0.02,
        "9:16 expected, got {w}x{h2}"
    );
    for (x, y, p) in base.enumerate_pixels() {
        assert_eq!(out.get_pixel(x + (w - 400) / 2, y + (h2 - 200) / 2), p);
    }
}
