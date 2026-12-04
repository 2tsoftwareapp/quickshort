# Plan: Capture and Recording Upgrades (post-v1.0.0)

**Branches**: `feature/capture/007-quick-wins` (PR #31), `feature/capture/008-recording-trim` (stacked on it)

## Goal

Close the gaps against CleanShot X / Shottr / Snagit that matter most to the
main users (manual testers producing evidence), without breaking the privacy
promise that captures and OCR stay on the machine unless the user acts.

## Scope and order

1. **Quick wins (done, PR #31)**: word-level Auto-Redact, Read QR Code,
   capture-overlay loupe with colour pick and W×H, optional GIF per recording.
2. **Translate Text, browser hand-off (done)**: OCR text opened in Google
   Translate by the user's browser; no API key, nothing sent by the app.
3. **Recording trim (done)**: `qs-editor <clip>.mp4` opens a trim view;
   result card shows only Trim / Open for recordings.
4. **Microphone audio (next)**: one extra input on the recording ffmpeg
   process (`pulse` / `avfoundation` / `dshow`), device picker in Settings.
5. **30 fps option**: real on PipeWire backends; the polling backends cannot
   reach it without native capture.
6. **Later (not scheduled)**: system audio (PulseAudio monitor on Linux;
   ScreenCaptureKit on macOS; WASAPI loopback on Windows), native 60 fps
   capture, click rings and keystroke overlay, offline translation (Bergamot)
   spike.

## Decisions

- Trim re-encodes (`-ss`/`-t` + libx264). Recordings use x264's default
  keyframe interval (~16 s at 15 fps), so a stream copy would cut up to 16 s
  off target.
- Only `ffmpeg` is a runtime dependency; durations come from the `ffmpeg -i`
  banner, not `ffprobe`.
- Shared ffmpeg helpers live in `qs_core::video` (app and editor both use it).
- Outputs never overwrite: `<stem>-trim.mp4`, `<stem>.gif`, numbered on clash.
- Translate is a browser hand-off, documented in `README.md` Privacy and
  `docs/privacy.html`. Cloud translation APIs and OS translation APIs were
  rejected (key/cost/off-device text; no usable API from Rust on Windows/Linux).
- Click and keystroke overlay is deferred: Wayland (GNOME default) gives no
  global input access, and keystroke display can leak passwords.

## Risks

- macOS microphone access needs the `com.apple.security.device.audio-input`
  entitlement and `NSMicrophoneUsageDescription` in the signing setup from
  spec 006; without both there is no prompt and no audio. Not verifiable on
  the Linux dev machine.
- Audio/video sync: video packets use wall-clock pts from the stdin pipe; the
  audio device has its own clock. Needs a drift check on a 5-minute clip.
- Windows and macOS paths of everything above are unverified on real machines.
