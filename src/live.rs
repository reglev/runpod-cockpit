//! State and effects for authenticated resource management.
//!
//! Each area of the dashboard owns its events and their handler in a
//! submodule. This module decides whether an event may run at all and routes
//! it to its area.
mod access;
mod catalog;
mod editing;
mod editor;
mod gpu;
mod images;
pub(crate) mod monitor;
mod pod_migration;
pub(crate) mod profiles;
pub(crate) mod relocate;
pub(crate) mod retry;
mod s3_key;
pub(crate) mod ssh;
pub(crate) mod starts;
mod volume_migration;
use crate::{
    App, Msg, accounts,
    domain::{PodId, RunToken, VolumeId},
};
pub(crate) use access::Event as AccessEvent;
pub(crate) use catalog::Event as CatalogEvent;
pub(crate) use editing::Event as EditorEvent;
pub(crate) use editor::{Draft, Edit, Form};
pub(crate) use gpu::{Filter, Finder, Sort};
use iced::Task;
pub(crate) use images::{ImageEvent, ImagePicker};
pub(crate) use pod_migration::Event as PodMigrationEvent;
use profiles::actions::{Failure as ProfileFailure, ProfileStatus};
use relocate::{Relocated, RelocationFailure, VolumeFailure};
use runpod_cockpit::runpod::{Error, Snapshot, catalog::Center};
pub(crate) use s3_key::Event as S3Event;
use std::sync::Arc;
pub(crate) use volume_migration::Event as VolumeMigrationEvent;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Tab {
    #[default]
    Overview,
    Pods,
    Volumes,
    Gpus,
    Profiles,
}

#[derive(Clone, Debug)]
pub(crate) enum Event {
    ProfileSnapshot(
        RunToken,
        Arc<Snapshot>,
        Arc<Snapshot>,
        Result<ProfileStatus, ProfileFailure>,
    ),
    Profiles(profiles::Message),
    Observed(Box<monitor::Sample>),
    Images(ImageEvent),
    Tab(Tab),
    Refresh,
    /// Close the editor and every migration dialog.
    Cancel,
    Catalog(CatalogEvent),
    Editor(EditorEvent),
    S3(S3Event),
    Access(AccessEvent),
    PodMigration(PodMigrationEvent),
    VolumeMigration(VolumeMigrationEvent),
}

/// What must hold before an event is processed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Gate {
    /// Touches local state only and runs even without a session.
    Free,
    /// Needs a session with a snapshot but ignores the busy flag, like the
    /// result of a background transfer.
    Session,
    /// A user request. It is dropped while another request is outstanding.
    Request,
    /// The answer to the outstanding request. It is dropped when none is
    /// pending.
    Response,
}

impl Event {
    fn gate(&self) -> Gate {
        match self {
            Self::ProfileSnapshot(..) | Self::Profiles(_) | Self::Observed(_) => Gate::Free,
            Self::Images(ImageEvent::Loaded(_)) => Gate::Response,
            Self::Images(_) | Self::Tab(_) | Self::Refresh | Self::Cancel => Gate::Request,
            Self::Access(event) => event.gate(),
            Self::Catalog(event) => event.gate(),
            Self::Editor(event) => event.gate(),
            Self::S3(event) => event.gate(),
            Self::PodMigration(event) => event.gate(),
            Self::VolumeMigration(event) => event.gate(),
        }
    }
}

#[derive(Debug)]
pub(crate) enum Notice {
    Failure(Error),
    Success(Option<String>),
    ShellError,
    Copied,
    MissingS3,
    Relocated(Relocated),
    RelocationFailed(RelocationFailure),
    VolumeMigrated {
        source: VolumeId,
        target: VolumeId,
    },
    VolumeMigrationCancelled {
        target: Option<VolumeId>,
    },
    VolumeMigrationFailed {
        reason: VolumeFailure,
        target: Option<VolumeId>,
    },
    EndpointError,
}

#[derive(Debug, Default)]
pub(crate) struct Dashboard {
    pub profiles: profiles::Browser,
    pub monitors: std::collections::BTreeMap<PodId, monitor::Watch>,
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
            profiles: profiles::Browser::default(),
            monitors: std::collections::BTreeMap::new(),
            starts: starts::Jobs::default(),
            transfers: relocate::Transfers::default(),
            identities: ssh::Identities::demo(),
            images: ImagePicker::default(),
            tab: Tab::default(),
            busy: false,
            notice: None,
            finder: Finder::default(),
            centers: Arc::default(),
            editor: None,
        }
    }
}

