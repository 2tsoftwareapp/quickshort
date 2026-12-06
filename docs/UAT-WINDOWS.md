# Windows UAT Script — smoke test for v1.0.0

Current candidate: **v1.0.0 preview** (commit `0182d2e`, release preview run `47509966625`,
not yet published). It was run on Windows in [run 6](#run-6--preview-with-the-run-5-fixes): the
[fixes after run 5](#fixes-after-run-5) (D24, D25) pass their retest. It adds those fixes to
`9f7bbb4`, which was run in [run 5](#run-5--preview-with-the-run-4-fixes). Step 10 (reboot)
is still not run; the 7-day recovery cleanup of D19 passed in run 6. The [run log](#run-log) at the end also
describes earlier builds.

A linear checklist to execute on a real Windows machine (10/11). Each step has an
**action**, an **expected** result, and the **evidence** to capture. Goal: enough
evidence to tag `v1.0.0`, or a concrete blocker list. Estimated duration ~30 minutes.

## 0. Preparation

- [ ] Identify the installed version (if any): Settings → Apps → Quickshort, or
  `C:\Program Files\Quickshort` (the installer writes to Program Files) — record the old version.
- [ ] Get the candidate installer. v1.0.0 is not a GitHub release yet, so take the
  `dist-windows` artifact of release run `47509966625` and check it against the
  bundled `.sha256` file:

```powershell
gh run download 47509966625 --repo 2tsoftwareapp/quickshort --name dist-windows
```

  Once `v1.0.0` is published, download the release installer instead:

```powershell
Invoke-WebRequest -Uri "https://github.com/2tsoftwareapp/quickshort/releases/download/v1.0.0/Quickshort-Windows-Setup.exe" -OutFile "$env:USERPROFILE\Downloads\Quickshort-Windows-Setup.exe"
```

- [ ] Record system facts: Windows 10 or 11, build (`winver`), primary monitor
  scale factor (100%/125%/150%/200%), single or multi-monitor.

## 1. Install + SmartScreen

1. Run `Quickshort-Windows-Setup.exe` from Explorer (double-click).
2. **Expected**: SmartScreen shows "Windows protected your PC" (installer is unsigned).
3. Click **More info → Run anyway**.
4. **Expected**: the NSIS installer completes without errors; the app launches after install.
5. **Evidence**: screenshots of the SmartScreen prompt and the finished installer.

## 2. First launch + tray

1. **Expected**: the Quickshort icon appears in the system tray (possibly in the "^" overflow).
2. **No error dialogs** may appear after startup — watch especially for the
   "input trap" regression (fixed in v0.4.2: the machine acted as if mouse/keyboard were dead after install).
3. Click the tray icon → menu shows: Capture Region, Capture Full Screen, Start
   Evidence Session, Recent Captures, Open Screenshots Folder, Settings…, the two
   Google Drive items, Launch at Login, Check for Updates…, Support Quickshort, Quit
   Quickshort. Hotkeys read as `Ctrl+Shift+S` / `Ctrl+Shift+F`, never `CmdOrCtrl+…`.
4. **Evidence**: screenshot of the open tray menu.

## 3. Region capture end-to-end

1. Open a window with text (browser/Notepad).
2. Press **PrintScreen** (or Ctrl+Shift+S if PrintScreen is owned by another app).
3. **Expected**: the region-selection overlay appears, the screen dims outside the selection.
4. Drag over a region containing text → the annotation toolbar appears.
5. Draw: 1 arrow, 1 rect, 1 step number; blur a small area; undo once.
6. Press **Enter** (Done).
7. **Expected**:
   - A PNG file appears in `%USERPROFILE%\Pictures\quickshort\`
   - The quick-access card appears with a thumbnail and its action pills (see step 6)
   - The image is on the clipboard — pasting into Notepad/Word works
8. **Evidence**: the PNG on disk + a screenshot of the card.

## 4. Fullscreen capture

1. Press **Ctrl+Shift+F**.
2. **Expected**: no selection overlay; a full-screen image is saved to the captures
   folder and the quick-access card appears.
3. Open the image: correct physical resolution, no scaling blur.

## 5. OCR (Windows.Media.Ocr)

1. Capture a region containing text (as in step 3).
2. On the overlay toolbar click **OCR** (or `Ctrl+T`).
3. **Expected**: a toast confirms the text was copied; pasting into Notepad yields the text in the image.
4. **This is critical validation** — Windows OCR was compile-verified only until now.
   Also record any "language pack missing" engine error.
5. **Evidence**: the pasted text + a screenshot of the toast.

## 6. Actions card + Share Link

1. Capture a region and finish with **Enter** — the actions card appears with the thumbnail.
2. **Expected**: the card shows Copy / Save / Share / Beautify / Pin pills and a ×
   button (Save reads "Open" once saved); clicking the thumbnail opens the editor.
   Feedback for a click appears as a toast, and nothing stays in the screen corner after
   the card closes.
3. Click **Share** on the card.
4. **Expected**: a `share.2tsoftware.app` link is copied to the clipboard; opening it in a browser shows the image.
5. Click Share again (it becomes Revoke) — reopen the link → **expected**: no longer viewable.
6. Open an older capture from the tray's **Recent Captures** menu.
7. **Evidence**: the share link + browser screenshots before/after revoke + a screenshot of the card.

## 7. Editor `.qsdoc`

1. Capture a region → press **E** to open the editor.
2. **Expected**: the editor opens with annotations still editable as layers.
3. Save As → name it `.qsdoc` — exercise the **file dialog** (now via rfd 0.17):
   it opens, folders are navigable, saving works.
4. Reopen that `.qsdoc` by double-clicking it in Explorer.
5. **Duplicate-open test (v0.4.2 fix)**: open the same `.qsdoc` twice in quick succession —
   **expected**: only one editor window for that file, no duplicate spawn.
6. **Evidence**: screenshot of the editor with the layers panel.

## 8. Recording (if ffmpeg is present)

1. Check `ffmpeg -version` in PowerShell.
2. If present: select a region → Record → capture ~5s → stop.
3. **Expected**: an `.mp4` in the captures folder, playable, no corrupt frames.
4. If ffmpeg is missing: press Record — **expected**: a clear error message, no crash.

## 9. Check for Updates

1. Tray → **Check for Updates**.
2. **Expected**: reports "you are on the latest version" (since we run the latest) or a
   valid update dialog — what matters is no crash, no hang.

## 10. Reboot (if possible)

1. Enable "Launch at login" in Settings → reboot Windows.
2. **Expected**: after login the app starts, the tray icon is present, **no input trap**
   (regression test for the v0.4.2 fix), hotkeys work immediately.

## Evidence to collect when something fails

- Console output of `quickshort.exe` run from PowerShell with `$env:RUST_LOG="debug"` when reproducible.
- A screenshot of the failure + reproduction steps.
- `%USERPROFILE%\Pictures\quickshort\` — file state after the failure.
- Windows build, scale factor, GPU (for render failures).

## Optional matrix (time permitting)

| Case | What to verify |
|---|---|
| Scale 100% vs 150% | capture matches the selected region, no pixel offset |
| Multi-monitor | drag a selection across two monitors |
| Fullscreen apps (video/game) | capture still works |
| Lock screen after idle | app survives lock/unlock without crashing |

## Run log

Only what was observed on a real Windows machine counts. `PASS` / `FAIL` apply to the
build named in the column header; unit tests, CI builds and code reading are not UAT.
`PARTIAL` means some of the item ran and the rest did not.

- **Run 1 — 2026-12-02.** Windows 10 build 19045, driven over RDP. Build: v0.4.3 plus
  `b308f11` (release run `46932793771`, installer SHA256 `0abb3784…7756`). Stopped after
  step 7. This build still had the corner album, which `f0907b7` later removed, so its
  capture and share results do not carry over to v0.4.4.
- **Run 2 — 2026-12-03 and 2026-12-04.** Windows 10 build 19045 over RDP, one 2560×1440
  monitor at 100% scale, no ffmpeg on PATH. Upgrade from 0.4.3 to v0.4.4 (release run
  `47003913582`, installer SHA256 `2f9c2a80…6d3b`, verified on the Windows machine).
  The installer came over an RDP drive share, so a `Zone.Identifier` (internet zone)
  mark was added by hand to reproduce what a browser download carries. The RDP session
  dropped several times; the last drop (2026-12-04) ended the run before section 4 was
  finished. Screenshots were reviewed during the run and are not stored in this repository.
- **Run 3 — 2026-12-04.** Same machine and display. Upgrade from v0.4.4 to the 1.0.0
  preview (release preview run `47353247092`, built from `e2ca8b7`, installer SHA256
  `4dd4470e…4eef`). Retest of D1–D11, the new 1.0.0 features and items left over from
  run 2. Results are under [Run 3](#run-3--100-preview) below.
- **Run 4 — 2026-12-04 and 2026-12-05.** Same machine over RDP, with a remote desktop too
  small for a 1600×1000 window. Upgrade from the run 3 preview to the preview built from
  `8aee777` (release preview run `47380476334`, installer SHA256 `612bcc3c…f14d`). ffmpeg
  was installed for this run. Results are under
  [Run 4](#run-4--preview-with-the-run-3-fixes) below.
- **Run 5 — 2026-12-05.** Same machine over RDP. Upgrade from the run 4 preview to the
  preview built from `9f7bbb4` (release preview run `47466125064`, installer SHA256
  `afb99567…81b4`, verified on the Windows machine). Retest of the run 4 defects. The RDP
  session disconnected once, before the recording retest, which was done after reconnecting.
  Results are under [Run 5](#run-5--preview-with-the-run-4-fixes) below.
- **Run 6 — 2026-12-07.** Same machine over RDP. Upgrade from the run 5 preview to the
  preview built from `0182d2e` (release preview run `47509966625`, installer SHA256
  `a9ca7ba7…f5a0`, verified on the Windows machine). Retest of D24 and D25 only. Results are
  under [Run 6](#run-6--preview-with-the-run-5-fixes) below.

**Verdict for v0.4.4: not ready to tag `v1.0.0`.** Blockers: D4 (Revoke does not revoke),
D8 (Library tags and favourites lose the last change), D2 (card and toast unreadable) and
D1 (upgrade fails over a running app).

| Item | Run 1 (0.4.3 + `b308f11`) | v0.4.4 |
|---|---|---|
| 0. Preparation | OS build known (19045); old version, scale factor and monitor count not recorded | DONE: old version 0.4.3, OS, scale and monitor recorded above |
| 1. SmartScreen prompt | NOT TESTED (not observed; installer came over an RDP drive share) | PASS: "Windows protected your PC" → More info (Unknown publisher) → Run anyway, then a UAC prompt |
| 1. Installer completes, app runs | PASS (`C:\Program Files\Quickshort`, hash matched) | FAIL when upgrading over a running app (D1). Completes and launches after quitting Quickshort and pressing Retry |
| 2. Tray icon, no error dialog, no input trap | PASS for the input trap after a region capture; tray icon not recorded | PASS right after install: icon present, no error dialog, mouse input works |
| 2. Tray menu items and labels | FAIL: labels showed raw `CmdOrCtrl+Shift+…`; fixed in `4148e88` | PASS: all items present, hotkeys read `Ctrl+Shift+S` / `Ctrl+Shift+F`; the two Google Drive items are disabled |
| 3. Overlay, region capture, input stays usable | PASS | PASS with `Ctrl+Shift+S` (the overlay takes a few seconds to appear over RDP). The PrintScreen key itself was not tried |
| 3. Annotate (arrow, rect, step, blur, undo) | NOT TESTED (not recorded) | PASS |
| 3. PNG on disk, card, clipboard paste | NOT TESTED (not recorded; no card in this build) | PASS for the PNG on disk and for pasting into Paint (blur present, undone shape absent). FAIL for the card: blank over a light background (D2) |
| 4. Fullscreen capture | PASS: image reached the album; resolution and sharpness not checked | PASS: no overlay, 2560×1440, sharp |
| 5. OCR | FAIL: "No text found" even on black-on-white Notepad text; fixed in `83f3613` | PASS for recognition ("Copied 255 chars", text matched). Line breaks are lost (D3) |
| 6. Share link | PASS: link showed the right image | PASS: link copied (expires in 30 days), page and `.webp` returned 200, image was exactly the captured region |
| 6. Revoke | PASS: page and image returned 404 after revoke (done from the album menu) | **FAIL** (D4): page and image still returned 200 minutes later |
| 6. Quick-access card pills, toasts | NOT TESTED (no card in this build) | PARTIAL: Copy, Save (then Open), Share, Beautify, Pin, ×, auto-close and thumbnail click → editor all respond. Rendering FAILS (D2) |
| 6. Tray Recent Captures | NOT TESTED | PASS: 8 entries, the chosen image opens (the viewer stays behind other windows) |
| 7. Editor opens with editable layers, Save As | PASS (`uat7.qsdoc`, "Rectangle #1" layer) | PASS from the toolbar button. The `Ctrl+Shift+S` shortcut starts a capture instead (D7); an extra console window opens (D6) |
| 7. Reopen `.qsdoc` by double-click | FAIL: Windows asked which app to use; fixed in `4148e88` | PASS: type "Quickshort Document", opens with layers |
| 7. Duplicate-open guard | NOT TESTED (blocked by the failure above) | PASS |
| 8. Recording / missing ffmpeg | NOT TESTED | PARTIAL: without ffmpeg there is no crash and a "Recording failed" toast appears, but it is truncated and gone in about 2 s. Recording with ffmpeg NOT TESTED (not installed) |
| 9. Check for Updates | NOT TESTED | PASS: toast "You're up to date" |
| 10. Reboot with Launch at login | NOT TESTED (needs the machine owner's consent) | NOT TESTED (needs the machine owner's consent; Launch at login is off) |
| Optional: 100% vs 150% scale | NOT TESTED | NOT TESTED (only 100% checked; display settings were not changed) |
| Optional: multi-monitor | NOT TESTED | NOT TESTED (the machine session has one monitor) |
| Optional: fullscreen apps | NOT TESTED | NOT TESTED |
| Optional: lock/unlock | NOT TESTED | NOT TESTED (needs the owner's password to unlock) |

Features listed in [UAT.md](UAT.md) that also ship on Windows (use Ctrl where it says ⌘):

| UAT.md section | Run 1 | v0.4.4 |
|---|---|---|
| 3.1 Library, 3.8 Library by keyboard | NOT TESTED | **FAIL** (D8, D9). Passing: `Ctrl+L`, name search, Images/Docs, Today, Last 7 days, Oldest/Name sort, add tag, ★ filter within one session, Open button, double-click, Reveal, Move to Trash, ↑/↓, Enter, `Ctrl+Backspace`, Esc. Not verified: Recycle Bin contents, Last 30 days excluding older files (none exist), undo kept in the previous document |
| 3.2 Paint bucket | NOT TESTED | PASS: fill, undo, redo, hide layer. The Tolerance slider was shown but not changed |
| 3.3 Smart Move | NOT TESTED | PASS: click-box and drag-frame variants, one undo restores |
| 3.4 Colorize | NOT TESTED | PASS: settings and render persist after save and reopen |
| 3.5 Quick Style favourites and filter | NOT TESTED | **FAIL**: the Quick Styles bar cannot be reached (D10), so favourites and filter could not be run |
| 3.6 Copy text from a selection (OCR) | NOT TESTED | PASS: "Copied 3 lines", line breaks kept, empty area reports no recognized text. The button is in a floating bar, not a status-bar pill |
| 3.7 Find in capture (OCR) | NOT TESTED | PASS: matches step through and the canvas pans, no-match message, Esc closes |
| 4. Window sizes, Light and Dark | NOT TESTED | **FAIL** at 720×600 (D11). Dark maximized (editor, Library, Find bar, overlay) is readable. Light 1280×800: Library viewed (D9 applies). NOT TESTED: 1000×700, 1600×1000, 1280×800 Dark, and most feature × size × theme combinations |
| 8.1 Capture → Done / Edit, last tool remembered | NOT TESTED beyond steps 3 and 7 above | PASS (keys `N` and `E` checked). Select is also on the main toolbar row |
| 8.2 Editor menu, Export, Library, Find bar, Trash, Flatten | NOT TESTED | PARTIAL, all that ran passed: ☰ menu items listed, theme switch, Export JPEG / WebP / Copy image / Print (opens a temporary PNG in the default viewer; nothing was printed on paper), Library with "Back to image" and Esc, Find bar, delete to system trash without confirm, `Ctrl+Alt+F` then `Ctrl+Z`, re-fit on maximize. Not run: Save as PNG, Quick export, ☰ New capture / Settings / Copy text, Canvas and Align cards |
| 8.3 Evidence session | NOT TESTED | PASS: numbering, Next Test Case, combined image, End opens the folder |
| 8.4 Share via Google Drive (needs a build with OAuth credentials) | NOT TESTED | NOT TESTED (this build has no OAuth credentials; menu items disabled) |
| 8.5 Appearance: overlay, toasts, card, REC badge | NOT TESTED | **FAIL** (D2). Overlay and REC badge looked correct |

### Defects found in v0.4.4

Causes marked "from code" were read in the source and are not proven on the machine.

- **D1 (high) — upgrading over a running Quickshort fails.** The installer stops with
  `Error opening file for writing: C:\Program Files\Quickshort\quickshort.exe`
  (Abort / Retry / Ignore). From code: `packaging/windows/installer.nsi` never closes the
  running app. Workaround: Tray → Quit Quickshort, then Retry. Ignore would leave the old
  executable in place.
- **D2 (high) — card and toast are unreadable.** Over a light background the quick-access
  card and the toast render as a blank white rectangle. Over a dark window with content
  they are see-through: buttons and text underneath overlap the card's own text. Likely
  cause (from code): transparent windows plus a canvas that writes a zero alpha byte
  (`crates/qs-overlay/src/sdf.rs`).
- **D3 (medium) — overlay OCR returns one line.** All line breaks are lost. From code:
  `crates/qs-ocr/src/windows.rs` copies the whole result text instead of joining its lines.
  Copy text inside the editor (3.6) keeps line breaks.
- **D4 (critical, privacy) — Revoke does not revoke.** The shared page and image stay
  reachable. A probe with a dummy key got 404 for `DELETE` on the page URL and 403 for
  `DELETE` on the `.webp` URL. From code: `crates/qs-app/src/share.rs` deletes the page URL
  and treats 404 as success, while `relay/share/worker.js` only routes `DELETE` on the image
  URL. Probably affects every platform.
- **D5 (medium) — Revoke is only offered for a few seconds.** It exists on the card until
  the card closes; no other UI offers it afterwards.
- **D6 (high) — the editor opens an extra console window.** It is titled with the
  `qs-editor.exe` path, and closing it closes the editor at once with no prompt, so unsaved
  edits would be lost. From code: `crates/qs-editor/src/main.rs` lacks
  `windows_subsystem = "windows"`.
- **D7 (low) — `Ctrl+Shift+S` in the editor starts a region capture** although the Save As
  tooltip advertises it; the global hotkey wins.
- **D8 (high, data loss) — Library tags and favourites are saved one change late.** After
  starring and tagging, then closing, the index on disk held the tag but not the star; a
  tag added as the last action was missing. From code: `entry_mut` in
  `crates/qs-editor/src/library.rs` copies the entry into the index before the caller
  changes it. Probably affects every platform.
- **D9 (medium) — the Library footer is pushed off the window.** Any extra row (the tag
  filter chips, or a status line such as "Moved 1 capture to the system Trash") hides
  add tag / Reveal / Move to Trash, even maximized. Refresh clears the status line.
- **D10 (medium) — Quick Styles cannot be reached on a fresh install.** The bar is shown
  only when a saved preset already exists, and the only "Save style" button is inside it
  (`crates/qs-editor/src/view.rs`, `styles.rs`).
- **D11 (low) — 720×600 with the Library open squeezes the side panels** (seen in Dark):
  "BEAUTIFY" and "TRANSFORM" wrap mid-word, transform buttons crowd together, labels and
  the "Last 30 days" chip are cut off. Without the Library, the canvas shrinks to roughly
  a third of the window or less and the Find bar floats over the side panels.

Minor:

- Toast, card and pin windows add a "winit window" button to the taskbar.
- Card messages are truncated; one says "Share again" while the button reads "Revoke".
- A toast can overlap the card; the recording error toast is truncated and brief.
- Viewers opened by Recent Captures or the card's Open pill stay behind other windows.
- Double-clicking a damaged `.qsdoc` shows no error.
- Newly exported files appear in an already loaded Library only after Refresh.
- The app launched from the installer's finish page may run elevated (confirmed in
  run 3, see D14).

### Fixes after run 2 (2026-12-04)

The run log above still describes v0.4.4. The changes below are in the source after that
build. They pass `cargo clippy -D warnings` and `cargo test --workspace` on macOS, and
type-check and lint for `x86_64-pc-windows-msvc`. They were retested on Windows in
[run 3](#run-3--100-preview).

| Defect | Change | What to retest |
|---|---|---|
| D1 | The installer and uninstaller ask to close a running Quickshort; an open editor is never killed | Upgrade over a running app, with and without an editor open. The NSIS script compiles in CI; its prompts have not been seen |
| D2 | Card, toast and recording badge are opaque windows on Windows | Card and toast over light and dark windows |
| D3 | Overlay OCR joins the recognized lines with line breaks | OCR a paragraph and paste it |
| D4 | The client sends `DELETE` to the image URL and keeps the link if that fails; the relay (deployed) also accepts the page URL | Revoke, then reload the page and the image |
| D5 | The tray menu has a "Revoke Shared Link" list | Revoke after the card has closed |
| D6 | The editor is built as a GUI program | No console window next to the editor |
| D7 | `F12` is a second Save As shortcut; `Ctrl+Shift+S` stays with the global capture hotkey | `F12` in the editor |
| D8 | Tags and favourites are written after the change, not before | Star, tag, close, reopen |
| D9 | The Library list leaves room for the footer | Footer with tag chips and a status line |
| D10 | ☰ → "Save current style" creates the first preset, which brings up the Quick Styles bar | Then run UAT.md 3.5 |
| D11 | Partly addressed: the Layers panel folds away below a width of 900 points. The squeezed panels seen with the Library open did not reproduce off the machine | Section 4 sizes, with and without the Library |

The relay change (`relay/share/worker.js`) was deployed on 2026-12-04. Against the live
relay, with throwaway images, a `DELETE` with the right key on the page URL (what v0.4.4
sends) and on the image URL both returned 200, after which the page and the image returned
404; a wrong key returned 403. Installed v0.4.4 apps can therefore revoke from the card
without an update. This was checked with `curl`, not from the app. The minor issues above
are not addressed.

CI on `e2ca8b7` (version 1.0.0, which includes these fixes and newer features) passed:
`verify` run `47353240950` including the Windows `cargo check`, and release preview run
`47353247092`, whose `dist-windows` artifact holds the installer to retest.

### Run 3 — 1.0.0 preview

Test data was a generated image marked as fake (text lines, an e-mail address, a test card
number, a password, a phone number and a QR code) and captures of a test text file.

**Verdict: the v0.4.4 blockers (D1, D2, D4, D8) pass their retest. Do not tag `v1.0.0`
yet:** fix D12 (redacted text is sent to Google Translate) and D13 (no config directory on
Windows) first. Both were changed in source after this run (see
[Fixes after run 3](#fixes-after-run-3)) and pass in [run 4](#run-4--preview-with-the-run-3-fixes).

| Retest | Result |
|---|---|
| D1 upgrade over a running app | PASS: with the editor open the installer asks to close it and Retry does not kill it; then it asks before closing the tray app, and the install completes. Cancel paths and the uninstaller prompts NOT TESTED |
| D2 card, toast, recording badge | PASS for the card over light and dark windows and for a toast over the dark editor. Recording badge NOT TESTED (no ffmpeg) |
| D3 overlay OCR line breaks | PASS: three lines pasted as three lines |
| D4 Revoke | PASS: after Revoke on the card the page and the `.webp` returned 404 |
| D5 tray "Revoke Shared Link" | PASS: listed the link after the card had closed; both URLs returned 404. A link shared by v0.4.4 does not appear in the list |
| D6 console window | PASS |
| D7 `F12` Save As | PASS |
| D8 star and tag persist | PASS: both survive closing and reopening the editor |
| D9 Library footer | PASS with tag chips and a status line, in small and maximized windows |
| D10 Quick Styles (UAT.md 3.5) | FAIL: ☰ → "Save current style" brings up the bar, and favourites and the filter work within the session, but saving fails and nothing survives a restart (D13). The menu item is greyed out while the Select tool is active |
| D11 window sizes | PASS: Dark at about 720×600, 1000×700, 1280×800 and 1600×1000, with and without the Library; Light at about 720×600, with and without the Library. Other Light sizes NOT TESTED |

| New in 1.0.0 | Result |
|---|---|
| Capture loupe | PASS: hint, colour and coordinates shown; `C` copies the colour |
| Selection size badge | PASS |
| Read QR Code | PASS: URL copied |
| Auto-Redact (word level) | PARTIAL: e-mail, card groups and password covered, labels stay readable; the phone number was missed (D15) |
| Translate Text | FAIL (D12). The browser opens with the recognized text filled in |
| Recording trim view, GIF recording | NOT TESTED (ffmpeg is not installed) |

| Left over from run 2 | Result |
|---|---|
| SmartScreen prompt | PASS: "Windows protected your PC" → More info → Run anyway, then UAC |
| Save as PNG, Quick export | PASS |
| ☰ New capture, Settings, Copy text in selection | PASS (Settings shows v1.0.0, Launch at login off; "Copied 3 lines") |
| Canvas card (Trim edges, undo), Align card (Left, undo) | PASS |
| Paint bucket fill and undo, Tolerance value | PASS for a typed value; dragging the value did not change it over RDP (not conclusive) |
| PrintScreen key | NOT TESTED |
| 10. Reboot with Launch at login | NOT TESTED (needs the machine owner's consent) |

#### Defects found in the 1.0.0 preview

- **D12 (high, privacy) — Translate Text sends redacted text.** After Auto-Redact had
  covered the e-mail address, the card number and the password, Translate Text opened
  Google Translate with all three in the text. From code: the OCR scan reads the base image
  without annotations (`crates/qs-editor/src/ocr_hint.rs`, `run_ocr_action` in `app.rs`), so
  Copy text on a redacted area is probably affected too (not tested). Probably affects
  every platform.
- **D13 (high) — no config directory on Windows.** Saving a Quick Style fails with "Could
  not save style: no config directory for this user". The Recent filmstrip showed only the
  three files in the open document's folder while the Library listed the capture folder.
  From code: `styles.rs`, `recovery.rs` and `filmstrip.rs` in `crates/qs-editor` look for
  `HOME` (or an XDG variable), which Windows does not normally set. This also means crash
  recovery copies are probably never written (not tested).
- **D14 (medium) — the installer's finish page starts the app elevated.** The tray process
  started that way looked elevated: a normal process could not read its command line. From
  code: `MUI_FINISHPAGE_RUN` in `packaging/windows/installer.nsi` launches from the
  elevated installer. Quitting from the tray and starting the app again gives a normal
  process.
- **D15 (medium) — Auto-Redact can miss a phone number.** `+84 912 000 111` stayed visible.
  The text sent to Translate read it as `+84 912 OOO 111` (letter O), which is probably why
  the number matcher rejected it. Probably depends on the OCR engine and font.

Minor:

- The "Could not save style" toast carries a green check icon.
- ☰ → New capture freezes the screen with the menu still open.
- From code: Quick export writes `<name>.png` next to the document and replaces an existing
  file without asking.

### Fixes after run 3

The changes below are in `8aee777`. Before the Windows run they passed
`cargo clippy -D warnings` and `cargo test --workspace` on macOS, and `qs-core` and
`qs-editor` type-checked and linted for `x86_64-pc-windows-msvc`. They were retested on
Windows in [run 4](#run-4--preview-with-the-run-3-fixes).

D16 was found while fixing D12 and was not part of run 3:

- **D16 (high, privacy) — after a crop, recognized boxes are shifted.** From code: OCR boxes
  were offset by the crop origin, so on a document cropped away from its top-left corner
  Auto-Redact would cover the wrong place, and Find, Copy text and Smart Move hints were off
  by the same amount.

| Defect | Change | What to retest |
|---|---|---|
| D12 | Translate Text and Copy text leave out words that are under a blur of any mode, an opaque filled shape, an eraser stroke or a Smart Move source, and words cropped or cut out. Pen and highlighter strokes do not count as covering | Auto-Redact, then Translate and Copy text; repeat with a hand-drawn blur and a crop |
| D13 | Windows uses `%APPDATA%` for Quick Styles, `%LOCALAPPDATA%` for recovery copies, and the Pictures folder for the filmstrip | UAT.md 3.5 including a restart; filmstrip with a document outside the capture folder; kill the editor with unsaved edits and reopen |
| D14 | The finish page starts the app through Explorer | Install with "Open Quickshort" ticked; the process must not be elevated |
| D15 | The letter `O` counts as a zero inside phone and card numbers | Auto-Redact on the same sample |
| D16 | Recognized boxes stay in image coordinates whatever the crop | Crop from the top-left, then Auto-Redact and Find |
| Minor | "Could not …" and "unavailable" toasts show the warning icon; ☰ → New capture waits for the menu to close; Quick export picks `<name> (2).png` and so on instead of replacing a file | Save a style in a read-only profile if practical; ☰ → New capture; Quick export twice |

With the macOS OCR engine, a generated sample (full and cropped) gave no e-mail address, card
number, password or phone number in the text after Auto-Redact. Reading QR codes still reads
the base image, so a covered QR code can still be decoded locally.

Two more defects in the image lists were found after run 3. Run 3 did not report either,
and its D9 and D11 passes did not cover them:

- **D17 (medium) — Library rows overlap.** Each row is 92 px high but the next one started
  63 px lower, so thumbnails and text were painted over each other. A long folder path also
  ran over the capture count in narrow windows. Reproduced and fixed on macOS.
- **D18 (high) — the editor crashes on some file names.** The filmstrip and the title row
  cut long names by byte, which panics inside a multi-byte letter (accented names, for
  example). Reproduced on macOS with the filmstrip; fixed in both places.

Retest on Windows: open the Library with several captures at a small and a maximized
window size; open the filmstrip and a narrow window with a long accented file name.

### Run 4 — preview with the run 3 fixes

Test data was the same kind of generated fake image, two copies with long accented file
names, and captures and recordings of test content.

**Verdict: D12–D18 pass their retest. Do not tag `v1.0.0` yet:** with ffmpeg installed,
recording can produce a black video (D21). D19 (an unredacted recovery copy stays on disk)
should be fixed before tagging as well.

| Retest | Result |
|---|---|
| Install over the run 3 preview | PASS: checksum matched, SmartScreen → More info → Run anyway, then UAC |
| D1 installer prompts | PASS: with the editor open the installer asks to close it and Retry, and Cancel aborts; with only the tray app running it says the app will be closed, Cancel keeps it and OK completes. Uninstaller prompts NOT TESTED |
| D2 recording badge | PASS: rounded card with transparent corners, Stop works |
| D12 redacted text | PASS: after Auto-Redact, and after a hand-drawn blur plus a crop, neither Copy text nor the Translate input held the covered or cropped text. Filled shapes, eraser and Smart Move sources NOT TESTED |
| D13 config directories | PASS: a Quick Style saves and survives a restart; after killing the editor the recovery prompt restores the redactions; the filmstrip works with a document outside the capture folder. Favourites NOT TESTED (no right-click from the client) |
| D14 elevation after install | PASS: the app started from the finish page is not elevated |
| D15 phone number | PASS: 10 items, every phone group covered |
| D16 boxes after a crop | PASS: Auto-Redact and Find land on the right words after a crop from the top left |
| D17 Library rows | PASS maximized, mid-size and about 640 px wide. At the minimum size with the Recent filmstrip open, the list has no room for a single row |
| D18 long accented file names | PASS: no crash; long names are cut with "…" |
| Minor: Quick export, ☰ New capture | PASS. The warning icon on "Could not …" toasts NOT TESTED |

| Left over from earlier runs | Result |
|---|---|
| Recording with ffmpeg | **FAIL** (D21). A region that stayed clear of the console window recorded correctly (232×504, 9.4 s, 15 fps) |
| GIF recording | PASS on that clip: the GIF is written next to the mp4 |
| Recording trim view | PASS: moving the start updates the kept duration; the trimmed mp4 (7.3 s) and the GIF (7.4 s, 10 fps) are saved without replacing the existing GIF. Console windows pop up (D20) |
| Region capture → Done card | PASS |
| PrintScreen key | PASS: pressed on the Windows on-screen keyboard; the overlay appeared |
| Light theme sizes | PASS at about 1280×800 and 1000×700, image view and Library. 1600×1000 NOT TESTED |
| "Open" on the recording card | NOT TESTED |
| 10. Reboot with Launch at login | NOT TESTED (needs the machine owner's consent) |

#### Defects found in run 4

Causes marked "from code" were read in the source and are not proven on the machine.

- **D19 (medium, privacy) — a recovery copy made before the first save is never removed.**
  The copy was still there after the document had been saved and the editor closed, and a
  newly generated file with the same name was later offered that stale copy for recovery.
  The copy holds the unredacted base image. From code: `recovery::slot_in` in
  `crates/qs-editor/src/recovery.rs` canonicalizes the path only when the file exists, so the
  slot name differs before and after the first save.
- **D20 (medium) — the trim view pops up console windows.** Every ffmpeg call opens a console
  window titled with the ffmpeg path, which covers the editor. From code:
  `crates/qs-core/src/video.rs` starts ffmpeg without `CREATE_NO_WINDOW`.
- **D21 (high) — the ffmpeg console window is recorded instead of the screen.** Starting a
  recording opens a large black console window over the screen. Where it covered the selected
  region, the saved mp4 was black throughout. The card thumbnail is taken from the first
  frame, so the failure does not show until the file is opened. The GIF step opens a second
  window. From code: `Encoder::spawn` in `crates/qs-app/src/record.rs` has the same cause as
  D20. Closing the console window by hand was not tried.
- **D22 (medium) — Library thumbnails are stretched.** Wide, short captures are squeezed into
  the fixed thumbnail box. From code: `thumb_image` in `crates/qs-editor/src/library.rs` uses
  `image::imageops::thumbnail`, which resizes to the exact size. Probably affects every
  platform.
- **D23 (low) — Library dates are in UTC.** A capture taken on 2026-12-05 at 00:21 (UTC+7)
  is listed as 2026-12-04. From code: `format_date` in `crates/qs-library/src/query.rs`
  works on UTC days. The "Today" filter was not checked.

Minor:

- The region action bar covers the status toast.
- Once, a small empty window titled "quickshort" flashed before the capture overlay. It did
  not reproduce and may be RDP lag.

### Fixes after run 4

The changes below are in `9f7bbb4`. Before the Windows run they passed
`cargo clippy -D warnings`, `cargo test --workspace` and the ignored ffmpeg round trip on
macOS, and release preview run `47466125064` built the Windows installer. The minor issues
from run 4 are not addressed. Windows results are in [run 5](#run-5--preview-with-the-run-4-fixes).

| Defect | Change | What to retest |
|---|---|---|
| D19 | The recovery slot is the same before and after the first save. Any recovery copy older than 7 days is now deleted when a document opens, which also removes copies left behind by earlier builds | Open a new image, wait 20 s with unsaved edits, save, close: `%LOCALAPPDATA%\quickshort\editor` holds no copy |
| D20, D21 | ffmpeg is started with `CREATE_NO_WINDOW`; so is the `cmd` that opens the Print preview (its console was not observed in run 4) | Record a large region and play the mp4; record with GIF; use the trim view; Print. No console window may appear |
| D22 | Library thumbnails keep the aspect ratio | Library with wide and tall captures |
| D23 | Library dates and the date filters use the system time zone (adds the `jiff` crate to `qs-library`) | A capture taken shortly after local midnight shows today's date and is listed under "Today" |

### Run 5 — preview with the run 4 fixes

Test data was generated fake content and captures of test content.

**Verdict: D19–D23 pass their retest. Two new defects were found: D24 (medium) and D25
(low). Step 10 (reboot) was not run.**

| Retest | Result |
|---|---|
| Install over the run 4 preview | PASS: checksum matched, SmartScreen appeared as expected for the unsigned installer; the new binaries are in place and the tray app runs without elevation |
| D19 recovery copy | PASS: with an unsaved edit on a document that had never been saved, `%LOCALAPPDATA%\quickshort\editor` held one copy; after Save and close it held none. The 7-day cleanup was tested in [run 6](#run-6--preview-with-the-run-5-fixes): PASS |
| D21 recording a large region | PASS: no console window was seen while recording or after Stop. The mp4 files (14.2 s and 8.3 s, 1926×1086, 15 fps) show the recorded screen, not black frames |
| D21 recording with GIF on | PASS: an 8.3 s GIF (960×270, 10 fps) was saved next to the mp4 and no console window was seen. It worked only after the tray app was restarted (D24) |
| D20 trim view | PASS: moving the start updates the kept duration; the trimmed mp4 (6.2 s) and the GIF (6.2 s, 10 fps) are saved; no console window was seen |
| D20 Print | PASS: the temporary PNG opens in the default image viewer; no console window was seen. Nothing was printed on paper |
| D22 Library thumbnails | PASS: wide captures (614×173, 525×67), a 791×650 capture and a portrait capture (345×1262) keep their aspect ratio |
| D23 Library dates | PASS: the capture taken on 2026-12-05 at 00:21 (UTC+7), listed as 2026-12-04 in run 4, now shows 2026-12-05 and is the only entry under "Today" |

Console windows were checked with screenshots, so a window that only flashed between two of
them could have been missed.

#### Defects found in run 5

Causes marked "from code" were read in the source.

- **D24 (medium) — settings changed from the editor do not reach the running tray app.**
  "Also save recordings as GIF" was turned on in the Settings window opened from the editor's
  ☰ menu. The config file was updated, but later recordings produced no GIF and no "+ GIF" in
  the notification. After the tray app was restarted, the same setting produced a GIF. From
  code: that window is a separate process (`quickshort --settings`) that only writes the config
  file, and the tray app reloads only the theme and accent color from it
  (`refresh_appearance` in `crates/qs-app/src/config.rs`). Other settings the tray app reads
  are probably affected too, on every platform; only the GIF setting was observed.
- **D25 (low) — the "Recording saved" notification cuts off its text.** With
  "Recording saved <file>.mp4 + GIF", the text runs past the right edge of the card after
  "+ G". A "GIF failed" message, which uses the same place, would likely be unreadable. The
  cause was not investigated.

### Fixes after run 5

The changes below are in `0182d2e`. They passed `cargo clippy -D warnings` and
`cargo test --workspace` on macOS and the Linux CI job, and release preview run `47509966625`
built the Windows installer. Both pass their retest on Windows, see
[Run 6](#run-6--preview-with-the-run-5-fixes).

| Defect | Change | What to retest |
|---|---|---|
| D24 | The tray app reloads the whole config file when another Quickshort process saves it, not only the theme and accent color. It checks about once a second and again before a capture and before opening Settings, and registers the hotkeys again if they changed | With the tray app running, open Settings from the editor's ☰ menu. Turn on "Also save recordings as GIF", then record without restarting: a GIF is saved. Change the capture hotkey there: the new one works and the tray menu shows it |
| D25 | A long notification on the card wraps onto a second line and ends with an ellipsis if it still does not fit. Checked by rendering the card offscreen on macOS | Record with GIF on: "+ GIF" is fully visible |

### Run 6 — preview with the run 5 fixes

Test data was generated fake content. Only D24 and D25 were retested.

**Verdict: D24 and D25 pass their retest, and so does the 7-day recovery cleanup left over
from D19. No new defects were found. Step 10 (reboot) was not run.**

| Retest | Result |
|---|---|
| Install over the run 5 preview | PASS: the SHA256 computed on the Windows machine matched the one built by CI; SmartScreen and the elevation prompt appeared as expected for the unsigned installer; the installer closed the running tray app and offered to start it again |
| D25 notification text | PASS: "Recording saved quickshort-<id>.mp4 + GIF" wraps onto two lines and is fully visible |
| D24 setting reaches the tray app | PASS: "Also save recordings as GIF" was turned on in the Settings window opened from the editor's ☰ menu. The next recording, without restarting the tray app, produced an mp4 (10.87 s, 896×150, 15 fps) and a GIF (10.90 s, 896×150, 10 fps) |
| D24 hotkey change | PASS: the capture hotkey was changed to Ctrl+Shift+D in the same Settings window. The new chord opened the region overlay, and the tray menu showed "Capture Region Ctrl+Shift+D" |

The test machine's settings were set back afterwards (capture hotkey Ctrl+Shift+S, GIF off).

The 7-day cleanup of recovery copies (D19) was tested separately, with two placeholder files
in `%LOCALAPPDATA%\quickshort\editor` (the folder was empty before): one with a modification
time 10 days back and one fresh, both with fake content. After the editor opened a document the
old one was gone and the fresh one was still there. Both were removed afterwards.

Not run: step 10 (reboot) and everything else in the script. Console windows and overlays were checked with screenshots only. When text was
typed over RDP some characters were repeated or altered; this comes from the remote session,
not from the product.

One edge noticed while testing, not changed: the standalone Settings window does not suspend
the tray app's global hotkeys while its hotkey recorder is open, so pressing a chord that is
already registered there may trigger a capture instead of being recorded.

### Script and spec drift

- Step 6 of this script listed an Edit pill; the card has none (click the thumbnail). Fixed above.
- UAT.md 3.8 describes a delete confirmation dialog, 8.2 says there is none, and the build
  has none.
- UAT.md 3.1 and 4 mention Library and theme pills in the status bar; both actions are in
  `Ctrl+L` / the ☰ menu.
