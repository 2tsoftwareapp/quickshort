//! Post-selection action dispatch — shared by the one-shot CLI path and the
//! resident tray app.

use anyhow::{Context, Result};
use image::RgbaImage;
use qs_overlay::{Action, Annotation};
use std::path::{Path, PathBuf};

use crate::config::Config;

/// Where a `Save` lands: an explicit output file (`--out`) or the default
/// screenshots dir with an auto-generated timestamped name.
#[derive(Clone)]
pub enum SaveTarget {
    File(PathBuf),
    Dir(PathBuf),
}

/// What an action produced — the resident app mirrors this into its toast.
#[derive(Debug)]
pub enum Outcome {
    Saved(PathBuf),
    /// flattened PNG + its editable `.qsdoc` sibling — open the editor
    Edited(PathBuf, PathBuf),
    /// Done: on the clipboard, and saved like a Save (None if the write
    /// failed — the clipboard copy still stands)
    Copied(Option<PathBuf>),
    /// public URL of the shared file + where it was saved locally
    Shared(crate::share::SharedLink, PathBuf),
    /// Safe Share found sensitive data: the saved file plus the hits —
    /// the UI asks the user before the image leaves the machine
    SensitiveShare(PathBuf, Vec<crate::safe_share::Hit>),
    /// chars of extracted text put on the clipboard
    TextCopied(usize),
    /// OCR ran but found no text
    NoText,
}

/// `dispatch` output: the outcome plus the image it was produced from —
/// the resident app's post-capture UI (the quick-access
/// card fallback) needs the pixels for its thumbnail, the selection for
/// the fly-in animation, and follow-up actions (copy/save/share/pin).
pub struct Dispatch {
    pub outcome: Outcome,
    pub img: RgbaImage,
    /// the clipboard copy this outcome implies did not happen. Not an error:
    /// the file or the share link exists all the same
    pub copy_failed: bool,
}

/// Per-call inputs for [`dispatch`] — named because there are ten of them.
pub struct DispatchArgs<'a> {
    pub frames: Vec<qs_core::CapturedFrame>,
    pub sel: qs_core::Rect,
    pub action: Action,
    pub annots: &'a [Annotation],
    pub target: &'a SaveTarget,
    /// on Linux/Wayland the clipboard dies with its owner — the one-shot
    /// binary must block (`true`); the resident app stays alive (`false`)
    pub wait_clipboard: bool,
    pub share: Option<std::sync::Arc<crate::share::ShareManager>>,
    pub copy_after_save: bool,
    pub ocr_lang: &'a str,
    /// What produced this image, recorded in the library index. Only assets
    /// that land in a capture folder are indexed — shared copies and editor
    /// cache PNGs are not.
    pub provenance: qs_library::Provenance,
}

type StitchOutput = Option<(RgbaImage, f64)>;

fn join_stitch_worker(handle: std::thread::JoinHandle<StitchOutput>) -> Result<StitchOutput> {
    handle
        .join()
        .map_err(|_| anyhow::anyhow!("stitch worker panicked"))
}

