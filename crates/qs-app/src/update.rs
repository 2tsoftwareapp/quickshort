//! Self-update against GitHub Releases — unsigned build.
//!
//! Check hits `releases/latest`; a newer semver downloads and installs the
//! asset for this platform:
//!
//! - macOS: a zipped `.app` swapped over the bundle, then relaunched via
//!   `open`. Downloads go through `ureq`/plain HTTP so no quarantine xattr is
//!   set, and releases are signed with a stable self-signed identity
//!   (`packaging/macos/gen_signing_cert.sh`) so TCC grants survive the swap.
//! - Linux: APT upgrades the installed Debian package, including its editor
//!   and dependencies. Running as an AppImage replaces `$APPIMAGE` instead.
//! - Windows: the NSIS `*-Setup.exe` is launched and the app exits; the
//!   installer performs the upgrade.
//!
//! All functions block — callers run them on a worker thread.

use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};

// pinned to the repo's current location — an old-name redirect works
// today but could be re-registered by someone else later
const REPO: &str = "2tsoftwareapp/quickshort";
const CURRENT: &str = env!("CARGO_PKG_VERSION");

pub struct Release {
    pub version: String,
    /// asset name → download url
    assets: Vec<(String, String)>,
    /// Signed release.json, when the release ships one. Binds every
    /// asset's sha256 to the advertised version — without it a
    /// compromised release channel could re-attach a legitimately
    /// signed *old* build under a newer tag and clients would happily
    /// roll back to a vulnerable version.
    manifest: Option<Manifest>,
}

/// Signed `release.json`: `{ "version": "x.y.z", "assets": {name: sha256} }`.
#[derive(serde::Deserialize)]
struct Manifest {
    version: String,
    assets: std::collections::HashMap<String, String>,
}

impl Release {
    fn asset(&self, pred: impl Fn(&str) -> bool) -> Option<&(String, String)> {
        self.assets.iter().find(|(n, _)| pred(n))
    }
}

/// `Some` when the latest GitHub release is newer than this binary.
pub fn check() -> Result<Option<Release>> {
    let resp = crate::http::agent().get(&format!(
        "https://api.github.com/repos/{REPO}/releases/latest"
    ))
    .header("User-Agent", "quickshort")
    .header("Accept", "application/vnd.github+json")
    .call();
    let body: Value = match resp {
        Ok(mut r) => r
            .body_mut()
            .read_json()
            .context("release reply is not JSON")?,
        // 404 = no release published yet — that's "up to date", not an error
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(e) => return Err(e).context("release check failed"),
    };

    let tag = body
        .get("tag_name")
        .and_then(|v| v.as_str())
        .context("release reply: no tag_name")?;
    let ver = tag.trim_start_matches('v');
    if !is_newer(ver, CURRENT) {
        return Ok(None);
    }

    let assets: Vec<(String, String)> = body
        .get("assets")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    let n = x.get("name")?.as_str()?.to_string();
                    let u = x.get("browser_download_url")?.as_str()?.to_string();
                    Some((n, u))
                })
                .collect()
        })
        .context("release reply: no assets")?;

    // bail early when this platform's asset is missing — an update we can't
    // install must not be offered
    #[cfg(target_os = "macos")]
    let ok = assets.iter().any(|(n, _)| n.ends_with("-macos.zip"));
    #[cfg(target_os = "linux")]
    let ok = assets
        .iter()
        .any(|(n, _)| n == "quickshort_amd64.deb" || n.ends_with(".AppImage"));
    #[cfg(target_os = "windows")]
    let ok = assets
        .iter()
        .any(|(n, _)| n.ends_with("Setup.exe") || n.ends_with("setup.exe"));
    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
    let ok = false;
    if !ok {
        bail!("release {ver} has no asset for this platform");
    }

    let manifest = fetch_manifest(&assets, ver)?;

    Ok(Some(Release {
        version: ver.to_string(),
        assets,
        manifest,
    }))
}

/// Fetch and verify the signed `release.json` manifest when the release
/// ships one. Fail-closed: a manifest that exists but does not verify,
/// or whose version disagrees with the release tag, rejects the whole
/// update — that's exactly the downgrade signal it exists for.
fn fetch_manifest(assets: &[(String, String)], tag_ver: &str) -> Result<Option<Manifest>> {
    let Some((_, url)) = assets.iter().find(|(n, _)| n == "release.json") else {
        return Ok(None);
    };
    let body = crate::http::agent().get(url)
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .context("release.json fetch failed")?;
    let sig_url = assets
        .iter()
        .find(|(n, _)| n == "release.json.sig")
        .map(|(_, u)| u.as_str())
        .context("release ships release.json without release.json.sig")?;
    let sig = crate::http::agent().get(sig_url)
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .context("release.json.sig fetch failed")?;
    verify_bytes_with(SIGNING_PUB_B64, body.as_bytes(), &sig)
        .context("release.json signature invalid")?;

    Ok(Some(parse_manifest(&body, tag_ver)?))
}

