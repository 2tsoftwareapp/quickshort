//! Apple Liquid Glass / Sonoma design tokens, palettes, and vector drawing helpers.

use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Stroke, StrokeKind, Vec2};
use eframe::epaint::{Mesh, Vertex, WHITE_UV};

// ---------------------------------------------------------------------------
// Design Tokens (derived strictly from `qs_theme::{space, radius, font}`)
// ---------------------------------------------------------------------------

pub const TOOLBAR_HEIGHT: f32 = 44.0;
/// Second chrome row: the flat grouped tool palette.
pub const PALETTE_HEIGHT: f32 = 44.0;
pub const INSPECTOR_HEIGHT: f32 = 36.0;
pub const CHROME_PAD_X: f32 = qs_theme::space::MD as f32;

pub const RADIUS_WINDOW: CornerRadius = CornerRadius::same(qs_theme::radius::LG as u8);
pub const RADIUS_CARD: CornerRadius = CornerRadius::same(qs_theme::radius::LG as u8);
/// macOS 26 toolbar groups are capsules; egui clamps to half the height.
pub const RADIUS_TRACK: CornerRadius = CornerRadius::same(255);
pub const RADIUS_PILL: CornerRadius = CornerRadius::same(qs_theme::radius::SM as u8);
pub const RADIUS_BTN: CornerRadius = CornerRadius::same(qs_theme::radius::MD as u8);
pub const RADIUS_CAPSULE: CornerRadius = CornerRadius::same(255);

// Colour tokens are functions, not consts: they read `qs_theme::pal()` at
// draw time so a theme switch applies on the next frame. Hex lives only in
// the `qs-theme` crate.

fn c(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

fn c_a(rgb: u32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8, a)
}

/// Pick theme (`QS_THEME`) and accent (`QS_ACCENT`, hex `RRGGBB`) set by the
/// host that spawned us so the editor matches Settings 1:1.
pub fn init_theme_from_env() {
    if let Ok(t) = std::env::var("QS_THEME") {
        qs_theme::set_theme(&t);
    }
    if let Ok(a) = std::env::var("QS_ACCENT") {
        if let Ok(rgb) = u32::from_str_radix(a.trim().trim_start_matches('#'), 16) {
            qs_theme::set_accent(rgb);
        }
    }
}

// Backgrounds
pub fn bg_workspace_top() -> Color32 { c(qs_theme::pal().ws_top) }
pub fn bg_workspace_bot() -> Color32 { c(qs_theme::pal().ws_bottom) }
pub fn bg_toolbar_top() -> Color32 { c(qs_theme::pal().bar_top) }
pub fn bg_toolbar_bot() -> Color32 { c(qs_theme::pal().bar_bottom) }
pub fn bg_inspector_top() -> Color32 { c(qs_theme::pal().panel_top) }
pub fn bg_inspector_bot() -> Color32 { c(qs_theme::pal().panel_bottom) }
pub fn bg_card() -> Color32 { c(qs_theme::pal().card_bg) }
pub fn bg_status() -> Color32 { c(qs_theme::pal().status_bg) }
/// Properties row sits on the window base (`--bg`), a step darker than the
/// toolbars above it so the rows stay visually separated.
pub fn bg_props() -> Color32 { c(qs_theme::pal().bg_top) }
pub fn bg_pill_track() -> Color32 { c(qs_theme::pal().track) }
pub fn bg_pill_hover() -> Color32 { c_a(qs_theme::pal().wash, 28) }
/// Canvas dot-grid colour — `wash` (white-on-dark / black-on-light) barely on.
pub fn dot_grid() -> Color32 { c_a(qs_theme::pal().wash, 13) }
pub fn bg_pill_active_top() -> Color32 { c(qs_theme::pal().pill_top) }
pub fn bg_pill_active_bot() -> Color32 { c(qs_theme::pal().pill_bottom) }
pub fn bg_btn_secondary_top() -> Color32 { c(qs_theme::pal().btn_top) }
pub fn bg_btn_secondary_bot() -> Color32 { c(qs_theme::pal().btn_bottom) }
pub fn bg_btn_secondary_hover_top() -> Color32 { c(qs_theme::pal().btn_hot_top) }
pub fn bg_btn_secondary_hover_bot() -> Color32 { c(qs_theme::pal().btn_hot_bottom) }

