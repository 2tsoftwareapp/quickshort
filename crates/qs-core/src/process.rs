//! Spawning the console tools the GUI binaries rely on.

use std::path::Path;
use std::process::Command;

/// A [`Command`] for a console program started by a GUI process.
///
/// Windows otherwise opens a console window for it, which pops up over the
/// app and, during a recording, is captured in place of the screen.
///
/// The program name is resolved against the well-known install locations
/// when PATH misses it: a GUI app started by launchd / a desktop session
/// gets a stripped PATH (`/usr/bin:/bin:…`), so a Homebrew ffmpeg or a
/// user-local tesseract is invisible there even though the very same
/// binary runs fine from a terminal.
pub fn background_command(program: &str) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut command = Command::new(resolve_program(program));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Resolve `program` to an absolute path when it is missing from PATH but
/// present in a well-known location. PATH itself wins when it can answer —
/// the user's environment outranks any guess of ours. Unknown programs come
/// back unchanged so the spawn error message keeps the honest name.
fn resolve_program(program: &str) -> std::path::PathBuf {
    if program.contains('/') || program.contains('\\') {
        return program.into();
    }
    let on_path = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .unwrap_or_default();
    if probe(program, &on_path).is_some() {
        return program.into();
    }
    let mut fallbacks: Vec<std::path::PathBuf> = Vec::new();
    if cfg!(unix) {
        // user-local installs first: they are the most deliberate choice
        // a user can make, and they keep working when a package manager's
        // dependencies rot underneath its own binary
        if let Some(home) = std::env::var_os("HOME") {
            fallbacks.push(Path::new(&home).join(".local/bin"));
        }
    }
    if cfg!(target_os = "macos") {
        // arm64 Homebrew, intel Homebrew
        fallbacks.push("/opt/homebrew/bin".into());
        fallbacks.push("/usr/local/bin".into());
    }
    if cfg!(unix) {
        fallbacks.push("/usr/local/bin".into());
    }
    probe(program, &fallbacks).unwrap_or_else(|| program.into())
}

/// First `dir/program` that exists as a file, scanning `dirs` in order.
fn probe(program: &str, dirs: &[std::path::PathBuf]) -> Option<std::path::PathBuf> {
    dirs.iter()
        .map(|d| d.join(program))
        .find(|p| p.is_file())
}

/// Spawn `command`, then reap it on a detached thread. Helpers like
/// `xdg-open` exit within milliseconds and would otherwise sit as
/// `<defunct>` children of a tray app that runs for days.
pub fn spawn_detached(command: &mut Command) -> std::io::Result<()> {
    let mut child = command.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Open `url` in the default browser. Kept separate from [`open_path`]:
/// Windows explorer.exe treats a URL containing `?`/`&` as a file path
/// and opens File Explorer instead.
pub fn open_url(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    return spawn_detached(background_command("open").arg(url));
    #[cfg(target_os = "windows")]
    return spawn_detached(
        background_command("rundll32").args(["url.dll,FileProtocolHandler", url]),
    );
    #[cfg(all(unix, not(target_os = "macos")))]
    return spawn_detached(background_command("xdg-open").arg(url));
    #[allow(unreachable_code)]
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "open_url",
    ))
}

/// Open `p` with the system default handler (file manager, viewer...).
/// URLs belong in [`open_url`].
pub fn open_path(p: &Path) -> std::io::Result<()> {
    debug_assert!(
        !(p.to_str()
            .is_some_and(|s| s.starts_with("http://") || s.starts_with("https://"))),
        "open_path called with a URL; use open_url"
    );
    #[cfg(target_os = "macos")]
    return spawn_detached(background_command("open").arg(p));
    #[cfg(target_os = "windows")]
    return spawn_detached(background_command("explorer").arg(p));
    #[cfg(all(unix, not(target_os = "macos")))]
    return spawn_detached(background_command("xdg-open").arg(p));
    #[allow(unreachable_code)]
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "open_path",
    ))
}

/// Reveal `p` in the platform's file manager, selecting it where the
/// platform supports it.
pub fn reveal_in_folder(p: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    return spawn_detached(background_command("open").arg("-R").arg(p));
    #[cfg(target_os = "windows")]
    return spawn_detached(
        background_command("explorer").arg(format!("/select,{}", p.display())),
    );
    #[cfg(all(unix, not(target_os = "macos")))]
    return spawn_detached(background_command("xdg-open").arg(p.parent().unwrap_or(p)));
    #[allow(unreachable_code)]
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "reveal_in_folder",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_lookup_wins_over_fallbacks() {
        // `ls` lives in /bin — on PATH everywhere — so resolution must
        // return the bare name rather than a probed absolute path
        #[cfg(unix)]
        assert_eq!(resolve_program("ls"), Path::new("ls"));
    }

    #[test]
    fn unknown_programs_come_back_unchanged() {
        assert_eq!(
            resolve_program("qs-definitely-not-a-real-binary-9f8d"),
            Path::new("qs-definitely-not-a-real-binary-9f8d")
        );
    }

    #[test]
    fn probe_finds_files_in_order() {
        let dir = std::env::temp_dir().join("qs-probe-test");
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("qs-probe-ffmpeg");
        std::fs::write(&f, b"#!/bin/sh\n").unwrap();
        assert_eq!(probe("qs-probe-ffmpeg", std::slice::from_ref(&dir)), Some(f));
        assert_eq!(probe("qs-probe-missing", &[dir]), None);
    }
}
