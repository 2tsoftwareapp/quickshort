//! Secrets for `[share_dest]` headers and S3 credentials (#155):
//! values live in the OS keychain, addressed by a short alias —
//! `config.toml` only ever names the alias (`$my_key`), so plaintext
//! credentials never touch the config file.
//!
//! Lookup order: `QS_SECRET_<ALIAS>` env (dev/CI-friendly), then the
//! platform keychain — macOS `security`, Linux `secret-tool`
//! (libsecret). Windows/cmdkey can't store arbitrary blobs; it
//! errors with a pointer to the env override.
//!
//! The CLIs are used instead of a keyring crate: `security` and
//! `secret-tool` are stock system tools, and the same subprocess
//! pattern already drives ffmpeg probes elsewhere in the app.

use anyhow::{Context, Result};
use qs_platform::process::background_command;

const SERVICE: &str = "quickshort-dest";

fn env_key(alias: &str) -> String {
    format!("QS_SECRET_{}", alias.to_uppercase())
}

/// Read a secret by alias, or `Err` naming every place it was looked
/// for — the caller surfaces that to the user verbatim.
pub fn get(alias: &str) -> Result<String> {
    if let Ok(v) = std::env::var(env_key(alias)) {
        return Ok(v);
    }
    imp::get(alias).with_context(|| {
        format!(
            "no keychain secret '{alias}' — store it with `quickshort dest set-secret {alias}` or set {}",
            env_key(alias)
        )
    })
}

/// Store a secret under `alias` in the OS keychain.
pub fn set(alias: &str, value: &str) -> Result<()> {
    imp::set(alias, value)
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;

    pub fn get(alias: &str) -> Result<String> {
        let out = background_command("security")
            .args([
                "find-generic-password",
                "-s", SERVICE,
                "-a", alias,
                "-w",
            ])
            .output()
            .context("spawn security")?;
        anyhow::ensure!(out.status.success(), "security: secret not found");
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
    }

    pub fn set(alias: &str, value: &str) -> Result<()> {
        let st = background_command("security")
            .args([
                "add-generic-password",
                "-s", SERVICE,
                "-a", alias,
                "-w", value,
                "-U", // update in place if it exists
            ])
            .output()
            .context("spawn security")?;
        anyhow::ensure!(
            st.status.success(),
            "security: {}",
            String::from_utf8_lossy(&st.stderr)
        );
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::io::Write;

    pub fn get(alias: &str) -> Result<String> {
        let out = background_command("secret-tool")
            .args(["lookup", "service", SERVICE, "name", alias])
            .output()
            .context("spawn secret-tool")?;
        anyhow::ensure!(out.status.success(), "secret-tool: secret not found");
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
    }

    pub fn set(alias: &str, value: &str) -> Result<()> {
        let mut child = background_command("secret-tool")
            .args([
                "store",
                "--label", &format!("Quickshort destination {alias}"),
                "service", SERVICE,
                "name", alias,
            ])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .context("spawn secret-tool")?;
        child
            .stdin
            .as_mut()
            .context("secret-tool stdin")?
            .write_all(value.as_bytes())?;
        let st = child.wait_with_output()?;
        anyhow::ensure!(
            st.status.success(),
            "secret-tool: {}",
            String::from_utf8_lossy(&st.stderr)
        );
        Ok(())
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod imp {
    use super::*;

    pub fn get(_alias: &str) -> Result<String> {
        anyhow::bail!("no keychain backend on this platform — set QS_SECRET_<ALIAS> instead")
    }

    pub fn set(_alias: &str, _value: &str) -> Result<()> {
        anyhow::bail!("no keychain backend on this platform — set QS_SECRET_<ALIAS> instead")
    }
}