// Borders & Dividers
pub fn border_dark_hairline() -> Color32 { c(qs_theme::pal().hairline) }
pub fn border_subtle() -> Color32 { c(qs_theme::pal().border_soft) }
pub fn border_hot() -> Color32 { c(qs_theme::pal().border_hot) }
/// Light catch along the top edge of a surface — white reads on both themes.
pub fn highlight_top() -> Color32 { Color32::from_white_alpha(22) }
pub fn divider_vertical() -> Color32 { c_a(qs_theme::pal().wash, 28) }

// Accents & Semantics (live runtime accent synced with qs-app Settings)
pub fn accent_blue() -> Color32 { c(qs_theme::accent()) }
pub fn accent_deep() -> Color32 { c(qs_theme::accent_deep()) }
pub fn accent_deep_hot(hot: f32) -> Color32 {
    mix_c(accent_deep(), Color32::BLACK, hot * 0.12)
}
pub fn accent_blue_top() -> Color32 { c(qs_theme::accent_top()) }
pub fn accent_blue_bot() -> Color32 { c(qs_theme::accent_bottom()) }
pub fn accent_blue_soft() -> Color32 { c(qs_theme::accent_soft()) }
pub fn accent_alpha(a: u8) -> Color32 { c_a(qs_theme::accent(), a) }
/// Lightened accent (`--accent-hi`) — icon/text drawn on the muted accent
/// selection state instead of white-on-accent.
pub fn accent_hi() -> Color32 {
    let shade = if qs_theme::pal().dark { Color32::WHITE } else { Color32::BLACK };
    mix_c(accent_blue(), shade, 0.30)
}
pub fn switch_off() -> Color32 { c(qs_theme::pal().switch_off) }
pub fn on_accent() -> Color32 { c(qs_theme::pal().on_accent) }
pub fn success_green() -> Color32 { c(qs_theme::pal().success) }
pub fn danger_red() -> Color32 { c(qs_theme::pal().danger) }
pub fn amber_orange() -> Color32 { c(qs_theme::pal().warning) }
pub fn amber_alpha(a: u8) -> Color32 { c_a(qs_theme::pal().warning, a) }

// Typography
pub fn text_primary() -> Color32 { c(qs_theme::pal().fg) }
pub fn text_secondary() -> Color32 { c(qs_theme::pal().fg_dim) }
pub fn text_tertiary() -> Color32 { c(qs_theme::pal().fg_faint) }
pub fn text_disabled() -> Color32 { c_a(qs_theme::pal().fg_faint, 110) }

/// Ink for glyphs drawn on the success colour (check mark in its disc).
pub fn on_success() -> Color32 {
    if qs_theme::pal().dark { c(qs_theme::pal().hairline) } else { Color32::WHITE }
}

/// Selected tool segment: reads theme-specific active tool gradient tokens.
pub fn tool_active_gradient() -> (Color32, Color32) {
    (
        c(qs_theme::pal().tool_active_top),
        c(qs_theme::pal().tool_active_bot),
    )
}

// ---------------------------------------------------------------------------
// Global Egui Visuals
// ---------------------------------------------------------------------------

pub fn apply_macos_visuals(ctx: &egui::Context) {
    // Saved prefs first so a standalone launch honours the user's theme;
    // `QS_THEME`/`QS_ACCENT` (set by the qs-app host) then override.
    crate::prefs::AppPrefs::load().apply_live();
    init_theme_from_env();
    sync_egui_visuals(ctx);
}

/// The host passes its reading of the OS "reduce motion" setting in
/// `QS_REDUCE_MOTION`; an editor opened on its own asks the OS itself.
fn reduced_motion() -> bool {
    let handoff = std::env::var_os("QS_REDUCE_MOTION");
    reduce_motion_from(handoff.as_deref(), system_reduced_motion)
}

fn reduce_motion_from(handoff: Option<&std::ffi::OsStr>, system: impl FnOnce() -> bool) -> bool {
    match handoff {
        Some(v) => v == "1",
        None => system(),
    }
}

