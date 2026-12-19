//! Keystroke HUD (#158): a global key monitor feeding short-lived
//! "Ctrl+K"-style pills that `record::run` bakes into the video frames.
//! Baking (not an overlay window) means the HUD can't be captured by the
//! exclusion rules and needs no extra window permission.
//!
//! Default mode shows only shortcut combos (a key plus ⌘/⌃/⌥) so plain
//! typed text — passwords included — never reaches the frame. A
//! Ctrl+Alt+K press anywhere pauses/resumes the HUD mid-recording.
//!
//! Platform support: macOS via `NSEvent` global monitor (needs the same
//! Input Monitoring permission as other global taps — without it the HUD
//! simply stays empty and the recording proceeds). Linux/Windows stubs
//! return an inert HUD until a backend lands.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Pills live this long on screen, fading out over the last stretch.
const TTL: Duration = Duration::from_millis(2600);
const FADE: Duration = Duration::from_millis(800);
/// At most this many pills show at once — older ones drop.
const MAX_PILLS: usize = 4;

/// One keystroke shown on the HUD: the label text plus its arrival time.
#[derive(Clone)]
struct Pill {
    at: Instant,
    label: String,
}

pub struct KeyHud {
    events: Arc<Mutex<VecDeque<Pill>>>,
    paused: Arc<AtomicBool>,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    stop: Arc<AtomicBool>,
}

/// `show_all`: labels every keystroke; `false` keeps only combos with
/// ⌘/⌃/⌥ (the privacy-safe default).
pub fn start(show_all: bool) -> KeyHud {
    let hud = KeyHud {
        events: Arc::new(Mutex::new(VecDeque::new())),
        paused: Arc::new(AtomicBool::new(false)),
        stop: Arc::new(AtomicBool::new(false)),
    };
    start_platform(&hud, show_all);
    hud
}

impl KeyHud {
    /// The Ctrl+Alt+K privacy toggle flips this; `pause` never reports.
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    /// Visible pills right now: `(label, opacity 0..1)`. The caller draws
    /// them; an empty vec means nothing on screen.
    pub fn pills(&self) -> Vec<(String, f32)> {
        if self.is_paused() {
            return Vec::new();
        }
        let now = Instant::now();
        let mut ev = self.events.lock().unwrap();
        while ev.front().is_some_and(|p| now.duration_since(p.at) > TTL) {
            ev.pop_front();
        }
        ev.iter()
            .rev()
            .take(MAX_PILLS)
            .map(|p| {
                let age = now.duration_since(p.at);
                let fade = ((TTL - age).as_secs_f32() / FADE.as_secs_f32()).clamp(0.0, 1.0);
                (p.label.clone(), fade)
            })
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    }

    #[cfg(test)]
    fn push(&self, label: String) {
        let mut ev = self.events.lock().unwrap();
        if ev.len() > 32 {
            ev.pop_front();
        }
        ev.push_back(Pill {
            at: Instant::now(),
            label,
        });
    }
}

