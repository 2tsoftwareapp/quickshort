//! Link sharing through the `quickshort-share` Cloudflare Worker.
//! The image is encoded as WebP (q95 — visually lossless at ~2-3x
//! smaller than PNG), uploaded over HTTPS, and served back from an
//! unguessable URL that expires after a few days — no tunnel, no local
//! server, and the process that shared it does not need to stay alive.
//!
//! Uploads also return a `delete_key`: a one-time 128-bit token the
//! worker only stores as SHA-256. Passing it to `revoke` deletes the
use anyhow::{Context, Result};
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

const ENDPOINT: &str = "https://share.2tsoftware.app";
/// Lossy WebP at this quality is visually indistinguishable from the PNG
/// source on screenshots while roughly halving upload + storage cost.
const WEBP_QUALITY: f32 = 95.0;
/// Mirrors the worker's MAX_BYTES — checked before upload so an
/// oversized capture fails with a readable error instead of a bare 413.
const MAX_UPLOAD_BYTES: usize = 12 * 1024 * 1024;

pub struct SharedLink {
    pub url: String,
    /// one-time token to delete the image early — keep it, lose it and
    /// the image stays up until expiry
    pub delete_key: String,
    /// seconds until the worker drops the image (KV TTL)
    pub expires_s: u64,
    /// absolute unix time the link can never outlive (meta TTL /
    /// lifecycle backstop). `expires_s` slides forward with every view,
    /// so the ledger keeps the delete key until this stamp.
    pub hard_expires_at: Option<u64>,
    /// extension of the stored image — revoke addresses the raw image
    pub ext: String,
    /// link self-destructs after the first successful read
    pub burn_once: bool,
}

impl std::fmt::Debug for SharedLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedLink")
            .field("url", &redacted_url(&self.url))
            .field("delete_key", &"***")
            .field("expires_s", &self.expires_s)
            .field("hard_expires_at", &self.hard_expires_at)
            .field("ext", &self.ext)
            .field("burn_once", &self.burn_once)
            .finish()
    }
}

/// Share URLs carry the private access token in the last path segment, and
/// the delete key revokes the link — neither may reach a log or bug report.
fn redacted_url(url: &str) -> String {
    let Some((head, tail)) = url.rsplit_once('/') else {
        return "***".into();
    };
    let short: String = tail.chars().take(6).collect();
    format!("{head}/{short}…")
}

/// Stateless — every call is a plain upload. `Arc`-shaped because the
/// host and one-shot CLI paths already hold it that way.
pub struct ShareManager;

impl SharedLink {
    /// Toast/notification tail: how long the link lives.
    pub fn note(&self) -> String {
        if self.delete_key.starts_with(crate::gdrive::KEY_PREFIX) {
            "saved to your Google Drive".into()
        } else if self.burn_once {
            "view-once link".into()
        } else {
            format!("expires in {}d", self.expires_s / 86400)
        }
    }
}

impl ShareManager {
    pub fn new() -> Arc<Self> {
        Arc::new(Self)
    }

    /// Upload `img` and return its public URL. Blocks for the encode +
    /// upload — the caller runs this on a worker thread.
    pub fn share(&self, img: &RgbaImage) -> Result<SharedLink> {
        let cfg = crate::config::Config::load();
        // Custom destination wins over every built-in path (#155) —
        // the user explicitly pointed Share at their own storage.
        if let Some(dest) = crate::dest::Dest::from_config(&cfg.share_dest)? {
            return self.share_to_dest(img, &dest);
        }
        if crate::gdrive::available() && cfg.share_to_drive {
            return crate::gdrive::share(img);
        }
        self.share_with(img, &crate::share_crypto::ShareOptions::from_config(&cfg))
    }

    /// Always upload through the built-in path (Google Drive or the
    /// Quickshort worker) — the quick-access Share menu offers this as
    /// the alternative when `[share_dest]` is configured, so the user
    /// can still pick the quick link per capture.
    pub fn share_builtin(&self, img: &RgbaImage) -> Result<SharedLink> {
        let cfg = crate::config::Config::load();
        if crate::gdrive::available() && cfg.share_to_drive {
            return crate::gdrive::share(img);
        }
        self.share_with(img, &crate::share_crypto::ShareOptions::from_config(&cfg))
    }

