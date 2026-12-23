//! `org.freedesktop.Notifications` over the session D-Bus — the same API
//! `notify-send` uses, without spawning a subprocess or a winit window.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Context;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::Value;

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const IFACE: &str = "org.freedesktop.Notifications";
const APP: &str = "quickshort";

static BUS: OnceLock<Result<Connection, String>> = OnceLock::new();

fn session() -> anyhow::Result<&'static Connection> {
    BUS.get_or_init(|| Connection::session().map_err(|e| format!("{e:#}")))
        .as_ref()
        .map_err(|e| anyhow::anyhow!("session dbus: {e}"))
}

// GNOME never shows a banner for low urgency, and keeps a critical one up
const LOW: u8 = 0;
const NORMAL: u8 = 1;
const CRITICAL: u8 = 2;

/// Past this a banner has left the screen. GNOME shows one for 4 s; the
/// margin covers a queued banner or a returning idle user.
const BANNER_GONE: Duration = Duration::from_secs(8);

struct Msg {
    text: String,
    urgency: u8,
    /// the file the buttons act on
    capture: Option<PathBuf>,
    /// "working on it": the next message takes its place
    progress: bool,
}

/// Button keys and labels for a finished capture. `default` is a click on
/// the notification itself. GNOME shows three buttons at most.
fn buttons(capture: &Path) -> &'static [&'static str] {
    if crate::actions::is_video(capture) {
        &["default", "Open", "trim", "Trim", "copyfile", "Copy video", "reveal", "Show in folder"]
    } else {
        &["default", "Edit", "share", "Share", "pin", "Pin", "beautify", "Beautify"]
    }
}

/// Set once someone listens for clicks; without that, buttons would be dead.
static LISTENING: AtomicBool = AtomicBool::new(false);

/// Call `on_click(action, capture)` for every button press. Subscribes before
/// returning, so a click on the first notification is not lost.
pub fn listen(on_click: impl Fn(String, PathBuf) + Send + 'static) -> anyhow::Result<()> {
    let proxy = Proxy::new(session()?, SERVICE, PATH, IFACE)?;
    let caps: Vec<String> = proxy.call("GetCapabilities", &()).context("GetCapabilities")?;
    if !caps.iter().any(|c| c == "actions") {
        return Ok(());
    }
    let signals = proxy.receive_signal("ActionInvoked")?;
    LISTENING.store(true, Ordering::Relaxed);
    std::thread::spawn(move || {
        for signal in signals {
            let Ok((id, action)) = signal.body().deserialize::<(u32, String)>() else {
                continue;
            };
            // other apps' clicks arrive too: only ids we posted have a file
            let capture = SHOWN.lock().unwrap().iter().find(|s| s.id == id).and_then(|s| s.capture.clone());
            if let Some(capture) = capture {
                on_click(action, capture);
            }
        }
    });
    Ok(())
}

fn send_sync(m: &Msg) -> anyhow::Result<u32> {
    let proxy = Proxy::new(session()?, SERVICE, PATH, IFACE)?;
    let mut hints: HashMap<&str, Value> = HashMap::new();
    hints.insert("urgency", Value::from(m.urgency));
    hints.insert("desktop-entry", Value::from("quickshort"));
    hints.insert("category", Value::from("image-added"));
    let actions: &[&str] = match &m.capture {
        Some(p) if LISTENING.load(Ordering::Relaxed) => buttons(p),
        _ => &[],
    };
    proxy
        .call(
            "Notify",
            &(APP, 0u32, "", "Quickshort", m.text.as_str(), actions, hints, 4000i32),
        )
        .context("Notify")
}

struct Shown {
    id: u32,
    at: Instant,
    critical: bool,
    capture: Option<PathBuf>,
}

/// Notifications we posted and have not closed.
static SHOWN: Mutex<Vec<Shown>> = Mutex::new(Vec::new());

fn may_be_visible(critical: bool, age: Duration) -> bool {
    critical || age < BANNER_GONE
}

