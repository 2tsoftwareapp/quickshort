//! macOS microphone permission, checked and requested through
//! AVFoundation instead of inferred from ffmpeg failure (#123).
//!
//! Why this exists: the ffmpeg probe can only answer "the device did
//! not open", which conflates three very different situations — no mic
//! attached, permission not yet asked, permission denied. The user
//! experience for each is different: silently record video-only, show
//! the system prompt, or point at System Settings. Only the AVFoundation
//! authorization status tells them apart.
#![cfg(target_os = "macos")]

use objc2_av_foundation::{AVAuthorizationStatus, AVCaptureDevice, AVMediaTypeAudio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MicPerm {
    Authorized,
    NotDetermined,
    /// Denied or Restricted — either way the user (or their admin) has
    /// to change it in System Settings, we cannot.
    Denied,
}

fn audio_media_type() -> &'static objc2_foundation::NSString {
    // None only on macOS versions too old to run this app at all.
    unsafe { AVMediaTypeAudio.expect("AVMediaTypeAudio") }
}

pub(crate) fn mic_status() -> MicPerm {
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(audio_media_type()) } {
        AVAuthorizationStatus::Authorized => MicPerm::Authorized,
        AVAuthorizationStatus::NotDetermined => MicPerm::NotDetermined,
        _ => MicPerm::Denied,
    }
}

/// Trigger the system mic-permission prompt and wait for the user's
/// answer. Returns the resulting grant. Bounded at 60 s — a user who
/// never answers the prompt shouldn't wedge the recording worker.
pub(crate) fn request_mic() -> bool {
    use std::sync::mpsc;
    let (tx, rx) = mpsc::channel();
    let block = block2::RcBlock::new(move |granted: objc2::runtime::Bool| {
        let _ = tx.send(granted.as_bool());
    });
    unsafe {
        AVCaptureDevice::requestAccessForMediaType_completionHandler(audio_media_type(), &block);
    }
    rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap_or(false)
}