    /// Upload to the user's own S3 bucket or webhook. The returned URL
    /// is what lands on the clipboard — webhook configs extract it from
    /// the response via `url_field`; S3 constructs it from the endpoint.
    fn share_to_dest(&self, img: &RgbaImage, dest: &crate::dest::Dest) -> Result<SharedLink> {
        let webp = webp::Encoder::from_rgba(img.as_raw(), img.width(), img.height())
            .encode(WEBP_QUALITY)
            .to_vec();
        anyhow::ensure!(webp.len() <= MAX_UPLOAD_BYTES, "capture too large to upload");
        let name = format!(
            "share-{}.webp",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0)
        );
        let dest = match dest {
            // `{name}` in the configured key templates the upload name
            crate::dest::Dest::S3 { bucket, key } => crate::dest::Dest::S3 {
                bucket: bucket.clone(),
                key: key.replace("{name}", &name),
            },
            other => other.clone(),
        };
        let r = crate::dest::upload(&dest, &name, &webp, "image/webp")?;
        anyhow::ensure!(
            (200..300).contains(&r.status),
            "destination {} returned http {}", r.dest, r.status
        );
        let url = match r.url.clone() {
            Some(u) => u,
            None => match &dest {
                crate::dest::Dest::S3 { bucket, key } => {
                    let region =
                        std::env::var("AWS_REGION").unwrap_or_else(|_| "us-east-1".into());
                    let base = std::env::var("AWS_ENDPOINT").unwrap_or_else(|_| {
                        format!("https://{bucket}.s3.{region}.amazonaws.com")
                    });
                    format!("{}/{key}", base.trim_end_matches('/'))
                }
                crate::dest::Dest::Webhook(w) => {
                    if w.url_field.is_empty() {
                        w.url.clone() // PUT-style endpoint IS the location
                    } else {
                        anyhow::bail!(
                            "webhook returned no '{}' field — set share_dest.url_field to the JSON key carrying the public URL",
                            w.url_field
                        );
                    }
                }
            },
        };
        Ok(SharedLink {
            url,
            delete_key: String::new(), // custom storage — no revoke token
            expires_s: 0,
            hard_expires_at: None,
            ext: "webp".into(),
            burn_once: false,
        })
    }

    /// `share` plus the E2EE options the caller asked for. The URL's
    /// `#k=`/`#w=` fragment is the key — it never reaches the worker.
    pub fn share_with(
        &self,
        img: &RgbaImage,
        opts: &crate::share_crypto::ShareOptions,
    ) -> Result<SharedLink> {
        let endpoint = std::env::var("QS_SHARE_URL").unwrap_or_else(|_| ENDPOINT.into());
        let webp = webp::Encoder::from_rgba(img.as_raw(), img.width(), img.height())
            .encode(WEBP_QUALITY)
            .to_vec();
        anyhow::ensure!(
            webp.len() <= MAX_UPLOAD_BYTES,
            "capture is too large to share ({} MB > {} MB limit)",
            webp.len() / (1024 * 1024),
            MAX_UPLOAD_BYTES / (1024 * 1024)
        );
        if opts.e2ee {
            let (body, fragment) =
                crate::share_crypto::encrypt(&webp, opts.password.as_deref())?;
            anyhow::ensure!(
                body.len() <= MAX_UPLOAD_BYTES,
                "capture is too large to share"
            );
            let mut qs = String::from("enc=1");
            if opts.ttl_s > 0 {
                qs.push_str(&format!("&ttl={}", opts.ttl_s));
            }
            if opts.burn_once {
                qs.push_str("&burn=1");
            }
            if opts.password.is_some() {
                qs.push_str("&pw=1");
            }
            let mut link = upload(&endpoint, &body, "bin", &qs)?;
            link.url.push('#');
            link.url.push_str(&fragment);
            link.ext = "bin".into();
            link.burn_once = opts.burn_once;
            return Ok(link);
        }
        match upload(&endpoint, &webp, "webp", "") {
            Ok(link) => Ok(link),
            // a worker running the old png-only build rejects webp with
            // 415 — fall back to PNG so share keeps working until the
            // worker is redeployed
            Err(e) if is_unsupported_media(&e) => {
                let mut png = std::io::Cursor::new(Vec::new());
                image::DynamicImage::ImageRgba8(img.clone())
                    .write_to(&mut png, image::ImageFormat::Png)
                    .context("png encode failed")?;
                upload(&endpoint, &png.into_inner(), "png", "")
            }
            Err(e) => Err(e),
        }
    }

    /// Delete a previously shared image. Idempotent — deleting an
    /// already-expired link is a silent no-op.
    pub fn revoke(&self, e: &ShareEntry) -> Result<()> {
        if let Some(id) = e.delete_key.strip_prefix(crate::gdrive::KEY_PREFIX) {
            return crate::gdrive::delete(id);
        }
        let endpoint = std::env::var("QS_SHARE_URL").unwrap_or_else(|_| ENDPOINT.into());
        let target = delete_url(&endpoint, &e.url, &e.ext)?;
        match crate::http::agent().delete(target)
            .header("x-delete-key", &e.delete_key)
            .call()
        {
            Ok(_) => Ok(()),
            // 404 = already gone (expired or revoked) — success
            Err(ureq::Error::StatusCode(404)) => Ok(()),
            Err(e) => Err(e).context("share revoke failed"),
        }
    }
}

