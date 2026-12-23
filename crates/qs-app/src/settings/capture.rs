//! Capture page of the preferences window.

use super::*;

pub(super) fn draw(p: &Painter, cv: &mut Canvas, v: &View, hits: &mut Vec<(LRect, Hit)>) {
    p.text(cv, CX, 52.0, 24.0, "Capture", pal().fg);
    p.text(
        cv,
        CX,
        76.0,
        12.5,
        "Where captures go, what happens next, and how recordings are made.",
        pal().fg_dim,
    );

    section_title(
        p,
        cv,
        108.0,
        "Save location",
        "Choose where captured images are saved.",
    );
    let c = card(CX, 142.0, 1);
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
        214.0,
        "After capture",
        "What happens once a capture is saved.",
    );
    let c = card(CX, 248.0, 3);
    p.card_rows(cv, c, 3);
    row_label(
        p,
        cv,
        (c.0, c.1, c.2, ROW),
        Glyph::Crop,
        "Then",
        #[cfg(target_os = "macos")]
        "Show a toast, open Quickshort Editor, or copy",
        #[cfg(target_os = "windows")]
        "Thumbnail, open Quickshort Editor, or copy",
        #[cfg(target_os = "linux")]
        "Notify with buttons, open Quickshort Editor, or copy",
    );
    let ab = slot(c.1, 160.0);
    let label = AFTER_CAPTURE
        .iter()
        .find(|(k, _)| *k == v.cfg.after_capture)
        .map(|(_, l)| *l)
        .unwrap_or(AFTER_CAPTURE[0].1);
    dropdown_btn(
        p,
        cv,
        ab,
        label,
        v.drop_open == Some(Drop::AfterCapture),
        v.hover == Some(Hit::Drop(Drop::AfterCapture)),
    );
    hits.push((ab, Hit::Drop(Drop::AfterCapture)));
    switch_row(
        p,
        cv,
        v,
        hits,
        (c.0, c.1 + ROW, c.2, ROW),
        (Glyph::Drop, "Copy captures after saving", "Saved screenshots also go to the clipboard"),
        Sw::CopySave,
    );
    switch_row(
        p,
        cv,
        v,
        hits,
        (c.0, c.1 + 2.0 * ROW, c.2, ROW),
        (Glyph::Drop, "Also save recordings as GIF", "A GIF next to each mp4, for chats and issues"),
        Sw::RecordGif,
    );

    section_title(
        p,
        cv,
        424.0,
        "Recording",
        "Frame rate, quality and size of screen recordings.",
    );
    let c = card(CX, 458.0, 3);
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
