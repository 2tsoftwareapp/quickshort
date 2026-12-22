//! Headless document commands — everything the editor does to a file,
//! without a window:
//!
//!   quickshort annotate IN [--out OUT] [--rect X,Y,W,H]… [--arrow X1,Y1,X2,Y2]…
//!                      [--text X,Y=MSG]… [--step X,Y]… [--blur X,Y,W,H]… [effects]
//!   quickshort export   IN --out OUT [--quality N] [effects]
//!   quickshort info     FILE [--json]
//!   quickshort config   list | get KEY | set KEY VALUE | path
//!   quickshort list     [--limit N] [--json]
//!
//! IN is an image or a `.qsdoc`; OUT's extension picks the format
//! (png, jpg, webp, qsdoc). Coordinates are document units (image pixels
//! divided by the document scale — plain pixels for an image).

use anyhow::{bail, ensure, Context, Result};
use image::RgbaImage;
use qs_doc::{
    qsdoc, ArrowHead, BackgroundEffect, BlurMode, BorderEffect, ColorFilter, Document, Fill,
    ObjectKind, PointF, RectF, ShadowEffect, Stroke, TextStyle,
};
use std::path::{Path, PathBuf};

use crate::cli::{flag, wants_json};

const DEFAULT_COLOR: u32 = 0xFF3B30;

/// Every value of a repeatable `--name VALUE` flag, in order.
fn flags(args: &[String], name: &str) -> Vec<String> {
    args.windows(2)
        .filter(|w| w[0] == name)
        .map(|w| w[1].clone())
        .collect()
}

