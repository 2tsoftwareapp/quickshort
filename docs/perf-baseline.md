# Performance baseline

Measured values and targets for startup cost. Re-measure with
`scripts/measure-startup.sh [binary]` (defaults to
`target/release/quickshort`); it reports the process-start floor
(`--help` wall time, median of 5) and the resident app's idle RSS
under an isolated Xvfb session (throwaway HOME/XDG_RUNTIME_DIR, so a
real running instance is never disturbed).

## Baseline (2026-12-17)

Machine: Intel Core i5-10400 (6c/12t), 23 GiB RAM, Linux x86_64,
release build (`cargo build --locked --release -p qs-app`), binary
30,722,976 bytes.

| Metric | Measured |
|---|---|
| `--help` wall time (median of 5) | 14 ms |
| GUI idle RSS (settled) | 102,024 KiB (~100 MiB) |
| GUI peak RSS (VmHWM) | 102,024 KiB — no startup spike above idle |
| Time from launch to settled RSS | ≤ 2 s (first 1 s sample already at idle) |

## Targets

These are regression tripwires on comparable hardware, not CI gates
(runner variance makes them useless as pass/fail checks):

- `--help` median: **≤ 50 ms** (process-start floor; a jump here
  means new heavy work entered `main` before argument parsing).
- Idle RSS: **≤ 120 MiB**, and never more than **+20 %** over the
  last recorded baseline on the same machine.
- Peak RSS at startup should stay at idle level (no large transient
  allocations during init).

Re-run the script after dependency majors (GTK/glib stack) or any
startup-path change, and update the table above with the date and
machine when numbers move.
