//! Local profile packs are data, never executable plugins. Registration is
//! account-scoped; the source can disappear after the workspace is created.
use super::{Browser, Group, Message, Selection, workspace};
use crate::settings;
use iced::Task;
use runpod_plugin_api::Kind;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
};

const FILE: &str = "plugins.json";
type Registry = BTreeMap<String, Vec<Plugin>>;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Plugin {
    pub id: String,
    pub name: String,
    pub source: PathBuf,
    pub workspace: PathBuf,
    family: String,
}
impl Plugin {
    pub fn kind(&self) -> Kind {
        if self.family == "comfyui" {
            Kind::Comfyui
        } else {
            Kind::Llm
        }
    }

    pub(crate) fn demo(id: &str, name: &str, source: &str, workspace: &str, kind: Kind) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            source: source.into(),
            workspace: workspace.into(),
            family: match kind {
                Kind::Llm => "llm",
                Kind::Comfyui => "comfyui",
            }
            .into(),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Choice(pub usize, pub String);
impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.1)
    }
}

#[derive(Deserialize)]
struct Manifest {
    protocol: u32,
    id: String,
    name: String,
    family: Option<String>,
    capabilities: Vec<String>,
    executable: Option<String>,
}

pub(super) fn manifest(root: &Path) -> Option<Plugin> {
    let path = root.join("runpod-plugin.toml");
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 65536 {
        return None;
    }
    let m: Manifest = toml::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    if m.executable
        .as_ref()
        .is_some_and(|v| workspace::safe_relative(v).is_none())
        || m.protocol != 1
        || !m.capabilities.iter().any(|s| s == "profiles.list")
        || !super::actions::valid_name(&m.id)
        || m.id.contains("..")
        || m.name.trim().is_empty()
        || m.name.len() > 128
        || m.name.chars().any(char::is_control)
    {
        return None;
    }
    let family = match (m.id.as_str(), m.family.as_deref()) {
        ("runpod.llm", None | Some("llm")) => "llm",
        ("runpod.comfyui", None | Some("comfyui")) => "comfyui",
        ("runpod.llm" | "runpod.comfyui", _) => return None,
        (_, Some(f @ ("llm" | "comfyui"))) => f,
        _ => return None,
    };
    Some(Plugin {
        id: m.id,
        name: m.name,
        source: root.canonicalize().ok()?,
        workspace: PathBuf::new(),
        family: family.to_owned(),
    })
}

fn discover(roots: &[PathBuf]) -> Vec<Plugin> {
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    for root in roots {
        let children = std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.path());
        for dir in std::iter::once(root.clone()).chain(children) {
            if let Some(p) = manifest(&dir)
                && seen.insert(p.source.clone())
            {
                found.push(p)
            }
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name).then(a.source.cmp(&b.source)));
    found
}

fn roots() -> Vec<PathBuf> {
    let mut paths = vec![
        PathBuf::from("plugins"),
        PathBuf::from("../runpod-plugins/llm"),
        PathBuf::from("../runpod-plugins/comfyui"),
    ];
    if let Some(p) = dirs::data_local_dir() {
        paths.push(p.join("runpod-cockpit/plugins"));
    }
    if let Ok(p) = std::env::current_exe()
        && let Some(dir) = p.parent()
    {
        paths.push(dir.join("plugins"));
    }
    paths
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid,
    NotEmpty,
    Io,
}
#[derive(Clone, Debug)]
pub enum Event {
    Open,
    Close,
    Source(String),
    Destination(String),
    Browse(bool),
    Picked(Arc<()>, bool, Option<PathBuf>),
    Found(Arc<()>, Arc<Vec<Plugin>>),
    Install,
    Installed(Arc<()>, Result<Plugin, Error>),
    Use(usize),
    Remove(usize),
}
#[derive(Default)]
pub struct Plugins {
    pub saved: Vec<Plugin>,
    pub dialog: Option<Dialog>,
}
#[derive(Default)]
pub struct Dialog {
    token: Arc<()>,
    pub source: String,
    pub destination: String,
    pub found: Arc<Vec<Plugin>>,
    pub busy: bool,
    pub error: Option<Error>,
}

