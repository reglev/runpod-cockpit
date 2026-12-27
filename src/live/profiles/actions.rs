//! Run existing project workflows as local processes. Output is streamed to the
//! UI; cloud resources are never deleted implicitly by this module.
use super::Message;
use iced::Task;
use iced::futures::stream;
use runpod_plugin_api::Kind;
use std::{
    collections::VecDeque,
    io::{BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

const CAPACITY_TERMS: &[&str] = &[
    "pod-erstellung fehlgeschlagen",
    "no instances",
    "no longer any instances",
    "not available",
    "unavailable",
    "insufficient",
    "capacity",
    "out of stock",
    "no gpu",
    "keine gpu",
    "gpu nicht verfügbar",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Status,
    Start,
    Repair,
    Stop,
    Tunnel,
}

impl Action {
    fn script(self) -> &'static str {
        match self {
            Self::Status => "status.sh",
            Self::Start | Self::Repair | Self::Tunnel => "up.sh",
            Self::Stop => "down.sh",
        }
    }

    fn args(self, profile: &str) -> Vec<String> {
        let mut args = vec!["--conf".into(), profile.into()];
        if self == Self::Tunnel {
            args.push("--tunnel-only".into());
        }
        args
    }

    pub fn retryable(self) -> bool {
        matches!(self, Self::Start | Self::Repair)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Preparing,
    Provisioning,
    Downloading,
    Starting,
    Tunnel,
    Ready,
    Stopped,
    Error,
}

impl Stage {
    pub fn advance(&mut self, line: &str) {
        let text = line.to_lowercase();
        if text.contains("fehler") || text.contains("error") || text.contains("failed") {
            *self = Self::Error;
        } else if text.contains("keine aktive")
            || text.contains("nichts zu stoppen")
            || text.contains("gestoppt")
        {
            *self = Self::Stopped;
        } else if text.contains("nicht erreichbar")
            || text.contains("nicht bereit")
            || text.contains("(noch) nicht")
        {
            *self = Self::Starting;
        } else if text.contains("erfolgreich")
            || text.contains("erreichbar")
            || text.contains("einsatzbereit")
        {
            *self = Self::Ready;
        } else if text.contains("tunnel") {
            *self = Self::Tunnel;
        } else if text.contains("download")
            || text.contains("pull")
            || text.contains("modell")
            || text.contains("model")
            || text.contains("entpack")
            || text.contains("extract")
            || text.contains("synchron")
            || text.contains("rsync")
        {
            *self = Self::Downloading;
        } else if text.contains("pod-id")
            || text.contains("volume-id")
            || text.contains("erstelle")
            || text.contains("provision")
            || text.contains("gpu")
        {
            *self = Self::Provisioning;
        } else if text.contains("starte")
            || text.contains("warmup")
            || text.contains("server")
            || text.contains("engine")
            || text.contains("warte")
        {
            *self = Self::Starting;
        }
    }
}

// Only show progress reported by a tool, never a percentage inferred from elapsed time.
pub fn percentage(line: &str) -> Option<u8> {
    let (prefix, _) = line.rsplit_once('%')?;
    let number = prefix
        .trim_end()
        .rsplit(|c: char| !c.is_ascii_digit() && c != '.')
        .next()?;
    let value = number.parse::<f32>().ok()?;
    (0.0..=100.0).contains(&value).then_some(value as u8)
}

fn stream_lines(input: impl std::io::Read, tx: std::sync::mpsc::Sender<String>) {
    // Command-line downloaders often update one line using carriage returns.
    let mut line = Vec::new();
    for byte in BufReader::new(input).bytes().map_while(Result::ok) {
        if matches!(byte, b'\r' | b'\n') {
            if !line.is_empty()
                && tx
                    .send(String::from_utf8_lossy(&line).into_owned())
                    .is_err()
            {
                return;
            }
            line.clear();
        } else if line.len() < 8192 {
            line.push(byte);
        }
    }
    if !line.is_empty() {
        let _ = tx.send(String::from_utf8_lossy(&line).into_owned());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    MissingScript,
    Launch,
    Exit(i32),
    Cancelled,
}

pub type Outcome = Result<(), Failure>;

fn redact(line: &str) -> String {
    line.split_whitespace()
        .map(|word| {
            let lower = word.to_ascii_lowercase();
            if word.contains("rpa_")
                || word.contains("rps_")
                || word.contains("hf_")
                || lower.contains("token=")
                || lower.contains("password=")
                || word.contains("://") && word.contains('@')
            {
                "[redacted]"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub struct Running {
    pub token: Arc<()>,
    pub cancel: Arc<AtomicBool>,
    pub action: Action,
    pub kind: Kind,
    pub quiet: bool,
    pub attempt: u32,
    pub stage: Stage,
    pub started: Instant,
    pub output: VecDeque<String>,
    pub cancelling: bool,
}

impl Running {
    pub fn elapsed(&self) -> u64 {
        self.started.elapsed().as_secs()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub fn launch(
    token: Arc<()>,
    root: PathBuf,
    profile: String,
    action: Action,
    retry: bool,
    delay: u64,
    cancel: Arc<AtomicBool>,
) -> Task<Message> {
    let (tx, rx) = mpsc::unbounded_channel();
    thread::spawn(move || {
        run_worker(
            tx,
            Job {
                root,
                profile,
                action,
                retry,
                delay,
                cancel,
                token,
            },
        );
    });
    Task::stream(stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|message| (message, rx))
    }))
}

struct Job {
    root: PathBuf,
    profile: String,
    action: Action,
    retry: bool,
    delay: u64,
    cancel: Arc<AtomicBool>,
    token: Arc<()>,
}

fn run_worker(tx: mpsc::UnboundedSender<Message>, job: Job) {
    let Job {
        root,
        profile,
        action,
        retry,
        delay,
        cancel,
        token,
    } = job;
    let mut attempt = 1u32;
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = tx.send(Message::Finished(token, Err(Failure::Cancelled)));
            return;
        }
        let script = root.join(action.script());
        if !script.is_file() {
            let _ = tx.send(Message::Finished(
                token.clone(),
                Err(Failure::MissingScript),
            ));
            return;
        }
        if attempt > 1 {
            let _ = tx.send(Message::RetryAttempt(token.clone(), attempt));
        }
        let mut command = Command::new("bash");
        command
            .arg(&script)
            .args(action.args(&profile))
            .current_dir(&root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(_) => {
                let _ = tx.send(Message::Finished(token, Err(Failure::Launch)));
                return;
            }
        };
        let (line_tx, line_rx) = std::sync::mpsc::channel::<String>();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let out_tx = line_tx.clone();
        let err_tx = line_tx.clone();
        let out_reader = thread::spawn(move || {
            if let Some(stdout) = stdout {
                stream_lines(stdout, out_tx);
            }
        });
        let err_reader = thread::spawn(move || {
            if let Some(stderr) = stderr {
                stream_lines(stderr, err_tx);
            }
        });
        drop(line_tx);

        let mut capacity = false;
        let exit = loop {
            if cancel.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            match line_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(line) => {
                    let line = redact(&line);
                    if CAPACITY_TERMS
                        .iter()
                        .any(|term| line.to_lowercase().contains(term))
                    {
                        capacity = true;
                    }
                    let _ = tx.send(Message::Line(token.clone(), line));
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    thread::sleep(Duration::from_millis(30));
                }
            }
            if let Ok(Some(status)) = child.try_wait() {
                break Some(status);
            }
        };
        let _ = out_reader.join();
        let _ = err_reader.join();
        while let Ok(line) = line_rx.try_recv() {
            let line = redact(&line);
            if CAPACITY_TERMS
                .iter()
                .any(|term| line.to_lowercase().contains(term))
            {
                capacity = true;
            }
            let _ = tx.send(Message::Line(token.clone(), line));
        }
        if exit.is_none() || cancel.load(Ordering::Relaxed) {
            let _ = tx.send(Message::Finished(token, Err(Failure::Cancelled)));
            return;
        }
        let status = exit.expect("checked above");
        if status.success() {
            let _ = tx.send(Message::Finished(token, Ok(())));
            return;
        }
        if action.retryable() && retry && capacity && attempt < 100 {
            let _ = tx.send(Message::RetryWait(token.clone(), attempt, delay));
            let deadline = Instant::now() + Duration::from_secs(delay);
            while Instant::now() < deadline {
                if cancel.load(Ordering::Relaxed) {
                    let _ = tx.send(Message::Finished(token, Err(Failure::Cancelled)));
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
            attempt += 1;
            continue;
        }
        let _ = tx.send(Message::Finished(
            token,
            Err(Failure::Exit(status.code().unwrap_or(1))),
        ));
        return;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum VolumeState {
    #[default]
    Unknown,
    Ready,
    Full,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PodState {
    #[default]
    Unknown,
    Ready,
    Starting,
    RunningUnresponsive,
    Stopped,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TunnelState {
    #[default]
    Unknown,
    Ready,
    Missing,
    NotRequired,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TotalState {
    #[default]
    Unknown,
    Ready,
    NotReady,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProfileStatus {
    pub volume: VolumeState,
    pub pod: PodState,
    pub tunnel: TunnelState,
    pub total: TotalState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Repair {
    None,
    Volume,
    Tunnel,
    Start,
}

impl ProfileStatus {
    pub fn repair(self) -> Repair {
        if self.total == TotalState::Ready
            || (self.total == TotalState::Unknown
                && self.volume == VolumeState::Unknown
                && self.pod == PodState::Unknown)
        {
            Repair::None
        } else if self.volume == VolumeState::Full {
            Repair::Volume
        } else {
            match self.pod {
                PodState::Starting => Repair::None,
                PodState::Stopped | PodState::RunningUnresponsive => Repair::Start,
                PodState::Ready | PodState::Unknown => {
                    if self.tunnel == TunnelState::Missing {
                        Repair::Tunnel
                    } else {
                        Repair::Start
                    }
                }
            }
        }
    }
}

pub fn parse_status(kind: Kind, lines: &[String]) -> ProfileStatus {
    let text = lines.join("\n");
    if kind == Kind::Comfyui && !text.contains("Gesamtstatus:") {
        if !text.contains("ComfyUI:") && !text.contains("runtimeStatus=") {
            return ProfileStatus::default();
        }
        let stopped = text.contains("Pod gestoppt") || text.contains("nicht vorhanden");
        let active = !stopped
            && (text.contains("runtimeStatus=running")
                || text.contains("runtimeStatus=initializing")
                || text.contains("Image wird noch gepullt"));
        let api = text.contains("ComfyUI: erreichbar unter");
        let pod = if api {
            PodState::Ready
        } else if active {
            PodState::RunningUnresponsive
        } else {
            PodState::Stopped
        };
        return ProfileStatus {
            volume: VolumeState::Ready,
            pod,
            tunnel: TunnelState::NotRequired,
            total: if api {
                TotalState::Ready
            } else {
                TotalState::NotReady
            },
        };
    }
    let field = |label: &str| {
        lines.iter().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            (name.trim() == label).then(|| value.trim().to_owned())
        })
    };
    let volume_text = field("Volume-Bereitschaft")
        .unwrap_or_default()
        .to_uppercase();
    let volume = if volume_text.starts_with("NICHT BEREIT") && volume_text.contains("VOLL") {
        VolumeState::Full
    } else if volume_text.starts_with("BEREIT") {
        VolumeState::Ready
    } else {
        VolumeState::Unknown
    };
    let pod_text = field("Pod-Bereitschaft").unwrap_or_default();
    let pod_upper = pod_text.to_uppercase();
    let pod = if pod_upper.starts_with("BEREIT") {
        PodState::Ready
    } else if pod_upper.starts_with("STARTET") {
        PodState::Starting
    } else if pod_upper.starts_with("NICHT BEREIT") && pod_text.contains("Pod läuft") {
        PodState::RunningUnresponsive
    } else if pod_upper.starts_with("NICHT BEREIT") && pod_text.contains("Pod nicht aktiv") {
        PodState::Stopped
    } else {
        PodState::Unknown
    };
    let tunnel_text = field("Tunnel-Bereitschaft")
        .unwrap_or_default()
        .to_uppercase();
    let tunnel = if tunnel_text.starts_with("NICHT NÖTIG") {
        TunnelState::NotRequired
    } else if tunnel_text.starts_with("BEREIT") {
        TunnelState::Ready
    } else if tunnel_text.starts_with("NICHT BEREIT") {
        TunnelState::Missing
    } else {
        TunnelState::Unknown
    };
    let total_upper = field("Gesamtstatus").unwrap_or_default().to_uppercase();
    let total = if total_upper.starts_with("BEREIT") {
        TotalState::Ready
    } else if total_upper.starts_with("NICHT BEREIT") {
        TotalState::NotReady
    } else {
        TotalState::Unknown
    };
    ProfileStatus {
        volume,
        pod,
        tunnel,
        total,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    pub pod: String,
    pub profile: Option<String>,
    pub inplace: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirm {
    Start,
    Repair,
    Stop,
    InPlace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenameError {
    Root,
    Invalid,
    Missing,
    Exists,
    Io,
}

pub fn valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && bytes[0].is_ascii_alphanumeric()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub fn rename_profile(root: &Path, old: &str, new: &str) -> Result<String, RenameError> {
    let new = new.trim();
    if old == "@root" || old == "config.env" {
        return Err(RenameError::Root);
    }
    if !valid_name(new) || new == "config.env" || new == "@root" {
        return Err(RenameError::Invalid);
    }
    if new == old {
        return Ok(new.to_owned());
    }
    let conf = root.join("conf");
    let old_dir = conf.join(old);
    let old_config = old_dir.join("config.env");
    match std::fs::symlink_metadata(&old_config) {
        Ok(meta) if meta.file_type().is_file() && !meta.file_type().is_symlink() => {}
        Ok(_) => return Err(RenameError::Missing),
        Err(_) => return Err(RenameError::Missing),
    }
    let new_dir = conf.join(new);
    if std::fs::symlink_metadata(&new_dir).is_ok() {
        return Err(RenameError::Exists);
    }
    let active = root.join(".active-conf");
    let old_abs = old_config.canonicalize().map_err(|_| RenameError::Io)?;
    let active_matches = match std::fs::read_to_string(&active) {
        Ok(text) => {
            let raw = text.trim();
            if raw.is_empty() {
                false
            } else {
                let old_config_text = old_config.to_string_lossy();
                let path = Path::new(raw);
                let resolved = if path.is_absolute() {
                    path.canonicalize().ok()
                } else {
                    (root.join(path)).canonicalize().ok()
                };
                raw == old
                    || raw == format!("conf/{old}/config.env")
                    || raw == old_config_text
                    || resolved.as_ref() == Some(&old_abs)
            }
        }
        Err(_) => false,
    };
    std::fs::rename(&old_dir, &new_dir).map_err(|_| RenameError::Io)?;
    if active_matches {
        std::fs::write(&active, format!("conf/{new}/config.env\n")).map_err(|_| RenameError::Io)?;
    }
    Ok(new.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(items: &[&str]) -> Vec<String> {
        items.iter().map(|line| (*line).to_owned()).collect()
    }

    #[test]
    fn parses_llm_status_variants() {
        let ready = parse_status(
            Kind::Llm,
            &lines(&[
                "Volume-Bereitschaft: BEREIT (12 GB frei)",
                "Pod-Bereitschaft: BEREIT",
                "Tunnel-Bereitschaft: BEREIT",
                "Gesamtstatus: BEREIT",
            ]),
        );
        assert_eq!(
            ready,
            ProfileStatus {
                volume: VolumeState::Ready,
                pod: PodState::Ready,
                tunnel: TunnelState::Ready,
                total: TotalState::Ready,
            }
        );

        let tunnel_missing = parse_status(
            Kind::Llm,
            &lines(&[
                "Volume-Bereitschaft: BEREIT",
                "Pod-Bereitschaft: BEREIT",
                "Tunnel-Bereitschaft: NICHT BEREIT (kein Tunnel)",
                "Gesamtstatus: NICHT BEREIT",
            ]),
        );
        assert_eq!(
            tunnel_missing,
            ProfileStatus {
                volume: VolumeState::Ready,
                pod: PodState::Ready,
                tunnel: TunnelState::Missing,
                total: TotalState::NotReady,
            }
        );

        let volume_full = parse_status(
            Kind::Llm,
            &lines(&[
                "Volume-Bereitschaft: NICHT BEREIT - VOLL",
                "Pod-Bereitschaft: BEREIT",
                "Tunnel-Bereitschaft: BEREIT",
                "Gesamtstatus: NICHT BEREIT",
            ]),
        );
        assert_eq!(
            volume_full,
            ProfileStatus {
                volume: VolumeState::Full,
                pod: PodState::Ready,
                tunnel: TunnelState::Ready,
                total: TotalState::NotReady,
            }
        );

        let starting = parse_status(
            Kind::Llm,
            &lines(&[
                "Volume-Bereitschaft: BEREIT",
                "Pod-Bereitschaft: STARTET (Container startet)",
                "Tunnel-Bereitschaft: NICHT NÖTIG",
                "Gesamtstatus: NICHT BEREIT",
            ]),
        );
        assert_eq!(
            starting,
            ProfileStatus {
                volume: VolumeState::Ready,
                pod: PodState::Starting,
                tunnel: TunnelState::NotRequired,
                total: TotalState::NotReady,
            }
        );
    }

    #[test]
    fn parses_comfyui_status_ready_and_stopped() {
        let ready = parse_status(
            Kind::Comfyui,
            &lines(&[
                "ComfyUI: erreichbar unter http://127.0.0.1:8188",
                "runtimeStatus=running",
            ]),
        );
        assert_eq!(
            ready,
            ProfileStatus {
                volume: VolumeState::Ready,
                pod: PodState::Ready,
                tunnel: TunnelState::NotRequired,
                total: TotalState::Ready,
            }
        );

        let stopped = parse_status(
            Kind::Comfyui,
            &lines(&[
                "Pod gestoppt",
                "runtimeStatus=stopped",
                "ComfyUI: nicht erreichbar",
            ]),
        );
        assert_eq!(
            stopped,
            ProfileStatus {
                volume: VolumeState::Ready,
                pod: PodState::Stopped,
                tunnel: TunnelState::NotRequired,
                total: TotalState::NotReady,
            }
        );
    }

    #[test]
    fn repair_choices_follow_root_causes() {
        let ready = ProfileStatus {
            volume: VolumeState::Full,
            tunnel: TunnelState::Missing,
            total: TotalState::Ready,
            ..ProfileStatus::default()
        };
        assert_eq!(ready.repair(), Repair::None);

        let volume_full = ProfileStatus {
            volume: VolumeState::Full,
            tunnel: TunnelState::Missing,
            total: TotalState::NotReady,
            ..ProfileStatus::default()
        };
        assert_eq!(volume_full.repair(), Repair::Volume);

        let tunnel_missing = ProfileStatus {
            volume: VolumeState::Ready,
            pod: PodState::Ready,
            tunnel: TunnelState::Missing,
            total: TotalState::NotReady,
        };
        assert_eq!(tunnel_missing.repair(), Repair::Tunnel);

        let start = ProfileStatus {
            volume: VolumeState::Ready,
            pod: PodState::Stopped,
            tunnel: TunnelState::Ready,
            total: TotalState::NotReady,
        };
        assert_eq!(start.repair(), Repair::Start);
        let no_api = ProfileStatus {
            volume: VolumeState::Ready,
            pod: PodState::RunningUnresponsive,
            tunnel: TunnelState::Missing,
            total: TotalState::NotReady,
        };
        assert_eq!(no_api.repair(), Repair::Start);
        assert_eq!(ProfileStatus::default().repair(), Repair::None);
    }

    #[test]
    fn progress_survives_carriage_returns_and_negative_readiness() {
        let (tx, rx) = std::sync::mpsc::channel();
        stream_lines(&b"Pull 8%\rPull 25.4%\r\nPull 100%"[..], tx);
        assert_eq!(
            rx.iter().filter_map(|s| percentage(&s)).collect::<Vec<_>>(),
            [8, 25, 100]
        );
        assert_eq!(percentage("101%"), None);
        let mut stage = Stage::default();
        stage.advance("ComfyUI: (noch) nicht erreichbar");
        assert_ne!(stage, Stage::Ready);
    }

    #[test]
    fn stage_advances_through_lifecycle() {
        let mut stage = Stage::default();
        assert_eq!(stage, Stage::Preparing);

        stage.advance("Erstelle Pod und Volume");
        assert_eq!(stage, Stage::Provisioning);

        stage.advance("Modell wird heruntergeladen");
        assert_eq!(stage, Stage::Downloading);

        stage.advance("Server startet");
        assert_eq!(stage, Stage::Starting);

        stage.advance("Tunnel wird aufgebaut");
        assert_eq!(stage, Stage::Tunnel);

        stage.advance("Alles erfolgreich");
        assert_eq!(stage, Stage::Ready);

        stage.advance("ohne bekanntes Schlüsselwort");
        assert_eq!(stage, Stage::Ready);

        stage.advance("Fehler beim Start");
        assert_eq!(stage, Stage::Error);

        stage.advance("Gestoppt");
        assert_eq!(stage, Stage::Stopped);
    }

    #[test]
    fn redacts_secrets_but_keeps_plain_urls() {
        assert_eq!(
            redact("api rpa_secret hf_abc token=value"),
            "api [redacted] [redacted] [redacted]"
        );
        assert_eq!(redact("TOKEN=secret"), "[redacted]");
        assert_eq!(
            redact("curl https://user:pass@example.com/v1"),
            "curl [redacted]"
        );
        assert_eq!(redact("https://example.com/v1"), "https://example.com/v1");
    }

    #[test]
    fn rename_profile_updates_direct_id_active_conf() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("conf/old")).unwrap();
        std::fs::write(root.path().join("conf/old/config.env"), "ENGINE=llm\n").unwrap();
        std::fs::write(root.path().join(".active-conf"), "old").unwrap();

        assert_eq!(
            rename_profile(root.path(), "old", "new"),
            Ok("new".to_owned())
        );
        assert!(!root.path().join("conf/old").exists());
        assert_eq!(
            std::fs::read_to_string(root.path().join("conf/new/config.env")).unwrap(),
            "ENGINE=llm\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join(".active-conf")).unwrap(),
            "conf/new/config.env\n"
        );
    }

    #[test]
    fn rename_profile_updates_path_form_active_conf() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("conf/old")).unwrap();
        std::fs::write(root.path().join("conf/old/config.env"), "ENGINE=llm\n").unwrap();
        std::fs::write(root.path().join(".active-conf"), "conf/old/config.env\n").unwrap();

        assert_eq!(
            rename_profile(root.path(), "old", "new"),
            Ok("new".to_owned())
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join(".active-conf")).unwrap(),
            "conf/new/config.env\n"
        );
    }

    #[test]
    fn rename_profile_preserves_unrelated_active_conf() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("conf/old")).unwrap();
        std::fs::write(root.path().join("conf/old/config.env"), "ENGINE=llm\n").unwrap();
        std::fs::create_dir_all(root.path().join("conf/other")).unwrap();
        std::fs::write(root.path().join("conf/other/config.env"), "ENGINE=llm\n").unwrap();
        std::fs::write(root.path().join(".active-conf"), "conf/other/config.env\n").unwrap();

        assert_eq!(
            rename_profile(root.path(), "old", "new"),
            Ok("new".to_owned())
        );
        assert!(
            std::fs::read_to_string(root.path().join(".active-conf"))
                .unwrap()
                .eq("conf/other/config.env\n")
        );
    }

    #[test]
    fn rename_profile_rejects_root_invalid_existing_and_missing() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("conf/old")).unwrap();
        std::fs::write(root.path().join("conf/old/config.env"), "ENGINE=llm\n").unwrap();
        std::fs::create_dir_all(root.path().join("conf/existing")).unwrap();
        std::fs::write(root.path().join("conf/existing/config.env"), "ENGINE=llm\n").unwrap();
        std::fs::write(root.path().join(".active-conf"), "old").unwrap();

        assert_eq!(
            rename_profile(root.path(), "@root", "new"),
            Err(RenameError::Root)
        );
        assert_eq!(
            rename_profile(root.path(), "config.env", "new"),
            Err(RenameError::Root)
        );
        assert_eq!(
            rename_profile(root.path(), "old", ""),
            Err(RenameError::Invalid)
        );
        assert_eq!(
            rename_profile(root.path(), "old", "../escape"),
            Err(RenameError::Invalid)
        );
        assert_eq!(
            rename_profile(root.path(), "old", "bad name"),
            Err(RenameError::Invalid)
        );
        assert_eq!(
            rename_profile(root.path(), "old", "config.env"),
            Err(RenameError::Invalid)
        );
        assert_eq!(
            rename_profile(root.path(), "old", "@root"),
            Err(RenameError::Invalid)
        );
        assert_eq!(
            rename_profile(root.path(), "old", "existing"),
            Err(RenameError::Exists)
        );
        assert_eq!(
            rename_profile(root.path(), "missing", "new"),
            Err(RenameError::Missing)
        );

        assert!(root.path().join("conf/old/config.env").is_file());
        assert!(root.path().join("conf/existing/config.env").is_file());
        assert!(!root.path().join("conf/new").exists());
        assert_eq!(
            std::fs::read_to_string(root.path().join(".active-conf")).unwrap(),
            "old"
        );
    }

    #[test]
    fn runner_streams_status_output_and_redacts_secrets() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(
            root.path().join("status.sh"),
            "#!/usr/bin/env bash\n\
             printf 'args:%s\\n' \"$*\"\n\
             printf 'Volume-Bereitschaft: BEREIT\\n'\n\
             printf 'Token: hf_secret\\n'\n",
        )
        .unwrap();

        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let token = Arc::new(());
        let cancel = Arc::new(AtomicBool::new(false));
        run_worker(
            tx,
            Job {
                root: root.path().to_path_buf(),
                profile: "prod".into(),
                action: Action::Status,
                retry: false,
                delay: 0,
                cancel,
                token: token.clone(),
            },
        );

        let mut output = Vec::new();
        let mut finished = None;
        while let Ok(message) = rx.try_recv() {
            match message {
                Message::Line(message_token, line) => {
                    assert!(Arc::ptr_eq(&message_token, &token));
                    output.push(line);
                }
                Message::Finished(message_token, outcome) => {
                    assert!(Arc::ptr_eq(&message_token, &token));
                    assert!(finished.is_none());
                    finished = Some(outcome);
                }
                other => panic!("unexpected message: {other:?}"),
            }
        }
        assert_eq!(
            output,
            lines(&[
                "args:--conf prod",
                "Volume-Bereitschaft: BEREIT",
                "Token: [redacted]",
            ])
        );
        assert_eq!(finished, Some(Ok(())));
    }
}
