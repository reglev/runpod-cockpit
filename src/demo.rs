//! Offline sample fixtures and in-memory actions for the live dashboard.
//! Nothing in this module performs network, vault, dialog or project file I/O.
use crate::{
    App, Msg, accounts,
    domain::{AccountId, PodId, RunToken, VolumeId},
    live::{
        self, AccessEvent, Draft, EditorEvent, Event, Notice, PodMigrationEvent, S3Event, Tab,
        VolumeMigrationEvent,
        profiles::{
            self as profile_browser, Message as ProfileMessage,
            actions::{
                Action as ProfileAction, Failure as ProfileFailure, PodState, ProfileStatus,
                TotalState, TunnelState, VolumeState,
            },
            plugins::Plugin,
        },
        relocate::{PodMigration, PodStage, Relocated, VolumeDialogStage, VolumeMigration},
        starts,
    },
};
use iced::Task;
use runpod_cockpit::runpod::migration::Plan;
use runpod_cockpit::{
    runpod::{
        Error, Gpu, Mounts, NetworkMount, Pod, Runtime, Snapshot, Volume,
        catalog::{Center, Cloud, Location, Offer, Stock},
        images::Template,
        operations::{Action, Change},
    },
    vault::{Account, Secret},
};
use runpod_plugin_api::{Catalog, Kind, Profile};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) const ACCOUNT_ID: &str = "demo";
pub(crate) const ACCOUNT_NAME: &str = "Demo Studio";

pub(crate) fn session() -> accounts::Session {
    let client = runpod_cockpit::runpod::Runpod::new(Secret::new("demo-session-only".into()))
        .expect("demo client is never used for requests");
    accounts::Session {
        account: Account {
            id: ACCOUNT_ID.into(),
            name: ACCOUNT_NAME.into(),
        },
        source: accounts::Source::Demo,
        client,
        snapshot: Some(snapshot()),
    }
}

pub(crate) fn snapshot() -> Arc<Snapshot> {
    let pods = serde_json::from_value(serde_json::json!([
        {
            "id":"studio01","name":"ComfyUI · Studio","status":"RUNNING",
            "gpu":{"id":"RTX 4090","count":1},"cost":0.59,"dataCenterId":"EU-RO-1",
            "cloud":"SECURE","runtime":{"uptime":810},"ports":["8188/http"],
            "actions":["restart","stop","terminate"],
            "mounts":{"network":[{"volumeId":"vol01","path":"/workspace"}]},
            "ssh":{"proxy":{"host":"ssh.runpod.io","username":"studio01-demo","port":22}}
        },
        {
            "id":"inference02","name":"Ollama · Inference","status":"RUNNING",
            "gpu":{"id":"RTX 3090","count":1},"cost":0.32,"dataCenterId":"EU-CZ-1",
            "cloud":"SECURE","runtime":{"uptime":1700},"ports":["11434/http"],
            "actions":["restart","stop","terminate"],
            "mounts":{"network":[{"volumeId":"vol02","path":"/workspace"}]},
            "ssh":{"proxy":{"host":"ssh.runpod.io","username":"inference02-demo","port":22}}
        },
        {
            "id":"training03","name":"LoRA · Training","status":"EXITED",
            "gpu":{"id":"A100 80 GB","count":1},"cost":1.39,"dataCenterId":"US-KS-2",
            "cloud":"SECURE","actions":["start","terminate"],
            "mounts":{"network":[{"volumeId":"vol03","path":"/workspace"}]}
        }
    ]))
    .expect("valid demo pods");
    let volumes = serde_json::from_value(serde_json::json!([
        {"id":"vol01","name":"Studio · Workflows","size":80,"type":"STANDARD",
            "dataCenter":"EU-RO-1"},
        {"id":"vol02","name":"LLM · Models","size":150,"type":"STANDARD","dataCenter":"EU-CZ-1"},
        {"id":"vol03","name":"Training · Datasets","size":250,"type":"STANDARD",
            "dataCenter":"US-KS-2"}
    ]))
    .expect("valid demo volumes");
    Arc::new(Snapshot {
        pods: Ok(pods),
        volumes: Ok(volumes),
        balance: Ok(42.75),
    })
}

pub(crate) fn dashboard() -> live::Dashboard {
    let mut dashboard = live::Dashboard::blank();
    dashboard.profiles = live::profiles::Browser::demo();
    dashboard.finder.offers = offers(Cloud::Secure, 1);
    dashboard.finder.updated = Some(Instant::now());
    dashboard.centers = centers();
    dashboard.transfers.s3_secret = Some(Secret::new("demo-s3-session-only".into()));
    dashboard
}

