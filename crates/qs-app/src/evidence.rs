//! Evidence session — formal test evidence without leaving the one capture
//! flow. While a session runs, every saved capture lands in the session
//! folder as `TC-001_01.png`, `TC-001_02.png`, …; "Next test case" and "End"
//! stitch the current case into one tall `TC-001_all.png` for Excel/Jira.

use anyhow::{Context, Result};
use image::{Rgba, RgbaImage};
use std::path::{Path, PathBuf};

/// White gap between stitched shots, px.
const GAP: u32 = 24;

pub struct Session {
    pub dir: PathBuf,
    case_no: u32,
    shots: u32,
}

impl Session {
    pub fn start(save_dir: &Path) -> Result<Self> {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs();
        let dir = save_dir.join(format!("evidence-{ts}"));
        std::fs::create_dir_all(&dir).with_context(|| format!("create {}", dir.display()))?;
        Ok(Self {
            dir,
            case_no: 1,
            shots: 0,
        })
    }

    /// Pick an existing session folder back up (the CLI is stateless):
    /// the current case is the highest `TC-NNN` present, or the one after
    /// it once [`mark_done`] closed it.
    pub fn resume(dir: &Path) -> Result<Self> {
        let rd = std::fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))?;
        let (mut case_no, mut shots) = (1u32, 0u32);
        for name in rd.flatten().filter_map(|e| e.file_name().into_string().ok()) {
            let Some(rest) = name.strip_prefix("TC-").and_then(|r| r.strip_suffix(".png")) else {
                continue;
            };
            let Some((c, n)) = rest.split_once('_') else { continue };
            let (Ok(c), Ok(n)) = (c.parse::<u32>(), n.parse::<u32>()) else {
                continue; // `_all` stitches and strangers
            };
            if c > case_no {
                (case_no, shots) = (c, n);
            } else if c == case_no {
                shots = shots.max(n);
            }
        }
        if dir.join(format!(".TC-{case_no:03}.done")).exists() {
            case_no += 1;
            shots = 0;
        }
        Ok(Self { dir: dir.to_path_buf(), case_no, shots })
    }

    pub fn case_id(&self) -> String {
        format!("TC-{:03}", self.case_no)
    }

    /// Tray label, e.g. "TC-001 · 2 shots".
    pub fn label(&self) -> String {
        let s = if self.shots == 1 { "" } else { "s" };
        format!("{} · {} shot{s}", self.case_id(), self.shots)
    }

    /// File for the next saved capture of the current case.
    pub fn next_path(&mut self) -> PathBuf {
        self.shots += 1;
        self.shot_path(self.shots)
    }

    fn shot_path(&self, n: u32) -> PathBuf {
        self.dir.join(format!("{}_{:02}.png", self.case_id(), n))
    }

    /// Close the current case and start the next one.
    pub fn next_case(&mut self) -> Option<PathBuf> {
        let out = self.stitch();
        self.case_no += 1;
        self.shots = 0;
        out
    }

    /// End the session; returns the session folder.
    pub fn finish(self) -> PathBuf {
        self.stitch();
        self.dir
    }

    /// Stack the case's shots top to bottom, left-aligned on white.
    /// Nothing to do for fewer than two shots.
    fn stitch(&self) -> Option<PathBuf> {
        let imgs: Vec<RgbaImage> = (1..=self.shots)
            .filter_map(|n| image::open(self.shot_path(n)).ok())
            .map(|i| i.to_rgba8())
            .collect();
        if imgs.len() < 2 {
            return None;
        }
        let w = imgs.iter().map(|i| i.width()).max()?;
        let h = imgs.iter().map(|i| i.height()).sum::<u32>() + GAP * (imgs.len() as u32 - 1);
        let mut out = RgbaImage::from_pixel(w, h, Rgba([255, 255, 255, 255]));
        let mut y = 0i64;
        for i in &imgs {
            image::imageops::overlay(&mut out, i, 0, y);
            y += (i.height() + GAP) as i64;
        }
        let p = self.dir.join(format!("{}_all.png", self.case_id()));
        match out.save(&p) {
            Ok(()) => {
                log::info!("evidence: stitched {}", p.display());
                Some(p)
            }
            Err(e) => {
                log::warn!("evidence: stitch {}: {e}", p.display());
                None
            }
        }
    }
}

/// Record that `case` (e.g. "TC-001") is closed, so [`Session::resume`]
/// starts the next case even when the closed one had a single shot.
pub fn mark_done(dir: &Path, case: &str) -> Result<()> {
    let p = dir.join(format!(".{case}.done"));
    std::fs::write(&p, b"").with_context(|| format!("write {}", p.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_shots_per_case_and_stitches() {
        let root = std::env::temp_dir().join(format!("qs-evidence-{}", std::process::id()));
        let mut s = Session::start(&root).unwrap();
        let a = s.next_path();
        let b = s.next_path();
        assert!(a.ends_with("TC-001_01.png") && b.ends_with("TC-001_02.png"));
        RgbaImage::from_pixel(40, 10, Rgba([255, 0, 0, 255])).save(&a).unwrap();
        RgbaImage::from_pixel(30, 20, Rgba([0, 0, 255, 255])).save(&b).unwrap();
        assert_eq!(s.label(), "TC-001 · 2 shots");
        let all = s.next_case().unwrap();
        let img = image::open(&all).unwrap().to_rgba8();
        assert_eq!((img.width(), img.height()), (40, 10 + GAP + 20));
        assert_eq!(img.get_pixel(35, 12 + GAP).0, [255, 255, 255, 255]);
        assert!(s.next_path().ends_with("TC-002_01.png"));
        assert!(s.next_case().is_none(), "one shot needs no stitch");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn resume_continues_the_current_case_and_honours_done_markers() {
        let root = std::env::temp_dir().join(format!("qs-evidence-resume-{}", std::process::id()));
        let mut s = Session::start(&root).unwrap();
        for _ in 0..2 {
            let p = s.next_path();
            RgbaImage::from_pixel(8, 8, Rgba([1, 2, 3, 255])).save(p).unwrap();
        }
        let mut r = Session::resume(&s.dir).unwrap();
        assert_eq!(r.label(), "TC-001 · 2 shots");
        assert!(r.next_path().ends_with("TC-001_03.png"));
        mark_done(&s.dir, "TC-001").unwrap();
        let mut r = Session::resume(&s.dir).unwrap();
        assert!(r.next_path().ends_with("TC-002_01.png"));
        let _ = std::fs::remove_dir_all(&s.dir);
    }
}
