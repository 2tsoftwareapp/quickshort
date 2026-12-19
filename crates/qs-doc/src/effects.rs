//! Non-destructive image effects, in oriented output coordinates.
use crate::{PointF, SizeF};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Effects {
    pub border: Option<BorderEffect>,
    pub shadow: Option<ShadowEffect>,
    pub background: Option<BackgroundEffect>,
    pub watermark: Option<WatermarkEffect>,
    pub edge: Option<EdgeEffect>,
    pub color_adjust: Option<ColorAdjustEffect>,
    pub color_filter: Option<ColorFilter>,
    pub page_curl: Option<PageCurlEffect>,
    pub reflection: Option<ReflectionEffect>,
    pub colorize: Option<ColorizeEffect>,
}

/// How the Beautify backdrop is painted (#129). `Gradient` is the
/// original two-color diagonal; `Color` fills with `color_a`;
/// `Wallpaper` paints soft blobs of `color_b` over `color_a`; `Blur`
/// uses a scaled, blurred copy of the framed content; `Image` paints a
/// user-picked file (cover-fit, optionally blurred).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BgVariant {
    #[default]
    Gradient,
    Color,
    Wallpaper,
    Blur,
    Image,
}

/// Gradient backdrop behind the framed screenshot (1-click Beautify).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackgroundEffect {
    /// Logical pixel padding around the content on all four sides.
    pub padding: f32,
    /// Top-left gradient color (`0xRRGGBB`); the fill for `Color`, the
    /// base for `Wallpaper`. Ignored by `Blur`.
    pub color_a: u32,
    /// Bottom-right gradient color (`0xRRGGBB`); the blob color for
    /// `Wallpaper`. Ignored by `Blur`.
    pub color_b: u32,
    /// Which backdrop to paint. Defaults to `gradient`, so documents
    /// written before variants existed render unchanged.
    pub variant: BgVariant,
    /// Source file for the `Image` variant (absolute path as picked in
    /// the editor). Missing/unreadable files render as `color_a`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Extra blur applied to the `Image` variant, logical px.
    #[serde(default)]
    pub image_blur: f32,
    /// Output aspect as width/height (0 = auto = padding-driven). The
    /// canvas is grown, never cropped, to reach the ratio.
    #[serde(default)]
    pub aspect: f32,
}

impl Default for BackgroundEffect {
    fn default() -> Self {
        Self {
            padding: 48.0,
            color_a: 0x3B82F6,
            color_b: 0x8B5CF6,
            variant: BgVariant::Gradient,
            image: None,
            image_blur: 0.0,
            aspect: 0.0,
        }
    }
}

/// Replaces a colour throughout the image: every pixel within `tolerance` of
/// `target` moves toward `replacement` by `strength`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorizeEffect {
    /// 0xRRGGBB colour to find.
    pub target: u32,
    /// 0xRRGGBB colour to move matching pixels toward.
    pub replacement: u32,
    /// Per-channel distance that still counts as the target colour.
    pub tolerance: u8,
    /// 0 = original pixels, 1 = fully replaced.
    pub strength: f32,
}

impl Default for ColorizeEffect {
    fn default() -> Self {
        Self {
            target: 0x000000,
            replacement: 0xD93025,
            tolerance: 24,
            strength: 1.0,
        }
    }
}

/// Preset color filters applied after `color_adjust`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColorFilter {
    #[default]
    None,
    Grayscale,
    Sepia,
    Invert,
}

/// Decorative curled corner effect.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageCurlEffect {
    pub corner: Anchor,
    pub size: f32,
    pub shadow: f32,
}
impl Default for PageCurlEffect {
    fn default() -> Self {
        Self {
            corner: Anchor::BottomRight,
            size: 36.0,
            shadow: 0.45,
        }
    }
}

/// Mirror reflection below the framed image.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReflectionEffect {
    pub height: f32,
    pub opacity: f32,
    pub gap: f32,
}
impl Default for ReflectionEffect {
    fn default() -> Self {
        Self {
            height: 48.0,
            opacity: 0.35,
            gap: 4.0,
        }
    }
}

/// Brightness/contrast in -1..=1, saturation 0..=2; defaults are identity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorAdjustEffect {
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
}
impl Default for ColorAdjustEffect {
    fn default() -> Self {
        Self { brightness: 0.0, contrast: 0.0, saturation: 1.0 }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    TopLeft,
    Top,
    TopRight,
    Left,
    Center,
    Right,
    BottomLeft,
    Bottom,
    #[default]
    BottomRight,
}

/// Text stamped over the oriented content. `font_scale` multiplies a 24px
/// base. `image` optionally stamps a PNG/JPEG logo instead of (or in
/// addition to) text — scaled by `font_scale` × its natural pixel size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WatermarkEffect {
    pub text: String,
    /// Path to a logo image — never a data URL, so .qsdoc stays portable
    /// text; a missing/stale path just skips the logo.
    #[serde(default)]
    pub image: String,
    pub anchor: Anchor,
    pub opacity: f32,
    pub font_scale: f32,
    pub color: u32,
}
impl Default for WatermarkEffect {
    fn default() -> Self {
        Self {
            text: String::new(),
            image: String::new(),
            anchor: Anchor::BottomRight,
            opacity: 0.5,
            font_scale: 1.0,
            color: 0xff000000,
        }
    }
}

