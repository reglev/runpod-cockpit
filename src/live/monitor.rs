//! Read-only, per-pod observation. An allocated GPU is not a running container.
use super::{App, Dashboard, Event, Msg};
use crate::domain::{PodId, PodStatus, RunToken};
use iced::Task;
use runpod_cockpit::runpod::{Error, Pod, start::progress::Progress};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(crate) struct Watch {
    started: Option<String>,
    token: Option<RunToken>,
    next: Option<Instant>,
    pub ready: bool,
    pub checked: bool,
    pub progress: Progress,
    pub error: Option<Error>,
    pub lines: Vec<String>,
}

// `Progress` is opaque to formatting.
impl std::fmt::Debug for Watch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watch")
            .field("started", &self.started)
            .field("next", &self.next)
            .field("ready", &self.ready)
            .field("checked", &self.checked)
            .field("error", &self.error)
            .field("lines", &self.lines)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Sample {
    id: PodId,
    token: RunToken,
    previous: String,
    detail: Result<Pod, Error>,
    events: Option<Result<Vec<String>, Error>>,
}

impl Dashboard {
    pub(crate) fn ready(&self, pod: &Pod) -> bool {
        PodStatus::of(pod) == PodStatus::Running
            && self
                .monitors
                .get(pod.id.as_str())
                .filter(|w| w.started == pod.started_at)
                .map_or_else(|| pod.container_running(), |w| w.ready)
    }
}

impl App {
    pub(crate) fn monitor_pods(&mut self, now: Instant) -> Task<Msg> {
        let Some(session) = self.accounts.session.as_ref() else {
            return Task::none();
        };
        if session.is_demo() {
            return Task::none();
        }
        let Some(pods) = session.snapshot.as_ref().and_then(|s| s.pods.as_ref().ok()) else {
            return Task::none();
        };
        let watches = &mut self.live.monitors;
        watches.retain(|id, _| pods.iter().any(|p| p.id == *id));
        let mut slots =
            4usize.saturating_sub(watches.values().filter(|w| w.token.is_some()).count());
        let mut tasks = Vec::new();
        for pod in pods {
            let status = PodStatus::of(pod);
            if !(status.is_active() || status == PodStatus::Error) {
                continue;
            }
            let watch = watches.entry(PodId::from(&pod.id)).or_default();
            if watch.started != pod.started_at {
                *watch = Watch {
                    started: pod.started_at.clone(),
                    ..Default::default()
                };
            }
            if slots == 0 || watch.token.is_some() || watch.next.is_some_and(|at| at > now) {
                continue;
            }
            slots -= 1;
            let initial = !watch.checked;
            let expanded = self
                .live
                .starts
                .logs
                .as_ref()
                .is_some_and(|logs| logs.pod == pod.id);
            let token = RunToken::new();
            watch.token = Some(token.clone());
            let id = PodId::from(&pod.id);
            let previous = pod.status.clone();
            let client = session.client.clone();
            tasks.push(Task::perform(
                async move {
                    let detail = client.pod(id.as_str()).await;
                    let events = if detail
                        .as_ref()
                        .is_ok_and(|p| expanded || !p.container_running())
                    {
                        Some(client.startup_events(id.as_str(), initial).await)
                    } else {
                        None
                    };
                    Sample {
                        id,
                        token,
                        previous,
                        detail,
                        events,
                    }
                },
                |sample| Msg::Live(Event::Observed(Box::new(sample))),
            ));
        }
        Task::batch(tasks)
    }

    pub(super) fn receive_sample(&mut self, sample: Sample) {
        let Some(watch) = self.live.monitors.get_mut(&sample.id) else {
            return;
        };
        if !watch.token.as_ref().is_some_and(|t| *t == sample.token) {
            return;
        }
        watch.token = None;
        watch.next = Some(Instant::now() + Duration::from_secs(3));
        let Some(snapshot) = self
            .accounts
            .session
            .as_mut()
            .and_then(|s| s.snapshot.as_mut())
        else {
            return;
        };
        let Some(current) = Arc::make_mut(snapshot)
            .pods
            .as_mut()
            .ok()
            .and_then(|p| p.iter_mut().find(|p| p.id == sample.id))
        else {
            return;
        };
        if current.status != sample.previous || current.started_at != watch.started {
            return;
        }
        let detail = match sample.detail {
            Ok(pod) => pod,
            Err(error) => {
                watch.error = Some(error);
                watch.ready = false;
                watch.next = Some(Instant::now() + Duration::from_secs(15));
                return;
            }
        };
        if watch.started != detail.started_at && PodStatus::of(&detail) == PodStatus::Running {
            *watch = Watch {
                started: detail.started_at.clone(),
                ..Default::default()
            };
        }
        watch.ready = detail.container_running();
        watch.checked = true;
        watch.error = None;
        if let Some(events) = sample.events {
            match events {
                Ok(lines) => {
                    watch.progress.observe(&lines, detail.started_at.as_deref());
                    for line in lines {
                        if !watch.lines.contains(&line) {
                            watch.lines.push(line);
                        }
                    }
                    watch.lines.drain(..watch.lines.len().saturating_sub(40));
                }
                Err(error) => watch.error = Some(error),
            }
        }
        let expanded = self
            .live
            .starts
            .logs
            .as_ref()
            .is_some_and(|logs| logs.pod == sample.id);
        let delay = if watch.ready && !expanded {
            20
        } else if watch.error.is_some() || PodStatus::of(&detail) == PodStatus::Error {
            12
        } else {
            3
        };
        watch.next = Some(Instant::now() + Duration::from_secs(delay));
        if !self.live.busy && !self.accounts.busy && self.live.editor.is_none() {
            *current = detail;
        }
    }
}
