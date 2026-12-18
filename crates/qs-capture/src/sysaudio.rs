//! macOS system audio tap (#123) — ScreenCaptureKit delivers f32 PCM
//! samples through an SCStream Audio output; we forward them over a
//! loopback TCP socket that ffmpeg reads as `-f f32le` input.
//!
//! Why TCP instead of a FIFO: a named pipe splits bytes between any
//! two readers (the level-meter tap would silently steal half the
//! stream), while a single-connection socket has exactly one consumer
//! and natural backpressure. ffmpeg's `tcp://` protocol is a client —
//! the tap listens on 127.0.0.1:0 and accepts exactly one connection.

use anyhow::Result;

/// f32 stereo 48 kHz — SCStream is configured to this exactly, so the
/// ffmpeg input flags in `record.rs` are always correct.
pub const PCM_FORMAT_ARGS: &[&str] = &["-f", "f32le", "-ar", "48000", "-ac", "2"];

/// Platform support for a system-audio source beyond what ffmpeg can
/// reach directly. Linux uses `default.monitor` instead — no tap.
pub fn supported() -> bool {
    imp::supported()
}

/// Starts a listening socket + SCK audio stream, returns the port
/// ffmpeg should connect to plus the running tap. The filter pins the
/// first display — system audio is machine-wide, so the display only
/// matters as the stream's required attach point.
pub fn start() -> Result<(SysAudioTap, u16)> {
    imp::start()
}

/// Owns the stream + socket; drop stops capture and disconnects.
pub struct SysAudioTap {
    inner: imp::Tap,
}

impl Drop for SysAudioTap {
    fn drop(&mut self) {
        self.inner.stop();
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{Result, SysAudioTap};
    use anyhow::Context;
    use screencapturekit::prelude::*;
    use screencapturekit::stream::output_type::SCStreamOutputType;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
    use std::thread;

    pub fn supported() -> bool {
        // Stream creation needs the same screen-recording TCC grant the
        // frame path already uses — SCShareableContent is the cheapest
        // probe of that.
        screencapturekit::shareable_content::SCShareableContent::get().is_ok()
    }

    pub(super) struct Tap {
        stream: Option<SCStream>,
        stop_tx: Option<SyncSender<()>>,
        writer: Option<thread::JoinHandle<()>>,
    }

    impl Tap {
        pub fn stop(&mut self) {
            if let Some(s) = self.stream.take() {
                let _ = s.stop_capture();
            }
            if let Some(tx) = self.stop_tx.take() {
                let _ = tx.try_send(());
            }
            if let Some(w) = self.writer.take() {
                let _ = w.join();
            }
        }
    }

    /// Number of f32 samples in an audio buffer's raw data.
    fn frame_count(bufs: &screencapturekit::cm::AudioBufferList) -> Vec<Vec<f32>> {
        let mut out = Vec::new();
        for i in 0..bufs.num_buffers() {
            if let Some(b) = bufs.buffer(i) {
                let data = b.data();
                let mut v = Vec::with_capacity(data.len() / 4);
                for c in data.as_chunks::<4>().0 {
                    v.push(f32::from_le_bytes(*c));
                }
                out.push(v);
            }
        }
        out
    }

    /// Interleave per-channel f32 planes into LRLR…; a single buffer is
    /// already interleaved and is written verbatim.
    fn interleave(planes: &[Vec<f32>]) -> Vec<u8> {
        if planes.is_empty() {
            return Vec::new();
        }
        if planes.len() == 1 {
            let mut out = Vec::with_capacity(planes[0].len() * 4);
            for s in &planes[0] {
                out.extend_from_slice(&s.to_le_bytes());
            }
            return out;
        }
        let n = planes.iter().map(|p| p.len()).min().unwrap_or(0);
        let mut out = Vec::with_capacity(n * planes.len() * 4);
        for i in 0..n {
            for p in planes {
                out.extend_from_slice(&p[i].to_le_bytes());
            }
        }
        out
    }

    pub(super) fn start() -> Result<(SysAudioTap, u16)> {
        let content = screencapturekit::shareable_content::SCShareableContent::get()
            .context("shareable content (screen-recording permission?)")?;
        let display = content
            .displays()
            .into_iter()
            .next()
            .context("no display for system-audio capture")?;
        let filter = SCContentFilter::create()
            .with_display(&display)
            .with_excluding_windows(&[])
            .build()
            .context("content filter")?;
        let config = SCStreamConfiguration::default()
            .with_captures_audio(true)
            .with_excludes_current_process_audio(true)
            .with_sample_rate(48_000)
            .with_channel_count(2);
        let mut stream = SCStream::new(&filter, &config).context("create audio stream")?;

        // PCM path: SCK callback → bounded channel → writer thread →
        // the one accepted ffmpeg connection. Backpressure lives in the
        // channel; a slow ffmpeg drops oldest bursts rather than
        // blocking the SCK queue.
        let (pcm_tx, pcm_rx) = sync_channel::<Vec<u8>>(8);
        let (stop_tx, stop_rx) = sync_channel::<()>(1);
        let listener = TcpListener::bind("127.0.0.1:0").context("bind pcm socket")?;
        let port = listener.local_addr()?.port();

        stream
            .add_output_handler(
                move |sample: CMSampleBuffer, of_type: SCStreamOutputType| {
                    if of_type != SCStreamOutputType::Audio {
                        return;
                    }
                    if let Ok(list) = sample.audio_buffer_list() {
                        let bytes = interleave(&frame_count(&list));
                        if !bytes.is_empty() {
                            let _ = pcm_tx.try_send(bytes); // full → drop burst
                        }
                    }
                },
                SCStreamOutputType::Audio,
            )
            .context("attach audio handler")?;
        stream.start_capture().context("start system-audio capture")?;

        let writer = thread::spawn(move || {
            let _ = write_loop(listener, pcm_rx, stop_rx);
        });
        Ok((SysAudioTap { inner: Tap { stream: Some(stream), stop_tx: Some(stop_tx), writer: Some(writer) } }, port))
    }

    fn write_loop(
        listener: TcpListener,
        pcm_rx: Receiver<Vec<u8>>,
        stop_rx: Receiver<()>,
    ) -> Result<()> {
        let (mut conn, _) = listener.accept().context("accept ffmpeg pcm client")?;
        conn.set_nodelay(true).ok();
        loop {
            if stop_rx.try_recv().is_ok() {
                return Ok(());
            }
            match pcm_rx.recv_timeout(std::time::Duration::from_millis(50)) {
                Ok(bytes) => conn.write_all(&bytes)?,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn interleave_stereo_planes() {
            let l = vec![1.0f32, 3.0, 5.0];
            let r = vec![2.0f32, 4.0, 6.0];
            let bytes = interleave(&[l, r]);
            let f: Vec<f32> = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes(*c))
                .collect();
            assert_eq!(f, vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        }

        #[test]
        fn interleave_single_plane_passthrough() {
            let bytes = interleave(&[vec![0.5f32, -0.5]]);
            assert_eq!(bytes.len(), 8);
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::{Result, SysAudioTap};

    pub fn supported() -> bool {
        false
    }

    pub(super) struct Tap;

    impl Tap {
        pub fn stop(&mut self) {}
    }

    pub(super) fn start() -> Result<(SysAudioTap, u16)> {
        anyhow::bail!("system audio tap is macOS-only (Linux uses pulse default.monitor)")
    }
}
