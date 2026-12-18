//! End-to-End UAT for `qs-editor`: drives real `egui` UI frames across multiple
//! viewport widths and themes, and exercises the full Snagit workflow.

use eframe::egui;
use image::{Rgba, RgbaImage};
use qs_doc::{
    qsdoc, Anchor, ColorFilter, CutoutAxis, CutoutSeam, Document, PageCurlEffect,
    ReflectionEffect,
};
use qs_edit::{Editor, Tool};
use qs_editor::{
    styles,
    image_panel,
    prefs::AppPrefs,
    templates::{self, CombineLayout},
    theme, toolbar,
};

fn sample_ui_image(w: u32, h: u32) -> RgbaImage {
    let mut img = RgbaImage::from_pixel(w, h, Rgba([242, 244, 248, 255]));
    for y in 16..34 {
        for x in (20..200).step_by(3) {
            img.put_pixel(x, y, Rgba([30, 70, 140, 255]));
        }
    }
    for y in 60..84 {
        for x in (24..260).step_by(3) {
            img.put_pixel(x, y, Rgba([40, 44, 52, 255]));
        }
    }
    img
}

#[test]
fn uat_responsive_toolbar_and_inspector_across_viewports_and_themes() {
    let doc = Document::new(800, 500, 1.0);
    let mut editor = Editor::new(doc);
    let mut prefs = AppPrefs::default();
    let path = std::path::PathBuf::from("/tmp/very_long_screenshot_filename_for_uat_test.qsdoc");

    for &theme_name in &["dark", "light"] {
        qs_theme::set_theme(theme_name);
        for &(w, h) in &[(720.0, 600.0), (900.0, 700.0), (1000.0, 700.0), (1280.0, 800.0), (1600.0, 1000.0)] {
            let ctx = egui::Context::default();
            theme::sync_egui_visuals(&ctx);
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(w, h),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                egui::Panel::top("uat_top").show(ui, |ui| {
                    let top = ui.available_rect_before_wrap().top();
                    let header = toolbar::render_top_bar(ui, &mut editor, 1.0, Some(&path));
                    for button in [header.menu_rect.unwrap(), header.export_rect.unwrap()] {
                        assert_eq!(button.top() - top, 8.0);
                        assert_eq!(top + theme::TOOLBAR_HEIGHT - button.bottom(), 8.0);
                    }
                });
                egui::Panel::top("uat_props").show(ui, |ui| {
                    let _ = toolbar::render_properties_bar(ui, &mut editor);
                });
                egui::Panel::right("uat_right")
                    .exact_size(244.0)
                    .show(ui, |ui| {
                        let _ = image_panel::render(ui, &mut editor, &mut prefs, &mut styles::Library::default());
                    });
            });
            out.textures_delta.clear();
            assert!(
                !out.shapes.is_empty(),
                "expected rendered shapes for {theme_name} at {w}x{h}"
            );
        }
    }
}

