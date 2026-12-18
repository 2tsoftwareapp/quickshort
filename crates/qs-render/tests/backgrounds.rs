use image::{Rgba, RgbaImage};
use qs_doc::Document;
use qs_render::render;

fn effected(w: u32, h: u32, effects: serde_json::Value) -> Document {
    let mut value = serde_json::to_value(Document::new(w, h, 1.0)).unwrap();
    value["effects"] = effects;
    Document::from_json(&value.to_string()).unwrap()
}

#[test]
fn color_variant_fills_a_flat_backdrop() {
    let d = effected(
        8,
        6,
        serde_json::json!({"background":{"padding":4.0,"color_a":0x112233,"color_b":0xABCDEF,"variant":"color"}}),
    );
    let out = render(&d, &RgbaImage::from_pixel(8, 6, Rgba([9, 9, 9, 255])));
    assert_eq!(out.dimensions(), (16, 14));
    // every corner pixel is exactly color_a — color_b is unused
    for &(x, y) in &[(0, 0), (15, 0), (0, 13), (15, 13)] {
        assert_eq!(out.get_pixel(x, y).0, [0x11, 0x22, 0x33, 255]);
    }
}

#[test]
fn missing_variant_still_renders_as_gradient() {
    // documents written before #129 carry no variant field
    let d = effected(
        8,
        6,
        serde_json::json!({"background":{"padding":4.0,"color_a":0xFF0000,"color_b":0x0000FF}}),
    );
    let out = render(&d, &RgbaImage::from_pixel(8, 6, Rgba([9, 9, 9, 255])));
    let tl = out.get_pixel(0, 0).0;
    let br = out.get_pixel(15, 13).0;
    assert_eq!(tl, [255, 0, 0, 255]);
    assert_eq!(br, [0, 0, 255, 255]);
}

#[test]
fn wallpaper_differs_from_gradient_with_the_same_colors() {
    let fx = |variant: &str| {
        let d = effected(
            40,
            30,
            serde_json::json!({"background":{"padding":8.0,"color_a":0x202020,"color_b":0xFF8800,"variant":variant}}),
        );
        render(&d, &RgbaImage::from_pixel(40, 30, Rgba([9, 9, 9, 255])))
    };
    let grad = fx("gradient");
    let wall = fx("wallpaper");
    assert_ne!(grad.as_raw(), wall.as_raw());
    // a spot outside every blob keeps the base color…
    let gap = wall.get_pixel(3, 37).0; // ~ (0.05, 0.80) of the 56×46 canvas
    assert_eq!(gap[3], 255);
    assert!((gap[0] as i32 - 0x20).abs() <= 8, "{gap:?}");
    // …and background inside the first blob picks up the blob color
    // (kept off the content rect, which spans 8..48 × 8..38)
    let blob = wall.get_pixel(8, 2).0; // ~ (0.14, 0.04) — inside blob 1
    assert!(blob[0] > 80, "{blob:?}");
}

#[test]
fn blur_variant_derives_the_backdrop_from_the_content() {
    let d = effected(
        40,
            30,
            serde_json::json!({"background":{"padding":8.0,"variant":"blur"}}),
    );
    // a red content image should bleed a red-tinted backdrop
    let out = render(&d, &RgbaImage::from_pixel(40, 30, Rgba([220, 30, 30, 255])));
    let corner = out.get_pixel(0, 0).0;
    assert_eq!(corner[3], 255);
    assert!(corner[0] > corner[2] + 60, "{corner:?}");
}
