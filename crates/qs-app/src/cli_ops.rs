//! Headless commands for the remaining app features:
//!
//!   quickshort trim IN.mp4 [--start S] [--end S]     cut a recording to a new mp4
//!   quickshort gif IN.mp4 [--start S] [--end S]      convert a recording to a GIF
//!   quickshort evidence start [--out DIR]            new evidence session folder
//!   quickshort evidence add DIR FILE                 file the next shot of the case
//!   quickshort evidence next DIR | end DIR           stitch the case (and move on)
//!   quickshort scroll --region X,Y,W,H [--out F]     scrolling capture
//!   quickshort translate (--text T | FILE) [--target L] [--open]
//!   quickshort library search Q | index | usage | clean --yes | clear-cache | clear-index
//!   quickshort edit FILE                             open the editor window
//!   quickshort update                                check for a newer release

use anyhow::{bail, ensure, Context, Result};
use std::path::{Path, PathBuf};

use crate::cli::{flag, wants_json};
use crate::config::Config;

fn path_arg(args: &[String], i: usize, what: &str) -> Result<PathBuf> {
    args.get(i)
        .filter(|a| !a.starts_with('-'))
        .map(PathBuf::from)
        .with_context(|| format!("needs {what}"))
}

fn secs_flag(args: &[String], name: &str) -> Result<Option<f64>> {
    flag(args, name)
        .map(|v| {
            v.parse::<f64>()
                .ok()
                .filter(|s| s.is_finite() && *s >= 0.0)
                .with_context(|| format!("{name}: {v:?} is not a non-negative number of seconds"))
        })
        .transpose()
}

/// `trim` (mp4) and `gif`: both read the optional `--start`/`--end` range.
pub fn video(args: &[String], gif: bool) -> Result<()> {
    use qs_platform::video::{self, Range};
    let inp = path_arg(args, 0, "an input video FILE as the first argument")?;
    ensure!(inp.exists(), "{} does not exist", inp.display());
    let (start, end) = (secs_flag(args, "--start")?, secs_flag(args, "--end")?);
    let range = if start.is_some() || end.is_some() {
        let total = video::duration_secs(&inp).map_err(anyhow::Error::msg)?;
        let r = Range { start: start.unwrap_or(0.0), end: end.unwrap_or(total).min(total) };
        ensure!(r.start < r.end, "--start must be before --end (video is {total:.1}s)");
        Some(r)
    } else {
        None
    };
    let out = if gif {
        video::gif(&inp, range)
    } else {
        let r = range.context("trim needs --start and/or --end")?;
        video::trim(&inp, r)
    }
    .map_err(anyhow::Error::msg)?;
    if wants_json(args) {
        println!("{}", serde_json::json!({ "out": out }));
    } else {
        println!("{}", out.display());
    }
    Ok(())
}

pub fn evidence(args: &[String]) -> Result<()> {
    use crate::evidence::{mark_done, Session};
    match args.first().map(String::as_str) {
        Some("start") => {
            let root = flag(args, "--out")
                .map(PathBuf::from)
                .unwrap_or_else(|| Config::load().save_dir());
            let s = Session::start(&root)?;
            println!("{}", s.dir.display());
        }
        Some("add") => {
            let dir = path_arg(args, 1, "a session DIR")?;
            let file = path_arg(args, 2, "a FILE to add")?;
            let mut s = Session::resume(&dir)?;
            let dest = s.next_path();
            std::fs::copy(&file, &dest)
                .with_context(|| format!("copy {} to {}", file.display(), dest.display()))?;
            println!("{}", dest.display());
        }
        Some(sub @ ("next" | "end")) => {
            let dir = path_arg(args, 1, "a session DIR")?;
            let mut s = Session::resume(&dir)?;
            let case = s.case_id();
            let stitched = if sub == "next" {
                s.next_case()
            } else {
                s.finish();
                None
            };
            mark_done(&dir, &case)?;
            match stitched {
                Some(p) => println!("{}", p.display()),
                None if sub == "next" => eprintln!("{case}: fewer than two shots, nothing to stitch"),
                None => println!("{}", dir.display()),
            }
        }
        _ => bail!("evidence: expected start | add DIR FILE | next DIR | end DIR"),
    }
    Ok(())
}

