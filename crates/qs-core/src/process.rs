//! Spawning the console tools the GUI binaries rely on.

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