pub(crate) fn catalog(kind: Kind) -> Arc<Catalog> {
    match kind {
        Kind::Llm => Arc::new(Catalog {
            protocol: 1,
            plugin: Kind::Llm.id().into(),
            active: Some("inference".into()),
            profiles: vec![
                Profile {
                    id: "inference".into(),
                    engine: "Ollama".into(),
                    pod_name: Some("Ollama · Inference".into()),
                    volume_name: Some("LLM · Models".into()),
                    gpu: Some("RTX 3090 24 GB".into()),
                    location: Some("EU-CZ-1".into()),
                },
                Profile {
                    id: "training".into(),
                    engine: "vLLM".into(),
                    pod_name: Some("LoRA · Training".into()),
                    volume_name: Some("Training · Datasets".into()),
                    gpu: Some("A100 80 GB".into()),
                    location: Some("US-KS-2".into()),
                },
                Profile {
                    id: "notizen".into(),
                    engine: "llama.cpp".into(),
                    pod_name: None,
                    volume_name: None,
                    gpu: None,
                    location: None,
                },
            ],
        }),
        Kind::Comfyui => Arc::new(Catalog {
            protocol: 1,
            plugin: Kind::Comfyui.id().into(),
            active: Some("studio".into()),
            profiles: vec![
                Profile {
                    id: "studio".into(),
                    engine: "ComfyUI".into(),
                    pod_name: Some("ComfyUI · Studio".into()),
                    volume_name: Some("Studio · Workflows".into()),
                    gpu: Some("RTX 4090 24 GB".into()),
                    location: Some("EU-RO-1".into()),
                },
                Profile {
                    id: "flux".into(),
                    engine: "ComfyUI".into(),
                    pod_name: None,
                    volume_name: None,
                    gpu: Some("RTX 5090 32 GB".into()),
                    location: Some("EU-RO-1".into()),
                },
            ],
        }),
    }
}

pub(crate) fn plugins() -> Vec<Plugin> {
    vec![
        Plugin::demo(
            "runpod.llm",
            "LLM Studio",
            "/demo/plugins/llm",
            "/demo/llm-studio",
            Kind::Llm,
        ),
        Plugin::demo(
            "runpod.comfyui",
            "ComfyUI Studio",
            "/demo/plugins/comfyui",
            "/demo/comfyui-studio",
            Kind::Comfyui,
        ),
    ]
}

pub(crate) fn offers(cloud: Cloud, count: u32) -> Arc<Vec<Offer>> {
    let factor = match cloud {
        Cloud::Secure => 1.0,
        Cloud::Community => 0.7,
    };
    let list = [
        ("GeForce RTX 3090", 24, "EU-CZ-1", 0.32, Stock::High),
        ("GeForce RTX 4090", 24, "EU-RO-1", 0.59, Stock::High),
        ("RTX A6000", 48, "US-KS-2", 0.79, Stock::High),
        ("GeForce RTX 5090", 32, "EU-RO-1", 0.89, Stock::Medium),
        ("A100 PCIe", 80, "US-KS-2", 1.39, Stock::Medium),
        ("H100 SXM", 80, "EU-CZ-1", 2.69, Stock::Low),
    ];
    Arc::new(
        list.into_iter()
            .map(|(name, memory, site, hourly, availability)| Offer {
                id: name.into(),
                name: name.into(),
                memory,
                count,
                cloud,
                hourly: hourly * factor * f64::from(count),
                location: Location {
                    id: site.into(),
                    name: site.into(),
                    availability,
                },
            })
            .collect(),
    )
}

pub(crate) fn centers() -> Arc<Vec<Center>> {
    Arc::new(
        serde_json::from_value(serde_json::json!([
            {
                "id":"EU-RO-1","name":"EU-RO-1",
                "networkVolumeTypes":["STANDARD","HIGH_PERFORMANCE"],
                "networkVolumePrice":{"standardPerGbMonth":0.07,"highPerformancePerGbMonth":0.14}
            },
            {
                "id":"EU-CZ-1","name":"EU-CZ-1",
                "networkVolumeTypes":["STANDARD","HIGH_PERFORMANCE"],
                "networkVolumePrice":{"standardPerGbMonth":0.08,"highPerformancePerGbMonth":0.16}
            },
            {
                "id":"US-KS-2","name":"US-KS-2",
                "networkVolumeTypes":["STANDARD","HIGH_PERFORMANCE"],
                "networkVolumePrice":{"standardPerGbMonth":0.05,"highPerformancePerGbMonth":0.10}
            }
        ]))
        .expect("valid demo centers"),
    )
}

