# Quickshort — agent rules

## Language

- Code, comments, commit messages, specs, and user-facing docs are written
  in **English**. Never write Vietnamese (or any other language) in code
  or spec files. Conversation with the user may be in Vietnamese.

## Verification

- Validate only what changed: inspect the diff, then run the narrowest
  checks covering it — `cargo check -p <crate>`,
  `cargo clippy -p <crate> --all-targets -- -D warnings`, and
  `cargo test -p <crate>` for the touched crates (plus direct
  dependents when a shared crate such as `qs-core` changes).
- Do NOT run `cargo check/clippy/test --workspace` by default. It
  compiles the whole dependency graph in parallel and exhausts this
  machine's RAM (OOM, killed sessions). Broaden only when the change
  is workspace-wide or the user explicitly asks — and then always
  with `CARGO_BUILD_JOBS=2`.
- The `verify` workflow remains the full-suite CI gate (clippy
  `-D warnings` must stay green there). Targeted local checks plus
  green CI are sufficient evidence; do not re-run heavy commands to
  re-prove unchanged code.
- Repo is intentionally not rustfmt-clean; do not run repo-wide `cargo fmt`.
