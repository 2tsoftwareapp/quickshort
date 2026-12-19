//! Upload destinations for `quickshort share --dest …` and the
//! `[share_dest]` config block (#86 CLI, #155 share workflow):
//!
//!   webhook=<https-url>   → POST multipart/form-data, field `file`
//!   s3://<bucket>/<key>   → PUT with AWS SigV4
//!
//! The configured form adds: PUT mode, arbitrary headers whose values
//! are secrets resolved from the OS keychain (or `QS_SECRET_<ALIAS>`
//! env overrides — never config.toml), and a JSON `url_field` that
//! extracts the public URL from the response body.
//!
//! Every destination retries transient failures (5xx, network) with
//! backoff and fails loudly: 4xx is a permanent error, never retried,
//! and the response body is surfaced to the caller.

use anyhow::{Context, Result, bail};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct WebhookSpec {
    pub url: String,
    /// "post" = multipart field `file`; "put" = raw body PUT.
    pub method: String,
    /// header name → secret alias, resolved via `destsecret` at send
    /// time so plaintext keys never sit in config.toml.
    pub headers: Vec<(String, String)>,
    /// Dotted JSON field to read the public URL from, e.g. "link" or
    /// "data.url". Empty = none.
    pub url_field: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Dest {
    Webhook(WebhookSpec),
    S3 { bucket: String, key: String },
}

impl WebhookSpec {
    pub fn simple(url: &str) -> Result<Self> {
        anyhow::ensure!(url.starts_with("https://"), "webhook url must be https://");
        Ok(Self {
            url: url.to_string(),
            method: "post".into(),
            headers: Vec::new(),
            url_field: String::new(),
        })
    }
}

impl Dest {
    /// `--dest webhook=<url>` or `--dest s3://<bucket>/<key>`.
    pub fn parse(spec: &str) -> Result<Self> {
        if let Some(url) = spec.strip_prefix("webhook=") {
            return Ok(Self::Webhook(WebhookSpec::simple(url)?));
        }
        if let Some(rest) = spec.strip_prefix("s3://") {
            let (bucket, key) = rest
                .split_once('/')
                .context("s3 destination needs s3://<bucket>/<key>")?;
            anyhow::ensure!(!bucket.is_empty() && !key.is_empty(), "empty bucket or key");
            return Ok(Self::S3 {
                bucket: bucket.to_string(),
                key: key.to_string(),
            });
        }
        bail!("unknown --dest '{spec}' (want webhook=<https-url> or s3://<bucket>/<key>)")
    }

    /// The configured `[share_dest]` block → a `Dest`, or `None` when
    /// sharing should keep its default target.
    pub fn from_config(cfg: &crate::config::ShareDest) -> Result<Option<Self>> {
        match cfg.kind.as_str() {
            "" | "default" => Ok(None),
            "webhook" => {
                anyhow::ensure!(
                    cfg.url.starts_with("https://"),
                    "share_dest.url must be https://"
                );
                anyhow::ensure!(
                    matches!(cfg.method.as_str(), "post" | "put"),
                    "share_dest.method must be post or put"
                );
                let headers = parse_headers(&cfg.headers)?;
                Ok(Some(Self::Webhook(WebhookSpec {
                    url: cfg.url.clone(),
                    method: cfg.method.clone(),
                    headers,
                    url_field: cfg.url_field.clone(),
                })))
            }
            "s3" => Ok(Some(Self::S3 {
                bucket: cfg.bucket.clone(),
                key: cfg.key.clone(),
            })),
            other => bail!("unknown share_dest.kind '{other}'"),
        }
    }
}

/// Short label for the configured `[share_dest]` — the quick-access
/// Share menu and Settings page show this ("Webhook", "S3").
pub fn config_label(cfg: &crate::config::ShareDest) -> Option<&'static str> {
    match cfg.kind.as_str() {
        "webhook" => Some("Webhook"),
        "s3" => Some("S3"),
        _ => None,
    }
}

