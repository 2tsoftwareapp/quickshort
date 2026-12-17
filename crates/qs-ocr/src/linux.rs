//! Linux OCR via the `tesseract` binary (package `tesseract-ocr`).
//! No FFI — pipe a PNG to its stdin, read text from stdout.

use anyhow::{Context, Result};
use image::RgbaImage;
use std::io::Write;
use std::process::{Command, Stdio};

fn encode_png(img: &RgbaImage) -> Result<Vec<u8>> {
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png)
        .context("encode png for tesseract")?;
    Ok(png.into_inner())
}

/// Longest edge handed to the OSD script detector. Detection only picks a
/// language pack, so it does not need capture resolution; measured on a
/// 3840px-wide frame the OSD pass drops ~1.7s → ~0.6s at 1200px. The
/// recognition pass still gets the full-resolution PNG.
const DETECT_MAX_DIM: u32 = 1200;

/// `detect_size(w, h)`: unchanged at or under the cap, aspect-preserved
/// (never zero) above it.
fn detect_size(w: u32, h: u32) -> (u32, u32) {
    let longest = w.max(h);
    if longest <= DETECT_MAX_DIM {
        return (w, h);
    }
    let s = DETECT_MAX_DIM as f64 / longest as f64;
    (
        ((w as f64 * s).round() as u32).max(1),
        ((h as f64 * s).round() as u32).max(1),
    )
}

/// PNG for the OSD pass: the capture downscaled to `detect_size`, or the
/// capture itself when already small.
fn detect_png(img: &RgbaImage) -> Result<Vec<u8>> {
    let (w, h) = detect_size(img.width(), img.height());
    if (w, h) == (img.width(), img.height()) {
        return encode_png(img);
    }
    let small = image::imageops::resize(img, w, h, image::imageops::FilterType::Triangle);
    encode_png(&small)
}

/// Full-resolution PNG for recognition plus the resolved `-l` value,
/// shared by both entry points so encoding and language resolution
/// cannot drift between them.
fn prepare(img: &RgbaImage, lang: &str) -> Result<(Vec<u8>, String)> {
    let lang = if lang.is_empty() || lang == "auto" {
        detect_lang(&detect_png(img)?)?
    } else {
        lang.to_string()
    };
    Ok((encode_png(img)?, lang))
}

pub fn extract(img: &RgbaImage, lang: &str) -> Result<String> {
    let (png, lang) = prepare(img, lang)?;
    run_tesseract(&png, &["-l", &lang], &[])
}

/// Run tesseract with args before `stdin stdout` and config names after
/// it (e.g. `tsv`); returns stdout. `timeout` wrapper so a pathological
/// frame can never hang the action.
fn run_tesseract(png: &[u8], extra: &[&str], configs: &[&str]) -> Result<String> {
    let mut args = vec!["60", "tesseract"];
    args.extend_from_slice(extra);
    args.extend_from_slice(&["stdin", "stdout"]);
    args.extend_from_slice(configs);
    let mut child = Command::new("timeout")
        .args(&args)
        // Tesseract spins up OpenMP worker threads per process; a few
        // concurrent recognitions on a small machine oversubscribe the CPUs
        // and the spin-waiting inflates the cost by an order of magnitude
        // (measured: 4 parallel runs take 18s vs 0.3s single-threaded each).
        .env("OMP_THREAD_LIMIT", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("tesseract not found — `sudo apt install tesseract-ocr`")?;

    // Write from a thread: the pipe buffer is smaller than a PNG frame and
    // wait_with_output() can't run until stdin is closed.
    let png = png.to_vec();
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(&png));
    let out = child.wait_with_output()?;
    let _ = writer.join();
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stderr = stderr.trim();
        anyhow::bail!(
            "tesseract failed{}",
            if stderr.is_empty() {
                format!(" ({})", out.status)
            } else {
                format!(": {stderr}")
            }
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Cached `--list-langs`: the spawn costs 50–150ms and the answer only
/// changes when the user installs a pack, which Settings signals through
/// [`invalidate_installed`].
static INSTALLED: std::sync::OnceLock<std::sync::Mutex<Option<Vec<String>>>> =
    std::sync::OnceLock::new();

/// Drop the cached language list — called after Settings installs packs
/// so the next OCR (and the badge refresh) sees the new packs.
pub fn invalidate_installed() {
    if let Some(m) = INSTALLED.get() {
        *m.lock().unwrap() = None;
    }
}

/// `tesseract --list-langs` → e.g. ["eng", "jpn"] ("osd" filtered out).
/// Also feeds the Settings badges via qs_ocr::installed_langs.
pub fn installed() -> Vec<String> {
    let m = INSTALLED.get_or_init(|| std::sync::Mutex::new(None));
    let mut guard = m.lock().unwrap();
    if let Some(v) = &*guard {
        return v.clone();
    }
    let v = list_langs();
    *guard = Some(v.clone());
    v
}

fn list_langs() -> Vec<String> {
    Command::new("tesseract")
        .arg("--list-langs")
        .stderr(Stdio::null())
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .skip(1) // "List of available languages..."
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty() && l != "osd")
                .collect()
        })
        .unwrap_or_default()
}

