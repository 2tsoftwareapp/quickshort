//! Selection toolbar: circular action buttons docked to whichever selection
//! edge has room — bottom -> top -> right -> left, falling back inside the
//! selection's bottom-right corner. Rendered straight into the softbuffer
//! surface via SDF primitives at physical resolution (crisp on HiDPI).

use crate::annotate::PALETTE;
use crate::sdf::{fill_cov, lerp_rgb, rrect_sdf, seg_sdf, stroke_cov, Canvas, Frost};
use qs_core::{Point, Rect};

/// The shared tool model — `Tool::Select/Pen/Arrow/Rect/Ellipse/
/// Highlighter/Text/Blur/Step` are the ones the overlay arms.
pub use qs_doc::Tool;

/// Terminal actions — leave the overlay with a result.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Save,
    Copy,
    Ocr,
    /// Publish the capture through an SSH tunnel and copy its link
    Share,
    /// Repeated captures of this rect while the user scrolls, stitched
    /// into one tall image
    Scroll,
    /// Screencast of this rect, piped to ffmpeg until stopped
    Record,
    /// Open the capture in the full editor, annotations kept editable
    Edit,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Item {
    Tool(Tool),
    Act(Action),
    Undo,
    Redo,
    /// Stroke size level 0..=2 — options row, shown while a tool is armed
    Size(u8),
    /// Palette index — options row
    Color(usize),
    /// Bold toggle — options row, only while the text tool is armed
    Bold,
    /// Font size preset index into annotate::TEXT_SIZES — text tool only
    FontSize(u8),
    /// Opens the second row with the less-used tools and actions
    More,
}

/// Lucide icon geometry for a tool glyph — the overlay's copy of the
/// tool→icon mapping (the editor keeps its own in `qs_editor::icons`;
/// both matches are total, so a new `Tool` variant fails to compile in
/// both places until each surface picks its glyph). `Step` returns an
/// empty path: its numbered badge is drawn procedurally (circle + digit),
/// not an icon path.
pub fn tool_icon(tool: Tool) -> &'static [qs_icons::StrokePath] {
    match tool {
        Tool::Select => qs_icons::MOUSE_POINTER_2,
        Tool::Pen => qs_icons::PENCIL,
        Tool::Fill => qs_icons::PAINT_BUCKET,
        Tool::SmartMove => qs_icons::MOVE,
        Tool::Highlighter => qs_icons::HIGHLIGHTER,
        Tool::Arrow => qs_icons::ARROW_UP_RIGHT,
        Tool::Line => qs_icons::LINE,
        Tool::Rect => qs_icons::SQUARE,
        Tool::Ellipse => qs_icons::CIRCLE,
        Tool::Eraser => qs_icons::ERASER,
        Tool::Stamp => qs_icons::STAMP,
        Tool::Spotlight => qs_icons::SUN,
        Tool::Magnify => qs_icons::ZOOM_IN,
        Tool::Text => qs_icons::TYPE,
        Tool::Callout => qs_icons::MESSAGE_SQUARE,
        Tool::Step => &[],
        Tool::Blur => qs_icons::PLUS,
        Tool::Crop => qs_icons::CROP,
        Tool::Cutout => qs_icons::SCISSORS,
        Tool::SelectRegion => qs_icons::SQUARE_DASHED,
        Tool::Triangle => qs_icons::TRIANGLE,
        Tool::Diamond => qs_icons::DIAMOND,
        Tool::Star => qs_icons::STAR,
        Tool::Hexagon => qs_icons::HEXAGON,
    }
}

/// Letter that arms the tool — the editor's letters (`Tool::key`) except
/// where they collide with this toolbar's own action keys: S/C/E are
/// Save/Copy/Edit here, so Step takes 'n' instead of 's'.
pub fn tool_from_key(ch: char) -> Option<Tool> {
    Some(match ch {
        'v' => Tool::Select,
        'p' => Tool::Pen,
        'a' => Tool::Arrow,
        'r' => Tool::Rect,
        'o' => Tool::Ellipse,
        'h' => Tool::Highlighter,
        't' => Tool::Text,
        'b' => Tool::Blur,
        'n' => Tool::Step,
        _ => return None,
    })
}

/// Everyday row: core tools | history | More, Edit, Done. Done (Copy) is
/// the highlighted primary — it copies and saves in one step. Ordered for
/// bug reports: box it, point at it, number the steps, note, blur.
const MAIN: &[Item] = &[
    Item::Tool(Tool::Rect),
    Item::Tool(Tool::Arrow),
    Item::Tool(Tool::Step),
    Item::Tool(Tool::Text),
    Item::Tool(Tool::Blur),
    Item::Tool(Tool::Select),
    Item::Undo,
    Item::Redo,
    Item::More,
    Item::Act(Action::Edit),
    Item::Act(Action::Copy),
];
/// MAIN indexes where the tools and the history groups end — dividers
const TOOLS_END: usize = 6;
const HISTORY_END: usize = 8;

/// Second row behind More: the remaining tools, then the special captures.
const MORE: &[Item] = &[
    Item::Tool(Tool::Pen),
    Item::Tool(Tool::Ellipse),
    Item::Tool(Tool::Highlighter),
    Item::Act(Action::Scroll),
    Item::Act(Action::Record),
    Item::Act(Action::Ocr),
    Item::Act(Action::Share),
];

const OPTS: &[Item] = &[
    Item::Size(0),
    Item::Size(1),
    Item::Size(2),
    Item::Color(0),
    Item::Color(1),
    Item::Color(2),
    Item::Color(3),
    Item::Color(4),
    Item::Color(5),
    Item::Color(6),
    Item::Color(7),
];

/// Done is a labeled pill in the horizontal dock, so "finish" reads at a glance.
const DONE_W: f64 = 64.0;
const DONE_LABEL: &str = "Done";
const DONE_PX: f64 = 13.0;
const R: f64 = 15.0; // button half-size (30×30px hit target)
const GAP: f64 = qs_theme::space::XS; // 4px grid between buttons
const PAD: f64 = 6.0; // dock inner padding
const EDGE_GAP: f64 = qs_theme::space::SM; // 8px between selection edge and dock
const STROKE: f64 = 1.6; // SF-Symbol-weight icon stroke, logical px
                         // macOS 26 HUD: round buttons in a dock whose corners are concentric with
                         // them (button radius + dock padding), so a one-row dock reads as a capsule.
const BTN_RAD: f64 = R;
const DOCK_RAD: f64 = R + PAD;

