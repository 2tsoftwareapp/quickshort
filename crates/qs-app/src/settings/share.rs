//! Share page of the preferences window — picks the upload destination and
//! runs a live upload test. Custom storage (webhook, S3/R2) and secrets are
//! power-user territory and live behind the Advanced fold.

use super::*;

pub(super) fn draw(p: &Painter, cv: &mut Canvas, v: &View, hits: &mut Vec<(LRect, Hit)>) {
    p.text(cv, CX, 52.0, 24.0, "Share", pal().fg);
    p.text(
        cv,
        CX,
        76.0,
        12.5,
        "Send a capture as a link you can paste anywhere.",
        pal().fg_dim,
    );

    let custom = matches!(v.cfg.share_dest.kind.as_str(), "webhook" | "s3");
    section_title(
        p,
        cv,
        112.0,
        "Destination",
        if custom {
            "Captures go to your own storage."
        } else {
            "No setup needed — Share mints a Quickshort link."
        },
    );
    let c = card(CX, 146.0, 3);
    p.card(cv, c);

    row_label(
        p,
        cv,
        (c.0, c.1, c.2, ROW),
        Glyph::Bolt,
        "Upload to",
        "Right-click Share on the card to switch per capture",
    );
    let db = slot(c.1, 170.0);
    let kind_label = match v.cfg.share_dest.kind.as_str() {
        "webhook" => "Webhook",
        "s3" => "S3 / R2",
        _ => "Quickshort link",
    };
    dropdown_btn(
        p,
        cv,
        db,
        kind_label,
        v.drop_open == Some(Drop::DestKind),
        v.hover == Some(Hit::Drop(Drop::DestKind)),
    );
    hits.push((db, Hit::Drop(Drop::DestKind)));

    let detail = crate::dest::describe(&v.cfg.share_dest);
    let status = if detail.is_empty() {
        "Ready".to_string()
    } else {
        detail
    };
    row_label(
        p,
        cv,
        (c.0, c.1 + ROW, c.2, ROW),
        Glyph::Gear,
        "Status",
        &status,
    );

    let r3 = c.1 + 2.0 * ROW;
    row_label(
        p,
        cv,
        (c.0, r3, c.2, ROW),
        Glyph::Bolt,
        "Test sharing",
        v.dest_test
            .unwrap_or("Send a tiny image to check it works"),
    );
    let tb = (c.0 + c.2 - 14.0 - 110.0, r3 + 11.0, 110.0, 30.0);
    ghost(p, cv, tb, "Test…", v.hover == Some(Hit::DestTest), false);
    hits.push((tb, Hit::DestTest));

    // Advanced fold: custom endpoints and secrets
    let ab = (CX, c.1 + c.3 + 22.0, 130.0, 30.0);
    ghost(
        p,
        cv,
        ab,
        if v.share_adv { "Advanced ▾" } else { "Advanced ▸" },
        v.hover == Some(Hit::ShareAdvanced),
        false,
    );
    hits.push((ab, Hit::ShareAdvanced));
    if !v.share_adv {
        return;
    }
    let ac = card(CX, ab.1 + 44.0, 2);
    p.card(cv, ac);
    row_label(
        p,
        cv,
        (ac.0, ac.1, ac.2, ROW),
        Glyph::Gear,
        "Custom storage",
        "Webhook or S3 / R2 targets are set under [share_dest]",
    );
    let ob = (ac.0 + ac.2 - 14.0 - 150.0, ac.1 + 11.0, 150.0, 30.0);
    ghost(
        p,
        cv,
        ob,
        "Open config.toml",
        v.hover == Some(Hit::OpenConfig),
        false,
    );
    hits.push((ob, Hit::OpenConfig));
    p.line(cv, ac.0 + 14.0, ac.1 + ROW, ac.0 + ac.2 - 14.0);
    row_label(
        p,
        cv,
        (ac.0, ac.1 + ROW, ac.2, ROW),
        Glyph::Keys,
        "Secrets",
        "Write $alias in a header; store it with: quickshort dest set-secret <alias>",
    );
}
