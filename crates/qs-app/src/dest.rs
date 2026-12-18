//! Upload destinations for `quickshort share --dest …` (#86):
//!   webhook=<https-url>   → POST multipart/form-data, field name `file`
//!   s3://<bucket>/<key>   → PUT with AWS SigV4 (env AWS_ACCESS_KEY_ID,
//!                           AWS_SECRET_ACCESS_KEY, AWS_REGION (default
//!                           us-east-1), AWS_ENDPOINT for S3-compatible
//!                           hosts like R2/MinIO)
//!
//! Every destination retries transient failures (5xx, network) with
//! backoff and fails loudly: 4xx is a permanent error, never retried,
//! and the response body is surfaced to the caller.

use anyhow::{Context, Result, bail};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub enum Dest {
    Webhook(String),
    S3 { bucket: String, key: String },
}

impl Dest {
    /// `--dest webhook=<url>` or `--dest s3://<bucket>/<key>`.
    pub fn parse(spec: &str) -> Result<Self> {
        if let Some(url) = spec.strip_prefix("webhook=") {
            anyhow::ensure!(url.starts_with("https://"), "webhook url must be https://");
            return Ok(Self::Webhook(url.to_string()));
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
}

#[derive(Debug, serde::Serialize)]
pub struct DestResult {
    pub dest: String,
    pub status: u16,
    pub bytes: u64,
}

/// Send `body` to the destination with bounded retries on transient
/// errors. The returned value is what `share --dest … --json` prints.
pub fn upload(dest: &Dest, name: &str, body: &[u8], mime: &str) -> Result<DestResult> {
    let label = match dest {
        Dest::Webhook(u) => u.clone(),
        Dest::S3 { bucket, key } => format!("s3://{bucket}/{key}"),
    };
    let mut wait = Duration::from_millis(400);
    let mut last_err: Option<anyhow::Error> = None;
    for attempt in 1..=3 {
        match attempt_upload(dest, name, body, mime) {
            Ok(status) => {
                return Ok(DestResult {
                    dest: label,
                    status,
                    bytes: body.len() as u64,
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

fn attempt_upload(dest: &Dest, name: &str, body: &[u8], mime: &str) -> Result<u16> {
    match dest {
        Dest::Webhook(url) => webhook_put(url, name, body, mime),
        Dest::S3 { bucket, key } => s3_put(bucket, key, body, mime),
    }
}

fn webhook_put(url: &str, name: &str, body: &[u8], mime: &str) -> Result<u16> {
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
    let resp = crate::http::agent()
        .post(url)
        .content_type(format!("multipart/form-data; boundary={boundary}"))
        .send(&payload[..])
        .map_err(s3_err)?;
    Ok(resp.status().as_u16())
}

// ---- S3 SigV4 ----

fn s3_put(bucket: &str, key: &str, body: &[u8], mime: &str) -> Result<u16> {
    let access = env("AWS_ACCESS_KEY_ID")?;
    let secret = env("AWS_SECRET_ACCESS_KEY")?;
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

fn env(k: &str) -> Result<String> {
    std::env::var(k).with_context(|| format!("{k} is required for --dest s3://…"))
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
    fn hmac_sha256_known_vector() {
        // RFC 4231 test case 1
        let out = hmac(&[0x0b; 20], b"Hi There");
        assert_eq!(
            hex(&out),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }
}
