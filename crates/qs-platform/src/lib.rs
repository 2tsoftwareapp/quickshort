//! Platform services: every module here touches the OS — the filesystem,
//! process spawning, per-user directories, the settings file, ffmpeg and
//! the browser. The pure domain (geometry, stitching, beautify) lives in
//! `qs-core`, which has zero I/O; consumers that only need a `Rect` no
//! longer link TOML, process or logging code.
//!
//! Split out of `qs-core` so the dependency rule "the domain does no I/O"
//! is enforced by the crate boundary instead of by convention.

pub mod a11y;
pub mod config;
pub mod fs;
pub mod logredact;
pub mod paths;
pub mod process;
pub mod translate;
pub mod video;

/// Minimal logger behind the `log` facade — writes to stderr and to
/// `<config>/quickshort/quickshort.log` so the GUI app and the bug-report
/// diagnostics have a log. `QUICKSHORT_LOG` picks the level
/// (`off|error|warn|info|debug`, default `info`). One shared impl for
/// both binaries; no env_logger dependency chain.
struct StderrLog;
static LOGGER: StderrLog = StderrLog;

/// Log file is rotated at 1 MB; seven previous generations are kept.
const LOG_MAX_BYTES: u64 = 1024 * 1024;

struct LogFile {
    file: std::fs::File,
    bytes: u64,
}

static LOG_FILE: std::sync::Mutex<Option<LogFile>> = std::sync::Mutex::new(None);

/// `<config_dir>/quickshort/quickshort.log` — the path the bug-report
/// diagnostics read.
fn log_path() -> std::path::PathBuf {
    crate::config::path()
        .parent()
        .map(|d| d.join("quickshort.log"))
        .unwrap_or_else(|| std::path::PathBuf::from("quickshort.log"))
}

fn open_log_file(path: &std::path::Path) -> Option<LogFile> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).ok()?;
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .ok()?;
    let bytes = file.metadata().map(|m| m.len()).unwrap_or(0);
    Some(LogFile { file, bytes })
}

/// Shift the log through 7 generations (`.log.1` … `.log.7`, the oldest
/// dropped) and reopen a fresh file. 7 generations at the 1 MB cap means
/// a busy week of logs fits in ~7 MB — bounded, but deep enough that a
/// failure report usually still covers the session it happened in.
fn rotate_log(slot: &mut Option<LogFile>, path: &std::path::Path) {
    *slot = None;
    for gen in (1..7).rev() {
        let older = path.with_extension(format!("log.{gen}"));
        let newer = path.with_extension(format!("log.{}", gen + 1));
        if older.exists() {
            let _ = std::fs::rename(&older, &newer);
        }
    }
    let _ = std::fs::rename(path, path.with_extension("log.1"));
    *slot = open_log_file(path);
}

fn max_level() -> log::LevelFilter {
    use std::sync::OnceLock;
    static L: OnceLock<log::LevelFilter> = OnceLock::new();
    *L.get_or_init(|| match std::env::var("QUICKSHORT_LOG").as_deref() {
        Ok("off") => log::LevelFilter::Off,
        Ok("error") => log::LevelFilter::Error,
        Ok("warn") => log::LevelFilter::Warn,
        Ok("debug") | Ok("trace") => log::LevelFilter::Debug,
        _ => log::LevelFilter::Info,
    })
}

impl log::Log for StderrLog {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= max_level()
    }
    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) {
            return;
        }
        let line = crate::logredact::redact(&format!(
            "{}[{}] {}\n",
            r.target(),
            r.level(),
            r.args()
        ));
        eprint!("{line}");
        if let Ok(mut slot) = LOG_FILE.lock() {
            let path = log_path();
            let full = slot
                .as_ref()
                .is_some_and(|lf| lf.bytes + line.len() as u64 > LOG_MAX_BYTES);
            if full {
                rotate_log(&mut slot, &path);
            }
            if slot.is_none() {
                *slot = open_log_file(&path);
            }
            if let Some(lf) = slot.as_mut() {
                use std::io::Write as _;
                if lf.file.write_all(line.as_bytes()).is_ok() {
                    lf.bytes += line.len() as u64;
                }
            }
        }
    }
    fn flush(&self) {}
}

/// Install the logger — call once at the top of `main`. Logs go to stderr
/// and to `<config>/quickshort/quickshort.log`.
pub fn init_log() {
    let path = log_path();
    if let Ok(mut slot) = LOG_FILE.lock() {
        if slot.is_none() {
            *slot = open_log_file(&path);
        }
    }
    let _ = log::set_logger(&LOGGER);
    log::set_max_level(max_level());
}
