//! Explicit, user-confirmed migration to a selected GPU/site. Same-site keeps
//! the existing volume. Cross-site creates a new volume, copies and verifies
//! data via S3 before creating a replacement pod. Source resources are retained.
use crate::{App, Msg, live::Event};
use iced::Task;
use runpod_cockpit::{
    runpod::{
        Error, Snapshot,
        catalog::Offer,
        migration::{Outcome, Phase, Plan},
        operations::Change,
    },
    s3::{self, SharedProgress},
};
use std::{
    collections::BTreeMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone)]
pub struct Relocate {
    pub stage: Arc<Mutex<Stage>>,
    pub progress: SharedProgress,
    pub cancel: Arc<AtomicBool>,
    pub target: Arc<Mutex<Option<String>>>,
}

#[derive(Clone)]
pub enum Stage {
    Preparing,
    CreatingVolumes,
    Copying(String),
    CreatingPod,
    Local(Phase),
    Done { pod: String },
    Failed { reason: String },
    Cancelled,
}

#[derive(Default)]
pub struct Transfers {
    pub active: BTreeMap<String, Relocate>,
    pub s3_secret: Option<runpod_cockpit::vault::Secret>,
    pub s3_unavailable: bool,
    pub alternatives: Option<Arc<Vec<Offer>>>,
    pub picking: bool,
    pub s3_input: String,
    pub save_error: bool,
}

impl Transfers {
    pub fn busy(&self, id: &str) -> bool {
        self.active.contains_key(id)
            || self
                .active
                .values()
                .any(|t| t.target.lock().is_ok_and(|v| v.as_deref() == Some(id)))
    }
    pub fn running(&self) -> bool {
        !self.active.is_empty()
    }

    pub fn cancel_all(&self) {
        for transfer in self.active.values() {
            transfer.cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl App {
    pub(crate) fn begin_relocate(
        &mut self,
        pod_id: String,
        plan: Plan,
        offer: Offer,
        copy_disk: bool,
    ) -> Task<Msg> {
        let Some(session) = self.accounts.session.as_ref() else {
            return Task::none();
        };
        let Some(snapshot) = session.snapshot.clone() else {
            return Task::none();
        };
        let client = session.client.clone();
        let account_id = session.account.id.clone();
        let secret = self.live.transfers.s3_secret.clone();
        if self.live.transfers.busy(&pod_id) {
            return Task::none();
        }
        if plan.needs_s3(&offer) && secret.is_none() {
            self.live.notice = Some(crate::live::Notice::MissingS3);
            return Task::none();
        }
        let progress: SharedProgress = Default::default();
        let stage = Arc::new(Mutex::new(Stage::Preparing));
        let cancel = Arc::new(AtomicBool::new(false));
        let target = Arc::new(Mutex::new(None));
        self.live.transfers.active.insert(
            pod_id.clone(),
            Relocate {
                stage: stage.clone(),
                progress: progress.clone(),
                cancel: cancel.clone(),
                target: target.clone(),
            },
        );
        self.live.editor = None;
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
                let result = relocate(&client, &snapshot, &plan, &offer, context).await;
                if let Ok(mut state) = stage.lock() {
                    match &result {
                        Ok((pod, _)) => *state = Stage::Done { pod: pod.clone() },
                        Err((reason, _)) if reason == "Cancelled" => *state = Stage::Cancelled,
                        Err((reason, _)) => {
                            *state = Stage::Failed {
                                reason: reason.clone(),
                            }
                        }
                    }
                }
                Event::RelocateFinished(pod_id, cancel, result)
            },
            Msg::Live,
        )
    }
}

struct Context {
    account_id: String,
    secret: Option<runpod_cockpit::vault::Secret>,
    copy_disk: bool,
    target: Arc<Mutex<Option<String>>>,
    progress: SharedProgress,
    stage: Arc<Mutex<Stage>>,
    cancel: Arc<AtomicBool>,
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
                return Err(("Cancelled".into(), new_volumes));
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
                return Err(("Cancelled".into(), new_volumes));
            }
            mapping.insert(source_id.clone(), new_id.clone());
            if let Ok(mut state) = stage.lock() {
                *state = Stage::Copying(format!("{} → {}", source.name, new_id));
            }
            let (progress_ref, cancel_ref) = (progress.clone(), cancel.clone());
            s3::copy_volume(
                account_id.clone(),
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
        return Err(("Cancelled".to_owned(), new_volumes));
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
                    pod: pod.id.clone(),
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