pub struct Toolbar {
    /// bounding box in virtual logical coords
    pub rect: Rect,
    /// button hit rects in logical coords — main row then options row
    pub buttons: Vec<(Item, Rect)>,
    pub hover: Option<usize>,
    /// currently armed drawing tool (highlighted + shows the options row)
    pub tool: Option<Tool>,
    /// More is open — the second row shows `MORE` instead of options
    pub more: bool,
    /// selected size level / palette index for the next stroke
    pub size: u8,
    pub color: usize,
    /// bold state for the text tool
    pub bold: bool,
    /// selected index into annotate::TEXT_SIZES for the text tool
    pub font_size: u8,
    /// whether Undo/Redo have something to pop (dims the buttons otherwise)
    pub can_undo: bool,
    pub has_redo: bool,
    /// active-chip color — the configured accent
    pub accent: u32,
}

impl Toolbar {
    /// `mr` = logical rect of the monitor holding the selection.
    /// `opts` shows the second row (size + color) when a tool is armed.
    pub fn new(sel: Rect, mr: Rect, opts: bool) -> Self {
        let mut tb = Self {
            rect: Rect::default(),
            buttons: Vec::new(),
            hover: None,
            tool: None,
            more: false,
            size: 1,
            color: 0,
            bold: false,
            font_size: crate::annotate::TEXT_SIZE_DEFAULT as u8,
            can_undo: false,
            has_redo: false,
            // deepened, not raw: active tool buttons and the Done pill
            // put white glyphs/labels on this — the presets are tuned
            // for vibrancy and white on them is 2.0-4.1:1 (fail AA)
            accent: qs_theme::accent_deep(),
        };
        tb.layout(sel, mr, opts);
        tb
    }

    /// Recompute rect + button slots — call when the options row toggles.
    pub fn layout(&mut self, sel: Rect, mr: Rect, opts: bool) {
        let d = R * 2.0;
        let n = MAIN.len() as f64;
        // the text tool swaps stroke sizes for real font sizes + a Bold
        // toggle; colors stay shared
        let opts_row: Vec<Item> = if self.more {
            MORE.to_vec()
        } else if self.tool == Some(Tool::Text) {
            (0..crate::annotate::TEXT_SIZES.len() as u8)
                .map(Item::FontSize)
                .chain([Item::Bold])
                .chain((0..PALETTE.len()).map(Item::Color))
                .collect()
        } else {
            OPTS.to_vec()
        };
        let on = opts_row.len() as f64;
        let second = opts || self.more;
        let rows = if second { 2.0 } else { 1.0 };
        // second row aligns under the main row, slightly narrower
        let row_w = |k: f64| PAD * 2.0 + k * d + (k - 1.0) * GAP;
        let on_eff = if second { on } else { 0.0 };
        let hh = PAD * 2.0 + rows * d + (rows - 1.0) * GAP * 0.5;
        let hw = (row_w(n) + DONE_W - d).max(row_w(on_eff));
        let (vw, vh) = (hh, row_w(n.max(on_eff)));
        let (sx0, sy0) = (sel.x as f64, sel.y as f64);
        let (sx1, sy1) = (sel.right() as f64, sel.bottom() as f64);
        let (mx0, my0) = (mr.x as f64, mr.y as f64);
        let (mx1, my1) = (mr.right() as f64, mr.bottom() as f64);
        let clamp = |v: f64, lo: f64, hi: f64| if lo <= hi { v.clamp(lo, hi) } else { hi };

        // (x, y, vertical, fits?)
        let candidates = [
            (
                clamp(sx1 - hw, mx0 + 2.0, mx1 - hw - 2.0),
                sy1 + EDGE_GAP,
                false,
                sy1 + EDGE_GAP + hh <= my1,
            ),
            (
                clamp(sx1 - hw, mx0 + 2.0, mx1 - hw - 2.0),
                sy0 - EDGE_GAP - hh,
                false,
                sy0 - EDGE_GAP - hh >= my0,
            ),
            (
                sx1 + EDGE_GAP,
                clamp(sy1 - vh, my0 + 2.0, my1 - vh - 2.0),
                true,
                sx1 + EDGE_GAP + vw <= mx1,
            ),
            (
                sx0 - EDGE_GAP - vw,
                clamp(sy1 - vh, my0 + 2.0, my1 - vh - 2.0),
                true,
                sx0 - EDGE_GAP - vw >= mx0,
            ),
            // inside bottom-right of the selection — always the fallback
            (
                clamp(sx1 - hw - EDGE_GAP, mx0 + 2.0, mx1 - hw - 2.0),
                clamp(sy1 - hh - EDGE_GAP, my0 + 2.0, my1 - hh - 2.0),
                false,
                true,
            ),
        ];

        let (x, y, vertical, _) = candidates.iter().find(|c| c.3).copied().unwrap();
        self.rect = Rect::new(
            x.round() as i32,
            y.round() as i32,
            (if vertical { vw } else { hw }).round() as u32,
            (if vertical { vh } else { hh }).round() as u32,
        );
        let row_step = d + GAP * 0.5;
        let place = |items: &[Item], second: bool, buttons: &mut Vec<(Item, Rect)>| {
            for (i, it) in items.iter().enumerate() {
                let off = PAD + i as f64 * (d + GAP);
                let off2 = PAD + if second { row_step } else { 0.0 };
                let r = if vertical {
                    Rect::new(
                        self.rect.x + off2.round() as i32,
                        self.rect.y + off.round() as i32,
                        d as u32,
                        d as u32,
                    )
                } else {
                    let w = if *it == Item::Act(Action::Copy) {
                        DONE_W
                    } else {
                        d
                    };
                    Rect::new(
                        self.rect.x + off.round() as i32,
                        self.rect.y + off2.round() as i32,
                        w as u32,
                        d as u32,
                    )
                };
                buttons.push((*it, r));
            }
        };
        self.buttons.clear();
        place(MAIN, false, &mut self.buttons);
        if second {
            place(&opts_row, true, &mut self.buttons);
        }
    }

    /// Index of the button under `p`, or `None`.
    pub fn hit(&self, p: Point) -> Option<usize> {
        self.buttons
            .iter()
            .position(|(_, r)| p.x >= r.x && p.x < r.right() && p.y >= r.y && p.y < r.bottom())
    }

    /// `p` inside the toolbar box (incl. padding) — clicks there should not
    /// start a new selection.
    pub fn contains(&self, p: Point) -> bool {
        let r = &self.rect;
        p.x >= r.x && p.x < r.right() && p.y >= r.y && p.y < r.bottom()
    }

