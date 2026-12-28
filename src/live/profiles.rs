//! Local profiles with explicit project workflow actions. Configuration names
//! alone never authorize cloud operations; the user confirms every write.
pub(crate) mod actions;
pub(crate) mod plugins;
pub(super) mod probe;
mod workspace;
use super::{Event, Msg, retry::Policy};
use crate::settings;
use actions::{
    Action, Failure, Outcome, PodState, ProfileStatus, Running, Stage, TotalState, TunnelState,
    VolumeState,
};
use iced::Task;
use runpod_cockpit::runpod::Snapshot;
use runpod_plugin_api::{Catalog, Kind, Profile, catalog};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool},
    time::{Duration, Instant},
};

const MAX_LOG_LINES: usize = 500;
const AUTO_INTERVAL: Duration = Duration::from_secs(15);
const PROBE_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub enum Message {
    Plugin(plugins::Event),
    Group(Kind),
    Root(String),
    Load,
    Loaded(Kind, Arc<()>, Option<Arc<Catalog>>),
    Select(String),
    Auto(bool),
    Retry(bool),
    Delay(u64),
    Check,
    AutoCheck,
    Inspect(Arc<()>),
    Execute(Arc<()>, Box<runpod_workflows::Request>),
    ConfirmName(String),
    Checked(Arc<()>, Result<ProfileStatus, Failure>),
    Probe,
    Probed(Arc<()>, Option<bool>),
    Start,
    Stop,
    Repair,
    Cancel,
    Confirm,
    Dismiss,
    SelectActive,
    InPlace,
    RenameStart,
    RenameInput(String),
    RenameConfirm,
    RenameCancel,
    Line(Arc<()>, String),
    RetryAttempt(Arc<()>, u32),
    RetryWait(Arc<()>, u32, u64),
    Finished(Arc<()>, Outcome),
}

pub fn msg(m: Message) -> Msg {
    Msg::Live(Event::Profiles(m))
}

#[derive(Default, Serialize, Deserialize)]
pub struct Selection {
    pub root: String,
    pub id: Option<String>,
}

#[derive(Default)]
pub struct Group {
    pub selection: Selection,
    pub data: Option<Arc<Catalog>>,
    pub loading: Option<Arc<()>>,
    pub failed: bool,
}

impl Group {
    pub fn active_pod<'a>(
        &'a self,
        profile: &Profile,
        snapshot: Option<&'a Snapshot>,
    ) -> Option<&'a str> {
        let name = profile.pod_name.as_deref()?;
        let mut matches = snapshot?
            .pods
            .as_ref()
            .ok()?
            .iter()
            .filter(|p| p.name == name && active_status(&p.status));
        let pod = matches.next()?;
        matches.next().is_none().then_some(&pod.id)
    }

    pub fn selected(&self) -> Option<&Profile> {
        let id = self.selection.id.as_ref()?;
        self.data.as_ref()?.profiles.iter().find(|p| &p.id == id)
    }
}

pub struct Browser {
    pub plugins: plugins::Plugins,
    probe_token: Option<Arc<()>>,
    last_probe: Option<Instant>,
    pub diagnosing: bool,
    account: Option<String>,
    pub kind: Kind,
    pub running: Option<Running>,
    pub logs: VecDeque<String>,
    pub log_action: Option<Action>,
    pub log_status: Option<(Duration, Result<ProfileStatus, Failure>)>,
    pub log_profile: Option<String>,
    pub outcome: Option<(Action, Outcome)>,
    pub status: Option<ProfileStatus>,
    pub status_error: Option<Failure>,
    pub status_checked: Option<Instant>,
    pub pending: Option<actions::Confirm>,
    pub source: Option<(String, String)>,
    pub confirm_name: String,
    pub guard_hours: Option<u32>,
    pub renaming: Option<String>,
    pub rename_value: String,
    pub rename_error: Option<actions::RenameError>,
    pub conflict: Option<actions::Conflict>,
    pub volume_help: bool,
    pub renamed: Option<String>,
    pub retry_wait: Option<(u32, Instant)>,
    pub percent: Option<u8>,
    pub auto: bool,
    pub trusted: bool,
    pub retry: Policy,
    pub(crate) demo: bool,
    pub(crate) demo_request: Option<(Arc<()>, Box<runpod_workflows::Request>)>,
    llm: Group,
    comfy: Group,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            plugins: plugins::Plugins::default(),
            probe_token: None,
            last_probe: None,
            diagnosing: false,
            account: None,
            kind: Kind::Llm,
            running: None,
            logs: VecDeque::new(),
            log_action: None,
            log_status: None,
            log_profile: None,
            outcome: None,
            status: None,
            status_error: None,
            status_checked: None,
            pending: None,
            source: None,
            confirm_name: String::new(),
            guard_hours: None,
            renaming: None,
            rename_value: String::new(),
            rename_error: None,
            conflict: None,
            volume_help: false,
            renamed: None,
            retry_wait: None,
            percent: None,
            auto: true,
            trusted: false,
            retry: Policy::default(),
            demo: false,
            demo_request: None,
            llm: Group::default(),
            comfy: Group::default(),
        }
    }
}

type Preferences = BTreeMap<String, BTreeMap<String, Selection>>;
const FILE: &str = "profiles.json";

fn preferences() -> Preferences {
    serde_json::from_str(&settings::read(FILE)).unwrap_or_default()
}

fn load_task(kind: Kind, root: PathBuf, token: Arc<()>) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                let root = root.canonicalize().ok()?;
                catalog(&root, kind).ok().map(Arc::new)
            })
            .await
            .ok()
            .flatten()
        },
        move |data| Message::Loaded(kind, token.clone(), data),
    )
}

fn active_status(status: &str) -> bool {
    matches!(
        status,
        "RUNNING" | "STARTING" | "PROVISIONING" | "RESTARTING"
    )
}

fn config_inplace(root: &Path, id: &str, kind: Kind) -> (bool, Vec<String>) {
    let path = if kind == Kind::Llm && id == "@root" {
        root.join("config.env")
    } else {
        root.join("conf").join(id).join("config.env")
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return (false, Vec::new());
    };
    let value = |wanted: &str| {
        text.lines().find_map(|line| {
            let line = line.trim();
            let line = line.strip_prefix("export ").map_or(line, str::trim_start);
            let (key, raw) = line.split_once('=')?;
            (key.trim() == wanted).then(|| {
                raw.trim()
                    .trim_matches(|ch| ch == '"' || ch == '\'')
                    .to_owned()
            })
        })
    };
    (
        value("INPLACE_SWITCH").as_deref() == Some("1"),
        value("INPLACE_POD_NAMES")
            .map(|names| names.split_whitespace().map(str::to_owned).collect())
            .unwrap_or_default(),
    )
}

