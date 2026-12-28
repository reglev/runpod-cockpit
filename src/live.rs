//! State and effects for authenticated resource management.
mod editor;
mod gpu;
mod images;
pub(crate) mod monitor;
pub(crate) mod profiles;
pub(crate) mod relocate;
pub(crate) mod retry;
pub(crate) mod ssh;
pub(crate) mod starts;
use crate::{App, Msg, accounts};
pub use editor::{Draft, Edit, Form};
pub use gpu::{Filter, Finder, Sort};
use iced::Task;
pub use images::{ImageEvent, ImagePicker};
use relocate::{
    PodMigration, PodStage, VolumeDialogStage, VolumeFailure, VolumeMigration, offer_block,
};
use runpod_cockpit::runpod::{
    Error, Snapshot,
    catalog::{Center, Offer},
    migration::Plan,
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
    Profiles,
}

#[derive(Clone, Debug)]
pub enum Event {
    ProfileSnapshot(
        Arc<()>,
        Arc<Snapshot>,
        Arc<Snapshot>,
        Result<profiles::actions::ProfileStatus, profiles::actions::Failure>,
    ),
    Profiles(profiles::Message),
    Observed(Box<monitor::Sample>),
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
    RetryDeploy,
    StopDeployRetry,
    Finished(Result<Option<String>, Error>),
    Deployed(Result<Arc<runpod_cockpit::runpod::Pod>, runpod_cockpit::runpod::start::Failure>),
    Shell(String),
    Identity(ssh::Identity),
    Copy(String),
    Alternatives,
    AlternativesLoaded(Result<Arc<Vec<Offer>>, Error>),
    S3Loaded(
        String,
        Result<runpod_cockpit::vault::Secret, runpod_cockpit::vault::Error>,
    ),
    S3Input(String),
    SaveS3,
    S3Saved(String, Result<(), runpod_cockpit::vault::Error>),
    PickOffer(usize),
    ClosePicker,
    ClearOffer,
    CancelRelocation(String),
    OpenEndpoint(String, u16),
    RelocateFinished(
        String,
        Arc<std::sync::atomic::AtomicBool>,
        Result<(String, Vec<String>), (String, Vec<String>)>,
    ),
    MigratePod(String),
    PodMigrationLoaded {
        account: String,
        base: Arc<Snapshot>,
        pod: String,
        fresh: Arc<Snapshot>,
        plan: Option<Box<Plan>>,
        offers: Result<Arc<Vec<Offer>>, Error>,
    },
    PickMigrationOffer(usize),
    BackToMigrationOffers,
    ConfirmPodMigration,
    MigrateStop(String),
    MigrateVolume(String),
    VolumeMigrationLoaded {
        account: String,
        base: Arc<Snapshot>,
        volume: String,
        fresh: Arc<Snapshot>,
        centers: Result<Arc<Vec<Center>>, Error>,
    },
    PickVolumeTarget(String),
    BackToVolumeTargets,
    ConfirmVolumeMigration,
    VolumeMigrationFinished(
        String,
        Arc<std::sync::atomic::AtomicBool>,
        Result<String, (VolumeFailure, Option<String>)>,
    ),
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
    VolumeMigrated {
        source: String,
        target: String,
    },
    VolumeMigrationCancelled {
        target: Option<String>,
    },
    VolumeMigrationFailed {
        reason: VolumeFailure,
        target: Option<String>,
    },
    EndpointError,
}