/// One OSD pass: returns the dominant script name ("Latin", "Han",
/// "Japanese", ...) or None when the crop is too small to tell.
fn detect_script(png: &[u8]) -> Option<String> {
    let out = run_tesseract(png, &["-l", "osd", "--psm", "0"], &[]).ok()?;
    out.lines().find_map(|l| {
        l.strip_prefix("Script:")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && *s != "NULL")
    })
}

/// Language packs from Settings that use the Latin script.
const LATIN_PACKS: &[&str] = &["eng", "vie", "fra", "deu", "spa", "por"];

/// Locale string (`vi_VN.UTF-8`, `fr_FR`) -> tessdata code from the
/// Settings language list, if it maps to one.
fn locale_code(locale: Option<&str>) -> Option<&'static str> {
    let raw = locale?.split('.').next()?;
    let lang = raw.split(['_', '-']).next()?.to_lowercase();
    if lang.is_empty() || lang == "c" || lang == "posix" {
        return None;
    }
    crate::LANGS
        .iter()
        .find(|e| e.2 == lang)
        .map(|e| e.0)
}

/// System locale from the environment (`LC_ALL` > `LC_MESSAGES` > `LANG`).
fn system_locale() -> Option<String> {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
}

/// Last auto-detect result keyed by the detect-PNG hash — the editor
/// OCRs the same base image repeatedly (Smart Move hints, Find bar),
/// and the OSD pass is the expensive half of detection.
static DETECTED: std::sync::OnceLock<std::sync::Mutex<Option<(u64, String)>>> =
    std::sync::OnceLock::new();

/// Pick a `-l` value from the detected script and the installed packs.
/// Script names come from tesseract's osd traineddata.
fn detect_lang(png: &[u8]) -> Result<String> {
    let key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash_slice(png, &mut h);
        std::hash::Hasher::finish(&h)
    };
    let m = DETECTED.get_or_init(|| std::sync::Mutex::new(None));
    if let Some((k, lang)) = &*m.lock().unwrap() {
        if *k == key {
            return Ok(lang.clone());
        }
    }
    let lang = choose_lang(
        detect_script(png).as_deref(),
        &installed(),
        system_locale().as_deref(),
    )?;
    *m.lock().unwrap() = Some((key, lang.clone()));
    Ok(lang)
}

