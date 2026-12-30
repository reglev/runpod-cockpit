//! The dialog that moves a stopped pod to another GPU or site, and the
//! lifecycle of the relocation it starts.
use super::{
    Draft, Form, Gate, Notice,
    relocate::{PodMigration, PodStage, Relocated, RelocationFailure, offer_block},
    s3_key,
};
use crate::{
    App, Msg, accounts,
    domain::{AccountId, PodId, PodStatus},
};
use iced::Task;
use runpod_cockpit::runpod::{
    Error, Snapshot, catalog::Offer, migration::Plan, operations::Action,
};
use std::sync::{Arc, atomic::AtomicBool};

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Open(PodId),
    Loaded {
        account: AccountId,
        base: Arc<Snapshot>,
        pod: PodId,
        fresh: Arc<Snapshot>,
        plan: Option<Box<Plan>>,
        offers: Result<Arc<Vec<Offer>>, Error>,
    },
    PickOffer(usize),
    BackToOffers,
    Confirm,
    /// Review stopping the pod so that it can be migrated afterwards.
    Stop(PodId),
    /// Ask the running relocation of this pod to stop.
    Cancel(PodId),
    Finished(PodId, Arc<AtomicBool>, Result<Relocated, RelocationFailure>),
}

impl Event {
    pub(super) fn gate(&self) -> Gate {
        match self {
            Self::Open(_)
            | Self::PickOffer(_)
            | Self::BackToOffers
            | Self::Confirm
            | Self::Stop(_) => Gate::Request,
            Self::Loaded { .. } => Gate::Response,
            Self::Cancel(_) => Gate::Free,
            Self::Finished(..) => Gate::Session,
        }
    }
}

fn msg(event: Event) -> Msg {
    Msg::Live(super::Event::PodMigration(event))
}

impl App {
    pub(super) fn update_pod_migration(&mut self, event: Event) -> Task<Msg> {
        let live = &mut self.live;
        match event {
            Event::Open(id) => return self.open_pod_migration(id),
            Event::Loaded {
                account,
                base,
                pod,
                fresh,
                plan,
                offers,
            } => return self.pod_migration_loaded(account, &base, &pod, &fresh, plan, offers),
            Event::PickOffer(index) => {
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
            Event::BackToOffers => {
                if let Some(dialog) = live.transfers.pod_migration.as_mut()
                    && dialog.stage == PodStage::Confirm
                {
                    dialog.stage = PodStage::Choose;
                    dialog.selected = None;
                    dialog.copy_disk = false;
                }
            }
            Event::Confirm => return self.confirm_pod_migration(),
            Event::Stop(id) => return self.stop_for_migration(id),
            Event::Cancel(id) => {
                if let Some(transfer) = self.live.transfers.active.get(&id) {
                    transfer
                        .cancel
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
                return Task::none();
            }
            Event::Finished(pod, token, result) => {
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
                    Ok(done) => Notice::Relocated(done),
                    Err(failure) => Notice::RelocationFailed(failure),
                });
                return self
                    .accounts
                    .update(accounts::Event::Refresh)
                    .map(Msg::Account);
            }
        }
        Task::none()
    }

    /// Open the dialog and load a fresh snapshot with the offers that fit
    /// the pod.
    fn open_pod_migration(&mut self, id: PodId) -> Task<Msg> {
        let Some(session) = &self.accounts.session else {
            return Task::none();
        };
        let Some(snapshot) = session.snapshot.clone() else {
            return Task::none();
        };
        let live = &mut self.live;
        if live.transfers.busy(id.as_str()) {
            return Task::none();
        }
        live.editor = None;
        live.transfers.volume_migration = None;
        live.transfers.picking = false;
        live.transfers.pod_migration = Some(PodMigration::loading(id.clone()));
        live.busy = true;
        live.notice = None;
        let client = session.client.clone();
        let account = AccountId::from(&session.account.id);
        let base = snapshot.clone();
        Task::perform(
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
                Event::Loaded {
                    account,
                    base,
                    pod: id,
                    fresh,
                    plan: plan.map(Box::new),
                    offers,
                }
            },
            msg,
        )
    }

    /// Fill the dialog from the fresh snapshot and decide which step it
    /// shows.
    fn pod_migration_loaded(
        &mut self,
        account: AccountId,
        base: &Arc<Snapshot>,
        pod: &PodId,
        fresh: &Arc<Snapshot>,
        plan: Option<Box<Plan>>,
        offers: Result<Arc<Vec<Offer>>, Error>,
    ) -> Task<Msg> {
        let live = &mut self.live;
        if let Some(session) = self.accounts.session.as_mut()
            && session.account.id == account
            && session
                .snapshot
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, base))
        {
            session.snapshot = Some(fresh.clone());
        }
        let Some(dialog) = live.transfers.pod_migration.as_mut() else {
            return Task::none();
        };
        if dialog.pod_id != *pod {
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
            Ok(pods) => {
                if let Some(pod_data) = pods.iter().find(|item| item.id == *pod) {
                    match plan {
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
                            if !matches!(
                                PodStatus::of(pod_data),
                                PodStatus::Exited | PodStatus::Error
                            ) {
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
                    }
                } else {
                    dialog.stage = PodStage::Failed;
                    dialog.error = Some(Error::Conflict);
                }
            }
        }
        if load_s3 && live.transfers.s3_secret.is_none() && !live.transfers.s3_unavailable {
            return s3_key::load(account);
        }
        Task::none()
    }

    /// Start the relocation if the reviewed plan and offer still hold.
    fn confirm_pod_migration(&mut self) -> Task<Msg> {
        let live = &mut self.live;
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
        self.begin_relocate(pod_id, plan, offer, copy, fresh)
    }

    fn stop_for_migration(&mut self, id: PodId) -> Task<Msg> {
        let live = &mut self.live;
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
        if !pod.permits(Action::Stop) || live.transfers.busy(id.as_str()) {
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
        Task::none()
    }
}