    /// Paint unified Liquid Glass dock + buttons into the physical surface.
    pub fn paint(
        &self,
        buf: &mut [u32],
        sw: usize,
        sh: usize,
        vrect: Rect,
        scale: f64,
        alpha: f64,
    ) {
        let dock_x = self.rect.x as f64 - vrect.x as f64;
        let dock_y = self.rect.y as f64 - vrect.y as f64;
        let dock_w = self.rect.w as f64;
        let dock_h = self.rect.h as f64;
        let frost = capture_frost(buf, sw, sh, (dock_x, dock_y, dock_w, dock_h), scale);
        let mut cv = Canvas::new(buf, sw, sh, scale);
        cv.alpha = alpha;
        paint_dock(&mut cv, dock_x, dock_y, dock_w, dock_h, Some(&frost));

        // Subtle vertical dividers between Tools | History | Actions (horizontal layout)
        if dock_w >= dock_h && self.buttons.len() >= MAIN.len() {
            for split_idx in [TOOLS_END, HISTORY_END] {
                let prev = self.buttons[split_idx - 1].1;
                let next = self.buttons[split_idx].1;
                let lx = (prev.right() as f64 + next.x as f64) * 0.5 - vrect.x as f64;
                let ly0 = prev.y as f64 + 5.0 - vrect.y as f64;
                let ly1 = prev.bottom() as f64 - 5.0 - vrect.y as f64;
                let px = (lx * scale).round() as i32;
                for py in (ly0 * scale) as i32..=(ly1 * scale) as i32 {
                    cv.blend(px, py, qs_theme::pal().border, 0.85);
                }
            }
        }

        for (i, (item, r)) in self.buttons.iter().enumerate() {
            let cx = (r.x as f64 + r.w as f64 / 2.0 - vrect.x as f64) * scale;
            let cy = (r.y as f64 + r.h as f64 / 2.0 - vrect.y as f64) * scale;
            let is_primary = matches!(item, Item::Act(Action::Copy));
            let active = matches!(item, Item::Tool(t) if self.tool == Some(*t))
                || matches!(item, Item::Size(s) if self.size == *s)
                || matches!(item, Item::Color(c) if self.color == *c)
                || matches!(item, Item::FontSize(s) if self.font_size == *s)
                || matches!(item, Item::Bold) && self.bold
                || matches!(item, Item::More)
                    && (self.more || self.tool.is_some_and(|t| MORE.contains(&Item::Tool(t))))
                || is_primary;
            let enabled = match item {
                Item::Undo => self.can_undo,
                Item::Redo => self.has_redo,
                _ => true,
            };
            if is_primary && r.w > r.h {
                paint_done(&mut cv, *r, vrect, self.hover == Some(i), self.accent);
                continue;
            }
            paint_button(
                &mut cv,
                cx,
                cy,
                R * scale,
                self.hover == Some(i),
                active,
                enabled,
                *item,
                self.accent,
            );
        }
    }
}

/// The labeled primary: accent pill with "Done".
fn paint_done(cv: &mut Canvas, r: Rect, vrect: Rect, hovered: bool, accent: u32) {
    let s = cv.scale;
    let p = qs_theme::pal();
    let (hw, hh) = (r.w as f64 * 0.5, r.h as f64 * 0.5);
    let cx = r.x as f64 + hw - vrect.x as f64;
    let cy = r.y as f64 + hh - vrect.y as f64;
    let (x0, y0) = (((cx - hw - 1.0) * s) as i32, ((cy - hh - 1.0) * s) as i32);
    let (x1, y1) = (((cx + hw + 1.0) * s) as i32, ((cy + hh + 1.0) * s) as i32);
    for py in y0..=y1 {
        for px in x0..=x1 {
            let (lx, ly) = ((px as f64 + 0.5) / s, (py as f64 + 0.5) / s);
            let a = fill_cov(rrect_sdf(lx, ly, cx, cy, hw, hh, BTN_RAD), s);
            if a > 0.0 {
                cv.blend(px, py, accent, a);
                if hovered {
                    cv.blend(px, py, p.shadow, a * 0.12);
                }
            }
        }
    }
    label(cv, r, vrect, DONE_LABEL, DONE_PX, true, p.on_accent);
}

/// Centered text inside logical rect `r`.
/// Tabular-digit label for live numeric readouts — same centering as
/// `label`, but digit widths are fixed so resizing readouts don't jitter.
fn label_tnum(cv: &mut Canvas, r: Rect, vrect: Rect, text: &str, px: f64, bold: bool, rgb: u32) {
    let scale = cv.scale;
    let (w, h) = crate::annotate::text_extent_tnum(text, px, bold);
    let pos = Point::new(
        (r.x as f64 + (r.w as f64 - w) * 0.5).round() as i32,
        (r.y as f64 + (r.h as f64 - h) * 0.5).round() as i32,
    );
    crate::annotate::render_text_tnum(cv, pos, text, px, bold, rgb, vrect, scale);
}

fn label(cv: &mut Canvas, r: Rect, vrect: Rect, text: &str, px: f64, bold: bool, rgb: u32) {
    let scale = cv.scale;
    let (w, h) = crate::annotate::text_extent(text, px, bold);
    let pos = Point::new(
        (r.x as f64 + (r.w as f64 - w) * 0.5).round() as i32,
        (r.y as f64 + (r.h as f64 - h) * 0.5).round() as i32,
    );
    crate::annotate::Annotation::Text {
        pos,
        text: text.to_string(),
        px,
        bold,
        rgb,
    }
    .render_phys(cv, vrect, scale);
}

/// Name and key of a toolbar button, for the hover tooltip — the icons alone
/// are not self-explanatory (the "+" is Blur, for one).
pub fn item_tooltip(item: Item) -> Option<String> {
    Some(match item {
        Item::Tool(t) => format!("{} ({})", qs_core::i18n::tr(t.label()), t.key().to_uppercase()),
        Item::Act(a) => qs_core::i18n::tr(match a {
            Action::Save => "Save (\u{2318}S)",
            Action::Copy => "Done: copy and save (Enter)",
            Action::Ocr => "Copy text (\u{2318}T)",
            Action::Share => "Share as a link (\u{2318}K)",
            Action::Scroll => "Scrolling capture (\u{2318}G)",
            Action::Record => "Record this region (\u{2318}R)",
            Action::Edit => "Open in editor (\u{2318}E)",
        })
        .to_string(),
        Item::Undo => qs_core::i18n::tr("Undo (\u{2318}Z)").into(),
        Item::Redo => qs_core::i18n::tr("Redo (\u{21e7}\u{2318}Z)").into(),
        Item::More => qs_core::i18n::tr("More tools").into(),
        Item::Bold => qs_core::i18n::tr("Bold").into(),
        Item::Size(_) | Item::Color(_) | Item::FontSize(_) => return None,
    })
}

