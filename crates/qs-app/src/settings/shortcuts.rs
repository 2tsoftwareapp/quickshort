//! Shortcuts page of the preferences window.

use super::*;

/// Shortcuts page rows — label + recordable slot.
const KEY_ROWS: &[(&str, Rec)] = &[
    ("Save", Rec::Save),
    ("Done (copy + save)", Rec::Copy),
    ("Extract text (OCR)", Rec::Ocr),
    ("Share link", Rec::Share),
    ("Scrolling capture", Rec::Scroll),
    ("Screen recording", Rec::Record),
    ("Undo / Redo", Rec::Undo),
];

pub(super) fn draw(p: &Painter, cv: &mut Canvas, v: &View, hits: &mut Vec<(LRect, Hit)>) {
    p.text(cv, CX, 52.0, 24.0, "Shortcuts", pal().fg);
    p.text(
        cv,
        CX,
        76.0,
        12.5,
        "Global hotkeys and the keys you use while annotating.",
        pal().fg_dim,
    );
    section_title(
        p,
        cv,
        108.0,
        "Global",
        "Work from any app, even when Quickshort is in the background.",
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
        270.0,
        "In the overlay",
        "Held with ⌘ or ⌃ while annotating.",
    );
    let c = card(CX, 304.0, KEY_ROWS.len());
    p.card(cv, c);
    for (i, (label, rec)) in KEY_ROWS.iter().enumerate() {
        let r = (c.0, c.1 + i as f64 * ROW, c.2, ROW);
        if i > 0 {
            p.line(cv, c.0 + 14.0, r.1, c.0 + c.2 - 14.0);
        }
        row_label(p, cv, r, Glyph::Keys, label, "");
        let rb = slot(r.1, 76.0);
        if v.recording == Some(*rec) {
            let a = 0.55 + 0.45 * v.pulse.sin().abs();
            p.stroke(
                cv,
                (c.0 + 8.0, r.1 + 11.0, c.2 - 16.0, 30.0),
                7.0,
                v.cfg.accent_rgb(),
                a,
                1.0,
            );
            let (msg, col) = if v.want_mod {
                ("Hold ⌘ or ⌃ plus a key", pal().fg_dim)
            } else {
                ("Press ⌘ + key", p.accent_deep)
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
            let ks = format!("⌘+{}", key_str(v.cfg, *rec).to_uppercase());
            p.keycaps(cv, &ks, rb.0 - keycaps_w(p, &ks) - 10.0, r.1 + 12.0);
        }
        p.ghost_button(cv, rb, "Change", v.hover == Some(Hit::Rec(*rec)));
        hits.push((rb, Hit::Rec(*rec)));
    }
    p.text(
        cv,
        CX,
        c.1 + c.3 + 24.0,
        11.0,
        "The Undo key also redoes with ⇧. Fixed keys: Esc cancel, Enter commit.",
        pal().fg_faint,
    );
    let rb = (CX + CW - 130.0, c.1 + c.3 + 8.0, 130.0, 30.0);
    ghost(
        p,
        cv,
        rb,
        "Reset to defaults",
        v.hover == Some(Hit::ResetKeys),
        v.confirm == Some(Hit::ResetKeys),
    );
    hits.push((rb, Hit::ResetKeys));
}