/// Parse `release.json` and bind it to the release tag — the manifest's
/// own version field is what stops a signed old payload being re-served
/// under a newer tag.
fn parse_manifest(body: &str, tag_ver: &str) -> Result<Manifest> {
    let m: Manifest = serde_json::from_str(body).context("release.json is not valid JSON")?;
    if m.version != tag_ver {
        bail!("release.json version {} does not match tag {tag_ver}", m.version);
    }
    Ok(m)
}

const MAX_ASSET_BYTES: u64 = 64 * 1024 * 1024;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn download(url: &str, dest: &Path) -> Result<()> {
    let mut resp = crate::http::download_agent().get(url)
        .header("User-Agent", "quickshort")
        .call()
        .context("download failed")?;
    if let Some(len) = resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
    {
        if len > MAX_ASSET_BYTES {
            bail!("asset is too large ({len} bytes > {MAX_ASSET_BYTES})");
        }
    }
    let mut f = std::fs::File::create(dest)?;
    // MAX+1 so an oversized body is detected instead of silently
    // truncated into a "bad signature" failure.
    let mut limited = std::io::Read::take(resp.body_mut().as_reader(), MAX_ASSET_BYTES + 1);
    let n = std::io::copy(&mut limited, &mut f).context("download write failed")?;
    if n > MAX_ASSET_BYTES {
        bail!("asset is too large ({n} bytes > {MAX_ASSET_BYTES})");
    }
    Ok(())
}

/// Ed25519 public key the release workflow signs every asset with
/// (`<asset>.sig` sidecars, base64 detached signature over the file).
/// A compromised release can't forge a matching signature — unlike the
/// `.sha256` sidecars, which travel the same channel as the payload and
/// only catch corruption.
const SIGNING_PUB_B64: &str = "f/ixPPD/EcyCrWSTGr8iTiaNT56p7+4UWffiYt6eg54=";

/// Base64 detached ed25519 signature for `asset_name`, from its `.sig`
/// asset. `None` when the release ships no signature for it.
fn expected_sig(rel: &Release, asset_name: &str) -> Result<Option<String>> {
    let sig_name = format!("{asset_name}.sig");
    let Some((_, url)) = rel.asset(|n| n == sig_name) else {
        return Ok(None);
    };
    let body: String = crate::http::agent().get(url)
        .call()
        .and_then(|mut r| r.body_mut().read_to_string())
        .context("signature asset fetch failed")?;
    Ok(Some(body.trim().to_string()))
}

fn verify_bytes_with(pub_b64: &str, data: &[u8], sig_b64: &str) -> Result<()> {
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    let pub_raw = b64.decode(pub_b64).context("bad embedded public key")?;
    let key = ed25519_dalek::VerifyingKey::from_bytes(
        pub_raw.as_slice().try_into().context("bad embedded public key")?,
    )
    .context("bad embedded public key")?;
    let sig_raw = b64.decode(sig_b64.trim()).context("bad signature encoding")?;
    let sig_arr: [u8; 64] = sig_raw
        .as_slice()
        .try_into()
        .context("bad signature length")?;
    let sig = ed25519_dalek::Signature::from_bytes(&sig_arr);
    use ed25519_dalek::Verifier;
    key.verify(data, &sig)
        .context("signature verification failed")
}

fn verify_sig_with(pub_b64: &str, file: &Path, sig_b64: &str) -> Result<()> {
    verify_bytes_with(pub_b64, &std::fs::read(file)?, sig_b64)
}

/// Check `file` against the release's ed25519 `.sig` asset. A release
/// without one is refused: the `.sha256` sidecars ship through the same
/// channel as the payload, so whoever can swap the payload can swap them.
fn verify(rel: &Release, file: &Path, asset_name: &str) -> Result<()> {
    let sig = expected_sig(rel, asset_name)?
        .with_context(|| format!("release has no signature for {asset_name}"))?;
    verify_sig_with(SIGNING_PUB_B64, file, &sig)?;
    verify_manifest(rel, file, asset_name)
}

/// Signed manifest (when the release ships one): the file's sha256 must
/// match the entry bound to this version — a legitimately signed *old*
/// asset re-served under a new tag fails here.
fn verify_manifest(rel: &Release, file: &Path, asset_name: &str) -> Result<()> {
    let Some(m) = &rel.manifest else { return Ok(()) };
    use sha2::Digest;
    let sum = sha2::Sha256::digest(&std::fs::read(file)?);
    let got = hex(&sum);
    let Some(want) = m.assets.get(asset_name) else {
        bail!("{asset_name} is not listed in release.json");
    };
    if !want.eq_ignore_ascii_case(&got) {
        bail!("{asset_name} sha256 does not match release.json");
    }
    Ok(())
}