pub(crate) fn templates(community: bool) -> Arc<Vec<Template>> {
    let source = if community {
        serde_json::json!([
            {
                "id":"community-comfyui","name":"ComfyUI Community",
                    "image":"community/comfyui:latest",
                "disk":50,"official":false,"verified":false,"category":"NVIDIA","serverless":false,
                "gpuCompatibility":{"incompatibleGpuTypeIds":[]},"stats":{"deployersLast30Days":120}
            },
            {
                "id":"community-ollama","name":"Ollama Community","image":"community/ollama:latest",
                "disk":40,"official":false,"verified":false,"category":"NVIDIA","serverless":false,
                "gpuCompatibility":{"incompatibleGpuTypeIds":[]},"stats":{"deployersLast30Days":80}
            }
        ])
    } else {
        serde_json::json!([
            {
                "id":"runpod-comfyui","name":"ComfyUI","image":"runpod/comfyui:latest",
                "disk":40,"official":true,"verified":false,"category":"NVIDIA","serverless":false,
                "gpuCompatibility":{"incompatibleGpuTypeIds":[]},"stats":{"deployersLast30Days":900}
            },
            {
                "id":"runpod-ollama","name":"Ollama CUDA","image":"ollama/ollama:latest",
                "disk":40,"official":false,"verified":true,"category":"NVIDIA","serverless":false,
                "gpuCompatibility":{"incompatibleGpuTypeIds":[]},"stats":{"deployersLast30Days":500}
            },
            {
                "id":"runpod-pytorch","name":"PyTorch","image":"runpod/pytorch:latest",
                "disk":30,"official":true,"verified":false,"category":"NVIDIA","serverless":false,
                "gpuCompatibility":{"incompatibleGpuTypeIds":[]},"stats":{"deployersLast30Days":300}
            }
        ])
    };
    Arc::new(serde_json::from_value(source).expect("valid demo templates"))
}

pub(crate) fn profile_status(profile: &Profile, kind: Kind, snapshot: &Snapshot) -> ProfileStatus {
    let pod = profile.pod_name.as_deref().and_then(|name| {
        snapshot
            .pods
            .as_ref()
            .ok()?
            .iter()
            .find(|pod| pod.name == name)
    });
    let running = pod.is_some_and(|pod| {
        matches!(
            pod.status.as_str(),
            "RUNNING" | "STARTING" | "PROVISIONING" | "RESTARTING"
        )
    });
    if running {
        ProfileStatus {
            volume: VolumeState::Ready,
            pod: PodState::Ready,
            tunnel: if kind == Kind::Llm {
                TunnelState::Ready
            } else {
                TunnelState::NotRequired
            },
            total: TotalState::Ready,
        }
    } else {
        ProfileStatus {
            volume: VolumeState::Ready,
            pod: PodState::Stopped,
            tunnel: TunnelState::NotRequired,
            total: TotalState::NotReady,
        }
    }
}

