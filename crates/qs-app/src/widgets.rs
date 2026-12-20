//! Shared softbuffer widgets for the small always-on-top windows
//! (toast, quick-access card, recording stop). fontdue rasterization
//! and the card/pill SDF shapes live here once — every popup draws
//! itself on top of these.

use fontdue::Font;
use qs_overlay::sdf::Canvas;
use winit::dpi::PhysicalPosition;
use winit::monitor::MonitorHandle;

/// The monitor popups anchor to — the primary display. winit doesn't
/// expose the global cursor position at window-creation time, so this
/// is the stable, predictable choice.
pub fn popup_monitor(el: &winit::event_loop::ActiveEventLoop) -> Option<MonitorHandle> {
    el.primary_monitor().or_else(|| {
        let mut mons = el.available_monitors();
        mons.next()
    })
}

/// Physical-px outer position that docks a `w`×`h` logical popup at
/// `pos` (a key from `crate::config::POPUP_POS`) inside monitor `m`.
/// Unknown keys fall back to top-right.
/// Dock a popup window — winit leaves new windows at the screen center
/// when no position is set, which reads as a "middle toast" on GNOME.
pub fn place_popup(
    win: &winit::window::Window,
    el: &winit::event_loop::ActiveEventLoop,
    pos: &str,
    w: f64,
    h: f64,
) {
    let at = popup_monitor(el)
        .map(|m| dock_pos(pos, &m, w, h))
        .unwrap_or(PhysicalPosition::new(40.0, 40.0));
    win.set_outer_position(at);
}

pub fn dock_pos(pos: &str, m: &MonitorHandle, w: f64, h: f64) -> PhysicalPosition<f64> {
    let pos = if crate::config::POPUP_POS.iter().any(|(k, _)| *k == pos) {
        pos
    } else {
        "top-right"
    };
    let sf = m.scale_factor();
    let mp = m.position();
    let ms = m.size();
    let side = 20.0 * sf;
    // macOS keeps a menu bar pinned to the top edge of every screen
    let top = if cfg!(target_os = "macos") {
        44.0 * sf
    } else {
        20.0 * sf
    };
    let x = if pos.ends_with("left") {
        mp.x as f64 + side
    } else if pos.ends_with("right") {
        mp.x as f64 + ms.width as f64 - w * sf - side
    } else {
        mp.x as f64 + (ms.width as f64 - w * sf) / 2.0
    };
    let y = if pos.starts_with("top") {
        mp.y as f64 + top
    } else {
        mp.y as f64 + ms.height as f64 - h * sf - side
    };
    PhysicalPosition::new(x, y)
}

/// Clip a borderless popup window to its rounded-card shape. softbuffer
/// presents an opaque CGImage on macOS (alpha byte skipped), so without
/// a layer mask the space outside the card's rounded corners renders as
/// a solid black rectangle behind it.
#[cfg(target_os = "macos")]
pub fn round_window(win: &winit::window::Window, radius: f64) {
    use objc2_app_kit::NSView;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let Ok(h) = win.window_handle() else {
        return;
    };
    let RawWindowHandle::AppKit(h) = h.as_raw() else {
        return;
    };
    let view: &NSView = unsafe { &*(h.ns_view.as_ptr() as *const NSView) };
    view.setWantsLayer(true);
    if let Some(layer) = view.layer() {
        layer.setCornerRadius(radius);
        layer.setMasksToBounds(true);
    }
}

/// Same clip on Windows: softbuffer's DIB is opaque too, so the window
/// region is rounded with SetWindowRgn instead.
#[cfg(target_os = "windows")]
pub fn round_window(win: &winit::window::Window, radius: f64) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};
    let Ok(h) = win.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(h) = h.as_raw() else {
        return;
    };
    let hwnd = HWND(h.hwnd.get() as *mut _);
    let size = win.inner_size();
    let r = (radius * win.scale_factor()).round() as i32;
    unsafe {
        let rgn = CreateRoundRectRgn(
            0,
            0,
            size.width as i32 + 1,
            size.height as i32 + 1,
            r * 2,
            r * 2,
        );
        // SetWindowRgn takes ownership of the region — never delete it
        let _ = SetWindowRgn(hwnd, Some(rgn), true);
    }
}

/// Whether a popup window may ask for transparency. Not on Windows: DWM then
/// honours the alpha byte of the softbuffer surface, which is always zero
/// there, and the popup is composited additively — blank white over light
/// content, see-through over dark. `round_window` already clips the corners.
pub fn popup_transparent() -> bool {
    !cfg!(target_os = "windows")
}