fn read() -> Result<Registry, Error> {
    let text = settings::read(FILE);
    if text.is_empty() {
        return Ok(Registry::default());
    }
    serde_json::from_str(&text).map_err(|_| Error::Io)
}
impl Plugins {
    pub fn load(account: &str) -> Self {
        Self {
            saved: read()
                .unwrap_or_default()
                .remove(account)
                .unwrap_or_default(),
            dialog: None,
        }
    }
    fn save(&self, account: &str) -> Result<(), Error> {
        if cfg!(test) {
            return Ok(());
        }
        let mut registry = read()?;
        registry.insert(account.into(), self.saved.clone());
        settings::write(
            FILE,
            &serde_json::to_string(&registry).map_err(|_| Error::Io)?,
        )
        .map_err(|_| Error::Io)
    }
}

fn install(source: String, destination: String) -> Result<Plugin, Error> {
    if source.trim().is_empty() || destination.trim().is_empty() {
        return Err(Error::Invalid);
    }
    let mut plugin = manifest(Path::new(&source)).ok_or(Error::Invalid)?;
    let target = std::path::absolute(&destination).map_err(|_| Error::Invalid)?;
    plugin.workspace =
        workspace::install(&plugin.source, &target, plugin.kind()).map_err(Error::from)?;
    Ok(plugin)
}

impl From<workspace::Error> for Error {
    fn from(error: workspace::Error) -> Self {
        match error {
            workspace::Error::NotEmpty => Self::NotEmpty,
            workspace::Error::Invalid => Self::Invalid,
            workspace::Error::Io => Self::Io,
        }
    }
}

impl Browser {
    fn use_plugin(&mut self, p: Plugin) -> Task<Message> {
        self.cancel_status_check();
        self.plugins.dialog = None;
        self.kind = p.kind();
        let root = p.workspace.to_string_lossy().into_owned();
        if self.current().selection.root != root {
            *self.group(self.kind) = Group {
                selection: Selection { root, id: None },
                ..Group::default()
            };
        }
        self.update(Message::Load, None)
    }

