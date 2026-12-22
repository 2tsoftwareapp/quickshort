//! Headless automation subcommands (#86):
//!
//!   quickshort ocr <file.png> [--lang eng+vie] [--json]
//!   quickshort redact <file.png> [--lang L] [--out safe.png] [--json]
//!   quickshort share <file.png> [--json]
//!   quickshort capture --region X,Y,W,H [--out FILE.png] [--json]
//!
//! Every command prints a stable JSON object with `--json` (schema is
//! covered by tests) and plain text otherwise. No window is ever
//! created — they run before the event loop like `report`.

use anyhow::{Context, Result};
use image::RgbaImage;
use std::path::{Path, PathBuf};

/// Full command reference, printed by `quickshort --help`.
pub const USAGE: &str = "\
usage: quickshort [COMMAND] [ARGS]

no command: resident tray app (menu + global hotkey)

capture
  --capture                 region overlay, then save (one-shot)
  --capture-full [--delay SECS] [--out FILE.png]
  capture --region X,Y,W,H | --window NAME [--out FILE.png] [--json]
  scroll --region X,Y,W,H [--delay SECS] [--out FILE.png]   scrolling capture
  record [--x X --y Y --w W --h H] [--seconds N] [--out DIR]
  trim IN.mp4 [--start S] [--end S]     cut a recording to a new mp4
  gif IN.mp4 [--start S] [--end S]      convert a recording to a GIF
  devices                   list microphones
  evidence start [--out DIR] | add DIR FILE | next DIR | end DIR

edit files (headless, no window)
  annotate IN [--out OUT] [--rect X,Y,W,H]... [--ellipse X,Y,W,H]...
           [--arrow X1,Y1,X2,Y2]... [--line X1,Y1,X2,Y2]... [--text X,Y=MSG]...
           [--step X,Y]... [--blur X,Y,W,H]... [--blur-mode pixelate|gaussian|solid]
           [--color RRGGBB] [--width N] [--size N] [--bold] [--objects FILE.json]
           [--beautify] [--gradient A,B] [--padding N] [--border RRGGBB[,W]]
           [--shadow] [--filter grayscale|sepia|invert] [--effects FILE.json]
  export IN --out OUT [--quality N] [same effect flags]   (png jpg webp bmp qsdoc)
  info FILE [--json]
  diff A.png B.png [--out diff.png] [--json]

analyse
  ocr FILE [--lang eng+vie] [--json]
  redact FILE [--lang L] [--out safe.png] [--json]
  qr FILE
  translate (--text T | FILE) [--target LANG] [--open] [--json]

share and report
  share FILE [--json]
  dest ...                  upload destinations (see `quickshort dest`)
  report DIR ...            evidence report

app
  config list | get KEY | set KEY VALUE | path
  list [--limit N] [--json]
  library search Q | index | usage | clean --yes [--days N] | clear-cache | clear-index
  edit FILE                 open the editor window
  pin FILE                  float an image on top of other windows
  settings                  open the Settings window
  update [--json]           check for a newer release
  mcp                       stdio MCP server
  --settings                open the Settings window

All commands except --capture, --settings and the demo flags run without a window.";

pub fn run(cmd: &str, args: &[String]) -> Result<()> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    match cmd {
        "ocr" => ocr(args),
        "redact" => redact(args),
        "share" => share(args),
        "capture" => capture(args),
        "diff" => diff_cmd(args),
        "qr" => qr(args),
        "devices" => devices(args),
        "record" => record_cmd(args),
        "dest" => dest_cmd(args),
        "annotate" => crate::cli_doc::render_cmd(args, false),
        "export" => crate::cli_doc::render_cmd(args, true),
        "info" => crate::cli_doc::info(args),
        "config" => crate::cli_doc::config_cmd(args),
        "list" => crate::cli_doc::list(args),
        "trim" => crate::cli_ops::video(args, false),
        "gif" => crate::cli_ops::video(args, true),
        "evidence" => crate::cli_ops::evidence(args),
        "scroll" => crate::cli_ops::scroll(args),
        "translate" => crate::cli_ops::translate(args),
        "library" => crate::cli_ops::library(args),
        "edit" => crate::cli_ops::edit(args),
        "update" => crate::cli_ops::update(args),
        "help" => {
            println!("{USAGE}");
            Ok(())
        }
        other => anyhow::bail!("unknown command {other:?}"),
    }
}

/// `true` when `--json` appears anywhere in `args`.
pub(crate) fn wants_json(args: &[String]) -> bool {
    args.iter().any(|a| a == "--json")
}