/// Pure language selection from the OSD script, installed packs and the
/// system locale — kept separate from the tesseract calls so it is testable.
fn choose_lang(
    script: Option<&str>,
    installed: &[String],
    locale: Option<&str>,
) -> Result<String> {
    let has = |l: &str| installed.iter().any(|i| i == l);

    let wanted = match script {
        // osd reports "Japanese" only when kana is present; pure kanji is
        // "Han" — prefer jpn (its traineddata covers kanji) over chi_sim.
        Some("Han") => ["jpn", "chi_sim", "chi_tra"]
            .into_iter()
            .find(|l| has(l))
            .unwrap_or("jpn"),
        Some("Japanese") => "jpn",
        Some("Hangul") | Some("Korean") => "kor",
        Some("Cyrillic") => "rus",
        Some("Arabic") => "ara",
        Some("Devanagari") => "hin",
        Some("Thai") => "tha",
        Some("Greek") => "ell",
        Some("Hebrew") => "heb",
        Some("Latin") => {
            // Latin covers Vietnamese, French, German, ... — running only
            // "eng" dropped their diacritics. Run every installed Latin
            // pack, with the system locale's pack first to win ties.
            let mut packs: Vec<String> = LATIN_PACKS
                .iter()
                .filter(|l| has(l))
                .map(|l| l.to_string())
                .collect();
            if let Some(pref) = locale_code(locale) {
                if let Some(pos) = packs.iter().position(|p| p == pref) {
                    let p = packs.remove(pos);
                    packs.insert(0, p);
                }
            }
            if packs.is_empty() {
                return Ok("eng".to_string());
            }
            return Ok(packs.join("+"));
        }
        // OSD failed (tiny crop) or unknown script: use everything
        // installed so a user who added jpn gets it automatically.
        _ => {
            return Ok(if installed.is_empty() {
                "eng".to_string()
            } else {
                installed.join("+")
            });
        }
    };

    if wanted != "eng" && !has(wanted) {
        anyhow::bail!(
            "detected {wanted} text but its language pack is missing — \
             sudo apt install tesseract-ocr-{wanted}"
        );
    }
    // mix with eng so UI text/labels inside CJK still read correctly
    Ok(if wanted != "eng" && has("eng") {
        format!("{wanted}+eng")
    } else {
        wanted.to_string()
    })
}



/// Text with line geometry, from the same engine and language resolution as
/// [`extract`].
///
/// `extract` keeps using tesseract's plain-text output on purpose: switching it
/// to this path would change OCR-to-clipboard spacing on a platform this change
/// cannot be run on. The two therefore share an engine but not a formatter, and
/// that difference is documented rather than hidden.
pub fn extract_lines(img: &RgbaImage, lang: &str) -> Result<Vec<crate::OcrLine>> {
    let (png, lang) = prepare(img, lang)?;
    let tsv = run_tesseract(&png, &["-l", &lang], &["tsv"])?;
    let mut lines = crate::parse_tesseract_tsv(&tsv);
    // tesseract splits CJK per glyph; `tidy` drops the artificial spaces.
    for line in &mut lines {
        line.text = crate::tidy(&line.text);
    }
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::{choose_lang, detect_size};

    fn packs(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn latin_auto_uses_installed_locale_pack_and_eng() {
        assert_eq!(
            choose_lang(Some("Latin"), &packs(&["eng", "vie"]), Some("vi_VN.UTF-8")).unwrap(),
            "vie+eng"
        );
        assert_eq!(
            choose_lang(Some("Latin"), &packs(&["eng", "vie", "fra"]), Some("fr_FR.UTF-8"))
                .unwrap(),
            "fra+eng+vie"
        );
    }

    #[test]
    fn latin_auto_falls_back_to_eng_when_no_latin_pack_is_installed() {
        assert_eq!(
            choose_lang(Some("Latin"), &packs(&["jpn"]), Some("vi_VN.UTF-8")).unwrap(),
            "eng"
        );
    }

    #[test]
    fn latin_auto_ignores_non_latin_locale() {
        assert_eq!(
            choose_lang(Some("Latin"), &packs(&["eng", "deu"]), Some("ja_JP.UTF-8")).unwrap(),
            "eng+deu"
        );
    }

    #[test]
    fn detect_size_leaves_small_images_alone() {
        assert_eq!(detect_size(800, 600), (800, 600));
        assert_eq!(detect_size(1200, 900), (1200, 900));
        assert_eq!(detect_size(1, 1), (1, 1));
    }

    #[test]
    fn detect_size_caps_the_longest_edge_preserving_aspect() {
        assert_eq!(detect_size(3840, 2160), (1200, 675));
        assert_eq!(detect_size(2160, 3840), (675, 1200));
        // extreme aspect ratios never collapse a side to zero
        assert_eq!(detect_size(1, 10_000), (1, 1200));
        assert_eq!(detect_size(10_000, 1), (1200, 1));
    }
}
