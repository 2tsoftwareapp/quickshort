//! Gumroad license API: `POST https://api.gumroad.com/v2/licenses/verify`.
//!
//! Gumroad answers `success: true` for any key it issued, including keys
//! whose sale was later refunded or disputed, so those flags are checked
//! here. A wrong key comes back as HTTP 404 with `success: false`.

use anyhow::{Context, Result};
use serde_json::Value;

const VERIFY_URL: &str = "https://api.gumroad.com/v2/licenses/verify";

/// What Gumroad said about a key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Valid {
        email: Option<String>,
        /// Activations so far, after this call's increment if any.
        uses: u64,
    },
    Refused { reason: String },
}

/// Ask Gumroad about `key`. `count_use` adds one to the key's `uses`
/// counter; pass `true` only when the user activates a machine.
pub fn verify(product_id: &str, key: &str, count_use: bool) -> Result<Verdict> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(std::time::Duration::from_secs(15)))
        .build()
        .into();
    let mut resp = agent
        .post(VERIFY_URL)
        .header("User-Agent", "quickshort")
        .send_form([
            ("product_id", product_id),
            ("license_key", key),
            (
                "increment_uses_count",
                if count_use { "true" } else { "false" },
            ),
        ])
        .context("could not reach Gumroad")?;
    let status = resp.status().as_u16();
    if status >= 500 {
        anyhow::bail!("Gumroad answered HTTP {status}");
    }
    let body: Value = resp
        .body_mut()
        .read_json()
        .context("Gumroad reply is not JSON")?;
    Ok(parse(&body, super::MAX_ACTIVATIONS, count_use))
}

/// Turn a verify reply into a [`Verdict`]. Split out so it can be tested
/// without the network.
///
/// `enforce_limit` applies the machine cap — only when this call counted
/// a new activation. A `uses` counter that later grows past the cap on
/// *other* machines must not lapse the ones already activated (the
/// weekly `refresh` re-check counts nothing and never refuses on uses).
pub fn parse(body: &Value, max_activations: u64, enforce_limit: bool) -> Verdict {
    if body.get("success").and_then(Value::as_bool) != Some(true) {
        let reason = body
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("That license key was not found.")
            .to_string();
        return Verdict::Refused { reason };
    }
    let purchase = body.get("purchase").unwrap_or(&Value::Null);
    let flag = |name: &str| purchase.get(name).and_then(Value::as_bool) == Some(true);

    if flag("refunded") {
        return refused("This purchase was refunded.");
    }
    if flag("chargebacked") || flag("disputed") {
        return refused("This purchase is disputed.");
    }
    // set when the seller disables a key from the Gumroad dashboard
    if flag("license_disabled") {
        return refused("This license key was disabled.");
    }

    let uses = body.get("uses").and_then(Value::as_u64).unwrap_or(0);
    if enforce_limit && uses > max_activations {
        return refused(&format!(
            "This key is already active on {max_activations} computers. Deactivate one first."
        ));
    }
    Verdict::Valid {
        email: purchase
            .get("email")
            .and_then(Value::as_str)
            .map(str::to_string),
        uses,
    }
}

fn refused(reason: &str) -> Verdict {
    Verdict::Refused { reason: reason.into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn good_key() {
        let body = json!({
            "success": true, "uses": 1,
            "purchase": { "email": "buyer@example.com", "refunded": false,
                          "disputed": false, "chargebacked": false }
        });
        assert_eq!(
            parse(&body, 3, true),
            Verdict::Valid { email: Some("buyer@example.com".into()), uses: 1 }
        );
    }

    #[test]
    fn unknown_key() {
        let body = json!({ "success": false,
                           "message": "That license does not exist for the provided product." });
        assert!(matches!(parse(&body, 3, true), Verdict::Refused { .. }));
    }

    #[test]
    fn refunded_key_is_refused_even_with_success() {
        let body = json!({ "success": true, "uses": 1, "purchase": { "refunded": true } });
        assert_eq!(parse(&body, 3, true), Verdict::Refused { reason: "This purchase was refunded.".into() });
    }

    #[test]
    fn disputed_key_is_refused() {
        let body = json!({ "success": true, "uses": 1, "purchase": { "disputed": true } });
        assert!(matches!(parse(&body, 3, true), Verdict::Refused { .. }));
    }

    #[test]
    fn too_many_machines() {
        let body = json!({ "success": true, "uses": 4, "purchase": {} });
        assert!(matches!(parse(&body, 3, true), Verdict::Refused { .. }));
        let body = json!({ "success": true, "uses": 3, "purchase": {} });
        assert!(matches!(parse(&body, 3, true), Verdict::Valid { .. }));
    }

    #[test]
    fn a_recheck_never_refuses_on_uses() {
        // a 4th machine activating elsewhere pushed uses past the cap —
        // the weekly refresh on an already-activated machine stays Valid
        let body = json!({ "success": true, "uses": 4, "purchase": {} });
        assert!(matches!(parse(&body, 3, false), Verdict::Valid { .. }));
        // hard refusals still apply on a re-check
        let body = json!({ "success": true, "uses": 4, "purchase": { "refunded": true } });
        assert!(matches!(parse(&body, 3, false), Verdict::Refused { .. }));
    }
}
