//! Share page of the preferences window — picks the upload destination,
//! shows the effective `[share_dest]` config (secrets stay as `$alias`
//! names) and runs a live upload test.

use super::*;

pub(super) fn draw(p: &Painter, cv: &mut Canvas, v: &View, hits: &mut Vec<(LRect, Hit)>) {
    p.text(cv, CX, 52.0, 24.0, "Share", pal().fg);
    p.text(
        cv,
        CX,
        76.0,
        12.5,
        "Where Share uploads captures — your own storage or the Quickshort link.",
        pal().fg_dim,
    );

    section_title(
        p,
        cv,
        112.0,
        "Destination",
        "Custom targets read [share_dest] in config.toml.",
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

    let r2 = c.1 + ROW;
    let detail = crate::dest::describe(&v.cfg.share_dest);
    let detail = if detail.is_empty() {
        "No custom destination — Share mints a Quickshort link.".to_string()
    } else {
        detail
    };
    row_label(
        p,
        cv,
        (c.0, r2, c.2, ROW),
        Glyph::Gear,
        "Current destination",
        &detail,
    );
    let ob = (c.0 + c.2 - 14.0 - 150.0, r2 + 11.0, 150.0, 30.0);
    ghost(
        p,
        cv,
        ob,
        "Open config.toml",
        v.hover == Some(Hit::OpenConfig),
        false,
    );
    hits.push((ob, Hit::OpenConfig));

    let r3 = c.1 + 2.0 * ROW;
    row_label(
        p,
        cv,
        (c.0, r3, c.2, ROW),
        Glyph::Bolt,
        "Test destination",
        v.dest_test
            .unwrap_or("Send a 1×1 PNG to check auth and reachability"),
    );
    let tb = (c.0 + c.2 - 14.0 - 110.0, r3 + 11.0, 110.0, 30.0);
    ghost(p, cv, tb, "Test…", v.hover == Some(Hit::DestTest), false);
    hits.push((tb, Hit::DestTest));

    section_title(
        p,
        cv,
        328.0,
        "Secrets",
        "Credentials never sit in config.toml.",
    );
    let c = card(CX, 362.0, 1);
    p.card(cv, c);
    p.text(
        cv,
        CX + 14.0,
        c.1 + 24.0,
        12.5,
        "Header values written as $alias resolve from the OS keychain.",
        pal().fg,
    );
    p.text(
        cv,
        CX + 14.0,
        c.1 + 44.0,
        12.0,
        "Store one with: quickshort dest set-secret <alias>   (reads the secret from stdin)",
        pal().fg_dim,
    );
}
