//! Explicit, user-confirmed migration to a selected GPU/site. Same-site keeps
//! the existing volume. Cross-site creates a new volume, copies and verifies
//! data via S3 before creating a replacement pod. Source resources are retained.
use crate::{
    App, Msg,
    domain::{AccountId, PodId, PodStatus, VolumeId},
    live::{Event, PodMigrationEvent, VolumeMigrationEvent},
};
use iced::Task;
use runpod_cockpit::{
    runpod::{
        Error, Snapshot, Volume,
        catalog::{Center, Offer, Stock},
        migration::{Outcome, Phase, Plan},
        operations::Change,
    },
    s3::{self, SharedProgress, TransferError},
};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone)]
pub(crate) struct Relocate {
    volumes: Vec<VolumeId>,
    pub stage: Arc<Mutex<Stage>>,
    pub progress: SharedProgress,
    pub cancel: Arc<AtomicBool>,
    pub target: Arc<Mutex<Option<String>>>,
}

// The S3 progress counters are opaque to formatting.
impl std::fmt::Debug for Relocate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Relocate")
            .field("volumes", &self.volumes)
            .field("stage", &self.stage)
            .field("cancel", &self.cancel)
            .field("target", &self.target)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub(crate) enum Stage {
    Preparing,
    CreatingVolumes,
    Copying(String),
    CreatingPod,
    Local(Phase),
    Done { pod: PodId },
    Failed { reason: String },
    Cancelled,
}

// `Phase` is opaque to formatting.
impl std::fmt::Debug for Stage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Preparing => f.write_str("Preparing"),
            Self::CreatingVolumes => f.write_str("CreatingVolumes"),
            Self::Copying(name) => f.debug_tuple("Copying").field(name).finish(),
            Self::CreatingPod => f.write_str("CreatingPod"),
            Self::Local(_) => f.write_str("Local(..)"),
            Self::Done { pod } => f.debug_struct("Done").field("pod", pod).finish(),
            Self::Failed { reason } => f.debug_struct("Failed").field("reason", reason).finish(),
            Self::Cancelled => f.write_str("Cancelled"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OfferBlock {
    Incompatible,
    NoStock,
    LocationRequired,
    S3Unsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RankedOffer {
    pub index: usize,
    pub block: Option<OfferBlock>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VolumeBlocker {
    Attached,
    PodsUnknown,
    SourceS3Unsupported,
    SizeUnsupported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TargetBlocker {
    CenterUnavailable,
    SameLocation,
    S3Unsupported,
    TierUnsupported,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum VolumeFailure {
    Conflict,
    Api(Error),
    Transfer(TransferError),
    Cancelled,
}

// Diagnostic text only. The interface shows translated labels instead.
impl std::fmt::Display for VolumeFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict => f.write_str("the reviewed volume or target changed"),
            Self::Api(error) => write!(f, "Runpod API error: {error:?}"),
            Self::Transfer(error) => write!(f, "transfer failed: {error}"),
            Self::Cancelled => f.write_str("the volume migration was cancelled"),
        }
    }
}

impl std::error::Error for VolumeFailure {}

/// Result of a finished pod relocation. The new volumes are listed so the
/// user can find them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Relocated {
    pub pod: PodId,
    pub volumes: Vec<VolumeId>,
}

/// A relocation that stopped early. Volumes created before the failure are
/// retained and listed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RelocationFailure {
    pub reason: String,
    pub volumes: Vec<VolumeId>,
}

/// A volume migration that stopped early. A target volume that was already
/// created is retained and named.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct VolumeMigrationFailure {
    pub reason: VolumeFailure,
    pub target: Option<VolumeId>,
}