impl Drop for KeyHud {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Turn a key event into a HUD label like `"Cmd+Shift+K"`, or `None`
/// when it shouldn't show under `show_all` (plain typing / Shift+char).
#[cfg(target_os = "macos")]
fn combo_label(key_code: u16, cmd: bool, ctrl: bool, opt: bool, shift: bool, ch: &str, show_all: bool) -> Option<String> {
    let strong_mod = cmd || ctrl || opt;
    if !show_all && !strong_mod {
        return None;
    }
    let mut label = String::new();
    if ctrl {
        label.push_str("Ctrl+");
    }
    if opt {
        label.push_str("Alt+");
    }
    if shift {
        label.push_str("Shift+");
    }
    if cmd {
        label.push_str("Cmd+");
    }
    let key = key_name(key_code, ch);
    label.push_str(&key);
    Some(label)
}

/// Human-readable key name: specials first, then the event's character.
#[cfg(target_os = "macos")]
fn key_name(key_code: u16, ch: &str) -> String {
    let name = match key_code {
        36 => "Return",
        48 => "Tab",
        49 => "Space",
        51 => "Delete",
        53 => "Esc",
        76 => "Enter",
        117 => "Fwd Del",
        123 => "Left",
        124 => "Right",
        125 => "Down",
        126 => "Up",
        115 => "Home",
        119 => "End",
        116 => "PgUp",
        121 => "PgDn",
        _ => "",
    };
    if !name.is_empty() {
        return name.to_string();
    }
    let c = ch.trim();
    if c.is_empty() {
        format!("Key{key_code}")
    } else {
        c.to_uppercase()
    }
}

#[cfg(target_os = "macos")]
fn start_platform(hud: &KeyHud, show_all: bool) {
    use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSEventType};
    let sink = hud.events.clone();
    let paused = hud.paused.clone();
    let stop = hud.stop.clone();
    std::thread::Builder::new()
        .name("keyhud".into())
        .spawn(move || {
            let blk = block2::RcBlock::new(move |ev: std::ptr::NonNull<NSEvent>| {
                let ev = unsafe { ev.as_ref() };
                if ev.r#type() != NSEventType::KeyDown || ev.isARepeat() {
                    return;
                }
                let f = ev.modifierFlags();
                let (cmd, ctrl, opt, shift) = (
                    f.contains(NSEventModifierFlags::Command),
                    f.contains(NSEventModifierFlags::Control),
                    f.contains(NSEventModifierFlags::Option),
                    f.contains(NSEventModifierFlags::Shift),
                );
                // Ctrl+Alt+K = privacy pause toggle, never shown itself
                if ev.keyCode() == 40 && ctrl && opt && !cmd {
                    paused.store(!paused.load(Ordering::Relaxed), Ordering::Relaxed);
                    return;
                }
                let ch = ev
                    .charactersIgnoringModifiers()
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                if let Some(label) = combo_label(ev.keyCode(), cmd, ctrl, opt, shift, &ch, show_all) {
                    let mut q = sink.lock().unwrap();
                    if q.len() > 32 {
                        q.pop_front();
                    }
                    q.push_back(Pill {
                        at: Instant::now(),
                        label,
                    });
                }
            });
            // The monitor delivers on this thread's run loop — pump it.
            let rl = objc2_foundation::NSRunLoop::currentRunLoop();
            let _monitor = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(
                NSEventMask::KeyDown | NSEventMask::FlagsChanged,
                &blk,
            );
            while !stop.load(Ordering::Relaxed) {
                let deadline = objc2_foundation::NSDate::dateWithTimeIntervalSinceNow(0.05);
                rl.runUntilDate(&deadline);
            }
        })
        .map_err(|e| log::warn!("keyhud thread: {e}"))
        .ok();
}

#[cfg(not(target_os = "macos"))]
fn start_platform(_hud: &KeyHud, _show_all: bool) {
    log::info!("keyhud: no global key monitor on this platform yet — HUD stays empty");
}

// pill drawing ---------------------------------------------------------------

use image::RgbaImage;
use std::sync::OnceLock;

fn font() -> Option<&'static fontdue::Font> {
    static F: OnceLock<Option<fontdue::Font>> = OnceLock::new();
    F.get_or_init(|| crate::settings::system_font().ok()).as_ref()
}