impl App {
    pub(super) fn update_live(&mut self, event: Event) -> Task<Msg> {
        // The offline demo answers everything that would leave the process.
        if !matches!(event, Event::ProfileSnapshot(..) | Event::Profiles(_))
            && let Some(task) = self.demo_live_event(&event)
        {
            return task;
        }
        if !self.admit(event.gate()) {
            return Task::none();
        }
        match event {
            Event::ProfileSnapshot(token, base, fresh, result) => {
                self.profile_snapshot(token, &base, fresh, result)
            }
            Event::Profiles(message) => self.update_profiles(message),
            Event::Observed(sample) => {
                self.receive_sample(*sample);
                Task::none()
            }
            Event::Images(_) | Event::Tab(_) | Event::Refresh | Event::Cancel => {
                self.update_dashboard(event)
            }
            Event::Catalog(event) => self.update_catalog(event),
            Event::Editor(event) => self.update_editor(event),
            Event::S3(event) => self.update_s3(event),
            Event::Access(event) => self.update_access(event),
            Event::PodMigration(event) => self.update_pod_migration(event),
            Event::VolumeMigration(event) => self.update_volume_migration(event),
        }
    }

    /// Check the precondition of an event. Admitting a request or a response
    /// clears the busy flag and the previous notice.
    fn admit(&mut self, gate: Gate) -> bool {
        if gate == Gate::Free {
            return true;
        }
        if self
            .accounts
            .session
            .as_ref()
            .is_none_or(|session| session.snapshot.is_none())
        {
            return false;
        }
        if gate == Gate::Session {
            return true;
        }
        if self.accounts.busy || self.live.busy != (gate == Gate::Response) {
            return false;
        }
        self.live.busy = false;
        self.live.notice = None;
        true
    }

    /// Adopt the snapshot a profile status check was made against, then
    /// deliver the status to the profile browser.
    fn profile_snapshot(
        &mut self,
        token: RunToken,
        base: &Arc<Snapshot>,
        fresh: Arc<Snapshot>,
        result: Result<ProfileStatus, ProfileFailure>,
    ) -> Task<Msg> {
        if !self
            .live
            .profiles
            .running
            .as_ref()
            .is_some_and(|r| r.token == token)
        {
            return Task::none();
        }
        if let Some(current) = self
            .accounts
            .session
            .as_mut()
            .and_then(|s| s.snapshot.as_mut())
            && Arc::ptr_eq(current, base)
            && fresh.pods.is_ok()
            && fresh.volumes.is_ok()
            && !self.accounts.busy
            && !self.live.busy
            && self.live.tab == Tab::Profiles
        {
            *current = fresh;
        }
        self.update_live(Event::Profiles(profiles::Message::Checked(token, result)))
    }

    fn update_profiles(&mut self, message: profiles::Message) -> Task<Msg> {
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
                .is_some_and(|r| r.token == token)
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
                self.live.profiles.log.status = Some(profiles::TimedStatus {
                    elapsed: crate::demo::status_duration(),
                    result: Ok(status),
                });
                return task;
            }
            let client = session.client.clone();
            return Task::perform(
                async move {
                    tokio::time::timeout(std::time::Duration::from_secs(20), async {
                        let fresh = Arc::new(client.snapshot().await);
                        let result = profiles::probe::inspect(&fresh, kind, &profile, &root).await;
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
            return self.demo_profile_execute(token, &request);
        }
        if refresh {
            return Task::batch([
                task,
                self.accounts
                    .update(accounts::Event::Refresh)
                    .map(Msg::Account),
            ]);
        }
        task
    }

    /// Events of the dashboard frame: tabs, refresh and closing dialogs.
    fn update_dashboard(&mut self, event: Event) -> Task<Msg> {
        let Some(session) = &self.accounts.session else {
            return Task::none();
        };
        let live = &mut self.live;
        match event {
            Event::Images(event) => return live.update_images(event, session),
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
            Event::Cancel => {
                live.editor = None;
                live.transfers.pod_migration = None;
                live.transfers.volume_migration = None;
                live.transfers.picking = false;
            }
            _ => {}
        }
        Task::none()
    }
}