fn system_reduced_motion() -> bool {
    #[cfg(target_os = "macos")]
    {
        objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// `secs` for an explicit animation, or zero when motion is reduced.
pub fn anim_secs(secs: f32) -> f32 {
    if reduced_motion() {
        0.0
    } else {
        secs
    }
}

/// Re-apply egui visuals for the currently active `qs_theme::pal()` (used on
/// startup and whenever the user toggles Light/Dark live).
pub fn sync_egui_visuals(ctx: &egui::Context) {
    let dark = qs_theme::pal().dark;
    let theme = if dark { egui::Theme::Dark } else { egui::Theme::Light };
    ctx.set_theme(theme);
    let reduced = reduced_motion();
    ctx.style_mut_of(theme, |s| {
        s.animation_time = if reduced {
            0.0
        } else {
            (qs_theme::motion::FAST / 1000.0) as f32
        };
        s.scroll_animation = if reduced {
            egui::style::ScrollAnimation::none()
        } else {
            egui::style::ScrollAnimation::default()
        };
        s.visuals.dark_mode = dark;
        // Crisp text rendering on 1x (non-HiDPI) displays:
        // - Keep font hinting enabled and disable horizontal subpixel binning
        //   (subpixel binning intentionally softens stems on low-DPI screens).
        // - Use proper gamma transfer per polarity (sharper dark-mode glyphs,
        //   slightly firmer light-mode strokes).
        s.visuals.text_options.font_hinting = true;
        s.visuals.text_options.subpixel_binning = false;
        s.visuals.text_options.color_transfer_function = if dark {
            eframe::epaint::FontColorTransferFunction::TwoCoverageMinusCoverageSq
        } else {
            eframe::epaint::FontColorTransferFunction::Gamma(0.85)
        };
        s.visuals.panel_fill = bg_inspector_top();
        s.visuals.window_fill = bg_card();
        s.visuals.window_stroke = Stroke::new(1.0, border_subtle());
        s.visuals.window_corner_radius = RADIUS_WINDOW;
        s.visuals.menu_corner_radius = RADIUS_CARD;
        s.visuals.popup_shadow = soft_shadow();
        s.visuals.window_shadow = soft_shadow();

        s.visuals.widgets.noninteractive.bg_fill = bg_inspector_top();
        s.visuals.widgets.noninteractive.weak_bg_fill = bg_inspector_top();
        s.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, border_subtle());
        s.visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, text_primary());
        s.visuals.widgets.noninteractive.corner_radius = RADIUS_PILL;

        s.visuals.widgets.inactive.bg_fill = bg_btn_secondary_bot();
        s.visuals.widgets.inactive.weak_bg_fill = bg_btn_secondary_bot();
        s.visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, border_subtle());
        s.visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, text_primary());
        s.visuals.widgets.inactive.corner_radius = RADIUS_PILL;

        s.visuals.widgets.hovered.bg_fill = bg_btn_secondary_hover_bot();
        s.visuals.widgets.hovered.weak_bg_fill = bg_btn_secondary_hover_bot();
        s.visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, border_hot());
        s.visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, text_primary());
        s.visuals.widgets.hovered.corner_radius = RADIUS_PILL;

        s.visuals.widgets.active.bg_fill = accent_alpha(38);
        s.visuals.widgets.active.weak_bg_fill = accent_alpha(38);
        s.visuals.widgets.active.bg_stroke = Stroke::new(1.0, accent_blue());
        s.visuals.widgets.active.fg_stroke = Stroke::new(1.0, text_primary());
        s.visuals.widgets.active.corner_radius = RADIUS_PILL;

        // Open ComboBox / dropdown trigger: subtle accent focus ring.
        s.visuals.widgets.open.bg_fill = bg_card();
        s.visuals.widgets.open.weak_bg_fill = bg_card();
        s.visuals.widgets.open.bg_stroke = Stroke::new(1.25, accent_blue());
        s.visuals.widgets.open.fg_stroke = Stroke::new(1.0, text_primary());
        s.visuals.widgets.open.corner_radius = RADIUS_PILL;

        s.visuals.selection.bg_fill = accent_alpha(if dark { 70 } else { 42 });
        s.visuals.selection.stroke = Stroke::new(1.0, accent_blue());

        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.spacing.button_padding = Vec2::new(10.0, 5.0);
        s.spacing.menu_margin = egui::Margin::same(6);
        s.spacing.menu_spacing = 2.0;
        // The inspector is 236 px wide; a wider rail pushed its labels and
        // value fields outside the panel.
        s.spacing.slider_width = 84.0;
        // Stock sliders/combos follow the same control height and token
        // colours as the pill language: 26 px tall, token rail, round knob,
        // accent trailing fill.
        s.spacing.interact_size.y = crate::components::CONTROL_H;
        s.visuals.slider_trailing_fill = true;
        s.visuals.handle_shape = egui::style::HandleShape::Circle;
        s.visuals.widgets.inactive.bg_fill = bg_pill_track();
    });
}