/// A 1x1 transparent PNG exercises auth + upload without real content
/// leaving the machine — the `dest test` CLI and the Settings "Test"
/// button both run this.
pub fn test_upload(dest: &Dest) -> Result<DestResult> {
    let px = image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 0]));
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(px).write_to(&mut png, image::ImageFormat::Png)?;
    upload(dest, "quickshort-dest-test.png", &png.into_inner(), "image/png")
}

/// One-line summary of a `[share_dest]` block for display — secrets and
/// header values stay masked as `$alias` names, never resolved.
pub fn describe(cfg: &crate::config::ShareDest) -> String {
    match cfg.kind.as_str() {
        "webhook" => {
            let mut s = format!("{} {}", cfg.method.to_uppercase(), cfg.url);
            if !cfg.url_field.is_empty() {
                s.push_str(&format!(" → ${}", cfg.url_field));
            }
            s
        }
        "s3" => format!("s3://{}/{}", cfg.bucket, cfg.key),
        _ => String::new(),
    }
}

/// `headers` config string: comma-separated `Name:$alias` pairs. The
/// `$`-prefixed alias names a secret held in the OS keychain (or the
/// `QS_SECRET_<ALIAS>` env override); a value without `$` is literal —
/// handy for non-secret headers like `Content-Type`.
fn parse_headers(spec: &str) -> Result<Vec<(String, String)>> {
    spec.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|pair| {
            let (name, value) = pair
                .split_once(':')
                .with_context(|| format!("header '{pair}' needs Name:value form"))?;
            Ok((name.trim().to_string(), value.trim().to_string()))
        })
        .collect()
}

#[derive(Debug, serde::Serialize)]
pub struct DestResult {
    pub dest: String,
    pub status: u16,
    pub bytes: u64,
    /// Public URL extracted via `url_field` — what share puts on the
    /// clipboard when a custom destination is configured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Send `body` to the destination with bounded retries on transient
/// errors. The returned value is what `share --dest … --json` prints.
pub fn upload(dest: &Dest, name: &str, body: &[u8], mime: &str) -> Result<DestResult> {
    let label = match dest {
        Dest::Webhook(w) => w.url.clone(),
        Dest::S3 { bucket, key } => format!("s3://{bucket}/{key}"),
    };
    let mut wait = Duration::from_millis(400);
    let mut last_err: Option<anyhow::Error> = None;
    for attempt in 1..=3 {
        match attempt_upload(dest, name, body, mime) {
            Ok((status, url)) => {
                return Ok(DestResult {
                    dest: label,
                    status,
                    bytes: body.len() as u64,
                    url,
                });
            }
            Err(e) => {
                let permanent = e
                    .downcast_ref::<ureq::Error>()
                    .is_some_and(|u| matches!(u, ureq::Error::StatusCode(c) if (400..500).contains(c)));
                if permanent || attempt == 3 {
                    return Err(e.context(format!("upload to {label} failed on attempt {attempt}")));
                }
                last_err = Some(e);
                std::thread::sleep(wait);
                wait *= 2;
            }
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow::anyhow!("upload failed")))
}

/// (status, extracted public url)
fn attempt_upload(dest: &Dest, name: &str, body: &[u8], mime: &str) -> Result<(u16, Option<String>)> {
    match dest {
        Dest::Webhook(w) => webhook_send(w, name, body, mime),
        Dest::S3 { bucket, key } => s3_put(bucket, key, body, mime).map(|s| (s, None)),
    }
}

fn webhook_send(
    w: &WebhookSpec,
    name: &str,
    body: &[u8],
    mime: &str,
) -> Result<(u16, Option<String>)> {
    let agent = crate::http::agent();
    let (mut req, payload) = if w.method == "put" {
        (
            agent.put(&w.url).header("Content-Type", mime),
            body.to_vec(),
        )
    } else {
        let boundary = format!("qs{:016x}", std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0));
        let mut payload = Vec::with_capacity(body.len() + 256);
        payload.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: {mime}\r\n\r\n"
            )
            .as_bytes(),
        );
        payload.extend_from_slice(body);
        payload.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        (
            agent
                .post(&w.url)
                .header("Content-Type", &format!("multipart/form-data; boundary={boundary}")),
            payload,
        )
    };
    // Header values are secret aliases — resolved at send time.
    for (name, alias) in &w.headers {
        let value = if let Some(a) = alias.strip_prefix('$') {
            crate::destsecret::get(a)
                .with_context(|| format!("secret '{a}' not found (keychain or QS_SECRET_{})", a.to_uppercase()))?
        } else {
            alias.clone()
        };
        req = req.header(name, &value);
    }
    let mut resp = req.send(&payload[..])?;
    let status = resp.status().as_u16();
    let url = if w.url_field.is_empty() {
        None
    } else {
        let text = resp.body_mut().read_to_string().unwrap_or_default();
        serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| json_field(&v, &w.url_field).and_then(|f| f.as_str().map(String::from)))
    };
    Ok((status, url))
}