/// Bake the current pills bottom-center into a video frame. Pills read
/// left→right oldest→newest, alpha-faded per their age.
pub fn draw(img: &mut RgbaImage, hud: &KeyHud) {
    let pills = hud.pills();
    if pills.is_empty() {
        return;
    }
    let Some(font) = font() else { return };
    let (iw, ih) = (img.width() as i32, img.height() as i32);
    let px = (ih / 48).clamp(20, 56) as f32;
    let (pad_x, gap) = (px * 0.8, px * 0.35);
    let pill_h = px * 1.75;

    // measure all pills for the centered row
    let mut layout = Vec::with_capacity(pills.len());
    let mut total_w = 0.0f32;
    for (label, a) in &pills {
        let tw: f32 = label
            .chars()
            .map(|c| font.metrics(c, px).advance_width)
            .sum();
        let w = tw + pad_x * 2.0;
        layout.push((label, *a, w));
        total_w += w + gap;
    }
    total_w -= gap;
    let mut x = (iw as f32 - total_w) / 2.0;
    let y = ih as f32 - pill_h - ih as f32 * 0.045;
    for (label, alpha, w) in layout {
        fill_rrect(img, x, y, w, pill_h, pill_h / 2.0, 0x14141c, 0.82 * alpha);
        // baseline: center the cap-height inside the pill
        let mut pen = x + pad_x;
        let base = y + pill_h / 2.0 + px * 0.36;
        for c in label.chars() {
            let (m, bmp) = font.rasterize(c, px);
            for gy in 0..m.height {
                for gx in 0..m.width {
                    let cov = bmp[gy * m.width + gx] as f32 / 255.0;
                    let a = cov * alpha;
                    if a <= 0.0 {
                        continue;
                    }
                    blend(
                        img,
                        (pen + m.xmin as f32 + gx as f32) as i32,
                        (base - m.ymin as f32 - m.height as f32 + gy as f32) as i32,
                        0xFFFFFF,
                        a,
                    );
                }
            }
            pen += m.advance_width;
        }
        x += w + gap;
    }
}

/// Alpha-blend an opaque `rgb` over `img[xx,yy]` — in-bounds only.
fn blend(img: &mut RgbaImage, xx: i32, yy: i32, rgb: u32, a: f32) {
    if xx < 0 || yy < 0 || xx >= img.width() as i32 || yy >= img.height() as i32 {
        return;
    }
    let p = img.get_pixel_mut(xx as u32, yy as u32);
    for (k, s) in [rgb >> 16, rgb >> 8, rgb].into_iter().enumerate() {
        p[k] = ((s & 0xFF) as f32 * a + p[k] as f32 * (1.0 - a)).round() as u8;
    }
}

/// Filled rounded-rect over the frame — per-pixel coverage, no AA fringes
/// at the 4 rounded corners.
#[allow(clippy::too_many_arguments)]
fn fill_rrect(img: &mut RgbaImage, x: f32, y: f32, w: f32, h: f32, r: f32, rgb: u32, a: f32) {
    if a <= 0.0 {
        return;
    }
    for py in (y as i32)..=(y + h).ceil() as i32 {
        for pxx in (x as i32)..=(x + w).ceil() as i32 {
            let fx = pxx as f32 + 0.5 - x;
            let fy = py as f32 + 0.5 - y;
            // signed distance to the rounded box (standard rbox sdf)
            let qx = (fx - w / 2.0).abs() - (w / 2.0 - r);
            let qy = (fy - h / 2.0).abs() - (h / 2.0 - r);
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r;
            let cov = (0.5 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend(img, pxx, py, rgb, a * cov);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pills_expire_and_fade() {
        let hud = KeyHud {
            events: Arc::new(Mutex::new(VecDeque::new())),
            paused: Arc::new(AtomicBool::new(false)),
            stop: Arc::new(AtomicBool::new(false)),
        };
        hud.push("Cmd+K".into());
        let p = hud.pills();
        assert_eq!(p.len(), 1);
        assert_eq!(p[0].0, "Cmd+K");
        assert!(p[0].1 > 0.9);
        // fresh pill while paused → nothing reported
        hud.paused.store(true, Ordering::Relaxed);
        assert!(hud.pills().is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn labels_follow_the_privacy_rules() {
        // default: only combos with ⌘/⌃/⌥
        assert_eq!(
            combo_label(40, true, false, false, false, "k", false).as_deref(),
            Some("Cmd+K")
        );
        assert_eq!(combo_label(0, false, false, false, false, "a", false), None, "plain typing hidden");
        assert_eq!(combo_label(0, false, false, false, true, "a", false), None, "Shift+letter is typing too");
        // show_all: everything labels, specials get names
        assert_eq!(
            combo_label(49, false, true, false, false, " ", true).as_deref(),
            Some("Ctrl+Space")
        );
        assert_eq!(
            combo_label(0, false, false, false, false, "a", true).as_deref(),
            Some("A")
        );
    }
}
