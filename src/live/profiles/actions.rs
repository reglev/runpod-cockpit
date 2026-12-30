//! Stream safe progress from the shared native Rust controller.
use super::Message;
use crate::domain::{PodId, RunToken};
use iced::{
    Task,
    futures::{StreamExt, stream},
};
use runpod_plugin_api::Kind;
use runpod_workflows::{Failure as WorkflowFailure, Request};
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    Status,
    Start,
    Switch,
    Repair,
    Stop,
    Tunnel,
}

impl Action {
    pub(crate) fn retryable(self) -> bool {
        matches!(self, Self::Start | Self::Repair)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stage {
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
    pub(crate) fn advance(&mut self, line: &str) {
        let text = line.to_lowercase();
        if text.contains("fehler") || text.contains("error") || text.contains("failed") {
            *self = Self::Error;
        } else if text.contains("pod stopped")
            || text.contains("keine aktive")
            || text.contains("nichts zu stoppen")
            || text.contains("gestoppt")
        {
            *self = Self::Stopped;
        } else if text.contains("waiting for service")
            || text.contains("nicht erreichbar")
            || text.contains("nicht bereit")
            || text.contains("(noch) nicht")
        {
            *self = Self::Starting;
        } else if text.contains("service ready")
            || text.contains("erfolgreich")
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
pub(crate) fn percentage(line: &str) -> Option<u8> {
    let (prefix, _) = line.rsplit_once('%')?;
    let number = prefix
        .trim_end()
        .rsplit(|c: char| !c.is_ascii_digit() && c != '.')
        .next()?;
    let value = number.parse::<f32>().ok()?;
    (0.0..=100.0).contains(&value).then_some(value as u8)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Failure {
    Api(runpod_cockpit::runpod::Error),
    Timeout,
    Status,
    Workflow(WorkflowFailure),
    Cancelled,
}

// Diagnostic text only. The interface shows translated labels instead.
impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Api(error) => write!(f, "Runpod API error: {error:?}"),
            Self::Timeout => f.write_str("the status check timed out"),
            Self::Status => f.write_str("the profile status could not be determined"),
            Self::Workflow(error) => write!(f, "workflow failed: {error}"),
            Self::Cancelled => f.write_str("the action was cancelled"),
        }
    }
}

impl std::error::Error for Failure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Workflow(error) => Some(error),
            _ => None,
        }
    }
}

pub(crate) type Outcome = Result<(), Failure>;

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

/// The pod a destructive action was reviewed against. Its ID and name are
/// the exact pair shown at confirmation, never a fallback alias.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SourcePod {
    pub id: PodId,
    pub name: String,
}

impl SourcePod {
    /// The `(id, name)` pair expected by the workflow request.
    pub(crate) fn into_pair(self) -> (String, String) {
        (self.id.into(), self.name)
    }
}

#[derive(Debug)]
pub(crate) struct Running {
    pub token: RunToken,
    pub cancel: Arc<AtomicBool>,
    pub action: Action,
    pub kind: Kind,
    pub quiet: bool,
    pub attempt: u32,
    pub stage: Stage,
    pub started: Instant,
    pub cancelling: bool,
}

impl Running {
    pub(crate) fn elapsed(&self) -> u64 {
        self.started.elapsed().as_secs()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

pub(crate) fn launch(
    client: runpod_cockpit::runpod::Runpod,
    request: Request,
    run: &Running,
    retry: bool,
    delay: u64,
) -> Task<Message> {
    let token = run.token.clone();
    let cancel = run.cancel.clone();
    let retry = retry && run.action.retryable();
    let (tx, rx) = mpsc::unbounded_channel();
    let worker = async move {
        let mut attempt = 1;
        let outcome = loop {
            let result = runpod_workflows::run(&client, request.clone(), cancel.clone(), |line| {
                let _ = tx.send(Message::Line(token.clone(), redact(line)));
            })
            .await;
            match result {
                Err(WorkflowFailure::Capacity) if retry && attempt < 100 => {
                    let _ = tx.send(Message::RetryWait(token.clone(), attempt, delay));
                    let deadline = Instant::now() + Duration::from_secs(delay);
                    while Instant::now() < deadline && !cancel.load(Ordering::Relaxed) {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                    if cancel.load(Ordering::Relaxed) {
                        break Err(Failure::Cancelled);
                    }
                    attempt += 1;
                    let _ = tx.send(Message::RetryAttempt(token.clone(), attempt));
                }
                Err(WorkflowFailure::Cancelled) => break Err(Failure::Cancelled),
                Err(WorkflowFailure::Api(e)) => break Err(Failure::Api(e)),
                other => break other.map_err(Failure::Workflow),
            }
        };
        let _ = tx.send(Message::Finished(token, outcome));
    };
    Task::stream(
        stream::once(async move {
            tokio::spawn(worker);
            stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|m| (m, rx)) })
        })
        .flatten(),
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum VolumeState {
    #[default]
    Unknown,
    Ready,
    Full,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PodState {
    #[default]
    Unknown,
    Ready,
    Starting,
    RunningUnresponsive,
    Stopped,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TunnelState {
    #[default]
    Unknown,
    Ready,
    Missing,
    NotRequired,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TotalState {
    #[default]
    Unknown,
    Ready,
    NotReady,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProfileStatus {
    pub volume: VolumeState,
    pub pod: PodState,
    pub tunnel: TunnelState,
    pub total: TotalState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Repair {
    None,
    Volume,
    Tunnel,
    Start,
}

impl ProfileStatus {
    pub(crate) fn repair(self) -> Repair {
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Conflict {
    pub pod: String,
    pub profile: Option<String>,
    pub inplace: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Confirm {
    Tunnel,
    Start,
    Repair,
    Stop,
    InPlace,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RenameError {
    Root,
    Invalid,
    Missing,
    Exists,
    Io,
}

// Diagnostic text only. The interface shows translated labels instead.
impl std::fmt::Display for RenameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Root => "the root profile cannot be renamed",
            Self::Invalid => "the profile name is invalid",
            Self::Missing => "the profile configuration is missing",
            Self::Exists => "a profile with this name already exists",
            Self::Io => "the profile could not be renamed on disk",
        })
    }
}

impl std::error::Error for RenameError {}

pub(crate) fn valid_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 64
        && bytes[0].is_ascii_alphanumeric()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub(crate) fn rename_profile(root: &Path, old: &str, new: &str) -> Result<String, RenameError> {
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
        Ok(_) | Err(_) => return Err(RenameError::Missing),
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
        let rx = ["Pull 8%", "Pull 25.4%", "Pull 100%"];
        assert_eq!(
            rx.into_iter().filter_map(percentage).collect::<Vec<_>>(),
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
}
