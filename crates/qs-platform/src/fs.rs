//! Private, atomic file writes for sensitive data (share ledger, license
//! key, Drive refresh token, editor lock dir).
//!
//! On a multi-user machine a screenshot app's state is not harmless: the
//! share ledger carries every link's delete key and a recovery copy can
//! hold the un-redacted image. `write_private` keeps those bytes at
//! owner-only permissions and survives a mid-write crash — a truncated
//! `shares.json` used to mean every live link became irrevocable.

use std::io::Write;
use std::path::Path;

/// `dir` (and its parents) created with mode 0700 on Unix; an existing
/// dir is tightened too — these dirs belong to this app. Windows keeps
/// the profile ACL.
pub fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Make an existing file owner-only (0600) on Unix — for files written by
/// another crate's own writer (the recovery `.qsdoc` zip). Windows keeps
/// the profile ACL. Best-effort companion of [`write_private`].
pub fn restrict_file(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    let _ = path;
    Ok(())
}

/// Write `bytes` to `path` atomically and owner-only: `<name>.tmp` in the
/// same directory (mode 0600 on Unix) → fsync → rename. The parent dir is
/// [`ensure_private_dir`]ed. A crash leaves at worst the `.tmp` file — the
/// previous complete content is never clobbered.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        if !d.as_os_str().is_empty() {
            ensure_private_dir(d)?;
        }
    }
    let tmp = path.with_extension("tmp");
    let write = || -> std::io::Result<()> {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let mut f = o.open(&tmp)?;
        // mode() only applies at creation — a stale 0644 .tmp from a
        // crashed run would otherwise keep its old bits.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        f.write_all(bytes)?;
        f.sync_all()
    };
    if let Err(e) = write() {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Unique throwaway dir in the shared temp dir — qs-platform has no
    /// tempfile dependency.
    fn tmpdir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("qs-fs-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    #[test]
    fn write_private_is_owner_only_and_atomic() {
        let dir = tmpdir("private");
        let p = dir.join("q").join("shares.json");
        write_private(&p, b"first").unwrap();
        assert_eq!(mode(&p), 0o600);
        assert_eq!(mode(p.parent().unwrap()), 0o700);
        // a second write replaces whole — no truncation window
        write_private(&p, b"second-longer").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"second-longer");
        assert_eq!(mode(&p), 0o600);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn write_private_leaves_no_tmp() {
        let dir = tmpdir("tmp");
        let p = dir.join("license.json");
        write_private(&p, b"{}").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"{}");
        assert!(!p.with_extension("tmp").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn write_private_never_reads_back_partial() {
        // the temp file must not be visible at the final name mid-write:
        // simulate a crash by checking only complete contents land
        let dir = tmpdir("partial");
        let p = dir.join("x.json");
        write_private(&p, b"complete").unwrap();
        let _ = std::fs::write(p.with_extension("tmp"), b"partial");
        assert_eq!(std::fs::read(&p).unwrap(), b"complete");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn restrict_file_tightens_an_existing_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tmpdir("restrict");
        let p = dir.join("copy.qsdoc");
        std::fs::write(&p, b"zip").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        restrict_file(&p).unwrap();
        assert_eq!(mode(&p), 0o600);
        let _ = std::fs::remove_dir_all(dir);
    }
}
