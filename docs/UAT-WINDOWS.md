# Windows UAT Script — smoke test for v1.0.0

A linear checklist to execute on a real Windows machine (10/11). Each step has an
**action**, an **expected** result, and the **evidence** to capture. Goal: enough
evidence to tag `v1.0.0`, or a concrete blocker list. Estimated duration ~30 minutes.

## 0. Preparation

- [ ] Identify the installed version (if any): Settings → Apps → Quickshort, or
  `C:\Program Files\Quickshort` (the installer writes to Program Files) — record the old version.
- [ ] Download the latest installer:

```powershell
Invoke-WebRequest -Uri "https://github.com/2tsoftwareapp/quickshort/releases/download/v0.4.3/Quickshort-Windows-Setup.exe" -OutFile "$env:USERPROFILE\Downloads\Quickshort-Windows-Setup.exe"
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
3. Click the tray icon → menu shows: Capture, Fullscreen, Recent Captures, Settings,
   Check for Updates, Quit.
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
   - The quick-access card appears with a thumbnail (Copy/Open/Share)
   - The image is on the clipboard — pasting into Notepad/Word works
8. **Evidence**: the PNG on disk + a screenshot of the card.

## 4. Fullscreen capture

1. Press **Ctrl+Shift+F**.
2. **Expected**: a full-screen image is saved straight to the captures folder, no overlay.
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
2. **Expected**: the card shows Copy / Save / Share / Pin / Edit pills; feedback for a click appears as a toast, nothing lingers in the screen corner.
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