/// Stitch the selection, bake annotations, run the action.
pub fn dispatch(args: DispatchArgs) -> Result<Dispatch> {
    let DispatchArgs {
        frames,
        sel,
        action,
        annots,
        target,
        wait_clipboard,
        share,
        copy_after_save,
        ocr_lang,
        provenance,
    } = args;
    log::info!("dispatch {action:?}");
    let img = join_stitch_worker(std::thread::spawn(move || qs_core::stitch(&frames, sel)))?;
    let Some((mut img, scale)) = img else {
        anyhow::bail!("selection {sel:?} covers no monitor");
    };
    // the editor wants the clean base under its editable objects
    let base = (action == Action::Edit).then(|| img.clone());
    qs_overlay::annotate_image(&mut img, sel, annots, scale);

    let mut copy_failed = false;
    let outcome = match action {
        Action::Save => {
            let p = save(&img, target)?;
            if copy_after_save {
                log::info!("copy_after_save (clipboard only — album uses Save above)");
                copy_failed = !copy_image_to_clipboard(&img, wait_clipboard);
            }
            Outcome::Saved(p)
        }
        Action::Share => {
            let sm = share.context("link sharing needs the resident app")?;
            // shared files live in their own subdir so they don't spam
            // Recent Captures; the URL's token path is what keeps them
            // private
            let base = match target {
                SaveTarget::Dir(d) => d.clone(),
                SaveTarget::File(p) => p.parent().unwrap_or_else(|| Path::new(".")).to_path_buf(),
            };
            let dir = base.join("shared");
            std::fs::create_dir_all(&dir)?;
            let name = format!("quickshort-{}-{}.png", unix_ts()?, rand_hex()?);
            let p = dir.join(name);
            save(&img, &SaveTarget::File(p.clone()))?;
            let hits = crate::safe_share::scan(&img, ocr_lang);
            if !hits.is_empty() {
                return Ok(Dispatch {
                    outcome: Outcome::SensitiveShare(p, hits),
                    img,
                    copy_failed,
                });
            }
            let link = sm.share(&img)?;
            copy_failed = !copy_text_to_clipboard(&link.url, wait_clipboard);
            Outcome::Shared(link, p)
        }
        Action::Copy => {
            // the same file a Save writes, so no capture lives only in
            // memory, then the clipboard
            let saved = save(&img, target)
                .map_err(|e| log::warn!("copy: save failed: {e:#}"))
                .ok();
            copy_failed = !copy_image_to_clipboard(&img, wait_clipboard);
            Outcome::Copied(saved)
        }
        Action::Edit => {
            // the flattened PNG lands like a normal Save (recents, actions card,
            // other apps); the `.qsdoc` beside it keeps every annotation
            // editable — the editor saves both back
            let base = base.context("edit dispatch missing its clean base image")?;
            let p = save(&img, target)?;
            let doc = crate::to_doc::from_overlay(base.width(), base.height(), scale, sel, annots);
            let dp = qs_doc::qsdoc::sibling_path(&p);
            let thumb = qs_doc::qsdoc::make_thumb(&img);
            qs_doc::qsdoc::write(&dp, &doc, &base, Some(&thumb))?;
            Outcome::Edited(p, dp)
        }
        Action::Scroll | Action::Record => {
            // the caller handles it — these need a live capture session /
            // stream and a stop channel, neither of which dispatch owns
            anyhow::bail!("{action:?} is driven by host/main, not dispatch")
        }
        Action::Ocr => {
            let t = qs_ocr::extract_text(&img, ocr_lang)?;
            if t.is_empty() {
                Outcome::NoText
            } else {
                let n = t.chars().count();
                copy_failed = !copy_text_to_clipboard(&t, wait_clipboard);
                log::info!("read {n} chars of text");
                Outcome::TextCopied(n)
            }
        }
    };
    if let SaveTarget::Dir(dir) = target {
        match &outcome {
            Outcome::Saved(p) | Outcome::Edited(p, _) | Outcome::Copied(Some(p)) => {
                record_saved(dir, p, provenance)
            }
            _ => {}
        }
    }
    Ok(Dispatch { outcome, img, copy_failed })
}

/// Record a capture in the library index.
///
/// Best effort by design: the capture itself already succeeded and its file is
/// on disk, so an index write must never turn a successful capture into a
/// reported failure.
pub fn record_saved(dir: &Path, path: &Path, provenance: qs_library::Provenance) {
    if let Err(e) = qs_library::record_capture(dir, path, provenance) {
        log::warn!("library index: {e:#}");
    }
}

/// Provenance for a capture triggered right now: the mode the caller knows plus
/// the frontmost app, read while still on the thread that can ask the window
/// server.
pub fn provenance_now(mode: qs_library::CaptureMode) -> qs_library::Provenance {
    qs_library::Provenance {
        mode,
        source_app: crate::frontmost::frontmost_app_name(),
    }
}

fn save(img: &RgbaImage, target: &SaveTarget) -> Result<PathBuf> {
    let mut path = match target {
        SaveTarget::File(p) => p.clone(),
        SaveTarget::Dir(dir) => {
            std::fs::create_dir_all(dir)?;
            dir.join(format!("quickshort-{}.png", unix_ts()?))
        }
    };
    // the timestamp name is second-granularity — two quick saves (e.g.
    // the fullscreen hotkey pressed twice) must not overwrite each other
    if matches!(target, SaveTarget::Dir(_)) && path.exists() {
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        for n in 1..1000u32 {
            let alt = path.with_file_name(format!("{stem}-{n}.png"));
            if !alt.exists() {
                path = alt;
                break;
            }
        }
    }
    img.save(&path)
        .with_context(|| format!("save {}", path.display()))?;
    log::info!("saved {}", path.display());
    Ok(path)
}

fn unix_ts() -> Result<u64> {
    Ok(std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs())
}

