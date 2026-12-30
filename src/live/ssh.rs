//! Run OpenSSH inside a small terminal-only instance of the cockpit. The child
//! inherits the terminal directly so prompts, keyboard input and diagnostics work.
use runpod_cockpit::runpod::valid_proxy_user;
use std::{
    fmt, io,
    path::Path,
    process::{Child, Command},
};

/// Only known identity names cross the process boundary. OpenSSH reads the key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Identity {
    Runpodctl,
    Legacy,
    OpenSsh,
}

impl Identity {
    fn name(self) -> &'static str {
        match self {
            Self::Runpodctl => "runpodctl-ssh-key",
            Self::Legacy => "RunPod-Key-Go",
            Self::OpenSsh => "OpenSSH",
        }
    }

    fn from_name(value: &str) -> Option<Self> {
        [Self::Runpodctl, Self::Legacy, Self::OpenSsh]
            .into_iter()
            .find(|key| key.name() == value)
    }

    fn command(self, user: &str) -> Command {
        let mut ssh = Command::new("ssh");
        if self != Self::OpenSsh {
            ssh.args(["-o", "IdentitiesOnly=yes", "-i"])
                .arg(format!("~/.runpod/ssh/{}", self.name()));
        }
        ssh.arg(format!("{user}@ssh.runpod.io"));
        ssh
    }

    pub(super) fn clipboard(self, user: &str) -> String {
        let ssh = self.command(user);
        let mut parts = vec!["ssh"];
        parts.extend(ssh.get_args().filter_map(|arg| arg.to_str()));
        parts.join(" ")
    }
}

impl fmt::Display for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

#[derive(Debug)]
pub(crate) struct Identities {
    pub choices: Vec<Identity>,
    pub selected: Identity,
}

impl Identities {
    pub(crate) fn demo() -> Self {
        Self {
            choices: vec![Identity::OpenSsh],
            selected: Identity::OpenSsh,
        }
    }

    fn discover(home: Option<&Path>) -> Self {
        let mut choices = Vec::new();
        if let Some(home) = home {
            for key in [Identity::Runpodctl, Identity::Legacy] {
                if home.join(".runpod/ssh").join(key.name()).is_file() {
                    choices.push(key);
                }
            }
        }
        choices.push(Identity::OpenSsh);
        Self {
            selected: choices[0],
            choices,
        }
    }
}

impl Default for Identities {
    fn default() -> Self {
        Self::discover(dirs::home_dir().as_deref())
    }
}

pub(super) fn open(user: &str, identity: Identity) -> io::Result<()> {
    let mut child = launch(user, identity.name())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub(crate) fn run_console(user: &str, key: &str) {
    #[cfg(target_os = "windows")]
    {
        // SAFETY: the GUI subsystem has no console by default. This takes no
        // arguments and only allocates a console for this helper process.
        unsafe {
            windows_sys::Win32::System::Console::AllocConsole();
        }
    }

    let labels = crate::Language::load().labels();
    if let Some(identity) = Identity::from_name(key).filter(|_| valid_proxy_user(user)) {
        eprintln!("{}: {identity}", labels.ssh_identity);
        match identity.command(user).status() {
            Ok(status) => match status.code() {
                Some(code) => eprintln!("\nSSH · {}: {code}", labels.exit_code),
                None => eprintln!("\nSSH · {status}"),
            },
            Err(error) => eprintln!("SSH · {}: {error}", labels.ssh_launch_error),
        }
    } else {
        eprintln!("SSH · {}", labels.invalid);
    }
    // Only intercept Ctrl+C in the helper after SSH has exited. Terminals
    // otherwise report its default SIGINT termination as a cockpit crash.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build();
    let Ok(runtime) = runtime else {
        eprintln!("{}", labels.close_console);
        let _ = io::stdin().read_line(&mut String::new());
        return;
    };
    runtime.block_on(async {
        tokio::select! {
            biased;
            _ = tokio::signal::ctrl_c() => (),
            () = async {
                let (done, enter) = tokio::sync::oneshot::channel();
                eprintln!("{}", labels.close_console);
                std::thread::spawn(move || {
                    let _ = io::stdin().read_line(&mut String::new());
                    let _ = done.send(());
                });
                let _ = enter.await;
            } => (),
        }
    });
}

#[cfg(target_os = "linux")]
fn launch(user: &str, key: &str) -> io::Result<Child> {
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
            .args(["--ssh-console", user, key])
            .spawn()
        {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            result => return result,
        }
    }
    Err(io::ErrorKind::NotFound.into())
}

#[cfg(target_os = "windows")]
fn launch(user: &str, key: &str) -> io::Result<Child> {
    Command::new(std::env::current_exe()?)
        .args(["--ssh-console", user, key])
        .spawn()
}

#[cfg(target_os = "macos")]
fn launch(user: &str, key: &str) -> io::Result<Child> {
    let script = r#"on run argv
        set commandLine to quoted form of (item 1 of argv) & " --ssh-console " & quoted form of (item 2 of argv) & " " & quoted form of (item 3 of argv)
        tell application "Terminal"
            activate
            do script commandLine
        end tell
    end run"#;
    Command::new("osascript")
        .args(["-e", script])
        .arg(std::env::current_exe()?)
        .arg(user)
        .arg(key)
        .spawn()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_current_cli_identity_and_preserves_openssh_fallback() {
        let home = tempfile::tempdir().unwrap();
        let discover = || Identities::discover(Some(home.path()));
        assert_eq!(discover().selected, Identity::OpenSsh);
        let folder = home.path().join(".runpod/ssh");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("RunPod-Key-Go"), b"").unwrap();
        assert_eq!(discover().selected, Identity::Legacy);
        std::fs::write(folder.join("runpodctl-ssh-key"), b"").unwrap();
        assert_eq!(discover().selected, Identity::Runpodctl);
        assert_eq!(
            discover().selected.clipboard("test"),
            "ssh -o IdentitiesOnly=yes -i ~/.runpod/ssh/runpodctl-ssh-key test@ssh.runpod.io"
        );
        assert_eq!(
            Identity::OpenSsh.clipboard("test"),
            "ssh test@ssh.runpod.io"
        );
        assert!(Identity::from_name("../other").is_none());
    }
}
