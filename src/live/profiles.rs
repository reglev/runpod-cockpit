//! Local profile metadata only. A matching name never authorizes a cloud action.
use super::{Event, Msg};
use crate::settings;
use iced::Task;
use runpod_plugin_api::{Catalog, Kind, Profile, catalog};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf, sync::Arc};

#[derive(Clone, Debug)]
pub enum Message {
    Group(Kind),
    Root(String),
    Load,
    Loaded(Kind, Arc<()>, Option<Arc<Catalog>>),
    Select(String),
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
    pub fn selected(&self) -> Option<&Profile> {
        let id = self.selection.id.as_ref()?;
        self.data.as_ref()?.profiles.iter().find(|p| &p.id == id)
    }
}

pub struct Browser {
    account: Option<String>,
    pub kind: Kind,
    llm: Group,
    comfy: Group,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            account: None,
            kind: Kind::Llm,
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

impl Browser {
    pub fn open(&mut self, account: &str) {
        if self.account.as_deref() == Some(account) {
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
        *self = Self {
            account: Some(account.into()),
            kind: Kind::Llm,
            llm: group(Kind::Llm, "../runpod-llm"),
            comfy: group(Kind::Comfyui, "../runpod/comfyui"),
        };
    }

    pub fn current(&self) -> &Group {
        match self.kind {
            Kind::Llm => &self.llm,
            Kind::Comfyui => &self.comfy,
        }
    }

    pub fn update(&mut self, message: Message) -> Task<Msg> {
        let Some(account) = &self.account else {
            return Task::none();
        };
        let kind = match &message {
            Message::Loaded(k, ..) => *k,
            _ => self.kind,
        };
        let group = match kind {
            Kind::Llm => &mut self.llm,
            Kind::Comfyui => &mut self.comfy,
        };
        match message {
            Message::Group(k) => {
                self.kind = k;
                return Task::none();
            }
            Message::Root(root) => {
                *group = Group {
                    selection: Selection { root, id: None },
                    ..Group::default()
                };
                return Task::none();
            }
            Message::Load => {
                if group.selection.root.is_empty() || group.loading.is_some() {
                    return Task::none();
                }
                let root = std::path::absolute(&group.selection.root)
                    .unwrap_or_else(|_| PathBuf::from(&group.selection.root));
                if let Some(path) = root.to_str() {
                    group.selection.root = path.into();
                }
                let token = Arc::new(());
                group.loading = Some(token.clone());
                group.failed = false;
                return Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            let root = root.canonicalize().ok()?;
                            catalog(&root, kind).ok().map(Arc::new)
                        })
                        .await
                        .ok()
                        .flatten()
                    },
                    move |data| msg(Message::Loaded(kind, token.clone(), data)),
                );
            }
            Message::Loaded(_, token, data) => {
                if !group
                    .loading
                    .as_ref()
                    .is_some_and(|t| Arc::ptr_eq(t, &token))
                {
                    return Task::none();
                }
                group.loading = None;
                group.data = data;
                let Some(data) = &group.data else {
                    group.failed = true;
                    return Task::none();
                };
                if group.selected().is_none() {
                    group.selection.id = data
                        .active
                        .clone()
                        .or_else(|| data.profiles.first().map(|p| p.id.clone()));
                }
            }
            Message::Select(id) => {
                if !group
                    .data
                    .as_ref()
                    .is_some_and(|c| c.profiles.iter().any(|p| p.id == id))
                {
                    return Task::none();
                }
                group.selection.id = Some(id);
            }
        }
        let mut prefs = preferences();
        let selection = Selection {
            root: group.selection.root.clone(),
            id: group.selection.id.clone(),
        };
        prefs
            .entry(account.clone())
            .or_default()
            .insert(kind.id().into(), selection);
        if let Ok(json) = serde_json::to_string(&prefs) {
            let _ = settings::write(FILE, &json);
        }
        Task::none()
    }
}
