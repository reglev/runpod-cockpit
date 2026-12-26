//! Launch the OS terminal with the validated Runpod proxy user, never an API-provided command.
use std::{
    io,
    process::{Child, Command},
};

pub(super) fn open(user: &str) -> io::Result<()> {
    let target = format!("{user}@ssh.runpod.io");
    let mut child = launch(&target)?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(target_os = "linux")]
fn launch(target: &str) -> io::Result<Child> {
    for (terminal, separator) in [
        ("xdg-terminal-exec", "--"),
        ("x-terminal-emulator", "-e"),
        ("konsole", "-e"),
        ("gnome-terminal", "--"),
        ("kitty", "--"),
        ("alacritty", "-e"),
        ("xterm", "-e"),
    ] {
        match Command::new(terminal)
            .args([separator, "ssh", target])
            .spawn()
        {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            result => return result,
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

#[cfg(target_os = "windows")]
fn launch(target: &str) -> io::Result<Child> {
    use std::os::windows::process::CommandExt;
    const CREATE_NEW_CONSOLE: u32 = 0x10;
    Command::new("ssh.exe")
        .arg(target)
        .creation_flags(CREATE_NEW_CONSOLE)
        .spawn()
}

#[cfg(target_os = "macos")]
fn launch(target: &str) -> io::Result<Child> {
    let script = "on run argv\ntell application \"Terminal\"\nactivate\ndo script (\"ssh \" & quoted form of (item 1 of argv))\nend tell\nend run";
    Command::new("osascript")
        .args(["-e", script, target])
        .spawn()
}
