//! Separate observation (GET) from retries (POST). Only an explicit capacity
//! refusal can schedule another paid start, never a stale EXITED snapshot.
use crate::{
    App, Msg,
    domain::{PodId, PodStatus},
};
use iced::Task;
use runpod_cockpit::runpod::{
    Error, Pod,
    migration::{Outcome, Plan},
    operations::Action,
    start::Failure,
};
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};

pub(crate) const DEFAULT_SECONDS: u64 = 30;

#[derive(Clone, Debug)]
pub(crate) enum Message {
    Retry(bool),
    Delay(u64),
    Begin(PodId, bool),
    Due(PodId),
    Cancel(PodId),
    Result(PodId, Result<Arc<Pod>, Failure>),
    Migrated(PodId, Arc<Pod>),
    PriceLimit(PodId, f64),
    Logs(PodId),
    Logged(PodId, Result<Vec<String>, Error>),
}

pub(crate) fn msg(message: Message) -> Msg {
    Msg::PodStart(message)
}

#[derive(Debug)]
pub(crate) struct Jobs {
    pub retry: bool,
    pub seconds: u64,
    pub jobs: BTreeMap<PodId, Job>,
    pub logs: Option<PodLogs>,
}

/// System events of the one pod whose log is expanded.
#[derive(Debug)]
pub(crate) struct PodLogs {
    pub pod: PodId,
    pub lines: Result<Vec<String>, Error>,
}

impl Default for Jobs {
    fn default() -> Self {
        Self {
            retry: true,
            seconds: DEFAULT_SECONDS,
            jobs: BTreeMap::new(),
            logs: None,
        }
    }
}

impl Jobs {
    pub(crate) fn pending(&self) -> bool {
        self.jobs.values().any(|job| job.next().is_some())
    }

    pub(crate) fn due(&self, now: Instant) -> Option<Message> {
        self.jobs
            .iter()
            .filter_map(|(id, job)| Some((job.next()?, id)))
            .filter(|(deadline, _)| *deadline <= now)
            .min()
            .map(|(_, id)| Message::Due(id.clone()))
    }
}

#[derive(Debug)]
pub(crate) struct Job {
    pub migration: Option<Plan>,
    pub attempt: u32,
    pub state: State,
    delay: Option<Duration>,
    started: Instant,
    original_start: Option<String>,
    original_status: String,
}

#[derive(Debug)]
pub(crate) enum State {
    Migrated(PodId),
    PriceLimit(f64),
    Sending,
    Checking(Instant),
    Waiting(Instant, String),
    Failed(Failure),
    NotRunning,
    TimedOut,
    Running,
}

impl Job {
    fn new(pod: &Pod, delay: Option<Duration>, now: Instant) -> Self {
        Self {
            attempt: 1,
            migration: None,
            state: State::Sending,
            delay: delay.filter(|_| pod.gpu.is_some()),
            started: now,
            original_start: pod.started_at.clone(),
            original_status: pod.status.clone(),
        }
    }

    fn next(&self) -> Option<Instant> {
        match self.state {
            State::Checking(at) | State::Waiting(at, _) => Some(at),
            _ => None,
        }
    }

    pub(crate) fn active(&self) -> bool {
        self.next().is_some() || matches!(self.state, State::Sending)
    }

    fn receive(&mut self, result: Result<&Pod, Failure>, now: Instant) {
        let elapsed = now.duration_since(self.started);
        self.state = match result {
            Err(Failure::Refused {
                message,
                capacity: true,
            }) => match self.delay {
                Some(delay) => State::Waiting(now + delay, message),
                None => State::Failed(Failure::Refused {
                    message,
                    capacity: true,
                }),
            },
            Err(error) => State::Failed(error),
            Ok(pod) => match PodStatus::of(pod) {
                PodStatus::Running => State::Running,
                status if status.is_starting() && elapsed < Duration::from_secs(300) => {
                    State::Checking(now + Duration::from_secs(5))
                }
                status if status.is_starting() => State::TimedOut,
                PodStatus::Exited if elapsed < Duration::from_secs(8) => {
                    State::Checking(now + Duration::from_secs(3))
                }
                _ => State::NotRunning,
            },
        };
    }
}