// ---------------------------------------------------------------------------
// Mesh Gradient & Shape Drawing Helpers
// ---------------------------------------------------------------------------

fn add_mesh_vertex(mesh: &mut Mesh, pos: Pos2, color: Color32) -> u32 {
    let idx = mesh.vertices.len() as u32;
    mesh.vertices.push(Vertex {
        pos,
        uv: WHITE_UV,
        color,
    });
    idx
}

pub fn paint_rect_v_gradient(painter: &egui::Painter, rect: Rect, top: Color32, bot: Color32) {
    if rect.width() <= 0.0 || rect.height() <= 0.0 {
        return;
    }
    let mut mesh = Mesh::default();
    let tl = add_mesh_vertex(&mut mesh, rect.left_top(), top);
    let tr = add_mesh_vertex(&mut mesh, rect.right_top(), top);
    let br = add_mesh_vertex(&mut mesh, rect.right_bottom(), bot);
    let bl = add_mesh_vertex(&mut mesh, rect.left_bottom(), bot);

    mesh.add_triangle(tl, tr, br);
    mesh.add_triangle(tl, br, bl);
    painter.add(mesh);
}

pub fn paint_rounded_v_gradient(
    painter: &egui::Painter,
    rect: Rect,
    corner_radius: CornerRadius,
    top: Color32,
    bot: Color32,
) {
    let _mid_y = rect.center().y;
    let mid = Color32::from_rgb(
        ((top.r() as u16 + bot.r() as u16) / 2) as u8,
        ((top.g() as u16 + bot.g() as u16) / 2) as u8,
        ((top.b() as u16 + bot.b() as u16) / 2) as u8,
    );
    painter.rect_filled(rect, corner_radius, mid);

    let n_slices = 5;
    let h = rect.height() / n_slices as f32;
    for i in 0..n_slices {
        let t0 = i as f32 / n_slices as f32;
        let t1 = (i + 1) as f32 / n_slices as f32;
        let c0 = lerp_color(top, bot, t0);
        let c1 = lerp_color(top, bot, t1);
        let slice = Rect::from_min_max(
            Pos2::new(rect.left(), rect.top() + i as f32 * h),
            Pos2::new(rect.right(), rect.top() + (i + 1) as f32 * h),
        );
        let mut mesh = Mesh::default();
        let tl = add_mesh_vertex(&mut mesh, slice.left_top(), c0);
        let tr = add_mesh_vertex(&mut mesh, slice.right_top(), c0);
        let br = add_mesh_vertex(&mut mesh, slice.right_bottom(), c1);
        let bl = add_mesh_vertex(&mut mesh, slice.left_bottom(), c1);
        mesh.add_triangle(tl, tr, br);
        mesh.add_triangle(tl, br, bl);
        painter.with_clip_rect(rect).add(mesh);
    }
}