/// Apply a confirmed change to the in-memory snapshot and return an ID for the
/// success notice when the real API would return one.
pub(crate) fn apply_change(snapshot: &mut Snapshot, change: Change) -> String {
    match change {
        Change::Pod { id, action } => {
            if let Ok(pods) = &mut snapshot.pods {
                match action {
                    Action::Terminate => pods.retain(|pod| pod.id != id),
                    Action::Start | Action::Stop | Action::Restart => {
                        if let Some(pod) = pods.iter_mut().find(|pod| pod.id == id) {
                            if action == Action::Stop {
                                pod.status = "EXITED".into();
                                pod.runtime = None;
                                pod.actions = vec!["start".into(), "terminate".into()];
                            } else {
                                pod.status = "RUNNING".into();
                                pod.runtime = Some(Runtime { uptime: Some(1) });
                                pod.actions =
                                    vec!["restart".into(), "stop".into(), "terminate".into()];
                            }
                        }
                    }
                }
            }
            id
        }
        Change::RenamePod { id, name } => {
            if let Ok(pods) = &mut snapshot.pods
                && let Some(pod) = pods.iter_mut().find(|pod| pod.id == id)
            {
                pod.name = name;
            }
            id
        }
        Change::Deploy {
            offer,
            name,
            image: _,
            template: _,
            disk: _,
            volume,
            ssh,
        } => {
            let id = {
                let pods = snapshot
                    .pods
                    .as_ref()
                    .ok()
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                next_id("pod", pods.iter().map(|pod| pod.id.as_str()))
            };
            let pod = Pod {
                runtime: Some(Runtime { uptime: Some(1) }),
                cuda_version: None,
                ports: if ssh {
                    vec!["22/tcp".into()]
                } else {
                    Vec::new()
                },
                cloud: Some(offer.cloud.code().into()),
                started_at: Some("demo-started".into()),
                ssh: None,
                actions: vec!["restart".into(), "stop".into(), "terminate".into()],
                locked: false,
                mounts: volume.map(|volume_id| Mounts {
                    network: vec![NetworkMount {
                        volume_id,
                        path: "/workspace".into(),
                    }],
                    ..Mounts::default()
                }),
                name,
                id: id.clone(),
                status: "RUNNING".into(),
                gpu: Some(Gpu {
                    id: offer.id,
                    count: offer.count,
                }),
                cost: offer.hourly,
                location: (!offer.location.id.is_empty()).then_some(offer.location.id),
            };
            if let Ok(pods) = &mut snapshot.pods {
                pods.insert(0, pod);
            }
            id
        }
        Change::CreateVolume {
            name,
            location,
            tier,
            size,
        } => {
            let id = {
                let volumes = snapshot
                    .volumes
                    .as_ref()
                    .ok()
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                next_id("vol", volumes.iter().map(|volume| volume.id.as_str()))
            };
            if let Ok(volumes) = &mut snapshot.volumes {
                volumes.insert(
                    0,
                    Volume {
                        tier,
                        name,
                        id: id.clone(),
                        size,
                        location,
                    },
                );
            }
            id
        }
        Change::UpdateVolume { id, name, size } => {
            if let Ok(volumes) = &mut snapshot.volumes
                && let Some(volume) = volumes.iter_mut().find(|volume| volume.id == id)
            {
                volume.name = name;
                volume.size = size;
            }
            id
        }
        Change::DeleteVolume { id } => {
            if let Ok(volumes) = &mut snapshot.volumes {
                volumes.retain(|volume| volume.id != id);
            }
            id
        }
    }
}

fn next_id<'a>(prefix: &str, existing: impl Iterator<Item = &'a str>) -> String {
    let mut used = existing
        .filter_map(|id| id.strip_prefix(prefix))
        .filter_map(|suffix| suffix.parse::<u32>().ok())
        .collect::<Vec<_>>();
    used.sort_unstable();
    let mut next = 1;
    for number in used {
        if number == next {
            next += 1;
        } else if number > next {
            break;
        }
    }
    format!("{prefix}{next:02}")
}

/// Mark the pod referenced by a demo profile as running or stopped.
pub(crate) fn apply_profile_action(
    snapshot: &mut Snapshot,
    profile: &Profile,
    action: ProfileAction,
) -> Option<String> {
    let pod_name = profile.pod_name.clone()?;
    let pods = snapshot.pods.as_mut().ok()?;
    match action {
        ProfileAction::Stop => {
            if let Some(pod) = pods.iter_mut().find(|pod| pod.name == pod_name) {
                pod.status = "EXITED".into();
                pod.runtime = None;
                return Some(pod.id.clone());
            }
        }
        ProfileAction::Start
        | ProfileAction::Switch
        | ProfileAction::Repair
        | ProfileAction::Tunnel => {
            if let Some(pod) = pods.iter_mut().find(|pod| pod.name == pod_name) {
                pod.status = "RUNNING".into();
                pod.runtime = Some(Runtime { uptime: Some(1) });
                if !pod.actions.iter().any(|a| a == "stop") {
                    pod.actions = vec!["restart".into(), "stop".into(), "terminate".into()];
                }
                return Some(pod.id.clone());
            }
            let volumes = snapshot
                .volumes
                .as_ref()
                .ok()
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let volume = profile
                .volume_name
                .as_ref()
                .and_then(|name| volumes.iter().find(|volume| &volume.name == name));
            let id = format!("demo-{}", pod_name.to_lowercase().replace(' ', "-"));
            let gpu = profile.gpu.as_ref().map(|gpu| Gpu {
                id: gpu.split_whitespace().next().unwrap_or(gpu).into(),
                count: 1,
            });
            let location = profile
                .location
                .clone()
                .or_else(|| volume.map(|volume| volume.location.clone()));
            pods.insert(
                0,
                Pod {
                    runtime: Some(Runtime { uptime: Some(1) }),
                    cuda_version: None,
                    ports: Vec::new(),
                    cloud: Some("SECURE".into()),
                    started_at: Some("demo-started".into()),
                    ssh: None,
                    actions: vec!["restart".into(), "stop".into(), "terminate".into()],
                    locked: false,
                    mounts: volume.map(|volume| Mounts {
                        network: vec![NetworkMount {
                            volume_id: volume.id.clone(),
                            path: "/workspace".into(),
                        }],
                        ..Mounts::default()
                    }),
                    name: pod_name,
                    id: id.clone(),
                    status: "RUNNING".into(),
                    gpu,
                    cost: 0.59,
                    location,
                },
            );
            return Some(id);
        }
        ProfileAction::Status => {}
    }
    None
}