/// Corner radius a borderless popup can show. macOS and Windows clip the
/// window to it; elsewhere softbuffer has no alpha, so the corners outside
/// the card would show opaque black corners, so the card stays square.
pub fn popup_radius(r: f64) -> f64 {
    if cfg!(any(target_os = "macos", target_os = "windows")) {
        r
    } else {
        0.0
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn round_window(_win: &winit::window::Window, _radius: f64) {}

/// Symbols Be Vietnam Pro lacks (⌘ ⇧ ⌥ ⌃ …). Looked up once, from the
/// platform's symbol-capable system fonts; `None` if none is installed.
fn symbol_font() -> Option<&'static Font> {
    static F: std::sync::OnceLock<Option<Font>> = std::sync::OnceLock::new();
    F.get_or_init(|| {
        const CANDIDATES: &[&str] = &[
            #[cfg(target_os = "macos")]
            "/System/Library/Fonts/Apple Symbols.ttf",
            #[cfg(target_os = "macos")]
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
            #[cfg(target_os = "windows")]
            "C:\\Windows\\Fonts\\seguisym.ttf",
            #[cfg(target_os = "windows")]
            "C:\\Windows\\Fonts\\segoeui.ttf",
            #[cfg(target_os = "linux")]
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            #[cfg(target_os = "linux")]
            "/usr/share/fonts/truetype/noto/NotoSansSymbols2-Regular.ttf",
            #[cfg(target_os = "linux")]
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
        ];
        CANDIDATES.iter().find_map(|p| {
            let bytes = std::fs::read(p).ok()?;
            Font::from_bytes(bytes.as_slice(), fontdue::FontSettings::default()).ok()
        })
    })
    .as_ref()
}

/// The face to draw `ch` with: `primary` when it has the glyph, else the
/// symbol fallback, else `primary` (draws its .notdef box, as before).
pub fn face_for(primary: &Font, ch: char) -> &Font {
    if ch.is_ascii() || primary.lookup_glyph_index(ch) != 0 {
        return primary;
    }
    match symbol_font() {
        Some(f) if f.lookup_glyph_index(ch) != 0 => f,
        _ => primary,
    }
}
/// Text rasterizer: `x`/`y` in logical px, `y` = glyph baseline.
pub struct Txt<'a> {
    pub font: &'a Font,
    pub scale: f64,
}

impl Txt<'_> {
    pub fn draw(&self, cv: &mut Canvas, x: f64, y: f64, size: f64, s: &str, rgb: u32) {
        let px = size * self.scale;
        let mut pen = x * self.scale;
        let baseline = y * self.scale;
        for ch in s.chars() {
            let (m, bmp) = face_for(self.font, ch).rasterize(ch, px as f32);
            let gx = (pen + m.xmin as f64) as i32;
            let gy = (baseline - m.height as f64 - m.ymin as f64) as i32;
            for row in 0..m.height {
                for col in 0..m.width {
                    let a = bmp[row * m.width + col] as f64 / 255.0;
                    if a > 0.0 {
                        cv.blend(gx + col as i32, gy + row as i32, rgb, a);
                    }
                }
            }
            pen += m.advance_width as f64;
        }
    }

    pub fn width(&self, size: f64, s: &str) -> f64 {
        let px = (size * self.scale) as f32;
        s.chars()
            .map(|c| face_for(self.font, c).metrics(c, px).advance_width)
            .sum::<f32>() as f64
            / self.scale
    }

    /// Widest advance of the ASCII digits at this size — Be Vietnam Pro
    /// digits are proportional ('1' is barely half of '4'), so a live
    /// numeric readout would jump width every tick without a fixed cell.
    fn digit_cell(&self, px: f32) -> f32 {
        ('0'..='9')
            .map(|d| face_for(self.font, d).metrics(d, px).advance_width)
            .fold(0.0f32, f32::max)
    }

    /// Tabular-digit variant of `draw` for live numeric readouts (the REC
    /// clock): every ASCII digit occupies the same fixed cell, glyph
    /// centered, so the string width never depends on which digits show.
    pub fn draw_tnum(&self, cv: &mut Canvas, x: f64, y: f64, size: f64, s: &str, rgb: u32) {
        let px = size * self.scale;
        let cell = self.digit_cell(px as f32) as f64;
        let mut pen = x * self.scale;
        let baseline = y * self.scale;
        for ch in s.chars() {
            let f = face_for(self.font, ch);
            let (m, bmp) = f.rasterize(ch, px as f32);
            let adv = m.advance_width as f64;
            let lead = if ch.is_ascii_digit() { (cell - adv) * 0.5 } else { 0.0 };
            let gx = (pen + lead + m.xmin as f64) as i32;
            let gy = (baseline - m.height as f64 - m.ymin as f64) as i32;
            for row in 0..m.height {
                for col in 0..m.width {
                    let a = bmp[row * m.width + col] as f64 / 255.0;
                    if a > 0.0 {
                        cv.blend(gx + col as i32, gy + row as i32, rgb, a);
                    }
                }
            }
            pen += if ch.is_ascii_digit() { cell } else { adv };
        }
    }

    pub fn width_tnum(&self, size: f64, s: &str) -> f64 {
        let px = (size * self.scale) as f32;
        let cell = self.digit_cell(px) as f64;
        s.chars()
            .map(|c| {
                if c.is_ascii_digit() {
                    cell
                } else {
                    face_for(self.font, c).metrics(c, px).advance_width as f64
                }
            })
            .sum::<f64>()
            / self.scale
    }


}

