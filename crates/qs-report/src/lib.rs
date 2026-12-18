//! Bug Report Pack (#83): turn an evidence session folder into a
//! structured report — test cases, numbered steps, annotated captures —
//! renderable to Markdown (Free) or pushed to an issue tracker (Pro).
//!
//! An evidence session writes `TC-001_01.png`, `TC-001_02.png`, … plus a
//! stitched `TC-001_all.png` per case. A tester can drop a same-named
//! `.txt` next to any shot (`TC-001_02.txt`) and its contents become the
//! step's note ("Click Log in", "Error 500 appears"), so the report's
//! steps read like a reproduction script.

pub mod pdf;

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

/// One capture inside a test case.
#[derive(Debug, Clone)]
pub struct Step {
    /// The screenshot file.
    pub image: PathBuf,
    /// Free-text step note; falls back to the file name when absent.
    pub note: String,
}

/// One test case (`TC-001`, …) and its ordered steps.
#[derive(Debug, Clone)]
pub struct Case {
    pub id: String,
    pub steps: Vec<Step>,
}

/// Everything a bug report needs before it leaves the machine.
#[derive(Debug, Default)]
pub struct ReportPack {
    pub title: String,
    pub severity: String,
    /// (label, value) pairs — OS, focused app, resolution, …
    pub environment: Vec<(String, String)>,
    pub expected: String,
    pub actual: String,
    pub cases: Vec<Case>,
}

/// Build cases from an evidence folder: `TC-NNN_MM.png` files grouped by
/// case id (stitched `*_all.png` excluded), each step optionally paired
/// with a `<stem>.txt` note.
pub fn scan_dir(dir: &Path) -> Result<Vec<Case>> {
    let rd = std::fs::read_dir(dir)
        .with_context(|| format!("read {}", dir.display()))?;
    let mut cases: Vec<(String, Vec<(u32, Step)>)> = Vec::new();
    for entry in rd.filter_map(|e| e.ok()) {
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "png") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else {
            continue;
        };
        // TC-NNN_MM — the "_all" stitches are not steps.
        let Some((case, shot)) = stem.rsplit_once('_') else { continue };
        let Ok(shot_no) = shot.parse::<u32>() else { continue };
        if !case.starts_with("TC-") || case.len() < 4 {
            continue;
        }
        let case = case.to_string();
        let note = std::fs::read_to_string(path.with_extension("txt"))
            .map(|s| s.trim().to_string())
            .unwrap_or(stem);
        let step = Step { image: path, note };
        match cases.iter_mut().find(|(id, _)| *id == case) {
            Some((_, steps)) => steps.push((shot_no, step)),
            None => cases.push((case, vec![(shot_no, step)])),
        }
    }
    cases.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(cases
        .into_iter()
        .map(|(id, mut steps)| {
            steps.sort_by_key(|(n, _)| *n);
            Case {
                id,
                steps: steps.into_iter().map(|(_, s)| s).collect(),
            }
        })
        .collect())
}

/// Render the pack as Markdown. `image_url` maps a step's local image to
/// where it will be reachable in the report (a relative path for an
/// exported bundle, an uploaded URL for a tracker).
pub fn to_markdown(pack: &ReportPack, image_url: impl Fn(&Path) -> String) -> String {
    let mut md = String::new();
    md.push_str(&format!("# {}\n\n", pack.title));
    if !pack.severity.is_empty() {
        md.push_str(&format!("**Severity:** {}\n\n", pack.severity));
    }
    if !pack.environment.is_empty() {
        md.push_str("## Environment\n\n");
        for (k, v) in &pack.environment {
            md.push_str(&format!("- **{k}:** {v}\n"));
        }
        md.push('\n');
    }
    if !pack.expected.is_empty() {
        md.push_str(&format!("## Expected\n\n{}\n\n", pack.expected));
    }
    if !pack.actual.is_empty() {
        md.push_str(&format!("## Actual\n\n{}\n\n", pack.actual));
    }
    for case in &pack.cases {
        md.push_str(&format!("## {}\n\n", case.id));
        for (i, step) in case.steps.iter().enumerate() {
            md.push_str(&format!("{}. {}\n\n", i + 1, step.note));
            md.push_str(&format!(
                "   ![step {}]({})\n\n",
                i + 1,
                image_url(&step.image)
            ));
        }
    }
    md
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(path: &Path) {
        image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]))
            .save(path)
            .unwrap();
    }

    #[test]
    fn scans_cases_groups_steps_and_reads_notes() {
        let dir = tempfile::tempdir().unwrap();
        for n in ["TC-001_01.png", "TC-001_02.png", "TC-002_01.png", "TC-001_all.png"] {
            png(&dir.path().join(n));
        }
        std::fs::write(dir.path().join("TC-001_02.txt"), "Error 500 appears").unwrap();

        let cases = scan_dir(dir.path()).unwrap();
        assert_eq!(cases.len(), 2);
        assert_eq!(cases[0].id, "TC-001");
        assert_eq!(cases[0].steps.len(), 2, "the _all stitch is not a step");
        assert_eq!(cases[0].steps[0].note, "TC-001_01");
        assert_eq!(cases[0].steps[1].note, "Error 500 appears");
    }

    #[test]
    fn markdown_numbers_steps_and_inlines_images() {
        let pack = ReportPack {
            title: "Login 500".into(),
            severity: "High".into(),
            environment: vec![("OS".into(), "macOS".into())],
            expected: "Log in works".into(),
            actual: "HTTP 500".into(),
            cases: vec![Case {
                id: "TC-001".into(),
                steps: vec![
                    Step { image: PathBuf::from("a.png"), note: "Click Log in".into() },
                    Step { image: PathBuf::from("b.png"), note: "Error appears".into() },
                ],
            }],
        };
        let md = to_markdown(&pack, |p| format!("u/{}", p.display()));
        assert!(md.contains("# Login 500"));
        assert!(md.contains("1. Click Log in"));
        assert!(md.contains("![step 2](u/b.png)"));
        assert!(md.contains("## Expected"));
    }
}
