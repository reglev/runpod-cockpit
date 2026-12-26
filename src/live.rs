//! State and effects for authenticated resource management.
mod editor;
mod gpu;
mod images;
pub(crate) mod relocate;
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
    Alternatives,
    AlternativesLoaded(Result<Arc<Vec<Offer>>, Error>),
    S3Loaded(Result<runpod_cockpit::vault::Secret, runpod_cockpit::vault::Error>),
    S3Input(String),
    SaveS3,
    S3Saved(Result<(), runpod_cockpit::vault::Error>),
    PickOffer(usize),
    ClosePicker,
    ClearOffer,
    CancelRelocation(String),
    OpenEndpoint(String, u16),
    RelocateFinished(String, Result<(String, Vec<String>), (String, Vec<String>)>),
}

pub enum Notice {
    Failure(Error),
    Success(Option<String>),
    ShellError,
    Copied,
    MissingS3,
    Relocated {
        pod: String,
        volumes: Vec<String>,
    },
    RelocationFailed {
        reason: String,
        volumes: Vec<String>,
    },
    EndpointError,
}

#[derive(Default)]
pub struct Dashboard {
    pub starts: starts::Jobs,
    pub transfers: relocate::Transfers,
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
        match event {
            Event::S3Loaded(result) => {
                match result {
                    Ok(secret) => {
                        self.live.transfers.s3_secret = Some(secret);
                        self.live.transfers.s3_unavailable = false;
                    }
                    Err(runpod_cockpit::vault::Error::Missing) => (),
                    Err(_) => self.live.transfers.s3_unavailable = true,
                }
                return Task::none();
            }
            Event::S3Input(value) => {
                self.live.transfers.s3_input = value;
                return Task::none();
            }
            Event::S3Saved(result) => {
                if result.is_err() {
                    self.live.transfers.s3_secret = None;
                    self.live.transfers.save_error = true;
                }
                return Task::none();
            }
            Event::PickOffer(index) => {
                if let Some(offer) = self
                    .live
                    .transfers
                    .alternatives
                    .as_ref()
                    .and_then(|items| items.get(index))
                    .cloned()
                {
                    if let Some(form) = self.live.editor.as_mut() {
                        form.replacement = Some(offer);
                    }
                    self.live.transfers.picking = false;
                }
                return Task::none();
            }
            Event::ClosePicker => {
                self.live.transfers.picking = false;
                return Task::none();
            }
            Event::ClearOffer => {
                if let Some(form) = self.live.editor.as_mut() {
                    form.replacement = None;
                }
                return Task::none();
            }
            Event::CancelRelocation(id) => {
                if let Some(transfer) = self.live.transfers.active.get(&id) {
                    transfer
                        .cancel
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
                return Task::none();
            }
            _ => {}
        }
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
                | Event::AlternativesLoaded(_)
        );
        if matches!(event, Event::RelocateFinished(..)) {
            let Event::RelocateFinished(pod, result) = event else {
                unreachable!()
            };
            live.transfers.active.remove(&pod);
            live.notice = Some(match result {
                Ok((new_pod, volumes)) => Notice::Relocated {
                    pod: new_pod,
                    volumes,
                },
                Err((reason, volumes)) => Notice::RelocationFailed { reason, volumes },
            });
            return self
                .accounts
                .update(accounts::Event::Refresh)
                .map(Msg::Account);
        }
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
            Event::Alternatives => {
                let Some(pod_id) = live.editor.as_ref().and_then(|f| match &f.draft {
                    Draft::Pod(id, Action::Start) => Some(id.clone()),
                    _ => None,
                }) else {
                    return Task::none();
                };
                let Some(pod) = snapshot
                    .pods
                    .as_ref()
                    .ok()
                    .and_then(|pods| pods.iter().find(|p| p.id == pod_id))
                else {
                    return Task::none();
                };
                let Some(plan) = runpod_cockpit::runpod::migration::Plan::available(pod, &snapshot)
                else {
                    live.notice = Some(Notice::Failure(Error::Conflict));
                    return Task::none();
                };
                live.transfers.picking = true;
                live.transfers.alternatives = None;
                live.transfers.save_error = false;
                live.busy = true;
                let client = session.client.clone();
                let (cloud, count) = (plan.cloud, plan.gpu.count);
                return Task::perform(
                    async move { client.offers(cloud, count).await.map(Arc::new) },
                    |r| Msg::Live(Event::AlternativesLoaded(r)),
                );
            }
            Event::AlternativesLoaded(result) => match result {
                Ok(offers) => {
                    live.transfers.alternatives = Some(offers);
                    if live.transfers.s3_secret.is_none() && !live.transfers.s3_unavailable {
                        let id = session.account.id.clone();
                        return Task::perform(
                            async move {
                                runpod_cockpit::vault::load_named("runpod-cockpit.s3", id).await
                            },
                            |r| Msg::Live(Event::S3Loaded(r)),
                        );
                    }
                }
                Err(error) => live.notice = Some(Notice::Failure(error)),
            },
            Event::SaveS3 => {
                let key = live.transfers.s3_input.clone();
                if key.is_empty() {
                    return Task::none();
                }
                live.transfers.s3_input.clear();
                live.transfers.save_error = false;
                let secret = runpod_cockpit::vault::Secret::new(key);
                live.transfers.s3_secret = Some(secret.clone());
                let id = session.account.id.clone();
                return Task::perform(
                    async move {
                        runpod_cockpit::vault::save_named("runpod-cockpit.s3", id, secret).await
                    },
                    |r| Msg::Live(Event::S3Saved(r)),
                );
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
                let replacement = live
                    .editor
                    .as_ref()
                    .and_then(|form| form.replacement.clone());
                if let Change::Pod { id, action } = &change {
                    if *action == Action::Start {
                        if let Some(offer) = replacement {
                            let Some(pod) = snapshot
                                .pods
                                .as_ref()
                                .ok()
                                .and_then(|pods| pods.iter().find(|p| &p.id == id))
                            else {
                                return Task::none();
                            };
                            let Some(plan) =
                                runpod_cockpit::runpod::migration::Plan::available(pod, &snapshot)
                            else {
                                live.editor = None;
                                live.notice = Some(Notice::Failure(Error::Conflict));
                                return Task::none();
                            };
                            let cross = plan.location != offer.location.id;
                            return self.begin_relocate(id.clone(), plan, offer, cross);
                        }
                        live.editor = None;
                        return self.update_start(starts::Message::Begin(id.clone(), migrate));
                    }
                    live.editor = None;
                    live.starts.jobs.remove(id);
                }
                live.editor = None;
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
            Event::OpenEndpoint(id, port) => {
                let Some(url) = snapshot
                    .pods
                    .as_ref()
                    .ok()
                    .and_then(|pods| {
                        pods.iter().find(|p| {
                            p.id == id && p.status == "RUNNING" && p.http_ports().contains(&port)
                        })
                    })
                    .and_then(|_| runpod_cockpit::runpod::proxy_endpoint(&id, port))
                else {
                    return Task::none();
                };
                if open::that_detached(&url).is_err() {
                    live.notice = Some(Notice::EndpointError);
                }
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
            _ => return Task::none(),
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