#[derive(Debug, Clone)]
pub(crate) struct PodMigration {
    pub pod_id: PodId,
    pub stage: PodStage,
    pub fresh: Option<Arc<Snapshot>>,
    pub plan: Option<Plan>,
    pub offers: Option<Arc<Vec<Offer>>>,
    pub selected: Option<Offer>,
    pub copy_disk: bool,
    pub error: Option<Error>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PodStage {
    Loading,
    StopFirst { can_stop: bool },
    Unavailable,
    Choose,
    Confirm,
    Failed,
}

impl PodMigration {
    pub(crate) fn loading(pod_id: PodId) -> Self {
        Self {
            pod_id,
            stage: PodStage::Loading,
            fresh: None,
            plan: None,
            offers: None,
            selected: None,
            copy_disk: false,
            error: None,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct VolumeMigration {
    pub volume_id: VolumeId,
    pub stage: VolumeDialogStage,
    pub fresh: Option<Arc<Snapshot>>,
    pub centers: Option<Arc<Vec<Center>>>,
    pub selected: Option<String>,
    pub error: Option<Error>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VolumeDialogStage {
    Loading,
    Ready,
    Failed,
}

impl VolumeMigration {
    pub(crate) fn loading(volume_id: VolumeId) -> Self {
        Self {
            volume_id,
            stage: VolumeDialogStage::Loading,
            fresh: None,
            centers: None,
            selected: None,
            error: None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct VolumeTransfer {
    pub stage: Arc<Mutex<VolumeStage>>,
    pub progress: SharedProgress,
    pub cancel: Arc<AtomicBool>,
    pub target: Arc<Mutex<Option<String>>>,
}

// The S3 progress counters are opaque to formatting.
impl std::fmt::Debug for VolumeTransfer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VolumeTransfer")
            .field("stage", &self.stage)
            .field("cancel", &self.cancel)
            .field("target", &self.target)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum VolumeStage {
    Preparing,
    Creating,
    Copying,
    Done { target: VolumeId },
    Failed { reason: VolumeFailure },
    Cancelled,
}

#[derive(Default)]
pub(crate) struct Transfers {
    pub active: BTreeMap<PodId, Relocate>,
    pub volume_active: BTreeMap<VolumeId, VolumeTransfer>,
    pub pod_migration: Option<PodMigration>,
    pub volume_migration: Option<VolumeMigration>,
    pub s3_secret: Option<runpod_cockpit::vault::Secret>,
    pub s3_unavailable: bool,
    pub alternatives: Option<Arc<Vec<Offer>>>,
    pub picking: bool,
    /// The S3 key while it is being typed. Never formatted.
    pub s3_input: String,
    pub save_error: bool,
}

// `s3_input` holds a key in clear until it is saved, so it is left out.
impl std::fmt::Debug for Transfers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Transfers")
            .field("active", &self.active)
            .field("volume_active", &self.volume_active)
            .field("pod_migration", &self.pod_migration)
            .field("volume_migration", &self.volume_migration)
            .field("s3_secret", &self.s3_secret)
            .field("s3_unavailable", &self.s3_unavailable)
            .field("alternatives", &self.alternatives)
            .field("picking", &self.picking)
            .field("save_error", &self.save_error)
            .finish_non_exhaustive()
    }
}

impl Transfers {
    pub(crate) fn busy(&self, id: &str) -> bool {
        self.active.contains_key(id)
            || self
                .active
                .values()
                .any(|t| t.target.lock().is_ok_and(|v| v.as_deref() == Some(id)))
    }
    pub(crate) fn volume_busy(&self, id: &str) -> bool {
        self.active
            .values()
            .any(|t| t.volumes.iter().any(|v| v.as_str() == id))
            || self.volume_active.contains_key(id)
            || self
                .volume_active
                .values()
                .any(|t| t.target.lock().is_ok_and(|v| v.as_deref() == Some(id)))
    }
    pub(crate) fn running(&self) -> bool {
        !self.active.is_empty() || !self.volume_active.is_empty()
    }

    pub(crate) fn cancel_all(&self) {
        for transfer in self.active.values() {
            transfer.cancel.store(true, Ordering::Relaxed);
        }
        for transfer in self.volume_active.values() {
            transfer.cancel.store(true, Ordering::Relaxed);
        }
    }
}

fn stock_rank(stock: Stock) -> u8 {
    match stock {
        Stock::High => 3,
        Stock::Medium => 2,
        Stock::Low => 1,
        Stock::None => 0,
    }
}

fn offer_category(plan: &Plan, offer: &Offer) -> u8 {
    let same_site = !plan.location.is_empty() && offer.location.id == plan.location;
    let same_gpu = offer.id == plan.gpu.id;
    match (same_site, same_gpu) {
        (true, true) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (false, false) => 3,
    }
}

/// Why an offer cannot be used for a migration, independent of stock ranking.
pub(crate) fn offer_block(plan: &Plan, offer: &Offer) -> Option<OfferBlock> {
    if offer.cloud != plan.cloud
        || offer.count != plan.gpu.count
        || !offer.hourly.is_finite()
        || offer.hourly <= 0.
    {
        return Some(OfferBlock::Incompatible);
    }
    if offer.location.availability == Stock::None {
        return Some(OfferBlock::NoStock);
    }
    if offer.location.id.is_empty() && !plan.mounts.is_empty() {
        return Some(OfferBlock::LocationRequired);
    }
    if plan.needs_s3(offer)
        && (!s3::s3_supported(&plan.location) || !s3::s3_supported(&offer.location.id))
    {
        return Some(OfferBlock::S3Unsupported);
    }
    None
}

fn block_rank(block: Option<OfferBlock>) -> u8 {
    match block {
        None => 0,
        Some(OfferBlock::NoStock) => 1,
        Some(OfferBlock::LocationRequired) => 2,
        Some(OfferBlock::S3Unsupported) => 3,
        Some(OfferBlock::Incompatible) => 4,
    }
}

/// Rank available, compatible offers first. Same site and same GPU are preferred
/// to avoid copying data and changing hardware; stock and price break ties.
/// Unavailable offers stay in the list with their blocking reason.
pub(crate) fn ranked_offers(plan: &Plan, offers: &[Offer]) -> Vec<RankedOffer> {
    let mut ranked = offers
        .iter()
        .enumerate()
        .map(|(index, offer)| RankedOffer {
            index,
            block: offer_block(plan, offer),
        })
        .collect::<Vec<_>>();
    ranked.sort_by(|left, right| {
        let a = &offers[left.index];
        let b = &offers[right.index];
        block_rank(left.block)
            .cmp(&block_rank(right.block))
            .then_with(|| offer_category(plan, a).cmp(&offer_category(plan, b)))
            .then_with(|| {
                stock_rank(b.location.availability).cmp(&stock_rank(a.location.availability))
            })
            .then_with(|| a.hourly.total_cmp(&b.hourly))
            .then_with(|| a.location.id.cmp(&b.location.id))
            .then_with(|| a.id.cmp(&b.id))
            .then_with(|| left.index.cmp(&right.index))
    });
    ranked
}

/// Constraints on the source volume that prevent an independent migration.
pub(crate) fn volume_blockers(volume: &Volume, snapshot: &Snapshot) -> Vec<VolumeBlocker> {
    let mut blockers = Vec::new();
    match &snapshot.pods {
        Ok(pods) => {
            if pods.iter().any(|pod| {
                pod.uses_volume(&volume.id)
                    && !matches!(
                        PodStatus::of(pod),
                        PodStatus::Exited | PodStatus::Terminated
                    )
            }) {
                blockers.push(VolumeBlocker::Attached);
            }
        }
        Err(_) => blockers.push(VolumeBlocker::PodsUnknown),
    }
    if !s3::s3_supported(&volume.location) {
        blockers.push(VolumeBlocker::SourceS3Unsupported);
    }
    if !(10..=4096).contains(&volume.size) {
        blockers.push(VolumeBlocker::SizeUnsupported);
    }
    blockers
}

/// Constraints on a destination datacenter for an independent volume copy.
pub(crate) fn target_blockers(
    volume: &Volume,
    centers: &[Center],
    target: &str,
) -> Vec<TargetBlocker> {
    let mut blockers = Vec::new();
    if target == volume.location {
        blockers.push(TargetBlocker::SameLocation);
    }
    if let Some(center) = centers.iter().find(|center| center.id == target) {
        if !s3::s3_supported(target) {
            blockers.push(TargetBlocker::S3Unsupported);
        }
        if !center
            .network_volume_types
            .iter()
            .any(|tier| tier == &volume.tier)
        {
            blockers.push(TargetBlocker::TierUnsupported);
        }
    } else {
        blockers.push(TargetBlocker::CenterUnavailable);
    }
    blockers
}

impl App {
    pub(crate) fn begin_relocate(
        &mut self,
        pod_id: PodId,
        plan: Plan,
        offer: Offer,
        copy_disk: bool,
        snapshot: Arc<Snapshot>,
    ) -> Task<Msg> {
        let Some(session) = self.accounts.session.as_ref() else {
            return Task::none();
        };
        let client = session.client.clone();
        let account_id = AccountId::from(&session.account.id);
        let secret = self.live.transfers.s3_secret.clone();
        if self.live.transfers.busy(pod_id.as_str())
            || self
                .live
                .starts
                .jobs
                .get(&pod_id)
                .is_some_and(super::starts::Job::active)
            || plan
                .mounts
                .iter()
                .any(|m| self.live.transfers.volume_busy(&m.volume_id))
            || self.live.profiles.mutating()
        {
            self.live.notice = Some(crate::live::Notice::Failure(Error::Conflict));
            return Task::none();
        }
        if plan.needs_s3(&offer) && secret.is_none() {
            self.live.notice = Some(crate::live::Notice::MissingS3);
            return Task::none();
        }
        let progress = SharedProgress::default();
        let stage = Arc::new(Mutex::new(Stage::Preparing));
        let cancel = Arc::new(AtomicBool::new(false));
        let target = Arc::new(Mutex::new(None));
        self.live.transfers.active.insert(
            pod_id.clone(),
            Relocate {
                volumes: plan
                    .mounts
                    .iter()
                    .map(|m| VolumeId::from(&m.volume_id))
                    .collect(),
                stage: stage.clone(),
                progress: progress.clone(),
                cancel: cancel.clone(),
                target: target.clone(),
            },
        );
        self.live.editor = None;
        self.live.transfers.pod_migration = None;
        self.live.transfers.volume_migration = None;
        let context = Context {
            account_id,
            secret,
            copy_disk,
            target,
            progress,
            stage: stage.clone(),
            cancel: cancel.clone(),
        };
        Task::perform(
            async move {
                // The worker reports API strings. They become typed here.
                let ids = |volumes: Vec<String>| volumes.into_iter().map(VolumeId::from).collect();
                let result = relocate(&client, &snapshot, &plan, &offer, context)
                    .await
                    .map(|(pod, volumes)| Relocated {
                        pod: PodId::from(pod),
                        volumes: ids(volumes),
                    })
                    .map_err(|(reason, volumes)| RelocationFailure {
                        reason,
                        volumes: ids(volumes),
                    });
                if let Ok(mut state) = stage.lock() {
                    *state = match &result {
                        Ok(done) => Stage::Done {
                            pod: done.pod.clone(),
                        },
                        Err(failure) if failure.reason == CANCELLED => Stage::Cancelled,
                        Err(failure) => Stage::Failed {
                            reason: failure.reason.clone(),
                        },
                    };
                }
                Event::PodMigration(PodMigrationEvent::Finished(pod_id, cancel, result))
            },
            Msg::Live,
        )
    }

    pub(crate) fn begin_volume_migration(
        &mut self,
        volume_id: VolumeId,
        target_center: String,
        reviewed_volume: Volume,
        reviewed_price: Option<f64>,
    ) -> Task<Msg> {
        let Some(session) = self.accounts.session.as_ref() else {
            return Task::none();
        };
        let client = session.client.clone();
        let account_id = AccountId::from(&session.account.id);
        let Some(secret) = self.live.transfers.s3_secret.clone() else {
            self.live.notice = Some(crate::live::Notice::MissingS3);
            return Task::none();
        };
        if self.live.transfers.volume_busy(volume_id.as_str())
            || self.live.profiles.mutating()
            || session
                .snapshot
                .as_ref()
                .and_then(|s| s.pods.as_ref().ok())
                .is_some_and(|pods| {
                    pods.iter().any(|p| {
                        p.uses_volume(volume_id.as_str())
                            && self
                                .live
                                .starts
                                .jobs
                                .get(p.id.as_str())
                                .is_some_and(super::starts::Job::active)
                    })
                })
        {
            self.live.notice = Some(crate::live::Notice::Failure(Error::Conflict));
            return Task::none();
        }
        let progress = SharedProgress::default();
        let stage = Arc::new(Mutex::new(VolumeStage::Preparing));
        let cancel = Arc::new(AtomicBool::new(false));
        let target = Arc::new(Mutex::new(None));
        self.live.transfers.volume_active.insert(
            volume_id.clone(),
            VolumeTransfer {
                stage: stage.clone(),
                progress: progress.clone(),
                cancel: cancel.clone(),
                target: target.clone(),
            },
        );
        self.live.editor = None;
        self.live.transfers.pod_migration = None;
        self.live.transfers.volume_migration = None;
        let context = VolumeContext {
            account_id,
            secret,
            target,
            progress,
            stage: stage.clone(),
            cancel: cancel.clone(),
            reviewed_volume,
            reviewed_price,
        };
        Task::perform(
            async move {
                // The worker reports API strings. They become typed here.
                let result = migrate_volume(&client, volume_id.as_str(), &target_center, context)
                    .await
                    .map(VolumeId::from)
                    .map_err(|(reason, target)| VolumeMigrationFailure {
                        reason,
                        target: target.map(VolumeId::from),
                    });
                if let Ok(mut state) = stage.lock() {
                    *state = match &result {
                        Ok(target) => VolumeStage::Done {
                            target: target.clone(),
                        },
                        Err(failure) if failure.reason == VolumeFailure::Cancelled => {
                            VolumeStage::Cancelled
                        }
                        Err(failure) => VolumeStage::Failed {
                            reason: failure.reason,
                        },
                    };
                }
                Event::VolumeMigration(VolumeMigrationEvent::Finished(volume_id, cancel, result))
            },
            Msg::Live,
        )
    }
}

struct VolumeContext {
    account_id: AccountId,
    secret: runpod_cockpit::vault::Secret,
    target: Arc<Mutex<Option<String>>>,
    progress: SharedProgress,
    stage: Arc<Mutex<VolumeStage>>,
    cancel: Arc<AtomicBool>,
    reviewed_volume: Volume,
    reviewed_price: Option<f64>,
}

impl std::fmt::Debug for VolumeContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VolumeContext")
            .field("account_id", &self.account_id)
            .field("target", &self.target)
            .field("stage", &self.stage)
            .field("cancel", &self.cancel)
            .field("reviewed_volume", &self.reviewed_volume)
            .field("reviewed_price", &self.reviewed_price)
            .finish_non_exhaustive()
    }
}

async fn migrate_volume(
    client: &runpod_cockpit::runpod::Runpod,
    volume_id: &str,
    target_center: &str,
    context: VolumeContext,
) -> Result<String, (VolumeFailure, Option<String>)> {
    let VolumeContext {
        account_id,
        secret,
        target,
        progress,
        stage,
        cancel,
        reviewed_volume,
        reviewed_price,
    } = context;
    if cancel.load(Ordering::Relaxed) {
        return Err((VolumeFailure::Cancelled, None));
    }
    let (snapshot, centers) = tokio::join!(client.snapshot(), client.centers());
    if cancel.load(Ordering::Relaxed) {
        return Err((VolumeFailure::Cancelled, None));
    }
    let centers = centers.map_err(|error| (VolumeFailure::Api(error), None))?;
    let volumes = snapshot
        .volumes
        .as_ref()
        .map_err(|error| (VolumeFailure::Api(*error), None))?;
    let source = volumes
        .iter()
        .find(|volume| volume.id == volume_id)
        .cloned()
        .ok_or((VolumeFailure::Conflict, None))?;
    if !volume_blockers(&source, &snapshot).is_empty()
        || !target_blockers(&source, &centers, target_center).is_empty()
    {
        return Err((VolumeFailure::Conflict, None));
    }
    if source.size != reviewed_volume.size
        || source.tier != reviewed_volume.tier
        || source.location != reviewed_volume.location
    {
        return Err((VolumeFailure::Conflict, None));
    }
    let fresh_price = centers
        .iter()
        .find(|center| center.id == target_center)
        .and_then(|center| center.monthly_price(&source.tier, source.size));
    let price_ok = match (reviewed_price, fresh_price) {
        (Some(limit), Some(price)) => price <= limit + 0.00001,
        (None, None) => true,
        _ => false,
    };
    if !price_ok {
        return Err((VolumeFailure::Conflict, None));
    }
    let change = Change::CreateVolume {
        name: format!("{}-migrated", source.name),
        location: target_center.to_owned(),
        tier: source.tier.clone(),
        size: source.size,
    };
    if !change.valid_for(&snapshot) {
        return Err((VolumeFailure::Conflict, None));
    }
    if let Ok(mut state) = stage.lock() {
        *state = VolumeStage::Creating;
    }
    s3::check_volume_access(&source.location, &source.id, account_id.as_str(), &secret)
        .await
        .map_err(|error| (VolumeFailure::Transfer(error), None))?;
    if cancel.load(Ordering::Relaxed) {
        return Err((VolumeFailure::Cancelled, None));
    }
    let created = client
        .apply(&change, &snapshot)
        .await
        .map_err(|error| (VolumeFailure::Api(error), None))?;
    let Some(new_id) = created else {
        return Err((VolumeFailure::Api(Error::InvalidResponse), None));
    };
    if let Ok(mut slot) = target.lock() {
        *slot = Some(new_id.clone());
    }
    if cancel.load(Ordering::Relaxed) {
        return Err((VolumeFailure::Cancelled, Some(new_id)));
    }
    if let Ok(mut state) = stage.lock() {
        *state = VolumeStage::Copying;
    }
    let (progress_ref, cancel_ref) = (progress.clone(), cancel.clone());
    match s3::copy_volume(
        account_id.into(),
        secret,
        (source.location.clone(), source.id.clone()),
        (target_center.to_owned(), new_id.clone()),
        progress_ref,
        cancel_ref,
    )
    .await
    {
        Ok(_) => Ok(new_id),
        Err(TransferError::Cancelled) => Err((VolumeFailure::Cancelled, Some(new_id))),
        Err(error) => Err((VolumeFailure::Transfer(error), Some(new_id))),
    }
}

/// Failure reason the relocation worker reports after a user cancellation.
const CANCELLED: &str = "Cancelled";

struct Context {
    account_id: AccountId,
    secret: Option<runpod_cockpit::vault::Secret>,
    copy_disk: bool,
    target: Arc<Mutex<Option<String>>>,
    progress: SharedProgress,
    stage: Arc<Mutex<Stage>>,
    cancel: Arc<AtomicBool>,
}

impl std::fmt::Debug for Context {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("account_id", &self.account_id)
            .field("copy_disk", &self.copy_disk)
            .field("target", &self.target)
            .field("stage", &self.stage)
            .field("cancel", &self.cancel)
            .finish_non_exhaustive()
    }
}

async fn relocate(
    client: &runpod_cockpit::runpod::Runpod,
    snapshot: &Snapshot,
    plan: &Plan,
    offer: &Offer,
    context: Context,
) -> Result<(String, Vec<String>), (String, Vec<String>)> {
    let Context {
        account_id,
        secret,
        copy_disk,
        target,
        progress,
        stage,
        cancel,
    } = context;
    let mut new_volumes = Vec::new();
    let mut mounts = plan.mounts.clone();
    if copy_disk {
        let result = client
            .copy_local(plan, offer, &cancel, |phase, id| {
                if let Ok(mut slot) = target.lock() {
                    *slot = Some(id.to_owned());
                }
                if let Ok(mut state) = stage.lock() {
                    *state = Stage::Local(phase);
                }
            })
            .await;
        return match result {
            Ok(id) => Ok((id, new_volumes)),
            Err(reason) => {
                let id = target
                    .lock()
                    .ok()
                    .and_then(|v| v.clone())
                    .unwrap_or_default();
                Err((format!("{reason} {id}"), new_volumes))
            }
        };
    }
    if plan.needs_s3(offer) {
        match client
            .check_offer(plan, offer)
            .await
            .map_err(|e| (format_error(e), vec![]))?
        {
            Some(Outcome::AboveLimit(price)) => {
                return Err((format!("Price is now ${price:.2}/h"), vec![]));
            }
            Some(_) => return Err(("No stock at destination".into(), vec![])),
            None => (),
        }
        client
            .check_source(plan)
            .await
            .map_err(|e| (format_error(e), vec![]))?;
        let secret = secret.ok_or_else(|| ("S3 key missing".to_owned(), new_volumes.clone()))?;
        let volumes = snapshot
            .volumes
            .as_ref()
            .map_err(|e| (format_error(*e), new_volumes.clone()))?;
        // One copy per unique source volume. Network volumes on a pod are in
        // the same datacenter; each is recreated with the same tier and size.
        let mut mapping = BTreeMap::new();
        let mut sources = Vec::new();
        for mount in &plan.mounts {
            if !sources.contains(&mount.volume_id) {
                sources.push(mount.volume_id.clone());
            }
        }
        for (index, source_id) in sources.iter().enumerate() {
            if cancel.load(Ordering::Relaxed) {
                return Err((CANCELLED.into(), new_volumes));
            }
            let source = volumes
                .iter()
                .find(|v| &v.id == source_id)
                .ok_or_else(|| ("Volume missing".to_owned(), new_volumes.clone()))?;
            if !s3::s3_supported(&source.location) || !s3::s3_supported(&offer.location.id) {
                return Err((
                    "S3 API not available in this datacenter".to_owned(),
                    new_volumes.clone(),
                ));
            }
            if let Ok(mut state) = stage.lock() {
                *state = Stage::CreatingVolumes;
            }
            s3::check_volume_access(&source.location, &source.id, account_id.as_str(), &secret)
                .await
                .map_err(|e| (format!("{e:?}"), new_volumes.clone()))?;
            if cancel.load(Ordering::Relaxed) {
                return Err((CANCELLED.into(), new_volumes));
            }
            let change = Change::CreateVolume {
                name: format!("{}-migrated-{}", source.name, index + 1),
                location: offer.location.id.clone(),
                tier: source.tier.clone(),
                size: source.size,
            };
            let created = client
                .apply(&change, snapshot)
                .await
                .map_err(|e| (format_error(e), new_volumes.clone()))?;
            let Some(new_id) = created else {
                return Err(("No volume ID returned".to_owned(), new_volumes.clone()));
            };
            new_volumes.push(new_id.clone());
            if cancel.load(Ordering::Relaxed) {
                return Err((CANCELLED.into(), new_volumes));
            }
            mapping.insert(source_id.clone(), new_id.clone());
            if let Ok(mut state) = stage.lock() {
                *state = Stage::Copying(format!("{} → {}", source.name, new_id));
            }
            let (progress_ref, cancel_ref) = (progress.clone(), cancel.clone());
            s3::copy_volume(
                account_id.clone().into(),
                secret.clone(),
                (source.location.clone(), source.id.clone()),
                (offer.location.id.clone(), new_id.clone()),
                progress_ref,
                cancel_ref,
            )
            .await
            .map_err(|e| (format!("{e:?}"), new_volumes.clone()))?;
        }
        for mount in &mut mounts {
            if let Some(id) = mapping.get(&mount.volume_id) {
                mount.volume_id = id.clone();
            }
        }
    }
    if cancel.load(Ordering::Relaxed) {
        return Err((CANCELLED.to_owned(), new_volumes));
    }
    if let Ok(mut state) = stage.lock() {
        *state = Stage::CreatingPod;
    }
    let outcome = client
        .migrate_to(plan, offer, &mounts, &cancel)
        .await
        .map_err(|e| (format!("{e:?}"), new_volumes.clone()))?;
    match outcome {
        Outcome::Created(pod) => {
            if let Ok(mut state) = stage.lock() {
                *state = Stage::Done {
                    pod: PodId::from(&pod.id),
                };
            }
            Ok((pod.id, new_volumes))
        }
        Outcome::NoStock => Err(("No stock at destination".to_owned(), new_volumes)),
        Outcome::AboveLimit(price) => Err((format!("Price is now ${price:.2}/h"), new_volumes)),
    }
}

fn format_error(error: Error) -> String {
    format!("{error:?}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use runpod_cockpit::runpod::{
        Pod, Volume,
        catalog::{Cloud, Location},
    };

    #[test]
    fn debug_output_never_contains_an_s3_key() {
        let transfers = Transfers {
            s3_input: "s3_typed_canary".into(),
            s3_secret: Some(runpod_cockpit::vault::Secret::new("s3_saved_canary".into())),
            ..Transfers::default()
        };
        let typing = Msg::Live(Event::S3(crate::live::S3Event::Input(
            "s3_event_canary".into(),
        )));
        let output = format!("{transfers:?} {typing:?}");
        assert!(output.contains("Transfers"));
        assert!(output.contains("Input"));
        assert!(!output.contains("canary"), "{output}");
    }

    fn pod() -> Pod {
        serde_json::from_value(serde_json::json!({
            "id": "source",
            "name": "work",
            "cost": 0.8,
            "gpu": {"id": "A", "count": 1},
            "dataCenterId": "EU-CZ-1",
            "cloud": "SECURE",
            "status": "EXITED",
            "actions": ["start", "terminate"],
            "mounts": {"network": [{"volumeId": "vol1", "path": "/workspace"}]}
        }))
        .unwrap()
    }

    fn volume(location: &str, size: u64) -> Volume {
        serde_json::from_value(serde_json::json!({
            "id": "vol1",
            "name": "models",
            "size": size,
            "type": "STANDARD",
            "dataCenter": location
        }))
        .unwrap()
    }

    fn snapshot(pod: &Pod) -> Snapshot {
        Snapshot {
            pods: Ok(vec![pod.clone()]),
            volumes: Ok(vec![volume("EU-CZ-1", 100)]),
            balance: Ok(1.),
        }
    }

    fn offer(
        id: &str,
        location: &str,
        availability: Stock,
        hourly: f64,
        cloud: Cloud,
        count: u32,
    ) -> Offer {
        Offer {
            id: id.into(),
            name: id.into(),
            memory: 24,
            count,
            cloud,
            hourly,
            location: Location {
                id: location.into(),
                name: location.into(),
                availability,
            },
        }
    }

    #[test]
    fn ranked_offers_prefers_available_same_site_and_gpu_and_keeps_blocked_offers() {
        let data = snapshot(&pod());
        let plan = Plan::available(&pod(), &data).unwrap();
        let offers = vec![
            offer("A", "EU-CZ-1", Stock::High, 1.0, Cloud::Secure, 1),
            offer("B", "EU-CZ-1", Stock::High, 0.8, Cloud::Secure, 1),
            offer("A", "US-KS-2", Stock::High, 0.9, Cloud::Secure, 1),
            offer("B", "US-KS-2", Stock::High, 0.7, Cloud::Secure, 1),
            offer("A", "EU-CZ-1", Stock::None, 0.1, Cloud::Secure, 1),
            offer("A", "XX-1", Stock::High, 0.2, Cloud::Secure, 1),
            offer("A", "EU-CZ-1", Stock::High, 0.1, Cloud::Community, 1),
            offer("A", "", Stock::High, 0.3, Cloud::Secure, 1),
        ];
        let ranked = ranked_offers(&plan, &offers);
        assert_eq!(
            ranked.iter().map(|item| item.index).collect::<Vec<_>>(),
            vec![0, 1, 2, 3, 4, 7, 5, 6]
        );
        assert_eq!(
            ranked.iter().map(|item| item.block).collect::<Vec<_>>(),
            vec![
                None,
                None,
                None,
                None,
                Some(OfferBlock::NoStock),
                Some(OfferBlock::LocationRequired),
                Some(OfferBlock::S3Unsupported),
                Some(OfferBlock::Incompatible),
            ]
        );
        assert_eq!(offer_block(&plan, &offers[0]), None);
        assert_eq!(
            offer_block(&plan, &offers[6]),
            Some(OfferBlock::Incompatible)
        );
    }

    #[test]
    fn volume_blockers_report_attachment_unknown_source_and_size() {
        let running = snapshot(&{
            let mut pod = pod();
            pod.status = "RUNNING".into();
            pod
        });
        assert!(
            volume_blockers(&volume("EU-CZ-1", 100), &running).contains(&VolumeBlocker::Attached)
        );
        let stopped = snapshot(&pod());
        assert!(
            stopped
                .pods
                .as_ref()
                .unwrap()
                .iter()
                .all(|pod| pod.uses_volume("vol1"))
        );
        assert_eq!(stopped.pods.as_ref().unwrap()[0].status, "EXITED");
        assert!(volume_blockers(&volume("EU-CZ-1", 100), &stopped).is_empty());
        let terminated = snapshot(&{
            let mut pod = pod();
            pod.status = "TERMINATED".into();
            pod
        });
        assert!(volume_blockers(&volume("EU-CZ-1", 100), &terminated).is_empty());
        let unknown = Snapshot {
            pods: Err(Error::Forbidden),
            volumes: running.volumes.clone(),
            balance: Ok(1.),
        };
        assert!(
            volume_blockers(&volume("EU-CZ-1", 100), &unknown)
                .contains(&VolumeBlocker::PodsUnknown)
        );
        let empty = Snapshot {
            pods: Ok(vec![]),
            volumes: running.volumes.clone(),
            balance: Ok(1.),
        };
        assert!(volume_blockers(&volume("EU-CZ-1", 100), &empty).is_empty());
        assert_eq!(
            volume_blockers(&volume("XX-1", 100), &empty),
            vec![VolumeBlocker::SourceS3Unsupported]
        );
        assert_eq!(
            volume_blockers(&volume("EU-CZ-1", 5), &empty),
            vec![VolumeBlocker::SizeUnsupported]
        );
    }

    #[test]
    fn target_blockers_exclude_same_unsupported_and_incompatible_centers() {
        let centers: Vec<Center> = serde_json::from_value(serde_json::json!([
            {
                "id": "EU-CZ-1",
                "name": "EU",
                "networkVolumeTypes": ["STANDARD"],
                "networkVolumePrice": {"standardPerGbMonth": 0.1}
            },
            {
                "id": "US-KS-2",
                "name": "US",
                "networkVolumeTypes": ["STANDARD"],
                "networkVolumePrice": {"standardPerGbMonth": 0.1}
            },
            {
                "id": "XX-1",
                "name": "No S3",
                "networkVolumeTypes": ["STANDARD"],
                "networkVolumePrice": {}
            },
            {
                "id": "US-GA-2",
                "name": "HP only",
                "networkVolumeTypes": ["HIGH_PERFORMANCE"],
                "networkVolumePrice": {}
            }
        ]))
        .unwrap();
        let source = volume("EU-CZ-1", 100);
        assert_eq!(
            target_blockers(&source, &centers, "EU-CZ-1"),
            vec![TargetBlocker::SameLocation]
        );
        assert!(target_blockers(&source, &centers, "US-KS-2").is_empty());
        assert_eq!(
            target_blockers(&source, &centers, "XX-1"),
            vec![TargetBlocker::S3Unsupported]
        );
        assert_eq!(
            target_blockers(&source, &centers, "US-GA-2"),
            vec![TargetBlocker::TierUnsupported]
        );
        assert_eq!(
            target_blockers(&source, &centers, "NO-SUCH"),
            vec![TargetBlocker::CenterUnavailable]
        );
    }
}