/// First-run style hint shown before a selection exists, centered near the
/// top of the monitor `vrect`.
pub fn paint_hint(
    buf: &mut [u32],
    sw: usize,
    sh: usize,
    vrect: Rect,
    scale: f64,
    text: &str,
    alpha: f64,
) {
    let px = 14.0;
    let (w, h) = crate::annotate::text_extent(text, px, false);
    let (bw, bh) = (w + 32.0, h + 16.0);
    let r = Rect::new(
        (vrect.x as f64 + (vrect.w as f64 - bw) * 0.5).round() as i32,
        vrect.y + 40,
        bw.round() as u32,
        bh.round() as u32,
    );
    let (fx, fy, fw, fh) = (
        (r.x - vrect.x) as f64,
        (r.y - vrect.y) as f64,
        r.w as f64,
        r.h as f64,
    );
    let frost = capture_frost(buf, sw, sh, (fx, fy, fw, fh), scale);
    let mut cv = Canvas::new(buf, sw, sh, scale);
    cv.alpha = alpha;
    paint_dock(&mut cv, fx, fy, fw, fh, Some(&frost));
    label(&mut cv, r, vrect, text, px, false, qs_theme::pal().fg);
}

/// Small dock holding `text`, its top-left at the virtual logical point
/// `at`, pushed back inside `vrect` so it never leaves the monitor.
#[allow(clippy::too_many_arguments)]
pub fn paint_badge(
    buf: &mut [u32],
    sw: usize,
    sh: usize,
    vrect: Rect,
    scale: f64,
    at: Point,
    text: &str,
    alpha: f64,
) {
    let px = 12.0;
    let (w, h) = crate::annotate::text_extent_tnum(text, px, false);
    let (bw, bh) = ((w + 20.0).round() as i32, (h + 10.0).round() as i32);
    let x = at.x.min(vrect.right() - bw - 4).max(vrect.x + 4);
    let y = at.y.min(vrect.bottom() - bh - 4).max(vrect.y + 4);
    let r = Rect::new(x, y, bw as u32, bh as u32);
    let (fx, fy, fw, fh) = (
        (r.x - vrect.x) as f64,
        (r.y - vrect.y) as f64,
        r.w as f64,
        r.h as f64,
    );
    let frost = capture_frost(buf, sw, sh, (fx, fy, fw, fh), scale);
    let mut cv = Canvas::new(buf, sw, sh, scale);
    cv.alpha = alpha;
    paint_dock(&mut cv, fx, fy, fw, fh, Some(&frost));
    label_tnum(&mut cv, r, vrect, text, px, false, qs_theme::pal().fg);
}

/// Sizes offered by the size bar, logical px — the units the whole
/// overlay works in. On a HiDPI monitor the saved image is scale x larger;
/// that is documented rather than corrected because a selection can span
/// monitors with different scales.
pub const PRESETS: &[(i32, i32)] = &[(1280, 720), (1920, 1080), (1080, 1080), (1080, 1920)];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SegKind {
    /// read-only current size display (or the type-in readout)
    Current,
    /// apply this exact size
    Size(i32, i32),
    /// open the type-in entry
    Custom,
}

/// One-row pill docked above the selection: current size, presets, the
/// last used size, Custom…. While the type-in entry is live it collapses
/// to the single input readout. Hit rects are virtual logical coords,
/// baked by `layout` so clicks and pixels never disagree.
pub struct SizeBar {
    pub rect: Rect,
    pub segs: Vec<(SegKind, Rect, String)>,
    pub hover: Option<usize>,
}

const SB_H: f64 = 26.0;
const SB_PADX: f64 = 10.0;
const SB_GAP: f64 = 2.0;
const SB_PX: f64 = 11.5;
const SB_EDGE: f64 = 8.0;

impl SizeBar {
    /// `input` is the live type-in state (width digits, height digits,
    /// on_height) — the bar then shows just the digits being typed.
    /// `last` is the size of the previous finished capture, offered as a
    /// one-click preset when it isn't already one.
    pub fn layout(
        sel: Rect,
        mr: Rect,
        input: Option<&(String, String, bool)>,
        last: Option<(i32, i32)>,
    ) -> Self {
        let mut items: Vec<(SegKind, String)> = Vec::new();
        if let Some((w, h, on_h)) = input {
            // caret after the field being edited
            let text = if *on_h {
                format!("{w}\u{d7}{h}\u{2579}")
            } else {
                format!("{w}\u{2579}\u{d7}{h}")
            };
            items.push((
                SegKind::Current,
                format!("{text}   Enter applies, Esc cancels"),
            ));
        } else {
            items.push((SegKind::Current, format!("{}\u{d7}{}", sel.w, sel.h)));
            let mut sizes: Vec<(i32, i32)> = PRESETS.to_vec();
            let last_is_new = last.is_some_and(|l| !sizes.contains(&l));
            if let Some(l) = last.filter(|l| !sizes.contains(l)) {
                sizes.push(l);
            }
            for (idx, (w, h)) in sizes.iter().enumerate() {
                let label = if last_is_new && idx == sizes.len() - 1 {
                    format!("\u{21ba} {w}\u{d7}{h}")
                } else {
                    format!("{w}\u{d7}{h}")
                };
                items.push((SegKind::Size(*w, *h), label));
            }
            items.push((SegKind::Custom, "Custom\u{2026}".into()));
        }
        // measure, then center the row on the selection, on the monitor
        let widths: Vec<f64> = items
            .iter()
            .map(|(_, t)| crate::annotate::text_extent_tnum(t, SB_PX, false).0 + 2.0 * SB_PADX)
            .collect();
        let total = widths.iter().sum::<f64>() + SB_GAP * (widths.len() as f64 - 1.0).max(0.0);
        let cx = sel.x as f64 + sel.w as f64 * 0.5;
        let x0 = (cx - total * 0.5).round().clamp(
            mr.x as f64 + 4.0,
            (mr.right() as f64 - total - 4.0).max(mr.x as f64 + 4.0),
        );
        // above the selection, flipping inside its top edge when the
        // monitor leaves no room
        let y = if sel.y as f64 - SB_EDGE - SB_H >= mr.y as f64 {
            sel.y as f64 - SB_EDGE - SB_H
        } else {
            sel.y as f64 + SB_EDGE
        };
        let mut segs = Vec::new();
        let mut x = x0;
        for ((kind, text), w) in items.into_iter().zip(widths) {
            segs.push((
                kind,
                Rect::new(x as i32, y as i32, w as u32, SB_H as u32),
                text,
            ));
            x += w + SB_GAP;
        }
        Self {
            rect: Rect::new(x0 as i32, y as i32, total as u32, SB_H as u32),
            segs,
            hover: None,
        }
    }

    /// Segment index at `p` — drives both hit testing and hover.
    pub fn seg_at(&self, p: Point) -> Option<usize> {
        self.segs
            .iter()
            .position(|(_, r, _)| p.x >= r.x && p.x < r.right() && p.y >= r.y && p.y < r.bottom())
    }

    /// Clickable segment at `p` — the size readout itself is inert.
    pub fn hit(&self, p: Point) -> Option<SegKind> {
        self.seg_at(p)
            .map(|i| self.segs[i].0)
            .filter(|k| !matches!(k, SegKind::Current))
    }