fn remember(id: u32, critical: bool, capture: Option<PathBuf>) {
    let mut v = SHOWN.lock().unwrap();
    v.retain(|s| s.id != id);
    v.push(Shown { id, at: Instant::now(), critical, capture });
    let n = v.len();
    if n > 16 {
        v.drain(..n - 16);
    }
}

/// Closes the notifications that may be on screen, so a new capture doesn't
/// grab our own popup. Older ones stay in the list with their buttons.
/// Returns whether any was closed.
pub fn dismiss_all() -> bool {
    let ids: Vec<u32> = {
        let mut v = SHOWN.lock().unwrap();
        let (visible, gone): (Vec<Shown>, Vec<Shown>) = std::mem::take(&mut *v)
            .into_iter()
            .partition(|s| may_be_visible(s.critical, s.at.elapsed()));
        *v = gone;
        visible.iter().map(|s| s.id).collect()
    };
    close(&ids);
    !ids.is_empty()
}

static IN_FLIGHT: AtomicU32 = AtomicU32::new(0);

/// Notifications not yet handed to the bus — a short-lived process waits.
pub fn in_flight() -> bool {
    IN_FLIGHT.load(Ordering::Relaxed) > 0
}

/// Fire-and-forget; safe from any thread.
pub fn send(msg: &str, ok: bool) {
    post(msg, if ok { NORMAL } else { CRITICAL }, None, false);
}

/// Announce a finished capture, with buttons that act on `path`.
pub fn send_capture(msg: &str, path: &Path) {
    post(msg, NORMAL, Some(path.to_path_buf()), false);
}

/// A "working on it" message; whatever is sent next replaces it.
pub fn send_progress(msg: &str) {
    post(msg, NORMAL, None, true);
}

/// Goes to the notification list without a banner, for messages sent
/// while the screen is being captured.
pub fn send_quiet(msg: &str) {
    post(msg, LOW, None, false);
}

fn close(ids: &[u32]) {
    let Ok(conn) = session() else { return };
    let Ok(proxy) = Proxy::new(conn, SERVICE, PATH, IFACE) else {
        return;
    };
    for id in ids {
        let _: zbus::Result<()> = proxy.call("CloseNotification", &(id,));
    }
}

/// One thread sends, so messages arrive in the order they were posted.
fn post(msg: &str, urgency: u8, capture: Option<PathBuf>, progress: bool) {
    static QUEUE: OnceLock<mpsc::Sender<Msg>> = OnceLock::new();
    let queue = QUEUE.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Msg>();
        std::thread::spawn(move || {
            let mut pending = 0;
            for m in rx {
                // closed, not replaced: GNOME may update a notification in
                // place without a new banner, hiding the result
                if pending != 0 {
                    close(&[std::mem::take(&mut pending)]);
                }
                match send_sync(&m) {
                    Ok(id) => {
                        if m.progress {
                            pending = id;
                        }
                        remember(id, m.urgency == CRITICAL, m.capture);
                    }
                    Err(e) => log::warn!("notification (freedesktop): {e:#}"),
                }
                IN_FLIGHT.fetch_sub(1, Ordering::Relaxed);
            }
        });
        tx
    });
    IN_FLIGHT.fetch_add(1, Ordering::Relaxed);
    let msg = Msg { text: msg.to_string(), urgency, capture, progress };
    if queue.send(msg).is_err() {
        IN_FLIGHT.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_fresh_or_critical_banner_delays_the_next_capture() {
        assert!(may_be_visible(false, Duration::from_secs(1)));
        assert!(!may_be_visible(false, Duration::from_secs(9)));
        assert!(may_be_visible(true, Duration::from_secs(600)));
    }

    #[test]
    fn buttons_follow_the_file_type() {
        let keys = |p: &str| -> Vec<&str> { buttons(Path::new(p)).iter().step_by(2).copied().collect() };
        assert_eq!(keys("a.png"), ["default", "share", "pin", "beautify"]);
        assert_eq!(keys("a.mp4"), ["default", "trim", "copyfile", "reveal"]);
        assert_eq!(keys("a.gif"), keys("a.mp4"));
    }
}