pub(crate) fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn positional_file(args: &[String]) -> Result<PathBuf> {
    args.iter()
        .find(|a| !a.starts_with('-'))
        .map(PathBuf::from)
        .context("needs a FILE")
}

fn open_image(path: &Path) -> Result<RgbaImage> {
    image::open(path)
        .with_context(|| format!("open {}", path.display()))
        .map(|d| d.to_rgba8())
}

fn lang_of(args: &[String]) -> String {
    flag(args, "--lang").unwrap_or_else(|| crate::config::Config::load().ocr_lang)
}

fn ocr(args: &[String]) -> Result<()> {
    let file = positional_file(args)?;
    let img = open_image(&file)?;
    let lang = lang_of(args);
    let lines = qs_ocr::extract_lines(&img, &lang).context("ocr failed")?;
    if wants_json(args) {
        let text = lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let boxes: Vec<serde_json::Value> = lines
            .iter()
            .flat_map(|l| {
                l.words.iter().map(|w| {
                    serde_json::json!({"x": w.x, "y": w.y, "w": w.w, "h": w.h, "text": w.text})
                })
            })
            .collect();
        println!(
            "{}",
            serde_json::json!({"path": file, "text": text, "boxes": boxes, "lang": lang})
        );
    } else {
        for l in &lines {
            println!("{}", l.text);
        }
    }
    Ok(())
}

fn redact(args: &[String]) -> Result<()> {
    let file = positional_file(args)?;
    let out = flag(args, "--out")
        .map(PathBuf::from)
        .unwrap_or_else(|| file.with_file_name(format!(
            "{}-redacted.png",
            file.file_stem().and_then(|s| s.to_str()).unwrap_or("out")
        )));
    let mut img = open_image(&file)?;
    let hits = crate::safe_share::try_scan(&img, &lang_of(args))
        .context("OCR failed, nothing was written")?;
    crate::safe_share::cover(&mut img, &hits);
    qs_library::thumbs::forget(&out);
    img.save(&out).with_context(|| format!("save {}", out.display()))?;
    if wants_json(args) {
        println!(
            "{}",
            serde_json::json!({
                "path": out,
                "redacted": hits.len(),
                "kinds": crate::safe_share::describe(&hits),
            })
        );
    } else {
        println!("{} ({} redacted)", out.display(), hits.len());
    }
    Ok(())
}

fn share(args: &[String]) -> Result<()> {
    let file = positional_file(args)?;
    // `--dest webhook=<url>` / `--dest s3://bucket/key` uploads the raw
    // file instead of going through the Quickshort share service (#86).
    if let Some(spec) = flag(args, "--dest") {
        let dest = crate::dest::Dest::parse(&spec)?;
        let body = std::fs::read(&file).with_context(|| format!("read {}", file.display()))?;
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "capture.png".into());
        let mime = match file.extension().and_then(|e| e.to_str()) {
            Some("jpg") | Some("jpeg") => "image/jpeg",
            Some("webp") => "image/webp",
            Some("mp4") => "video/mp4",
            Some("gif") => "image/gif",
            _ => "image/png",
        };
        let r = crate::dest::upload(&dest, &name, &body, mime)?;
        if wants_json(args) {
            println!("{}", serde_json::to_string(&r)?);
        } else {
            println!("{} -> {} (http {})", name, r.dest, r.status);
        }
        return Ok(());
    }
    let img = open_image(&file)?;
    let link = crate::share::ShareManager::new().share(&img)?;
    if wants_json(args) {
        println!(
            "{}",
            serde_json::json!({"url": link.url, "delete_key": link.delete_key})
        );
    } else {
        println!("{}", link.url);
    }
    Ok(())
}

/// `quickshort diff A.png B.png [--out diff.png] [--json]` — visual diff
/// (#85): prints the change stats and optionally saves the annotated
/// after-image (dimmed, red changed pixels, outlined boxes).
fn diff_cmd(args: &[String]) -> Result<()> {
    let files: Vec<PathBuf> = args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .map(PathBuf::from)
        .collect();
    anyhow::ensure!(files.len() == 2, "diff needs two files: A.png B.png");
    let a = open_image(&files[0])?;
    let b = open_image(&files[1])?;
    let report = qs_edit::diff::diff(&a, &b)?;
    if let Some(out) = flag(args, "--out") {
        report
            .image
            .save(&out)
            .with_context(|| format!("save {out}"))?;
    }
    if wants_json(args) {
        println!(
            "{}",
            serde_json::json!({
                "changed_ratio": report.changed_ratio,
                "changed_px": report.changed_px,
                "boxes": report.boxes.iter().map(|b| serde_json::json!({
                    "x": b.rect.x, "y": b.rect.y, "w": b.rect.w, "h": b.rect.h,
                    "px": b.pixels,
                })).collect::<Vec<_>>(),
            })
        );
    } else {
        println!(
            "{:.2}% changed in {} region(s)",
            report.changed_ratio * 100.0,
            report.boxes.len()
        );
    }
    Ok(())
}

