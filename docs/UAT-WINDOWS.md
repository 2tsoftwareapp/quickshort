# Windows UAT Script — smoke test for v1.0.0

Current candidate: **v1.0.0 preview** (commit `e2ca8b7`, not yet published). It has not
been run on Windows; the [run log](#run-log) at the end describes v0.4.4 and earlier.

A linear checklist to execute on a real Windows machine (10/11). Each step has an
**action**, an **expected** result, and the **evidence** to capture. Goal: enough
evidence to tag `v1.0.0`, or a concrete blocker list. Estimated duration ~30 minutes.

## 0. Preparation

- [ ] Identify the installed version (if any): Settings → Apps → Quickshort, or
  `C:\Program Files\Quickshort` (the installer writes to Program Files) — record the old version.
- [ ] Get the candidate installer. v1.0.0 is not a GitHub release yet, so take the
  `dist-windows` artifact of release run `47353247092` and check it against the
  bundled `.sha256` file:

```powershell
gh run download 47353247092 --repo 2tsoftwareapp/quickshort --name dist-windows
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
- Unconfirmed: the app launched from the installer's finish page may run elevated.

### Fixes after run 2 (2026-12-04) — not yet retested on Windows

The run log above still describes v0.4.4. The changes below are in the source after that
build. They pass `cargo clippy -D warnings` and `cargo test --workspace` on macOS, and
type-check and lint for `x86_64-pc-windows-msvc`. **None has been run on Windows**, so no
item above changes to PASS until a new build is tested.

| Defect | Change | Retest on Windows |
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

### Script and spec drift

- Step 6 of this script listed an Edit pill; the card has none (click the thumbnail). Fixed above.
- UAT.md 3.8 describes a delete confirmation dialog, 8.2 says there is none, and the build
  has none.
- UAT.md 3.1 and 4 mention Library and theme pills in the status bar; both actions are in
  `Ctrl+L` / the ☰ menu.