fn relocate_demo_pod(
    snapshot: &mut Snapshot,
    pod_id: &str,
    plan: &Plan,
    offer: &Offer,
) -> Option<Vec<String>> {
    let mut copied = Vec::new();
    let mut mapping = std::collections::BTreeMap::new();
    if !plan.mounts.is_empty()
        && !offer.location.id.is_empty()
        && !plan.location.is_empty()
        && offer.location.id != plan.location
    {
        let old_volumes = snapshot.volumes.as_ref().ok().cloned().unwrap_or_default();
        let mut ids = old_volumes
            .iter()
            .map(|volume| volume.id.clone())
            .collect::<Vec<_>>();
        for mount in &plan.mounts {
            if mapping.contains_key(&mount.volume_id) {
                continue;
            }
            let Some(source) = old_volumes
                .iter()
                .find(|volume| volume.id == mount.volume_id)
            else {
                continue;
            };
            let new_id = next_id("vol", ids.iter().map(String::as_str));
            ids.push(new_id.clone());
            copied.push(Volume {
                tier: source.tier.clone(),
                name: format!("{}-migrated", source.name),
                id: new_id.clone(),
                size: source.size,
                location: offer.location.id.clone(),
            });
            mapping.insert(source.id.clone(), new_id);
        }
    }
    let pods = snapshot.pods.as_mut().ok()?;
    let pod = pods.iter_mut().find(|pod| pod.id == pod_id)?;
    if let Some(mounts) = pod.mounts.as_mut() {
        for mount in &mut mounts.network {
            if let Some(id) = mapping.get(&mount.volume_id) {
                mount.volume_id = id.clone();
            }
        }
    }
    pod.status = "RUNNING".into();
    pod.runtime = Some(Runtime { uptime: Some(1) });
    if !pod.actions.iter().any(|action| action == "stop") {
        pod.actions = vec!["restart".into(), "stop".into(), "terminate".into()];
    }
    pod.cloud = Some(offer.cloud.code().into());
    pod.gpu = Some(Gpu {
        id: offer.id.clone(),
        count: offer.count,
    });
    pod.cost = offer.hourly;
    pod.location = (!offer.location.id.is_empty()).then_some(offer.location.id.clone());
    let volumes = copied
        .iter()
        .map(|volume| volume.id.clone())
        .collect::<Vec<_>>();
    if let Ok(volumes) = snapshot.volumes.as_mut() {
        volumes.extend(copied);
    }
    Some(volumes)
}

fn relocated(pod: impl Into<PodId>, volumes: Vec<String>) -> Notice {
    Notice::Relocated(Relocated {
        pod: pod.into(),
        volumes: volumes.into_iter().map(VolumeId::from).collect(),
    })
}

pub(crate) fn status_duration() -> Duration {
    Duration::from_millis(536)
}

