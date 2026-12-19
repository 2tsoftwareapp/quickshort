//! Batch export with format conversion.
//!
//! A bulk "Export to folder" operation must not run inside the UI crate so it
//! can be exercised head-less; the UI layer only supplies the file list, the
//! target directory and a cancellation flag.

use anyhow::{Context, Result};
use image::ImageFormat;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Target encoding for a batch export. `Png` re-encodes losslessly so files
/// that were already PNG shrink to their canonical form rather than copying
/// stale metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Png,
    Webp,
    Jpeg,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 3] = [Self::Png, Self::Webp, Self::Jpeg];

    pub fn label(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Webp => "WebP",
            Self::Jpeg => "JPEG",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Webp => "webp",
            Self::Jpeg => "jpg",
        }
    }

    /// Quality only affects JPEG; PNG and lossless WebP ignore it.
    pub fn takes_quality(self) -> bool {
        matches!(self, Self::Jpeg)
    }
}

/// Per-file result of a batch export.
#[derive(Debug)]
pub struct ExportOutcome {
    pub written: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, String)>,
    pub cancelled: bool,
}

/// Encode `img` in the target format at `quality` (1-100, lossy formats only).
pub fn encode(img: &image::RgbaImage, format: ExportFormat, quality: u8) -> Result<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    match format {
        ExportFormat::Png => img
            .write_to(&mut out, ImageFormat::Png)
            .context("encoding PNG")?,
        ExportFormat::Webp => {
            // The `image` crate's encoder is lossless-only, so WebP exports
            // keep full fidelity and the quality slider applies to JPEG only.
            img.write_to(&mut out, ImageFormat::WebP)
                .context("encoding WebP")?;
        }
        ExportFormat::Jpeg => {
            // JPEG has no alpha: flatten onto white rather than dropping the
            // channel, so transparent annotations stay legible.
            let mut flat = image::RgbImage::new(img.width(), img.height());
            for (x, y, p) in img.enumerate_pixels() {
                let a = p[3] as u32;
                let blend = |c: u8| ((c as u32 * a + 255 * (255 - a)) / 255) as u8;
                flat.put_pixel(x, y, image::Rgb([blend(p[0]), blend(p[1]), blend(p[2])]));
            }
            let mut enc =
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.min(100));
            enc.encode_image(&flat).context("encoding JPEG")?;
        }
    }
    Ok(out.into_inner())
}

/// Export `files` into `out_dir`, converting to `format`.
///
/// Same-stem collisions inside the target folder get a `‑2`, `‑3` suffix
/// rather than overwriting existing files. `cancel` is polled per file so a
/// large batch stops promptly without partial per-file writes.
pub fn export_batch(
    files: &[PathBuf],
    out_dir: &Path,
    format: ExportFormat,
    quality: u8,
    cancel: &AtomicBool,
    mut progress: impl FnMut(usize, usize),
) -> ExportOutcome {
    let total = files.len();
    let mut outcome = ExportOutcome {
        written: Vec::new(),
        failed: Vec::new(),
        cancelled: false,
    };
    std::fs::create_dir_all(out_dir).ok();
    for (idx, src) in files.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            outcome.cancelled = true;
            break;
        }
        match convert_one(src, out_dir, format, quality) {
            Ok(dst) => outcome.written.push(dst),
            Err(e) => outcome.failed.push((src.clone(), format!("{e:#}"))),
        }
        progress(idx + 1, total);
    }
    outcome
}

fn convert_one(
    src: &Path,
    out_dir: &Path,
    format: ExportFormat,
    quality: u8,
) -> Result<PathBuf> {
    let img = image::open(src)
        .with_context(|| format!("reading {}", src.display()))?
        .to_rgba8();
    let bytes = encode(&img, format, quality)?;
    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("capture");
    let ext = format.extension();
    let mut dst = out_dir.join(format!("{stem}.{ext}"));
    for n in 2..1000 {
        if !dst.exists() {
            break;
        }
        dst = out_dir.join(format!("{stem}-{n}.{ext}"));
    }
    std::fs::write(&dst, bytes).with_context(|| format!("writing {}", dst.display()))?;
    Ok(dst)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> image::RgbaImage {
        let mut img = image::RgbaImage::new(8, 8);
        for (x, y, p) in img.enumerate_pixels_mut() {
            *p = image::Rgba([(x * 30) as u8, (y * 30) as u8, 128, 255]);
        }
        img
    }

    #[test]
    fn encode_roundtrips_every_format() {
        let img = sample();
        for format in ExportFormat::ALL {
            let bytes = encode(&img, format, 90).expect("encode");
            let back = image::load_from_memory(&bytes).expect("decode");
            assert_eq!(back.width(), 8, "{format:?} width");
        }
    }

    #[test]
    fn jpeg_flattens_alpha_onto_white() {
        let mut img = image::RgbaImage::new(2, 1);
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 0])); // fully transparent red
        img.put_pixel(1, 0, image::Rgba([0, 0, 0, 255]));
        let bytes = encode(&img, ExportFormat::Jpeg, 100).expect("encode");
        let back = image::load_from_memory(&bytes).expect("decode").to_rgb8();
        // Transparent pixel becomes near-white rather than near-red.
        assert!(back.get_pixel(0, 0)[0] > 200);
        assert!(back.get_pixel(0, 0)[2] > 200);
    }

    #[test]
    fn batch_writes_all_and_never_overwrites() {
        let tmp = tempfile::tempdir().unwrap();
        let src_dir = tmp.path().join("src");
        let out_dir = tmp.path().join("out");
        std::fs::create_dir_all(&src_dir).unwrap();
        let mut files = Vec::new();
        for n in 0..3 {
            let p = src_dir.join(format!("shot-{n}.png"));
            sample().save(&p).unwrap();
            files.push(p);
        }
        // Pre-existing same-stem file forces a `-2` suffix.
        std::fs::create_dir_all(&out_dir).unwrap();
        std::fs::write(out_dir.join("shot-0.webp"), b"keep").unwrap();

        let outcome = export_batch(
            &files,
            &out_dir,
            ExportFormat::Webp,
            80,
            &AtomicBool::new(false),
            |_, _| {},
        );
        assert_eq!(outcome.written.len(), 3);
        assert!(outcome.failed.is_empty());
        assert!(!outcome.cancelled);
        assert_eq!(std::fs::read(out_dir.join("shot-0.webp")).unwrap(), b"keep");
        assert!(out_dir.join("shot-0-2.webp").exists());
        assert!(out_dir.join("shot-1.webp").exists());
    }

    #[test]
    fn batch_cancellation_stops_early() {
        let tmp = tempfile::tempdir().unwrap();
        let src_dir = tmp.path().join("src");
        std::fs::create_dir_all(&src_dir).unwrap();
        let files: Vec<PathBuf> = (0..5)
            .map(|n| {
                let p = src_dir.join(format!("s{n}.png"));
                sample().save(&p).unwrap();
                p
            })
            .collect();
        let cancel = AtomicBool::new(false);
        let mut count = 0;
        let outcome = export_batch(&files, tmp.path(), ExportFormat::Png, 90, &cancel, |_, _| {
            count += 1;
            if count == 1 {
                cancel.store(true, Ordering::Relaxed);
            }
        });
        assert!(outcome.cancelled);
        assert_eq!(outcome.written.len(), 1);
    }
}