impl App {
    pub(crate) fn update_start(&mut self, message: Message) -> Task<Msg> {
        let Some(session) = self.accounts.session.as_mut() else {
            return Task::none();
        };
        let Some(snapshot) = session.snapshot.as_mut() else {
            return Task::none();
        };
        let live = &mut self.live;
        let jobs = &mut live.starts;
        let response = matches!(
            message,
            Message::Result(..)
                | Message::Logged(..)
                | Message::Migrated(..)
                | Message::PriceLimit(..)
        );
        if self.accounts.busy || live.busy != response {
            return Task::none();
        }
        live.busy = false;
        let now = Instant::now();
        let (id, retry, observe) = match message {
            Message::Retry(value) => {
                jobs.retry = value;
                return Task::none();
            }
            Message::Delay(seconds) => {
                jobs.seconds = seconds.clamp(5, 3600);
                return Task::none();
            }
            Message::Cancel(id) => {
                jobs.jobs.remove(&id);
                return Task::none();
            }
            Message::Begin(id, migrate) => {
                let Some(pod) = snapshot
                    .pods
                    .as_ref()
                    .ok()
                    .and_then(|pods| pods.iter().find(|p| p.id == id))
                else {
                    return Task::none();
                };
                if live.transfers.busy(id.as_str())
                    || pod.mounts.as_ref().is_some_and(|m| {
                        m.network
                            .iter()
                            .any(|v| live.transfers.volume_busy(&v.volume_id))
                    })
                    || !pod.permits(Action::Start)
                    || jobs.jobs.get(&id).is_some_and(Job::active)
                {
                    return Task::none();
                }
                let delay = jobs.retry.then(|| Duration::from_secs(jobs.seconds));
                jobs.logs = None;
                let mut job = Job::new(pod, delay, now);
                if migrate {
                    let Some(plan) = Plan::available(pod, snapshot).filter(Plan::automatic) else {
                        live.notice = Some(super::Notice::Failure(Error::Conflict));
                        return Task::none();
                    };
                    job.migration = Some(plan);
                }
                jobs.jobs.insert(id.clone(), job);
                (id, false, false)
            }
            Message::Due(id) => {
                let Some(job) = jobs.jobs.get_mut(&id) else {
                    return Task::none();
                };
                if job.next().is_none_or(|at| at > now) {
                    return Task::none();
                }
                let retry = matches!(job.state, State::Waiting(..));
                if retry {
                    let unchanged = snapshot.pods.as_ref().is_ok_and(|pods| {
                        pods.iter().any(|p| {
                            p.id == id
                                && p.started_at == job.original_start
                                && p.status == job.original_status
                        })
                    });
                    if !unchanged {
                        jobs.jobs.remove(&id);
                        return Task::none();
                    }
                    job.attempt += 1;
                    job.started = now;
                }
                job.state = State::Sending;
                (id, retry, !retry)
            }
            Message::PriceLimit(id, price) => {
                if let Some(job) = jobs.jobs.get_mut(&id) {
                    job.state = State::PriceLimit(price);
                }
                return Task::none();
            }
            Message::Migrated(id, pod) => {
                let Some(source) = jobs.jobs.get_mut(&id) else {
                    return Task::none();
                };
                source.state = State::Migrated(PodId::from(&pod.id));
                // Only observe the newly allocated pod; never create another one
                // in response to a provisioning failure.
                let mut monitor = Job::new(&pod, None, now);
                monitor.receive(Ok(&pod), now);
                jobs.jobs.insert(PodId::from(&pod.id), monitor);
                if let Ok(pods) = &mut Arc::make_mut(snapshot).pods {
                    pods.retain(|existing| existing.id != pod.id);
                    pods.insert(0, (*pod).clone());
                }
                live.notice = Some(super::Notice::Success(Some(pod.id.clone())));
                return Task::none();
            }
            Message::Result(id, result) => {
                let Some(job) = jobs.jobs.get_mut(&id) else {
                    return Task::none();
                };
                job.receive(result.as_deref().map_err(Clone::clone), now);
                if let Ok(pod) = result
                    && let Ok(pods) = &mut Arc::make_mut(snapshot).pods
                    && let Some(current) = pods.iter_mut().find(|p| p.id == id)
                {
                    *current = (*pod).clone();
                }
                if matches!(job.state, State::NotRunning) {
                    jobs.logs = None;
                    return self.update_start(Message::Logs(id));
                }
                return Task::none();
            }
            Message::Logs(id) => {
                if jobs.logs.as_ref().is_some_and(|logs| logs.pod == id) {
                    jobs.logs = None;
                    return Task::none();
                }
                live.busy = true;
                let client = session.client.clone();
                return Task::perform(
                    async move {
                        let lines = client.system_events(id.as_str()).await;
                        Message::Logged(id, lines)
                    },
                    msg,
                );
            }
            Message::Logged(id, result) => {
                if let Some(watch) = live.monitors.get_mut(&id)
                    && let Ok(lines) = &result
                {
                    watch.lines.clone_from(lines);
                }
                jobs.logs = Some(PodLogs {
                    pod: id,
                    lines: result,
                });
                return Task::none();
            }
        };
        live.busy = true;
        let client = session.client.clone();
        let data = snapshot.clone();
        let plan = jobs.jobs.get(&id).and_then(|job| job.migration.clone());
        Task::perform(
            async move {
                let result = if observe {
                    client.pod(id.as_str()).await.map_err(Failure::Api)
                } else {
                    client.start_pod(id.as_str(), &data, retry).await
                };
                if let (Some(plan), Err(Failure::Refused { capacity: true, .. })) = (plan, &result)
                {
                    match client.migrate(&plan).await {
                        Ok(Outcome::Created(pod)) => return Message::Migrated(id, Arc::from(pod)),
                        Ok(Outcome::AboveLimit(price)) => return Message::PriceLimit(id, price),
                        Ok(Outcome::NoStock) => (),
                        Err(error) => return Message::Result(id, Err(error)),
                    }
                }
                Message::Result(id, result.map(Arc::new))
            },
            msg,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn observation_never_reissues_start_for_an_exited_pod_or_uncertain_outcome() {
        let mut pod: Pod = serde_json::from_str(
            r#"{"id":"id","name":"test","cost":1,"status":"EXITED","gpu":{"count":1,"id":"GPU"}}"#,
        )
        .unwrap();
        let now = Instant::now();
        let mut job = Job::new(&pod, Some(Duration::from_secs(60)), now);
        job.receive(Ok(&pod), now);
        assert!(matches!(job.state, State::Checking(_)));
        job.receive(Ok(&pod), now + Duration::from_secs(9));
        assert!(matches!(job.state, State::NotRunning));
        assert!(!job.active());
        pod.status = "PROVISIONING".into();
        job.receive(Ok(&pod), now);
        assert!(matches!(job.state, State::Checking(_)));
        pod.status = "RUNNING".into();
        job.receive(Ok(&pod), now);
        assert!(matches!(job.state, State::Running));
        job.receive(Err(Failure::Api(Error::UnknownOutcome)), now);
        assert!(!job.active());
    }
}
