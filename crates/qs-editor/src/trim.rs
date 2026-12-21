//! Trim view: opened when the editor is launched on a recording. Pick a start
//! and end, preview the frame at either handle, then save the range as a new
//! mp4 or GIF next to the original. The recording itself is never changed.
//!
//! Every ffmpeg call runs on a worker thread; the window only polls results.

use crate::components;
use eframe::egui::{self, ColorImage, RichText, TextureHandle, TextureOptions};
use qs_platform::video::{self, Range};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

/// Largest preview frame decoded; the window scales it down to fit.
const PREVIEW_MAX: (u32, u32) = (1280, 720);
/// Shortest range worth saving: below one frame at 15fps there is nothing.
const MIN_LEN: f64 = 0.1;
/// Bytes per pixel per frame a screen-recording GIF lands at after
/// palette+dither — the estimate is deliberately rounded.
const GIF_BPP: f64 = 0.3;

/// "~184 MB"-style estimate label.
fn fmt_est(bytes: f64) -> String {
    if bytes >= 1e9 {
        format!("~{:.1} GB", bytes / 1e9)
    } else if bytes >= 1e6 {
        format!("~{:.0} MB", bytes / 1e6)
    } else {
        format!("~{:.0} KB", (bytes / 1e3).max(1.0))
    }
}

/// The file extensions the editor opens in the trim view.
pub fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "mp4" | "mov" | "webm" | "mkv"))
}

/// What a save produced, for the status line.
enum Job {
    Mp4,
    Gif,
}

pub struct TrimApp {
    path: PathBuf,
    duration: Option<f64>,
    probe: Option<Receiver<Result<f64, String>>>,
    range: Range,
    /// time the preview should show — the handle the user moved last
    want_t: f64,
    /// time of the frame on screen / in flight
    shown_t: Option<f64>,
    preview: Option<TextureHandle>,
    frame_rx: Option<(f64, Receiver<Result<image::RgbaImage, String>>)>,
    save_rx: Option<(Job, Receiver<Result<PathBuf, String>>)>,
    status: Option<(String, bool)>,
}

impl TrimApp {
    pub fn new(path: PathBuf, cc: &eframe::CreationContext<'_>) -> Self {
        crate::fonts::install(&cc.egui_ctx);
        crate::prefs::AppPrefs::load().apply_live();
        crate::theme::apply_macos_visuals(&cc.egui_ctx);
        let (tx, rx) = mpsc::channel();
        let p = path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(video::duration_secs(&p));
        });
        Self {
            path,
            duration: None,
            probe: Some(rx),
            range: Range { start: 0.0, end: 0.0 },
            want_t: 0.0,
            shown_t: None,
            preview: None,
            frame_rx: None,
            save_rx: None,
            status: None,
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.probe {
            if let Ok(res) = rx.try_recv() {
                self.probe = None;
                match res {
                    Ok(d) => {
                        self.duration = Some(d);
                        self.range = Range { start: 0.0, end: d };
                    }
                    Err(e) => self.status = Some((format!("Cannot read this video: {e}"), false)),
                }
            }
        }
        if let Some((t, rx)) = &self.frame_rx {
            if let Ok(res) = rx.try_recv() {
                let t = *t;
                self.frame_rx = None;
                match res {
                    Ok(img) => {
                        let size = [img.width() as usize, img.height() as usize];
                        let ci = ColorImage::from_rgba_unmultiplied(size, img.as_raw());
                        match &mut self.preview {
                            Some(tex) => tex.set(ci, TextureOptions::LINEAR),
                            None => {
                                self.preview = Some(ctx.load_texture("trim-preview", ci, TextureOptions::LINEAR))
                            }
                        }
                        self.shown_t = Some(t);
                    }
                    Err(e) => {
                        log::warn!("trim preview: {e}");
                        self.shown_t = Some(t);
                    }
                }
            }
        }
        // Latest wins: one decode at a time, and a new one only once the
        // handle has settled somewhere the screen doesn't show yet.
        if self.duration.is_some()
            && self.frame_rx.is_none()
            && self.shown_t.is_none_or(|s| (s - self.want_t).abs() > 1e-3)
        {
            let (tx, rx) = mpsc::channel();
            let (p, t) = (self.path.clone(), self.want_t);
            std::thread::spawn(move || {
                let _ = tx.send(video::frame_at(&p, t, PREVIEW_MAX.0, PREVIEW_MAX.1));
            });
            self.frame_rx = Some((t, rx));
        }
        if let Some((job, rx)) = &self.save_rx {
            if let Ok(res) = rx.try_recv() {
                let what = match job {
                    Job::Mp4 => "Trimmed clip",
                    Job::Gif => "GIF",
                };
                self.status = Some(match res {
                    Ok(p) => (format!("{what} saved: {}", file_name(&p)), true),
                    Err(e) => (format!("{what} failed: {e}"), false),
                });
                self.save_rx = None;
            }
        }
        if self.probe.is_some() || self.frame_rx.is_some() || self.save_rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
    }

    fn start_save(&mut self, job: Job) {
        let (tx, rx) = mpsc::channel();
        let (p, r) = (self.path.clone(), self.range);
        let full = self.duration.is_some_and(|d| r.start <= 0.0 && r.end >= d);
        let is_gif = matches!(job, Job::Gif);
        std::thread::spawn(move || {
            let res = if is_gif {
                video::gif(&p, (!full).then_some(r))
            } else {
                video::trim(&p, r)
            };
            let _ = tx.send(res);
        });
        self.status = Some((
            if is_gif { "Making the GIF…" } else { "Saving the trimmed clip…" }.to_string(),
            true,
        ));
        self.save_rx = Some((job, rx));
    }

    /// Rough output-size hint for the selected range (#130): the mp4
    /// estimate scales the source file by duration share; the GIF one
    /// applies its real downscale (GIF_MAX_W / GIF_FPS) at ~0.3 bytes
    /// per pixel-frame, which is where screen recordings land.
    fn estimate_line(&self) -> Option<String> {
        let d = self.duration?;
        let len = (self.range.end - self.range.start).max(0.0);
        let src = std::fs::metadata(&self.path).ok()?.len() as f64;
        let mut s = format!("est. mp4 {}", fmt_est(src * (len / d)));
        if let Some(tex) = &self.preview {
            let [w, h] = tex.resolution();
            let scale = (video::GIF_MAX_W as f64 / w as f64).min(1.0);
            let px = w as f64 * scale * (h as f64 * scale);
            let frames = len * video::GIF_FPS as f64;
            s.push_str(&format!("  ·  gif {}", fmt_est(px * frames * GIF_BPP)));
        }
        Some(s)
    }

    fn controls(&mut self, ui: &mut egui::Ui, d: f64) {
        let before = self.range;
        ui.spacing_mut().slider_width = (ui.available_width() - 140.0).max(160.0);
        ui.horizontal(|ui| {
            ui.label("Start");
            ui.add(
                egui::Slider::new(&mut self.range.start, 0.0..=d)
                    .custom_formatter(|v, _| clock(v))
                    .show_value(true),
            );
        });
        ui.horizontal(|ui| {
            ui.label("End  ");
            ui.add(
                egui::Slider::new(&mut self.range.end, 0.0..=d)
                    .custom_formatter(|v, _| clock(v))
                    .show_value(true),
            );
        });
        // keep start before end, pushing the handle the user did not move
        if self.range.start != before.start {
            self.range.start = self.range.start.min(d - MIN_LEN).max(0.0);
            self.range.end = self.range.end.max(self.range.start + MIN_LEN);
            self.want_t = self.range.start;
        } else if self.range.end != before.end {
            self.range.end = self.range.end.max(MIN_LEN).min(d);
            self.range.start = self.range.start.min(self.range.end - MIN_LEN);
            // a frame exactly at the end of the clip does not exist
            self.want_t = (self.range.end - 0.05).max(0.0);
        }
        ui.add_space(4.0);
        ui.label(
            RichText::new(format!(
                "Keeping {} of {}",
                clock(self.range.end - self.range.start),
                clock(d)
            ))
            .color(crate::theme::text_secondary()),
        );
    }
}