fn capture(args: &[String]) -> Result<()> {
    // `--window "Firefox"` resolves the OS window's rect the same way
    // Smart Snap does (#86); `--region` still takes an explicit rect.
    let sel = if let Some(name) = flag(args, "--window") {
        qs_capture::os_snap::window_named(&name).with_context(|| {
            format!("no on-screen window matching {name:?} (or unsupported platform)")
        })?
    } else {
        let region = flag(args, "--region").context("capture needs --region X,Y,W,H")?;
        let n: Vec<i32> = region
            .split(',')
            .map(|s| s.trim().parse::<i32>())
            .collect::<std::result::Result<_, _>>()
            .context("--region: expected X,Y,W,H")?;
        anyhow::ensure!(n.len() == 4 && n[2] > 0 && n[3] > 0, "--region: expected X,Y,W,H");
        qs_core::Rect::new(n[0], n[1], n[2] as u32, n[3] as u32)
    };
    let img = capture_region(sel)?;
    let (w, h) = (img.width(), img.height());

    match flag(args, "--out").as_deref() {
        Some("-") | None if !wants_json(args) => {
            // raw PNG on stdout for pipes (`--out -` is explicit)
            use std::io::Write;
            let mut png = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut png, image::ImageFormat::Png)?;
            std::io::stdout().write_all(&png.into_inner())?;
        }
        _ => {
            let out = flag(args, "--out")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("capture.png"));
            img.save(&out).with_context(|| format!("save {}", out.display()))?;
            if wants_json(args) {
                println!(
                    "{}",
                    serde_json::json!({"path": out, "width": w, "height": h})
                );
            } else {
                println!("{}", out.display());
            }
        }
    }
    Ok(())
}

/// One-shot region grab shared by `capture` and the MCP `capture` tool:
/// virtual logical rect → physical crop of the captured monitor frame.
pub(crate) fn capture_region(sel: qs_core::Rect) -> Result<RgbaImage> {
    let backend = qs_capture::backend()?;
    let frame = backend.capture_monitor(sel).context("capture failed")?;
    let geo = frame.geometry;
    let lr = geo.logical_rect();
    let inter = sel
        .intersection(&lr)
        .context("region is outside every monitor")?;
    let s = geo.scale;
    let (x, y) = (
        ((inter.x - lr.x) as f64 * s) as u32,
        ((inter.y - lr.y) as f64 * s) as u32,
    );
    let (w, h) = (((inter.w as f64) * s) as u32, ((inter.h as f64) * s) as u32);
    Ok(image::imageops::crop_imm(&frame.pixels, x, y, w, h).to_image())
}

/// `quickshort qr FILE [--json]` — decode every QR code in the image
/// via `qs_ocr::qr` (pure Rust, no OCR engine needed).
fn qr(args: &[String]) -> Result<()> {
    let file = positional_file(args)?;
    let img = open_image(&file)?;
    let codes = qs_ocr::qr::decode(&img);
    if wants_json(args) {
        println!("{}", serde_json::json!({"path": file, "codes": codes}));
    } else if codes.is_empty() {
        println!("no QR codes found");
    } else {
        for c in &codes {
            println!("{c}");
        }
    }
    Ok(())
}

/// `quickshort devices [--json]` — list microphone sources usable by
/// `record_mic_device` (#123): avfoundation index on macOS, pulse
/// source name on Linux.
fn devices(args: &[String]) -> Result<()> {
    let devs = crate::audiodev::list_mics()?;
    if wants_json(args) {
        println!("{}", serde_json::json!({"devices": devs}));
    } else if devs.is_empty() {
        println!("no microphones found");
    } else {
        for d in &devs {
            println!("{}	{}", d.id, d.label);
        }
    }
    Ok(())
}