/// The worker takes DELETE on the raw image (`/s/<id>.<ext>`), not on the
/// landing page the user was given. A DELETE on the page answers 404, which
/// reads as "already gone", so the path must be exact.
fn delete_url(endpoint: &str, page_url: &str, ext: &str) -> Result<String> {
    // keep only the id: links minted on an older origin still revoke;
    // E2EE links carry the key in the URL fragment — drop it
    let (_, id) = page_url
        .rsplit_once("/s/")
        .context("not a share link, cannot revoke")?;
    let id = id.split('#').next().unwrap_or(id);
    // entries written before `ext` was recorded were uploaded as WebP
    let ext = if ext.is_empty() { "webp" } else { ext };
    Ok(format!("{endpoint}/s/{id}.{ext}"))
}

fn upload(endpoint: &str, body: &[u8], ext: &str, qs: &str) -> Result<SharedLink> {
    let sep = if qs.is_empty() { "" } else { "?" };
    let ct = if ext == "bin" {
        "application/octet-stream".to_string()
    } else {
        format!("image/{ext}")
    };
    let mut resp = crate::http::agent().post(format!("{endpoint}/u{sep}{qs}"))
        .content_type(ct)
        .send(body)
        .context("share upload failed")?;
    let v: serde_json::Value = resp.body_mut().read_json().context("bad share response")?;
    Ok(SharedLink {
        url: v["url"]
            .as_str()
            .map(str::to_owned)
            .context("share response has no url")?,
        // empty on old workers that predate delete support — such links
        // are not offered for revoke and can only expire
        delete_key: v["delete_key"].as_str().unwrap_or_default().to_owned(),
        expires_s: v["expires_in"].as_u64().unwrap_or(0),
        // absent on workers deployed before the field existed
        hard_expires_at: v["hard_expires_at"].as_u64(),
        ext: ext.to_owned(),
        burn_once: false,
    })
}

fn is_unsupported_media(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        matches!(
            c.downcast_ref::<ureq::Error>(),
            Some(ureq::Error::StatusCode(415))
        )
    })
}

/* ==================== share ledger (revoke across restarts) ========== */

/// One live share link — the delete key only exists while it is.
#[derive(Clone, Serialize, Deserialize)]
pub struct ShareEntry {
    /// local file this link was made from — rehydrates the badge
    pub path: PathBuf,
    pub url: String,
    /// token for DELETE /s/<id> — empty for links shared before the
    /// worker learned revoke; those can only expire
    #[serde(default)]
    pub delete_key: String,
    /// unix timestamp the worker stops serving at
    #[serde(default)]
    pub expires_at: u64,
    /// stored image extension — empty in ledgers written by older builds
    #[serde(default)]
    pub ext: String,
}

