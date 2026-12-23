//! `org.freedesktop.Notifications` over the session D-Bus — the same API
//! `notify-send` uses, without spawning a subprocess or a winit window.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::Context;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::Value;

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const IFACE: &str = "org.freedesktop.Notifications";
const APP: &str = "quickshort";
/// Reuse one slot so rapid saves replace instead of stacking.
const REPLACES_ID: u32 = 0x71_71_71;

static BUS: std::sync::OnceLock<Result<Connection, String>> = std::sync::OnceLock::new();

fn session() -> anyhow::Result<&'static Connection> {
    BUS.get_or_init(|| Connection::session().map_err(|e| format!("{e:#}")))
        .as_ref()
        .map_err(|e| anyhow::anyhow!("session dbus: {e}"))
}

fn send_sync(msg: &str, urgency: u8) -> anyhow::Result<()> {
    let conn = session()?;
    let proxy = Proxy::new(conn, SERVICE, PATH, IFACE)?;
    let mut hints: HashMap<&str, Value> = HashMap::new();
    hints.insert("urgency", Value::from(urgency));
    hints.insert("desktop-entry", Value::from("quickshort"));
    hints.insert("category", Value::from("image-added"));
    let id: u32 = proxy
        .call(
            "Notify",
            &(
                APP,
                REPLACES_ID,
                "",
                "Quickshort",
                msg,
                Vec::<&str>::new(),
                hints,
                4000i32,
            ),
        )
        .context("Notify")?;
    remember(id, urgency == CRITICAL);
    Ok(())
}

// GNOME never shows a banner for low urgency, and keeps a critical one up
const LOW: u8 = 0;
const NORMAL: u8 = 1;
const CRITICAL: u8 = 2;

/// Past this a banner has left the screen. GNOME shows one for 4 s; the
/// margin covers a queued banner or a returning idle user.
const BANNER_GONE: Duration = Duration::from_secs(8);

struct Shown {
    id: u32,
    at: Instant,
    critical: bool,
}

/// Notifications we posted and have not closed.
static SHOWN: Mutex<Vec<Shown>> = Mutex::new(Vec::new());

fn may_be_visible(critical: bool, age: Duration) -> bool {
    critical || age < BANNER_GONE
}

fn remember(id: u32, critical: bool) {
    let mut v = SHOWN.lock().unwrap();
    v.retain(|s| s.id != id);
    v.push(Shown { id, at: Instant::now(), critical });
    let n = v.len();
    if n > 16 {
        v.drain(..n - 16);
    }
}

/// Closes every notification we posted, so a new capture doesn't grab our
/// own popup. Returns whether one may still have been on screen.
pub fn dismiss_all() -> bool {
    let shown: Vec<Shown> = std::mem::take(&mut *SHOWN.lock().unwrap());
    if shown.is_empty() {
        return false;
    }
    let Ok(conn) = session() else { return false };
    let Ok(proxy) = Proxy::new(conn, SERVICE, PATH, IFACE) else {
        return false;
    };
    let mut visible = false;
    for s in shown {
        visible |= may_be_visible(s.critical, s.at.elapsed());
        let _: zbus::Result<()> = proxy.call("CloseNotification", &(s.id,));
    }
    visible
}

static IN_FLIGHT: AtomicU32 = AtomicU32::new(0);

/// Notifications not yet handed to the bus — a short-lived process waits.
pub fn in_flight() -> bool {
    IN_FLIGHT.load(Ordering::Relaxed) > 0
}

/// Fire-and-forget; safe from any thread.
pub fn send(msg: &str, ok: bool) {
    post(msg, if ok { NORMAL } else { CRITICAL });
}

/// Goes to the notification list without a banner, for messages sent
/// while the screen is being captured.
pub fn send_quiet(msg: &str) {
    post(msg, LOW);
}

fn post(msg: &str, urgency: u8) {
    let msg = msg.to_string();
    IN_FLIGHT.fetch_add(1, Ordering::Relaxed);
    std::thread::spawn(move || {
        if let Err(e) = send_sync(&msg, urgency) {
            log::warn!("notification (freedesktop): {e:#}");
        }
        IN_FLIGHT.fetch_sub(1, Ordering::Relaxed);
    });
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
}