fn has(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

/// The input file: the first argument, which must not be a flag.
fn input(args: &[String]) -> Result<PathBuf> {
    match args.first() {
        Some(a) if !a.starts_with('-') => Ok(PathBuf::from(a)),
        _ => bail!("needs an input FILE as the first argument"),
    }
}

fn nums(s: &str, n: usize, what: &str) -> Result<Vec<f32>> {
    let v: Vec<f32> = s
        .split(',')
        .map(|p| p.trim().parse::<f32>())
        .collect::<std::result::Result<_, _>>()
        .with_context(|| format!("{what}: {s:?} is not a comma-separated list of numbers"))?;
    ensure!(v.len() == n, "{what}: expected {n} numbers, got {}", v.len());
    Ok(v)
}

fn rect_of(s: &str, what: &str) -> Result<RectF> {
    let v = nums(s, 4, what)?;
    Ok(RectF::new(v[0], v[1], v[2], v[3]))
}

fn hex(s: &str) -> Result<u32> {
    u32::from_str_radix(s.trim_start_matches('#'), 16)
        .ok()
        .filter(|c| *c <= 0xFF_FFFF)
        .with_context(|| format!("{s:?} is not an RRGGBB colour"))
}

fn num_flag(args: &[String], name: &str, default: f32) -> Result<f32> {
    match flag(args, name) {
        Some(v) => v.parse().with_context(|| format!("{name}: {v:?} is not a number")),
        None => Ok(default),
    }
}

fn load(path: &Path) -> Result<(Document, RgbaImage)> {
    if qsdoc::is_qsdoc(path) {
        let l = qsdoc::read(path).with_context(|| format!("open {}", path.display()))?;
        return Ok((l.doc, l.base));
    }
    let base = image::open(path)
        .with_context(|| format!("open {}", path.display()))?
        .to_rgba8();
    Ok((Document::new(base.width(), base.height(), 1.0), base))
}

/// Objects requested by flags, in a fixed order: `--objects` file, then
/// shapes, arrows, blurs, steps, text.
fn objects_from_args(args: &[String]) -> Result<Vec<ObjectKind>> {
    let rgb = match flag(args, "--color") {
        Some(c) => hex(&c)?,
        None => DEFAULT_COLOR,
    };
    let width = num_flag(args, "--width", 3.0)?;
    let stroke = Stroke::new(rgb, width);
    let mut out: Vec<ObjectKind> = Vec::new();

    if let Some(path) = flag(args, "--objects") {
        let text = std::fs::read_to_string(&path).with_context(|| format!("read {path}"))?;
        let more: Vec<ObjectKind> = serde_json::from_str(&text)
            .with_context(|| format!("{path}: expected a JSON array of objects"))?;
        out.extend(more);
    }
    for s in flags(args, "--rect") {
        out.push(ObjectKind::Rect {
            r: rect_of(&s, "--rect")?,
            stroke,
            fill: Fill::default(),
            radius: 1.5,
        });
    }
    for s in flags(args, "--ellipse") {
        out.push(ObjectKind::Ellipse {
            r: rect_of(&s, "--ellipse")?,
            stroke,
            fill: Fill::default(),
        });
    }
    for (name, arrow) in [("--arrow", true), ("--line", false)] {
        for s in flags(args, name) {
            let v = nums(&s, 4, name)?;
            let (a, b) = (PointF::new(v[0], v[1]), PointF::new(v[2], v[3]));
            out.push(if arrow {
                ObjectKind::Arrow { a, b, stroke, head: ArrowHead::default() }
            } else {
                ObjectKind::Line { a, b, stroke }
            });
        }
    }
    let mode = match flag(args, "--blur-mode").as_deref() {
        None | Some("pixelate") => BlurMode::Pixelate,
        Some("gaussian") => BlurMode::Gaussian,
        Some("solid") => BlurMode::Solid,
        Some(o) => bail!("--blur-mode: {o:?} is not pixelate, gaussian or solid"),
    };
    let strength = num_flag(args, "--strength", 12.0)?;
    for s in flags(args, "--blur") {
        out.push(ObjectKind::Blur { r: rect_of(&s, "--blur")?, mode, strength });
    }
    for s in flags(args, "--step") {
        let v = nums(&s, 2, "--step")?;
        out.push(ObjectKind::Step {
            center: PointF::new(v[0], v[1]),
            radius: 14.0,
            rgb,
            text_rgb: 0xFFFFFF,
        });
    }
    let style = TextStyle {
        px: num_flag(args, "--size", 18.0)?,
        bold: has(args, "--bold"),
        rgb,
        ..Default::default()
    };
    for s in flags(args, "--text") {
        let (pos, msg) = s
            .split_once('=')
            .with_context(|| format!("--text: {s:?} must look like X,Y=MESSAGE"))?;
        let v = nums(pos, 2, "--text")?;
        out.push(ObjectKind::Text {
            pos: PointF::new(v[0], v[1]),
            text: msg.to_string(),
            style,
            wrap_w: None,
            fill: Fill::default(),
        });
    }
    Ok(out)
}

fn apply_effects(doc: &mut Document, args: &[String]) -> Result<()> {
    if let Some(path) = flag(args, "--effects") {
        let text = std::fs::read_to_string(&path).with_context(|| format!("read {path}"))?;
        doc.effects = serde_json::from_str(&text)
            .with_context(|| format!("{path}: not a valid effects JSON object"))?;
    }
    if has(args, "--beautify") {
        doc.effects.background.get_or_insert_with(BackgroundEffect::default);
        doc.effects.shadow.get_or_insert_with(ShadowEffect::default);
    }
    if let Some(g) = flag(args, "--gradient") {
        let (a, b) = g
            .split_once(',')
            .with_context(|| "--gradient: expected RRGGBB,RRGGBB")?;
        let bg = doc.effects.background.get_or_insert_with(BackgroundEffect::default);
        bg.color_a = hex(a)?;
        bg.color_b = hex(b)?;
    }
    if let Some(p) = flag(args, "--padding") {
        let bg = doc.effects.background.get_or_insert_with(BackgroundEffect::default);
        bg.padding = p.parse().with_context(|| format!("--padding: {p:?} is not a number"))?;
    }
    if let Some(b) = flag(args, "--border") {
        let (color, w) = b.split_once(',').unwrap_or((&b, "4"));
        doc.effects.border = Some(BorderEffect {
            color: 0xFF00_0000 | hex(color)?,
            width: w.parse().with_context(|| format!("--border: width {w:?} is not a number"))?,
            ..Default::default()
        });
    }
    if has(args, "--shadow") {
        doc.effects.shadow.get_or_insert_with(ShadowEffect::default);
    }
    if let Some(f) = flag(args, "--filter") {
        doc.effects.color_filter = Some(match f.as_str() {
            "grayscale" => ColorFilter::Grayscale,
            "sepia" => ColorFilter::Sepia,
            "invert" => ColorFilter::Invert,
            o => bail!("--filter: {o:?} is not grayscale, sepia or invert"),
        });
    }
    Ok(())
}

/// Write `doc` over `base` to `out`; the extension picks the format.
fn write_out(out: &Path, doc: &Document, base: &RgbaImage, quality: u8) -> Result<(u32, u32)> {
    let ext = out
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    // whatever this replaces may show what has since been covered
    qs_library::thumbs::forget(out);
    if ext == "qsdoc" {
        let thumb = qsdoc::make_thumb(base);
        qsdoc::write(out, doc, base, Some(&thumb))?;
        return Ok((base.width(), base.height()));
    }
    let img = qs_render::render(doc, base);
    let dims = (img.width(), img.height());
    match ext.as_str() {
        "jpg" | "jpeg" => {
            let rgb = image::DynamicImage::ImageRgba8(img).to_rgb8();
            let mut f = std::fs::File::create(out).with_context(|| format!("create {}", out.display()))?;
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut f, quality)
                .encode_image(&rgb)
                .with_context(|| format!("write {}", out.display()))?;
        }
        "webp" => {
            let enc = webp::Encoder::from_rgba(img.as_raw(), img.width(), img.height());
            std::fs::write(out, &*enc.encode(quality as f32))
                .with_context(|| format!("write {}", out.display()))?;
        }
        "png" | "bmp" => img.save(out).with_context(|| format!("write {}", out.display()))?,
        other => bail!("unsupported output extension {other:?} (png, jpg, webp, bmp, qsdoc)"),
    }
    Ok(dims)
}