/// 48-bit hex — the unguessable suffix of a shared file's public name.
fn rand_hex() -> Result<String> {
    let mut b = [0u8; 6];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("os entropy: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Newest-first listing of the captures and recordings in `dir`, capped at `n` — the tray's
/// "Recent Captures" menu reads this.
pub fn recent_captures(dir: &Path, n: usize) -> Vec<PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| is_recent(p))
                .collect()
        })
        .unwrap_or_default();
    v.sort_by_key(|p| std::cmp::Reverse(std::fs::metadata(p).and_then(|m| m.modified()).ok()));
    v.truncate(n);
    v
}

fn is_recent(p: &Path) -> bool {
    let ours = p
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with("quickshort-"));
    match p.extension().and_then(|x| x.to_str()) {
        Some("png" | "mp4") => ours,
        // a GIF made next to its recording would list the same take twice
        Some("gif") => ours && !p.with_extension("mp4").exists(),
        _ => false,
    }
}

pub fn is_video(p: &Path) -> bool {
    p.extension().is_some_and(|x| x == "mp4" || x == "gif")
}

/// Share a saved capture, with the same sensitive-data gate as the overlay's
/// Share: the host shows the dialog for a `SensitiveShare`.
#[cfg(target_os = "linux")]
pub fn share_file(
    path: PathBuf,
    sm: &crate::share::ShareManager,
    ocr_lang: &str,
) -> Result<Dispatch> {
    let img = image::open(&path)
        .with_context(|| format!("reading {}", path.display()))?
        .to_rgba8();
    let hits = crate::safe_share::scan(&img, ocr_lang);
    if !hits.is_empty() {
        let outcome = Outcome::SensitiveShare(path, hits);
        return Ok(Dispatch { outcome, img, copy_failed: false });
    }
    let link = sm.share(&img)?;
    let copy_failed = !copy_text_to_clipboard(&link.url, false);
    Ok(Dispatch { outcome: Outcome::Shared(link, path), img, copy_failed })
}

/// Write a beautified copy beside `path` and put it on the clipboard. The
/// original stays. Returns the new file and whether the copy happened.
#[cfg(target_os = "linux")]
pub fn beautify_file(path: &Path) -> Result<(PathBuf, bool)> {
    let img = image::open(path)
        .with_context(|| format!("reading {}", path.display()))?
        .to_rgba8();
    let out = qs_core::beautify(&img);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("quickshort");
    let dest = path.with_file_name(format!("{stem}-beautified.png"));
    let dest = save(&out, &SaveTarget::File(dest))?;
    let copied = copy_image_to_clipboard(&out, false);
    Ok((dest, copied))
}

/// (count, total bytes) of the top-level `quickshort-*.png` captures in
/// `dir` — the Storage page reads this; `shared/` is a subdir so it's
/// naturally excluded.
pub fn storage_stats(dir: &Path) -> (usize, u64) {
    let mut n = 0usize;
    let mut bytes = 0u64;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "png")
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("quickshort-"))
            {
                n += 1;
                bytes += e.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    (n, bytes)
}

/// (total, available) bytes of the volume holding `dir`.
///
/// The `as u64` casts are load-bearing: statvfs fields are u32 on macOS but
/// u64 on Linux, so exactly one platform always looks "redundant" to clippy.
#[cfg(unix)]
#[allow(clippy::unnecessary_cast)]
pub fn disk_stats(dir: &Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;

    let path = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::zeroed();
    if unsafe { libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return None;
    }
    let stat = unsafe { stat.assume_init() };
    let block = if stat.f_frsize != 0 {
        stat.f_frsize as u64
    } else {
        stat.f_bsize as u64
    };
    Some((stat.f_blocks as u64 * block, stat.f_bavail as u64 * block))
}

/// (total, available) bytes of the volume holding `dir`.
#[cfg(windows)]
pub fn disk_stats(dir: &Path) -> Option<(u64, u64)> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::PCWSTR;
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let wide: Vec<u16> = dir
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut available = 0u64;
    let mut total = 0u64;
    unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            Some(&mut available as *mut u64),
            Some(&mut total as *mut u64),
            None,
        )
        .ok()?;
    }
    Some((total, available))
}

/// (total, available) bytes of the volume holding `dir`.
#[cfg(not(any(unix, windows)))]
pub fn disk_stats(_dir: &Path) -> Option<(u64, u64)> {
    None
}

