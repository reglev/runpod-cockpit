//! Events of the change editor: draft one change, review it and apply it.
use super::{Draft, Edit, Form, Gate, Notice, Tab, s3_key, starts};
use crate::{
    App, Msg, accounts,
    domain::{AccountId, PodId},
};
use iced::Task;
use runpod_cockpit::runpod::{
    Error, Pod,
    catalog::Offer,
    operations::{Action, Change},
    start::Failure,
};
use std::{sync::Arc, time::Instant};

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Open(Draft),
    Edit(Edit),
    Review,
    Back,
    Confirm,
    /// Send the deploy again after a capacity refusal; issued by the timer.
    RetryDeploy,
    StopDeployRetry,
    Finished(Result<Option<String>, Error>),
    Deployed(Result<Arc<Pod>, Failure>),
    /// Load replacement offers for a pod that cannot start where it is.
    Alternatives,
    AlternativesLoaded(Result<Arc<Vec<Offer>>, Error>),
    PickOffer(usize),
    ClosePicker,
    ClearOffer,
}

impl Event {
    pub(super) fn gate(&self) -> Gate {
        match self {
            Self::Open(_)
            | Self::Edit(_)
            | Self::Review
            | Self::Back
            | Self::Confirm
            | Self::RetryDeploy
            | Self::StopDeployRetry
            | Self::Alternatives => Gate::Request,
            Self::Finished(_) | Self::AlternativesLoaded(_) => Gate::Response,
            // A deploy keeps the editor open and decides for itself whether
            // the result still belongs to it.
            Self::Deployed(_) => Gate::Session,
            Self::PickOffer(_) | Self::ClosePicker | Self::ClearOffer => Gate::Free,
        }
    }
}

fn msg(event: Event) -> Msg {
    Msg::Live(super::Event::Editor(event))
}

impl App {
    pub(super) fn update_editor(&mut self, event: Event) -> Task<Msg> {
        let event = match event {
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
            other => other,
        };
        let Some(session) = &self.accounts.session else {
            return Task::none();
        };
        let Some(snapshot) = session.snapshot.clone() else {
            return Task::none();
        };
        let live = &mut self.live;
        match event {
            Event::Deployed(result) => return self.deployed(result),
            Event::Open(draft) => {
                let pod_in_transfer = match &draft {
                    Draft::Pod(id, _) | Draft::Rename(id) => live.transfers.busy(id.as_str()),
                    _ => false,
                };
                if pod_in_transfer {
                    return Task::none();
                }
                live.transfers.pod_migration = None;
                live.transfers.volume_migration = None;
                live.editor = Form::new(draft, &snapshot, &live.finder.offers, &live.centers);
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
            Event::RetryDeploy => return self.retry_deploy(),
            Event::Confirm => return self.confirm_change(),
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
            Event::Alternatives => return self.load_alternatives(),
            Event::AlternativesLoaded(Ok(offers)) => {
                live.transfers.alternatives = Some(offers);
                if live
                    .editor
                    .as_ref()
                    .and_then(|form| form.migration.as_ref())
                    .is_some_and(|plan| !plan.mounts.is_empty())
                    && live.transfers.s3_secret.is_none()
                    && !live.transfers.s3_unavailable
                {
                    return s3_key::load(AccountId::from(&session.account.id));
                }
            }
            Event::AlternativesLoaded(Err(error)) => live.notice = Some(Notice::Failure(error)),
            Event::PickOffer(_) | Event::ClosePicker | Event::ClearOffer => {}
        }
        Task::none()
    }

    /// Take the result of a deploy. The editor stays open on a refusal so
    /// that the user can change the request and try again.
    fn deployed(&mut self, result: Result<Arc<Pod>, Failure>) -> Task<Msg> {
        let Some(snapshot) = self
            .accounts
            .session
            .as_ref()
            .and_then(|session| session.snapshot.clone())
        else {
            return Task::none();
        };
        let live = &mut self.live;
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
        self.accounts
            .update(accounts::Event::Refresh)
            .map(Msg::Account)
    }

    /// Send the reviewed deploy again once its capacity retry is due.
    fn retry_deploy(&mut self) -> Task<Msg> {
        let Some(session) = &self.accounts.session else {
            return Task::none();
        };
        let Some(snapshot) = session.snapshot.clone() else {
            return Task::none();
        };
        let live = &mut self.live;
        let Some(form) = live.editor.as_mut() else {
            return Task::none();
        };
        if !form.retry_due(Instant::now()) {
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
            form.deploy_error = Some(Failure::Api(Error::Conflict));
            form.retry_wait = None;
            return Task::none();
        }
        form.begin_deploy();
        live.busy = true;
        let client = session.client.clone();
        Task::perform(
            async move { client.deploy(&change, &snapshot).await.map(Arc::new) },
            |result| msg(Event::Deployed(result)),
        )
    }

    /// Load the offers a pod could be relocated to when it cannot start
    /// where it is.
    fn load_alternatives(&mut self) -> Task<Msg> {
        let Some(session) = &self.accounts.session else {
            return Task::none();
        };
        let Some(snapshot) = session.snapshot.clone() else {
            return Task::none();
        };
        let live = &mut self.live;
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
        let Some(plan) = runpod_cockpit::runpod::migration::Plan::available(pod, &snapshot) else {
            live.notice = Some(Notice::Failure(Error::Conflict));
            return Task::none();
        };
        live.transfers.picking = true;
        live.transfers.alternatives = None;
        live.transfers.save_error = false;
        live.busy = true;
        let client = session.client.clone();
        let (cloud, count) = (plan.cloud, plan.gpu.count);
        Task::perform(
            async move { client.offers(cloud, count).await.map(Arc::new) },
            |r| msg(Event::AlternativesLoaded(r)),
        )
    }

    /// Send the reviewed change. Starting a pod may instead hand over to the
    /// start scheduler or to a relocation.
    fn confirm_change(&mut self) -> Task<Msg> {
        let Some(session) = &self.accounts.session else {
            return Task::none();
        };
        let Some(snapshot) = session.snapshot.clone() else {
            return Task::none();
        };
        let live = &mut self.live;
        let Some(change) = live.editor.as_ref().and_then(Form::confirmed) else {
            return Task::none();
        };
        let volume_in_transfer = match &change {
            Change::Deploy {
                volume: Some(id), ..
            }
            | Change::UpdateVolume { id, .. }
            | Change::DeleteVolume { id } => live.transfers.volume_busy(id),
            _ => false,
        };
        if volume_in_transfer {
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
                |result| msg(Event::Deployed(result)),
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
                            runpod_cockpit::runpod::migration::Plan::available(pod, &snapshot)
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
                            PodId::from(id),
                            plan,
                            offer,
                            copy,
                            snapshot.clone(),
                        );
                    }
                }
                live.editor = None;
                return self.update_start(starts::Message::Begin(PodId::from(id), migrate));
            }
            live.editor = None;
            live.starts.jobs.remove(id.as_str());
        }
        live.editor = None;
        live.busy = true;
        Task::perform(
            async move { client.apply(&change, &snapshot).await },
            |result| msg(Event::Finished(result)),
        )
    }
}
