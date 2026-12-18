//! Capture page of the preferences window.

use super::*;

pub(super) fn draw(p: &Painter, cv: &mut Canvas, v: &View, hits: &mut Vec<(LRect, Hit)>) {
    p.text(cv, CX, 52.0, 24.0, "Capture", pal().fg);
    p.text(
        cv,
        CX,
        76.0,
        12.5,
        "Configure how you capture and save screenshots.",
        pal().fg_dim,
    );
    section_title(
        p,
        cv,
        108.0,
        "Capture method",
        "Choose hotkey and capture behavior.",
    );
    let c = card(CX, 142.0, 2);
    p.card_rows(cv, c, 2);
    // row 1: region hotkey
    let r = (c.0, c.1, c.2, ROW);
    row_label(
        p,
        cv,
        r,
        Glyph::Crop,
        "Capture hotkey",
        "Select a region on screen",
    );
    let rb = slot(r.1, 76.0);
    if v.recording == Some(Rec::Global) {
        let a = 0.55 + 0.45 * v.pulse.sin().abs();
        p.stroke(
            cv,
            (c.0 + 8.0, r.1 + 11.0, c.2 - 16.0, 30.0),
            7.0,
            v.cfg.accent_rgb(),
            a,
            1.0,
        );
        let (msg, col) = if let Some(d) = v.rec_denied {
            (d, pal().fg_dim)
        } else if v.want_mod {
            ("Needs a modifier, e.g. ⌘ ⌥ ⌃", pal().fg_dim)
        } else {
            ("Press shortcut", p.accent_deep)
        };
        p.text(
            cv,
            rb.0 - p.text_w(msg, 11.5) - 12.0,
            r.1 + 29.0,
            11.5,
            msg,
            col,
        );
    } else {
        p.keycaps(
            cv,
            &v.cfg.hotkey,
            rb.0 - keycaps_w(p, &v.cfg.hotkey) - 10.0,
            r.1 + 12.0,
        );
    }
    p.ghost_button(cv, rb, "Change", v.hover == Some(Hit::Rec(Rec::Global)));
    hits.push((rb, Hit::Rec(Rec::Global)));

    // row 2: fullscreen hotkey — saves the whole screen, no selection
    let r = (c.0, c.1 + ROW, c.2, ROW);
    row_label(
        p,
        cv,
        r,
        Glyph::Display,
        "Fullscreen hotkey",
        "Save the whole screen, no selection",
    );
    let rb = slot(r.1, 76.0);
    if v.recording == Some(Rec::GlobalFull) {
        let a = 0.55 + 0.45 * v.pulse.sin().abs();
        p.stroke(
            cv,
            (c.0 + 8.0, r.1 + 11.0, c.2 - 16.0, 30.0),
            7.0,
            v.cfg.accent_rgb(),
            a,
            1.0,
        );
        let (msg, col) = if let Some(d) = v.rec_denied {
            (d, pal().fg_dim)
        } else if v.want_mod {
            ("Needs a modifier, e.g. ⌘ ⌥ ⌃", pal().fg_dim)
        } else {
            ("Press shortcut", p.accent_deep)
        };
        p.text(
            cv,
            rb.0 - p.text_w(msg, 11.5) - 12.0,
            r.1 + 29.0,
            11.5,
            msg,
            col,
        );
    } else {
        p.keycaps(
            cv,
            &v.cfg.hotkey_full,
            rb.0 - keycaps_w(p, &v.cfg.hotkey_full) - 10.0,
            r.1 + 12.0,
        );
    }
    p.ghost_button(cv, rb, "Change", v.hover == Some(Hit::Rec(Rec::GlobalFull)));
    hits.push((rb, Hit::Rec(Rec::GlobalFull)));

    section_title(
        p,
        cv,
        280.0,
        "Save location",
        "Choose where captured images are saved.",
    );
    let c = card(CX, 314.0, 1);
    p.card(cv, c);
    row_label(
        p,
        cv,
        c,
        Glyph::Folder,
        "Save folder",
        &tail(&short_path(&v.cfg.save_dir().display().to_string()), 38),
    );
    let bb = slot(c.1, 84.0);
    p.ghost_button(cv, bb, "Change…", v.hover == Some(Hit::Browse));
    hits.push((bb, Hit::Browse));

    section_title(
        p,
        cv,
        400.0,
        "Recording",
        "Frame rate, quality and size of screen recordings.",
    );
    let c = card(CX, 434.0, 3);
    p.card_rows(cv, c, 3);

    // row 1: frame rate
    let r = (c.0, c.1, c.2, ROW);
    row_label(
        p,
        cv,
        r,
        Glyph::Bolt,
        "Frame rate",
        "Higher is smoother motion, larger files",
    );
    let fb = slot(r.1, 130.0);
    let label = match v.cfg.record_fps {
        24 => "24 fps",
        30 => "30 fps",
        60 => "60 fps",
        _ => "15 fps",
    };
    dropdown_btn(
        p,
        cv,
        fb,
        label,
        v.drop_open == Some(Drop::RecFps),
        v.hover == Some(Hit::Drop(Drop::RecFps)),
    );
    hits.push((fb, Hit::Drop(Drop::RecFps)));

    // row 2: quality ladder
    let r = (c.0, c.1 + ROW, c.2, ROW);
    row_label(
        p,
        cv,
        r,
        Glyph::Drop,
        "Quality",
        "Higher quality means larger files",
    );
    let qb = slot(r.1, 130.0);
    let label = match v.cfg.record_quality.as_str() {
        "small" => "Small file",
        "high" => "High quality",
        _ => "Balanced",
    };
    dropdown_btn(
        p,
        cv,
        qb,
        label,
        v.drop_open == Some(Drop::RecQuality),
        v.hover == Some(Hit::Drop(Drop::RecQuality)),
    );
    hits.push((qb, Hit::Drop(Drop::RecQuality)));

    // row 3: output size cap
    let r = (c.0, c.1 + 2.0 * ROW, c.2, ROW);
    row_label(
        p,
        cv,
        r,
        Glyph::Display,
        "Max resolution",
        "Scale the video down, keeping its aspect",
    );
    let sb = slot(r.1, 130.0);
    let label = match v.cfg.record_size.as_str() {
        "1080p" => "1080p",
        "720p" => "720p",
        _ => "Native",
    };
    dropdown_btn(
        p,
        cv,
        sb,
        label,
        v.drop_open == Some(Drop::RecSize),
        v.hover == Some(Hit::Drop(Drop::RecSize)),
    );
    hits.push((sb, Hit::Drop(Drop::RecSize)));
}