/// `annotate` and `export` share one pipeline: load, add objects, apply
/// effects, write. `export` just insists on an explicit `--out`.
pub fn render_cmd(args: &[String], explicit_out: bool) -> Result<()> {
    let inp = input(args)?;
    let (mut doc, base) = load(&inp)?;
    let added = objects_from_args(args)?;
    let n = added.len();
    for kind in added {
        doc.push(kind);
    }
    apply_effects(&mut doc, args)?;
    let out = match flag(args, "--out") {
        Some(o) => PathBuf::from(o),
        None if explicit_out => bail!("export needs --out FILE"),
        None => {
            let stem = inp.file_stem().and_then(|s| s.to_str()).unwrap_or("out");
            inp.with_file_name(format!("{stem}-annotated.png"))
        }
    };
    let quality = num_flag(args, "--quality", 90.0)?.clamp(1.0, 100.0) as u8;
    let (w, h) = write_out(&out, &doc, &base, quality)?;
    if wants_json(args) {
        println!(
            "{}",
            serde_json::json!({"out": out, "width": w, "height": h, "objects_added": n})
        );
    } else {
        println!("{}", out.display());
    }
    Ok(())
}

pub fn info(args: &[String]) -> Result<()> {
    let path = input(args)?;
    let (doc, base) = load(&path)?;
    let mut counts = std::collections::BTreeMap::<String, usize>::new();
    for o in &doc.objects {
        let ty = serde_json::to_value(&o.kind)
            .ok()
            .and_then(|v| v.get("type").and_then(|t| t.as_str().map(String::from)))
            .unwrap_or_else(|| "unknown".into());
        *counts.entry(ty).or_default() += 1;
    }
    let report = serde_json::json!({
        "file": path,
        "width": base.width(),
        "height": base.height(),
        "scale": doc.scale,
        "objects": doc.objects.len(),
        "by_type": counts,
        "effects": serde_json::to_value(&doc.effects)?,
        "title": doc.meta.title,
        "tags": doc.meta.tags,
        "has_ocr_text": !doc.meta.ocr_text.is_empty(),
    });
    if wants_json(args) {
        println!("{report}");
    } else {
        println!(
            "{}: {}×{} px, {} object(s) {:?}",
            path.display(),
            base.width(),
            base.height(),
            doc.objects.len(),
            counts
        );
    }
    Ok(())
}

pub fn config_cmd(args: &[String]) -> Result<()> {
    use crate::config::Config;
    let sub = args.first().map(String::as_str).unwrap_or("list");
    match sub {
        "path" => println!("{}", Config::path().display()),
        "list" => {
            let v = serde_json::to_value(Config::load())?;
            if wants_json(args) {
                println!("{v}");
            } else if let Some(m) = v.as_object() {
                for (k, val) in m {
                    println!("{k} = {val}");
                }
            }
        }
        "get" => {
            let key = args.get(1).context("config get needs KEY")?;
            let v = serde_json::to_value(Config::load())?;
            match v.get(key.as_str()) {
                Some(serde_json::Value::String(s)) => println!("{s}"),
                Some(other) => println!("{other}"),
                None => bail!("unknown config key {key:?} (see `quickshort config list`)"),
            }
        }
        "set" => {
            let key = args.get(1).context("config set needs KEY VALUE")?;
            let raw = args.get(2).context("config set needs KEY VALUE")?;
            let before = Config::load();
            let mut v = serde_json::to_value(&before)?;
            let slot = v
                .get_mut(key.as_str())
                .with_context(|| format!("unknown config key {key:?} (see `quickshort config list`)"))?;
            use serde_json::Value;
            *slot = match slot {
                Value::Bool(_) => Value::Bool(raw.parse().with_context(|| format!("{key}: {raw:?} is not true/false"))?),
                Value::Number(n) if n.is_f64() => serde_json::json!(raw.parse::<f64>().with_context(|| format!("{key}: {raw:?} is not a number"))?),
                Value::Number(_) => serde_json::json!(raw.parse::<i64>().with_context(|| format!("{key}: {raw:?} is not an integer"))?),
                Value::String(_) => Value::String(raw.clone()),
                _ => serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.clone())),
            };
            let after: Config = serde_json::from_value(v)
                .with_context(|| format!("{key}: {raw:?} is not an accepted value"))?;
            after.save_changes(&before);
            println!("{key} = {}", serde_json::to_value(&after)?[key.as_str()]);
        }
        other => bail!("config: unknown subcommand {other:?} (list, get, set, path)"),
    }
    Ok(())
}