/// Delete captures older than `keep_days`; 0 disables the sweep. Returns
/// how many files were removed. Runs on startup and when the retention
/// setting changes.
pub fn cleanup_captures(dir: &Path, keep_days: u32) -> usize {
    if keep_days == 0 {
        return 0;
    }
    let cutoff = std::time::Duration::from_secs(keep_days as u64 * 86_400);
    // Favorites and tagged captures survive retention: a star or a tag is
    // the user saying "this one matters", and an automatic sweep must never
    // override that (#165). The protection set comes from the same library
    // index the Library view edits.
    let protected: std::collections::HashSet<String> =
        match qs_library::index::load(dir) {
            qs_library::index::IndexState::Ready(idx) => idx
                .entries
                .values()
                .filter(|e| e.favorite || !e.tags.is_empty())
                .map(|e| e.file_name.clone())
                .collect(),
            _ => std::collections::HashSet::new(),
        };
    let mut n = 0;
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if !(p.extension().is_some_and(|x| x == "png")
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("quickshort-")))
            {
                continue;
            }
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if protected.contains(name) {
                continue;
            }
            let too_old = std::fs::metadata(&p)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > cutoff);
            if too_old && std::fs::remove_file(&p).is_ok() {
                n += 1;
            }
        }
    }
    n
}

/// Bug-report relay (Cloudflare Worker, see `relay/report/`) — files the
/// issue under the maintainer's account so users don't need a GitHub
/// login. QS_REPORT_URL overrides it for testing a fresh deploy.
const REPORT_ENDPOINT: &str = "https://report.2tsoftware.app";

/// Collect diagnostics and file a GitHub issue via the relay worker —
/// no GitHub login required on the user's side. Runs off-thread so the
/// settings UI doesn't stall on the network call; on success the new
/// issue opens in the browser, on failure we fall back to the prefilled
/// `issues/new` page.
pub fn report_issue(cfg: &Config) {
    let Some(diagnostics) = preview_report(&diagnostics(cfg)) else {
        log::info!("issue report cancelled");
        return;
    };
    let endpoint = std::env::var("QS_REPORT_URL").unwrap_or_else(|_| REPORT_ENDPOINT.into());
    std::thread::spawn(move || {
        let payload = serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "os": format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
            "diagnostics": diagnostics,
        });
        let issue_url = crate::http::agent().post(&endpoint)
            .send_json(&payload)
            .ok()
            .and_then(|mut r| r.body_mut().read_json::<serde_json::Value>().ok())
            .and_then(|v| v["url"].as_str().map(str::to_owned));
        match issue_url {
            Some(url) => open_url(&url),
            None => {
                let diag = payload["diagnostics"].as_str().unwrap_or_default();
                let url = format!(
                    "https://github.com/2tsoftwareapp/quickshort/issues/new?labels=bug&body={}",
                    url_encode(diag)
                );
                open_url(&url);
            }
        }
    });
}

/// The report becomes a public issue, so it is opened as a file and sent only
/// on an explicit Send. What the file holds then is what goes out: lines the
/// user deleted stay private. `None` cancels.
fn preview_report(text: &str) -> Option<String> {
    let path = dirs::cache_dir()?.join("quickshort").join("report-preview.md");
    let written = std::fs::create_dir_all(path.parent()?)
        .and_then(|()| qs_platform::fs::write_private(&path, text.as_bytes()));
    if let Err(e) = written {
        log::warn!("report preview: {e}");
        return None;
    }
    open_path(&path);
    let picked = rfd::MessageDialog::new()
        .set_title("Send this report?")
        .set_description(format!(
            "It is published as a public GitHub issue. Read it first:\n{}\n\n\
             Lines you delete and save there are not sent.",
            path.display()
        ))
        .set_buttons(rfd::MessageButtons::OkCancelCustom(
            "Send".to_string(),
            "Cancel".to_string(),
        ))
        .show();
    let send = matches!(picked, rfd::MessageDialogResult::Custom(s) if s == "Send");
    send.then(|| std::fs::read_to_string(&path).ok())
        .flatten()
        .map(|s| redact_home(&s))
}

/// OS name + version for the report header, e.g. "linux 24.04" or
/// "macos 14.2". Never asks `sw_vers` outside macOS.
fn os_label() -> String {
    let version = match std::env::consts::OS {
        "macos" => std::process::Command::new("sw_vers")
            .arg("-productVersion")
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()),
        "linux" => std::fs::read_to_string("/etc/os-release").ok().and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("PRETTY_NAME="))
                .map(|v| v.trim().trim_matches('"').to_string())
        }),
        "windows" => std::process::Command::new("cmd")
            .args(["/C", "ver"])
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()),
        _ => None,
    }
    .filter(|s| !s.is_empty())
    .unwrap_or_else(|| "?".into());
    format!("{} {version}", std::env::consts::OS)
}