#[cfg(test)]
mod face_tests {
    use super::*;

    fn bundled() -> Font {
        let bytes = include_bytes!("../../qs-render/fonts/BeVietnamPro-Regular.ttf");
        Font::from_bytes(bytes.as_slice(), fontdue::FontSettings::default()).unwrap()
    }

    #[test]
    fn tabular_digits_have_constant_width() {
        let f = bundled();
        let t = Txt {
            font: &f,
            scale: 2.0,
        };
        let w1 = t.width_tnum(12.0, "REC 0:11");
        let w2 = t.width_tnum(12.0, "REC 9:59");
        assert!(
            (w1 - w2).abs() < 0.01,
            "tabular width must not depend on digits: {w1} vs {w2}"
        );
        // proportional digits genuinely differ in this font — otherwise
        // the tnum path would be a no-op guarding nothing
        let p1 = t.width(12.0, "111");
        let p2 = t.width(12.0, "999");
        assert!(
            (p1 - p2).abs() > 1.0,
            "test font must have proportional digits for this to matter"
        );
    }

    #[test]
    fn ascii_stays_on_the_primary_face() {
        let f = bundled();
        assert!(std::ptr::eq(face_for(&f, 'S'), &f));
    }

    #[test]
    fn modifier_symbols_fall_back_when_a_symbol_font_exists() {
        let f = bundled();
        if symbol_font().is_none() {
            log::warn!("no symbol font installed — skipped");
            return;
        }
        for ch in ['⌘', '⇧', '⌥', '⌃'] {
            assert_eq!(
                f.lookup_glyph_index(ch),
                0,
                "{ch} is not in the bundled font"
            );
            let (m, bmp) = face_for(&f, ch).rasterize(ch, 14.0);
            assert!(
                m.width > 0 && bmp.iter().any(|&a| a > 0),
                "{ch} drew nothing"
            );
        }
    }
}

/// Trim `s` with a trailing "…" until it fits `max_w` logical px.
pub fn ellipsize(t: &Txt, size: f64, s: &str, max_w: f64) -> String {
    if t.width(size, s) <= max_w {
        return s.to_string();
    }
    let mut out = String::new();
    for ch in s.chars() {
        if t.width(size, &format!("{out}{ch}…")) > max_w {
            break;
        }
        out.push(ch);
    }
    format!("{out}…")
}

/// Fit `s` into at most two lines of `max_w` logical px, breaking between
/// words; whatever still does not fit is ellipsized.
pub fn two_lines(t: &Txt, size: f64, s: &str, max_w: f64) -> (String, Option<String>) {
    if t.width(size, s) <= max_w {
        return (s.to_string(), None);
    }
    let split = s
        .match_indices(' ')
        .map(|(i, _)| i)
        .take_while(|&i| t.width(size, &s[..i]) <= max_w)
        .last();
    match split {
        Some(i) => (
            s[..i].to_string(),
            Some(ellipsize(t, size, &s[i + 1..], max_w)),
        ),
        None => (ellipsize(t, size, s, max_w), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_wraps_between_words_and_stays_inside_the_width() {
        let font = crate::settings::system_font().unwrap();
        let t = Txt {
            font: &font,
            scale: 1.0,
        };
        assert_eq!(two_lines(&t, 13.0, "Saved", 300.0), ("Saved".into(), None));

        let msg = "Recording saved quickshort-1796465945.mp4 + GIF";
        let (first, second) = two_lines(&t, 13.0, msg, 300.0);
        let second = second.unwrap();
        assert_eq!(format!("{first} {second}"), msg);
        assert!(t.width(13.0, &first) <= 300.0);
        assert!(t.width(13.0, &second) <= 300.0);

        let long = "Recording saved (GIF failed: ".repeat(8);
        let (first, second) = two_lines(&t, 13.0, &long, 300.0);
        let second = second.unwrap();
        assert!(second.ends_with('…'));
        assert!(t.width(13.0, &first) <= 300.0 && t.width(13.0, &second) <= 300.0);
    }
}