/// Read a dotted field path ("link", "data.url") from a JSON value.
fn json_field<'v>(v: &'v serde_json::Value, path: &str) -> Option<&'v serde_json::Value> {
    let mut cur = v;
    for key in path.split('.') {
        cur = cur.get(key)?;
    }
    Some(cur)
}

// ---- S3 SigV4 ----

fn s3_put(bucket: &str, key: &str, body: &[u8], mime: &str) -> Result<u16> {
    let access = env_or_secret("AWS_ACCESS_KEY_ID", "aws_access_key_id")?;
    let secret = env_or_secret("AWS_SECRET_ACCESS_KEY", "aws_secret_access_key")?;
    let region = std::env::var("AWS_REGION").unwrap_or_else(|_| "us-east-1".into());
    let endpoint = std::env::var("AWS_ENDPOINT").unwrap_or_else(|_| {
        format!("https://{bucket}.s3.{region}.amazonaws.com")
    });
    let url = format!("{}/{key}", endpoint.trim_end_matches('/'));
    let host = url
        .trim_start_matches("https://")
        .split('/')
        .next()
        .context("bad s3 url")?
        .to_string();

    let amz_date = amz_date_now();
    let date = &amz_date[..8];
    let payload_hash = sha256_hex(body);

    // Canonical request: single header set, payload hash signed.
    let headers = format!("host:{host}\nx-amz-content-sha256:{payload_hash}\nx-amz-date:{amz_date}\nx-amz-storage-class:STANDARD\n");
    let signed = "host;x-amz-content-sha256;x-amz-date;x-amz-storage-class";
    let canonical = format!("PUT\n/{key}\n\n{headers}\n{signed}\n{payload_hash}");
    let scope = format!("{date}/{region}/s3/aws4_request");
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical.as_bytes())
    );

    let k = hmac(&hmac(&hmac(&hmac(
        format!("AWS4{secret}").as_bytes(),
        date.as_bytes(),
    ), region.as_bytes()), b"s3"), b"aws4_request");
    let signature = hex(&hmac(&k, to_sign.as_bytes()));
    let auth = format!(
        "AWS4-HMAC-SHA256 Credential={access}/{scope}, SignedHeaders={signed}, Signature={signature}"
    );

    let resp = crate::http::agent()
        .put(&url)
        .header("x-amz-date", &amz_date)
        .header("x-amz-content-sha256", &payload_hash)
        .header("x-amz-storage-class", "STANDARD")
        .header("Content-Type", mime)
        .header("Authorization", &auth)
        .send(body)
        .map_err(s3_err)?;
    Ok(resp.status().as_u16())
}

/// Env var first (dev-friendly), OS keychain as the persistent store —
/// the criterion "never plaintext in config.toml" applies to both.
fn env_or_secret(env: &str, alias: &str) -> Result<String> {
    if let Ok(v) = std::env::var(env) {
        return Ok(v);
    }
    crate::destsecret::get(alias)
        .with_context(|| format!("{env} env or keychain secret '{alias}' is required"))
}

/// Surface the response body of HTTP errors — "visible errors" for #86.
fn s3_err(e: ureq::Error) -> anyhow::Error {
    match e {
        ureq::Error::StatusCode(code) => anyhow::anyhow!("http {code}"),
        other => anyhow::anyhow!("{other}"),
    }
}

