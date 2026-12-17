//! Gumroad license keys and the Pro feature gate.
//!
//! Quickshort itself is free and MIT licensed. Quickshort Pro is sold on
//! Gumroad with "generate a unique license key per sale" turned on. This
//! crate:
//!
//! - verifies a key against Gumroad's license API ([`gumroad`]),
//! - remembers the last good answer on disk so Pro keeps working offline
//!   for a grace period ([`store`]),
//! - answers "is this Pro feature unlocked?" for the rest of the app
//!   ([`Feature`], [`Status`]).
//!
//! A license key only proves that someone paid. It is not DRM: the free
//! build is open source, so anyone can patch the check out. The goal is to
//! make paying the easy path, not to stop a determined user.

pub mod gumroad;
pub mod store;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Gumroad product ID of "Quickshort Pro" (shown under the license key block
/// in the product's Content tab). Not a secret: Gumroad's verify endpoint
/// needs no auth token.
pub const PRODUCT_ID: &str = "GM9_9eAVKvWkvKYgeyd5Uw==";

/// How many machines one key may be activated on. Gumroad has no device
/// limit of its own, so this is enforced from the key's `uses` counter.
pub const MAX_ACTIVATIONS: u64 = 3;

/// How long Pro stays unlocked without reaching Gumroad.
pub const OFFLINE_GRACE: Duration = Duration::from_secs(30 * 24 * 60 * 60);

/// How often a cached license is re-checked when online.
pub const RECHECK_EVERY: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Features that need Quickshort Pro.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Feature {
    /// 30/60 fps recording with automatic zoom that follows clicks.
    RecordingStudio,
    /// DOCX/PDF reports from an evidence session.
    EvidencePro,
}

/// Where the license stands right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// No key saved.
    Free,
    /// Key verified recently.
    Pro { email: Option<String> },
    /// Key verified before, Gumroad not reachable since; still inside the
    /// offline grace period.
    ProOffline { email: Option<String> },
    /// Key was refused (refunded, disputed, wrong key, too many machines) or
    /// the grace period ran out.
    Lapsed { reason: String },
}

impl Status {
    pub fn is_pro(&self) -> bool {
        matches!(self, Status::Pro { .. } | Status::ProOffline { .. })
    }

    /// Every [`Feature`] is in the one Pro tier today.
    pub fn unlocks(&self, _feature: Feature) -> bool {
        self.is_pro()
    }
}

/// Work out the status from what is saved on disk, without the network.
pub fn status_from(saved: Option<&store::Saved>, now: SystemTime) -> Status {
    let Some(saved) = saved else {
        return Status::Free;
    };
    if let Some(reason) = &saved.refused {
        return Status::Lapsed { reason: reason.clone() };
    }
    let age = age_of(saved, now);
    if age <= RECHECK_EVERY {
        Status::Pro { email: saved.email.clone() }
    } else if age <= OFFLINE_GRACE {
        Status::ProOffline { email: saved.email.clone() }
    } else {
        Status::Lapsed {
            reason: "License could not be re-checked for 30 days. Connect to the internet to keep Pro."
                .into(),
        }
    }
}

/// Activate a key typed by the user: verify it (counting one activation)
/// and save the result. Blocks; call from a worker thread.
pub fn activate(key: &str) -> anyhow::Result<Status> {
    let key = key.trim();
    let mid = machine_id();
    // re-activating the same key on the same machine (reinstall, Activate
    // clicked twice) must not spend another of the limited uses — the
    // machine was already counted
    let count_use = !is_this_machine(store::load().as_ref(), key, &mid);
    let verdict = gumroad::verify(PRODUCT_ID, key, count_use)?;
    let mut saved = store::Saved::from_verdict(key, &verdict, now_secs());
    saved.machine_id = mid;
    store::save(&saved)?;
    Ok(status_from(Some(&saved), SystemTime::now()))
}

/// True when `saved` is the same key activated on this machine before.
fn is_this_machine(saved: Option<&store::Saved>, key: &str, machine_id: &str) -> bool {
    saved.is_some_and(|s| {
        s.key == key && !s.machine_id.is_empty() && s.machine_id == machine_id
    })
}

