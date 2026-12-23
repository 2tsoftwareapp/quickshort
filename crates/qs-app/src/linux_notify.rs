//! `org.freedesktop.Notifications` over the session D-Bus — the same API
//! `notify-send` uses, without spawning a subprocess or a winit window.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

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

fn send_sync(msg: &str, ok: bool) -> anyhow::Result<()> {
    let conn = session()?;
    let proxy = Proxy::new(conn, SERVICE, PATH, IFACE)?;
    let mut hints: HashMap<&str, Value> = HashMap::new();
    // normal, not low: GNOME never shows a banner for low urgency
    hints.insert("urgency", Value::from(if ok { 1u8 } else { 2u8 }));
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
    remember(id);
    Ok(())
}

/// Ids of our notifications that may still be on screen.
static SHOWN: Mutex<Vec<u32>> = Mutex::new(Vec::new());

fn remember(id: u32) {
    let mut v = SHOWN.lock().unwrap();
    v.retain(|i| *i != id);
    v.push(id);
    let n = v.len();
    if n > 16 {
        v.drain(..n - 16);
    }
}

/// Closes every notification we posted, so a new capture doesn't grab our
/// own popup. Returns whether any was asked to close.
pub fn dismiss_all() -> bool {
    let ids: Vec<u32> = std::mem::take(&mut *SHOWN.lock().unwrap());
    if ids.is_empty() {
        return false;
    }
    let Ok(conn) = session() else { return false };
    let Ok(proxy) = Proxy::new(conn, SERVICE, PATH, IFACE) else {
        return false;
    };
    for id in ids {
        let _: zbus::Result<()> = proxy.call("CloseNotification", &(id,));
    }
    true
}

static IN_FLIGHT: AtomicU32 = AtomicU32::new(0);

/// Notifications not yet handed to the bus — a short-lived process waits.
pub fn in_flight() -> bool {
    IN_FLIGHT.load(Ordering::Relaxed) > 0
}

/// Fire-and-forget; safe from any thread.
pub fn send(msg: &str, ok: bool) {
    let msg = msg.to_string();
    IN_FLIGHT.fetch_add(1, Ordering::Relaxed);
    std::thread::spawn(move || {
        if let Err(e) = send_sync(&msg, ok) {
            log::warn!("notification (freedesktop): {e:#}");
        }
        IN_FLIGHT.fetch_sub(1, Ordering::Relaxed);
    });
}