pub fn scroll(args: &[String]) -> Result<()> {
    let v = flag(args, "--region").context("scroll needs --region X,Y,W,H")?;
    let n: Vec<i32> = v
        .split(',')
        .map(|p| p.trim().parse::<i32>())
        .collect::<std::result::Result<_, _>>()
        .with_context(|| format!("--region: {v:?} is not X,Y,W,H"))?;
    ensure!(n.len() == 4 && n[2] > 0 && n[3] > 0, "--region: expected X,Y,W,H with positive size");
    let delay = secs_flag(args, "--delay")?.unwrap_or(3.0);
    eprintln!("{} (starting in {delay}s)", crate::scroll::HINT);
    std::thread::sleep(std::time::Duration::from_secs_f64(delay));
    let img = crate::scroll::run(
        qs_core::Rect::new(n[0], n[1], n[2] as u32, n[3] as u32),
        &Default::default(),
    )?;
    let out = match flag(args, "--out") {
        Some(o) => PathBuf::from(o),
        None => {
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs();
            Config::load().save_dir().join(format!("quickshort-{ts}.png"))
        }
    };
    img.save(&out).with_context(|| format!("save {}", out.display()))?;
    if wants_json(args) {
        println!("{}", serde_json::json!({"out": out, "width": img.width(), "height": img.height()}));
    } else {
        println!("{}", out.display());
    }
    Ok(())
}

pub fn translate(args: &[String]) -> Result<()> {
    let text = match flag(args, "--text") {
        Some(t) => t,
        None => {
            let file = path_arg(args, 0, "--text TEXT or an image FILE")?;
            let img = image::open(&file)
                .with_context(|| format!("open {}", file.display()))?
                .to_rgba8();
            let lang = flag(args, "--lang").unwrap_or_else(|| Config::load().ocr_lang);
            qs_ocr::extract_lines(&img, &lang)
                .context("ocr failed")?
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("\n")
        }
    };
    ensure!(!text.trim().is_empty(), "no text to translate");
    let (sent, cut) = qs_platform::translate::clip(&text);
    let target = flag(args, "--target").or_else(qs_platform::translate::target_from_env);
    let url = qs_platform::translate::url(sent, target.as_deref());
    if cut {
        eprintln!("text was cut to {} characters", qs_platform::translate::MAX_CHARS);
    }
    if has_flag(args, "--open") {
        qs_platform::translate::open(&url).context("open the browser")?;
    }
    if wants_json(args) {
        println!("{}", serde_json::json!({"url": url, "truncated": cut}));
    } else {
        println!("{url}");
    }
    Ok(())
}

fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