impl eframe::App for TrimApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        crate::theme::bg_workspace_top().to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        egui::Panel::bottom("trim-actions").show(ui, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let ready = self.duration.is_some() && self.save_rx.is_none();
                ui.add_enabled_ui(ready, |ui| {
                    if components::pill_button_primary(
                        ui,
                        "Save trimmed mp4",
                        "Write the selected range to a new mp4 next to the recording",
                    ) {
                        self.start_save(Job::Mp4);
                    }
                    if components::pill_button(ui, "Save as GIF", "Write the selected range as a GIF next to the recording") {
                        self.start_save(Job::Gif);
                    }
                });
                if let Some((msg, ok)) = &self.status {
                    let color = if *ok {
                        crate::theme::text_secondary()
                    } else {
                        crate::theme::danger_red()
                    };
                    ui.label(RichText::new(msg).color(color));
                }
            });
            // #130 — an upfront size hint beats a surprise 200 MB GIF
            if let Some(est) = self.estimate_line() {
                ui.label(RichText::new(est).small().color(crate::theme::text_secondary()));
            }
            ui.add_space(8.0);
        });
        egui::Frame::NONE.inner_margin(16.0).show(ui, |ui| {
            ui.heading(file_name(&self.path));
            ui.add_space(6.0);
            let Some(d) = self.duration else {
                if self.status.is_none() {
                    ui.label("Reading the recording…");
                }
                return;
            };
            self.controls(ui, d);
            ui.add_space(8.0);
            if let Some(tex) = &self.preview {
                let avail = ui.available_size();
                let size = tex.resolution_vec2();
                let k = (avail.x / size.x).min(avail.y / size.y).min(1.0);
                ui.centered_and_justified(|ui| {
                    ui.add(egui::Image::new((tex.id(), size * k)));
                });
            }
        });
    }
}

/// `m:ss.s`
fn clock(t: f64) -> String {
    let t = t.max(0.0);
    let m = (t / 60.0).floor();
    format!("{}:{:04.1}", m as u64, t - m * 60.0)
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_reads_minutes_and_tenths() {
        assert_eq!(clock(0.0), "0:00.0");
        assert_eq!(clock(7.25), "0:07.2");
        assert_eq!(clock(83.0), "1:23.0");
    }

    #[test]
    fn only_video_extensions_open_the_trim_view() {
        assert!(is_video(Path::new("/x/rec.mp4")));
        assert!(is_video(Path::new("REC.MOV")));
        assert!(!is_video(Path::new("shot.png")));
        assert!(!is_video(Path::new("doc.qsdoc")));
    }
}