/// Diagonal (135°) two-stop gradient clipped to a rounded rect — drawn as a
/// strip of 4-vertex meshes so the corner radius is exact (`with_clip_rect`
/// is rect-only and square tips read as bugs on small chips).
/// Gradient chip clipped to a rounded rect. egui meshes are not anti-aliased,
/// so rather than approximating the rounded path with slice chords (which
/// leaves dark scallops inside the corners), the gradient fills the whole
/// `rect` and the corner overflow is masked by a `mask`-coloured ring stroked
/// just outside the rounded path — path strokes ARE feathered, so the edge
/// comes out smooth.
pub fn paint_grad_chip(
    painter: &egui::Painter,
    rect: Rect,
    cr: f32,
    mask: Color32,
    ca: Color32,
    cb: Color32,
) {
    const N: usize = 18;
    let (w, h) = (rect.width(), rect.height());
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let col_at = |x: f32, y: f32| {
        let t = (((x - rect.left()) / w) + ((y - rect.top()) / h)) * 0.5;
        lerp_color(ca, cb, t.clamp(0.0, 1.0))
    };
    for i in 0..N {
        let x0 = rect.left() + w * i as f32 / N as f32;
        let x1 = rect.left() + w * (i + 1) as f32 / N as f32;
        let mut mesh = Mesh::default();
        for (x, y) in [(x0, rect.top()), (x1, rect.top()), (x1, rect.bottom()), (x0, rect.bottom())]
        {
            mesh.vertices.push(Vertex {
                pos: Pos2::new(x, y),
                uv: WHITE_UV,
                color: col_at(x, y),
            });
        }
        mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
        painter.add(mesh);
    }
    // Ring just outside `rect`: its inner edge follows the rounded path
    // exactly, so only the corner overflow is masked (reaches ~cr*(1-1/√2)).
    let ring_w = 4.0f32.max(cr * 0.5);
    painter.rect_stroke(
        rect.expand(ring_w),
        CornerRadius::same((cr + ring_w) as u8),
        Stroke::new(ring_w, mask),
        StrokeKind::Inside,
    );
}

pub fn paint_soft_shadow(
    painter: &egui::Painter,
    rect: Rect,
    corner_radius: f32,
    blur_inner: f32,
    blur_outer: f32,
    max_alpha: u8,
) {
    let steps = 8;
    for s in 0..steps {
        let t = (s + 1) as f32 / steps as f32;
        let spread = blur_inner + (blur_outer - blur_inner) * t;
        let shadow_rect = rect
            .translate(Vec2::new(0.0, 2.0 + spread * 0.32))
            .expand(spread * 0.45);
        let falloff = (1.0 - t * 0.85).powi(2);
        let alpha = ((max_alpha as f32) * falloff / (steps as f32) * 2.2).round().clamp(1.0, 255.0) as u8;
        painter.rect_filled(
            shadow_rect,
            CornerRadius::same((corner_radius + spread * 0.4).round() as u8),
            Color32::from_rgba_unmultiplied(0, 0, 0, alpha),
        );
    }
}

// ---------------------------------------------------------------------------
// Chrome & Control Painting Functions
// ---------------------------------------------------------------------------

/// Flat chrome bar: callers pick the surface (toolbar = `--panel`, props =
/// `--bg`); every bar ends in a bottom hairline like the reference mockup.
pub fn paint_chrome_bar(
    painter: &egui::Painter,
    rect: Rect,
    _top: Color32,
    bot: Color32,
    _is_top_level: bool,
) {
    let _ = _top;
    painter.rect_filled(rect, CornerRadius::ZERO, bot);
    painter.hline(
        rect.left()..=rect.right(),
        (rect.bottom() - 0.5).round() + 0.5,
        Stroke::new(1.0, border_dark_hairline()),
    );
}

fn soft_shadow() -> egui::epaint::Shadow {
    egui::epaint::Shadow {
        offset: [0, 2],
        blur: 12,
        spread: 0,
        color: Color32::from_black_alpha(if qs_theme::pal().dark { 70 } else { 22 }),
    }
}

/// Floating glass panel (Layers, Inspector): inset from the window edge,
/// modest concentric corners (`radius::MD`), hairline edge, soft shadow.
/// Squarer than transient popovers (`radius::LG`) — these are structural
/// surfaces, not floating chrome (DESIGN.md §3).
pub fn glass_panel_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(bg_inspector_top())
        .corner_radius(CornerRadius::same(qs_theme::radius::MD as u8))
        .stroke(Stroke::new(1.0, border_subtle()))
        .shadow(soft_shadow())
        .inner_margin(egui::Margin::same(qs_theme::space::SM as i8))
}