pub fn library(args: &[String]) -> Result<()> {
    let cfg = Config::load();
    let dir = cfg.save_dir();
    match args.first().map(String::as_str) {
        Some("search") => {
            let q = args.get(1).context("library search needs a QUERY")?;
            let hits = qs_library::memory::Memory::open_default()?.search(q)?;
            if wants_json(args) {
                println!("{}", serde_json::json!({"query": q, "results": hits}));
            } else {
                hits.iter().for_each(|h| println!("{h}"));
            }
        }
        Some("index") => {
            let mem = qs_library::memory::Memory::open_default()?;
            let lang = flag(args, "--lang").unwrap_or_else(|| cfg.ocr_lang.clone());
            let (mut done, mut skipped) = (0usize, 0usize);
            for e in std::fs::read_dir(&dir)
                .with_context(|| format!("read {}", dir.display()))?
                .flatten()
            {
                let p = e.path();
                if p.extension().is_none_or(|x| x != "png") {
                    continue;
                }
                if !mem.stale(&p)? {
                    skipped += 1;
                    continue;
                }
                let Ok(img) = image::open(&p).map(|i| i.to_rgba8()) else { continue };
                match qs_ocr::extract_lines(&img, &lang) {
                    Ok(lines) => {
                        let text = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
                        mem.upsert(&p, &text)?;
                        done += 1;
                    }
                    Err(e) => eprintln!("skip {}: {e:#}", p.display()),
                }
            }
            println!("indexed {done}, up to date {skipped}");
        }
        Some("usage") => {
            let b = crate::sweep::breakdown(&dir);
            println!(
                "{}",
                serde_json::json!({"dir": dir, "media": b.media, "thumbs": b.thumbs, "index": b.index, "recovery": b.recovery})
            );
        }
        Some("clean") => {
            let days = match flag(args, "--days") {
                Some(d) => d.parse::<u32>().with_context(|| format!("--days: {d:?} is not a whole number"))?,
                None => cfg.keep_days,
            };
            ensure!(days > 0, "no retention period: pass --days N or set keep_days (`config set keep_days 30`)");
            ensure!(
                has_flag(args, "--yes"),
                "this deletes captures older than {days} days from {} (favorites and tagged ones are kept); add --yes to confirm",
                dir.display()
            );
            println!("removed {}", crate::actions::cleanup_captures(&dir, days));
        }
        Some("clear-cache") => println!("freed {} bytes", crate::sweep::clear_caches()),
        Some("clear-index") => {
            qs_library::memory::Memory::open_default()?.clear()?;
            println!("search index cleared");
        }
        _ => bail!("library: expected search Q | index | usage | clean --yes | clear-cache | clear-index"),
    }
    Ok(())
}

pub fn edit(args: &[String]) -> Result<()> {
    let p = path_arg(args, 0, "a FILE to open")?;
    ensure!(p.exists(), "{} does not exist", p.display());
    crate::actions::open_editor(Path::new(&p));
    Ok(())
}

pub fn update(args: &[String]) -> Result<()> {
    let latest = crate::update::check()?;
    let current = env!("CARGO_PKG_VERSION");
    if wants_json(args) {
        println!(
            "{}",
            serde_json::json!({"current": current, "latest": latest.as_ref().map(|r| r.version.clone())})
        );
    } else {
        match latest {
            Some(r) => println!("update available: {current} -> {}", r.version),
            None => println!("up to date ({current})"),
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
    fn evidence_cli_files_shots_and_stitches() {
        let root = std::env::temp_dir().join(format!("qs-cli-ev-{}", std::process::id()));
        let dir = root.join("session");
        std::fs::create_dir_all(&dir).unwrap();
        let shot = root.join("shot.png");
        image::RgbaImage::from_pixel(20, 10, image::Rgba([9, 9, 9, 255])).save(&shot).unwrap();
        let (d, s) = (dir.to_str().unwrap(), shot.to_str().unwrap());
        evidence(&sv(&["add", d, s])).unwrap();
        evidence(&sv(&["add", d, s])).unwrap();
        evidence(&sv(&["next", d])).unwrap();
        assert!(dir.join("TC-001_all.png").exists());
        evidence(&sv(&["add", d, s])).unwrap();
        assert!(dir.join("TC-002_01.png").exists(), "a closed case must not take new shots");
        assert!(evidence(&sv(&["bogus"])).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn video_and_scroll_validate_arguments_before_touching_anything() {
        assert!(video(&sv(&["/definitely/missing.mp4", "--start", "1"]), false).is_err());
        assert!(video(&sv(&["--start", "1"]), false).is_err());
        assert!(scroll(&sv(&[])).is_err());
        assert!(scroll(&sv(&["--region", "1,2,0,5"])).is_err());
    }

    #[test]
    fn translate_rejects_empty_text_and_builds_a_url() {
        assert!(translate(&sv(&["--text", "   "])).is_err());
        assert!(translate(&sv(&["--text", "xin chào", "--target", "en"])).is_ok());
    }
}