/// Replace the user's home directory with `~` so reports do not publish
/// account names and local paths.
fn redact_home(text: &str) -> String {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .filter(|h| !h.is_empty());
    match home {
        Some(h) => text.replace(&h, "~"),
        None => text.to_string(),
    }
}

/// Version + environment + config snapshot + tail of the app log —
/// enough context that a bug report doesn't start at zero.
fn diagnostics(cfg: &Config) -> String {
    let os = os_label();
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let log = Config::path()
        .parent()
        .map(|d| d.join("quickshort.log"))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|s| {
            s.lines()
                .rev()
                .take(30)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("\n")
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "(no log)".into());
    redact_home(&format!(
        "## What happened\n\n\
         <!-- describe the bug, what you expected, and steps to reproduce -->\n\n\
         ## Diagnostics\n\n\
         - Version: v{ver}\n\
         - OS: {os} ({arch})\n\
         - Binary: `{exe}`{bundled}\n\
         - Hotkey: `{hotkey}`\n\
         - Save dir: `{save_dir}`\n\
         - Config: accent={accent} keep_days={keep} recent_max={recent} \
         launch_at_login={login} auto_update={auto} copy_after_save={copy}\n\
         - Keys: save={ks} copy={kc} ocr={ko} share={kh} undo={ku}\n\n\
         <details><summary>Recent log</summary>\n\n```\n{log}\n```\n</details>\n",
        ver = env!("CARGO_PKG_VERSION"),
        arch = std::env::consts::ARCH,
        bundled = if exe.contains(".app/") {
            " (app bundle)"
        } else {
            " (raw binary)"
        },
        hotkey = cfg.hotkey,
        save_dir = cfg.save_dir().display(),
        accent = cfg.accent,
        keep = cfg.keep_days,
        recent = cfg.recent_max,
        login = cfg.launch_at_login,
        auto = cfg.auto_update,
        copy = cfg.copy_after_save,
        ks = cfg.key_save,
        kc = cfg.key_copy,
        ko = cfg.key_ocr,
        kh = cfg.key_share,
        ku = cfg.key_undo,
    ))
}

fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Open `url` in the default browser. Kept separate from `open_path`:
/// explorer.exe treats URLs containing ? or & as file paths and opens
/// File Explorer instead of the browser.
pub fn open_url(url: &str) {
    if let Err(e) = qs_platform::process::open_url(url) {
        log::warn!("open {url}: {e}");
    }
}

/// Follow-up actions for the quick-access card — the same primitives
/// `dispatch` uses. `wait` is the clipboard-survival flag: the resident
/// app passes false (it stays alive), one-shot mode passes true so the
/// copy outlives the process.
/// Both return whether the clipboard took the data, so no caller reports a
/// copy that did not happen.
pub fn copy_image(img: &RgbaImage, wait: bool) -> bool {
    copy_image_to_clipboard(img, wait)
}

pub fn copy_text(text: &str, wait: bool) -> bool {
    copy_text_to_clipboard(text, wait)
}

pub fn save_to_dir(img: &RgbaImage, dir: &Path) -> Result<PathBuf> {
    save(img, &SaveTarget::Dir(dir.to_path_buf()))
}

/// Reveal `p` in the OS file manager / image viewer.
pub fn open_path(p: &Path) {
    if let Err(e) = qs_platform::process::open_path(p) {
        log::warn!("open {}: {e}", p.display());
    }
}

/// One-shot mode exits right after dispatch; on Wayland that kills the
/// clipboard we just set. `wl-copy` forks a helper that keeps serving it
/// — use it when present instead of parking this process on `wait()`.
#[cfg(target_os = "linux")]
fn wl_copy(mime: &str, data: &[u8]) -> bool {
    use std::io::Write;
    let mut c = match std::process::Command::new("wl-copy")
        .args(["-t", mime])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return false,
    };
    let ok = c
        .stdin
        .take()
        .map(|mut s| s.write_all(data).is_ok())
        .unwrap_or(false);
    ok && c.wait().map(|s| s.success()).unwrap_or(false)
}

/// On Wayland the clipboard dies with the owning process — `set().wait()`
/// keeps us alive serving paste requests until another app takes over.
/// Put a file itself (not its pixels, not its text path) on the
/// clipboard (#130) — a recording pastes straight into a chat as an
/// attachment. Falls back to copying the path as text when the platform
/// can't carry a file object.
/// Returns `false` when only the path, or nothing, reached the clipboard.
pub fn copy_file(path: &Path, wait: bool) -> bool {
    copy_file_to_clipboard(path, wait)
}

