//! The computer story-time runs on: starting the programs it works through (git and pandoc), and
//! the regional format Windows keeps where other systems use `LANG`.

use std::process::Command;

/// A command that starts `program`. On Windows, when story-time has no console of its own, as
/// in the desktop app, the program starts without one too: Windows would otherwise open a console
/// window for it, flashing black on the screen every time a note's history is recorded, the
/// bookshelf syncs or a book is exported. With a console, as in the CLI, the program shares it.
pub(crate) fn command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    if !has_console() {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: a console program run without a console window.
        command.creation_flags(0x0800_0000);
    }
    command
}

/// Whether story-time has a console window, which a console program it starts would share.
#[cfg(windows)]
fn has_console() -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        safe fn GetConsoleWindow() -> *mut std::ffi::c_void;
    }
    !GetConsoleWindow().is_null()
}

/// The regional format Windows is set to, such as `en-AU`: the country it names decides the
/// paper size, where other systems say it in `LANG`, which Windows doesn't set. This is the
/// region, not the display language, which is often `en-US` outside the United States.
#[cfg(windows)]
pub(crate) fn regional_format() -> Option<String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultLocaleName(name: *mut u16, size: i32) -> i32;
    }
    // LOCALE_NAME_MAX_LENGTH, the longest a locale name can be, with its closing null.
    let mut name = [0u16; 85];
    // SAFETY: Windows writes at most `size` characters into the buffer, which holds that many.
    let written = unsafe { GetUserDefaultLocaleName(name.as_mut_ptr(), name.len() as i32) };
    // The count includes the closing null; none at all means Windows couldn't say.
    let written = usize::try_from(written).ok().filter(|&n| n > 1)?;
    Some(String::from_utf16_lossy(&name[..written - 1]))
}

/// Elsewhere the regional format is in the environment, in `LC_ALL`, `LC_PAPER` or `LANG`.
#[cfg(not(windows))]
pub(crate) fn regional_format() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_what_a_program_prints() {
        // With or without a console window, as the tests may run either way.
        let Ok(output) = super::command("git").arg("--version").output() else {
            return;
        };
        assert!(String::from_utf8_lossy(&output.stdout).starts_with("git version"));
    }

    #[cfg(windows)]
    #[test]
    fn knows_the_regional_format() {
        let format = super::regional_format().expect("Windows always has a regional format");
        assert!(
            format.len() >= 2 && !format.contains('\0'),
            "a locale name such as en-AU: {format:?}"
        );
    }
}