fn find_conflict(
    profile: &Profile,
    snapshot: Option<&Snapshot>,
    profiles: &[Profile],
    root: &Path,
    kind: Kind,
    demo: bool,
) -> Option<actions::Conflict> {
    let snapshot = snapshot?;
    let pods = snapshot.pods.as_ref().ok()?;
    let volumes = snapshot.volumes.as_ref().ok()?;
    let selected_pod = profile.pod_name.as_deref();
    if pods
        .iter()
        .any(|pod| active_status(&pod.status) && Some(pod.name.as_str()) == selected_pod)
    {
        return None;
    }
    let volume_name = profile.volume_name.as_deref()?;
    let volume_ids: Vec<&str> = volumes
        .iter()
        .filter(|volume| {
            volume.name == volume_name
                && profile
                    .location
                    .as_ref()
                    .is_none_or(|site| site == &volume.location)
        })
        .map(|volume| volume.id.as_str())
        .collect();
    if volume_ids.is_empty() {
        return None;
    }
    for pod in pods.iter().filter(|pod| active_status(&pod.status)) {
        let uses_volume = pod.mounts.as_ref().is_some_and(|mounts| {
            mounts
                .network
                .iter()
                .any(|mount| volume_ids.contains(&mount.volume_id.as_str()))
        });
        if uses_volume {
            let other = profiles
                .iter()
                .find(|profile| profile.pod_name.as_deref() == Some(pod.name.as_str()));
            let inplace = !demo
                && kind == Kind::Llm
                && other.is_some_and(|other| {
                    other.volume_name == profile.volume_name
                        && other.location == profile.location
                        && [profile, other].iter().all(|item| {
                            let (enabled, names) = config_inplace(root, &item.id, kind);
                            enabled
                                && names.contains(&pod.name)
                                && profile
                                    .pod_name
                                    .as_ref()
                                    .is_some_and(|name| names.contains(name))
                        })
                });
            return Some(actions::Conflict {
                pod: pod.name.clone(),
                profile: other.map(|profile| profile.id.clone()),
                inplace,
            });
        }
    }
    None
}

impl Browser {
    pub(crate) fn demo() -> Self {
        let mut browser = Self {
            account: Some(crate::demo::ACCOUNT_ID.into()),
            kind: Kind::Llm,
            trusted: true,
            auto: true,
            demo: true,
            ..Self::default()
        };
        let llm = crate::demo::catalog(Kind::Llm);
        let comfy = crate::demo::catalog(Kind::Comfyui);
        browser.llm = Group {
            selection: Selection {
                root: "/demo/llm-studio".into(),
                id: Some("inference".into()),
            },
            data: Some(llm),
            loading: None,
            failed: false,
        };
        browser.comfy = Group {
            selection: Selection {
                root: "/demo/comfyui-studio".into(),
                id: Some("studio".into()),
            },
            data: Some(comfy),
            loading: None,
            failed: false,
        };
        browser.plugins.saved = crate::demo::plugins();
        let snapshot = crate::demo::snapshot();
        if let Some(profile) = browser.llm.selected() {
            let status = crate::demo::profile_status(profile, Kind::Llm, &snapshot);
            browser.status = Some(status);
            browser.status_checked = Some(Instant::now());
            browser.log_action = Some(Action::Status);
            browser.log_profile = Some(profile.id.clone());
            browser.log_status = Some((crate::demo::status_duration(), Ok(status)));
        }
        browser
    }

    pub(crate) fn demo_load(&mut self, kind: Kind) {
        let data = crate::demo::catalog(kind);
        let group = self.group(kind);
        group.loading = None;
        group.failed = false;
        if group.selected().is_none() {
            group.selection.id = data
                .active
                .clone()
                .or_else(|| data.profiles.first().map(|profile| profile.id.clone()));
        }
        group.data = Some(data);
        self.trusted = true;
        if self.kind == kind {
            let renamed = self.renamed.clone();
            self.invalidate_status();
            self.renamed = renamed;
        }
    }

    pub(crate) fn demo_rename_confirm(&mut self) {
        let Some(old) = self.renaming.take() else {
            return;
        };
        let new = self.rename_value.trim().to_owned();
        let error = if old == "@root" || old == "config.env" {
            Some(actions::RenameError::Root)
        } else if !actions::valid_name(&new) || new == "config.env" || new == "@root" {
            Some(actions::RenameError::Invalid)
        } else {
            let group = self.current();
            let Some(data) = &group.data else {
                self.renaming = None;
                return;
            };
            if group.selection.id.as_deref() != Some(old.as_str()) {
                Some(actions::RenameError::Missing)
            } else if data.profiles.iter().any(|profile| profile.id == new) {
                Some(actions::RenameError::Exists)
            } else {
                None
            }
        };
        if let Some(error) = error {
            self.renaming = Some(old);
            self.rename_error = Some(error);
            return;
        }
        let kind = self.kind;
        let group = self.group(kind);
        if let Some(data) = &mut group.data {
            let data = Arc::make_mut(data);
            if let Some(profile) = data.profiles.iter_mut().find(|profile| profile.id == old) {
                profile.id = new.clone();
            }
            if data.active.as_deref() == Some(old.as_str()) {
                data.active = Some(new.clone());
            }
        }
        group.selection.id = Some(new.clone());
        self.rename_value.clear();
        self.rename_error = None;
        self.invalidate_status();
        self.renamed = Some(new);
        self.outcome = None;
        self.volume_help = false;
    }