fn copy_file_to_clipboard(path: &Path, wait: bool) -> bool {
    #[cfg(target_os = "macos")]
    {
        let p = path
            .display()
            .to_string()
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        let ok = qs_platform::process::background_command("osascript")
            .args(["-e", &format!("set the clipboard to POSIX file \"{p}\"")])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            log::info!("copied file {} to clipboard", path.display());
            return true;
        }
        log::warn!("osascript clipboard failed — copying the path as text");
        copy_text_to_clipboard(&path.display().to_string(), wait);
        false
    }
    #[cfg(target_os = "windows")]
    {
        let p = path.display().to_string().replace('\'', "''");
        let ok = qs_platform::process::background_command("powershell")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                &format!("Set-Clipboard -LiteralPath '{p}'"),
            ])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            log::info!("copied file {} to clipboard", path.display());
            return true;
        }
        log::warn!("powershell Set-Clipboard failed — copying the path as text");
        copy_text_to_clipboard(&path.display().to_string(), wait);
        false
    }
    #[cfg(target_os = "linux")]
    {
        // text/uri-list is what file managers read for file drops
        let uri = format!("file://{}\n", path.display());
        if wl_copy("text/uri-list", uri.as_bytes()) {
            log::info!("copied file {} to clipboard via wl-copy", path.display());
            return true;
        }
        // X11: xclip reads the uri list on stdin
        let ok = std::process::Command::new("xclip")
            .args(["-selection", "clipboard", "-t", "text/uri-list"])
            .stdin(std::process::Stdio::piped())
            .spawn()
            .and_then(|mut c| {
                use std::io::Write;
                c.stdin
                    .as_mut()
                    .ok_or_else(|| std::io::Error::other("xclip stdin closed"))?
                    .write_all(uri.as_bytes())
                    .and_then(|()| c.wait())
            })
            .map(|s| s.success())
            .unwrap_or(false);
        if ok {
            log::info!("copied file {} to clipboard via xclip", path.display());
            return true;
        }
        log::warn!("no file-clipboard tool — copying the path as text");
        copy_text_to_clipboard(&path.display().to_string(), wait);
        false
    }
}

/// Clipboard copies still being served by a holder thread (see
/// `copy_image_to_clipboard`); a short-lived process stays up while any are.
#[cfg(target_os = "linux")]
static CLIP_HELD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub fn clipboard_held() -> bool {
    #[cfg(target_os = "linux")]
    return CLIP_HELD.load(std::sync::atomic::Ordering::Relaxed) > 0;
    #[cfg(not(target_os = "linux"))]
    false
}

/// X11 serves the clipboard from the owning process: the data is gone when
/// the last `arboard::Clipboard` drops unless a clipboard manager took it.
/// `wait` (short-lived processes): a holder thread serves it until another
/// app takes the selection, without blocking the caller. Otherwise one
/// instance lives as long as the resident app.
fn copy_image_to_clipboard(img: &RgbaImage, wait: bool) -> bool {
    // Wayland: wl-copy forks a helper — survives after this call returns,
    // so paste works without blocking the worker on `set().wait()`.
    #[cfg(target_os = "linux")]
    {
        let mut png = std::io::Cursor::new(Vec::new());
        if img.write_to(&mut png, image::ImageFormat::Png).is_ok()
            && wl_copy("image/png", &png.into_inner())
        {
            log::info!("copied to clipboard via wl-copy");
            return true;
        }
    }
    let data = arboard::ImageData {
        width: img.width() as usize,
        height: img.height() as usize,
        bytes: img.as_raw().into(),
    };
    #[cfg(target_os = "linux")]
    let r = if wait {
        use std::sync::atomic::Ordering;
        // opened here so an unreachable clipboard is reported; the set
        // itself only returns once another app takes the selection
        let mut c = match arboard::Clipboard::new() {
            Ok(c) => c,
            Err(e) => return report_clipboard(Err(e)),
        };
        CLIP_HELD.fetch_add(1, Ordering::Relaxed);
        let data = data.to_owned_img();
        std::thread::spawn(move || {
            use arboard::SetExtLinux;
            report_clipboard(Ok(c.set().wait().image(data)));
            CLIP_HELD.fetch_sub(1, Ordering::Relaxed);
        });
        return true;
    } else {
        match with_resident_clipboard(|c| c.set_image(data)) {
            Some(r) => Ok(r),
            None => return false,
        }
    };
    #[cfg(not(target_os = "linux"))]
    let r = {
        let _ = wait;
        arboard::Clipboard::new().map(|mut c| c.set().image(data))
    };
    report_clipboard(r)
}