impl App {
    pub(crate) fn demo_profile_execute(
        &mut self,
        token: RunToken,
        request: &runpod_workflows::Request,
    ) -> Task<Msg> {
        let Some(snapshot) = self
            .accounts
            .session
            .as_ref()
            .and_then(|session| session.snapshot.clone())
        else {
            return Task::none();
        };
        let Some((action, kind, cancelled)) = self
            .live
            .profiles
            .running
            .as_ref()
            .filter(|running| running.token == token && running.action != ProfileAction::Status)
            .map(|running| {
                (
                    running.action,
                    running.kind,
                    running.cancel.load(std::sync::atomic::Ordering::Relaxed),
                )
            })
        else {
            return Task::none();
        };
        let profile = self
            .live
            .profiles
            .current()
            .data
            .as_ref()
            .and_then(|catalog| {
                catalog
                    .profiles
                    .iter()
                    .find(|profile| profile.id == request.profile)
            })
            .cloned();
        let mut data = (*snapshot).clone();
        let result = if cancelled {
            Err(ProfileFailure::Cancelled)
        } else if let Some(profile) = &profile {
            apply_profile_action(&mut data, profile, action);
            if let Some(session) = self.accounts.session.as_mut() {
                session.snapshot = Some(Arc::new(data.clone()));
            }
            Ok(())
        } else {
            Err(ProfileFailure::Status)
        };
        let task = self
            .live
            .profiles
            .update(ProfileMessage::Finished(token, result), Some(&data))
            .map(profile_browser::msg);
        if result.is_ok() {
            let browser = &mut self.live.profiles;
            browser.log.status = None;
            browser.log.lines.clear();
            browser.log.lines.push_back(format!(
                "[demo] simulated profile action {action:?} without local scripts or cloud calls"
            ));
            if let Some(selected) = browser.current().selected().cloned() {
                let status = profile_status(&selected, kind, &data);
                browser.health.report = Some(status);
                browser.health.checked = Some(Instant::now());
                browser.log.action = Some(action);
                browser.log.profile = Some(selected.id);
                browser.log.lines.push_back(format!(
                    "[demo] service {:?}, pod {:?}",
                    status.total, status.pod
                ));
            }
        }
        task
    }

    pub(crate) fn demo_start(&mut self, message: starts::Message) -> Task<Msg> {
        match message {
            starts::Message::Retry(value) => self.live.starts.retry.enabled = value,
            starts::Message::Delay(seconds) => {
                self.live.starts.retry.set_seconds(seconds);
            }
            starts::Message::Cancel(id) => {
                self.live.starts.jobs.remove(&id);
            }
            starts::Message::Begin(id, _) => {
                let Some(snapshot) = self
                    .accounts
                    .session
                    .as_ref()
                    .and_then(|session| session.snapshot.clone())
                else {
                    return Task::none();
                };
                let allowed = snapshot
                    .pods
                    .as_ref()
                    .ok()
                    .and_then(|pods| pods.iter().find(|pod| pod.id == id))
                    .is_some_and(|pod| pod.permits(Action::Start));
                if !allowed {
                    return Task::none();
                }
                let mut data = (*snapshot).clone();
                apply_change(
                    &mut data,
                    Change::Pod {
                        id: id.to_string(),
                        action: Action::Start,
                    },
                );
                if let Some(session) = self.accounts.session.as_mut() {
                    session.snapshot = Some(Arc::new(data));
                }
                self.live.starts.jobs.remove(&id);
                self.live.notice = Some(Notice::Success(Some(id.into())));
            }
            starts::Message::Logs(id) => {
                self.live.starts.logs = Some(starts::PodLogs {
                    pod: id,
                    lines: Ok(vec![
                        "[demo] synthetic system event 1: container started".into(),
                        "[demo] synthetic system event 2: service is ready".into(),
                    ]),
                });
            }
            starts::Message::Due(_)
            | starts::Message::Result(..)
            | starts::Message::Migrated(..)
            | starts::Message::PriceLimit(..)
            | starts::Message::Logged(..) => {}
        }
        Task::none()
    }