    pub fn mutating(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|r| r.action != Action::Status)
    }
    pub fn open(&mut self, account: &str) {
        if self.demo || self.account.as_deref() == Some(account) {
            return;
        }
        let mut prefs = preferences().remove(account).unwrap_or_default();
        let mut group = |kind: Kind, path: &str| Group {
            selection: prefs.remove(kind.id()).unwrap_or_else(|| Selection {
                root: path.into(),
                id: None,
            }),
            ..Group::default()
        };
        let plugins = plugins::Plugins::load(account);
        let kind = plugins
            .saved
            .last()
            .map_or(Kind::Llm, plugins::Plugin::kind);
        *self = Self {
            account: Some(account.into()),
            plugins,
            kind,
            llm: group(Kind::Llm, "../runpod-plugins/llm"),
            comfy: group(Kind::Comfyui, "../runpod-plugins/comfyui"),
            ..Self::default()
        };
    }

    pub fn current(&self) -> &Group {
        match self.kind {
            Kind::Llm => &self.llm,
            Kind::Comfyui => &self.comfy,
        }
    }

    #[cfg(test)]
    pub(crate) fn current_mut(&mut self) -> &mut Group {
        self.group(self.kind)
    }

    fn group(&mut self, kind: Kind) -> &mut Group {
        match kind {
            Kind::Llm => &mut self.llm,
            Kind::Comfyui => &mut self.comfy,
        }
    }

    fn invalidate_status(&mut self) {
        self.reset_probe();
        self.status = None;
        self.status_error = None;
        self.status_checked = None;
        self.outcome = None;
        self.conflict = None;
        self.volume_help = false;
        self.retry_wait = None;
        self.renamed = None;
        self.logs.clear();
        self.log_status = None;
        self.log_action = None;
        self.log_profile = None;
    }

    fn cancel_status_check(&mut self) {
        self.reset_probe();
        if self
            .running
            .as_ref()
            .is_some_and(|running| running.action == Action::Status)
        {
            self.running.take();
            self.retry_wait = None;
            self.percent = None;
            self.log_action = None;
            self.log_profile = None;
        }
    }

    pub fn activity(&self) -> crate::design::Activity {
        use crate::design::Activity;
        if let Some(run) = &self.running
            && run.action != Action::Status
        {
            return if run.stage == Stage::Error {
                Activity::Error
            } else if run.cancelling {
                Activity::Warning
            } else {
                Activity::Starting
            };
        }
        if self.current().failed
            || self.status_error.is_some()
            || self
                .outcome
                .is_some_and(|(action, result)| action != Action::Status && result.is_err())
        {
            return Activity::Error;
        }
        if self.diagnosing {
            return Activity::Warning;
        }
        if self.conflict.is_some() {
            return Activity::Other;
        }
        if let Some(report) = self.status {
            return match (report.volume, report.pod, report.tunnel, report.total) {
                (VolumeState::Full, ..) => Activity::Warning,
                (_, PodState::Starting, ..) => Activity::Starting,
                (_, PodState::Stopped, ..) => Activity::Idle,
                (_, PodState::RunningUnresponsive, ..) => Activity::Warning,
                (_, _, TunnelState::Missing, _) => Activity::Warning,
                (_, _, _, TotalState::Ready) => Activity::Ready,
                (_, _, _, TotalState::NotReady) => Activity::Warning,
                _ => Activity::Idle,
            };
        }
        if self
            .running
            .as_ref()
            .is_some_and(|run| run.action == Action::Status)
        {
            Activity::Starting
        } else if self.renamed.is_some() {
            Activity::Ready
        } else if self.pending.is_some() {
            Activity::Warning
        } else {
            Activity::Idle
        }
    }

    pub(super) fn selected_context(&self) -> Option<(Kind, Profile, PathBuf)> {
        let group = self.current();
        let profile = group.selected()?.clone();
        Some((self.kind, profile, PathBuf::from(&group.selection.root)))
    }

    fn save_selection(&self, account: &str) {
        if cfg!(test) || self.demo {
            return;
        }
        let mut prefs = preferences();
        prefs.entry(account.to_owned()).or_default().insert(
            self.kind.id().into(),
            Selection {
                root: self.current().selection.root.clone(),
                id: self.current().selection.id.clone(),
            },
        );
        if let Ok(json) = serde_json::to_string(&prefs) {
            let _ = settings::write(FILE, &json);
        }
    }

    fn reset_probe(&mut self) {
        self.probe_token = None;
        self.last_probe = None;
        self.diagnosing = false;
    }

    fn probe(&mut self, snapshot: Option<&Snapshot>) -> Task<Message> {
        self.last_probe = Some(Instant::now());
        let Some((Kind::Llm, profile, root)) = self.selected_context() else {
            return Task::none();
        };
        let Some(pod) = self
            .current()
            .active_pod(&profile, snapshot)
            .map(str::to_owned)
        else {
            return Task::none();
        };
        let token = Arc::new(());
        self.probe_token = Some(token.clone());
        Task::perform(
            async move { probe::check(&root, &profile.id, &pod).await },
            move |result| Message::Probed(token.clone(), result),
        )
    }

    fn start_action(&mut self, action: Action, quiet: bool) -> Task<Message> {
        let Some((kind, profile, root)) = self.selected_context() else {
            return Task::none();
        };
        let cancel = Arc::new(AtomicBool::new(false));
        self.reset_probe();
        let token = Arc::new(());
        self.trusted = true;
        self.percent = None;
        self.running = Some(Running {
            token: token.clone(),
            cancel: cancel.clone(),
            action,
            kind,
            quiet,
            attempt: 1,
            stage: Stage::Preparing,
            started: Instant::now(),
            cancelling: false,
        });
        if !quiet {
            self.log_status = None;
            self.log_action = Some(action);
            self.log_profile = Some(profile.id.clone());
        }
        self.pending = None;
        self.renaming = None;
        self.retry_wait = None;
        if !quiet {
            if action != Action::Status {
                self.conflict = None;
            }
            self.volume_help = false;
            self.renamed = None;
            self.logs.clear();
            self.outcome = None;
        }
        if action == Action::Status {
            return Task::done(Message::Inspect(token));
        }
        use runpod_workflows::Action as Native;
        let action = match action {
            Action::Start => Native::Start,
            Action::Switch => Native::Switch,
            Action::Repair => Native::Repair,
            Action::Tunnel => Native::Tunnel,
            Action::Stop => Native::Stop,
            Action::Status => unreachable!(),
        };
        let request = runpod_workflows::Request {
            root,
            kind,
            profile: profile.id,
            action,
            source: self.source.take(),
        };
        if self.demo {
            self.demo_request = Some((token, Box::new(request)));
            return Task::none();
        }
        Task::done(Message::Execute(token, Box::new(request)))
    }

    fn review_source(&mut self, name: Option<&str>, snapshot: Option<&Snapshot>) {
        self.confirm_name.clear();
        self.source = snapshot
            .and_then(|s| s.pods.as_ref().ok())
            .and_then(|pods| {
                let mut matches = pods.iter().filter(|p| Some(p.name.as_str()) == name);
                let pod = matches.next()?;
                matches
                    .next()
                    .is_none()
                    .then(|| (pod.id.clone(), pod.name.clone()))
            });
        self.guard_hours = if self.demo {
            None
        } else {
            self.selected_context().and_then(|(kind, p, root)| {
                runpod_workflows::guard_hours(&root, kind, &p.id)
                    .ok()
                    .flatten()
            })
        };
    }

    pub fn can_confirm(&self) -> bool {
        match self.pending {
            Some(actions::Confirm::Stop) => self
                .source
                .as_ref()
                .is_some_and(|(_, name)| !name.is_empty() && self.confirm_name == *name),
            Some(actions::Confirm::InPlace) => self.source.is_some(),
            Some(_) => true,
            None => false,
        }
    }

    pub fn setup_failed(&self) -> bool {
        matches!(
            self.outcome,
            Some((_, Err(Failure::Workflow(runpod_workflows::Failure::Setup))))
        )
    }

    fn selected_conflict(&self, snapshot: Option<&Snapshot>) -> Option<actions::Conflict> {
        let (_, profile, _) = self.selected_context()?;
        let profiles = self
            .current()
            .data
            .as_ref()
            .map_or(&[][..], |catalog| catalog.profiles.as_slice());
        let root = PathBuf::from(&self.current().selection.root);
        find_conflict(&profile, snapshot, profiles, &root, self.kind, self.demo)
    }

    fn request_start(&mut self, action: Action, snapshot: Option<&Snapshot>) -> Task<Message> {
        if self
            .running
            .as_ref()
            .is_some_and(|run| run.action != Action::Status)
            || self.pending.is_some()
            || self.renaming.is_some()
        {
            return Task::none();
        }
        let Some((_, profile, _)) = self.selected_context() else {
            return Task::none();
        };
        self.cancel_status_check();
        self.review_source(profile.pod_name.as_deref(), snapshot);
        if action != Action::Stop
            && let Some(conflict) = find_conflict(
                &profile,
                snapshot,
                self.current()
                    .data
                    .as_ref()
                    .map_or(&[][..], |catalog| catalog.profiles.as_slice()),
                Path::new(&self.current().selection.root),
                self.kind,
                self.demo,
            )
        {
            self.conflict = Some(conflict);
            return Task::none();
        }
        self.conflict = None;
        self.volume_help = false;
        self.renamed = None;
        self.pending = Some(match action {
            Action::Stop => actions::Confirm::Stop,
            Action::Repair => actions::Confirm::Repair,
            Action::Tunnel => actions::Confirm::Tunnel,
            _ => actions::Confirm::Start,
        });
        Task::none()
    }

    pub fn due(&self, now: Instant) -> Option<Message> {
        if self.demo || self.plugins.dialog.is_some() {
            return None;
        }
        let group = self.current();
        if group.data.is_none()
            && !group.failed
            && group.loading.is_none()
            && self.running.is_none()
            && self
                .plugins
                .saved
                .iter()
                .any(|p| p.kind() == self.kind && p.workspace == Path::new(&group.selection.root))
        {
            return Some(Message::Load);
        }
        if !self.auto
            || !self.trusted
            || self.current().loading.is_some()
            || self.running.is_some()
            || self.pending.is_some()
            || self.renaming.is_some()
            || self.current().selected().is_none()
        {
            return None;
        }
        if self
            .status_checked
            .is_some_and(|stamp| now.duration_since(stamp) < AUTO_INTERVAL)
        {
            if self.kind == Kind::Llm
                && self.probe_token.is_none()
                && self
                    .status
                    .is_some_and(|s| s.tunnel == TunnelState::Ready && s.total == TotalState::Ready)
                && self
                    .last_probe
                    .is_none_or(|at| now.duration_since(at) >= PROBE_INTERVAL)
            {
                return Some(Message::Probe);
            }
            return None;
        }
        Some(Message::AutoCheck)
    }

    pub fn update(&mut self, message: Message, snapshot: Option<&Snapshot>) -> Task<Message> {
        let Some(account) = self.account.clone() else {
            return Task::none();
        };
        let busy = self
            .running
            .as_ref()
            .is_some_and(|running| running.action != Action::Status);
        match message {
            Message::Plugin(event)
                if !busy
                    && self.pending.is_none()
                    && self.renaming.is_none()
                    && self.current().loading.is_none() =>
            {
                return self.plugin_event(event, &account);
            }
            Message::Plugin(_) => return Task::none(),
            _ if self.plugins.dialog.is_some() => return Task::none(),
            Message::Group(k) if !busy && self.pending.is_none() && self.renaming.is_none() => {
                self.cancel_status_check();
                self.kind = k;
                self.invalidate_status();
                self.rename_error = None;
                return Task::none();
            }
            Message::Group(_) => return Task::none(),
            Message::Root(root) if !busy && self.pending.is_none() && self.renaming.is_none() => {
                self.cancel_status_check();
                let kind = self.kind;
                self.trusted = false;
                *self.group(kind) = Group {
                    selection: Selection { root, id: None },
                    ..Group::default()
                };
                self.save_selection(&account);
                self.invalidate_status();
                self.rename_error = None;
                return Task::none();
            }
            Message::Root(_) => return Task::none(),
            Message::Load if !busy && self.pending.is_none() && self.renaming.is_none() => {
                self.cancel_status_check();
                let kind = self.kind;
                if self.demo {
                    self.demo_load(kind);
                    return Task::none();
                }
                let root_text = self.current().selection.root.clone();
                if root_text.is_empty() || self.current().loading.is_some() {
                    return Task::none();
                }
                let root =
                    std::path::absolute(&root_text).unwrap_or_else(|_| PathBuf::from(&root_text));
                if let Some(path) = root.to_str() {
                    self.group(kind).selection.root = path.into();
                }
                let token = Arc::new(());
                self.group(kind).loading = Some(token.clone());
                self.group(kind).failed = false;
                self.invalidate_status();
                self.rename_error = None;
                return load_task(kind, root, token);
            }
            Message::Load => return Task::none(),
            Message::Loaded(kind, token, data) => {
                let group = self.group(kind);
                if !group
                    .loading
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &token))
                {
                    return Task::none();
                }
                group.loading = None;
                group.data = data;
                let Some(catalog) = &group.data else {
                    group.failed = true;
                    return Task::none();
                };
                if group.selected().is_none() {
                    group.selection.id = catalog
                        .active
                        .clone()
                        .or_else(|| catalog.profiles.first().map(|profile| profile.id.clone()));
                }
                self.trusted = true;
                if self.kind == kind {
                    let renamed = self.renamed.clone();
                    self.invalidate_status();
                    self.renamed = renamed;
                }
                self.save_selection(&account);
            }
            Message::Select(id) if !busy && self.pending.is_none() && self.renaming.is_none() => {
                self.cancel_status_check();
                if !self
                    .current()
                    .data
                    .as_ref()
                    .is_some_and(|catalog| catalog.profiles.iter().any(|profile| profile.id == id))
                {
                    return Task::none();
                }
                self.current_selection().id = Some(id);
                self.save_selection(&account);
                self.invalidate_status();
                self.rename_error = None;
            }
            Message::Select(_) => return Task::none(),
            Message::Auto(value) => {
                self.auto = value;
                return Task::none();
            }
            Message::Retry(value) => {
                self.retry.enabled = value;
                return Task::none();
            }
            Message::Delay(value) => {
                self.retry.set_seconds(value);
                return Task::none();
            }
            Message::Probe if self.demo => return Task::none(),
            Message::Probe if matches!(self.due(Instant::now()), Some(Message::Probe)) => {
                return self.probe(snapshot);
            }
            Message::Probe => return Task::none(),
            Message::Probed(token, result) => {
                if !self
                    .probe_token
                    .as_ref()
                    .is_some_and(|t| Arc::ptr_eq(t, &token))
                {
                    return Task::none();
                }
                self.probe_token = None;
                if self.running.is_none()
                    && self.auto
                    && result != Some(true)
                    && self.pending.is_none()
                    && self.renaming.is_none()
                {
                    let task = self.start_action(Action::Status, true);
                    self.diagnosing = true;
                    return task;
                }
                return Task::none();
            }
            Message::Check | Message::AutoCheck => {
                let quiet = matches!(message, Message::AutoCheck);
                if self.running.is_some()
                    || self.pending.is_some()
                    || self.renaming.is_some()
                    || (quiet && (!self.auto || !self.trusted))
                {
                    return Task::none();
                }
                if self.demo {
                    let Some(snapshot) = snapshot else {
                        return Task::none();
                    };
                    let Some((kind, profile, _)) = self.selected_context() else {
                        return Task::none();
                    };
                    self.cancel_status_check();
                    let status = crate::demo::profile_status(&profile, kind, snapshot);
                    let now = Instant::now();
                    self.status = Some(status);
                    self.status_error = None;
                    self.status_checked = Some(now);
                    self.conflict = if status.pod == PodState::Stopped {
                        self.selected_conflict(Some(snapshot))
                    } else {
                        None
                    };
                    if !quiet {
                        self.logs.clear();
                        self.log_action = Some(Action::Status);
                        self.log_profile = Some(profile.id);
                        self.log_status = Some((crate::demo::status_duration(), Ok(status)));
                        self.outcome = Some((Action::Status, Ok(())));
                    }
                    return Task::none();
                }
                return self.start_action(Action::Status, quiet);
            }
            Message::Start => return self.request_start(Action::Start, snapshot),
            Message::Stop => return self.request_start(Action::Stop, snapshot),
            Message::Repair if !busy => {
                let Some(status) = self.status else {
                    return Task::none();
                };
                return match status.repair() {
                    actions::Repair::None if self.setup_failed() => {
                        self.request_start(Action::Repair, snapshot)
                    }
                    actions::Repair::None => Task::none(),
                    actions::Repair::Volume => {
                        self.volume_help = true;
                        Task::none()
                    }
                    actions::Repair::Tunnel => self.request_start(Action::Tunnel, snapshot),
                    actions::Repair::Start => self.request_start(Action::Repair, snapshot),
                };
            }
            Message::Repair => return Task::none(),
            Message::Cancel => {
                if let Some(running) = &mut self.running {
                    running.cancelling = true;
                    running
                        .cancel
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                } else {
                    self.pending = None;
                    self.renaming = None;
                }
                return Task::none();
            }
            Message::ConfirmName(value) if self.pending == Some(actions::Confirm::Stop) => {
                self.confirm_name = value;
                return Task::none();
            }
            Message::ConfirmName(_) => return Task::none(),
            Message::Confirm if !busy && self.can_confirm() => {
                if let Some((id, name)) = &self.source
                    && !snapshot
                        .and_then(|s| s.pods.as_ref().ok())
                        .is_some_and(|pods| pods.iter().any(|p| p.id == *id && p.name == *name))
                {
                    self.pending = None;
                    self.status_error =
                        Some(Failure::Workflow(runpod_workflows::Failure::Conflict));
                    return Task::none();
                }
                let Some(confirm) = self.pending.take() else {
                    return Task::none();
                };
                if !matches!(confirm, actions::Confirm::Stop | actions::Confirm::InPlace)
                    && let Some(conflict) = self.selected_conflict(snapshot)
                {
                    self.conflict = Some(conflict);
                    return Task::none();
                }
                return match confirm {
                    actions::Confirm::InPlace => self.start_action(Action::Switch, false),
                    actions::Confirm::Start => self.start_action(Action::Start, false),
                    actions::Confirm::Repair => self.start_action(Action::Repair, false),
                    actions::Confirm::Tunnel => self.start_action(Action::Tunnel, false),
                    actions::Confirm::Stop => self.start_action(Action::Stop, false),
                };
            }
            Message::Confirm => return Task::none(),
            Message::Dismiss => {
                self.pending = None;
                self.rename_error = None;
                self.renaming = None;
                self.rename_value.clear();
                self.volume_help = false;
                return Task::none();
            }
            Message::SelectActive => {
                self.cancel_status_check();
                if let Some(profile) = self.conflict.take().and_then(|conflict| conflict.profile) {
                    self.current_selection().id = Some(profile);
                    self.save_selection(&account);
                    self.invalidate_status();
                }
                return Task::none();
            }
            Message::InPlace if !busy => {
                self.cancel_status_check();
                if self
                    .conflict
                    .as_ref()
                    .is_some_and(|conflict| conflict.inplace)
                {
                    let name = self.conflict.take().map(|c| c.pod);
                    self.review_source(name.as_deref(), snapshot);
                    self.pending = Some(actions::Confirm::InPlace);
                }
                return Task::none();
            }
            Message::InPlace => return Task::none(),
            Message::RenameStart if !busy && self.pending.is_none() => {
                self.cancel_status_check();
                let Some(id) = self.current().selected().map(|profile| profile.id.clone()) else {
                    return Task::none();
                };
                if id == "@root" || id == "config.env" {
                    self.rename_error = Some(actions::RenameError::Root);
                    return Task::none();
                }
                self.rename_value = id.clone();
                self.renaming = Some(id);
                self.rename_error = None;
                self.outcome = None;
                self.volume_help = false;
                return Task::none();
            }
            Message::RenameStart => return Task::none(),
            Message::RenameInput(value) => {
                self.rename_value = value;
                self.rename_error = None;
                return Task::none();
            }
            Message::RenameCancel => {
                self.renaming = None;
                self.rename_value.clear();
                self.rename_error = None;
                return Task::none();
            }
            Message::RenameConfirm if !busy => {
                if self.demo {
                    self.demo_rename_confirm();
                    return Task::none();
                }
                let Some(old) = self.renaming.take() else {
                    return Task::none();
                };
                let root = PathBuf::from(&self.current().selection.root);
                let kind = self.kind;
                match actions::rename_profile(&root, &old, &self.rename_value) {
                    Ok(new) => {
                        self.group(kind).selection.id = Some(new.clone());
                        self.save_selection(&account);
                        self.renamed = Some(new.clone());
                        self.rename_value.clear();
                        self.rename_error = None;
                        self.invalidate_status();
                        self.renamed = Some(new);
                        let token = Arc::new(());
                        self.group(kind).loading = Some(token.clone());
                        self.group(kind).failed = false;
                        return load_task(kind, root, token);
                    }
                    Err(error) => {
                        self.renaming = Some(old);
                        self.rename_error = Some(error);
                    }
                }
                return Task::none();
            }
            Message::RenameConfirm => return Task::none(),
            Message::Line(token, line) => {
                let Some(running) = &mut self.running else {
                    return Task::none();
                };
                if !Arc::ptr_eq(&running.token, &token) {
                    return Task::none();
                }
                let previous = running.stage;
                running.stage.advance(&line);
                if previous != running.stage {
                    self.percent = None;
                }
                if let Some(percent) = actions::percentage(&line) {
                    self.percent = Some(percent);
                }
                self.retry_wait = None;
                if !running.quiet {
                    self.logs.push_back(line);
                    if self.logs.len() > MAX_LOG_LINES {
                        self.logs.pop_front();
                    }
                }
                return Task::none();
            }
            Message::RetryAttempt(token, attempt) => {
                if let Some(running) = &mut self.running
                    && Arc::ptr_eq(&running.token, &token)
                {
                    running.attempt = attempt;
                    self.percent = None;
                    running.stage = Stage::Provisioning;
                    self.retry_wait = None;
                }
                return Task::none();
            }
            Message::RetryWait(token, attempt, delay) => {
                if let Some(running) = &mut self.running
                    && Arc::ptr_eq(&running.token, &token)
                {
                    running.stage = Stage::Provisioning;
                    self.percent = None;
                    self.retry_wait =
                        Some((attempt + 1, Instant::now() + Duration::from_secs(delay)));
                }
                return Task::none();
            }
            Message::Inspect(_) | Message::Execute(..) => return Task::none(), // Dispatched with the authenticated client by App.
            Message::Checked(token, result) => {
                if !self.running.as_ref().is_some_and(|r| {
                    r.action == Action::Status
                        && r.kind == self.kind
                        && Arc::ptr_eq(&token, &r.token)
                }) {
                    return Task::none();
                }
                let running = self.running.take().expect("matched status");
                self.reset_probe();
                let now = Instant::now();
                self.last_probe = Some(now);
                self.status_checked = Some(now);
                self.status = result.ok();
                self.status_error = result.err();
                self.conflict = if self.status.is_some_and(|r| r.pod == PodState::Stopped) {
                    self.selected_conflict(snapshot)
                } else {
                    None
                };
                if !running.quiet {
                    self.log_status = Some((running.started.elapsed(), result));
                    self.outcome = Some((Action::Status, result.map(|_| ())));
                }
            }
            Message::Finished(token, result) => {
                if !self
                    .running
                    .as_ref()
                    .is_some_and(|r| r.action != Action::Status && Arc::ptr_eq(&token, &r.token))
                {
                    return Task::none();
                }
                let running = self.running.take().expect("matched action");
                self.retry_wait = None;
                self.status = None;
                self.status_error = None;
                self.status_checked = None;
                self.outcome = Some((running.action, result));
            }
        }
        Task::none()
    }

    fn current_selection(&mut self) -> &mut Selection {
        let kind = self.kind;
        &mut self.group(kind).selection
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(id: &str, pod: &str, volume: &str) -> Profile {
        Profile {
            id: id.into(),
            engine: "llm".into(),
            pod_name: Some(pod.into()),
            volume_name: Some(volume.into()),
            gpu: None,
            location: None,
        }
    }

    fn browser(root: &Path, profiles: Vec<Profile>, selected: &str) -> Browser {
        Browser {
            account: Some("acct".into()),
            kind: Kind::Llm,
            llm: Group {
                selection: Selection {
                    root: root.to_string_lossy().into_owned(),
                    id: Some(selected.into()),
                },
                data: Some(Arc::new(Catalog {
                    protocol: 1,
                    plugin: Kind::Llm.id().into(),
                    active: Some(selected.into()),
                    profiles,
                })),
                ..Group::default()
            },
            ..Browser::default()
        }
    }

    fn running(action: Action) -> Running {
        Running {
            token: Arc::new(()),
            cancel: Arc::new(AtomicBool::new(false)),
            action,
            kind: Kind::Llm,
            quiet: false,
            attempt: 1,
            stage: Stage::Preparing,
            started: Instant::now(),
            cancelling: false,
        }
    }

    fn active_snapshot() -> Snapshot {
        Snapshot {
            pods: Ok(vec![
                serde_json::from_value(serde_json::json!({
                    "name": "pod-active",
                    "id": "pod-active-id",
                    "status": "RUNNING",
                    "cost": 0.0,
                    "mounts": {
                        "network": [{ "volumeId": "vol-id", "path": "/workspace" }]
                    }
                }))
                .unwrap(),
            ]),
            volumes: Ok(vec![
                serde_json::from_value(serde_json::json!({
                    "type": "STANDARD",
                    "name": "shared",
                    "id": "vol-id",
                    "size": 10,
                    "dataCenter": "EU-CZ-1"
                }))
                .unwrap(),
            ]),
            balance: Ok(0.0),
        }
    }

    #[test]
    fn start_opens_confirm_and_cancel_clears_pending() {
        let root = tempfile::tempdir().unwrap();
        let mut browser = browser(
            root.path(),
            vec![profile("prod", "pod-prod", "shared")],
            "prod",
        );

        let _ = browser.update(Message::Start, None);
        assert_eq!(browser.pending, Some(actions::Confirm::Start));

        let _ = browser.update(Message::Cancel, None);
        assert_eq!(browser.pending, None);
    }

    #[test]
    fn stop_opens_confirm_without_volume_conflict_block() {
        let root = tempfile::tempdir().unwrap();
        let mut browser = browser(
            root.path(),
            vec![
                profile("selected", "pod-selected", "shared"),
                profile("active", "pod-active", "shared"),
            ],
            "selected",
        );
        let snapshot = active_snapshot();

        let _ = browser.update(Message::Stop, Some(&snapshot));
        assert_eq!(browser.pending, Some(actions::Confirm::Stop));
        assert_eq!(browser.conflict, None);
    }

    #[test]
    fn stop_confirm_rejects_wrong_name_missing_source_and_changed_source_id() {
        let root = tempfile::tempdir().unwrap();
        let snapshot = |id: &str, name: &str| Snapshot {
            pods: Ok(vec![
                serde_json::from_value(serde_json::json!({
                    "id": id,
                    "name": name,
                    "status": "RUNNING",
                    "cost": 0.0,
                    "mounts": {"network": []}
                }))
                .unwrap(),
            ]),
            volumes: Ok(vec![]),
            balance: Ok(0.0),
        };
        let make_browser = || {
            browser(
                root.path(),
                vec![profile("selected", "pod-selected", "shared")],
                "selected",
            )
        };

        let live = snapshot("pod-selected-id", "pod-selected");
        let mut browser = make_browser();
        let _ = browser.update(Message::Stop, Some(&live));
        assert_eq!(browser.pending, Some(actions::Confirm::Stop));
        assert!(!browser.can_confirm(), "empty name must stay disabled");
        let _ = browser.update(Message::ConfirmName("wrong-pod".into()), None);
        assert!(!browser.can_confirm(), "wrong name must stay disabled");
        let task = browser.update(Message::Confirm, Some(&live));
        assert_eq!(task.units(), 0, "wrong name must not launch a task");
        assert!(browser.running.is_none());
        assert!(browser.outcome.is_none());
        assert_eq!(browser.pending, Some(actions::Confirm::Stop));

        let other = snapshot("other-id", "other-pod");
        for source in [None, Some(&other)] {
            let mut browser = make_browser();
            let _ = browser.update(Message::Stop, source);
            assert_eq!(browser.pending, Some(actions::Confirm::Stop));
            let _ = browser.update(Message::ConfirmName("pod-selected".into()), None);
            assert!(
                !browser.can_confirm(),
                "missing source must stay disabled even with matching typed name"
            );
            let task = browser.update(Message::Confirm, Some(&live));
            assert_eq!(task.units(), 0, "missing source must not launch a task");
            assert!(browser.running.is_none());
            assert!(browser.outcome.is_none());
        }

        let ambiguous = Snapshot {
            pods: Ok(vec![
                serde_json::from_value(serde_json::json!({
                    "id": "pod-selected-id-1",
                    "name": "pod-selected",
                    "status": "RUNNING",
                    "cost": 0.0,
                    "mounts": {"network": []}
                }))
                .unwrap(),
                serde_json::from_value(serde_json::json!({
                    "id": "pod-selected-id-2",
                    "name": "pod-selected",
                    "status": "RUNNING",
                    "cost": 0.0,
                    "mounts": {"network": []}
                }))
                .unwrap(),
            ]),
            volumes: Ok(vec![]),
            balance: Ok(0.0),
        };
        let mut browser = make_browser();
        let _ = browser.update(Message::Stop, Some(&ambiguous));
        assert!(browser.source.is_none());
        let _ = browser.update(Message::ConfirmName("pod-selected".into()), None);
        assert!(!browser.can_confirm());
        let task = browser.update(Message::Confirm, Some(&ambiguous));
        assert_eq!(task.units(), 0);
        assert!(browser.running.is_none());
        assert!(browser.outcome.is_none());

        let mut browser = make_browser();
        let _ = browser.update(Message::Stop, Some(&live));
        let _ = browser.update(Message::ConfirmName("pod-selected".into()), None);
        assert!(browser.can_confirm());
        let changed = snapshot("pod-selected-new-id", "pod-selected");
        let task = browser.update(Message::Confirm, Some(&changed));
        assert_eq!(task.units(), 0, "changed source must not launch a task");
        assert!(browser.running.is_none());
        assert!(browser.outcome.is_none());
        assert_eq!(browser.pending, None);
        assert_eq!(
            browser.status_error,
            Some(Failure::Workflow(runpod_workflows::Failure::Conflict))
        );
    }

    #[test]
    fn start_detects_volume_conflict_without_pending_confirmation() {
        let root = tempfile::tempdir().unwrap();
        let mut browser = browser(
            root.path(),
            vec![
                profile("selected", "pod-selected", "shared"),
                profile("active", "pod-active", "shared"),
            ],
            "selected",
        );
        let snapshot = active_snapshot();

        let _ = browser.update(Message::Start, Some(&snapshot));
        assert_eq!(browser.pending, None);
        assert_eq!(
            browser.conflict,
            Some(actions::Conflict {
                pod: "pod-active".into(),
                profile: Some("active".into()),
                inplace: false,
            })
        );
    }

    #[test]
    fn compatible_inplace_switch_allows_inplace_and_select_active() {
        let root = tempfile::tempdir().unwrap();
        for (id, pod) in [("selected", "pod-selected"), ("active", "pod-active")] {
            let dir = root.path().join("conf").join(id);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("config.env"),
                format!(
                    "POD_NAME={pod}\nVOLUME_NAME=shared\nINPLACE_SWITCH=1\nINPLACE_POD_NAMES=\"pod-selected pod-active\"\n"
                ),
            )
            .unwrap();
        }
        let profiles = catalog(root.path(), Kind::Llm).unwrap().profiles;
        let mut browser = browser(root.path(), profiles, "selected");
        let snapshot = active_snapshot();

        let _ = browser.update(Message::Start, Some(&snapshot));
        assert_eq!(
            browser.conflict,
            Some(actions::Conflict {
                pod: "pod-active".into(),
                profile: Some("active".into()),
                inplace: true,
            })
        );

        let _ = browser.update(Message::InPlace, None);
        assert_eq!(browser.conflict, None);
        assert_eq!(browser.pending, Some(actions::Confirm::InPlace));

        let _ = browser.update(Message::Cancel, None);
        let _ = browser.update(Message::Start, Some(&snapshot));
        let _ = browser.update(Message::SelectActive, None);
        assert_eq!(browser.current().selection.id.as_deref(), Some("active"));
        assert_eq!(browser.conflict, None);
    }

    #[test]
    fn stopped_status_check_sets_inplace_conflict_without_start_and_auto_refresh_survives() {
        let root = tempfile::tempdir().unwrap();
        for (id, pod) in [("selected", "pod-selected"), ("active", "pod-active")] {
            let dir = root.path().join("conf").join(id);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("config.env"),
                format!(
                    "POD_NAME={pod}\nVOLUME_NAME=shared\nINPLACE_SWITCH=1\nINPLACE_POD_NAMES=\"pod-selected pod-active\"\n"
                ),
            )
            .unwrap();
        }
        let profiles = catalog(root.path(), Kind::Llm).unwrap().profiles;
        let mut browser = browser(root.path(), profiles, "selected");
        browser.trusted = true;
        let snapshot = active_snapshot();
        let report = ProfileStatus {
            volume: VolumeState::Ready,
            pod: PodState::Stopped,
            tunnel: TunnelState::NotRequired,
            total: TotalState::NotReady,
        };

        let _ = browser.update(Message::Check, None);
        let token = browser.running.as_ref().unwrap().token.clone();
        let _ = browser.update(Message::Checked(token, Ok(report)), Some(&snapshot));

        assert!(browser.running.is_none());
        assert_eq!(browser.pending, None);
        assert_eq!(
            browser.conflict,
            Some(actions::Conflict {
                pod: "pod-active".into(),
                profile: Some("active".into()),
                inplace: true,
            }),
            "native stopped status check should detect the compatible active sibling"
        );
        let checked = browser.status_checked.expect("status check timestamp");
        assert!(
            browser
                .due(checked + AUTO_INTERVAL)
                .is_some_and(|message| { matches!(message, Message::AutoCheck) })
        );
    }

    #[test]
    fn rename_confirm_renames_directory_active_conf_and_selection() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("conf/old")).unwrap();
        std::fs::write(root.path().join("conf/old/config.env"), "ENGINE=llm\n").unwrap();
        std::fs::write(root.path().join(".active-conf"), "old\n").unwrap();
        let mut browser = browser(
            root.path(),
            vec![profile("old", "pod-old", "shared")],
            "old",
        );

        let _ = browser.update(Message::RenameStart, None);
        assert_eq!(browser.renaming.as_deref(), Some("old"));
        let _ = browser.update(Message::RenameInput("new".into()), None);
        let _ = browser.update(Message::RenameConfirm, None);

        assert!(!root.path().join("conf/old").exists());
        assert_eq!(
            std::fs::read_to_string(root.path().join("conf/new/config.env")).unwrap(),
            "ENGINE=llm\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join(".active-conf")).unwrap(),
            "conf/new/config.env\n"
        );
        assert_eq!(browser.current().selection.id.as_deref(), Some("new"));
        assert_eq!(browser.renamed.as_deref(), Some("new"));
        assert_eq!(browser.rename_error, None);
    }

    #[test]
    fn loading_catalog_enables_automatic_status_refresh() {
        let root = tempfile::tempdir().unwrap();
        let mut browser = browser(
            root.path(),
            vec![profile("prod", "pod-prod", "shared")],
            "prod",
        );
        browser.trusted = false;
        let now = Instant::now();
        assert!(browser.due(now).is_none());
        let token = Arc::new(());
        browser.llm.loading = Some(token.clone());
        let data = browser.llm.data.clone();
        let _ = browser.update(Message::Loaded(Kind::Llm, token, data), None);
        assert!(browser.trusted);
        assert!(matches!(browser.due(now), Some(Message::AutoCheck)));
    }

    #[test]
    fn auto_status_due_respects_auto_flag_running_and_recent_check() {
        let root = tempfile::tempdir().unwrap();
        let mut browser = browser(
            root.path(),
            vec![profile("prod", "pod-prod", "shared")],
            "prod",
        );
        let now = Instant::now();

        assert!(browser.due(now).is_none());
        browser.trusted = true;
        assert!(matches!(browser.due(now), Some(Message::AutoCheck)));
        browser.auto = false;
        assert!(browser.due(now).is_none());
        browser.auto = true;
        browser.running = Some(running(Action::Status));
        assert!(browser.due(now).is_none());
        browser.running = None;
        browser.status_checked = Some(now);
        assert!(browser.due(now + Duration::from_secs(14)).is_none());
        assert!(matches!(
            browser.due(now + AUTO_INTERVAL),
            Some(Message::AutoCheck)
        ));
    }

    #[test]
    fn finished_status_ok_sets_status_and_checked_time() {
        let root = tempfile::tempdir().unwrap();
        let mut browser = browser(
            root.path(),
            vec![profile("prod", "pod-prod", "shared")],
            "prod",
        );

        let _ = browser.update(Message::Check, None);
        let token = browser.running.as_ref().unwrap().token.clone();
        let report = ProfileStatus {
            volume: VolumeState::Ready,
            pod: PodState::Ready,
            tunnel: TunnelState::Ready,
            total: TotalState::Ready,
        };
        assert_eq!(browser.status_checked, None);

        let _ = browser.update(Message::Checked(token, Ok(report)), None);
        assert!(browser.running.is_none());
        assert!(browser.status_checked.is_some());
        assert_eq!(browser.status_error, None);
        assert_eq!(browser.status, Some(report));
        assert_eq!(browser.outcome, Some((Action::Status, Ok(()))));
    }

    #[test]
    fn select_during_status_check_cancels_run_switches_profile_and_ignores_stale_finish() {
        let root = tempfile::tempdir().unwrap();
        let mut browser = browser(
            root.path(),
            vec![
                profile("prod", "pod-prod", "shared"),
                profile("archive", "pod-archive", "shared"),
            ],
            "prod",
        );
        let status_run = running(Action::Status);
        let old_token = status_run.token.clone();
        browser.running = Some(status_run);
        browser.status = Some(ProfileStatus {
            volume: VolumeState::Ready,
            pod: PodState::Ready,
            tunnel: TunnelState::Ready,
            total: TotalState::Ready,
        });
        browser.status_checked = Some(Instant::now());
        browser.outcome = Some((Action::Status, Ok(())));
        browser.logs.push_back("synthetic status output".into());
        browser.log_action = Some(Action::Status);
        browser.log_profile = Some("prod".into());

        let task = browser.update(Message::Select("archive".into()), None);
        assert_eq!(task.units(), 0);
        assert_eq!(browser.current().selection.id.as_deref(), Some("archive"));
        assert!(browser.running.is_none());
        assert_eq!(browser.status, None);
        assert_eq!(browser.status_error, None);
        assert_eq!(browser.status_checked, None);
        assert_eq!(browser.outcome, None);
        assert!(browser.logs.is_empty());
        assert_eq!(browser.log_action, None);
        assert_eq!(browser.log_profile, None);

        let _ = browser.update(Message::Finished(old_token, Ok(())), None);
        assert_eq!(browser.current().selection.id.as_deref(), Some("archive"));
        assert!(browser.running.is_none());
        assert_eq!(browser.status, None);
        assert_eq!(browser.status_error, None);
        assert_eq!(browser.status_checked, None);
        assert_eq!(browser.outcome, None);
    }

    #[test]
    fn activity_maps_ready_warning_idle_starting_and_failed_states() {
        use crate::design::Activity;

        let root = tempfile::tempdir().unwrap();
        let mut browser = browser(
            root.path(),
            vec![profile("prod", "pod-prod", "shared")],
            "prod",
        );

        browser.status = Some(ProfileStatus {
            volume: VolumeState::Ready,
            pod: PodState::Ready,
            tunnel: TunnelState::Ready,
            total: TotalState::Ready,
        });
        assert!(
            browser.activity() == Activity::Ready,
            "ready profile should map to Ready"
        );

        browser.status = Some(ProfileStatus {
            volume: VolumeState::Ready,
            pod: PodState::Ready,
            tunnel: TunnelState::Missing,
            total: TotalState::NotReady,
        });
        assert!(
            browser.activity() == Activity::Warning,
            "missing tunnel should map to Warning"
        );

        browser.status = Some(ProfileStatus {
            volume: VolumeState::Ready,
            pod: PodState::RunningUnresponsive,
            tunnel: TunnelState::Ready,
            total: TotalState::NotReady,
        });
        assert!(
            browser.activity() == Activity::Warning,
            "unresponsive pod should map to Warning"
        );

        browser.status = Some(ProfileStatus {
            volume: VolumeState::Ready,
            pod: PodState::Stopped,
            tunnel: TunnelState::NotRequired,
            total: TotalState::NotReady,
        });
        assert!(
            browser.activity() == Activity::Idle,
            "stopped pod should map to Idle"
        );

        browser.status = Some(ProfileStatus {
            volume: VolumeState::Ready,
            pod: PodState::Ready,
            tunnel: TunnelState::Ready,
            total: TotalState::Ready,
        });
        browser.running = Some(running(Action::Start));
        assert!(
            browser.activity() == Activity::Starting,
            "running non-status Start should map to Starting"
        );
        browser.running = None;

        browser.status = None;
        browser.current_mut().failed = true;
        assert!(
            browser.activity() == Activity::Error,
            "failed current group should map to Error"
        );
    }

    #[test]
    fn healthy_status_probes_after_five_seconds_and_failed_probe_offers_tunnel_repair() {
        use crate::design::Activity;

        let root = tempfile::tempdir().unwrap();
        let mut browser = browser(
            root.path(),
            vec![profile("prod", "pod-active", "shared")],
            "prod",
        );
        let snapshot = active_snapshot();
        browser.trusted = true;
        browser.auto = true;
        browser.status = Some(ProfileStatus {
            volume: VolumeState::Ready,
            pod: PodState::Ready,
            tunnel: TunnelState::Ready,
            total: TotalState::Ready,
        });
        let base = Instant::now();
        browser.status_checked = Some(base);
        browser.last_probe = Some(base);

        assert!(
            browser.due(base + Duration::from_secs(4)).is_none(),
            "probe must wait for the five second interval"
        );
        assert!(
            matches!(browser.due(base + PROBE_INTERVAL), Some(Message::Probe)),
            "healthy ready tunnel should schedule a probe after five seconds"
        );

        browser.status_checked = Some(Instant::now());
        browser.last_probe = Some(Instant::now() - PROBE_INTERVAL);
        let _ = browser.update(Message::Probe, Some(&snapshot));
        let token = browser.probe_token.clone().expect("probe started");

        let stale = Arc::new(());
        let _ = browser.update(Message::Probed(stale, Some(false)), None);
        assert!(browser.running.is_none());
        assert!(!browser.diagnosing);
        assert_eq!(browser.pending, None);
        assert!(
            browser
                .probe_token
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &token)),
            "stale probe token must be ignored"
        );

        let _ = browser.update(Message::Probed(token, Some(false)), None);
        assert!(browser.diagnosing);
        assert_eq!(browser.pending, None);
        let run = browser.running.as_ref().expect("quiet status started");
        assert_eq!(run.action, Action::Status);
        assert!(run.quiet);
        assert!(
            browser.activity() == Activity::Warning,
            "failed probe should show a warning"
        );

        let status_token = run.token.clone();
        let report = ProfileStatus {
            volume: VolumeState::Ready,
            pod: PodState::Ready,
            tunnel: TunnelState::Missing,
            total: TotalState::NotReady,
        };
        let _ = browser.update(Message::Checked(status_token, Ok(report)), None);

        assert!(browser.running.is_none());
        assert_eq!(browser.pending, None);
        assert_eq!(browser.outcome, None);
        let status = browser.status.expect("status stored");
        assert_eq!(status, report);
        assert_eq!(status.pod, PodState::Ready);
        assert_eq!(status.tunnel, TunnelState::Missing);
        assert_eq!(status.total, TotalState::NotReady);
        assert_eq!(status.repair(), actions::Repair::Tunnel);
        assert!(
            browser.activity() == Activity::Warning,
            "missing tunnel should show a warning"
        );

        let task = browser.update(Message::Repair, None);
        assert_eq!(task.units(), 0);
        assert_eq!(browser.pending, Some(actions::Confirm::Tunnel));
        assert!(
            browser.running.is_none(),
            "tunnel repair must wait for confirmation instead of mutating automatically"
        );
    }

    #[test]
    fn active_pod_uses_active_snapshot_and_ignores_empty_snapshot() {
        let root = tempfile::tempdir().unwrap();
        let browser = browser(
            root.path(),
            vec![profile("prod", "pod-active", "shared")],
            "prod",
        );
        let selected = browser.current().selected().unwrap();
        let active = active_snapshot();
        assert_eq!(
            browser.current().active_pod(selected, Some(&active)),
            Some("pod-active-id")
        );

        let empty = Snapshot {
            pods: Ok(Vec::new()),
            volumes: Ok(Vec::new()),
            balance: Ok(0.0),
        };
        assert_eq!(browser.current().active_pod(selected, Some(&empty)), None);
        assert_eq!(browser.current().active_pod(selected, None), None);
    }

    #[test]
    fn active_conf_file_by_itself_is_not_running() {
        use crate::design::Activity;

        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("conf/prod")).unwrap();
        std::fs::write(
            root.path().join("conf/prod/config.env"),
            "ENGINE=llm\nPOD_NAME=pod-prod\nVOLUME_NAME=shared\n",
        )
        .unwrap();
        std::fs::write(root.path().join(".active-conf"), "conf/prod/config.env\n").unwrap();

        let browser = browser(
            root.path(),
            vec![profile("prod", "pod-prod", "shared")],
            "prod",
        );
        let selected = browser.current().selected().unwrap();
        let snapshot = Snapshot {
            pods: Ok(Vec::new()),
            volumes: Ok(Vec::new()),
            balance: Ok(0.0),
        };
        assert!(root.path().join(".active-conf").is_file());
        assert_eq!(
            browser.current().active_pod(selected, Some(&snapshot)),
            None,
            ".active-conf alone must not mean the pod is running"
        );
        assert!(
            browser.activity() == Activity::Idle,
            ".active-conf alone must not report ready activity"
        );
    }
}