    pub(super) fn plugin_event(&mut self, event: Event, account: &str) -> Task<Message> {
        if self.demo {
            return self.plugin_demo(event, account);
        }
        if let Event::Use(index) = event
            && self.plugins.dialog.is_none()
            && let Some(plugin) = self.plugins.saved.get(index).cloned()
        {
            return self.use_plugin(plugin);
        }
        if matches!(event, Event::Open) && self.plugins.dialog.is_none() {
            self.cancel_status_check();
            let dialog = Dialog::default();
            let token = dialog.token.clone();
            self.plugins.dialog = Some(dialog);
            return Task::perform(
                async {
                    tokio::task::spawn_blocking(|| discover(&roots()))
                        .await
                        .unwrap_or_default()
                },
                move |found| Message::Plugin(Event::Found(token.clone(), Arc::new(found))),
            );
        }
        let Some(d) = &mut self.plugins.dialog else {
            return Task::none();
        };
        if d.busy
            && !matches!(
                event,
                Event::Installed(..) | Event::Picked(..) | Event::Found(..)
            )
        {
            return Task::none();
        }
        match event {
            Event::Close => self.plugins.dialog = None,
            Event::Found(t, found) if Arc::ptr_eq(&t, &d.token) => d.found = found,
            Event::Source(path) => {
                d.error = None;
                d.source = path;
            }
            Event::Destination(path) => {
                d.error = None;
                d.destination = path;
            }
            Event::Browse(destination) => {
                d.busy = true;
                let token = d.token.clone();
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .pick_folder()
                            .await
                            .map(|f| f.path().to_owned())
                    },
                    move |path| Message::Plugin(Event::Picked(token.clone(), destination, path)),
                );
            }
            Event::Picked(t, destination, path) if Arc::ptr_eq(&t, &d.token) => {
                d.busy = false;
                if let Some(path) = path {
                    d.error = None;
                    let value = path.to_string_lossy().into_owned();
                    if destination {
                        d.destination = value
                    } else {
                        d.source = value
                    }
                }
            }
            Event::Install => {
                d.busy = true;
                d.error = None;
                let token = d.token.clone();
                let source = d.source.clone();
                let destination = d.destination.clone();
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || install(source, destination))
                            .await
                            .unwrap_or(Err(Error::Io))
                    },
                    move |result| Message::Plugin(Event::Installed(token.clone(), result)),
                );
            }
            Event::Installed(token, result) if Arc::ptr_eq(&token, &d.token) => {
                d.busy = false;
                match result {
                    Err(error) => d.error = Some(error),
                    Ok(plugin) => {
                        let old = self.plugins.saved.clone();
                        self.plugins.saved.retain(|item| item.id != plugin.id);
                        self.plugins.saved.push(plugin.clone());
                        if self.plugins.save(account).is_err() {
                            self.plugins.saved = old;
                            self.plugins.dialog.as_mut().unwrap().error = Some(Error::Io);
                        } else {
                            return self.use_plugin(plugin);
                        }
                    }
                }
            }
            Event::Use(index) => {
                if let Some(p) = self.plugins.saved.get(index).cloned() {
                    return self.use_plugin(p);
                }
            }
            Event::Remove(index) if index < self.plugins.saved.len() => {
                let removed = self.plugins.saved.remove(index);
                if self.plugins.save(account).is_err() {
                    self.plugins.saved.insert(index, removed);
                    self.plugins.dialog.as_mut().unwrap().error = Some(Error::Io);
                } else if Path::new(&self.group(removed.kind()).selection.root) == removed.workspace
                {
                    *self.group(removed.kind()) = Group::default();
                    if self.kind == removed.kind() {
                        self.invalidate_status();
                        self.save_selection(account);
                    }
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn plugin_demo(&mut self, event: Event, _account: &str) -> Task<Message> {
        match event {
            Event::Open if self.plugins.dialog.is_none() => {
                self.cancel_status_check();
                let dialog = Dialog {
                    found: Arc::new(crate::demo::plugins()),
                    ..Dialog::default()
                };
                self.plugins.dialog = Some(dialog);
            }
            Event::Use(index) if self.plugins.dialog.is_none() => {
                if let Some(plugin) = self.plugins.saved.get(index).cloned() {
                    return self.use_plugin(plugin);
                }
            }
            Event::Remove(index) if index < self.plugins.saved.len() => {
                let removed = self.plugins.saved.remove(index);
                if Path::new(&self.group(removed.kind()).selection.root) == removed.workspace {
                    *self.group(removed.kind()) = Group::default();
                    if self.kind == removed.kind() {
                        self.invalidate_status();
                    }
                }
                return Task::none();
            }
            event => {
                let Some(d) = &mut self.plugins.dialog else {
                    return Task::none();
                };
                if d.busy {
                    return Task::none();
                }
                match event {
                    Event::Close => self.plugins.dialog = None,
                    Event::Found(t, found) if Arc::ptr_eq(&t, &d.token) => {
                        d.found = found;
                    }
                    Event::Source(path) => {
                        d.error = None;
                        d.source = path;
                    }
                    Event::Destination(path) => {
                        d.error = None;
                        d.destination = path;
                    }
                    Event::Browse(_) => {}
                    Event::Picked(t, destination, path) if Arc::ptr_eq(&t, &d.token) => {
                        d.busy = false;
                        if let Some(path) = path {
                            d.error = None;
                            let value = path.to_string_lossy().into_owned();
                            if destination {
                                d.destination = value;
                            } else {
                                d.source = value;
                            }
                        }
                    }
                    Event::Install => {
                        let source = d.source.trim();
                        let destination = d.destination.trim();
                        if source.is_empty() || destination.is_empty() {
                            d.error = Some(Error::Invalid);
                            return Task::none();
                        }
                        let plugin = Plugin::demo(
                            "demo.local",
                            "Local demo plugin",
                            source,
                            destination,
                            self.kind,
                        );
                        self.plugins.dialog = None;
                        self.plugins.saved.retain(|item| item.id != plugin.id);
                        self.plugins.saved.push(plugin.clone());
                        return self.use_plugin(plugin);
                    }
                    Event::Installed(t, result) if Arc::ptr_eq(&t, &d.token) => {
                        d.busy = false;
                        match result {
                            Err(error) => d.error = Some(error),
                            Ok(plugin) => {
                                let old = self.plugins.saved.clone();
                                self.plugins.saved.retain(|item| item.id != plugin.id);
                                self.plugins.saved.push(plugin.clone());
                                if old.is_empty() {
                                    self.plugins.saved = old;
                                } else {
                                    self.plugins.dialog = None;
                                    return self.use_plugin(plugin);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        Task::none()
    }
}

#[cfg(test)]
mod tests;
