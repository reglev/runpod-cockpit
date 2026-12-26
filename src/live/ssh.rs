//! Run OpenSSH inside a small terminal-only instance of the cockpit. The child
//! inherits the terminal directly so prompts, keyboard input and diagnostics work.
use runpod_cockpit::runpod::valid_proxy_user;
use std::{
    io,
    process::{Child, Command},
};

pub(super) fn open(user: &str) -> io::Result<()> {
    let mut child = launch(user)?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub(crate) fn run_console(user: &str) {
    #[cfg(target_os = "windows")]
    {
        // SAFETY: the GUI subsystem has no console by default. This takes no
        // arguments and only allocates a console for this helper process.
        unsafe {
            windows_sys::Win32::System::Console::AllocConsole();
        }
    }

    let labels = crate::Language::load().labels();
    if valid_proxy_user(user) {
        match Command::new("ssh")
            .arg(format!("{user}@ssh.runpod.io"))
            .status()
        {
            Ok(status) => match status.code() {
                Some(code) => eprintln!("\nSSH · {}: {code}", labels.exit_code),
                None => eprintln!("\nSSH · {status}"),
            },
            Err(error) => eprintln!("SSH · {}: {error}", labels.ssh_launch_error),
        }
    } else {
        eprintln!("SSH · {}", labels.invalid);
    }
    eprintln!("{}", labels.close_console);
    let _ = io::stdin().read_line(&mut String::new());
}

#[cfg(target_os = "linux")]
fn launch(user: &str) -> io::Result<Child> {
    let executable = std::env::current_exe()?;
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
            .arg(separator)
            .arg(&executable)
            .args(["--ssh-console", user])
            .spawn()
        {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            result => return result,
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

#[cfg(target_os = "windows")]
fn launch(user: &str) -> io::Result<Child> {
    Command::new(std::env::current_exe()?)
        .args(["--ssh-console", user])
        .spawn()
}

#[cfg(target_os = "macos")]
fn launch(user: &str) -> io::Result<Child> {
    let script = r#"on run argv
        set commandLine to quoted form of (item 1 of argv) & " --ssh-console " & quoted form of (item 2 of argv)
        tell application "Terminal"
            activate
            do script commandLine
        end tell
    end run"#;
    Command::new("osascript")
        .args(["-e", script])
        .arg(std::env::current_exe()?)
        .arg(user)
        .spawn()
}
