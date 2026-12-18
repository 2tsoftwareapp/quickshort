//! Smart Snap's OS-level source (#84): the window under a point, asked
//! from the platform instead of guessed from pixels.
//!
//! - macOS: `SCShareableContent` lists on-screen windows front-to-back
//!   with frames in global points — the first window containing the
//!   point that isn't ours is the answer. No accessibility permission
//!   needed (screen-recording permission, which capture already has).
//! - Linux: Hyprland (`hyprctl clients -j`) and Sway (`swaymsg -t
//!   get_tree`) expose window rects in logical coords; the smallest
//!   rect containing the point is the deepest/topmost guess.
//! - Windows: nothing yet — the pixel fallback stays.

use qs_core::Rect;

/// Logical point (virtual screen coords) → the window containing it.
/// `None` when the platform can't answer — callers keep the
/// edge-detection fallback.
pub fn window_at(x: f64, y: f64) -> Option<Rect> {
    imp::window_at(x, y)
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;

    pub fn window_at(x: f64, y: f64) -> Option<Rect> {
        let content = screencapturekit::shareable_content::SCShareableContent::get().ok()?;
        let pid = std::process::id() as i32;
        content
            .windows()
            .into_iter()
            .filter(|w| {
                w.is_on_screen()
                    && w.owning_application()
                        .map(|a| a.process_id() != pid)
                        .unwrap_or(true)
            })
            // windows() is front-to-back: first hit is topmost.
            .find(|w| {
                let f = w.frame();
                x >= f.origin.x
                    && x < f.origin.x + f.size.width
                    && y >= f.origin.y
                    && y < f.origin.y + f.size.height
            })
            .and_then(|w| {
                let f = w.frame();
                let r = Rect::new(
                    f.origin.x as i32,
                    f.origin.y as i32,
                    f.size.width as u32,
                    f.size.height as u32,
                );
                (r.w >= 16 && r.h >= 16).then_some(r)
            })
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;
    use std::process::Command;

    pub fn window_at(x: f64, y: f64) -> Option<Rect> {
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        let mut cands = Vec::new();
        if desktop.contains("Hyprland") || std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
            cands = hyprland()?;
        } else if desktop.contains("sway") || std::env::var_os("SWAYSOCK").is_some() {
            cands = sway()?;
        } else {
            return None; // no known IPC source — pixel fallback
        }
        // Smallest rect containing the point ≈ the deepest window.
        cands
            .into_iter()
            .filter(|r| {
                x >= r.x as f64
                    && x < r.right() as f64
                    && y >= r.y as f64
                    && y < r.bottom() as f64
                    && r.w >= 16
                    && r.h >= 16
            })
            .min_by_key(|r| r.w as i64 * r.h as i64)
    }

    fn run(cmd: &str, args: &[&str]) -> Option<serde_json::Value> {
        let out = Command::new(cmd).args(args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        serde_json::from_slice(&out.stdout).ok()
    }

    /// `hyprctl clients -j` → [{at:[x,y], size:[w,h]}]; no z-order is
    /// exposed, so the caller picks the smallest containing rect.
    fn hyprland() -> Option<Vec<Rect>> {
        let v = run("hyprctl", &["clients", "-j"])?;
        let clients = v.as_array()?;
        Some(
            clients
                .iter()
                .filter_map(|c| {
                    let at = c.get("at")?.as_array()?;
                    let size = c.get("size")?.as_array()?;
                    Some(Rect::new(
                        at[0].as_i64()? as i32,
                        at[1].as_i64()? as i32,
                        size[0].as_i64()? as u32,
                        size[1].as_i64()? as u32,
                    ))
                })
                .collect(),
        )
    }

    /// `swaymsg -t get_tree` → nested node tree; leaf "con" nodes carry
    /// the window rect in global logical coords.
    fn sway() -> Option<Vec<Rect>> {
        let v = run("swaymsg", &["-t", "get_tree"])?;
        let mut out = Vec::new();
        walk(&v, &mut out);
        Some(out)
    }

    fn walk(node: &serde_json::Value, out: &mut Vec<Rect>) {
        let has_kids = node
            .get("nodes")
            .and_then(|n| n.as_array())
            .is_some_and(|n| !n.is_empty())
            || node
                .get("floating_nodes")
                .and_then(|n| n.as_array())
                .is_some_and(|n| !n.is_empty());
        // A real window node has an app id or x11 window id; workspace
        // and output containers don't.
        let is_window = node.get("app_id").is_some()
            || node
                .get("window_properties")
                .is_some_and(|p| !p.is_null());
        if is_window && !has_kids {
            if let Some(r) = node.get("rect") {
                if let (Some(x), Some(y), Some(w), Some(h)) = (
                    r.get("x").and_then(|v| v.as_i64()),
                    r.get("y").and_then(|v| v.as_i64()),
                    r.get("width").and_then(|v| v.as_i64()),
                    r.get("height").and_then(|v| v.as_i64()),
                ) {
                    out.push(Rect::new(x as i32, y as i32, w as u32, h as u32));
                }
            }
        }
        for key in ["nodes", "floating_nodes"] {
            if let Some(kids) = node.get(key).and_then(|n| n.as_array()) {
                for k in kids {
                    walk(k, out);
                }
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod imp {
    use super::*;

    pub fn window_at(_x: f64, _y: f64) -> Option<Rect> {
        None
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn hyprland_json_parses_window_rects() {
        // unit-test the shape: two clients, one containing (100,100)
        let json = serde_json::json!([
            {"at": [10, 10], "size": [400, 300]},
            {"at": [500, 10], "size": [400, 300]}
        ]);
        let rects: Vec<Rect> = json
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| {
                let at = c.get("at")?.as_array()?;
                let size = c.get("size")?.as_array()?;
                Some(Rect::new(
                    at[0].as_i64()? as i32,
                    at[1].as_i64()? as i32,
                    size[0].as_i64()? as i32,
                    size[1].as_i64()? as i32,
                ))
            })
            .collect();
        assert_eq!(rects.len(), 2);
        assert_eq!(rects[0], Rect::new(10, 10, 400, 300));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sway_tree_yields_only_window_leaves() {
        let json = serde_json::json!({
            "type": "root",
            "nodes": [{
                "type": "output",
                "rect": {"x":0,"y":0,"width":1920,"height":1080},
                "nodes": [{
                    "type": "workspace", "nodes": [{
                        "type": "con",
                        "app_id": "firefox",
                        "rect": {"x":100,"y":50,"width":800,"height":600},
                        "nodes": []
                    }]
                }]
            }]
        });
        let mut out = Vec::new();
        super::imp::walk(&json, &mut out);
        assert_eq!(out, vec![Rect::new(100, 50, 800, 600)]);
    }
}
