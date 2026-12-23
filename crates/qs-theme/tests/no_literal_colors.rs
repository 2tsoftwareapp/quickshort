//! Guard: migrated surfaces must take colours from `qs_theme::pal()`.
//! Extend MIGRATED as more files move over. Test modules are exempt;
//! a non-colour literal opts out with an `// allow-hex: <reason>` comment.

use std::fs;
use std::path::Path;

const MIGRATED: &[&str] = &[
    "qs-app/src/settings/about.rs",
    "qs-app/src/settings/appearance.rs",
    "qs-app/src/settings/capture.rs",
    "qs-app/src/settings/common.rs",
    "qs-app/src/settings/general.rs",
    "qs-app/src/settings/input.rs",
    "qs-app/src/settings/mod.rs",
    "qs-app/src/settings/ocr.rs",
    "qs-app/src/settings/shortcuts.rs",
    "qs-app/src/settings/storage.rs",
    "qs-app/src/toast.rs",
    "qs-app/src/quick_access.rs",
    "qs-app/src/recstop.rs",
    "qs-app/src/pin.rs",
    "qs-app/src/ui.rs",
    "qs-overlay/src/toolbar.rs",
    "qs-overlay/src/sdf.rs",
    "qs-overlay/src/annotate.rs",
    "qs-overlay/src/lib.rs",
    "qs-overlay/src/input.rs",
    "qs-overlay/src/history.rs",
    "qs-overlay/src/paint.rs",
    "qs-editor/src/theme.rs",
    "qs-editor/src/app.rs",
    "qs-editor/src/canvas.rs",
    "qs-editor/src/filmstrip.rs",
    "qs-editor/src/icons.rs",
    "qs-editor/src/templates.rs",
    "qs-editor/src/toolbar/mod.rs",
    "qs-editor/src/toolbar/properties.rs",
    "qs-editor/src/toolbar/tools.rs",
    "qs-editor/src/toolbar/top.rs",
    "qs-editor/src/image_panel.rs",
    "qs-editor/src/library.rs",
    "qs-editor/src/ocr_hint.rs",
    "qs-editor/src/styles.rs",
];

/// A line may keep a literal when it says why: `// allow-hex: <reason>`
/// (bit masks, document data — never a UI colour).
const ALLOW: &str = "allow-hex:";

fn has_hex(line: &str) -> bool {
    let b = line.as_bytes();
    (0..b.len().saturating_sub(7)).any(|i| {
        b[i] == b'0'
            && b[i + 1] == b'x'
            && b[i + 2..i + 8].iter().all(|c| c.is_ascii_hexdigit())
            && !b.get(i + 8).is_some_and(|c| c.is_ascii_alphanumeric())
    })
}

/// `from_line` is the file text starting at `line`, so a call whose first
/// argument sits on the next line (rustfmt splits long calls) is still seen.
fn has_rgb_call(line: &str, from_line: &str) -> bool {
    const PAT: &str = "Color32::from_rgb(";
    line.match_indices(PAT).any(|(idx, _)| {
        from_line[idx + PAT.len()..]
            .trim_start()
            .as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_digit())
    })
}

#[test]
fn no_hex_colour_literals_in_migrated_files() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut bad = vec![];
    for f in MIGRATED {
        let src = fs::read_to_string(crates.join(f))
            .unwrap_or_else(|e| panic!("MIGRATED entry {f} unreadable: {e}"));
        let body = src.split("#[cfg(test)]").next().unwrap();
        let mut off = 0;
        for (n, raw) in body.split_inclusive('\n').enumerate() {
            let from_line = &body[off..];
            off += raw.len();
            let l = raw.trim_end_matches(['\n', '\r']);
            if (has_hex(l) || has_rgb_call(l, from_line))
                && !l.contains(ALLOW)
                && !l.trim_start().starts_with("//")
            {
                bad.push(format!("{f}:{}: {}", n + 1, l.trim()));
            }
        }
    }
    assert!(bad.is_empty(), "use qs_theme::pal() instead:\n{}", bad.join("\n"));
}

#[test]
fn rgb_call_split_across_lines_is_caught() {
    let src = "let c = Color32::from_rgb(\n    12, 34, 56,\n);\n";
    let line = src.lines().next().unwrap();
    assert!(has_rgb_call(line, src));
    let computed = "Color32::from_rgb(\n    (rgb >> 16) as u8, 0, 0)";
    assert!(!has_rgb_call(computed.lines().next().unwrap(), computed));
}