/// Deterministic torn edge on the selected sides; cuts alpha inward up to `amplitude`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EdgeEffect {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
    pub amplitude: f32,
    pub seed: u32,
}
impl Default for EdgeEffect {
    fn default() -> Self {
        Self {
            top: true,
            bottom: false,
            left: false,
            right: false,
            amplitude: 8.0,
            seed: 1,
        }
    }
}

/// Colors use the same straight 0xAARRGGBB representation as Document.background.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BorderEffect {
    pub width: f32,
    pub color: u32,
    pub radius: f32,
    pub inset: bool,
}
impl Default for BorderEffect {
    fn default() -> Self {
        Self {
            width: 4.0,
            color: 0xff000000,
            radius: 0.0,
            inset: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShadowEffect {
    /// Gaussian sigma in logical pixels; padding includes the full 3-sigma kernel.
    pub blur_radius: f32,
    pub offset: PointF,
    pub opacity: f32,
    pub color: u32,
}
impl Default for ShadowEffect {
    fn default() -> Self {
        Self {
            blur_radius: 8.0,
            offset: PointF::new(4.0, 6.0),
            opacity: 0.4,
            color: 0xff000000,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EffectLayout {
    /// Final output size and content origin, logical pixels snapped to physical pixels.
    pub size: SizeF,
    pub content_origin: PointF,
}

impl Effects {
    pub fn validate(&self) -> anyhow::Result<()> {
        let range = |v: f32, lo: f32, hi: f32| v.is_finite() && (lo..=hi).contains(&v);
        if let Some(b) = &self.border {
            anyhow::ensure!(
                range(b.width, 0.0, 256.0) && range(b.radius, 0.0, 1024.0),
                "invalid border geometry"
            );
        }
        if let Some(s) = &self.shadow {
            anyhow::ensure!(
                range(s.blur_radius, 0.0, 128.0)
                    && range(s.offset.x, -2048.0, 2048.0)
                    && range(s.offset.y, -2048.0, 2048.0)
                    && range(s.opacity, 0.0, 1.0),
                "invalid shadow geometry or opacity"
            );
        }
        if let Some(w) = &self.watermark {
            anyhow::ensure!(
                range(w.opacity, 0.0, 1.0)
                    && range(w.font_scale, 0.05, 32.0)
                    && w.text.len() <= 1024,
                "invalid watermark"
            );
        }
        if let Some(c) = &self.color_adjust {
            anyhow::ensure!(
                range(c.brightness, -1.0, 1.0)
                    && range(c.contrast, -1.0, 1.0)
                    && range(c.saturation, 0.0, 2.0),
                "invalid color adjustment"
            );
        }
        if let Some(e) = &self.edge {
            anyhow::ensure!(range(e.amplitude, 0.0, 256.0), "invalid torn edge");
        }
        if let Some(pc) = &self.page_curl {
            anyhow::ensure!(
                range(pc.size, 4.0, 256.0) && range(pc.shadow, 0.0, 1.0),
                "invalid page curl"
            );
        }
        if let Some(bg) = &self.background {
            anyhow::ensure!(
                range(bg.padding, 0.0, 512.0)
                    && range(bg.aspect, 0.0, 10.0)
                    && range(bg.image_blur, 0.0, 512.0),
                "invalid background"
            );
        }
        if let Some(rf) = &self.reflection {
            anyhow::ensure!(
                range(rf.height, 4.0, 512.0)
                    && range(rf.opacity, 0.0, 1.0)
                    && range(rf.gap, 0.0, 64.0),
                "invalid reflection"
            );
        }
        Ok(())
    }

    /// One shared layout for renderer, texture bounds and inverse hit testing.
    /// `content` is the oriented, already pixel-rounded view size.
    pub fn layout(&self, content: SizeF, scale: f32) -> EffectLayout {
        let border = self
            .border
            .as_ref()
            .filter(|b| !b.inset)
            .map_or(0.0, |b| (b.width * scale).ceil());
        let (mut l, mut t, mut r, mut b) = (border, border, border, border);
        if let Some(s) = &self.shadow {
            if s.opacity > 0.0 && s.color >> 24 != 0 {
                let halo = (s.blur_radius * scale * 3.0).ceil();
                let dx = (s.offset.x * scale).round();
                let dy = (s.offset.y * scale).round();
                l += (halo - dx).max(0.0);
                r += (halo + dx).max(0.0);
                t += (halo - dy).max(0.0);
                b += (halo + dy).max(0.0);
            }
        }
        if let Some(rf) = &self.reflection {
            if rf.opacity > 0.0 && rf.height > 0.0 {
                b += ((rf.gap + rf.height) * scale).ceil();
            }
        }
        if let Some(bg) = &self.background {
            let pad = (bg.padding * scale).ceil();
            l = l.max(pad);
            r = r.max(pad);
            t = t.max(pad);
            b = b.max(pad);
            // Aspect expands the canvas symmetrically — content is never
            // cropped, the shorter axis just grows more backdrop (#129).
            if bg.aspect > 0.0 {
                let w = content.w * scale + l + r;
                let h = content.h * scale + t + b;
                if w / h < bg.aspect {
                    let grow = (h * bg.aspect - w) / 2.0;
                    l += grow;
                    r += grow;
                } else {
                    let grow = (w / bg.aspect - h) / 2.0;
                    t += grow;
                    b += grow;
                }
            }
        }
        EffectLayout {
            size: SizeF::new(content.w + (l + r) / scale, content.h + (t + b) / scale),
            content_origin: PointF::new(l / scale, t / scale),
        }
    }
}