#[test]
fn uat_full_snagit_workflow_simplify_cutout_effects_save_and_combine() {
    let dir = std::env::temp_dir().join(format!("qs_uat_e2e_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let base1 = sample_ui_image(320, 200);
    let base2 = sample_ui_image(280, 180);
    let p1 = dir.join("shot1.png");
    let p2 = dir.join("shot2.png");
    base1.save(&p1).unwrap();
    base2.save(&p2).unwrap();

    // 1. Simplify UI
    let mut ed = Editor::new(Document::new(320, 200, 1.0));
    let n_blocks = ed.simplify_from_image(&base1);
    assert_eq!(n_blocks, 2, "expected 2 simplified UI blocks");
    assert_eq!(ed.doc().objects.len(), 2);

    // 2. Cutout strip + Undo check
    ed.set_tool(Tool::Cutout);
    assert!(ed.apply_cutout(CutoutAxis::Horizontal, 40.0, 56.0, CutoutSeam::Jagged));
    assert_eq!(qs_render::output_size(ed.doc()), (320, 184));

    // 3. Snagit Effects: ColorFilter + PageCurl + Reflection
    let mut fx = ed.doc().effects.clone();
    fx.color_filter = Some(ColorFilter::Sepia);
    fx.page_curl = Some(PageCurlEffect {
        corner: Anchor::BottomRight,
        size: 24.0,
        shadow: 0.5,
    });
    fx.reflection = Some(ReflectionEffect {
        height: 20.0,
        opacity: 0.4,
        gap: 4.0,
    });
    assert!(ed.preview_effects(fx));
    ed.finish_effects();
    assert_eq!(qs_render::output_size(ed.doc()), (320, 208));

    // 4. Save .qsdoc & reload round-trip
    let qs_path = dir.join("shot1.qsdoc");
    let rendered = qs_render::render(ed.doc(), &base1);
    let thumb = qsdoc::make_thumb(&rendered);
    qsdoc::write(&qs_path, ed.doc(), &base1, Some(&thumb)).unwrap();
    let loaded = qsdoc::read(&qs_path).unwrap();
    assert_eq!(loaded.doc.cutouts.len(), 1);
    assert_eq!(loaded.doc.effects.color_filter, Some(ColorFilter::Sepia));

    // 5. Combine Templates
    let (comb_doc, comb_img) =
        templates::build_combined_document(&[p1, p2], CombineLayout::VerticalSteps, 0xFF1E_1E24)
            .unwrap();
    assert_eq!(comb_doc.objects.len(), 2);
    assert!(comb_img.width() >= 320 && comb_img.height() >= 380);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn uat_library_browses_a_real_folder_across_viewports_and_themes() {
    let dir = std::env::temp_dir().join(format!("qs_uat_library_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..6u32 {
        sample_ui_image(320 + i * 4, 200)
            .save(dir.join(format!("quickshort-17000000{i:02}.png")))
            .unwrap();
    }
    // Unsupported junk in the folder must never become a row.
    std::fs::write(dir.join("notes.txt"), b"ignore me").unwrap();
    std::fs::write(dir.join(".DS_Store"), b"junk").unwrap();

    for &theme_name in &["dark", "light"] {
        qs_theme::set_theme(theme_name);
        for &(w, h) in &[(720.0, 600.0), (900.0, 700.0), (1000.0, 700.0), (1280.0, 800.0), (1600.0, 1000.0)] {
            let ctx = egui::Context::default();
            theme::apply_macos_visuals(&ctx);
            let mut library = qs_editor::library::Library::default();
            library.open = true;
            library.set_dir(dir.clone());

            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                let raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::Vec2::new(w, h),
                    )),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(raw, |ui| {
                    let _ = library.show(ui);
                });
                out.textures_delta.clear();

                if !library.is_scanning() && library.len() == 6 {
                    assert!(
                        !out.shapes.is_empty(),
                        "expected rendered library shapes for {theme_name} at {w}x{h}"
                    );
                    break;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "library scan did not finish for {theme_name} at {w}x{h} (entries={})",
                    library.len()
                );
                std::thread::sleep(std::time::Duration::from_millis(10));
            }

            assert_eq!(library.len(), 6, "junk files leaked into the library");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn uat_beautify_variants_and_frame_presets() {
    // #129: every backdrop variant renders in the inspector panel and the
    // frame presets grow the canvas to the ratio without cropping content.
    let tmp = std::env::temp_dir().join(format!("qs_uat_bg_{}.png", std::process::id()));
    image::RgbaImage::from_pixel(64, 64, Rgba([12, 160, 90, 255]))
        .save(&tmp)
        .unwrap();

    let mut ed = Editor::new(Document::new(400, 200, 1.0));
    let mut prefs = AppPrefs::default();
    let ctx = egui::Context::default();
    theme::sync_egui_visuals(&ctx);

    for (variant, name) in [
        (qs_doc::BgVariant::Gradient, "gradient"),
        (qs_doc::BgVariant::Color, "color"),
        (qs_doc::BgVariant::Wallpaper, "wallpaper"),
        (qs_doc::BgVariant::Blur, "blur"),
        (qs_doc::BgVariant::Image, "image"),
    ] {
        let mut fx = ed.doc().effects.clone();
        fx.background = Some(qs_doc::BackgroundEffect {
            padding: 24.0,
            color_a: 0x3B82F6,
            color_b: 0x8B5CF6,
            variant,
            image: (variant == qs_doc::BgVariant::Image)
                .then(|| tmp.display().to_string()),
            image_blur: 8.0,
            aspect: 1.0,
        });
        assert!(ed.preview_effects(fx.clone()), "{name} preview rejected");
        ed.finish_effects();

        // the inspector Beautify section renders without panic in a real frame
        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::new(1280.0, 800.0),
                )),
                ..Default::default()
            },
            |ui| {
                egui::Panel::right("uat_beautify")
                    .exact_size(244.0)
                    .show(ui, |ui| {
                        let _ = image_panel::render(ui, &mut ed, &mut prefs, &mut styles::Library::default());
                    });
            },
        );
        out.textures_delta.clear();
        assert!(!out.shapes.is_empty(), "{name}: panel drew nothing");

        // export render: square canvas, content uncropped
        let base = sample_ui_image(400, 200);
        let rendered = qs_render::render(ed.doc(), &base);
        assert_eq!(rendered.dimensions(), qs_render::output_size(ed.doc()));
        let (w, h) = rendered.dimensions();
        assert!(((w as f32 / h as f32) - 1.0).abs() < 0.02, "{name}: {w}x{h}");

        // serialized doc round-trips the new fields
        let json = ed.doc().to_json().unwrap();
        let back = Document::from_json(&json).unwrap();
        let bg = back.effects.background.unwrap();
        assert_eq!((bg.variant, bg.aspect), (variant, 1.0));
        if variant == qs_doc::BgVariant::Image {
            assert_eq!(bg.image.as_deref(), Some(tmp.to_str().unwrap()));
        }
    }
    let _ = std::fs::remove_file(&tmp);
}

