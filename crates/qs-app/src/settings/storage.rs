//! Storage page of the preferences window.

use super::*;

pub(super) fn draw(p: &Painter, cv: &mut Canvas, v: &View, hits: &mut Vec<(LRect, Hit)>) {
    p.text(cv, CX, 52.0, 24.0, "Storage", pal().fg);
    p.text(cv, CX, 76.0, 12.5, "Manage captured files.", pal().fg_dim);
    section_title(p, cv, 112.0, "Location", "Where screenshots live.");
    let c = card(CX, 146.0, 3);
    p.card(cv, c);
    row_label(
        p,
        cv,
        (c.0, c.1, c.2, ROW),
        Glyph::Folder,
        &short_path(&v.cfg.save_dir().display().to_string()),
        &format!("{} captures · {}", v.stats.0, human_bytes(v.stats.1)),
    );
    let bb = slot(c.1, 110.0);
    p.ghost_button(cv, bb, "Open in Finder", v.hover == Some(Hit::OpenDir));
    hits.push((bb, Hit::OpenDir));

    // second row: volume headroom — a segmented disk chart made a few
    // MB of captures indistinguishable from rounding noise
    p.line(cv, c.0 + 14.0, c.1 + ROW, c.0 + c.2 - 14.0);
    let r = (c.0, c.1 + ROW, c.2, ROW);
    row_label(
        p,
        cv,
        r,
        Glyph::Folder,
        "Free space",
        "On the disk holding your captures",
    );
    if let Some((total, free)) = v.disk {
        let txt = format!("{} free of {}", human_bytes(free), human_bytes(total));
        p.text(
            cv,
            r.0 + r.2 - 14.0 - p.text_w(&txt, 10.5),
            r.1 + 32.0,
            10.5,
            &txt,
            pal().fg_dim,
        );
    }

    // third row: "Search inside captures" — the OCR text index the
    // Library search field also queries (#80); Clear wipes it so a
    // stale/large index can be rebuilt.
    p.line(cv, c.0 + 14.0, c.1 + 2.0 * ROW, c.0 + c.2 - 14.0);
    let r = (c.0, c.1 + 2.0 * ROW, c.2, ROW);
    row_label(
        p,
        cv,
        r,
        Glyph::Text,
        "Search inside captures",
        &format!("{} files indexed", v.index_count),
    );
    // switch sits right of the Clear button; both live in the same row
    let sw_r = (r.0 + r.2 - 14.0 - 44.0, r.1 + 13.0, 44.0, 26.0);
    p.switch(cv, sw_r, v.sw_t[Sw::IndexText.idx()]);
    hits.push((r, Hit::Sw(Sw::IndexText)));
    let cb = (sw_r.0 - 14.0 - 70.0, r.1 + (ROW - 30.0) / 2.0, 70.0, 30.0);
    ghost(
        p,
        cv,
        cb,
        "Clear",
        v.hover == Some(Hit::ClearIndex),
        v.confirm == Some(Hit::ClearIndex),
    );
    hits.push((cb, Hit::ClearIndex));
    if let Some(m) = v.index_msg {
        p.text(cv, CX + 8.0, c.1 + c.3 + 14.0, 11.5, m, pal().fg_dim);
    }

    section_title(
        p,
        cv,
        332.0,
        "Retention",
        "Automatically delete old captures.",
    );
    let c = card(CX, 366.0, 3);
    p.card(cv, c);
    let r = (c.0, c.1, c.2, ROW);
    row_label(
        p,
        cv,
        r,
        Glyph::Gear,
        "Keep captures",
        if v.cfg.keep_days == 0 {
            "Files stay until you remove them"
        } else {
            "Older files are removed automatically"
        },
    );
    let kb = (r.0 + r.2 - 14.0 - 150.0, r.1 + 11.0, 150.0, 30.0);
    let label = match v.cfg.keep_days {
        7 => "7 days",
        30 => "30 days",
        _ => "Forever",
    };
    dropdown_btn(
        p,
        cv,
        kb,
        label,
        v.drop_open == Some(Drop::KeepDays),
        v.hover == Some(Hit::Drop(Drop::KeepDays)),
    );
    hits.push((kb, Hit::Drop(Drop::KeepDays)));
    p.line(cv, c.0 + 14.0, c.1 + ROW, c.0 + c.2 - 14.0);
    let r = (c.0, c.1 + ROW, c.2, ROW);
    row_label(
        p,
        cv,
        r,
        Glyph::Folder,
        "Clean up now",
        if v.cfg.keep_days == 0 {
            "Choose a retention period first"
        } else {
            "Apply the retention policy immediately"
        },
    );
    let rb = slot(r.1, 110.0);
    if v.cfg.keep_days == 0 {
        // no policy, no action — a live button that deletes nothing is
        // worse than a visibly disabled one
        p.ghost_disabled(cv, rb, "Clean now");
    } else {
        ghost(
            p,
            cv,
            rb,
            "Clean now",
            v.hover == Some(Hit::Clean),
            v.confirm == Some(Hit::Clean),
        );
        hits.push((rb, Hit::Clean));
    }
    if let Some(m) = v.clean_msg {
        p.text(cv, CX + 8.0, c.1 + c.3 + 26.0, 11.5, m, pal().fg_dim);
    }

    // third row of the retention card: regenerable caches + temp — with the
    // media and index rows above, the page now accounts for every byte
    // quickshort keeps on disk (#165).
    p.line(cv, c.0 + 14.0, c.1 + 2.0 * ROW, c.0 + c.2 - 14.0);
    let r = (c.0, c.1 + 2.0 * ROW, c.2, ROW);
    row_label(
        p,
        cv,
        r,
        Glyph::Folder,
        "Cache & temp",
        "Thumbnails rebuild on demand; recovery copies expire",
    );
    let size = format!(
        "{} cache · {} recovery",
        human_bytes(v.caches.thumbs),
        human_bytes(v.caches.recovery)
    );
    p.text(
        cv,
        r.0 + r.2 - 14.0 - 110.0 - p.text_w(&size, 10.5),
        r.1 + 32.0,
        10.5,
        &size,
        pal().fg_dim,
    );
    let cb = (r.0 + r.2 - 14.0 - 100.0, r.1 + (ROW - 30.0) / 2.0, 100.0, 30.0);
    ghost(
        p,
        cv,
        cb,
        "Clean Cache",
        v.hover == Some(Hit::CleanCache),
        v.confirm == Some(Hit::CleanCache),
    );
    hits.push((cb, Hit::CleanCache));

    // recent captures — moved from the Capture page, which made room for
    // the Recording section; they are files on disk, so they live here
    p.text(cv, CX, 538.0, 14.0, "Recent captures", pal().fg);
    let va = (CX + CW - 84.0, 526.0, 84.0, 24.0);
    p.text(
        cv,
        va.0 + (va.2 - p.text_w("Open folder ›", 11.5)) / 2.0,
        539.0,
        11.5,
        "Open folder ›",
        if v.hover == Some(Hit::ViewAll) {
            pal().fg
        } else {
            p.accent_deep
        },
    );
    hits.push((va, Hit::ViewAll));
    if v.recents.is_empty() {
        p.text(
            cv,
            CX,
            584.0,
            12.0,
            "No captures yet — your latest shots will show up here.",
            pal().fg_dim,
        );
    }
    for (i, path) in v.recents.iter().enumerate() {
        let x = CX + i as f64 * (THUMB_W + 14.0);
        let tr = (x, 560.0, THUMB_W, THUMB_H);
        if v.hover == Some(Hit::Recent(i)) {
            p.fill(
                cv,
                (tr.0 - 3.0, tr.1 - 3.0, tr.2 + 6.0, tr.3 + 6.0),
                8.0,
                pal().surface_hover,
                1.0,
            );
        }
        p.thumb(cv, tr, v.thumbs.get(i).and_then(|t| t.as_ref()));
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let display_name = name.strip_prefix("quickshort-").unwrap_or(&name);
        p.text(
            cv,
            x,
            tr.1 + tr.3 + 14.0,
            10.5,
            &truncate_head(display_name, 18),
            pal().fg_dim,
        );
        p.text(
            cv,
            x,
            tr.1 + tr.3 + 28.0,
            10.0,
            &age_label(path),
            pal().fg_faint,
        );
        hits.push((
            (tr.0 - 3.0, tr.1 - 3.0, tr.2 + 6.0, tr.3 + 34.0),
            Hit::Recent(i),
        ));
    }
}

fn human_bytes(b: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB"];
    let (mut v, mut u) = (b as f64, 0);
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{b} B")
    } else {
        format!("{v:.1} {}", UNITS[u])
    }
}