/// Download the release, swap it over the running `.app`, relaunch.
/// Returns the new app path; the caller should exit its event loop.
#[cfg(target_os = "macos")]
pub fn install(rel: &Release) -> Result<PathBuf> {
    let app = current_bundle().context("not running from a .app bundle")?;
    // Random temp dir (tempfile Builder), like the Linux path: a fixed
    // name in the shared temp dir could be squatted/symlinked by another
    // local user before the verified payload lands there.
    let tmpdir = tempfile::Builder::new()
        .prefix("quickshort-update-")
        .tempdir()?;
    let tmp = tmpdir.path().to_path_buf();

    let (name, url) = rel
        .asset(|n| n.ends_with("-macos.zip"))
        .context("release has no *-macos.zip asset")?;
    let zip = tmp.join(name);
    download(url, &zip)?;
    verify(rel, &zip, name)?;

    if !std::process::Command::new("/usr/bin/ditto")
        .args(["-xk"])
        .arg(&zip)
        .arg(&tmp)
        .status()
        .context("unzip failed")?
        .success()
    {
        bail!("unzip failed");
    }

    let new_app = tmp.join("Quickshort.app");
    for bin in ["quickshort", "qs-editor"] {
        if !new_app.join("Contents/MacOS").join(bin).is_file() {
            bail!("update archive is missing Quickshort.app/Contents/MacOS/{bin}");
        }
    }

    // swap: move the old bundle aside, drop the new one in place
    let backup = app.with_extension(format!("old-{}", unix_ts()?));
    std::fs::rename(&app, &backup).context("can't move the old app aside")?;
    match std::fs::rename(&new_app, &app) {
        Ok(()) => {
            let _ = std::fs::remove_dir_all(&backup);
        }
        Err(e) => {
            let _ = std::fs::rename(&backup, &app); // roll back
            return Err(e).context("can't install the new app");
        }
    }
    Ok(app)
}

/// Upgrade the Debian package or replace the whole AppImage.
#[cfg(target_os = "linux")]
pub fn install(rel: &Release) -> Result<PathBuf> {
    let tmp = tempfile::Builder::new()
        .prefix("quickshort-update-")
        .tempdir()?;

    // AppImage: the whole app is one file — download and replace it
    if let Ok(appimage) = std::env::var("APPIMAGE") {
        let (name, url) = rel
            .asset(|n| n.ends_with(".AppImage"))
            .context("release has no AppImage asset")?;
        let f = tmp.path().join(name);
        download(url, &f)?;
        verify(rel, &f, name)?;
        set_exec(&f)?;
        // stage next to the target so rename stays on one filesystem
        let staged = PathBuf::from(&appimage).with_extension("new");
        std::fs::copy(&f, &staged).context("can't stage AppImage")?;
        std::fs::rename(&staged, &appimage).context("can't replace AppImage")?;
        return Ok(PathBuf::from(appimage));
    }

    let exe = std::env::current_exe().context("can't locate current exe")?;
    if exe != Path::new("/usr/bin/quickshort") {
        bail!("Debian package upgrades require /usr/bin/quickshort; install the .deb manually");
    }
    let (name, url) = rel
        .asset(|n| n == "quickshort_amd64.deb")
        .context("release has no linux .deb asset")?;
    let deb = tmp.path().join(name);
    download(url, &deb)?;
    verify(rel, &deb, name)?;
    let status = std::process::Command::new("/usr/bin/pkexec")
        .args(["/usr/bin/apt-get", "--yes", "--no-remove", "install"])
        .arg(&deb)
        .status()
        .context("could not start the Debian package upgrade; install the .deb manually")?;
    if !status.success() {
        bail!("Debian package upgrade failed ({status}); install the .deb manually");
    }
    Ok(exe)
}

/// Download the NSIS installer and run it; the caller then exits and the
/// installer performs the upgrade.
#[cfg(target_os = "windows")]
pub fn install(rel: &Release) -> Result<PathBuf> {
    let (name, url) = rel
        .asset(|n| n.ends_with("Setup.exe") || n.ends_with("setup.exe"))
        .context("release has no windows installer asset")?;
    // Random temp dir like macOS/Linux: a fixed name in the shared temp
    // dir can be squatted/symlinked by another local user, and a stale
    // locked installer from a previous run fails the download. keep()
    // because the installer may still read the file after we exit.
    let setup = tempfile::Builder::new()
        .prefix("quickshort-update-")
        .tempdir()?
        .keep()
        .join(name);
    download(url, &setup)?;
    verify(rel, &setup, name)?;
    std::process::Command::new(&setup)
        .spawn()
        .context("can't launch installer")?;
    Ok(std::env::current_exe()?)
}

