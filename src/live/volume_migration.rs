//! The dialog that copies a network volume to another data center, and the
//! lifecycle of the transfer it starts.
use super::{
    Gate, Notice,
    relocate::{self, VolumeDialogStage, VolumeFailure, VolumeMigration, VolumeMigrationFailure},
    s3_key,
};
use crate::{
    App, Msg, accounts,
    domain::{AccountId, VolumeId},
};
use iced::Task;
use runpod_cockpit::runpod::{Error, Snapshot, catalog::Center};
use std::sync::{Arc, atomic::AtomicBool};

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Open(VolumeId),
    Loaded {
        account: AccountId,
        base: Arc<Snapshot>,
        volume: VolumeId,
        fresh: Arc<Snapshot>,
        centers: Result<Arc<Vec<Center>>, Error>,
    },
    /// Choose the destination data center by its ID.
    PickTarget(String),
    BackToTargets,
    Confirm,
    /// Ask the running transfer of this volume to stop.
    Cancel(VolumeId),
    Finished(
        VolumeId,
        Arc<AtomicBool>,
        Result<VolumeId, VolumeMigrationFailure>,
    ),
}

impl Event {
    pub(super) fn gate(&self) -> Gate {
        match self {
            Self::Open(_) | Self::PickTarget(_) | Self::BackToTargets | Self::Confirm => {
                Gate::Request
            }
            Self::Loaded { .. } => Gate::Response,
            Self::Cancel(_) => Gate::Free,
            Self::Finished(..) => Gate::Session,
        }
    }
}

fn msg(event: Event) -> Msg {
    Msg::Live(super::Event::VolumeMigration(event))
}

impl App {
    pub(super) fn update_volume_migration(&mut self, event: Event) -> Task<Msg> {
        let live = &mut self.live;
        match event {
            Event::Open(id) => return self.open_volume_migration(id),
            Event::Loaded {
                account,
                base,
                volume,
                fresh,
                centers,
            } => return self.volume_migration_loaded(account, &base, &volume, &fresh, centers),
            Event::PickTarget(target) => {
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
            Event::BackToTargets => {
                if let Some(dialog) = live.transfers.volume_migration.as_mut()
                    && dialog.stage == VolumeDialogStage::Ready
                {
                    dialog.selected = None;
                }
            }
            Event::Confirm => return self.confirm_volume_migration(),
            Event::Cancel(id) => {
                if let Some(transfer) = self.live.transfers.volume_active.get(&id) {
                    transfer
                        .cancel
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                }
                return Task::none();
            }
            Event::Finished(volume, token, result) => {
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
                    Err(VolumeMigrationFailure {
                        reason: VolumeFailure::Cancelled,
                        target,
                    }) => Notice::VolumeMigrationCancelled { target },
                    Err(VolumeMigrationFailure { reason, target }) => {
                        Notice::VolumeMigrationFailed { reason, target }
                    }
                });
                return self
                    .accounts
                    .update(accounts::Event::Refresh)
                    .map(Msg::Account);
            }
        }
        Task::none()
    }

    /// Open the dialog and load a fresh snapshot with the data centers.
    fn open_volume_migration(&mut self, id: VolumeId) -> Task<Msg> {
        let Some(session) = &self.accounts.session else {
            return Task::none();
        };
        let Some(snapshot) = session.snapshot.clone() else {
            return Task::none();
        };
        let live = &mut self.live;
        if live.transfers.volume_busy(id.as_str()) {
            return Task::none();
        }
        live.editor = None;
        live.transfers.pod_migration = None;
        live.transfers.picking = false;
        live.transfers.volume_migration = Some(VolumeMigration::loading(id.clone()));
        live.busy = true;
        live.notice = None;
        let client = session.client.clone();
        let account = AccountId::from(&session.account.id);
        let base = snapshot.clone();
        Task::perform(
            async move {
                let (snapshot, centers) = tokio::join!(client.snapshot(), client.centers());
                Event::Loaded {
                    account,
                    base,
                    volume: id,
                    fresh: Arc::new(snapshot),
                    centers: centers.map(Arc::new),
                }
            },
            msg,
        )
    }

    /// Fill the dialog from the fresh snapshot and the data centers.
    fn volume_migration_loaded(
        &mut self,
        account: AccountId,
        base: &Arc<Snapshot>,
        volume: &VolumeId,
        fresh: &Arc<Snapshot>,
        centers: Result<Arc<Vec<Center>>, Error>,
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
        let Some(dialog) = live.transfers.volume_migration.as_mut() else {
            return Task::none();
        };
        if dialog.volume_id != *volume {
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
                        if let Some(volume_data) = volumes.iter().find(|item| item.id == *volume) {
                            dialog.stage = VolumeDialogStage::Ready;
                            load_s3 = relocate::volume_blockers(volume_data, fresh).is_empty();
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
            return s3_key::load(account);
        }
        Task::none()
    }

    /// Start the transfer if the reviewed volume, target and price still
    /// hold.
    fn confirm_volume_migration(&mut self) -> Task<Msg> {
        let live = &mut self.live;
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
            let (Some(fresh), Some(centers)) = (dialog.fresh.as_deref(), dialog.centers.as_deref())
            else {
                return Task::none();
            };
            let Some(volume) = fresh
                .volumes
                .as_ref()
                .ok()
                .and_then(|volumes| volumes.iter().find(|item| item.id == dialog.volume_id))
            else {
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
        self.begin_volume_migration(volume_id, target, reviewed_volume, reviewed_price)
    }
}
