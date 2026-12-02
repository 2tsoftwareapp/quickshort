# Quickshort — agent rules

## Language

- Code, comments, commit messages, specs, and user-facing docs are written
  in **English**. Never write Vietnamese (or any other language) in code
  or spec files. Conversation with the user may be in Vietnamese.

## Verification

- `cargo check --workspace`
- `cargo clippy --workspace --all-targets -- -D warnings` (CI gate — must stay green)
- `cargo test --workspace`
- Repo is intentionally not rustfmt-clean; do not run repo-wide `cargo fmt`.
