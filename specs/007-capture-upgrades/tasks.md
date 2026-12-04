# Tasks: Capture and Recording Upgrades

**Input**: `/specs/007-capture-upgrades/plan.md`

## Phase 1: Quick wins (done, PR #31)

- [x] **T001** Auto-Redact covers only sensitive words (shared span→word mapping with Find).
- [x] **T002** Detect JWTs, vendor keys (GitHub, Slack, Stripe, AWS, Google), labelled passwords/tokens, VN/+84 phones, Luhn-checked cards in a card layout; table-driven positive and negative tests.
- [x] **T003** Auto-Redact clicked during an OCR scan applies when the scan lands; `OcrHints::clear()` drops an in-flight scan of the previous document.
- [x] **T004** `qs_ocr::qr::decode` (pure Rust `rqrr`, inverted pass for light-on-dark) and the *Read QR Code* quick action.
- [x] **T005** Overlay loupe before a selection: magnified pixels, `#RRGGBB`, position; the copy key copies the colour (`OverlayEvent::ColorPicked`, host and one-shot).
- [x] **T006** W×H badge in output pixels while dragging.
- [x] **T007** `record_gif` setting (Settings › Appearance); GIF failure reported next to a saved mp4.

## Phase 2: Translate and Trim (done)

- [x] **T008** *Translate Text* quick action: region or whole-capture OCR text to Google Translate in the browser, target from the locale, 1,500-char cap with the full text copied.
- [x] **T009** Privacy docs list the new outbound path (README, `docs/privacy.html`).
- [x] **T010** `qs_core::video`: duration from the ffmpeg banner, in-memory preview frame, re-encoding trim, ranged GIF, never-overwrite names; `#[ignore]` ffmpeg round-trip test.
- [x] **T011** Trim view in `qs-editor` for `.mp4/.mov/.webm/.mkv`: start/end sliders, latest-wins preview, save mp4 / GIF on a worker.
- [x] **T012** Result card video mode (Trim, Open) in host and one-shot; fixes Edit sending an mp4 to the image editor.

## Phase 3: Microphone audio (next)

- [ ] **T013** Config `record_mic: Option<String>` (device id, `None` = off) and a Settings row with a device picker.
- [ ] **T014** Device listing per OS via ffmpeg (`-sources pulse`, `-f avfoundation -list_devices true`, `-f dshow -list_devices true`), parsed by pure, fixture-tested functions.
- [ ] **T015** Add the audio input to the recording ffmpeg process (`-c:a aac`); recording without a mic unchanged.
- [ ] **T016** Drift check: 5-minute clip, audio/video end within 100 ms (Linux, measured).
- [ ] **T017** macOS: `audio-input` entitlement and `NSMicrophoneUsageDescription` in the bundle/signing config (unverified until run on a Mac).
- [ ] **T018** Trim keeps the audio track (already `-c:a aac`); GIF drops it.

## Phase 4: Frame rate

- [ ] **T019** `record_fps` setting (15 / 30); PipeWire backends deliver it, polling backends keep their measured rate and say so in Settings.
- [ ] **T020** Measure CPU and dropped frames at 1080p30 on Linux before enabling 30 by default anywhere.

## Phase 5: Later (not scheduled)

- [ ] **T021** System audio: PulseAudio monitor source on Linux.
- [ ] **T022** System audio on macOS (ScreenCaptureKit) and Windows (WASAPI loopback).
- [ ] **T023** Offline translation spike: Bergamot build on three OSes, Vietnamese↔English model availability, binary/model size.
- [ ] **T024** Click rings and keystroke overlay (X11, macOS, Windows only; never on password fields).

## Verification Gate (Run After Each Phase)

- `cargo check --workspace`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace` (ffmpeg tests: `-- --ignored`)
- Xvfb screenshot of any new UI, evidence under `~/.agents/outputs/quickshort/testresults/`.