pub fn list(args: &[String]) -> Result<()> {
    let dir = crate::config::Config::load().save_dir();
    let limit = num_flag(args, "--limit", 20.0)? as usize;
    let mut files: Vec<(std::time::SystemTime, PathBuf, u64)> = std::fs::read_dir(&dir)
        .with_context(|| format!("read {}", dir.display()))?
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.path()
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| matches!(x.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp" | "gif" | "mp4" | "qsdoc"))
        })
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            Some((m.modified().ok()?, e.path(), m.len()))
        })
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.0));
    files.truncate(limit);
    let secs = |t: std::time::SystemTime| {
        t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
    };
    if wants_json(args) {
        let items: Vec<_> = files
            .iter()
            .map(|(t, p, n)| serde_json::json!({"path": p, "bytes": n, "modified": secs(*t)}))
            .collect();
        println!("{}", serde_json::json!({"dir": dir, "files": items}));
    } else {
        for (_, p, n) in &files {
            println!("{n:>10}  {}", p.display());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sv(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn repeated_flags_keep_order() {
        let a = sv(&["in.png", "--rect", "1,2,3,4", "--rect", "5,6,7,8"]);
        assert_eq!(flags(&a, "--rect"), vec!["1,2,3,4", "5,6,7,8"]);
    }

    #[test]
    fn builds_objects_from_flags() {
        let a = sv(&[
            "in.png", "--rect", "10,10,50,40", "--arrow", "0,0,30,30", "--text", "5,5=hello, world",
            "--step", "9,9", "--blur", "1,1,8,8", "--color", "#00FF00",
        ]);
        let o = objects_from_args(&a).unwrap();
        assert_eq!(o.len(), 5);
        match &o[0] {
            ObjectKind::Rect { stroke, .. } => assert_eq!(stroke.rgb, 0x00FF00),
            other => panic!("expected rect, got {other:?}"),
        }
        assert!(matches!(&o[4], ObjectKind::Text { text, .. } if text == "hello, world"));
    }

    #[test]
    fn rejects_malformed_geometry() {
        assert!(objects_from_args(&sv(&["in.png", "--rect", "1,2,3"])).is_err());
        assert!(objects_from_args(&sv(&["in.png", "--text", "1,2 no equals"])).is_err());
        assert!(objects_from_args(&sv(&["in.png", "--color", "zzz", "--rect", "1,2,3,4"])).is_err());
    }

    #[test]
    fn effects_flags_set_expected_fields() {
        let mut doc = Document::new(10, 10, 1.0);
        apply_effects(&mut doc, &sv(&["--beautify", "--border", "112233,6", "--filter", "sepia"])).unwrap();
        assert!(doc.effects.background.is_some() && doc.effects.shadow.is_some());
        assert_eq!(doc.effects.border.as_ref().unwrap().width, 6.0);
        assert_eq!(doc.effects.color_filter, Some(ColorFilter::Sepia));
        assert!(apply_effects(&mut doc, &sv(&["--filter", "nope"])).is_err());
    }

    #[test]
    fn export_roundtrips_png_and_qsdoc() {
        let dir = std::env::temp_dir().join(format!("qs-cli-doc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("in.png");
        RgbaImage::from_pixel(40, 30, image::Rgba([255, 255, 255, 255])).save(&src).unwrap();
        let (png, qd) = (dir.join("out.png"), dir.join("out.qsdoc"));
        for out in [&png, &qd] {
            let a = sv(&[src.to_str().unwrap(), "--out", out.to_str().unwrap(), "--rect", "2,2,20,10"]);
            render_cmd(&a, true).unwrap();
        }
        assert_eq!(image::open(&png).unwrap().width(), 40);
        let (doc, _) = load(&qd).unwrap();
        assert_eq!(doc.objects.len(), 1);
        assert!(render_cmd(&sv(&[src.to_str().unwrap()]), true).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