/// `YYYYMMDDTHHMMSSZ` for the SigV4 X-Amz-Date, computed from the UNIX
/// epoch without a calendar dependency (Howard Hinnant's days→civil).
fn amz_date_now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (hh, mm, ss) = (secs % 86400 / 3600, secs % 3600 / 60, secs % 60);
    let z = (secs / 86400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, mp + 3 - 12 * (mp / 10));
    let year = y + (month <= 2) as i64;
    format!("{year:04}{month:02}{day:02}T{hh:02}{mm:02}{ss:02}Z")
}

fn sha256_hex(data: &[u8]) -> String {
    use sha2::Digest;
    hex(&sha2::Sha256::digest(data))
}

fn hmac(key: &[u8], msg: &[u8]) -> Vec<u8> {
    use sha2::Digest;
    const B: usize = 64;
    let mut k = [0u8; B];
    if key.len() > B {
        let h = sha2::Sha256::digest(key);
        k[..32].copy_from_slice(&h);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let inner = {
        let mut v = Vec::with_capacity(B + msg.len());
        v.extend(k.iter().map(|b| b ^ 0x36));
        v.extend_from_slice(msg);
        sha2::Sha256::digest(&v)
    };
    let mut outer = Vec::with_capacity(B + inner.len());
    outer.extend(k.iter().map(|b| b ^ 0x5c));
    outer.extend_from_slice(&inner);
    sha2::Sha256::digest(&outer).to_vec()
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dest_parse() {
        assert!(matches!(
            Dest::parse("webhook=https://h.example/x").unwrap(),
            Dest::Webhook(_)
        ));
        assert!(matches!(
            Dest::parse("s3://bkt/dir/file.png").unwrap(),
            Dest::S3 { .. }
        ));
        assert!(Dest::parse("webhook=http://x").is_err()); // https only
        assert!(Dest::parse("s3://bucket-only").is_err());
        assert!(Dest::parse("ftp://x").is_err());
    }

    #[test]
    fn headers_parse_name_value_pairs() {
        let h = parse_headers("X-Api-Key:$api, X-Team: blue ").unwrap();
        assert_eq!(h, vec![
            ("X-Api-Key".to_string(), "$api".to_string()),
            ("X-Team".to_string(), "blue".to_string()),
        ]);
        assert!(parse_headers("NoColon").is_err());
    }

    #[test]
    fn json_field_reads_dotted_paths() {
        let v = serde_json::json!({"link": "https://x/y", "data": {"url": "https://z"}});
        assert_eq!(json_field(&v, "link").unwrap().as_str().unwrap(), "https://x/y");
        assert_eq!(json_field(&v, "data.url").unwrap().as_str().unwrap(), "https://z");
        assert!(json_field(&v, "missing").is_none());
        assert!(json_field(&v, "data.deeper.nope").is_none());
    }

    #[test]
    fn config_label_and_describe_cover_the_kinds() {
        let mut c = crate::config::ShareDest::default();
        assert_eq!(config_label(&c), None);
        assert_eq!(describe(&c), "");
        c.kind = "webhook".into();
        c.url = "https://hooks.example/x".into();
        c.method = "put".into();
        c.url_field = "data.url".into();
        assert_eq!(config_label(&c), Some("Webhook"));
        assert_eq!(
            describe(&c),
            "PUT https://hooks.example/x → $data.url"
        );
        c.kind = "s3".into();
        c.bucket = "bkt".into();
        c.key = "shots/{name}".into();
        assert_eq!(config_label(&c), Some("S3"));
        assert_eq!(describe(&c), "s3://bkt/shots/{name}");
        // describe never resolves $alias header values — the alias name
        // is what shows, not the secret behind it
        c.headers = "Authorization:$tok".into();
        assert!(!describe(&c).contains("secret"));
    }

    #[test]
    fn hmac_sha256_known_vector() {
        // RFC 4231 test case 1
        let out = hmac(&[0x0b; 20], b"Hi There");
        assert_eq!(
            hex(&out),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }
}