fn copy_text_to_clipboard(text: &str, wait: bool) -> bool {
    // Wayland: always prefer wl-copy (same as copy_image_to_clipboard) so text
    // actually replaces any previous wl-copy image on the Wayland clipboard
    // even from the resident daemon (`wait == false`).
    #[cfg(target_os = "linux")]
    if wl_copy("text/plain;charset=utf-8", text.as_bytes()) {
        log::info!("copied text to clipboard via wl-copy");
        return true;
    }
    #[cfg(target_os = "linux")]
    let r = if wait {
        use arboard::SetExtLinux;
        arboard::Clipboard::new().map(|mut c| c.set().wait().text(text.to_string()))
    } else {
        match with_resident_clipboard(|c| c.set_text(text.to_string())) {
            Some(r) => Ok(r),
            None => return false,
        }
    };
    #[cfg(not(target_os = "linux"))]
    let r = {
        let _ = wait;
        arboard::Clipboard::new().map(|mut c| c.set().text(text.to_string()))
    };
    report_clipboard(r)
}

/// The one clipboard instance the resident app keeps for its lifetime, so
/// X11 keeps serving what was copied (see `copy_image_to_clipboard`).
#[cfg(target_os = "linux")]
fn with_resident_clipboard<T>(f: impl FnOnce(&mut arboard::Clipboard) -> T) -> Option<T> {
    static RESIDENT: std::sync::Mutex<Option<arboard::Clipboard>> = std::sync::Mutex::new(None);
    let mut slot = RESIDENT.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        *slot = arboard::Clipboard::new()
            .map_err(|e| log::warn!("clipboard: {e}"))
            .ok();
    }
    slot.as_mut().map(f)
}

fn report_clipboard(r: Result<Result<(), arboard::Error>, arboard::Error>) -> bool {
    match r {
        Ok(Ok(())) => {
            log::info!("copied to clipboard");
            true
        }
        Ok(Err(e)) => {
            log::warn!("clipboard set failed: {e}");
            false
        }
        Err(e) => {
            log::warn!("clipboard unavailable: {e}");
            false
        }
    }
}

/// Throttle duplicate launches of `qs-editor` (e.g. from rapid double-clicks
/// or event cascades on post-capture album / cards).
static LAST_EDITOR_SPAWN: std::sync::Mutex<Option<(PathBuf, std::time::Instant)>> =
    std::sync::Mutex::new(None);

fn should_spawn_editor(p: &Path, now: std::time::Instant) -> bool {
    if let Ok(mut last) = LAST_EDITOR_SPAWN.lock() {
        if let Some((last_p, last_t)) = &*last {
            if let Some(elapsed) = now.checked_duration_since(*last_t) {
                if (last_p == p && elapsed < std::time::Duration::from_millis(1000))
                    || elapsed < std::time::Duration::from_millis(300)
                {
                    return false;
                }
            } else {
                return false;
            }
        }
        *last = Some((p.to_path_buf(), now));
    }
    true
}

/// Open an image or `.qsdoc` file in the Quickshort Editor.
///
/// If `qs-editor` binary is in the same directory as the current executable,
/// it launches that binary; otherwise falls back to system `open_path`.
pub fn open_editor(p: &Path) {
    let now = std::time::Instant::now();
    if !should_spawn_editor(p, now) {
        log::info!("open_editor: debouncing duplicate launch for {}", p.display());
        return;
    }

    let self_exe = std::env::current_exe().ok();
    let sibling_editor = self_exe.as_ref().and_then(|e| {
        let parent = e.parent()?;
        let cand = parent.join(if cfg!(windows) {
            "qs-editor.exe"
        } else {
            "qs-editor"
        });
        cand.exists().then_some(cand)
    });

    let cfg = crate::config::Config::load();
    let accent_hex = format!("{:06x}", cfg.accent_rgb());
    let spawn = |bin: &Path| {
        qs_platform::process::spawn_detached(
            std::process::Command::new(bin)
                .arg(p)
                .env("QS_THEME", &cfg.theme)
                .env("QS_ACCENT", &accent_hex)
                .env("QS_REDUCE_MOTION", if crate::motion::reduced() { "1" } else { "0" }),
        )
    };
    if let Some(editor) = sibling_editor {
        if let Err(e) = spawn(&editor) {
            warn_editor_unavailable(p, &format!("failed to launch qs-editor: {e}"));
        }
    } else if spawn(Path::new("qs-editor")).is_err() {
        warn_editor_unavailable(p, "qs-editor not found next to the app or on PATH");
    }
}

