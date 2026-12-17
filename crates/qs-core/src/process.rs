//! Spawning the console tools the GUI binaries rely on.

use std::path::Path;
use std::process::Command;

/// A [`Command`] for a console program started by a GUI process.
///
/// Windows otherwise opens a console window for it, which pops up over the
/// app and, during a recording, is captured in place of the screen.
pub fn background_command(program: &str) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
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