    pub fn contains(&self, p: Point) -> bool {
        let r = self.rect;
        p.x >= r.x && p.x < r.right() && p.y >= r.y && p.y < r.bottom()
    }

    pub fn paint(
        &self,
        buf: &mut [u32],
        sw: usize,
        sh: usize,
        vrect: Rect,
        scale: f64,
        alpha: f64,
    ) {
        let (fx, fy) = (
            (self.rect.x - vrect.x) as f64,
            (self.rect.y - vrect.y) as f64,
        );
        let (fw, fh) = (self.rect.w as f64, self.rect.h as f64);
        let frost = capture_frost(buf, sw, sh, (fx, fy, fw, fh), scale);
        let mut cv = Canvas::new(buf, sw, sh, scale);
        cv.alpha = alpha;
        paint_dock(&mut cv, fx, fy, fw, fh, Some(&frost));
        let p = qs_theme::pal();
        for (i, (kind, r, text)) in self.segs.iter().enumerate() {
            if self.hover == Some(i) && !matches!(kind, SegKind::Current) {
                // hover wash behind the segment label
                let (hx, hy) = ((r.x - vrect.x) as f64, (r.y - vrect.y) as f64);
                let (hw, hh) = (r.w as f64, r.h as f64);
                let x0 = (hx * scale).floor() as i32;
                let y0 = (hy * scale).floor() as i32;
                let x1 = ((hx + hw) * scale).ceil() as i32;
                let y1 = ((hy + hh) * scale).ceil() as i32;
                for py in y0..y1 {
                    for px in x0..x1 {
                        let lx = (px as f64 + 0.5) / scale;
                        let ly = (py as f64 + 0.5) / scale;
                        let d = rrect_sdf(
                            lx,
                            ly,
                            hx + hw * 0.5,
                            hy + hh * 0.5,
                            hw * 0.5,
                            hh * 0.5,
                            8.0,
                        );
                        let cov = fill_cov(d, scale);
                        if cov > 0.0 {
                            cv.blend(px, py, p.control, cov * 0.8);
                        }
                    }
                }
            }
            let col = match kind {
                SegKind::Current => p.fg,
                _ => p.fg,
            };
            label_tnum(&mut cv, *r, vrect, text, SB_PX, false, col);
        }
    }
}

/// Clamp `w`/`h` into `bounds` and center the result on `center`, pushed
/// back inside the canvas on every side.
pub fn fit_size(center: Point, w: i32, h: i32, bounds: Rect) -> Rect {
    let w = w.clamp(8, (bounds.w as i32).max(8));
    let h = h.clamp(8, (bounds.h as i32).max(8));
    let x = (center.x - w / 2).clamp(bounds.x, (bounds.right() - w).max(bounds.x));
    let y = (center.y - h / 2).clamp(bounds.y, (bounds.bottom() - h).max(bounds.y));
    Rect::new(x, y, w as u32, h as u32)
}

/// "1280","720" -> Some((1280, 720)); empty or non-positive is no size.
pub fn parse_size(w: &str, h: &str) -> Option<(i32, i32)> {
    let w = w.parse().ok()?;
    let h = h.parse().ok()?;
    (w > 0 && h > 0).then_some((w, h))
}

/// Paint the unified Apple Liquid Glass floating dock behind all toolbar items.
/// Snapshot the backdrop under a dock rect for the frosted fill —
/// the window buffer at this point holds exactly what the panel floats
/// over (dimmed frame, bright selection, annotations), so the blur is
/// truthful. Falls back to flat fill when the rect is offscreen.
fn capture_frost(buf: &[u32], sw: usize, sh: usize, r: (f64, f64, f64, f64), scale: f64) -> Frost {
    Frost::capture(buf, sw, sh, r, scale)
}