#[derive(Default)]
pub struct Dashboard {
    pub profiles: profiles::Browser,
    pub monitors: std::collections::BTreeMap<String, monitor::Watch>,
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

impl Dashboard {
    /// Construct a dashboard without inspecting the local SSH directory.
    pub(crate) fn blank() -> Self {
        Self {
            profiles: Default::default(),
            monitors: Default::default(),
            starts: Default::default(),
            transfers: Default::default(),
            identities: ssh::Identities::demo(),
            images: Default::default(),
            tab: Tab::default(),
            busy: false,
            notice: None,
            finder: Default::default(),
            centers: Default::default(),
            editor: None,
        }
    }
}

impl App {
    pub(super) fn update_live(&mut self, event: Event) -> Task<Msg> {
        if let Event::ProfileSnapshot(token, base, fresh, result) = event {
            if !self
                .live
                .profiles
                .running
                .as_ref()
                .is_some_and(|r| Arc::ptr_eq(&r.token, &token))
            {
                return Task::none();
            }
            if let Some(current) = self
                .accounts
                .session
                .as_mut()
                .and_then(|s| s.snapshot.as_mut())
                && Arc::ptr_eq(current, &base)
                && fresh.pods.is_ok()
                && fresh.volumes.is_ok()
                && !self.accounts.busy
                && !self.live.busy
                && self.live.tab == Tab::Profiles
            {
                *current = fresh;
            }
            return self.update_live(Event::Profiles(profiles::Message::Checked(token, result)));
        }
        if let Event::Profiles(message) = event {
            if matches!(message, profiles::Message::Confirm) && self.live.transfers.running() {
                self.live.notice = Some(Notice::Failure(Error::Conflict));
                return self
                    .live
                    .profiles
                    .update(profiles::Message::Dismiss, None)
                    .map(profiles::msg);
            }
            let snapshot = self
                .accounts
                .session
                .as_ref()
                .and_then(|session| session.snapshot.clone());
            if let profiles::Message::Inspect(token) = message {
                if !self
                    .live
                    .profiles
                    .running
                    .as_ref()
                    .is_some_and(|r| Arc::ptr_eq(&r.token, &token))
                {
                    return Task::none();
                }
                let (Some((kind, profile, root)), Some(base), Some(session)) = (
                    self.live.profiles.selected_context(),
                    snapshot,
                    &self.accounts.session,
                ) else {
                    return Task::done(profiles::msg(profiles::Message::Checked(
                        token,
                        Err(profiles::actions::Failure::Status),
                    )));
                };
                if session.is_demo() {
                    let status = crate::demo::profile_status(&profile, kind, &base);
                    let task = self
                        .live
                        .profiles
                        .update(profiles::Message::Checked(token, Ok(status)), Some(&base))
                        .map(profiles::msg);
                    self.live.profiles.log_status =
                        Some((crate::demo::status_duration(), Ok(status)));
                    return task;
                }
                let client = session.client.clone();
                return Task::perform(
                    async move {
                        tokio::time::timeout(std::time::Duration::from_secs(20), async {
                            let fresh = Arc::new(client.snapshot().await);
                            let result =
                                profiles::probe::inspect(&fresh, kind, &profile, &root).await;
                            (fresh, result)
                        })
                        .await
                    },
                    move |response| match response {
                        Ok((fresh, result)) => Msg::Live(Event::ProfileSnapshot(
                            token.clone(),
                            base.clone(),
                            fresh,
                            result,
                        )),
                        Err(_) => profiles::msg(profiles::Message::Checked(
                            token.clone(),
                            Err(profiles::actions::Failure::Timeout),
                        )),
                    },
                );
            }
            let refresh = matches!(&message, profiles::Message::Finished(_, Ok(())))
                && self
                    .live
                    .profiles
                    .running
                    .as_ref()
                    .is_some_and(|running| running.action != profiles::actions::Action::Status);
            let task = self
                .live
                .profiles
                .update(message, snapshot.as_deref())
                .map(profiles::msg);
            if let Some((token, request)) = self.live.profiles.demo_request.take() {
                return self.demo_profile_execute(token, *request);
            }
            if refresh {
                return Task::batch([
                    task,
                    self.accounts
                        .update(accounts::Event::Refresh)
                        .map(Msg::Account),
                ]);
            }
            return task;
        }
        if let Some(task) = self.demo_live_event(&event) {
            return task;
        }
        match event {
            Event::Observed(sample) => {
                self.receive_sample(*sample);
                return Task::none();
            }
            Event::S3Loaded(id, result) => {
                if !self
                    .accounts
                    .session
                    .as_ref()
                    .is_some_and(|s| s.account.id == id)
                    || self.live.transfers.s3_secret.is_some()
                {
                    return Task::none();
                }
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
            Event::S3Saved(id, result) => {
                if !self
                    .accounts
                    .session
                    .as_ref()
                    .is_some_and(|s| s.account.id == id)
                {
                    return Task::none();
                }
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
                        form.copy_disk = false;
                        form.auto_migrate = false;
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
                if let Some(transfer) = self.live.transfers.volume_active.get(&id) {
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
        if let Event::Deployed(result) = event {
            use runpod_cockpit::runpod::start::Failure;
            let Some(form) = live
                .editor
                .as_mut()
                .filter(|form| live.busy && matches!(form.review, Some(Change::Deploy { .. })))
            else {
                return Task::none();
            };
            live.busy = false;
            match result {
                Ok(pod) => {
                    live.editor = None;
                    live.tab = Tab::Pods;
                    live.notice = Some(Notice::Success(Some(pod.id.clone())));
                    let mut data = (*snapshot).clone();
                    if let Ok(pods) = &mut data.pods {
                        pods.retain(|existing| existing.id != pod.id);
                        pods.insert(0, Arc::unwrap_or_clone(pod));
                        if let Some(session) = self.accounts.session.as_mut() {
                            session.snapshot = Some(Arc::new(data));
                        }
                        return Task::none();
                    }
                }
                Err(Failure::Api(Error::UnknownOutcome)) => {
                    live.editor = None;
                    live.tab = Tab::Pods;
                    live.notice = Some(Notice::Failure(Error::UnknownOutcome));
                }
                Err(error) => {
                    form.deployment_failed(error);
                    return Task::none();
                }
            }
            return self
                .accounts
                .update(accounts::Event::Refresh)
                .map(Msg::Account);
        }
        if let Event::VolumeMigrationFinished(volume, token, result) = event {
            if !live
                .transfers
                .volume_active
                .get(&volume)
                .is_some_and(|transfer| Arc::ptr_eq(&transfer.cancel, &token))
            {
                return Task::none();
            }
            live.transfers.volume_active.remove(&volume);
            live.notice = Some(match result {
                Ok(target) => Notice::VolumeMigrated {
                    source: volume,
                    target,
                },
                Err((VolumeFailure::Cancelled, target)) => {
                    Notice::VolumeMigrationCancelled { target }
                }
                Err((reason, target)) => Notice::VolumeMigrationFailed { reason, target },
            });
            return self
                .accounts
                .update(accounts::Event::Refresh)
                .map(Msg::Account);
        }
        let response = matches!(
            event,
            Event::Offers(_)
                | Event::Centers(_)
                | Event::Finished(_)
                | Event::Images(ImageEvent::Loaded(_))
                | Event::AlternativesLoaded(_)
                | Event::PodMigrationLoaded { .. }
                | Event::VolumeMigrationLoaded { .. }
        );
        if let Event::RelocateFinished(pod, token, result) = event {
            if !live
                .transfers
                .active
                .get(&pod)
                .is_some_and(|transfer| Arc::ptr_eq(&transfer.cancel, &token))
            {
                return Task::none();
            }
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
                live.transfers.pod_migration = None;
                live.transfers.volume_migration = None;
                if tab == Tab::Profiles {
                    live.profiles.open(&session.account.id);
                }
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
                    if live
                        .editor
                        .as_ref()
                        .and_then(|f| f.migration.as_ref())
                        .is_some_and(|plan| !plan.mounts.is_empty())
                        && live.transfers.s3_secret.is_none()
                        && !live.transfers.s3_unavailable
                    {
                        let id = session.account.id.clone();
                        return Task::perform(
                            async move {
                                let result = runpod_cockpit::vault::load_named(
                                    "runpod-cockpit.s3",
                                    id.clone(),
                                )
                                .await;
                                Event::S3Loaded(id, result)
                            },
                            Msg::Live,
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
                        let result = runpod_cockpit::vault::save_named(
                            "runpod-cockpit.s3",
                            id.clone(),
                            secret,
                        )
                        .await;
                        Event::S3Saved(id, result)
                    },
                    Msg::Live,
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
                if matches!(&draft, Draft::Pod(id, _) | Draft::Rename(id) if live.transfers.busy(id))
                {
                    return Task::none();
                }
                live.transfers.pod_migration = None;
                live.transfers.volume_migration = None;
                live.editor = Form::new(draft, &snapshot, &live.finder.offers, &live.centers)
            }
            Event::Cancel => {
                live.editor = None;
                live.transfers.pod_migration = None;
                live.transfers.volume_migration = None;
                live.transfers.picking = false;
            }
            Event::Edit(edit) => {
                if let Edit::CopyDisk(value) = &edit
                    && let Some(dialog) = live.transfers.pod_migration.as_mut()
                {
                    dialog.copy_disk = *value;
                }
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
            Event::StopDeployRetry => {
                if let Some(form) = live.editor.as_mut() {
                    form.retry_wait = None;
                }
            }
            Event::RetryDeploy => {
                let now = Instant::now();
                let Some(form) = live.editor.as_mut() else {
                    return Task::none();
                };
                if !form.retry_due(now) {
                    return Task::none();
                }
                let Some(change) = form.confirmed() else {
                    form.retry_wait = None;
                    return Task::none();
                };
                if !matches!(change, Change::Deploy { .. }) {
                    return Task::none();
                }
                if !change.valid_for(&snapshot) {
                    form.deploy_error =
                        Some(runpod_cockpit::runpod::start::Failure::Api(Error::Conflict));
                    form.retry_wait = None;
                    return Task::none();
                }
                form.begin_deploy();
                live.busy = true;
                let client = session.client.clone();
                return Task::perform(
                    async move { client.deploy(&change, &snapshot).await.map(Arc::new) },
                    |result| Msg::Live(Event::Deployed(result)),
                );
            }
            Event::Confirm => {
                let Some(change) = live.editor.as_ref().and_then(Form::confirmed) else {
                    return Task::none();
                };
                if matches!(&change,Change::Deploy{volume:Some(id),..}|Change::UpdateVolume{id,..}|Change::DeleteVolume{id} if live.transfers.volume_busy(id))
                {
                    live.notice = Some(Notice::Failure(Error::Conflict));
                    return Task::none();
                }
                if !change.valid_for(&snapshot) {
                    if let Some(form) = live.editor.as_mut()
                        && matches!(change, Change::Deploy { .. })
                    {
                        form.deploy_error =
                            Some(runpod_cockpit::runpod::start::Failure::Api(Error::Conflict));
                    }
                    return Task::none();
                }
                let client = session.client.clone();
                if matches!(change, Change::Deploy { .. }) {
                    if let Some(form) = live.editor.as_mut() {
                        form.begin_deploy();
                    }
                    live.busy = true;
                    return Task::perform(
                        async move { client.deploy(&change, &snapshot).await.map(Arc::new) },
                        |result| Msg::Live(Event::Deployed(result)),
                    );
                }
                let migrate = live.editor.as_ref().is_some_and(|form| form.auto_migrate);
                let replacement = live
                    .editor
                    .as_ref()
                    .and_then(|form| form.replacement.clone());
                if let Change::Pod { id, action } = &change {
                    if live.transfers.busy(id) {
                        return Task::none();
                    }
                    if *action == Action::Start {
                        if migrate || replacement.is_some() {
                            let reviewed = live.editor.as_ref().and_then(|f| f.migration.as_ref());
                            let current = snapshot
                                .pods
                                .as_ref()
                                .ok()
                                .and_then(|pods| pods.iter().find(|pod| &pod.id == id))
                                .and_then(|pod| {
                                    runpod_cockpit::runpod::migration::Plan::available(
                                        pod, &snapshot,
                                    )
                                });
                            let Some(plan) = current.filter(|plan| Some(plan) == reviewed) else {
                                live.editor = None;
                                live.notice = Some(Notice::Failure(Error::Conflict));
                                return Task::none();
                            };
                            if let Some(offer) = replacement {
                                let copy = plan.disk.is_some()
                                    && live.editor.as_ref().is_some_and(|f| f.copy_disk);
                                return self.begin_relocate(
                                    id.clone(),
                                    plan,
                                    offer,
                                    copy,
                                    snapshot.clone(),
                                );
                            }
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
                        pods.iter()
                            .find(|p| p.id == id && live.ready(p) && p.http_ports().contains(&port))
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
            Event::MigratePod(id) => {
                if live.transfers.busy(&id) {
                    return Task::none();
                }
                live.editor = None;
                live.transfers.volume_migration = None;
                live.transfers.picking = false;
                live.transfers.pod_migration = Some(PodMigration::loading(id.clone()));
                live.busy = true;
                live.notice = None;
                let client = session.client.clone();
                let account = session.account.id.clone();
                let base = snapshot.clone();
                return Task::perform(
                    async move {
                        let fresh = Arc::new(client.snapshot().await);
                        let plan = fresh
                            .pods
                            .as_ref()
                            .ok()
                            .and_then(|pods| pods.iter().find(|pod| pod.id == id))
                            .and_then(|pod| Plan::available(pod, &fresh));
                        let offers = match &plan {
                            Some(plan) => client
                                .offers(plan.cloud, plan.gpu.count)
                                .await
                                .map(Arc::new),
                            None => Ok(Arc::new(Vec::new())),
                        };
                        Event::PodMigrationLoaded {
                            account,
                            base,
                            pod: id,
                            fresh,
                            plan: plan.map(Box::new),
                            offers,
                        }
                    },
                    Msg::Live,
                );
            }
            Event::PodMigrationLoaded {
                account,
                base,
                pod,
                fresh,
                plan,
                offers,
            } => {
                if let Some(session) = self.accounts.session.as_mut()
                    && session.account.id == account
                    && session
                        .snapshot
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &base))
                {
                    session.snapshot = Some(fresh.clone());
                }
                let Some(dialog) = live.transfers.pod_migration.as_mut() else {
                    return Task::none();
                };
                if dialog.pod_id != pod {
                    return Task::none();
                }
                dialog.fresh = Some(fresh.clone());
                dialog.plan = None;
                dialog.offers = None;
                dialog.selected = None;
                dialog.copy_disk = false;
                dialog.error = None;
                let mut load_s3 = false;
                match &fresh.pods {
                    Err(error) => {
                        dialog.stage = PodStage::Failed;
                        dialog.error = Some(*error);
                    }
                    Ok(pods) => match pods.iter().find(|item| item.id == pod) {
                        Some(pod_data) => match plan {
                            Some(plan) => {
                                let plan = *plan;
                                dialog.plan = Some(plan.clone());
                                match offers {
                                    Ok(offers) => {
                                        load_s3 = !plan.mounts.is_empty();
                                        dialog.offers = Some(offers);
                                        dialog.stage = PodStage::Choose;
                                    }
                                    Err(error) => {
                                        dialog.stage = PodStage::Failed;
                                        dialog.error = Some(error);
                                    }
                                }
                            }
                            None => {
                                if !matches!(pod_data.status.as_str(), "EXITED" | "ERROR") {
                                    dialog.stage = PodStage::StopFirst {
                                        can_stop: pod_data.permits(Action::Stop),
                                    };
                                } else if pod_data
                                    .mounts
                                    .as_ref()
                                    .is_some_and(|mounts| !mounts.network.is_empty())
                                    && let Err(error) = &fresh.volumes
                                {
                                    dialog.stage = PodStage::Failed;
                                    dialog.error = Some(*error);
                                } else {
                                    dialog.stage = PodStage::Unavailable;
                                }
                            }
                        },
                        None => {
                            dialog.stage = PodStage::Failed;
                            dialog.error = Some(Error::Conflict);
                        }
                    },
                }
                if load_s3 && live.transfers.s3_secret.is_none() && !live.transfers.s3_unavailable {
                    let id = account.clone();
                    return Task::perform(
                        async move {
                            let result =
                                runpod_cockpit::vault::load_named("runpod-cockpit.s3", id.clone())
                                    .await;
                            Event::S3Loaded(id, result)
                        },
                        Msg::Live,
                    );
                }
                return Task::none();
            }
            Event::PickMigrationOffer(index) => {
                let Some(dialog) = live.transfers.pod_migration.as_mut() else {
                    return Task::none();
                };
                if dialog.stage != PodStage::Choose {
                    return Task::none();
                }
                let Some(plan) = dialog.plan.as_ref() else {
                    return Task::none();
                };
                let Some(offer) = dialog
                    .offers
                    .as_ref()
                    .and_then(|offers| offers.get(index))
                    .cloned()
                else {
                    return Task::none();
                };
                if offer_block(plan, &offer).is_some() {
                    return Task::none();
                }
                dialog.selected = Some(offer);
                dialog.copy_disk = false;
                dialog.stage = PodStage::Confirm;
            }
            Event::BackToMigrationOffers => {
                if let Some(dialog) = live.transfers.pod_migration.as_mut()
                    && dialog.stage == PodStage::Confirm
                {
                    dialog.stage = PodStage::Choose;
                    dialog.selected = None;
                    dialog.copy_disk = false;
                }
            }
            Event::ConfirmPodMigration => {
                let Some(dialog) = live.transfers.pod_migration.as_ref() else {
                    return Task::none();
                };
                if dialog.stage != PodStage::Confirm {
                    return Task::none();
                }
                let (Some(plan), Some(offer), Some(fresh)) = (
                    dialog.plan.clone(),
                    dialog.selected.clone(),
                    dialog.fresh.clone(),
                ) else {
                    return Task::none();
                };
                if offer_block(&plan, &offer).is_some() {
                    live.transfers.pod_migration = None;
                    live.notice = Some(Notice::Failure(Error::Conflict));
                    return Task::none();
                }
                let current = fresh
                    .pods
                    .as_ref()
                    .ok()
                    .and_then(|pods| pods.iter().find(|pod| pod.id == dialog.pod_id))
                    .and_then(|pod| Plan::available(pod, &fresh));
                if current.as_ref() != Some(&plan) {
                    live.transfers.pod_migration = None;
                    live.notice = Some(Notice::Failure(Error::Conflict));
                    return Task::none();
                }
                if plan.needs_s3(&offer) && live.transfers.s3_secret.is_none() {
                    live.notice = Some(Notice::MissingS3);
                    return Task::none();
                }
                let copy = plan.disk.is_some() && dialog.copy_disk;
                let pod_id = dialog.pod_id.clone();
                live.transfers.pod_migration = None;
                return self.begin_relocate(pod_id, plan, offer, copy, fresh);
            }
            Event::MigrateStop(id) => {
                let Some(dialog) = live
                    .transfers
                    .pod_migration
                    .as_ref()
                    .filter(|dialog| dialog.pod_id == id)
                else {
                    return Task::none();
                };
                let Some(fresh) = dialog.fresh.clone() else {
                    return Task::none();
                };
                let Some(pod) = fresh
                    .pods
                    .as_ref()
                    .ok()
                    .and_then(|pods| pods.iter().find(|pod| pod.id == id))
                else {
                    live.transfers.pod_migration = None;
                    live.notice = Some(Notice::Failure(Error::Conflict));
                    return Task::none();
                };
                if !pod.permits(Action::Stop) || live.transfers.busy(&id) {
                    live.notice = Some(Notice::Failure(Error::Conflict));
                    return Task::none();
                }
                live.transfers.pod_migration = None;
                live.editor = Form::new(
                    Draft::Pod(id, Action::Stop),
                    &fresh,
                    &live.finder.offers,
                    &live.centers,
                );
                if live.editor.is_none() {
                    live.notice = Some(Notice::Failure(Error::Conflict));
                }
            }
            Event::MigrateVolume(id) => {
                if live.transfers.volume_busy(&id) {
                    return Task::none();
                }
                live.editor = None;
                live.transfers.pod_migration = None;
                live.transfers.picking = false;
                live.transfers.volume_migration = Some(VolumeMigration::loading(id.clone()));
                live.busy = true;
                live.notice = None;
                let client = session.client.clone();
                let account = session.account.id.clone();
                let base = snapshot.clone();
                return Task::perform(
                    async move {
                        let (snapshot, centers) = tokio::join!(client.snapshot(), client.centers());
                        Event::VolumeMigrationLoaded {
                            account,
                            base,
                            volume: id,
                            fresh: Arc::new(snapshot),
                            centers: centers.map(Arc::new),
                        }
                    },
                    Msg::Live,
                );
            }
            Event::VolumeMigrationLoaded {
                account,
                base,
                volume,
                fresh,
                centers,
            } => {
                if let Some(session) = self.accounts.session.as_mut()
                    && session.account.id == account
                    && session
                        .snapshot
                        .as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &base))
                {
                    session.snapshot = Some(fresh.clone());
                }
                let Some(dialog) = live.transfers.volume_migration.as_mut() else {
                    return Task::none();
                };
                if dialog.volume_id != volume {
                    return Task::none();
                }
                dialog.fresh = Some(fresh.clone());
                dialog.selected = None;
                dialog.error = None;
                let mut load_s3 = false;
                match centers {
                    Ok(centers) => {
                        dialog.centers = Some(centers);
                        match &fresh.volumes {
                            Err(error) => {
                                dialog.stage = VolumeDialogStage::Failed;
                                dialog.error = Some(*error);
                            }
                            Ok(volumes) => {
                                if let Some(volume_data) =
                                    volumes.iter().find(|item| item.id == volume)
                                {
                                    dialog.stage = VolumeDialogStage::Ready;
                                    load_s3 =
                                        relocate::volume_blockers(volume_data, &fresh).is_empty();
                                } else {
                                    dialog.stage = VolumeDialogStage::Failed;
                                    dialog.error = Some(Error::Conflict);
                                }
                            }
                        }
                    }
                    Err(error) => {
                        dialog.stage = VolumeDialogStage::Failed;
                        dialog.error = Some(error);
                    }
                }
                if load_s3 && live.transfers.s3_secret.is_none() && !live.transfers.s3_unavailable {
                    let id = account.clone();
                    return Task::perform(
                        async move {
                            let result =
                                runpod_cockpit::vault::load_named("runpod-cockpit.s3", id.clone())
                                    .await;
                            Event::S3Loaded(id, result)
                        },
                        Msg::Live,
                    );
                }
                return Task::none();
            }
            Event::PickVolumeTarget(target) => {
                let Some(dialog) = live.transfers.volume_migration.as_mut() else {
                    return Task::none();
                };
                if dialog.stage != VolumeDialogStage::Ready {
                    return Task::none();
                }
                let allowed = {
                    let (Some(fresh), Some(centers)) =
                        (dialog.fresh.as_deref(), dialog.centers.as_deref())
                    else {
                        return Task::none();
                    };
                    let Some(volume) = fresh.volumes.as_ref().ok().and_then(|volumes| {
                        volumes.iter().find(|item| item.id == dialog.volume_id)
                    }) else {
                        return Task::none();
                    };
                    relocate::volume_blockers(volume, fresh).is_empty()
                        && relocate::target_blockers(volume, centers, &target).is_empty()
                };
                if allowed {
                    dialog.selected = Some(target);
                }
            }
            Event::BackToVolumeTargets => {
                if let Some(dialog) = live.transfers.volume_migration.as_mut()
                    && dialog.stage == VolumeDialogStage::Ready
                {
                    dialog.selected = None;
                }
            }
            Event::ConfirmVolumeMigration => {
                let Some(dialog) = live.transfers.volume_migration.as_ref() else {
                    return Task::none();
                };
                if dialog.stage != VolumeDialogStage::Ready {
                    return Task::none();
                }
                let Some(target) = dialog.selected.clone() else {
                    return Task::none();
                };
                let volume_id = dialog.volume_id.clone();
                let reviewed = {
                    let (Some(fresh), Some(centers)) =
                        (dialog.fresh.as_deref(), dialog.centers.as_deref())
                    else {
                        return Task::none();
                    };
                    let Some(volume) = fresh.volumes.as_ref().ok().and_then(|volumes| {
                        volumes.iter().find(|item| item.id == dialog.volume_id)
                    }) else {
                        return Task::none();
                    };
                    if !relocate::volume_blockers(volume, fresh).is_empty()
                        || !relocate::target_blockers(volume, centers, &target).is_empty()
                    {
                        None
                    } else {
                        let price = centers
                            .iter()
                            .find(|center| center.id == target)
                            .and_then(|center| center.monthly_price(&volume.tier, volume.size));
                        Some((volume.clone(), price))
                    }
                };
                let Some((reviewed_volume, reviewed_price)) = reviewed else {
                    live.transfers.volume_migration = None;
                    live.notice = Some(Notice::Failure(Error::Conflict));
                    return Task::none();
                };
                if live.transfers.s3_secret.is_none() {
                    live.notice = Some(Notice::MissingS3);
                    return Task::none();
                }
                live.transfers.volume_migration = None;
                return self.begin_volume_migration(
                    volume_id,
                    target,
                    reviewed_volume,
                    reviewed_price,
                );
            }
            Event::Shell(ref id) | Event::Copy(ref id) => {
                let user = snapshot
                    .pods
                    .as_ref()
                    .ok()
                    .and_then(|pods| pods.iter().find(|p| p.id == *id))
                    .filter(|p| live.ready(p))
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
        if session.is_demo() {
            if self.tab == Tab::Gpus {
                self.finder.offers = crate::demo::offers(self.finder.cloud, self.finder.count);
                self.finder.updated = Some(Instant::now());
            } else {
                self.centers = crate::demo::centers();
            }
            self.busy = false;
            return Task::none();
        }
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
