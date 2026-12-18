//! Editable capture document.
//!
//! A [`Document`] is the vector description of a capture: the objects drawn
//! on top of an immutable base image. Nothing here touches pixels or windows;
//! rendering lives in `qs-render`, editing in `qs-edit`.
//!
//! Coordinates are `f32` logical pixels of the captured region, origin at the
//! top-left of the base image. `Document::scale` maps logical to the base
//! image's physical pixels (2.0 on a Retina / 200% capture).

pub mod draft;
mod effects;
mod geom;
mod orient;
pub mod qsdoc;
mod tool;

pub use effects::{
    Anchor, BackgroundEffect, BorderEffect, ColorAdjustEffect, ColorFilter, ColorizeEffect,
    BgVariant, EdgeEffect, EffectLayout, Effects, PageCurlEffect, ReflectionEffect,
    ShadowEffect,
    WatermarkEffect,
};
pub use geom::{PointF, RectF, SizeF};
pub use orient::Orientation;
pub use tool::Tool;

use serde::{Deserialize, Serialize};

/// Current on-disk document version. Bump + add a migration in
/// [`Document::migrate`] when the schema changes incompatibly.
pub const DOC_VERSION: u32 = 4;

/// Annotation palette — must equal `qs_theme::ANNOTATION` (the qs-render
/// parity test asserts it).
pub const PALETTE: [u32; 8] = [
    0xFF3B30, 0xFF9500, 0xFFCC00, 0x34C759, 0x007AFF, 0xAF52DE, 0xFFFFFF, 0x1C1E24,
];
/// Stroke widths S/M/L and highlighter widths S/M/L, logical px.
pub const SIZES: [f32; 3] = [2.0, 3.6, 6.0];
pub const MARKER_SIZES: [f32; 3] = [6.0, 9.5, 14.0];
pub const MARKER_ALPHA: f32 = 0.42;
/// Font size presets for the text tool — picked as a number, independent
/// from the stroke S/M/L levels. `TEXT_LABELS` is the toolbar spelling.
pub const TEXT_SIZES: [f32; 6] = [12.0, 14.0, 18.0, 24.0, 32.0, 48.0];
pub const TEXT_LABELS: [&str; 6] = ["12", "14", "18", "24", "32", "48"];
/// Default pixelate block size, logical px.
pub const PIX_BLOCK: f32 = 8.0;
/// Step badge radius, logical px.
pub const STEP_R: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ObjectId(pub u64);

/// Identifies a logical group. Objects sharing a group id select, move and
/// align as one unit; groups do not nest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct GroupId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    /// 0xRRGGBB
    pub rgb: u32,
    pub alpha: f32,
    pub width: f32,
}

