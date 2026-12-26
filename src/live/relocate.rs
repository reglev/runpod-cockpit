//! Explicit, user-confirmed migration to a selected GPU/site. Same-site keeps
//! the existing volume. Cross-site creates a new volume, copies and verifies
//! data via S3 before creating a replacement pod. Source resources are retained.
use crate::{App, Msg, live::Event};
use iced::Task;
use runpod_cockpit::{
    runpod::{
        Error, Snapshot,
        catalog::Offer,
        migration::{Outcome, Plan},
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
}

#[derive(Clone)]
pub enum Stage {
    Preparing,
    CreatingVolumes,
    Copying(String),
    CreatingPod,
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
        cross_site: bool,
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
        if cross_site && secret.is_none() {
            self.live.notice = Some(crate::live::Notice::MissingS3);
            return Task::none();
        }
        let progress: SharedProgress = Default::default();
        let stage = Arc::new(Mutex::new(Stage::Preparing));
        let cancel = Arc::new(AtomicBool::new(false));
        self.live.transfers.active.insert(
            pod_id.clone(),
            Relocate {
                stage: stage.clone(),
                progress: progress.clone(),
                cancel: cancel.clone(),
            },
        );
        self.live.editor = None;
        let context = Context {
            account_id,
            secret,
            cross_site,
            progress,
            stage: stage.clone(),
            cancel,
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
                Event::RelocateFinished(pod_id, result)
            },
            Msg::Live,
        )
    }
}

struct Context {
    account_id: String,
    secret: Option<runpod_cockpit::vault::Secret>,
    cross_site: bool,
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
        cross_site,
        progress,
        stage,
        cancel,
    } = context;
    let mut new_volumes = Vec::new();
    let mut mounts = plan.mounts.clone();
    if cross_site {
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
        .migrate_to(plan, offer, &mounts)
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