impl std::fmt::Debug for ShareEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ShareEntry")
            .field("path", &self.path)
            .field("url", &redacted_url(&self.url))
            .field("delete_key", &"***")
            .field("expires_at", &self.expires_at)
            .field("ext", &self.ext)
            .finish()
    }
}

impl ShareEntry {
    /// Menu label: the source file, plus enough of the link id to tell
    /// two shares of the same shot apart.
    pub fn label(&self) -> String {
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Unsaved capture".to_string());
        let id: String = self
            .url
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .chars()
            .take(6)
            .collect();
        format!("{name}  ({id})")
    }
}

/// `shares.json` next to `config.toml` — the set of links this install
/// can still revoke. Entries age out on their own expiry only: deleting
/// the local file does not take the link down, so the key must stay.
pub struct ShareStore {
    entries: Vec<ShareEntry>,
    dirty: bool,
}

/// Add a fresh link to the ledger.
pub fn record(path: PathBuf, link: &SharedLink) {
    ShareStore::update(&ShareStore::path(), |s| s.put(entry(path, link)));
}

/// Drop a revoked link from the ledger.
pub fn forget(url: &str) {
    ShareStore::update(&ShareStore::path(), |s| s.remove_url(url));
}

impl ShareStore {
    fn path() -> PathBuf {
        crate::config::Config::path()
            .parent()
            .map(|d| d.join("shares.json"))
            .unwrap_or_else(|| PathBuf::from("shares.json"))
    }

    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    /// The resident app and one-shot runs share the file, so a change is
    /// applied to what is on disk now, never to an older copy of it.
    fn update(path: &std::path::Path, change: impl FnOnce(&mut Self)) {
        let mut store = Self::load_from(path);
        change(&mut store);
        store.save_to(path);
    }

