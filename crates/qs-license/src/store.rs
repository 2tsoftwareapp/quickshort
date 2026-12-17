//! The saved license: `<config>/quickshort/license.json`.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::gumroad::Verdict;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Saved {
    pub key: String,
    pub email: Option<String>,
    /// Unix seconds of the last answer from Gumroad.
    pub verified_at: u64,
    /// Set when Gumroad refused the key; the reason is shown to the user.
    #[serde(default)]
    pub refused: Option<String>,
    /// Hash of this machine's OS UID — a re-activation with the same key
    /// on the same machine must not spend another of the limited uses.
    /// Empty in files written before the field existed.
    #[serde(default)]
    pub machine_id: String,
}

impl Saved {
    pub fn from_verdict(key: &str, verdict: &Verdict, now: u64) -> Self {
        match verdict {
            Verdict::Valid { email, .. } => Saved {
                key: key.into(),
                email: email.clone(),
                verified_at: now,
                refused: None,
                machine_id: String::new(),
            },
            Verdict::Refused { reason } => Saved {
                key: key.into(),
                email: None,
                verified_at: now,
                refused: Some(reason.clone()),
                machine_id: String::new(),
            },
        }
    }
}

pub fn path() -> Option<PathBuf> {
    qs_core::paths::config_base().map(|b| b.join("quickshort").join("license.json"))
}

pub fn load() -> Option<Saved> {
    load_from(&path()?)
}

pub fn save(saved: &Saved) -> Result<()> {
    save_to(&path().context("no config folder")?, saved)
}

pub fn clear() -> Result<()> {
    match path() {
        Some(p) if p.exists() => std::fs::remove_file(&p).with_context(|| format!("remove {}", p.display())),
        _ => Ok(()),
    }
}

fn load_from(p: &std::path::Path) -> Option<Saved> {
    let text = std::fs::read_to_string(p).ok()?;
    match serde_json::from_str(&text) {
        Ok(s) => Some(s),
        Err(e) => {
            log::warn!("license: ignoring unreadable {}: {e}", p.display());
            None
        }
    }
}

fn save_to(p: &std::path::Path, saved: &Saved) -> Result<()> {
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(saved)?;
    std::fs::write(p, text).with_context(|| format!("write {}", p.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("q").join("license.json");
        let s = Saved {
            key: "ABC".into(),
            email: Some("buyer@example.com".into()),
            verified_at: 42,
            refused: None,
            machine_id: "m".into(),
        };
        save_to(&p, &s).unwrap();
        assert_eq!(load_from(&p), Some(s));
    }

    #[test]
    fn garbage_file_reads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("license.json");
        std::fs::write(&p, "not json").unwrap();
        assert_eq!(load_from(&p), None);
    }
}
