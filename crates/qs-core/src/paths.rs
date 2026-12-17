//! Per-user directories shared by the app and the editor.
//!
//! Linux and macOS keep the XDG-style locations under `$HOME`. Windows does
//! not set `HOME`, so it falls back to the known folders there.

use std::ffi::OsString;
use std::path::PathBuf;

/// `$XDG_CONFIG_HOME`, `%APPDATA%` on Windows, otherwise `~/.config`.
pub fn config_base() -> Option<PathBuf> {
    base(
        std::env::var_os("XDG_CONFIG_HOME"),
        windows_only(dirs::config_dir),
        std::env::var_os("HOME"),
        &[".config"],
    )
}

/// `$XDG_STATE_HOME`, `%LOCALAPPDATA%` on Windows, otherwise `~/.local/state`.
pub fn state_base() -> Option<PathBuf> {
    base(
        std::env::var_os("XDG_STATE_HOME"),
        windows_only(dirs::data_local_dir),
        std::env::var_os("HOME"),
        &[".local", "state"],
    )
}

/// `$XDG_RUNTIME_DIR` when set (private, tmpfs), otherwise the per-user
/// state dir. For lock files and sockets — never the shared `/tmp`, where
/// another user could squat on our names and break single-instance locks.
pub fn runtime_base() -> Option<PathBuf> {
    dirs::runtime_dir().or_else(state_base)
}

/// `$XDG_CACHE_HOME`, `%LOCALAPPDATA%` on Windows, otherwise `~/.cache`.
pub fn cache_base() -> Option<PathBuf> {
    base(
        std::env::var_os("XDG_CACHE_HOME"),
        windows_only(dirs::data_local_dir),
        std::env::var_os("HOME"),
        &[".cache"],
    )
}

/// Folders that may hold the user's pictures: the platform's pictures folder
/// (redirected by OneDrive on many Windows machines) and `~/Pictures`.
pub fn picture_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = [
        dirs::picture_dir(),
        dirs::home_dir().map(|home| home.join("Pictures")),
    ]
    .into_iter()
    .flatten()
    .collect();
    roots.dedup();
    roots
}

fn windows_only(folder: fn() -> Option<PathBuf>) -> Option<PathBuf> {
    if cfg!(windows) {
        folder()
    } else {
        None
    }
}

fn base(
    xdg: Option<OsString>,
    known_folder: Option<PathBuf>,
    home: Option<OsString>,
    under_home: &[&str],
) -> Option<PathBuf> {
    xdg.map(PathBuf::from).or(known_folder).or_else(|| {
        home.map(|h| under_home.iter().fold(PathBuf::from(h), |dir, part| dir.join(part)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xdg_wins_then_the_known_folder_then_home() {
        let known = Some(PathBuf::from("known"));
        let home = Some(OsString::from("home"));
        assert_eq!(
            base(Some("xdg".into()), known.clone(), home.clone(), &[".config"]),
            Some(PathBuf::from("xdg"))
        );
        assert_eq!(base(None, known.clone(), home.clone(), &[".config"]), known);
        assert_eq!(
            base(None, None, home, &[".local", "state"]),
            Some(PathBuf::from("home").join(".local").join("state"))
        );
    }

    #[test]
    fn a_windows_session_without_home_still_has_directories() {
        let known = Some(PathBuf::from("appdata"));
        assert_eq!(base(None, known.clone(), None, &[".config"]), known);
        assert_eq!(base(None, None, None, &[".config"]), None);
    }
}