#[test]
fn uat_find_window_and_highlights_across_viewports_and_themes() {
    for &theme_name in &["dark", "light"] {
        qs_theme::set_theme(theme_name);
        for &(w, h) in &[(720.0, 600.0), (900.0, 700.0), (1000.0, 700.0), (1280.0, 800.0), (1600.0, 1000.0)] {
            // Three states the dialog has to survive: still reading, nothing
            // matched, and several matches with a middle one current.
            for (matches, scanning, index) in [(0usize, true, 0usize), (0, false, 0), (3, false, 1)] {
                let ctx = egui::Context::default();
                theme::apply_macos_visuals(&ctx);
                let mut state = qs_editor::find::FindState {
                    open: true,
                    query: "settings".into(),
                    index,
                    focus_pending: false,
                };
                let raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::Vec2::new(w, h),
                    )),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(raw, |ui| {
                    let _ = qs_editor::find::render(&ctx, &mut state, matches, scanning);
                    let rects = [
                        egui::Rect::from_min_size(
                            egui::Pos2::new(20.0, 40.0),
                            egui::Vec2::new(120.0, 18.0),
                        ),
                        egui::Rect::from_min_size(
                            egui::Pos2::new(30.0, 90.0),
                            egui::Vec2::new(90.0, 18.0),
                        ),
                    ];
                    let groups: Vec<Vec<egui::Rect>> =
                        rects.iter().map(|r| vec![*r]).collect();
                    qs_editor::canvas::paint_find_hits(ui.painter(), &groups, 1);
                });
                out.textures_delta.clear();
                assert!(
                    !out.shapes.is_empty(),
                    "nothing drawn for {theme_name} at {w}x{h} (matches={matches}, scanning={scanning})"
                );
            }
        }
    }
}
