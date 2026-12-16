# Quickshort Pro

Quickshort stays free and MIT licensed. Quickshort Pro is a one-time
purchase on Gumroad that unlocks extra features in the same app.

## How a purchase unlocks Pro

1. The Gumroad product "Quickshort Pro" has a license key block in its
   content, so every sale gets a unique key, emailed to the buyer.
2. The user pastes the key in Settings → License.
3. `qs_license::activate` calls Gumroad's
   `POST https://api.gumroad.com/v2/licenses/verify` with the product ID and
   `increment_uses_count=true`, then saves the answer to
   `<config>/quickshort/license.json`.
4. On later starts `qs_license::refresh` re-checks the key once a week
   without counting a new activation. If Gumroad cannot be reached, Pro keeps
   working for 30 days from the last good answer.

A key is refused when Gumroad does not know it, when the sale was refunded,
disputed or charged back, when the key was disabled from the dashboard, or
when it is active on more than `MAX_ACTIVATIONS` (3) computers. Gumroad
reports `success: true` for refunded keys, so those flags are checked in
`qs_license::gumroad::parse`.

## Where the Pro code lives

`crates/qs-pro` in this repository is a public stub: it defines the API
(`recording_studio::start`, `evidence_pro::export`, `require`) and answers
`ProError::NotIncluded` everywhere. The open-source build always uses it.

The real implementation is meant to live in a separate private repository
with the same crate name and API. Release builds of Pro swap it in, for
example with a `[patch]` section in a CI-only Cargo config:

```toml
# .cargo/config.toml written by the Pro release job only
[patch."https://github.com/2tsoftwareapp/quickshort"]
qs-pro = { git = "ssh://git@github.com/2tsoftwareapp/quickshort-pro.git" }
```

or by replacing `crates/qs-pro` with a checkout of the private repository
before `cargo build`. Nothing private is committed here.

## Not done yet

- Settings → License page (text box, Activate, Deactivate, status line).
- Calling `qs_license::refresh` on startup from a worker thread.
- Gating the Pro entry points in the UI on `Status::unlocks`.
- The private `qs-pro` implementation and the Pro release job.