/// Paints the glass card over the whole space the panel gives it and lays
/// `add` out inside, clipped — content wider than the panel can no longer
/// stretch the card past the window edge.
pub fn glass_panel<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let rect = ui.available_rect_before_wrap();
    let cr = CornerRadius::same(qs_theme::radius::MD as u8);
    ui.painter().add(soft_shadow().as_shape(rect, cr));
    ui.painter().rect(
        rect,
        cr,
        bg_inspector_top(),
        Stroke::new(1.0, border_subtle()),
        StrokeKind::Inside,
    );
    let inner = rect.shrink(qs_theme::space::SM as f32);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
    child.set_clip_rect(rect.shrink(1.0).intersect(ui.clip_rect()));
    // stock sliders size their rail from a fixed width; fit it to the card
    child.spacing_mut().slider_width = (inner.width() - 150.0).clamp(48.0, 84.0);
    let out = add(&mut child);
    ui.allocate_rect(rect, egui::Sense::hover());
    out
}

/// Transparent gutter a side panel reserves around its `glass_panel_frame`.
/// Mockup `.side` is `margin:8px 0 8px 8px` / `.insp` `8px 8px 8px 0` — the
/// workspace-facing edge is flush so the card border doubles as the divider.
pub fn panel_gutter(workspace_side_clear: bool) -> egui::Frame {
    let gap = qs_theme::space::SM as i8;
    egui::Frame::NONE.inner_margin(egui::Margin {
        left: if workspace_side_clear { gap } else { 0 },
        right: if workspace_side_clear { 0 } else { gap },
        top: gap,
        bottom: gap,
    })
}

pub fn paint_segmented_track(painter: &egui::Painter, rect: Rect, corner_radius: CornerRadius) {
    painter.add(soft_shadow().as_shape(rect, corner_radius));
    painter.rect_filled(rect, corner_radius, bg_pill_track());
    painter.rect_stroke(
        rect,
        corner_radius,
        Stroke::new(1.0, border_subtle()),
        StrokeKind::Inside,
    );
}

/// Animated hover factor (0..1) for a widget — ease in/out over ~120ms.
/// Callers pass the result into the `hot` params of the paint fns below.
pub fn hot_t(resp: &egui::Response) -> f32 {
    resp.ctx
        .animate_bool_with_time(resp.id, resp.hovered(), anim_secs((qs_theme::motion::FAST / 1000.0) as f32))
}

fn mix_c(a: Color32, b: Color32, t: f32) -> Color32 {
    let (a, b) = (a.to_array(), b.to_array());
    Color32::from_rgba_unmultiplied(
        (a[0] as f32 + (b[0] as f32 - a[0] as f32) * t) as u8,
        (a[1] as f32 + (b[1] as f32 - a[1] as f32) * t) as u8,
        (a[2] as f32 + (b[2] as f32 - a[2] as f32) * t) as u8,
        (a[3] as f32 + (b[3] as f32 - a[3] as f32) * t) as u8,
    )
}

fn alpha_scaled(col: Color32, t: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), (col.a() as f32 * t) as u8)
}

pub fn paint_pill_button(
    painter: &egui::Painter,
    rect: Rect,
    corner_radius: impl Into<CornerRadius>,
    active: bool,
    hot: f32,
    enabled: bool,
    is_accent: bool,
) {
    let cr = corner_radius.into();
    if !enabled {
        return;
    }

    if is_accent {
        painter.rect_filled(rect, cr, accent_deep_hot(hot));
        return;
    }

    if active {
        painter.rect_filled(rect, cr, bg_card());
        painter.rect_stroke(rect, cr, Stroke::new(1.0, border_hot()), StrokeKind::Inside);
    } else if hot > 0.0 {
        painter.rect_filled(rect, cr, alpha_scaled(bg_pill_hover(), hot));
    }
}