    /// Handle dashboard operations that would otherwise contact Runpod, the OS
    /// vault, local profile projects or external programs.
    pub(crate) fn demo_live_event(&mut self, event: &Event) -> Option<Task<Msg>> {
        if !self.is_demo() {
            return None;
        }
        let snapshot = self.accounts.session.as_ref()?.snapshot.clone()?;
        match event {
            Event::Editor(EditorEvent::Confirm) => {
                let Some(change) = self.live.editor.as_ref().and_then(live::Form::confirmed) else {
                    return Some(Task::none());
                };
                if !change.valid_for(&snapshot) {
                    if let Some(form) = self.live.editor.as_mut()
                        && matches!(change, Change::Deploy { .. })
                    {
                        form.deploy_error =
                            Some(runpod_cockpit::runpod::start::Failure::Api(Error::Conflict));
                    }
                    return Some(Task::none());
                }
                let migration = self.live.editor.as_ref().and_then(|form| match &change {
                    Change::Pod {
                        id,
                        action: Action::Start,
                    } if form.auto_migrate || form.replacement.is_some() => Some((
                        id.clone(),
                        form.auto_migrate,
                        form.replacement.clone(),
                        form.migration.clone(),
                    )),
                    _ => None,
                });
                if let Some((pod_id, auto, replacement, plan)) = migration {
                    let Some(plan) = plan else {
                        self.live.notice = Some(Notice::Failure(Error::Conflict));
                        return Some(Task::none());
                    };
                    let candidates = offers(plan.cloud, plan.gpu.count);
                    let chosen = if let Some(offer) = replacement {
                        live::relocate::offer_block(&plan, &offer)
                            .is_none()
                            .then_some(offer)
                    } else if auto {
                        let compatible =
                            |offer: &&Offer| live::relocate::offer_block(&plan, offer).is_none();
                        candidates
                            .iter()
                            .filter(compatible)
                            .find(|offer| {
                                !plan.location.is_empty() && offer.location.id == plan.location
                            })
                            .or_else(|| candidates.iter().find(compatible))
                            .cloned()
                    } else {
                        None
                    };
                    let Some(offer) = chosen else {
                        self.live.notice = Some(Notice::Failure(Error::Conflict));
                        return Some(Task::none());
                    };
                    if plan.needs_s3(&offer) && self.live.transfers.s3_secret.is_none() {
                        self.live.notice = Some(Notice::MissingS3);
                        return Some(Task::none());
                    }
                    let mut data = (*snapshot).clone();
                    let Some(volumes) = relocate_demo_pod(&mut data, &pod_id, &plan, &offer) else {
                        self.live.notice = Some(Notice::Failure(Error::Conflict));
                        return Some(Task::none());
                    };
                    if let Some(session) = self.accounts.session.as_mut() {
                        session.snapshot = Some(Arc::new(data));
                    }
                    self.live.editor = None;
                    self.live.busy = false;
                    self.live.notice = Some(relocated(pod_id, volumes));
                    return Some(Task::none());
                }
                let deploy = matches!(change, Change::Deploy { .. });
                let mut data = (*snapshot).clone();
                let id = apply_change(&mut data, change);
                if let Some(session) = self.accounts.session.as_mut() {
                    session.snapshot = Some(Arc::new(data));
                }
                self.live.editor = None;
                self.live.busy = false;
                if deploy {
                    self.live.tab = Tab::Pods;
                }
                self.live.notice = Some(Notice::Success(Some(id)));
                Some(Task::none())
            }
            Event::Editor(EditorEvent::Alternatives) => {
                let Some(pod_id) = self
                    .live
                    .editor
                    .as_ref()
                    .and_then(|form| match &form.draft {
                        Draft::Pod(id, Action::Start) => Some(id.clone()),
                        _ => None,
                    })
                else {
                    return Some(Task::none());
                };
                let Some(plan) = snapshot
                    .pods
                    .as_ref()
                    .ok()
                    .and_then(|pods| pods.iter().find(|pod| pod.id == pod_id))
                    .and_then(|pod| Plan::available(pod, &snapshot))
                else {
                    self.live.notice = Some(Notice::Failure(Error::Conflict));
                    return Some(Task::none());
                };
                self.live.transfers.picking = true;
                self.live.transfers.alternatives = Some(offers(plan.cloud, plan.gpu.count));
                self.live.transfers.save_error = false;
                self.live.busy = false;
                Some(Task::none())
            }
            Event::S3(S3Event::Save) => {
                let key = self.live.transfers.s3_input.clone();
                if !key.is_empty() {
                    self.live.transfers.s3_input.clear();
                    self.live.transfers.save_error = false;
                    self.live.transfers.s3_secret = Some(Secret::new(key));
                }
                Some(Task::none())
            }
            Event::Access(AccessEvent::OpenEndpoint(..)) | Event::Access(AccessEvent::Shell(_)) => {
                Some(Task::none())
            }
            Event::Access(AccessEvent::Copy(_)) => {
                self.live.notice = Some(Notice::Copied);
                Some(Task::none())
            }
            Event::PodMigration(PodMigrationEvent::Open(id)) => {
                if self.live.transfers.busy(id.as_str()) {
                    return Some(Task::none());
                }
                self.live.editor = None;
                self.live.transfers.volume_migration = None;
                self.live.transfers.picking = false;
                self.live.transfers.pod_migration = Some(PodMigration::loading(id.clone()));
                self.live.busy = true;
                self.live.notice = None;
                let account = AccountId::from(&self.accounts.session.as_ref()?.account.id);
                let fresh = snapshot.clone();
                let plan = fresh
                    .pods
                    .as_ref()
                    .ok()
                    .and_then(|pods| pods.iter().find(|pod| pod.id == *id))
                    .and_then(|pod| Plan::available(pod, &fresh));
                let available = match &plan {
                    Some(plan) => Ok(offers(plan.cloud, plan.gpu.count)),
                    None => Ok(Arc::new(Vec::new())),
                };
                Some(
                    self.update_live(Event::PodMigration(PodMigrationEvent::Loaded {
                        account,
                        base: snapshot,
                        pod: id.clone(),
                        fresh,
                        plan: plan.map(Box::new),
                        offers: available,
                    })),
                )
            }
            Event::PodMigration(PodMigrationEvent::Confirm) => {
                let Some(dialog) = self.live.transfers.pod_migration.as_ref() else {
                    return Some(Task::none());
                };
                if dialog.stage != PodStage::Confirm {
                    return Some(Task::none());
                }
                let (Some(plan), Some(offer), Some(fresh)) = (
                    dialog.plan.clone(),
                    dialog.selected.clone(),
                    dialog.fresh.clone(),
                ) else {
                    return Some(Task::none());
                };
                if live::relocate::offer_block(&plan, &offer).is_some() {
                    self.live.transfers.pod_migration = None;
                    self.live.notice = Some(Notice::Failure(Error::Conflict));
                    return Some(Task::none());
                }
                if plan.needs_s3(&offer) && self.live.transfers.s3_secret.is_none() {
                    self.live.notice = Some(Notice::MissingS3);
                    return Some(Task::none());
                }
                let pod_id = dialog.pod_id.clone();
                let volumes = plan
                    .mounts
                    .iter()
                    .map(|mount| mount.volume_id.clone())
                    .collect::<Vec<_>>();
                let mut data = (*fresh).clone();
                if let Some(volumes) = relocate_demo_pod(&mut data, pod_id.as_str(), &plan, &offer)
                {
                    let _ = volumes;
                } else {
                    self.live.transfers.pod_migration = None;
                    self.live.notice = Some(Notice::Failure(Error::Conflict));
                    return Some(Task::none());
                }
                if let Some(session) = self.accounts.session.as_mut() {
                    session.snapshot = Some(Arc::new(data));
                }
                self.live.transfers.pod_migration = None;
                self.live.busy = false;
                self.live.notice = Some(relocated(pod_id, volumes));
                Some(Task::none())
            }
            Event::VolumeMigration(VolumeMigrationEvent::Open(id)) => {
                if self.live.transfers.volume_busy(id.as_str()) {
                    return Some(Task::none());
                }
                self.live.editor = None;
                self.live.transfers.pod_migration = None;
                self.live.transfers.picking = false;
                self.live.transfers.volume_migration = Some(VolumeMigration::loading(id.clone()));
                self.live.busy = true;
                self.live.notice = None;
                let account = AccountId::from(&self.accounts.session.as_ref()?.account.id);
                let fresh = snapshot.clone();
                Some(
                    self.update_live(Event::VolumeMigration(VolumeMigrationEvent::Loaded {
                        account,
                        base: snapshot,
                        volume: id.clone(),
                        fresh,
                        centers: Ok(centers()),
                    })),
                )
            }
            Event::VolumeMigration(VolumeMigrationEvent::Confirm) => {
                let Some(dialog) = self.live.transfers.volume_migration.as_ref() else {
                    return Some(Task::none());
                };
                if dialog.stage != VolumeDialogStage::Ready {
                    return Some(Task::none());
                }
                let Some(target) = dialog.selected.clone() else {
                    return Some(Task::none());
                };
                let volume_id = dialog.volume_id.clone();
                if self.live.transfers.s3_secret.is_none() {
                    self.live.notice = Some(Notice::MissingS3);
                    return Some(Task::none());
                }
                let Some(fresh) = dialog.fresh.clone() else {
                    return Some(Task::none());
                };
                let mut data = (*fresh).clone();
                if let Ok(volumes) = &mut data.volumes
                    && let Some(volume) = volumes.iter_mut().find(|volume| volume.id == volume_id)
                {
                    volume.location.clone_from(&target);
                }
                if let Some(session) = self.accounts.session.as_mut() {
                    session.snapshot = Some(Arc::new(data));
                }
                self.live.transfers.volume_migration = None;
                self.live.busy = false;
                // The demo moves the volume in place and names its new data
                // center where a real migration names the new volume.
                self.live.notice = Some(Notice::VolumeMigrated {
                    source: volume_id,
                    target: VolumeId::from(target),
                });
                Some(Task::none())
            }
            _ => None,
        }
    }
}
