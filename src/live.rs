//! State and effects for authenticated resource management.
mod editor;
mod gpu;
mod images;
pub(crate) mod ssh;
pub(crate) mod starts;
use crate::{App, Msg, accounts};
pub use editor::{Draft, Edit, Form};
pub use gpu::{Filter, Finder, Sort};
use iced::Task;
pub use images::{ImageEvent, ImagePicker};
use runpod_cockpit::runpod::{
    Error,
    catalog::{Center, Offer},
    operations::{Action, Change},
};
use std::{sync::Arc, time::Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tab {
    #[default]
    Overview,
    Pods,
    Volumes,
    Gpus,
}

#[derive(Clone, Debug)]
pub enum Event {
    Images(ImageEvent),
    FindGpus(String),
    Tab(Tab),
    Refresh,
    Filter(Filter),
    Offers(Result<Arc<Vec<Offer>>, Error>),
    Centers(Result<Arc<Vec<Center>>, Error>),
    Open(Draft),
    Edit(Edit),
    Cancel,
    Review,
    Back,
    Confirm,
    Finished(Result<Option<String>, Error>),
    Shell(String),
    Identity(ssh::Identity),
    Copy(String),
}

pub enum Notice {
    Failure(Error),
    Success(Option<String>),
    ShellError,
    Copied,
}

#[derive(Default)]
pub struct Dashboard {
    pub starts: starts::Jobs,
    pub identities: ssh::Identities,
    pub images: ImagePicker,
    pub tab: Tab,
    pub busy: bool,
    pub notice: Option<Notice>,
    pub finder: Finder,
    pub centers: Arc<Vec<Center>>,
    pub editor: Option<Form>,
}

impl App {
    pub(super) fn update_live(&mut self, event: Event) -> Task<Msg> {
        let Some(session) = &self.accounts.session else {
            return Task::none();
        };
        let Some(snapshot) = session.snapshot.clone() else {
            return Task::none();
        };
        let live = &mut self.live;
        let response = matches!(
            event,
            Event::Offers(_)
                | Event::Centers(_)
                | Event::Finished(_)
                | Event::Images(ImageEvent::Loaded(_))
        );
        if self.accounts.busy || live.busy != response {
            return Task::none();
        }
        live.busy = false;
        live.notice = None;
        match event {
            Event::Images(event) => return live.update_images(event, session),
            Event::FindGpus(location) => {
                live.tab = Tab::Gpus;
                live.finder = Finder {
                    search: location,
                    ..Default::default()
                };
                return live.load_catalog(session);
            }
            Event::Tab(tab) => {
                live.tab = tab;
                live.editor = None;
                if tab == Tab::Gpus || (tab == Tab::Volumes && live.centers.is_empty()) {
                    return live.load_catalog(session);
                }
            }
            Event::Refresh if live.tab == Tab::Gpus => return live.load_catalog(session),
            Event::Refresh => {
                return self
                    .accounts
                    .update(accounts::Event::Refresh)
                    .map(Msg::Account);
            }
            Event::Filter(filter) => {
                if live.finder.update(filter) {
                    return live.load_catalog(session);
                }
            }
            Event::Offers(Ok(offers)) => {
                live.finder.offers = offers;
                live.finder.updated = Some(Instant::now());
            }
            Event::Centers(Ok(centers)) => live.centers = centers,
            Event::Centers(Err(error)) | Event::Offers(Err(error)) => {
                live.notice = Some(Notice::Failure(error))
            }
            Event::Open(draft) => {
                live.editor = Form::new(draft, &snapshot, &live.finder.offers, &live.centers)
            }
            Event::Cancel => live.editor = None,
            Event::Edit(edit) => {
                if let Some(form) = &mut live.editor {
                    form.edit(edit, &live.centers);
                }
            }
            Event::Review => {
                if let Some(form) = &mut live.editor {
                    form.review(&snapshot);
                }
            }
            Event::Back => {
                if let Some(form) = &mut live.editor {
                    form.back();
                }
            }
            Event::Confirm => {
                let Some(change) = live.editor.as_ref().and_then(Form::confirmed) else {
                    return Task::none();
                };
                if !change.valid_for(&snapshot) {
                    return Task::none();
                }
                let client = session.client.clone();
                let migrate = live.editor.as_ref().is_some_and(|form| form.auto_migrate);
                live.editor = None;
                if let Change::Pod { id, action } = &change {
                    if *action == Action::Start {
                        return self.update_start(starts::Message::Begin(id.clone(), migrate));
                    }
                    live.starts.jobs.remove(id);
                }
                live.busy = true;
                return Task::perform(
                    async move { client.apply(&change, &snapshot).await },
                    |result| Msg::Live(Event::Finished(result)),
                );
            }
            Event::Finished(result) => {
                live.notice = Some(match result {
                    Ok(id) => {
                        if matches!(live.tab, Tab::Gpus) {
                            live.tab = Tab::Pods;
                        }
                        Notice::Success(id)
                    }
                    Err(error) => Notice::Failure(error),
                });
                return self
                    .accounts
                    .update(accounts::Event::Refresh)
                    .map(Msg::Account);
            }
            Event::Identity(identity) => live.identities.selected = identity,
            Event::Shell(ref id) | Event::Copy(ref id) => {
                let user = snapshot
                    .pods
                    .as_ref()
                    .ok()
                    .and_then(|pods| pods.iter().find(|p| p.id == *id))
                    .and_then(|p| p.proxy_user());
                let Some(user) = user else {
                    return Task::none();
                };
                if matches!(event, Event::Copy(_)) {
                    live.notice = Some(Notice::Copied);
                    return iced::clipboard::write(live.identities.selected.clipboard(user));
                }
                if ssh::open(user, live.identities.selected).is_err() {
                    live.notice = Some(Notice::ShellError);
                }
            }
        }
        Task::none()
    }
}

impl Dashboard {
    fn load_catalog(&mut self, session: &accounts::Session) -> Task<Msg> {
        let client = session.client.clone();
        self.busy = true;
        if self.tab == Tab::Gpus {
            let (cloud, count) = (self.finder.cloud, self.finder.count);
            self.finder.offers = Arc::default();
            self.finder.updated = None;
            Task::perform(
                async move { client.offers(cloud, count).await.map(Arc::new) },
                |offers| Msg::Live(Event::Offers(offers)),
            )
        } else {
            Task::perform(
                async move { client.centers().await.map(Arc::new) },
                |centers| Msg::Live(Event::Centers(centers)),
            )
        }
    }
}
