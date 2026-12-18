//! Webcam bubble compositing for Screen+Cam (#128): the newest camera
//! frame is masked into a circle / rounded-rect / squircle, outlined,
//! and drawn over the screen frame right before it hits the encoder —
//! so the mp4 carries the bubble baked in at the configured corner.

use image::{imageops, Rgba, RgbaImage};

/// Which corner the bubble hugs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    #[default]
    BottomRight,
}

/// Bubble outline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    Circle,
    #[default]
    Rounded,
    Squircle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bubble {
    pub corner: Corner,
    pub shape: Shape,
    /// Bubble diameter as a fraction of the frame's shorter side —
    /// resolution-independent, so the look survives 4K vs 720p.
    pub size_frac: f32,
    /// Edge margin as a fraction of the shorter side.
    pub margin_frac: f32,
    /// Mirror the camera horizontally — matches what presenters see in
    /// a mirror and keeps gestures pointing the intuitive way.
    pub mirror: bool,
    /// Border thickness in px (0 = none) and its color.
    pub border_px: u32,
    pub border: [u8; 3],
}

impl Default for Bubble {
    fn default() -> Self {
        Self {
            corner: Corner::default(),
            shape: Shape::default(),
            size_frac: 0.18,
            margin_frac: 0.03,
            mirror: true,
            border_px: 3,
            border: [255, 255, 255],
        }
    }
}

/// Draw `cam` into `frame` as the configured bubble. Tiny frames where
/// the bubble would eat >40% of the area are left alone — better no
/// bubble than no content.
pub fn draw(frame: &mut RgbaImage, cam: &RgbaImage, b: &Bubble) {
    let short = frame.width().min(frame.height()) as f32;
    let d = (short * b.size_frac.clamp(0.05, 0.40)).round() as u32;
    if d < 24 || (d * d) as f32 > (frame.width() * frame.height()) as f32 * 0.4 {
        return;
    }
    let margin = (short * b.margin_frac.clamp(0.0, 0.2)).round() as i64;
    let (x0, y0) = match b.corner {
        Corner::TopLeft => (margin, margin),
        Corner::TopRight => (frame.width() as i64 - d as i64 - margin, margin),
        Corner::BottomLeft => (margin, frame.height() as i64 - d as i64 - margin),
        Corner::BottomRight => (
            frame.width() as i64 - d as i64 - margin,
            frame.height() as i64 - d as i64 - margin,
        ),
    };

    // Square, center-cropped, optionally mirrored camera tile.
    let sq = cam.width().min(cam.height());
    let crop = imageops::crop_imm(
        cam,
        (cam.width() - sq) / 2,
        (cam.height() - sq) / 2,
        sq,
        sq,
    )
    .to_image();
    let crop = if b.mirror {
        imageops::flip_horizontal(&crop)
    } else {
        crop
    };
    let tile = imageops::resize(&crop, d, d, imageops::FilterType::Triangle);

    let r = d as f32 / 2.0;
    let border = b.border_px as f32;
    for py in 0..d {
        for px in 0..d {
            let (cx, cy) = (px as f32 + 0.5 - r, py as f32 + 0.5 - r);
            let inside = match b.shape {
                Shape::Circle => (cx * cx + cy * cy).sqrt() <= r,
                Shape::Rounded => in_rounded(cx, cy, r, 0.35),
                Shape::Squircle => in_squircle(cx, cy, r),
            };
            if !inside {
                continue;
            }
            // Radial distance to the rim — approximate for non-circular
            // shapes, fine for a few px of outline.
            let dist = r - (cx * cx + cy * cy).sqrt();
            let (fx, fy) = (x0 + px as i64, y0 + py as i64);
            if fx < 0 || fy < 0 || fx >= frame.width() as i64 || fy >= frame.height() as i64 {
                continue;
            }
            let px_out = frame.get_pixel_mut(fx as u32, fy as u32);
            if border > 0.0 && dist <= border {
                *px_out = Rgba([b.border[0], b.border[1], b.border[2], 255]);
            } else {
                *px_out = *tile.get_pixel(px, py);
            }
        }
    }
}