/// Hash of the OS machine UID — stable across config deletion and app
/// updates, and not the raw UID itself.
fn machine_id() -> String {
    let uid = machine_uid::get().unwrap_or_default();
    // FNV-1a — fixed definition on every toolchain, so the id survives an
    // app update built with a new rustc
    let mut h: u64 = 0xcbf29ce484222325;
    for b in uid.as_bytes() {
        h = (h ^ u64::from(*b)).wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// Re-check a saved key when it is due, without counting a new activation.
/// A network failure keeps the cached answer, so the grace period applies.
pub fn refresh() -> Status {
    let saved = store::load();
    let now = SystemTime::now();
    let Some(mut current) = saved else {
        return Status::Free;
    };
    if current.refused.is_none() && !is_due(&current, now) {
        return status_from(Some(&current), now);
    }
    match gumroad::verify(PRODUCT_ID, &current.key, false) {
        Ok(verdict) => {
            current = store::Saved::from_verdict(&current.key, &verdict, now_secs());
            if let Err(e) = store::save(&current) {
                log::warn!("license: could not save the re-check: {e:#}");
            }
        }
        Err(e) => log::info!("license: re-check failed, using the cached answer: {e:#}"),
    }
    status_from(Some(&current), now)
}

/// Remove the saved key from this machine.
pub fn deactivate() -> anyhow::Result<()> {
    store::clear()
}

/// How old the saved verification is. A `verified_at` in the future
/// (clock rolled back after activation) can't be trusted as "just
/// verified": treat it as stale enough to re-check but not to lapse.
fn age_of(saved: &store::Saved, now: SystemTime) -> Duration {
    now.duration_since(UNIX_EPOCH + Duration::from_secs(saved.verified_at))
        .unwrap_or(RECHECK_EVERY + Duration::from_secs(1))
}

fn is_due(saved: &store::Saved, now: SystemTime) -> bool {
    age_of(saved, now) > RECHECK_EVERY
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(days_ago: u64, refused: Option<&str>) -> store::Saved {
        store::Saved {
            key: "K".into(),
            email: Some("buyer@example.com".into()),
            verified_at: 1_000_000_000 - days_ago * 86_400,
            refused: refused.map(str::to_string),
            machine_id: "m1".into(),
        }
    }

    fn at() -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(1_000_000_000)
    }

    #[test]
    fn no_key_is_free() {
        assert_eq!(status_from(None, at()), Status::Free);
        assert!(!Status::Free.unlocks(Feature::RecordingStudio));
    }

    #[test]
    fn fresh_key_is_pro() {
        let s = status_from(Some(&saved(1, None)), at());
        assert!(matches!(s, Status::Pro { .. }));
        assert!(s.unlocks(Feature::EvidencePro));
    }

    #[test]
    fn stale_key_stays_pro_inside_grace() {
        let s = status_from(Some(&saved(20, None)), at());
        assert!(matches!(s, Status::ProOffline { .. }));
        assert!(s.is_pro());
    }

    #[test]
    fn grace_runs_out() {
        let s = status_from(Some(&saved(31, None)), at());
        assert!(matches!(s, Status::Lapsed { .. }));
    }

    #[test]
    fn refused_key_lapses_at_once() {
        let s = status_from(Some(&saved(0, Some("refunded"))), at());
        assert_eq!(s, Status::Lapsed { reason: "refunded".into() });
    }

    #[test]
    fn a_future_verified_at_is_not_fresh_but_due_for_recheck() {
        // clock rolled back after activation — must not sit forever on
        // "just verified", but must not lapse either
        let s = store::Saved {
            verified_at: 1_000_000_000 + 86_400,
            ..saved(0, None)
        };
        assert!(matches!(status_from(Some(&s), at()), Status::ProOffline { .. }));
        assert!(is_due(&s, at()));
    }

    #[test]
    fn reactivating_the_same_machine_does_not_count_again() {
        let mut s = saved(1, None);
        assert!(is_this_machine(Some(&s), "K", "m1"));
        // different machine id → counts as a new machine
        assert!(!is_this_machine(Some(&s), "K", "m2"));
        // different key → new activation
        assert!(!is_this_machine(Some(&s), "OTHER", "m1"));
        // an old file without a machine id counts again (last time)
        s.machine_id.clear();
        assert!(!is_this_machine(Some(&s), "K", "m1"));
    }
}