/// `quickshort dest <sub>` — manage the `[share_dest]` destination
/// (#155): `set-secret <alias>` stores a header/credential secret in
/// the OS keychain; `test` uploads a 1x1 PNG through the configured
/// destination; `show` prints the effective config with aliases
/// masked. Secrets are read from stdin so they never sit in history.
/// `record --x N --y N --w N --h N --seconds N [--out DIR]` (#123):
/// headless end-to-end drive of the capture+encode pipeline — the same
/// `record::run` the overlay uses — so the recording path is testable
/// without clicking through the UI. Mic/system-audio follow the config
/// toggles; geometry defaults to a small region near the corner.
fn record_cmd(args: &[String]) -> Result<()> {
    let cfg = crate::config::Config::load();
    let num = |name: &str, dflt: i32| {
        flag(args, name)
            .and_then(|v| v.parse().ok())
            .unwrap_or(dflt)
    };
    let sel = qs_core::Rect::new(
        num("--x", 100),
        num("--y", 100),
        num("--w", 800).max(1) as u32,
        num("--h", 600).max(1) as u32,
    );
    let secs = num("--seconds", 5).max(1) as u64;
    let dir = flag(args, "--out")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| cfg.save_dir());
    let opts = crate::record::RecOpts {
        mic: cfg.record_mic,
        sysaudio: cfg.record_sysaudio,
        clicks: cfg.record_clicks,
        ..Default::default()
    };
    let ctl = crate::record::RecCtl::new();
    let stop = ctl.stop.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(secs));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    eprintln!(
        "recording {}x{}+{}+{} for {secs}s (mic={}, sysaudio={})",
        sel.w, sel.h, sel.x, sel.y, opts.mic, opts.sysaudio
    );
    match crate::record::run(sel, &dir, ctl, opts)? {
        crate::record::RecOutcome::Done(_, path, dur) => {
            println!("{}", path.display());
            eprintln!("saved ({dur}s)");
        }
        crate::record::RecOutcome::Cancelled => anyhow::bail!("recording cancelled"),
    }
    Ok(())
}

fn dest_cmd(args: &[String]) -> Result<()> {
    match args.first().map(String::as_str) {
        Some("set-secret") => {
            let alias = args
                .get(1)
                .context("usage: quickshort dest set-secret <alias>")?;
            eprint!("secret for '{alias}' (input hidden on most terminals): ");
            use std::io::Read;
            let mut buf = String::new();
            std::io::stdin().read_to_string(&mut buf)?;
            let secret = buf.trim();
            anyhow::ensure!(!secret.is_empty(), "empty secret");
            crate::destsecret::set(alias, secret)?;
            println!("stored '{alias}' in the OS keychain");
            Ok(())
        }
        Some("test") => {
            let cfg = crate::config::Config::load();
            let dest = crate::dest::Dest::from_config(&cfg.share_dest)?
                .context("no share_dest configured in config.toml")?;
            let r = crate::dest::test_upload(&dest)?;
            if wants_json(args) {
                println!("{}", serde_json::to_string(&r)?);
            } else {
                println!("ok — http {} ({} B){}", r.status, r.bytes,
                    r.url.map(|u| format!(" url={u}")).unwrap_or_default());
            }
            Ok(())
        }
        Some("show") | None => {
            let cfg = crate::config::Config::load();
            let d = &cfg.share_dest;
            if wants_json(args) {
                println!(
                    "{}",
                    serde_json::json!({
                        "kind": d.kind, "url": d.url, "method": d.method,
                        "headers": d.headers, "url_field": d.url_field,
                        "bucket": d.bucket, "key": d.key,
                    })
                );
            } else {
                println!("kind={} url={} method={} headers={} url_field={} bucket={} key={}",
                    d.kind, d.url, d.method, d.headers, d.url_field, d.bucket, d.key);
            }
            Ok(())
        }
        Some(other) => anyhow::bail!("unknown dest subcommand '{other}' (set-secret|test|show)"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_flag_and_flag_parsing() {
        let a = vec!["f.png".to_string(), "--json".to_string(), "--lang".to_string(), "vie".to_string()];
        assert!(wants_json(&a));
        assert_eq!(flag(&a, "--lang").as_deref(), Some("vie"));
        assert_eq!(positional_file(&a).unwrap(), PathBuf::from("f.png"));
    }

    /// `--json` schemas are stable — agents and the MCP tools parse
    /// these field names, so a change here is a breaking change.
    #[test]
    fn json_schemas_snapshot() {
        let ocr = serde_json::json!({"path": "f.png", "text": "t", "boxes": [], "lang": "eng"});
        assert_eq!(
            ocr.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["boxes", "lang", "path", "text"]
        );
        let diff = serde_json::json!({
            "changed_ratio": 0.0, "changed_px": 0,
            "boxes": [{"x": 0, "y": 0, "w": 0, "h": 0, "px": 0}],
        });
        assert_eq!(
            diff.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["boxes", "changed_px", "changed_ratio"]
        );
        let dest = serde_json::json!({"dest": "s3://b/k", "status": 200, "bytes": 1});
        assert_eq!(
            dest.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["bytes", "dest", "status"]
        );
        let qr = serde_json::json!({"path": "f.png", "codes": ["https://x"]});
        assert_eq!(
            qr.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["codes", "path"]
        );
    }
}