fn paint_dock(cv: &mut Canvas, x: f64, y: f64, w: f64, h: f64, frost: Option<&Frost>) {
    let s = cv.scale;
    let p = qs_theme::pal();
    use std::sync::atomic::Ordering;
    // Reduce Transparency: the glass becomes its solid fallback — the
    // frosted sample is exactly what the user asked the system to hide
    let frost = if crate::REDUCE_TRANSPARENCY.load(Ordering::Relaxed) {
        None
    } else {
        frost
    };
    // Increase Contrast: hairlines double, matching how AppKit thickens
    // its separators under the same setting
    let hairline = if crate::INCREASE_CONTRAST.load(Ordering::Relaxed) {
        2.0
    } else {
        1.0
    };
    // how much tint flattens the frosted backdrop: enough that white text
    // keeps its contrast on any content, little enough that hue and
    // brightness shifts behind the panel still read through the glass
    let tint = if p.dark { 0.45 } else { 0.30 };
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let hw = w * 0.5;
    let hh = h * 0.5;
    let sh_pad = 12.0;
    let x0 = ((x - sh_pad) * s).floor() as i32;
    let y0 = ((y - sh_pad) * s).floor() as i32;
    let x1 = ((x + w + sh_pad) * s).ceil() as i32;
    let y1 = ((y + h + sh_pad) * s).ceil() as i32;
    let sh_alpha = if p.dark { 0.42 } else { 0.16 };

    for py in y0..=y1 {
        for px in x0..=x1 {
            let lx = (px as f64 + 0.5) / s;
            let ly = (py as f64 + 0.5) / s;
            // Smooth ambient + key drop shadow
            let sd = rrect_sdf(lx, ly, cx, cy + 3.0, hw, hh, DOCK_RAD);
            if sd > 0.0 && sd < sh_pad {
                let t = 1.0 - sd / sh_pad;
                cv.blend(px, py, p.shadow, sh_alpha * t * t);
            }
            // Dock surface + 1px hairline border
            let d = rrect_sdf(lx, ly, cx, cy, hw, hh, DOCK_RAD);
            let cov = fill_cov(d, s);
            if cov > 0.0 {
                let fill = frost
                    .and_then(|f| f.sample(px as f64, py as f64))
                    .map(|f| lerp_rgb(f, p.popover, tint))
                    .unwrap_or(p.popover);
                cv.blend(px, py, fill, cov * 0.96);
            }
            let bc = stroke_cov(d, hairline, s);
            if bc > 0.0 {
                cv.blend(px, py, p.popover_border, bc);
            }
            // Subtle top specular highlight
            if ly >= y + 0.5 && ly <= y + 1.5 && lx >= x + DOCK_RAD && lx <= x + w - DOCK_RAD {
                let spec_a = if p.dark { 0.10 } else { 0.72 };
                cv.blend(px, py, p.on_accent, spec_a);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_button(
    cv: &mut Canvas,
    cx: f64,
    cy: f64,
    rad: f64,
    hovered: bool,
    active: bool,
    enabled: bool,
    item: Item,
    accent: u32,
) {
    let scale = cv.scale;
    let p = qs_theme::pal();
    let pad = (STROKE * scale).ceil() as i32 + 2;
    let r = rad.ceil() as i32 + pad;
    let half = rad / scale;
    let has_fill = active || hovered;
    let bg = if active {
        accent
    } else if hovered {
        p.control
    } else {
        p.popover
    };
    let fg_col = if active { p.on_accent } else { p.fg };
    let fg_a = if enabled { 1.0 } else { 0.32 };
    for y in (cy as i32 - r)..=(cy as i32 + r) {
        for x in (cx as i32 - r)..=(cx as i32 + r) {
            let px = x as f64 + 0.5 - cx;
            let py = y as f64 + 0.5 - cy;
            let (lx, ly) = (px / scale, py / scale);
            if has_fill {
                let d = rrect_sdf(lx, ly, 0.0, 0.0, half, half, BTN_RAD);
                let a = fill_cov(d, scale);
                if a > 0.0 {
                    cv.blend(x, y, bg, a);
                }
            }
            draw_icon(cv, x, y, lx, ly, scale, bg, fg_col, fg_a, item);
        }
    }
}

/// Exact box-filter area average of an `n×n` coverage mask over the pixel
/// footprint `[u - half, u + half] × [v - half, v + half]`.
fn sample_mask_box(m: &[f32], n: usize, u: f64, v: f64, half: f64) -> f64 {
    let nf = n as f64;
    let u0 = u - half;
    let u1 = u + half;
    let v0 = v - half;
    let v1 = v + half;
    let area = (u1 - u0) * (v1 - v0);
    if area <= 0.0 || u1 <= 0.0 || v1 <= 0.0 || u0 >= nf || v0 >= nf {
        return 0.0;
    }
    let ix0 = (u0.floor() as i32).max(0);
    let ix1 = (u1.ceil() as i32).min(n as i32);
    let iy0 = (v0.floor() as i32).max(0);
    let iy1 = (v1.ceil() as i32).min(n as i32);
    let mut sum = 0.0;
    for iy in iy0..iy1 {
        let wy = (v1.min((iy + 1) as f64) - v0.max(iy as f64)).max(0.0);
        if wy <= 0.0 {
            continue;
        }
        let row = iy as usize * n;
        for ix in ix0..ix1 {
            let wx = (u1.min((ix + 1) as f64) - u0.max(ix as f64)).max(0.0);
            sum += m[row + ix as usize] as f64 * (wx * wy);
        }
    }
    (sum / area).clamp(0.0, 1.0)
}

/// Coverage of `qs_icons` stroke-path geometry at logical point (lx, ly).
/// The 24×24 icon grid maps to the ±8px button box — the same glyph the
/// editor's egui painter draws.
fn icon_cov(paths: &[qs_icons::StrokePath], lx: f64, ly: f64, scale: f64) -> f64 {
    let k = 16.0 / qs_icons::VIEWBOX as f64;
    let mut cov = 0.0f64;
    for sp in paths {
        let n = sp.pts.len();
        if n < 2 {
            continue;
        }
        let map = |i: usize| {
            let p = sp.pts[i];
            ((p.0 as f64 - 12.0) * k, (p.1 as f64 - 12.0) * k)
        };
        let mut d = f64::INFINITY;
        let segs = if sp.closed || sp.fill { n } else { n - 1 };
        for i in 0..segs {
            let a = map(i);
            let b = map((i + 1) % n);
            d = d.min(seg_sdf(lx, ly, a.0, a.1, b.0, b.1));
        }
        let a = if sp.fill {
            let (ix, iy) = ((lx / k + 12.0) as f32, (ly / k + 12.0) as f32);
            let sd = if qs_icons::inside(sp.pts, ix, iy) {
                -d
            } else {
                d
            };
            fill_cov(sd, scale)
        } else {
            stroke_cov(d, STROKE, scale)
        };
        cov = cov.max(a);
    }
    cov
}

/// Icon stroke/fill for one toolbar item at logical point (lx, ly).
#[allow(clippy::too_many_arguments)]
fn draw_icon(
    cv: &mut Canvas,
    x: i32,
    y: i32,
    lx: f64,
    ly: f64,
    scale: f64,
    _bg: u32,
    fg_col: u32,
    fg_a: f64,
    item: Item,
) {
    // Shared Lucide geometry where it exists — identical to the editor's
    // glyphs. Step's badge, the option swatches and the capture actions
    // keep bespoke shapes below.
    let paths: &[qs_icons::StrokePath] = match item {
        Item::Tool(t) => tool_icon(t),
        Item::Undo => qs_icons::UNDO_2,
        Item::Redo => qs_icons::REDO_2,
        Item::Act(Action::Copy) => qs_icons::COPY,
        Item::Act(Action::Save) => qs_icons::SAVE,
        _ => &[],
    };
    if !paths.is_empty() {
        let a = icon_cov(paths, lx, ly, scale) * fg_a;
        if a > 0.0 {
            cv.blend(x, y, fg_col, a);
        }
        return;
    }
    let stroke = |d: f64, w: f64| stroke_cov(d, w, scale);
    match item {
        Item::Tool(Tool::Step) => {
            // circle with a "1" inside
            let d = lx.hypot(ly) - 7.0;
            let ring = stroke_cov(d, STROKE, scale);
            let m = crate::annotate::label_mask("1", true);
            let n = crate::annotate::ICON_MASK_N;
            let u = (lx * 1.7 + 8.0) / 16.0 * n as f64;
            let v = (ly * 1.7 + 8.0) / 16.0 * n as f64;
            let half = (0.5 * 1.7 / scale) / 16.0 * n as f64;
            let g = sample_mask_box(m, n, u, v, half);
            let a = ring.max(g) * fg_a;
            if a > 0.0 {
                cv.blend(x, y, fg_col, a);
            }
        }
        Item::Bold | Item::FontSize(_) => {
            // real font glyphs — area-averaged from the 56×56 coverage mask
            // so thin strokes never drop out on 1x (1080p) displays.
            let (lbl, b) = match item {
                Item::Bold => ("B", true),
                Item::FontSize(i) => (crate::annotate::TEXT_LABELS[i as usize], false),
                _ => unreachable!(),
            };
            let m = crate::annotate::label_mask(lbl, b);
            let n = crate::annotate::ICON_MASK_N;
            let u = (lx + 8.0) / 16.0 * n as f64;
            let v = (ly + 8.0) / 16.0 * n as f64;
            let half = (0.5 / scale) / 16.0 * n as f64;
            let cov = sample_mask_box(m, n, u, v, half);
            // Gentle gamma lift keeps 1px strokes crisp against both light and
            // accent-blue pills without blooming.
            let a = if cov > 0.0 {
                cov.powf(0.85) * fg_a
            } else {
                0.0
            };
            if a > 0.0 {
                cv.blend(x, y, fg_col, a);
            }
        }
        Item::More => {
            // ⋯ three dots
            let d = (lx + 4.5)
                .hypot(ly)
                .min(lx.hypot(ly))
                .min((lx - 4.5).hypot(ly))
                - 1.5;
            let a = fill_cov(d, scale) * fg_a;
            if a > 0.0 {
                cv.blend(x, y, fg_col, a);
            }
        }
        Item::Size(s) => {
            // filled disc, radius grows with the level
            let r = [1.8, 3.0, 4.6][s as usize];
            let d = lx.hypot(ly) - r;
            let a = fill_cov(d, scale) * fg_a;
            if a > 0.0 {
                cv.blend(x, y, fg_col, a);
            }
        }
        Item::Color(c) => {
            // filled swatch disc in the palette color
            let d = lx.hypot(ly) - 6.0;
            let a = fill_cov(d, scale) * fg_a;
            if a > 0.0 {
                cv.blend(x, y, PALETTE[c], a);
            }
            // hairline ring so white/black swatches stay visible on either bar
            let ring = stroke(d, 1.0) * fg_a * 0.35;
            if ring > 0.0 {
                cv.blend(x, y, fg_col, ring);
            }
        }
        Item::Act(Action::Ocr) => {
            // paragraph: left-aligned lines, last one shorter
            let d = seg_sdf(lx, ly, -5.75, -4.5, 4.5, -4.5)
                .min(seg_sdf(lx, ly, -5.75, 0.0, 5.75, 0.0))
                .min(seg_sdf(lx, ly, -5.75, 4.5, 1.5, 4.5));
            let a = stroke(d, STROKE) * fg_a;
            if a > 0.0 {
                cv.blend(x, y, fg_col, a);
            }
        }
        Item::Act(Action::Share) => {
            // share: open-top box + arrow rising out of it
            let d = seg_sdf(lx, ly, -5.0, -1.0, -5.0, 5.5)
                .min(seg_sdf(lx, ly, -5.0, 5.5, 5.0, 5.5))
                .min(seg_sdf(lx, ly, 5.0, 5.5, 5.0, -1.0))
                .min(seg_sdf(lx, ly, 0.0, -6.5, 0.0, 0.5))
                .min(seg_sdf(lx, ly, 0.0, -6.5, -3.0, -3.5))
                .min(seg_sdf(lx, ly, 0.0, -6.5, 3.0, -3.5));
            let a = stroke(d, STROKE) * fg_a;
            if a > 0.0 {
                cv.blend(x, y, fg_col, a);
            }
        }
        Item::Act(Action::Scroll) => {
            // tall page outline + down chevron inside
            let d_page = rrect_sdf(lx, ly, 0.0, 0.0, 4.0, 5.5, 1.2);
            let d_arrow = seg_sdf(lx, ly, 0.0, -2.5, 0.0, 2.5)
                .min(seg_sdf(lx, ly, -2.2, 0.3, 0.0, 2.5))
                .min(seg_sdf(lx, ly, 2.2, 0.3, 0.0, 2.5));
            let a = stroke(d_page, STROKE).max(stroke(d_arrow, STROKE)) * fg_a;
            if a > 0.0 {
                cv.blend(x, y, fg_col, a);
            }
        }
        Item::Act(Action::Record) => {
            // video camera: body rect + lens wedge on the right
            let d_body = rrect_sdf(lx, ly, -1.2, 0.0, 4.8, 3.6, 1.4);
            let d_lens = seg_sdf(lx, ly, 3.8, -2.4, 6.4, -3.6)
                .min(seg_sdf(lx, ly, 6.4, -3.6, 6.4, 3.6))
                .min(seg_sdf(lx, ly, 6.4, 3.6, 3.8, 2.4));
            let a = stroke(d_body.min(d_lens), STROKE) * fg_a;
            if a > 0.0 {
                cv.blend(x, y, fg_col, a);
            }
        }
        Item::Act(Action::Edit) => {
            // "open in editor": page frame with a pencil leaving its
            // top-right corner — the frame is cut where the pencil crosses
            let d_frame = rrect_sdf(lx, ly, -1.0, 1.0, 4.6, 4.6, 1.4);
            let d_pen = seg_sdf(lx, ly, -2.4, 2.4, 4.4, -4.4);
            let halo = fill_cov(d_pen - 2.6, scale);
            let a = (stroke(d_frame, STROKE) * (1.0 - halo)).max(stroke(d_pen, 2.2)) * fg_a;
            if a > 0.0 {
                cv.blend(x, y, fg_col, a);
            }
        }
        // every other item already painted via its shared `qs_icons` path
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sel() -> (Rect, Rect) {
        (Rect::new(200, 200, 400, 300), Rect::new(0, 0, 1920, 1080))
    }

    #[test]
    fn main_row_ends_with_more_edit_done() {
        let (s, m) = sel();
        let tb = Toolbar::new(s, m, false);
        let items: Vec<Item> = tb.buttons.iter().map(|b| b.0).collect();
        assert_eq!(items, MAIN);
        assert_eq!(items[TOOLS_END], Item::Undo);
        assert_eq!(items[HISTORY_END], Item::More);
        assert_eq!(items.last(), Some(&Item::Act(Action::Copy)));
    }

    #[test]
    fn more_swaps_the_second_row() {
        let (s, m) = sel();
        let mut tb = Toolbar::new(s, m, false);
        tb.tool = Some(Tool::Arrow);
        tb.layout(s, m, true);
        assert!(tb.buttons.iter().any(|b| matches!(b.0, Item::Color(_))));
        tb.more = true;
        tb.layout(s, m, true);
        let second: Vec<Item> = tb.buttons[MAIN.len()..].iter().map(|b| b.0).collect();
        assert_eq!(second, MORE);
        // every action and tool stays reachable from one of the two rows
        for a in [
            Action::Save,
            Action::Edit,
            Action::Copy,
            Action::Scroll,
            Action::Record,
            Action::Ocr,
            Action::Share,
        ] {
            if a == Action::Save {
                continue; // keyboard only — Done already saves
            }
            assert!(
                MAIN.contains(&Item::Act(a)) || MORE.contains(&Item::Act(a)),
                "{a:?}"
            );
        }
    }

    #[test]
    fn main_row_leads_with_bug_report_tools() {
        assert_eq!(MAIN[0], Item::Tool(Tool::Rect));
        assert!(MAIN[..TOOLS_END].contains(&Item::Tool(Tool::Step)));
        assert!(MORE.contains(&Item::Tool(Tool::Highlighter)));
    }

    #[test]
    fn done_is_a_wide_pill_inside_the_dock() {
        let (s, m) = sel();
        let tb = Toolbar::new(s, m, false);
        let (item, r) = *tb.buttons.last().unwrap();
        assert_eq!(item, Item::Act(Action::Copy));
        assert_eq!(r.w, DONE_W as u32);
        assert!(r.right() <= tb.rect.right());
        assert!(tb.hit(Point::new(r.right() - 2, r.y + 4)).is_some());
    }

    #[test]
    fn tool_letters_match_the_editor() {
        assert_eq!(tool_from_key('a'), Some(Tool::Arrow));
        assert_eq!(tool_from_key('h'), Some(Tool::Highlighter));
        assert_eq!(tool_from_key('b'), Some(Tool::Blur));
        assert_eq!(tool_from_key('n'), Some(Tool::Step));
        assert_eq!(tool_from_key('s'), None);
        assert_eq!(tool_from_key('c'), None);
        // shared `Tool::key` agrees except where overlay actions collide
        for t in [
            Tool::Select,
            Tool::Pen,
            Tool::Arrow,
            Tool::Rect,
            Tool::Ellipse,
            Tool::Highlighter,
            Tool::Text,
            Tool::Blur,
        ] {
            assert_eq!(tool_from_key(t.key()), Some(t));
        }
    }

    fn bounds() -> Rect {
        Rect::new(0, 0, 1920, 1080)
    }

    #[test]
    fn fit_size_centers_on_the_anchor() {
        let r = fit_size(Point::new(960, 540), 1280, 720, bounds());
        assert_eq!((r.w, r.h), (1280, 720));
        assert_eq!(r.x + r.w as i32 / 2, 960);
        assert_eq!(r.y + r.h as i32 / 2, 540);
    }

    #[test]
    fn fit_size_pushes_back_inside_near_the_edges() {
        // centered on the top-left corner: everything clamped to 0,0
        let r = fit_size(Point::new(10, 10), 1280, 720, bounds());
        assert_eq!((r.x, r.y), (0, 0));
        assert!(r.right() <= 1920 && r.bottom() <= 1080);
        // bottom-right corner
        let r = fit_size(Point::new(1919, 1079), 1280, 720, bounds());
        assert_eq!(r.right(), 1920);
        assert_eq!(r.bottom(), 1080);
    }

    #[test]
    fn fit_size_clamps_dimensions_larger_than_the_screen() {
        let r = fit_size(Point::new(960, 540), 99999, 2000, bounds());
        assert_eq!((r.w, r.h), (1920, 1080));
        assert_eq!((r.x, r.y), (0, 0));
    }

    #[test]
    fn parse_size_accepts_positive_pairs_only() {
        assert_eq!(parse_size("1280", "720"), Some((1280, 720)));
        assert_eq!(parse_size("1280", ""), None);
        assert_eq!(parse_size("", "720"), None);
        assert_eq!(parse_size("0", "720"), None);
        assert_eq!(parse_size("abc", "720"), None);
    }

    #[test]
    fn sizebar_stays_on_the_monitor_and_above_the_selection() {
        let mr = Rect::new(0, 0, 1920, 1080);
        let sel = Rect::new(400, 400, 800, 600);
        let sb = SizeBar::layout(sel, mr, None, None);
        assert!(
            sb.rect.y + sb.rect.h as i32 <= sel.y,
            "bar above the selection"
        );
        assert!(sb.rect.x >= mr.x);
        assert!(sb.rect.right() <= mr.right());
        // idle segments: current + 4 presets + custom
        assert_eq!(sb.segs.len(), 6);
    }

    #[test]
    fn sizebar_flips_inside_when_the_selection_hugs_the_top() {
        let mr = Rect::new(0, 0, 1920, 1080);
        let sel = Rect::new(400, 0, 800, 600);
        let sb = SizeBar::layout(sel, mr, None, None);
        assert!(
            sb.rect.y >= sel.y,
            "no room above: bar inside the selection"
        );
    }

    #[test]
    fn sizebar_hit_targets_skip_the_readout() {
        let mr = Rect::new(0, 0, 1920, 1080);
        let sel = Rect::new(400, 400, 800, 600);
        let sb = SizeBar::layout(sel, mr, None, None);
        // centre of each segment: Current is inert, presets hit their size
        let kinds: Vec<SegKind> = sb
            .segs
            .iter()
            .map(|(_, r, _)| {
                sb.hit(Point::new(r.x + r.w as i32 / 2, r.y + r.h as i32 / 2))
                    .unwrap_or(SegKind::Current)
            })
            .collect();
        assert_eq!(kinds[0], SegKind::Current);
        assert_eq!(kinds[1], SegKind::Size(1280, 720));
        assert_eq!(*kinds.last().unwrap(), SegKind::Custom);
        // outside the bar: nothing
        assert_eq!(sb.hit(Point::new(0, 1079)), None);
    }

    #[test]
    fn sizebar_offers_the_last_size_once() {
        let mr = Rect::new(0, 0, 1920, 1080);
        let sel = Rect::new(400, 400, 800, 600);
        // a size that is not a preset: appended as a segment
        let sb = SizeBar::layout(sel, mr, None, Some((640, 480)));
        assert_eq!(sb.segs.len(), 7);
        assert!(sb
            .segs
            .iter()
            .any(|(k, _, _)| *k == SegKind::Size(640, 480)));
        // a size that IS a preset: not duplicated
        let sb = SizeBar::layout(sel, mr, None, Some((1280, 720)));
        assert_eq!(sb.segs.len(), 6);
        // typing mode: collapses to the single input readout
        let inp = ("128".to_string(), "72".to_string(), true);
        let sb = SizeBar::layout(sel, mr, Some(&inp), None);
        assert_eq!(sb.segs.len(), 1);
        assert!(sb
            .hit(Point::new(sb.segs[0].1.x + 2, sb.segs[0].1.y + 2))
            .is_none());
    }

    #[test]
    fn sizebar_paint_does_not_panic_or_clip_crash() {
        let mr = Rect::new(0, 0, 1920, 1080);
        let sel = Rect::new(400, 400, 800, 600);
        let mut sb = SizeBar::layout(sel, mr, None, Some((640, 480)));
        sb.hover = Some(1);
        let (sw, sh) = (1920usize, 1080usize);
        let mut buf = vec![0u32; sw * sh];
        sb.paint(&mut buf, sw, sh, Rect::new(0, 0, 1920, 1080), 1.0, 1.0);
        // dock pixels landed inside the bar rect
        let cx = (sb.rect.x + 4) as usize;
        let cy = (sb.rect.y + sb.rect.h as i32 / 2) as usize;
        assert_ne!(buf[cy * sw + cx], 0);
    }
}
