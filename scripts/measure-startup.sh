#!/bin/sh
# Startup baseline measurement (#39): process-start floor (--help) and
# idle resident memory of the GUI (resident tray) mode.
#
# Usage: scripts/measure-startup.sh [path-to-quickshort-binary]
# Default binary: target/release/quickshort (build it first with
# `cargo build --release -p qs-app`).
#
# The GUI run is isolated (throwaway HOME + XDG_RUNTIME_DIR + its own
# Xvfb display) so it never collides with a real running instance via
# the single-instance IPC socket. Requires: Xvfb (skipped with a note
# when absent), /proc (Linux only for the RSS sample).
set -eu

BIN="${1:-target/release/quickshort}"
[ -x "$BIN" ] || { echo "binary not found or not executable: $BIN" >&2; exit 1; }
case "$BIN" in /*) ;; *) BIN="$(pwd)/$BIN" ;; esac

echo "binary: $BIN ($(stat -c %s "$BIN") bytes)"
uname -srm 2>/dev/null || true
grep -m1 "model name" /proc/cpuinfo 2>/dev/null | cut -d: -f2- | sed 's/^//' || true

# --- process-start floor: --help exits before any GUI work -------------
times=""
i=0
while [ $i -lt 5 ]; do
    start=$(date +%s%N)
    "$BIN" --help >/dev/null 2>&1
    end=$(date +%s%N)
    times="$times $(( (end - start) / 1000000 ))"
    i=$((i + 1))
done
median=$(printf '%s\n' $times | sort -n | sed -n 3p)
echo "help_wall_ms samples:${times} median=${median}"

# --- GUI idle RSS --------------------------------------------------------
if ! command -v Xvfb >/dev/null 2>&1; then
    echo "gui_rss: skipped (Xvfb not found)"
    exit 0
fi
if [ ! -r /proc/self/status ]; then
    echo "gui_rss: skipped (no /proc)"
    exit 0
fi

work=$(mktemp -d)
chmod 700 "$work/xdg" 2>/dev/null || { mkdir -p "$work/xdg"; chmod 700 "$work/xdg"; }
mkdir -p "$work/home" "$work/xdg"
chmod 700 "$work/xdg"
Xvfb :99 -screen 0 1280x800x24 >"$work/xvfb.log" 2>&1 &
xvfb_pid=$!
cleanup() {
    [ -n "${gui_pid:-}" ] && kill "$gui_pid" 2>/dev/null || true
    kill "$xvfb_pid" 2>/dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT INT TERM
sleep 1

env -u WAYLAND_DISPLAY HOME="$work/home" XDG_RUNTIME_DIR="$work/xdg" \
    XDG_SESSION_TYPE=x11 DISPLAY=:99 "$BIN" >"$work/gui.log" 2>&1 &
gui_pid=$!

# Poll RSS until two samples 1s apart agree within 1% (settled), max 15s.
prev=""
settled=""
i=0
while [ $i -lt 15 ]; do
    sleep 1
    if ! kill -0 "$gui_pid" 2>/dev/null; then
        echo "gui_rss: process exited early; log follows" >&2
        cat "$work/gui.log" >&2
        exit 1
    fi
    rss=$(awk '/VmRSS/{print $2}' "/proc/$gui_pid/status")
    echo "gui_rss_kb ${rss} (t=$((i + 1))s)"
    if [ -n "$prev" ] && [ "$prev" -gt 0 ]; then
        diff=$(( rss > prev ? rss - prev : prev - rss ))
        if [ $(( diff * 100 )) -le $prev ]; then
            settled=$rss
            break
        fi
    fi
    prev=$rss
    i=$((i + 1))
done
peak=$(awk '/VmHWM/{print $2}' "/proc/$gui_pid/status")
echo "gui_idle_rss_kb=${settled:-${prev}} gui_peak_rss_kb=${peak}"
