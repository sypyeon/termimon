//! Starts the desktop pet as a program of its own, which stays when the
//! terminal is closed.

use std::io::{BufRead, BufReader, Read};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
#[cfg(windows)]
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

use crate::Result;

/// The option that runs the pet itself. Not meant to be typed.
pub const OPTION: &str = "--desktop-pet";

/// Returns once the pet is out. It is no problem if it already was.
pub fn start() -> Result<()> {
    let mut pet = Command::new(std::env::current_exe()?);
    // Away from Ctrl-C in this terminal, and from its end.
    #[cfg(unix)]
    pet.process_group(0);
    #[cfg(windows)]
    pet.creation_flags(windows_sys::Win32::System::Threading::DETACHED_PROCESS);
    let mut pet = pet
        .arg(OPTION)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    // It prints one line when ready, or fails and says why.
    let mut line = String::new();
    if let Some(output) = pet.stdout.take() {
        BufReader::new(output).read_line(&mut line)?;
    }
    if !line.is_empty() {
        return Ok(());
    }
    let mut reason = String::new();
    if let Some(mut errors) = pet.stderr.take() {
        errors.read_to_string(&mut reason)?;
    }
    pet.wait()?;
    let reason = reason.trim();
    Err(reason.strip_prefix("termimon: ").unwrap_or(reason).into())
}