/// Relaunch the freshly installed app; the current process must exit.
/// Windows relaunches itself from the NSIS installer — nothing to do.
#[cfg(target_os = "macos")]
pub fn relaunch(app: &Path) -> Result<()> {
    std::process::Command::new("open")
        .arg("-n")
        .arg(app)
        .spawn()
        .context("relaunch failed")?;
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn relaunch(exe: &Path) -> Result<()> {
    std::process::Command::new(exe)
        .spawn()
        .context("relaunch failed")?;
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn relaunch(_exe: &Path) -> Result<()> {
    Ok(())
}

#[cfg(target_os = "linux")]
fn set_exec(p: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).context("chmod failed")
}

/// `/Applications/Quickshort.app` (or wherever the bundle lives), walking up
/// from the executable. `None` when running an unbundled binary (dev builds).
#[cfg(target_os = "macos")]
fn current_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .map(|p| p.to_path_buf())
}

#[cfg(target_os = "macos")]
fn unix_ts() -> Result<u64> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs())
}

/// Semver compare with real pre-release ordering: 1.0.0 > 1.0.0-beta,
/// so a user on a beta is offered the stable release with the same
/// number. Unparseable versions compare equal (don't offer).
fn is_newer(a: &str, b: &str) -> bool {
    match (semver::Version::parse(a), semver::Version::parse(b)) {
        (Ok(va), Ok(vb)) => va > vb,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_compare() {
        assert!(is_newer("0.2.0", "0.1.0"));
        assert!(is_newer("0.1.1", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.0.9", "0.1.0"));
        assert!(is_newer("1.0.0-beta", "0.9.9"));
        // pre-release ordering: stable outranks the beta at the same number
        assert!(is_newer("1.0.0", "1.0.0-beta"));
        assert!(!is_newer("1.0.0-beta", "1.0.0"));
        assert!(is_newer("1.0.0-beta.2", "1.0.0-beta.1"));
    }

    #[test]
    fn signature_roundtrip() {
        use base64::Engine;
        use ed25519_dalek::Signer;
        let b64 = base64::engine::general_purpose::STANDARD;
        let sk = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
        let pub_b64 = b64.encode(sk.verifying_key().to_bytes());
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("asset.bin");
        std::fs::write(&f, b"release payload").unwrap();
        let sig_b64 = b64.encode(sk.sign(b"release payload").to_bytes());
        verify_sig_with(&pub_b64, &f, &sig_b64).unwrap();
        std::fs::write(&f, b"tampered payload").unwrap();
        assert!(verify_sig_with(&pub_b64, &f, &sig_b64).is_err());
    }

    #[test]
    fn release_without_signature_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("quickshort_amd64.deb");
        std::fs::write(&f, b"payload").unwrap();
        let rel = Release {
            version: "9.9.9".into(),
            assets: vec![
                ("quickshort_amd64.deb".into(), "https://invalid/deb".into()),
                ("linux.sha256".into(), "https://invalid/sha".into()),
            ],
            manifest: None,
        };
        let err = verify(&rel, &f, "quickshort_amd64.deb").unwrap_err();
        assert!(err.to_string().contains("no signature"), "{err:#}");
    }

    #[test]
    fn manifest_version_must_match_the_tag() {
        let body = r#"{"version":"1.0.0","assets":{}}"#;
        assert!(parse_manifest(body, "1.0.0").is_ok());
        assert!(parse_manifest(body, "2.0.0").is_err());
        assert!(parse_manifest("not json", "1.0.0").is_err());
    }

    #[test]
    fn a_signed_asset_missing_or_mismatched_in_the_manifest_is_refused() {
        use sha2::Digest;
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("asset.zip");
        std::fs::write(&f, b"payload").unwrap();
        let sha = hex(&sha2::Sha256::digest(b"payload"));

        let rel = |assets: &[(&str, &str)]| Release {
            version: "1.0.0".into(),
            assets: vec![],
            manifest: Some(Manifest {
                version: "1.0.0".into(),
                assets: assets
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
            }),
        };
        // matching hash passes
        let good = rel(&[("asset.zip", &sha)]);
        verify_manifest(&good, &f, "asset.zip").unwrap();
        // unlisted asset refused
        let empty = rel(&[]);
        assert!(verify_manifest(&empty, &f, "asset.zip").is_err());
        // hash of a different file refused
        let wrong = rel(&[("asset.zip", &"0".repeat(64))]);
        assert!(verify_manifest(&wrong, &f, "asset.zip").is_err());
    }

    /// Live check — `cargo test -p qs-app -- --ignored`
    #[test]
    #[ignore]
    fn live_release_check() {
        let r = check().unwrap();
        log::info!("latest release: {r:?}", r = r.map(|r| r.version));
    }
}