/// Tell the user the editor can't run before handing the file to the OS
/// default handler — a missing qs-editor must not look like a silent no-op.
fn warn_editor_unavailable(p: &Path, reason: &str) {
    log::warn!("{reason}; falling back to open_path");
    let msg = format!("Quickshort Editor isn't available ({reason}). Opening with the default app instead.");
    #[cfg(target_os = "linux")]
    crate::linux_notify::send(&msg, false);
    // rfd dialogs must run on the main thread (NSAlert on macOS); callers
    // are UI event handlers, so showing inline is correct.
    #[cfg(not(target_os = "linux"))]
    rfd::MessageDialog::new()
        .set_title("Quickshort Editor")
        .set_description(msg)
        .set_level(rfd::MessageLevel::Warning)
        .show();
    open_path(p);
}

#[cfg(test)]
mod tests {
    #[test]
    fn recents_hold_captures_and_recordings_once() {
        let tmp = tempfile::tempdir().unwrap();
        for name in ["quickshort-1.png", "quickshort-2.mp4", "quickshort-2.gif", "quickshort-3.gif", "other.mp4", "quickshort-4.qsdoc"] {
            std::fs::write(tmp.path().join(name), b"x").unwrap();
        }
        let mut names: Vec<String> = recent_captures(tmp.path(), 10)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["quickshort-1.png", "quickshort-2.mp4", "quickshort-3.gif"]);
    }

    /// Retention must never delete captures the user marked: a favorite
    /// star or any tag means "keep this", and the sweep honors it (#165).
    #[test]
    fn retention_spares_favorites_and_tagged_captures() {
        let dir = std::env::temp_dir().join(format!("qs-ret-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Three old captures: plain, favorited, tagged.
        let mut idx = qs_library::index::LibraryIndex::default();
        for (name, favorite, tags) in [
            ("quickshort-old-plain.png", false, vec![]),
            ("quickshort-old-star.png", true, vec![]),
            ("quickshort-old-tag.png", false, vec!["client-x".to_string()]),
        ] {
            std::fs::write(dir.join(name), b"png").unwrap();
            let mut entry = qs_library::scan::entry_for(&dir.join(name)).unwrap();
            entry.favorite = favorite;
            entry.tags = tags;
            idx.entries.insert(name.to_string(), entry);
        }
        qs_library::index::save(&dir, &idx).unwrap();
        // Backdate all three well past any retention window.
        let ancient = std::time::SystemTime::UNIX_EPOCH
            + std::time::Duration::from_secs(1_000_000_000);
        for name in [
            "quickshort-old-plain.png",
            "quickshort-old-star.png",
            "quickshort-old-tag.png",
        ] {
            let times = std::fs::FileTimes::new().set_modified(ancient);
            std::fs::set_times(dir.join(name), times).unwrap();
        }

        let gone = cleanup_captures(&dir, 1);
        assert_eq!(gone, 1, "only the plain capture is fair game");
        assert!(!dir.join("quickshort-old-plain.png").exists());
        assert!(
            dir.join("quickshort-old-star.png").exists(),
            "favorite survives"
        );
        assert!(
            dir.join("quickshort-old-tag.png").exists(),
            "tagged survives"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    use super::*;

    #[test]
    fn stitch_worker_panic_is_returned_as_an_error() {
        let handle = std::thread::spawn(|| -> StitchOutput {
            panic!("simulated stitch failure");
        });
        let Err(err) = join_stitch_worker(handle) else {
            panic!("panicking worker must not produce a stitch result");
        };
        assert_eq!(err.to_string(), "stitch worker panicked");
    }

    #[test]
    fn disk_stats_reports_the_current_volume() {
        let dir = tempfile::tempdir().expect("tempdir");
        let Some((total, available)) = disk_stats(dir.path()) else {
            panic!("disk stats unavailable for {}", dir.path().display());
        };
        assert!(total > 0, "total volume size must be positive");
        assert!(available > 0, "available volume size must be positive");
        assert!(available <= total, "available bytes cannot exceed total bytes");
    }

    #[test]
    fn editor_spawn_debounces_rapid_calls_on_same_path() {
        let p = Path::new("/tmp/test_capture_debounced.png");
        let t0 = std::time::Instant::now();
        assert!(should_spawn_editor(p, t0));
        // immediate second call within debounce threshold is dropped
        assert!(!should_spawn_editor(p, t0 + std::time::Duration::from_millis(100)));
        // after 1.5 seconds it is allowed
        assert!(should_spawn_editor(p, t0 + std::time::Duration::from_millis(1500)));
    }
}
