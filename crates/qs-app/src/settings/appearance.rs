//! Appearance page of the preferences window.

use super::*;

pub(super) fn draw(p: &Painter, cv: &mut Canvas, v: &View, hits: &mut Vec<(LRect, Hit)>) {
    p.text(cv, CX, 52.0, 24.0, "Appearance", pal().fg);
    p.text(cv, CX, 76.0, 12.5, "How Quickshort looks and where it shows up.", pal().fg_dim);
    section_title(p, cv, 112.0, "Theme", "Mode and highlight color.");
    let c = card(CX, 146.0, 2);
    p.card_rows(cv, c, 2);
    row_label(
        p,
        cv,
        (c.0, c.1, c.2, ROW),
        Glyph::Drop,
        "Accent color",
        "Used for selections and highlights",
    );
    for (i, (name, rgb)) in ACCENTS.iter().enumerate() {
        let r = (
            c.0 + c.2 - 14.0 - (ACCENTS.len() - i) as f64 * 34.0,
            c.1 + 15.0,
            26.0,
            22.0,
        );
        p.swatch(
            cv,
            r,
            *rgb,
            v.cfg.accent == *name,
            v.hover == Some(Hit::Swatch(i)),
        );
        hits.push((r, Hit::Swatch(i)));
    }
    row_label(
        p,
        cv,
        (c.0, c.1 + ROW, c.2, ROW),
        Glyph::Display,
        "Mode",
        "Light or Dark appearance",
    );
    let tb = slot(c.1 + ROW, 160.0);
    let label = THEMES
        .iter()
        .find(|(k, _)| *k == v.cfg.theme)
        .map(|(_, l)| *l)
        .unwrap_or(THEMES[0].1);
    dropdown_btn(
        p,
        cv,
        tb,
        label,
        v.drop_open == Some(Drop::Theme),
        v.hover == Some(Hit::Drop(Drop::Theme)),
    );
    hits.push((tb, Hit::Drop(Drop::Theme)));
    section_title(p, cv, 280.0, "Popups", "Where floating cards appear.");
    let c = card(CX, 314.0, 1);
    p.card(cv, c);
    row_label(
        p,
        cv,
        c,
        Glyph::Drop,
        "Popup position",
        if cfg!(target_os = "linux") {
            "The REC pill only; Wayland ignores it"
        } else {
            "Toasts, capture cards and the REC pill"
        },
    );
    let pb = (c.0 + c.2 - 14.0 - 140.0, c.1 + 11.0, 140.0, 30.0);
    let label = POPUP_POS
        .iter()
        .find(|(k, _)| *k == v.cfg.popup_pos)
        .map(|(_, l)| *l)
        .unwrap_or(POPUP_POS[0].1);
    dropdown_btn(
        p,
        cv,
        pb,
        label,
        v.drop_open == Some(Drop::PopupPos),
        v.hover == Some(Hit::Drop(Drop::PopupPos)),
    );
    hits.push((pb, Hit::Drop(Drop::PopupPos)));

    section_title(p, cv, 398.0, "Menu", "What shows in the menu bar icon.");
    let c = card(CX, 432.0, 1);
    p.card(cv, c);
    row_label(
        p,
        cv,
        c,
        Glyph::Folder,
        "Recent items",
        "Captures listed in the tray menu",
    );
    let mb = (c.0 + c.2 - 14.0 - 130.0, c.1 + 11.0, 130.0, 30.0);
    dropdown_btn(
        p,
        cv,
        mb,
        &format!("{} items", v.cfg.recent_max),
        v.drop_open == Some(Drop::RecentN),
        v.hover == Some(Hit::Drop(Drop::RecentN)),
    );
    hits.push((mb, Hit::Drop(Drop::RecentN)));


    section_title(p, cv, 516.0, "Language", "Menus, settings and messages.");
    let c = card(CX, 550.0, 1);
    p.card(cv, c);
    row_label(
        p,
        cv,
        c,
        Glyph::Text,
        "Interface language",
        "Takes effect immediately",
    );
    let lb = (c.0 + c.2 - 14.0 - 170.0, c.1 + 11.0, 170.0, 30.0);
    let label = qs_core::i18n::CHOICES
        .iter()
        .find(|(k, _)| *k == v.cfg.language)
        .map(|(_, l)| *l)
        .unwrap_or("System default");
    dropdown_btn(
        p,
        cv,
        lb,
        label,
        v.drop_open == Some(Drop::Language),
        v.hover == Some(Hit::Drop(Drop::Language)),
    );
    hits.push((lb, Hit::Drop(Drop::Language)));
}
