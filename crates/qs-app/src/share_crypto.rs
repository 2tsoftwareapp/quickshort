//! End-to-end encryption for share links (#81).
//!
//! The image bytes are encrypted client-side with AES-256-GCM before
//! upload — the worker only ever stores ciphertext. The key travels in
//! the URL fragment (`#k=…`), which browsers never send to the server,
//! so the link itself is the only place the plaintext can come from.
//!
//! Password-protected links never carry the key at all: a random salt
//! and the key wrapped by a PBKDF2-derived KEK go in `#w=…`, and the
//! landing page asks for the password before it can unwrap anything.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use anyhow::Result;
#[cfg(test)]
use anyhow::Context;
use base64::Engine;

/// PBKDF2 iterations — must match the landing page's WebCrypto deriveKey.
const PBKDF2_ROUNDS: u32 = 100_000;

/// Everything the share UI can ask for on an encrypted link.
#[derive(Clone, Debug, Default)]
pub struct ShareOptions {
    /// AES-256-GCM before upload; the key lives in the URL fragment.
    pub e2ee: bool,
    /// Hard expiry in seconds (0 = worker default retention).
    pub ttl_s: u64,
    /// Delete server-side after the first successful read.
    pub burn_once: bool,
    /// Wrap the content key with a password-derived KEK; the fragment
    /// then carries salt + wrapped key, never the key itself.
    pub password: Option<String>,
}

impl ShareOptions {
    /// Options from `config.toml` + the `QS_SHARE_PASSWORD` env var — a
    /// password is never stored on disk, it must be provided per run.
    pub fn from_config(cfg: &crate::config::Config) -> Self {
        Self {
            e2ee: cfg.share_e2ee,
            ttl_s: cfg.share_ttl_s,
            burn_once: cfg.share_burn,
            password: std::env::var("QS_SHARE_PASSWORD").ok().filter(|p| !p.is_empty()),
        }
    }
}

/// Encrypt `plaintext`; returns `(body, fragment)` where `body` is
/// `nonce ‖ ciphertext` for upload and `fragment` is appended to the
/// share URL (never sent to the server).
pub fn encrypt(plaintext: &[u8], password: Option<&str>) -> Result<(Vec<u8>, String)> {
    let key = random::<32>()?;
    let nonce = random::<12>()?;
    let ct = Aes256Gcm::new_from_slice(&key)
        .map_err(|_| anyhow::anyhow!("bad key length"))?
        .encrypt(Nonce::from_slice(&nonce), plaintext)
        .map_err(|_| anyhow::anyhow!("aes-gcm encrypt failed"))?;
    let mut body = Vec::with_capacity(12 + ct.len());
    body.extend_from_slice(&nonce);
    body.extend_from_slice(&ct);

    let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let fragment = match password {
        None => format!("k={}", b64.encode(key)),
        Some(pw) => {
            // salt ‖ wnonce ‖ wrapped(key) — a viewer must know the
            // password to derive the KEK before the real key exists.
            let salt = random::<16>()?;
            let wnonce = random::<12>()?;
            let mut kek = [0u8; 32];
            pbkdf2::pbkdf2_hmac::<sha2::Sha256>(pw.as_bytes(), &salt, PBKDF2_ROUNDS, &mut kek);
            let wrapped = Aes256Gcm::new_from_slice(&kek)
                .map_err(|_| anyhow::anyhow!("bad kek length"))?
                .encrypt(Nonce::from_slice(&wnonce), key.as_slice())
                .map_err(|_| anyhow::anyhow!("key wrap failed"))?;
            let mut w = Vec::with_capacity(16 + 12 + wrapped.len());
            w.extend_from_slice(&salt);
            w.extend_from_slice(&wnonce);
            w.extend_from_slice(&wrapped);
            format!("w={}", b64.encode(w))
        }
    };
    Ok((body, fragment))
}

/// Decrypt `nonce ‖ ciphertext` — the app's view of a link is the URL,
/// so today only tests decrypt; kept for verification.
#[cfg(test)]
fn decrypt(body: &[u8], key: &[u8; 32]) -> Result<Vec<u8>> {
    let (nonce, ct) = body.split_at_checked(12).context("ciphertext too short")?;
    Aes256Gcm::new_from_slice(key)
        .map_err(|_| anyhow::anyhow!("bad key length"))?
        .decrypt(Nonce::from_slice(nonce), ct)
        .map_err(|_| anyhow::anyhow!("aes-gcm decrypt failed"))
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("os entropy: {e}"))?;
    Ok(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ciphertext_roundtrips_and_leaks_nothing() {
        let (body, frag) = encrypt(b"hello pixel world", None).unwrap();
        assert!(frag.starts_with("k="));
        // fragment key decrypts the uploaded body
        let key_b64 = &frag[2..];
        let key: [u8; 32] = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(key_b64)
            .unwrap()
            .try_into()
            .unwrap();
        assert_eq!(decrypt(&body, &key).unwrap(), b"hello pixel world");
        // and the body is not the plaintext
        assert!(!body.windows(5).any(|w| w == b"hello"));
    }

    #[test]
    fn password_links_carry_no_plaintext_key() {
        let (body, frag) = encrypt(b"secret", Some("hunter2")).unwrap();
        assert!(frag.starts_with("w="));
        let w = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(&frag[2..])
            .unwrap();
        assert_eq!(w.len(), 16 + 12 + 32 + 16, "salt+wnonce+key+gcm tag");

        // unwrap with the right password, then decrypt the body
        let (salt, rest) = w.split_at(16);
        let (wnonce, wrapped) = rest.split_at(12);
        let mut kek = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<sha2::Sha256>(b"hunter2", salt, PBKDF2_ROUNDS, &mut kek);
        let key_vec = Aes256Gcm::new_from_slice(&kek)
            .unwrap()
            .decrypt(Nonce::from_slice(wnonce), wrapped)
            .unwrap();
        let key: [u8; 32] = key_vec.try_into().unwrap();
        assert_eq!(decrypt(&body, &key).unwrap(), b"secret");

        // wrong password never unwraps
        let mut bad = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<sha2::Sha256>(b"wrong", salt, PBKDF2_ROUNDS, &mut bad);
        assert!(Aes256Gcm::new_from_slice(&bad)
            .unwrap()
            .decrypt(Nonce::from_slice(wnonce), wrapped)
            .is_err());
    }
}