fn in_rounded(cx: f32, cy: f32, r: f32, k: f32) -> bool {
    // Rounded rect with corner radius k*r: inside the outer square and
    // inside the corner circles when in a corner quadrant.
    if cx.abs() > r || cy.abs() > r {
        return false;
    }
    let cr = r * k;
    let (ax, ay) = (cx.abs(), cy.abs());
    if ax <= r - cr || ay <= r - cr {
        return true;
    }
    let (dx, dy) = (ax - (r - cr), ay - (r - cr));
    dx * dx + dy * dy <= cr * cr
}

fn in_squircle(cx: f32, cy: f32, r: f32) -> bool {
    // |x|^4 + |y|^4 <= r^4 — the Apple-style squircle silhouette.
    let (x, y) = (cx * cx, cy * cy);
    x * x + y * y <= r * r * r * r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, c: [u8; 4]) -> RgbaImage {
        RgbaImage::from_pixel(w, h, Rgba(c))
    }

    #[test]
    fn circle_bubble_stamps_camera_pixels_in_the_corner() {
        let mut frame = solid(400, 300, [0, 0, 0, 255]);
        let cam = solid(640, 480, [200, 30, 30, 255]);
        draw(
            &mut frame,
            &cam,
            &Bubble {
                corner: Corner::BottomRight,
                shape: Shape::Circle,
                size_frac: 0.2,
                margin_frac: 0.03,
                mirror: false,
                border_px: 0,
                border: [255, 255, 255],
            },
        );
        // d = 60, corner at (340-9, 300-9)-ish: its center must be cam
        // red, the far top-left untouched black.
        let cx = 400 - 9 - 30;
        let cy = 300 - 9 - 30;
        assert_eq!(frame.get_pixel(cx, cy).0[0], 200);
        assert_eq!(frame.get_pixel(5, 5).0[0], 0);
        // Circle corners of the bubble box stay transparent (black).
        let bx = 400 - 9 - 60;
        let by = 300 - 9 - 60;
        assert_eq!(frame.get_pixel(bx + 2, by + 2).0[0], 0);
    }

    #[test]
    fn border_ring_uses_border_color() {
        let mut frame = solid(400, 300, [0, 0, 0, 255]);
        let cam = solid(640, 480, [10, 10, 10, 255]);
        draw(
            &mut frame,
            &cam,
            &Bubble {
                border_px: 4,
                border: [0, 255, 0],
                corner: Corner::TopLeft,
                ..Default::default()
            },
        );
        // d = 54 (300*0.18), margin 9 → bubble edge near (9+54/2, 9)
        // top center should be green border.
        let top_mid_x = 9 + 27;
        let mut found = false;
        for y in 9..20u32 {
            if frame.get_pixel(top_mid_x, y).0[1] == 255 {
                found = true;
                break;
            }
        }
        assert!(found, "no green border pixel on the bubble rim");
    }

    #[test]
    fn mirror_flips_the_tile() {
        let mut frame = solid(400, 300, [0, 0, 0, 255]);
        // Cam: left half red, right half blue.
        let mut cam = solid(100, 100, [255, 0, 0, 255]);
        for x in 50..100 {
            for y in 0..100 {
                cam.put_pixel(x, y, Rgba([0, 0, 255, 255]));
            }
        }
        let b = Bubble {
            mirror: true,
            shape: Shape::Rounded,
            border_px: 0,
            margin_frac: 0.0,
            size_frac: 0.3,
            ..Default::default()
        };
        draw(&mut frame, &cam, &b);
        // Bottom-right bubble, d=90 at x0=310. Mirrored: the bubble's
        // left side shows the cam's right (blue).
        assert_eq!(frame.get_pixel(315, 250).0[2], 255);
        assert_eq!(frame.get_pixel(395, 250).0[0], 255);
    }

    #[test]
    fn tiny_frame_is_left_alone() {
        let mut frame = solid(40, 30, [0, 0, 0, 255]);
        let cam = solid(64, 64, [255, 0, 0, 255]);
        draw(&mut frame, &cam, &Bubble::default());
        assert!(frame.pixels().all(|p| p.0 == [0, 0, 0, 255]));
    }
}
