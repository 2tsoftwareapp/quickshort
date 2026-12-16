//! Quickshort Pro: the seam between the free app and the paid features.
//!
//! This crate is the **public stub**. It compiles everywhere, has no Pro
//! code, and every entry point answers [`ProError::NotIncluded`]. Release
//! builds of Quickshort Pro replace it with the closed implementation, which
//! keeps the same API, through a Cargo `[patch]` or path override in the
//! release pipeline (see `docs/pro.md`).
//!
//! Callers must always check the license first:
//!
//! ```no_run
//! use qs_license::Feature;
//! let status = qs_license::refresh();
//! if status.unlocks(Feature::RecordingStudio) {
//!     let _ = qs_pro::recording_studio::start(qs_pro::recording_studio::Options::default());
//! }
//! ```

use qs_license::{Feature, Status};

#[derive(Debug)]
pub enum ProError {
    /// The license does not cover this feature.
    Locked(Feature),
    /// This build has no Pro code (open-source build).
    NotIncluded(Feature),
    Failed(anyhow::Error),
}

impl std::fmt::Display for ProError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProError::Locked(feat) => write!(f, "{feat:?} needs Quickshort Pro"),
            ProError::NotIncluded(feat) => write!(f, "{feat:?} is not part of this build"),
            ProError::Failed(e) => write!(f, "{e:#}"),
        }
    }
}

impl std::error::Error for ProError {}

/// `true` when this binary carries the Pro implementation.
pub const INCLUDED: bool = false;

/// Gate shared by every Pro entry point.
pub fn require(status: &Status, feature: Feature) -> Result<(), ProError> {
    if !status.unlocks(feature) {
        return Err(ProError::Locked(feature));
    }
    if !INCLUDED {
        return Err(ProError::NotIncluded(feature));
    }
    Ok(())
}

/// Recording Studio: 30/60 fps capture with automatic zoom on clicks.
pub mod recording_studio {
    use super::*;

    #[derive(Clone, Debug)]
    pub struct Options {
        pub fps: u32,
        pub auto_zoom: bool,
        /// Zoom factor while following a click.
        pub zoom: f32,
    }

    impl Default for Options {
        fn default() -> Self {
            Options { fps: 60, auto_zoom: true, zoom: 1.8 }
        }
    }

    pub fn start(_opts: Options) -> Result<(), ProError> {
        require(&qs_license::refresh(), Feature::RecordingStudio)?;
        unreachable!("the public stub never includes Pro code")
    }
}

/// Evidence Pro: DOCX/PDF reports from an evidence session.
pub mod evidence_pro {
    use super::*;
    use std::path::{Path, PathBuf};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Format {
        Docx,
        Pdf,
    }

    pub fn export(_session_dir: &Path, _format: Format) -> Result<PathBuf, ProError> {
        require(&qs_license::refresh(), Feature::EvidencePro)?;
        unreachable!("the public stub never includes Pro code")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_status_is_locked() {
        assert!(matches!(
            require(&Status::Free, Feature::EvidencePro),
            Err(ProError::Locked(Feature::EvidencePro))
        ));
    }

    #[test]
    fn pro_status_on_stub_is_not_included() {
        let pro = Status::Pro { email: None };
        assert!(matches!(
            require(&pro, Feature::RecordingStudio),
            Err(ProError::NotIncluded(Feature::RecordingStudio))
        ));
    }
}