impl Stroke {
    pub fn new(rgb: u32, width: f32) -> Self {
        Self {
            rgb,
            alpha: 1.0,
            width,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(tag = "type")]
pub enum Fill {
    #[default]
    None,
    Solid {
        rgb: u32,
        alpha: f32,
    },
}

impl Fill {
    pub fn is_none(&self) -> bool {
        matches!(self, Fill::None)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// Typeface class. Each maps to a bundled family so exports do not depend on
/// the host's installed fonts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FontFamily {
    /// Be Vietnam Pro — the UI face.
    #[default]
    Sans,
    /// DejaVu Serif.
    Serif,
    /// DejaVu Sans Mono.
    Mono,
}

impl FontFamily {
    pub const ALL: [FontFamily; 3] = [FontFamily::Sans, FontFamily::Serif, FontFamily::Mono];
    pub fn label(self) -> &'static str {
        match self {
            FontFamily::Sans => "Sans",
            FontFamily::Serif => "Serif",
            FontFamily::Mono => "Mono",
        }
    }
}

/// Optional contrasting stroke around glyphs, for text over busy images.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextOutline {
    pub width: f32,
    /// 0xRRGGBB
    pub rgb: u32,
}

impl Default for TextOutline {
    fn default() -> Self {
        Self {
            width: 2.0,
            rgb: 0x000000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextStyle {
    pub px: f32,
    pub bold: bool,
    pub rgb: u32,
    #[serde(default)]
    pub align: Align,
    #[serde(default)]
    pub family: FontFamily,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub underline: bool,
    #[serde(default)]
    pub strike: bool,
    #[serde(default)]
    pub outline: Option<TextOutline>,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            px: 14.0,
            bold: false,
            rgb: PALETTE[0],
            align: Align::Left,
            family: FontFamily::Sans,
            italic: false,
            underline: false,
            strike: false,
            outline: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CalloutShape {
    #[default]
    RoundRect,
    Ellipse,
    Pill,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ArrowHead {
    /// two open wings (overlay parity)
    #[default]
    Open,
    /// solid triangle
    Filled,
    /// smooth quadratic Bezier curved arrow with filled head
    Curved,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BlurMode {
    #[default]
    Pixelate,
    Gaussian,
    /// Solid opaque blackout bar for irreversible-looking redaction.
    Solid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MagnifyShape {
    #[default]
    Rect,
    Ellipse,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StampKind {
    #[default]
    Approved,
    Draft,
    Verified,
    Cursor,
    Check,
    Cross,
    Warning,
    Star,
}

impl StampKind {
    pub const ALL: [StampKind; 8] = [
        StampKind::Approved, StampKind::Draft, StampKind::Verified, StampKind::Cursor,
        StampKind::Check, StampKind::Cross, StampKind::Warning, StampKind::Star,
    ];
    pub fn label(self) -> &'static str {
        match self {
            StampKind::Approved => "Approved", StampKind::Draft => "Draft",
            StampKind::Verified => "Verified", StampKind::Cursor => "Cursor",
            StampKind::Check => "Check", StampKind::Cross => "Cross",
            StampKind::Warning => "Warning", StampKind::Star => "Star",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolyKind {
    Triangle,
    Diamond,
    Star,
    Hexagon,
}

impl PolyKind {
    pub const ALL: [Self; 4] = [Self::Triangle, Self::Diamond, Self::Star, Self::Hexagon];

    pub fn label(self) -> &'static str {
        match self {
            Self::Triangle => "Triangle",
            Self::Diamond => "Diamond",
            Self::Star => "Star",
            Self::Hexagon => "Hexagon",
        }
    }
}

pub fn poly_points(kind: PolyKind, rect: RectF) -> Vec<PointF> {
    let rect = rect.normalized();
    let vertices: &[(f32, f32)] = match kind {
        PolyKind::Triangle => &[(0.5, 0.0), (1.0, 1.0), (0.0, 1.0)],
        PolyKind::Diamond => &[(0.5, 0.0), (1.0, 0.5), (0.5, 1.0), (0.0, 0.5)],
        PolyKind::Hexagon => &[
            (0.25, 0.0), (0.75, 0.0), (1.0, 0.5),
            (0.75, 1.0), (0.25, 1.0), (0.0, 0.5),
        ],
        PolyKind::Star => {
            let center = rect.center();
            return (0..10)
                .map(|index| {
                    let angle = index as f32 * std::f32::consts::TAU / 10.0
                        - std::f32::consts::FRAC_PI_2;
                    let radius = if index % 2 == 0 { 0.5 } else { 0.22 };
                    PointF::new(
                        center.x + angle.cos() * radius * rect.w,
                        center.y + angle.sin() * radius * rect.h,
                    )
                })
                .collect();
        }
    };
    vertices
        .iter()
        .map(|&(x, y)| PointF::new(rect.x + x * rect.w, rect.y + y * rect.h))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ObjectKind {
    Pen {
        pts: Vec<PointF>,
        stroke: Stroke,
    },
    Highlighter {
        pts: Vec<PointF>,
        stroke: Stroke,
    },
    Arrow {
        a: PointF,
        b: PointF,
        stroke: Stroke,
        #[serde(default)]
        head: ArrowHead,
    },
    Line {
        a: PointF,
        b: PointF,
        stroke: Stroke,
    },
    Rect {
        r: RectF,
        stroke: Stroke,
        #[serde(default)]
        fill: Fill,
        #[serde(default = "default_radius")]
        radius: f32,
    },
    Ellipse {
        r: RectF,
        stroke: Stroke,
        #[serde(default)]
        fill: Fill,
    },
    Polygon {
        kind: PolyKind,
        r: RectF,
        stroke: Stroke,
        #[serde(default)]
        fill: Fill,
    },
    /// `pos` is the top-left of the text block. `wrap_w`: wrap lines at
    /// this logical width (None = only explicit newlines).
    Text {
        pos: PointF,
        text: String,
        style: TextStyle,
        #[serde(default)]
        wrap_w: Option<f32>,
        #[serde(default)]
        fill: Fill,
    },
    /// Speech bubble: a body with a tail pointing at `tail`, text inside.
    Callout {
        shape: CalloutShape,
        body: RectF,
        tail: PointF,
        stroke: Stroke,
        fill: Fill,
        text: String,
        style: TextStyle,
    },
    /// Numbered badge. The number is the object's order among all steps
    /// (auto-renumbered) plus `Document::step_start - 1`.
    Step {
        center: PointF,
        radius: f32,
        rgb: u32,
        text_rgb: u32,
    },
    /// Non-destructive blur/pixelate of whatever lies under `r`.
    /// `strength` = pixelate block size or gaussian radius, logical px.
    Blur {
        r: RectF,
        mode: BlurMode,
        strength: f32,
    },
    /// Non-recursive loupe over the already composited pixels below it.
    Magnify {
        rect: RectF,
        zoom: f32,
        #[serde(default)]
        shape: MagnifyShape,
        stroke: Stroke,
    },
    /// Library stamp, drawn as vector and tinted with `rgb`.
    Stamp {
        rect: RectF,
        kind: StampKind,
        rgb: u32,
    },
    /// Non-destructive eraser: strokes reveal the canvas background.
    Eraser {
        pts: Vec<PointF>,
        width: f32,
    },
    /// Dims the whole canvas except `rect`. `blur` = feather width, logical px.
    Spotlight {
        rect: RectF,
        dim_opacity: f32,
        #[serde(default)]
        blur: f32,
    },
    /// Paint bucket: fills the region reachable from `seed` whose pixels are
    /// within `tolerance` (per channel) of the seed's colour.
    ///
    /// The region is recomputed at render time rather than baked, so the fill
    /// follows the layers underneath it and hiding the object restores the
    /// original pixels.
    Fill {
        seed: PointF,
        rgb: u32,
        #[serde(default = "default_fill_tolerance")]
        tolerance: u8,
    },
    /// Moves the pixels under `src` to `dst` and heals the hole with the
    /// surrounding colour.
    SmartMove {
        src: RectF,
        dst: PointF,
    },
}

fn default_fill_tolerance() -> u8 {
    24
}

fn default_radius() -> f32 {
    1.5
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Object {
    pub id: ObjectId,
    #[serde(default = "yes")]
    pub visible: bool,
    #[serde(default)]
    pub locked: bool,
    /// Group membership; `None` = free object.
    #[serde(default)]
    pub group: Option<GroupId>,
    /// Paint opacity in 0..=1, applied when the object is composited.
    #[serde(default = "one_f32")]
    pub opacity: f32,
    pub kind: ObjectKind,
}

fn yes() -> bool {
    true
}

fn one_f32() -> f32 {
    1.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Source {
    #[default]
    Region,
    Full,
    Scroll,
    Imported,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Meta {
    /// unix seconds
    #[serde(default)]
    pub created: u64,
    #[serde(default)]
    pub source: Source,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// recognized text, for library search
    #[serde(default)]
    pub ocr_text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutoutAxis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutoutSeam {
    Clean,
    #[default]
    Jagged,
    Wave,
}

/// Non-destructive strip removal in oriented display coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cutout {
    pub axis: CutoutAxis,
    pub start: f32,
    pub end: f32,
    #[serde(default)]
    pub seam: CutoutSeam,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub version: u32,
    /// physical px per logical px of the base image
    pub scale: f32,
    /// logical size of the base image
    pub base_size: SizeF,
    /// Output region in logical coords. Defaults to the whole base image;
    /// smaller = crop, larger = extended canvas filled with `background`.
    pub view: RectF,
    /// User-drawn selection region (overlay only, not an object).
    #[serde(default)]
    pub region: Option<RectF>,
    /// 0xAARRGGBB fill for canvas outside the base image
    #[serde(default = "white")]
    pub background: u32,
    /// z-order: last = top
    pub objects: Vec<Object>,
    pub next_id: u64,
    /// Next free group id (groups are never reused within a document).
    #[serde(default = "one_u64")]
    pub next_group: u64,
    #[serde(default = "one")]
    pub step_start: u32,
    #[serde(default)]
    pub meta: Meta,
    /// Rotation / mirror of the rendered `view`; objects stay in document
    /// coordinates.
    #[serde(default)]
    pub orientation: Orientation,
    #[serde(default)]
    pub effects: Effects,
    /// Non-destructive strip cutouts applied in oriented display space.
    #[serde(default)]
    pub cutouts: Vec<Cutout>,
}

fn white() -> u32 {
    0xFFFF_FFFF
}
fn one() -> u32 {
    1
}
fn one_u64() -> u64 {
    1
}

impl Document {
    /// New document over a base image of `px_w`×`px_h` physical pixels.
    pub fn new(px_w: u32, px_h: u32, scale: f32) -> Self {
        let scale = if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        };
        let base_size = SizeF::new(px_w as f32 / scale, px_h as f32 / scale);
        Self {
            version: DOC_VERSION,
            scale,
            base_size,
            view: RectF::new(0.0, 0.0, base_size.w, base_size.h),
            region: None,
            background: white(),
            objects: Vec::new(),
            next_id: 1,
            next_group: 1,
            step_start: 1,
            meta: Meta::default(),
            orientation: Orientation::Normal,
            effects: Effects::default(),
            cutouts: Vec::new(),
        }
    }

    /// Logical size of the oriented output (before effects).
    pub fn display_size(&self) -> SizeF {
        self.orientation.output_size(SizeF::new(self.view.w, self.view.h))
    }

    /// Logical size of the oriented output after cutouts (before effects).
    pub fn effective_display_size(&self) -> SizeF {
        let mut s = self.display_size();
        for c in &self.cutouts {
            let span = (c.end - c.start).max(0.0);
            match c.axis {
                CutoutAxis::Horizontal => s.h = (s.h - span).max(1.0),
                CutoutAxis::Vertical => s.w = (s.w - span).max(1.0),
            }
        }
        s
    }

    /// Shared effects layout after orientation and cutouts.
    pub fn effect_layout(&self) -> EffectLayout {
        let eff = self.effective_display_size();
        let s = SizeF::new(
            (eff.w * self.scale).round().max(1.0) / self.scale,
            (eff.h * self.scale).round().max(1.0) / self.scale,
        );
        self.effects.layout(s, self.scale)
    }

    /// Document point -> oriented output point (logical, origin at the
    /// output's top-left).
    pub fn to_display(&self, p: PointF) -> PointF {
        let local = PointF::new(p.x - self.view.x, p.y - self.view.y);
        self.orientation.map(local, SizeF::new(self.view.w, self.view.h))
    }

    /// Inverse of [`Document::to_display`].
    pub fn from_display(&self, p: PointF) -> PointF {
        let l = self.orientation.unmap(p, SizeF::new(self.view.w, self.view.h));
        PointF::new(l.x + self.view.x, l.y + self.view.y)
    }

    pub fn alloc_id(&mut self) -> ObjectId {
        let id = ObjectId(self.next_id);
        self.next_id += 1;
        id
    }

    /// Append an object on top, assigning a fresh id. Returns the id.
    pub fn push(&mut self, kind: ObjectKind) -> ObjectId {
        let id = self.alloc_id();
        self.objects.push(Object {
            id,
            visible: true,
            locked: false,
            group: None,
            opacity: 1.0,
            kind,
        });
        id
    }

    /// Reserve a fresh group id.
    pub fn alloc_group(&mut self) -> GroupId {
        let id = GroupId(self.next_group);
        self.next_group += 1;
        id
    }

    /// Ids of every object in `group`, bottom to top.
    pub fn group_members(&self, group: GroupId) -> Vec<ObjectId> {
        self.objects
            .iter()
            .filter(|o| o.group == Some(group))
            .map(|o| o.id)
            .collect()
    }

    /// Group of `id`, when that object is grouped.
    pub fn group_of(&self, id: ObjectId) -> Option<GroupId> {
        self.get(id)?.group
    }

    pub fn index_of(&self, id: ObjectId) -> Option<usize> {
        self.objects.iter().position(|o| o.id == id)
    }

    pub fn get(&self, id: ObjectId) -> Option<&Object> {
        self.objects.iter().find(|o| o.id == id)
    }

    pub fn get_mut(&mut self, id: ObjectId) -> Option<&mut Object> {
        self.objects.iter_mut().find(|o| o.id == id)
    }

    pub fn remove(&mut self, id: ObjectId) -> Option<Object> {
        let i = self.index_of(id)?;
        Some(self.objects.remove(i))
    }

    /// Display number of a step object (1-based order among steps).
    pub fn step_number(&self, id: ObjectId) -> Option<u32> {
        let mut n = self.step_start;
        for o in &self.objects {
            if let ObjectKind::Step { .. } = o.kind {
                if o.id == id {
                    return Some(n);
                }
                n += 1;
            }
        }
        None
    }

    /// Structural checks a loaded document must pass. Errors are labelled,
    /// never panics.
    pub fn validate(&self) -> anyhow::Result<()> {
        use anyhow::bail;
        if !(self.scale.is_finite() && self.scale > 0.0) {
            bail!("invalid scale {}", self.scale);
        }
        if !self.base_size.is_finite() || !self.view.is_finite() {
            bail!("non-finite canvas geometry");
        }
        self.effects.validate()?;
        let mut seen = std::collections::HashSet::new();
        for o in &self.objects {
            if !seen.insert(o.id) {
                bail!("duplicate object id {}", o.id.0);
            }
            if o.id.0 >= self.next_id {
                bail!("object id {} >= next_id {}", o.id.0, self.next_id);
            }
            if let Some(g) = o.group {
                if g.0 == 0 || g.0 >= self.next_group {
                    bail!("object {} references unknown group {}", o.id.0, g.0);
                }
            }
            if !(o.opacity.is_finite() && (0.0..=1.0).contains(&o.opacity)) {
                bail!("object {} has invalid opacity {}", o.id.0, o.opacity);
            }
            if !o.kind.is_finite() {
                bail!("object {} has non-finite geometry", o.id.0);
            }
            if let ObjectKind::Eraser { pts, width } = &o.kind {
                if *width <= 0.0 || *width > 512.0 || pts.iter().any(|p| !p.is_finite()) {
                    bail!("object {} has invalid eraser settings", o.id.0);
                }
            }
            if let ObjectKind::Stamp { rect, .. } = &o.kind {
                if rect.w.abs() < 1.0 || rect.h.abs() < 1.0 {
                    bail!("object {} has a degenerate stamp", o.id.0);
                }
            }
            if let ObjectKind::Spotlight { rect, dim_opacity, blur } = &o.kind {
                if !(0.0..=1.0).contains(dim_opacity)
                    || rect.w.abs() < 1.0
                    || rect.h.abs() < 1.0
                    || *blur < 0.0
                {
                    bail!("object {} has invalid spotlight settings", o.id.0);
                }
            }
            if let ObjectKind::Magnify { zoom, rect, stroke, .. } = &o.kind {
                if !(1.5..=4.0).contains(zoom)
                    || rect.w.abs() < 1.0
                    || rect.h.abs() < 1.0
                    || stroke.width < 0.0
                {
                    bail!("object {} has invalid magnifier settings", o.id.0);
                }
            }
        }
        Ok(())
    }

    /// Upgrade an older document in memory.
    pub fn migrate(mut self) -> anyhow::Result<Self> {
        if self.version > DOC_VERSION {
            anyhow::bail!(
                "document version {} is newer than this build supports ({DOC_VERSION})",
                self.version
            );
        }
        // v1 is the first version — nothing to migrate yet.
        // v2 -> v3 adds `Object::group`, `Object::opacity` and
        // `Document::next_group`, all `#[serde(default)]`, so old files load
        // as ungrouped / fully opaque.
        // v3 -> v4 adds `TextStyle::{family, italic, underline, strike,
        // outline}`, also defaulted: older text stays Sans, upright and plain.
        self.version = DOC_VERSION;
        if self.next_group == 0 {
            self.next_group = 1;
        }
        Ok(self)
    }

    pub fn to_json(&self) -> anyhow::Result<String> {
        Ok(serde_json::to_string_pretty(self)?)
    }

    pub fn from_json(s: &str) -> anyhow::Result<Self> {
        let d: Document = serde_json::from_str(s)?;
        let d = d.migrate()?;
        d.validate()?;
        Ok(d)
    }
}

impl ObjectKind {
    pub fn is_finite(&self) -> bool {
        use ObjectKind::*;
        match self {
            Pen { pts, stroke } | Highlighter { pts, stroke } => {
                stroke.width.is_finite() && pts.iter().all(|p| p.is_finite())
            }
            Arrow { a, b, stroke, .. } | Line { a, b, stroke } => {
                a.is_finite() && b.is_finite() && stroke.width.is_finite()
            }
            Rect { r, stroke, radius, .. } => {
                r.is_finite() && stroke.width.is_finite() && radius.is_finite()
            }
            Ellipse { r, stroke, .. } | Polygon { r, stroke, .. } => {
                r.is_finite() && stroke.width.is_finite()
            }
            Text {
                pos, style, wrap_w, ..
            } => pos.is_finite() && style.px.is_finite() && wrap_w.is_none_or(f32::is_finite),
            Callout {
                body, tail, stroke, style, ..
            } => {
                body.is_finite()
                    && tail.is_finite()
                    && stroke.width.is_finite()
                    && style.px.is_finite()
            }
            Step { center, radius, .. } => center.is_finite() && radius.is_finite(),
            Blur { r, strength, .. } => r.is_finite() && strength.is_finite(),
            Magnify { rect, zoom, stroke, .. } => {
                rect.is_finite() && zoom.is_finite() && stroke.width.is_finite()
            }
            Spotlight { rect, dim_opacity, blur } => {
                rect.is_finite() && dim_opacity.is_finite() && blur.is_finite()
            }
            Stamp { rect, .. } => rect.is_finite(),
            Eraser { pts, width } => width.is_finite() && pts.iter().all(|p| p.is_finite()),
            Fill { seed, .. } => seed.is_finite(),
            SmartMove { src, dst } => src.is_finite() && dst.is_finite(),
        }
    }

    /// Short human label, for object lists.
    pub fn label(&self) -> &'static str {
        use ObjectKind::*;
        match self {
            Pen { .. } => "Pen",
            Highlighter { .. } => "Highlighter",
            Arrow { .. } => "Arrow",
            Line { .. } => "Line",
            Rect { .. } => "Rectangle",
            Ellipse { .. } => "Ellipse",
            Polygon { kind, .. } => kind.label(),
            Text { .. } => "Text",
            Callout { .. } => "Callout",
            Step { .. } => "Step",
            Blur { .. } => "Blur",
            Magnify { .. } => "Magnify",
            Spotlight { .. } => "Spotlight",
            Stamp { .. } => "Stamp",
            Eraser { .. } => "Eraser",
            Fill { .. } => "Fill",
            SmartMove { .. } => "Smart Move",
        }
    }

    /// Move by (dx, dy) logical px.
    pub fn translate(&mut self, dx: f32, dy: f32) {
        use ObjectKind::*;
        match self {
            Pen { pts, .. } | Highlighter { pts, .. } | Eraser { pts, .. } => {
                for p in pts {
                    p.x += dx;
                    p.y += dy;
                }
            }
            Arrow { a, b, .. } | Line { a, b, .. } => {
                *a = a.offset(dx, dy);
                *b = b.offset(dx, dy);
            }
            Rect { r, .. } | Ellipse { r, .. } | Polygon { r, .. } | Blur { r, .. } => {
                *r = r.offset(dx, dy)
            }
            Magnify { rect, .. } | Spotlight { rect, .. } | Stamp { rect, .. } => *rect = rect.offset(dx, dy),
            Text { pos, .. } => *pos = pos.offset(dx, dy),
            Callout { body, tail, .. } => {
                *body = body.offset(dx, dy);
                *tail = tail.offset(dx, dy);
            }
            Step { center, .. } => *center = center.offset(dx, dy),
            Fill { seed, .. } => *seed = seed.offset(dx, dy),
            SmartMove { src, dst } => {
                *src = src.offset(dx, dy);
                *dst = dst.offset(dx, dy);
            }
        }
    }

    pub fn text(&self) -> Option<&str> {
        match self {
            ObjectKind::Text { text, .. } | ObjectKind::Callout { text, .. } => Some(text),
            _ => None,
        }
    }

    pub fn text_mut(&mut self) -> Option<&mut String> {
        match self {
            ObjectKind::Text { text, .. } | ObjectKind::Callout { text, .. } => Some(text),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Document {
        let mut d = Document::new(800, 600, 2.0);
        let s = Stroke::new(PALETTE[0], 3.6);
        d.push(ObjectKind::Pen {
            pts: vec![PointF::new(1.0, 2.0), PointF::new(3.0, 4.0)],
            stroke: s,
        });
        d.push(ObjectKind::Highlighter {
            pts: vec![PointF::new(1.0, 2.0), PointF::new(30.0, 4.0)],
            stroke: Stroke {
                alpha: MARKER_ALPHA,
                ..s
            },
        });
        d.push(ObjectKind::Arrow {
            a: PointF::new(0.0, 0.0),
            b: PointF::new(50.0, 50.0),
            stroke: s,
            head: ArrowHead::Filled,
        });
        d.push(ObjectKind::Line {
            a: PointF::new(0.0, 0.0),
            b: PointF::new(5.0, 50.0),
            stroke: s,
        });
        d.push(ObjectKind::Rect {
            r: RectF::new(10.0, 10.0, 40.0, 20.0),
            stroke: s,
            fill: Fill::Solid {
                rgb: 0xFFFFFF,
                alpha: 0.5,
            },
            radius: 4.0,
        });
        d.push(ObjectKind::Ellipse {
            r: RectF::new(10.0, 10.0, 40.0, 20.0),
            stroke: s,
            fill: Fill::None,
        });
        d.push(ObjectKind::Text {
            pos: PointF::new(5.0, 5.0),
            text: "Tiếng Việt\nhai dòng".into(),
            style: TextStyle::default(),
            wrap_w: Some(120.0),
            fill: Fill::None,
        });
        d.push(ObjectKind::Callout {
            shape: CalloutShape::Pill,
            body: RectF::new(100.0, 100.0, 120.0, 50.0),
            tail: PointF::new(60.0, 200.0),
            stroke: s,
            fill: Fill::Solid {
                rgb: 0xFFFFFF,
                alpha: 1.0,
            },
            text: "Click here".into(),
            style: TextStyle::default(),
        });
        d.push(ObjectKind::Step {
            center: PointF::new(20.0, 20.0),
            radius: 12.0,
            rgb: PALETTE[0],
            text_rgb: 0xFFFFFF,
        });
        d.push(ObjectKind::Blur {
            r: RectF::new(0.0, 0.0, 30.0, 30.0),
            mode: BlurMode::Gaussian,
            strength: 6.0,
        });
        d.meta.tags = vec!["invoice".into()];
        d
    }

    #[test]
    fn json_round_trip_all_kinds() {
        let d = sample();
        let back = Document::from_json(&d.to_json().unwrap()).unwrap();
        assert_eq!(d, back);
    }

    #[test]
    fn ids_unique_and_monotonic() {
        let mut d = sample();
        let a = d.push(ObjectKind::Step {
            center: PointF::new(0.0, 0.0),
            radius: 10.0,
            rgb: 0,
            text_rgb: 0,
        });
        d.remove(a);
        let b = d.alloc_id();
        assert!(b > a, "ids are never reused");
        d.validate().unwrap();
    }

    #[test]
    fn rejects_nan_and_duplicate_ids() {
        let mut d = sample();
        if let ObjectKind::Step { radius, .. } = &mut d.objects[8].kind {
            *radius = f32::NAN;
        }
        // NaN serializes as null -> parse error or validation error, never panic
        let j = d.to_json().unwrap();
        assert!(Document::from_json(&j).is_err());

        let mut d = sample();
        d.objects[1].id = d.objects[0].id;
        assert!(Document::from_json(&d.to_json().unwrap()).is_err());
    }

    #[test]
    fn newer_version_rejected() {
        let mut d = sample();
        d.version = DOC_VERSION + 1;
        let e = Document::from_json(&d.to_json().unwrap()).unwrap_err();
        assert!(e.to_string().contains("newer"));
    }

    #[test]
    fn unknown_fields_ignored_and_defaults_fill_in() {
        let j = r#"{"version":1,"scale":1.0,"base_size":{"w":10,"h":10},
            "view":{"x":0,"y":0,"w":10,"h":10},"objects":[
            {"id":1,"kind":{"type":"Rect","r":{"x":0,"y":0,"w":5,"h":5},
              "stroke":{"rgb":0,"alpha":1,"width":2},"future_field":7}}],
            "next_id":2,"some_new_thing":true}"#;
        let d = Document::from_json(j).unwrap();
        assert!(d.objects[0].visible);
        assert_eq!(d.step_start, 1);
        assert_eq!(d.orientation, Orientation::Normal);
        assert_eq!(d.objects[0].group, None, "v1 objects are ungrouped");
        assert_eq!(d.objects[0].opacity, 1.0, "v1 objects are opaque");
        assert_eq!(d.next_group, 1);
        match &d.objects[0].kind {
            ObjectKind::Rect { fill, radius, .. } => {
                assert!(fill.is_none());
                assert_eq!(*radius, 1.5);
            }
            k => panic!("{k:?}"),
        }
    }

    #[test]
    fn groups_and_opacity_round_trip_and_validate() {
        let mut d = Document::new(100, 100, 1.0);
        let rect = |x: f32| ObjectKind::Rect {
            r: RectF::new(x, 0.0, 10.0, 10.0),
            stroke: Stroke::new(0, 1.0),
            fill: Fill::None,
            radius: 0.0,
        };
        let a = d.push(rect(0.0));
        let b = d.push(rect(20.0));
        let g = d.alloc_group();
        d.get_mut(a).unwrap().group = Some(g);
        d.get_mut(b).unwrap().group = Some(g);
        d.get_mut(a).unwrap().opacity = 0.4;
        assert_eq!(d.group_members(g), vec![a, b]);

        let back = Document::from_json(&d.to_json().unwrap()).unwrap();
        assert_eq!(back.group_of(a), Some(g));
        assert_eq!(back.group_members(g), vec![a, b]);
        assert_eq!(back.next_group, g.0 + 1);
        assert!((back.get(a).unwrap().opacity - 0.4).abs() < f32::EPSILON);

        let mut dangling = back.clone();
        dangling.objects[0].group = Some(GroupId(99));
        assert!(dangling.validate().is_err(), "unknown group rejected");

        let mut bad_opacity = back.clone();
        bad_opacity.objects[0].opacity = 1.5;
        assert!(bad_opacity.validate().is_err(), "opacity out of range");
    }

    #[test]
    fn steps_renumber_by_order() {
        let mut d = Document::new(100, 100, 1.0);
        let st = |x| ObjectKind::Step {
            center: PointF::new(x, 0.0),
            radius: 10.0,
            rgb: 0,
            text_rgb: 0,
        };
        let a = d.push(st(0.0));
        let b = d.push(st(1.0));
        let c = d.push(st(2.0));
        assert_eq!(d.step_number(c), Some(3));
        d.remove(b);
        assert_eq!(d.step_number(a), Some(1));
        assert_eq!(d.step_number(c), Some(2));
    }

    #[test]
    fn translate_moves_every_point() {
        let mut k = ObjectKind::Callout {
            shape: CalloutShape::RoundRect,
            body: RectF::new(0.0, 0.0, 10.0, 10.0),
            tail: PointF::new(20.0, 20.0),
            stroke: Stroke::new(0, 1.0),
            fill: Fill::None,
            text: String::new(),
            style: TextStyle::default(),
        };
        k.translate(5.0, -5.0);
        match k {
            ObjectKind::Callout { body, tail, .. } => {
                assert_eq!(body, RectF::new(5.0, -5.0, 10.0, 10.0));
                assert_eq!(tail, PointF::new(25.0, 15.0));
            }
            _ => unreachable!(),
        }
    }

    #[test]
    fn display_mapping_follows_view_and_orientation() {
        let mut d = Document::new(100, 50, 1.0);
        d.view = RectF::new(10.0, 5.0, 40.0, 20.0);
        let p = PointF::new(12.0, 9.0);
        assert_eq!(d.to_display(p), PointF::new(2.0, 4.0));
        d.orientation = Orientation::Rotate90;
        assert_eq!(d.display_size(), SizeF::new(20.0, 40.0));
        assert_eq!(d.to_display(p), PointF::new(16.0, 2.0));
        assert_eq!(d.from_display(PointF::new(16.0, 2.0)), p);
        let j = d.to_json().unwrap();
        assert_eq!(Document::from_json(&j).unwrap().orientation, Orientation::Rotate90);
    }
}
