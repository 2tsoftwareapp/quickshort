<div align="center">

# Quickshort

**Region screenshots with annotations and OCR — native Rust, all the way down.**

<a href="https://2tsoftwareapp.github.io/quickshort/assets/demo.mp4"><img src="docs/assets/demo-poster.jpg" width="720" alt="Watch the Quickshort demo video (52 s)"></a>

[▶ Watch the 52-second demo](https://2tsoftwareapp.github.io/quickshort/assets/demo.mp4)

[![Release](https://img.shields.io/github/v/release/2tsoftwareapp/quickshort?include_prereleases&label=release)](https://github.com/2tsoftwareapp/quickshort/releases)
[![Build](https://github.com/2tsoftwareapp/quickshort/actions/workflows/release.yml/badge.svg)](https://github.com/2tsoftwareapp/quickshort/actions/workflows/release.yml)
[![License](https://img.shields.io/badge/license-MIT-blue)](LICENSE)
![Platform](https://img.shields.io/badge/platform-macOS%20%C2%B7%20Linux%20%C2%B7%20Windows-blue)

[Features](#features) · [Install](#install) · [Usage](#usage) · [Architecture](#architecture) · [Development](#development) · [Privacy](#privacy)

</div>

Capture, quick look, optional edit. Press the hotkey, drag a region (even
across monitors), mark it up on the overlay and press **Done**: the PNG is
saved and copied to your clipboard. **Edit** reopens it in the editor with
every annotation still a live layer. No Electron, no runtime, no model
downloads.

## Features

| Area | What you get |
|---|---|
| **Capture** | Region or whole screen, across monitors, at native pixels (Retina and mixed DPI). Pixel loupe with `#RRGGBB`; `C` copies the colour |
| **Scrolling capture** | `⌘G` stitches frames into one tall image while you scroll |
| **Screen recording** | `⌘R` records a region to mp4 (optional GIF copy); **Trim** cuts a new clip and keeps the original. Needs `ffmpeg` |
| **Markup** | Rect, arrow, numbered steps, text (Vietnamese IME), blur, pen, ellipse, highlight. Objects stay editable, with undo/redo |
| **Editor** | `.qsdoc` documents with layers, Inspector, Library, OCR search, PNG/JPEG/WebP export and Print |
| **OCR** | Vision (macOS), `Windows.Media.Ocr` (Windows), Tesseract (Linux, script auto-detection) |
| **Auto-Redact** | Blacks out emails, IPs, API keys, tokens, passwords, phone and card numbers, keeping their labels readable |
| **Sharing** | Uploads WebP to a Cloudflare Worker and copies an unguessable URL, kept 30 days after its last view. No account |
| **Extras** | QR code reading, Translate Text (opens Google Translate), pin on top, gradient backdrop with shadow |
| **Evidence sessions** | For manual testers: each Done saves `TC-001_01.png`, `TC-001_02.png`…; *Next Test Case* stitches them into `TC-001_all.png` |
| **Desktop** | Tray app, global hotkey, launch at login, native notifications, rebindable keys, signed auto-updates (ed25519), one-shot CLI |

## Install

| OS | Quickest way |
|---|---|
| macOS 14+ | `brew tap 2tsoftwareapp/tap && brew install --cask quickshort` |
| Flatpak | `flatpak install flathub com.truongsoftware.quickshort` |
| Arch / Manjaro | `yay -S quickshort-bin` |
| Debian / Ubuntu | `sudo apt install ./quickshort_amd64.deb` |
| Other Linux | `Quickshort-Linux.AppImage`, then `chmod +x` and run |
| Windows | `Quickshort-Windows-Setup.exe` |

Downloads are on [Releases](https://github.com/2tsoftwareapp/quickshort/releases).

<details>
<summary><b>macOS notes</b></summary>

- You can also open `Quickshort-v*-macos.dmg` and drag the app into Applications.
- Production builds are Developer ID signed and notarized, so only the normal first-launch confirmation appears.
- Grant **Screen Recording** (capture) and **Accessibility** (global hotkey) in System Settings → Privacy & Security.
- Updates are checked daily: tray menu → **Check for Updates…**, or `brew upgrade --cask quickshort`.
- `brew install ffmpeg` enables recording. Without it, Record shows an error toast and everything else works.

</details>

<details>
<summary><b>Linux notes</b></summary>

- **Flatpak** bundles tesseract, ffmpeg and wl-copy. The Wayland hotkey uses the KDE GlobalShortcuts portal.
- **AppImage** bundles the tray dependencies.
- **`.deb`** installs to `/usr/bin` with a desktop entry and pulls `ffmpeg` via Recommends. From v0.4.0, install the new `.deb` the same way so APT adds the editor's dependencies.
- **From source:** `./install.sh` installs Debian/Ubuntu dependencies (extra OCR languages via `QS_OCR_LANGS`), builds to `~/.local/bin` and registers a GNOME shortcut (`Ctrl+Alt+Q`). On KDE, sway, Hyprland and portal desktops the app registers its own hotkey; elsewhere, bind `quickshort --capture`.

</details>

<details>
<summary><b>Windows notes</b></summary>

The installer adds a Start Menu shortcut and an uninstaller. It is unsigned, so
SmartScreen may warn (**More info → Run anyway**). Run `winget install ffmpeg`
for recording.

</details>

<details>
<summary><b>Install with an AI agent</b></summary>

Paste this into your agent (Claude Code, Cursor, Devin…):

```text
Install Quickshort (github.com/2tsoftwareapp/quickshort) on this machine.
Pick the right channel for my OS and install it:

- macOS: download the latest Quickshort-v*-macos.dmg from GitHub Releases,
  mount it, copy Quickshort.app to /Applications. Or
  `brew tap 2tsoftwareapp/tap && brew install --cask quickshort`.
  Production builds are signed and notarized — remind me to grant Screen
  Recording and Accessibility permissions in System Settings.
- Debian/Ubuntu: download quickshort_amd64.deb and `sudo apt install ./…`.
- Other Linux: `flatpak install flathub com.truongsoftware.quickshort`,
  or the Quickshort-Linux.AppImage (chmod +x). Make sure tesseract-ocr
  (+ my language packs), wl-clipboard, ffmpeg and libnotify are installed.
- Arch: `yay -S quickshort-bin`.
- Windows: download Quickshort-Windows-Setup.exe and run it. Unsigned —
  SmartScreen → More info → Run anyway.

When done, verify the install (`quickshort --version` or launch the tray
app) and tell me the capture hotkey (Cmd/Ctrl+Shift+S, or PrintScreen on
Windows).
```

</details>

## Usage

```bash
quickshort                              # resident tray app (default)
quickshort --capture                    # one-shot: select -> action -> exit
quickshort --capture --delay 2          # wait first (menus, tooltips)
quickshort --capture --out ~/shots/a.png
quickshort --capture-full               # save the whole screen, no selection
```

Files are saved to `~/Pictures/quickshort/quickshort-<ts>.png`.

### Shortcuts

| Context | Shortcut | Action |
|---|---|---|
| Anywhere | `⌘⇧S` macOS/Linux · `PrintScreen` Windows | Start a selection |
| Anywhere | `⌘⇧F` (`hotkey_full`) | Save the whole screen — no overlay |
| Selection made | `Esc` | Cancel |
| Selection made | `Enter` or `⌘C` | Done — copy to clipboard and save |
| Selection made | `R` `A` `N` `T` `B` · `V` `P` `O` `H` | Rect, Arrow, Step, Text, Blur · Select, Pen, Ellipse, Highlight |
| Selection made | `E` or `⌘E` | Open in the editor, annotations still editable |
| Selection made | `⌘S` / `⌘T` / `⌘K` | Save only / OCR / share link → clipboard |
| Selection made | `⌘G` / `⌘R` | Scrolling capture / record region to mp4 |
| Selection made | `⌘Z` / `⌘⇧Z` | Undo / redo an edit |
| Block selected | `Delete` / `⌫` / `Esc` | Remove block / deselect |
| Text draft | `Enter` / `Esc` | Commit / discard |
| Text draft | `⌘A`, `⇧`+arrows, `←→`, `⌫`/`⌦` | Select, move caret, delete |

All action keys are rebindable. The toolbar docks to whichever edge of the
region has room; **⋯** opens Select, Pen, Ellipse, Highlight, Scroll, Record,
OCR and Share.

<details>
<summary><b>Configuration</b> (<code>~/.config/quickshort/config.toml</code>)</summary>

```toml
hotkey = "Ctrl+Alt+S"           # "PrintScreen" is the Windows default —
                               # falls back to Ctrl+Shift+S if the shell owns it
hotkey_full = "Ctrl+Alt+F"          # whole-screen chord; "" disables
# save_dir = "~/Pictures/quickshort"
launch_at_login = false
auto_update = true
recent_max = 8                 # entries in the tray menu
accent = "blue"                # blue/purple/pink/orange/green/gray
copy_after_save = true         # also put the PNG on the clipboard
record_gif = false             # also save each screen recording as a GIF
record_fps = 15                # 15/24/30/60 — 60 uses a hardware encoder
                               # when one actually works on the machine
record_quality = "balanced"    # small/balanced/high → x264 crf 28/23/18
record_size = "native"         # native/1080p/720p — downscale cap, aspect kept
theme = "light"                # light/dark
ocr_lang = "auto"              # Linux tesseract: detect the script,
                               # or pin e.g. "eng+jpn"
keep_days = 0                  # auto-delete captures older than N days
key_save = "s"                 # overlay ⌘+key actions
key_copy = "c"                 # Done: copy + save (Enter does the same)
key_ocr = "t"
key_share = "k"
key_scroll = "g"               # scrolling capture
key_record = "r"               # screen recording (needs ffmpeg)
key_undo = "z"                 # ⌘z undo, ⌘⇧z redo
key_edit = "e"                 # open the capture in the editor
popup_pos = "top-right"        # toast/card/REC dock corner
```

</details>

## Architecture

```mermaid
flowchart LR
  A[Capture every monitor] --> B[Dimmed overlay per monitor]
  B --> C[Selection in global coordinates]
  C --> D[Map by origin and DPI scale]
  D --> E[Stitch crops on a worker]
```

<details>
<summary><b>Crates</b></summary>

| Crate | Role |
|---|---|
| `qs-core` | geometry + stitching, pure |
| `qs-capture` | per-OS backends behind `ScreenCapture` |
| `qs-overlay` | winit + softbuffer, SDF-drawn toolbar, annotation layers, embedded Inter text |
| `qs-ocr` | native text extraction, line + word geometry |
| `qs-doc` | `.qsdoc` vector document schema |
| `qs-edit` | headless editing engine, undo history |
| `qs-library` | capture album storage + provenance |
| `qs-icons` | embedded icon assets |
| `qs-render` | rasterization and effects (`tiny-skia`) |
| `qs-editor` | annotation editor (`eframe`/`egui`) |
| `qs-theme` | shared palette, accent, radius, type and spacing tokens |
| `qs-app` | CLI + resident tray app, toasts, evidence sessions, share/Drive, updates |

</details>

<details>
<summary><b>Capture backends</b></summary>

| Platform | Backend chain (best first) |
|---|---|
| macOS 14+ | `SCScreenshotManager` per-display one-shot at framebuffer pixels |
| Windows | GDI BitBlt per monitor, `PER_MONITOR_AWARE_V2` |
| GNOME Wayland | `org.gnome.Mutter.ScreenCast` → PipeWire shm frames, in-process |
| Hyprland | `zwlr_screencopy_manager_v1` in-process → `grim`+`hyprctl` |
| Other wlroots (Sway, Niri, River, labwc…) | `zwlr_screencopy_manager_v1` in-process — no dialog |
| Other Wayland (KDE…) | `org.freedesktop.portal.ScreenCast` → PipeWire |
| X11 | RandR layout + `GetImage` |

Each Wayland session gets an ordered chain; cheap protocol probes drop
backends that can't run, and a grab failure swaps in the next one. On GNOME
there is no portal dialog and no subprocess — mutter's private ScreenCast
API feeds PipeWire shared-memory frames, one connection multiplexing all
monitors. wlroots compositors expose `zwlr_screencopy` themselves, so
capture is likewise instant and dialog-free. The portal is the last
resort: one consent dialog, and on `persist_mode` portals (KDE 5.24+) a
stored restore token makes later captures dialog-free.
`QS_CAPTURE=portal|mutter|hyprland|wlr|x11` forces a chain.

OCR on Linux runs the system `tesseract` binary: `auto` mode runs an OSD
pass to pick the script's language packs (missing packs fail loud with the
exact `apt` package to install), and CJK output gets its artificial word
spacing collapsed. Wayland capture pokes a 1x1 XWayland window mid-screen
because mutter only produces frames on damage; MemFd/DmaBuf buffers are
mmap'ed directly.

</details>

## Development

```bash
cargo test                                       # unit tests
cargo test -p qs-capture -- --ignored            # real capture (needs Wayland/macOS)
cargo run -p qs-app                              # resident app
cargo run -p qs-app -- --capture                 # one-shot
QUICKSHORT_LOG=debug cargo run -p qs-app         # trace routing, IPC, etc.
```

<details>
<summary><b>Releasing</b></summary>

`packaging/macos/release.sh` builds (universal when both rustup targets
exist), bundles `Quickshort.app`, signs it and writes zip, dmg and sha256 to
`dist/`. CI builds are Developer ID signed, notarized and stapled; local
builds can use a self-signed or ad-hoc identity without notary credentials.
Tagging `v*` runs the workflow and drafts a GitHub Release, and the publish
job signs every asset with ed25519 when `QS_ED25519_KEY` is set.

</details>

## Privacy

Captures, OCR and settings stay on your machine. No analytics, no accounts.
Outbound traffic is limited to:

- a share upload you trigger (kept 30 days after its last view on a Cloudflare Worker, or your own Drive)
- recognized text you open in Google Translate (your browser sends it)
- an opt-in bug report (a public GitHub issue)
- a daily release check

Full policy: [docs/privacy.html](docs/privacy.html) ·
[site](https://2tsoftwareapp.github.io/quickshort/privacy.html).

## Known limits

- Mutter inhibits screencast while the screen is locked
- Wayland needs one overlay window per monitor (no global window
  positioning); pointer grab carries the selection across monitors
- No global-hotkey API on Wayland — the app registers through the
  compositor (gsettings, swaymsg, hyprctl, probed GlobalShortcuts portal);
  elsewhere bind `quickshort --capture` yourself. The tray needs an
  AppIndicator extension on GNOME
- Upgrading from a pre-Developer-ID self-signed macOS build can require
  re-granting Screen Recording and Accessibility once because macOS treats
  the new signing identity differently; later Developer ID updates keep the
  same stable identity

## Support

Free and open source, built in spare time. If Quickshort saves you time:

- **[GitHub Sponsors](https://github.com/sponsors/2tsoftwareapp)** — international, zero fees on personal sponsorships
- **VietQR** — MB Bank `0969069035` · ĐÀO QUANG TRƯỞNG (scan with any VN banking app)