    fn load_from(path: &std::path::Path) -> Self {
        let entries = std::fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            entries,
            dirty: false,
        }
    }

    /// Links that can still be revoked, newest first.
    pub fn revocable(&self) -> impl Iterator<Item = &ShareEntry> {
        let now = unix_now();
        self.entries
            .iter()
            .rev()
            .filter(move |e| !e.delete_key.is_empty() && e.expires_at > now)
    }

    pub fn find_url(&self, url: &str) -> Option<&ShareEntry> {
        self.entries.iter().find(|e| e.url == url)
    }

    fn put(&mut self, e: ShareEntry) {
        // keyed by link: sharing a file again leaves the earlier link live,
        // so its delete key has to survive too
        self.entries.retain(|x| x.url != e.url);
        self.entries.push(e);
        self.dirty = true;
    }

    /// Drop the record for `url` (revoked or expired).
    fn remove_url(&mut self, url: &str) {
        let before = self.entries.len();
        self.entries.retain(|e| e.url != url);
        self.dirty |= self.entries.len() != before;
    }

    /// Drop entries past their hard expiry; returns whether anything
    /// was removed. Split from `save` so tests don't touch the ledger
    /// file.
    fn prune_expired(&mut self, now: u64) {
        let before = self.entries.len();
        self.entries.retain(|e| e.expires_at > now);
        self.dirty |= self.entries.len() != before;
    }

    /// Flush if dirty; expired entries are pruned on the way out so the
    /// file self-cleans.
    fn save_to(&mut self, p: &std::path::Path) {
        self.prune_expired(unix_now());
        if !self.dirty {
            return;
        }
        if let Ok(s) = serde_json::to_string_pretty(&self.entries) {
            // delete keys for live links: owner-only, atomic (a crash
            // mid-write must not leave an empty ledger)
            let _ = qs_platform::fs::write_private(p, s.as_bytes());
        }
        self.dirty = false;
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Build a ledger entry from a fresh upload.
pub fn entry(path: PathBuf, link: &SharedLink) -> ShareEntry {
    ShareEntry {
        path,
        url: link.url.clone(),
        delete_key: link.delete_key.clone(),
        // Drive links never expire on their own — keep them revocable.
        // Worker links outlive `expires_s` whenever they keep getting
        // views, so the delete key is kept until the hard expiry the
        // worker reported; older workers fall back to upload+expires_s.
        expires_at: if link.expires_s == 0 && !link.delete_key.is_empty() {
            u64::MAX
        } else {
            link.hard_expires_at
                .unwrap_or_else(|| unix_now() + link.expires_s)
        },
        ext: link.ext.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "https://share.2tsoftware.app/s/0123456789abcdef0123456789abcdef";

    fn live(url: &str, path: &str) -> ShareEntry {
        ShareEntry {
            path: path.into(),
            url: url.into(),
            delete_key: "k".into(),
            expires_at: unix_now() + 60,
            ext: "webp".into(),
        }
    }

    #[test]
    fn revoke_targets_the_raw_image_not_the_page() {
        assert_eq!(
            delete_url(ENDPOINT, PAGE, "png").unwrap(),
            format!("{PAGE}.png")
        );
        // old ledger entries carry no extension
        assert_eq!(
            delete_url(ENDPOINT, PAGE, "").unwrap(),
            format!("{PAGE}.webp")
        );
        // a link from the retired origin is revoked on the current one
        let old = "https://quickshort-share.tx001-dev.workers.dev/s/abc";
        assert_eq!(
            delete_url(ENDPOINT, old, "webp").unwrap(),
            format!("{ENDPOINT}/s/abc.webp")
        );
        assert!(delete_url(ENDPOINT, "https://example.com/x", "webp").is_err());
    }

    #[test]
    fn debug_output_never_contains_the_delete_key() {
        let link = SharedLink {
            url: PAGE.into(),
            delete_key: "super-secret-delete-key".into(),
            expires_s: 3600,
            hard_expires_at: None,
            ext: "webp".into(),
            burn_once: false,
        };
        let out = format!("{link:?}");
        assert!(!out.contains("super-secret-delete-key"), "{out}");
        assert!(out.contains("***"), "{out}");
        assert!(!out.contains("0123456789abcdef0123456789abcdef"), "{out}");

        let e = entry("/tmp/shot.png".into(), &link);
        let out = format!("{e:?}");
        assert!(!out.contains("super-secret-delete-key"), "{out}");
        assert!(!out.contains("0123456789abcdef0123456789abcdef"), "{out}");
    }

    #[test]
    fn two_writers_keep_each_others_links() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("shares.json");
        ShareStore::update(&file, |s| s.put(live("u/s/resident", "")));
        ShareStore::update(&file, |s| s.put(live("u/s/oneshot", "")));
        ShareStore::update(&file, |s| s.remove_url("u/s/resident"));
        let store = ShareStore::load_from(&file);
        let urls: Vec<&str> = store.revocable().map(|e| e.url.as_str()).collect();
        assert_eq!(urls, ["u/s/oneshot"]);
    }

    #[test]
    fn every_link_stays_revocable() {
        let mut store = ShareStore {
            entries: Vec::new(),
            dirty: false,
        };
        store.put(live("u/s/one", "shot.png"));
        store.put(live("u/s/two", "shot.png"));
        store.put(live("u/s/three", ""));
        let urls: Vec<&str> = store.revocable().map(|e| e.url.as_str()).collect();
        assert_eq!(urls, ["u/s/three", "u/s/two", "u/s/one"]);
    }

    /// A link shared 45 days ago but still viewed lives until the hard
    /// expiry — the delete key must survive past 30d or Revoke breaks
    /// while the image is still public.
    #[test]
    fn viewed_link_stays_revocable_past_30d() {
        let link = SharedLink {
            url: "u/s/old".into(),
            delete_key: "k".into(),
            expires_s: 30 * 86400,
            hard_expires_at: Some(unix_now() + 45 * 86400),
            ext: "webp".into(),
            burn_once: false,
        };
        let e = entry("/tmp/shot.png".into(), &link);
        let mut store = ShareStore {
            entries: vec![e],
            dirty: false,
        };
        store.prune_expired(unix_now());
        assert_eq!(store.revocable().count(), 1);
        // gone for good once the hard expiry passes too
        store.prune_expired(unix_now() + 46 * 86400);
        assert_eq!(store.revocable().count(), 0);
    }
}