pub fn paint_secondary_button(
    painter: &egui::Painter,
    rect: Rect,
    corner_radius: impl Into<CornerRadius>,
    hot: f32,
    enabled: bool,
    danger_hover: bool,
) {
    let cr = corner_radius.into();
    if !enabled {
        return;
    }

    let (rest, target) = if danger_hover {
        (
            (bg_btn_secondary_bot(), border_subtle()),
            (
                c(qs_theme::pal().danger_top),
                c(qs_theme::pal().danger_edge),
            ),
        )
    } else {
        (
            (bg_btn_secondary_bot(), border_subtle()),
            (bg_btn_secondary_hover_bot(), border_hot()),
        )
    };
    let fill = mix_c(rest.0, target.0, hot);
    let border = mix_c(rest.1, target.1, hot);

    painter.rect_filled(rect, cr, fill);
    painter.rect_stroke(rect, cr, Stroke::new(1.0, border), StrokeKind::Inside);
}

pub fn paint_color_swatch(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    color: Color32,
    selected: bool,
    hot: f32,
) {
    let shadow_a = if qs_theme::pal().dark { 72 } else { 26 };
    painter.circle_filled(
        center + Vec2::new(0.0, 0.8),
        radius,
        Color32::from_rgba_unmultiplied(0, 0, 0, shadow_a),
    );
    painter.circle_filled(center, radius, color);

    // Subtle dark hairline inner ring on light colors so white stands out cleanly
    let lum = 0.299 * color.r() as f32 + 0.587 * color.g() as f32 + 0.114 * color.b() as f32;
    if lum > 190.0 {
        painter.circle_stroke(
            center,
            radius - 0.5,
            Stroke::new(0.85, Color32::from_rgba_unmultiplied(0, 0, 0, 52)),
        );
    }

    if selected {
        painter.circle_stroke(center, radius + 2.5, Stroke::new(1.75, accent_blue()));
        painter.circle_stroke(center, radius + 0.9, Stroke::new(1.0, bg_inspector_top()));
    } else {
        painter.circle_stroke(
            center,
            radius + 2.0 * hot,
            Stroke::new(
                0.75 + 0.5 * hot,
                lerp_color(
                    c_a(qs_theme::pal().wash, 35),
                    c_a(qs_theme::pal().wash, 120),
                    hot,
                ),
            ),
        );
    }
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t).round() as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t).round() as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t).round() as u8,
        (a.a() as f32 + (b.a() as f32 - a.a() as f32) * t).round() as u8,
    )
}

// ---------------------------------------------------------------------------
// Modal Chrome & Component Bridges (components live in `crate::components`)
// ---------------------------------------------------------------------------

/// Rounded card container for sidebar inspector sections (delegates to `components::card`).
pub fn inspector_card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    crate::components::card(ui, add_contents);
}

/// Consistent uppercase section header (delegates to `components::section_header`).
pub fn section_header(ui: &mut egui::Ui, title: &str) {
    crate::components::section_header(ui, title);
}

/// Consistent modal window frame for editor dialogs (`radius::LG`, `space::LG` padding).
pub fn modal_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(bg_card())
        .stroke(Stroke::new(1.0, border_hot()))
        .corner_radius(RADIUS_WINDOW)
        .shadow(egui::epaint::Shadow {
            offset: [0, 10],
            blur: 28,
            spread: 0,
            color: Color32::from_black_alpha(if qs_theme::pal().dark { 130 } else { 48 }),
        })
        .inner_margin(egui::Margin::same(qs_theme::space::LG as i8))
}

/// Elevated popover / dropdown menu frame (`radius::LG`, crisp rim, soft shadow).
pub fn popover_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(bg_card())
        .stroke(Stroke::new(1.0, border_hot()))
        .corner_radius(RADIUS_CARD)
        .shadow(egui::epaint::Shadow {
            offset: [0, 6],
            blur: 18,
            spread: 0,
            color: Color32::from_black_alpha(if qs_theme::pal().dark { 110 } else { 36 }),
        })
        .inner_margin(egui::Margin::same(6))
}

#[cfg(test)]
mod motion_tests {
    use super::reduce_motion_from;
    use std::ffi::OsStr;

    #[test]
    fn app_handoff_wins_and_its_absence_asks_the_system() {
        let unused = || panic!("the handoff must not consult the system");
        assert!(reduce_motion_from(Some(OsStr::new("1")), unused));
        assert!(!reduce_motion_from(Some(OsStr::new("0")), unused));
        assert!(reduce_motion_from(None, || true));
        assert!(!reduce_motion_from(None, || false));
    }
}
