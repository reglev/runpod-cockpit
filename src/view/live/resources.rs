//! Actions are offered by resource ID and by the current API capability list.
use crate::view::{
    Ui,
    components::{badge, btn, btn_owned, danger, gap, panel, primary},
};
use crate::{
    App, Msg,
    accounts::Error,
    design::{GOLD, GREEN, MUTED, RED},
    domain::{PodId, PodStatus, VolumeId},
    live::{
        AccessEvent, CatalogEvent, Draft, EditorEvent, Event, PodMigrationEvent, Tab,
        VolumeMigrationEvent,
        starts::{Message, PodLogs, State, msg},
    },
};
use iced::{
    Alignment::Center,
    Fill,
    widget::{column, pick_list, row, scrollable, text},
};
use runpod_cockpit::runpod::{Snapshot, operations::Action, start::Failure};

fn msg_cancel(id: &str) -> Msg {
    Msg::Live(Event::PodMigration(PodMigrationEvent::Cancel(PodId::from(
        id,
    ))))
}

impl App {
    pub(super) fn live_pods<'a>(&'a self, snapshot: &'a Snapshot) -> Ui<'a> {
        let labels = self.language.labels();
        let mut list = column![
            row![
                text(labels.ssh_identity).color(MUTED).size(14),
                pick_list(
                    self.live.identities.choices.as_slice(),
                    Some(self.live.identities.selected),
                    |identity| Msg::Live(Event::Access(AccessEvent::Identity(identity)))
                )
                .padding(8),
                gap(),
                btn(labels.deploy, Some(Msg::Live(Event::Tab(Tab::Gpus)))).style(primary)
            ]
            .spacing(10)
            .align_y(Center),
            text(labels.ssh_hint).color(MUTED).size(14)
        ]
        .spacing(12);
        match &snapshot.pods {
            Err(e) => list = list.push(text(self.account_error(Error::Api(*e))).color(GOLD)),
            Ok(pods) if pods.is_empty() => list = list.push(text(labels.empty)),
            Ok(pods) => {
                for pod in pods {
                    let id = pod.id.as_str();
                    let gpu = pod
                        .gpu
                        .as_ref()
                        .map_or_else(|| "CPU".into(), |gpu| format!("{} × {}", gpu.count, gpu.id));
                    let running = PodStatus::of(pod) == PodStatus::Running;
                    let ready = self.live.ready(pod);
                    let watch = self.live.monitors.get(id);
                    let failed = watch.is_some_and(|w| w.progress.last_error.is_some()) && !ready;
                    let mut title = row![
                        text(&pod.name).size(19).width(Fill),
                        badge(
                            &pod.status,
                            if ready {
                                GREEN
                            } else if running {
                                GOLD
                            } else {
                                MUTED
                            }
                        )
                    ]
                    .align_y(Center)
                    .spacing(10);
                    if pod.locked {
                        title = title.push(badge(labels.locked, GOLD));
                    }
                    if running {
                        title = title.push(text(format!("${:.2}/h", pod.cost)).color(GREEN));
                    }
                    let job = self.live.starts.jobs.get(id);
                    let action = |action| {
                        (!self.live.transfers.busy(id)
                            && pod.permits(action)
                            && !(action == Action::Start
                                && job.is_some_and(crate::live::starts::Job::active)))
                        .then(|| {
                            Msg::Live(Event::Editor(EditorEvent::Open(Draft::Pod(
                                PodId::from(id),
                                action,
                            ))))
                        })
                    };
                    let ssh = ready && pod.proxy_user().is_some();
                    let buttons = row![
                        btn(labels.start, action(Action::Start)).style(primary),
                        btn(labels.stop, action(Action::Stop)),
                        btn(labels.restart, action(Action::Restart)),
                        btn(
                            labels.rename,
                            (!self.live.transfers.busy(id)).then(|| Msg::Live(Event::Editor(
                                EditorEvent::Open(Draft::Rename(PodId::from(id)))
                            )))
                        ),
                        btn(
                            labels.migrate_pod,
                            (!self.live.transfers.busy(id)).then(|| Msg::Live(
                                Event::PodMigration(PodMigrationEvent::Open(PodId::from(id)))
                            ))
                        ),
                        btn(
                            "SSH",
                            ssh.then(|| Msg::Live(Event::Access(AccessEvent::Shell(PodId::from(
                                id
                            )))))
                        ),
                        btn(
                            labels.copy_ssh,
                            ssh.then(|| Msg::Live(Event::Access(AccessEvent::Copy(PodId::from(
                                id
                            )))))
                        ),
                        btn(labels.delete, action(Action::Terminate)).style(danger)
                    ]
                    .spacing(6)
                    .wrap();
                    let mut card = column![
                        title,
                        text(format!(
                            "{}  ·  {}  ·  {}",
                            id,
                            gpu,
                            pod.location.as_deref().unwrap_or("—")
                        ))
                        .color(MUTED),
                    ]
                    .spacing(11);
                    let status = PodStatus::of(pod);
                    if status.is_active() || status == PodStatus::Error {
                        let (status, ink) = if ready {
                            (labels.container_ready, GREEN)
                        } else if failed {
                            (labels.container_fail, RED)
                        } else if watch.is_some_and(|w| w.checked) {
                            (labels.container_wait, GOLD)
                        } else {
                            (labels.container_check, MUTED)
                        };
                        card = card.push(text(status).color(ink));
                        if let Some(watch) = watch
                            && !ready
                        {
                            let progress = &watch.progress;
                            let (downloading, extracting, done, total) = progress.counts();
                            if progress.image_ready {
                                card =
                                    card.push(text(labels.image_downloaded).color(MUTED).size(14));
                            } else if total > 0 {
                                let summary = format!(
                                    "{}: {downloading}  ·  {}: {extracting}  ·  {}: {done}/{total}",
                                    labels.layer_download, labels.layer_extract, labels.layer_done
                                );
                                let bar =
                                    iced::widget::progress_bar(0.0..=total as f32, done as f32)
                                        .length(Fill)
                                        .girth(6);
                                card = card.push(text(summary).size(14)).push(bar);
                            }
                            if let Some(error) = watch.error {
                                card = card.push(
                                    text(self.account_error(Error::Api(error)))
                                        .color(GOLD)
                                        .size(14),
                                );
                            }
                        }
                    }
                    if let Some(watch) = watch
                        && let Some(error) = &watch.progress.last_error
                    {
                        let cause = if let Some(required) = watch.progress.required_cuda() {
                            labels
                                .cuda_mismatch
                                .replace("{required}", required)
                                .replace("{host}", pod.cuda_version.as_deref().unwrap_or("?"))
                        } else {
                            error.clone()
                        };
                        card = card.push(
                            text(format!("{}: {cause}", labels.last_host_error))
                                .size(15)
                                .color(if ready { MUTED } else { RED }),
                        );
                    }
                    card = card.push(buttons).push(
                        btn(
                            labels.system_events,
                            Some(msg(Message::Logs(PodId::from(id)))),
                        )
                        .padding([5, 9]),
                    );
                    if ready {
                        let ports = pod.http_ports();
                        if !ports.is_empty() {
                            let mut links = row![text("HTTPS").size(14).color(MUTED)]
                                .spacing(8)
                                .align_y(Center);
                            for port in ports {
                                links = links.push(
                                    btn_owned(
                                        format!(":{port} ↗"),
                                        Some(Msg::Live(Event::Access(AccessEvent::OpenEndpoint(
                                            PodId::from(id),
                                            port,
                                        )))),
                                    )
                                    .padding([5, 10]),
                                );
                            }
                            card = card.push(links);
                        }
                    }
                    if let Some(status) = self.start_status(id) {
                        card = card.push(status);
                    }
                    if let Some(transfer) = self.live.transfers.active.get(id) {
                        let stage = transfer.stage.lock().ok().map(|s| s.clone());
                        let progress = transfer
                            .progress
                            .lock()
                            .ok()
                            .map(|p| p.clone())
                            .unwrap_or_default();
                        let stage_text = match stage {
                            Some(crate::live::relocate::Stage::Local(phase)) => {
                                use runpod_cockpit::runpod::migration::Phase;
                                match phase {
                                    Phase::Prepare => labels.creating_pod.to_owned(),
                                    Phase::Cpu => labels.cpu_start.to_owned(),
                                    Phase::Copy(percent) => {
                                        format!("{} · {percent}%", labels.copying)
                                    }
                                    Phase::Verify => labels.local_verify.to_owned(),
                                    Phase::Activate => labels.local_activate.to_owned(),
                                }
                            }
                            Some(crate::live::relocate::Stage::Preparing) => {
                                labels.preparing.to_owned()
                            }
                            Some(crate::live::relocate::Stage::CreatingVolumes) => {
                                labels.creating_volumes.to_owned()
                            }
                            Some(crate::live::relocate::Stage::Copying(name)) => {
                                format!("{} · {name}", labels.copying)
                            }
                            Some(crate::live::relocate::Stage::CreatingPod) => {
                                labels.creating_pod.to_owned()
                            }
                            Some(crate::live::relocate::Stage::Done { pod, .. }) => format!(
                                "{}: {pod}",
                                labels
                                    .relocated
                                    .split('{')
                                    .next()
                                    .unwrap_or(labels.relocation)
                            ),
                            Some(crate::live::relocate::Stage::Failed { reason, .. }) => reason,
                            Some(crate::live::relocate::Stage::Cancelled) => {
                                labels.cancelled.to_owned()
                            }
                            None => labels.preparing.to_owned(),
                        };
                        let detail =
                            super::migration::transfer_detail(labels, &stage_text, &progress);
                        card = card.push(text(detail).color(self.design.colors().accent).size(14));
                        card = card
                            .push(row![btn(labels.cancel_transfer, Some(msg_cancel(id)))])
                            .spacing(8);
                    }
                    if let Some(PodLogs { pod: target, lines }) = &self.live.starts.logs
                        && target == id
                    {
                        let detail = if let Some(w) = watch.filter(|w| !w.lines.is_empty()) {
                            w.lines.join("\n")
                        } else {
                            match lines {
                                Ok(lines) if lines.is_empty() => labels.empty.to_owned(),
                                Ok(lines) => lines.join("\n"),
                                Err(error) => self.account_error(Error::Api(*error)).to_owned(),
                            }
                        };
                        card = card.push(
                            iced::widget::container(
                                scrollable(
                                    text(detail)
                                        .font(iced::Font::MONOSPACE)
                                        .size(13)
                                        .color(MUTED),
                                )
                                .anchor_bottom(),
                            )
                            .max_height(230),
                        );
                    }
                    list = list.push(panel(self.design.colors(), card));
                }
            }
        }
        scrollable(list.padding([0, 12])).height(Fill).into()
    }

    fn start_status(&self, id: &str) -> Option<Ui<'_>> {
        let job = self.live.starts.jobs.get(id)?;
        let labels = self.language.labels();
        let (detail, ink) = match &job.state {
            State::Migrated(target) => (format!("{}: {target}", labels.migrated), GREEN),
            State::PriceLimit(price) => {
                (format!("{}: ${price:.2}/h", labels.migration_price), GOLD)
            }
            State::Sending => (labels.working.to_owned(), MUTED),
            State::Checking(_) => (labels.watching.to_owned(), self.design.colors().secondary),
            State::Waiting(at, reason) => {
                let seconds = at
                    .saturating_duration_since(std::time::Instant::now())
                    .as_secs_f64()
                    .ceil();
                (
                    format!(
                        "{} · {} {seconds} s\n{reason}",
                        if job.migration.is_some() {
                            labels.migration_wait
                        } else {
                            labels.no_capacity
                        },
                        labels.next_attempt
                    ),
                    GOLD,
                )
            }
            State::Failed(Failure::Api(error)) => {
                (self.account_error(Error::Api(*error)).to_owned(), RED)
            }
            State::Failed(Failure::Refused { message, .. }) => (message.clone(), RED),
            State::NotRunning => (labels.not_running.to_owned(), GOLD),
            State::TimedOut => (labels.timed_out.to_owned(), GOLD),
            State::Running => return None,
        };
        let mut line = row![
            text(format!("{} {} · {detail}", labels.attempt, job.attempt))
                .color(ink)
                .width(Fill)
        ]
        .spacing(10)
        .align_y(Center);
        if !matches!(job.state, State::Sending) {
            let label = if matches!(job.state, State::Waiting(..)) {
                labels.end_retry
            } else {
                labels.close
            };
            line = line.push(btn(label, Some(msg(Message::Cancel(PodId::from(id))))));
        }
        Some(line.into())
    }

    pub(super) fn live_volumes<'a>(&'a self, snapshot: &'a Snapshot) -> Ui<'a> {
        let labels = self.language.labels();
        let mut list = column![row![
            gap(),
            btn(
                labels.create_volume,
                (!self.live.centers.is_empty()).then_some(Msg::Live(Event::Editor(
                    EditorEvent::Open(Draft::NewVolume)
                )))
            )
            .style(primary)
        ]]
        .spacing(12);
        match &snapshot.volumes {
            Err(e) => list = list.push(text(self.account_error(Error::Api(*e))).color(GOLD)),
            Ok(volumes) if volumes.is_empty() => list = list.push(text(labels.empty)),
            Ok(volumes) => {
                for volume in volumes {
                    let id = volume.id.as_str();
                    let attached = snapshot.attached(id);
                    let mut title = row![
                        text(&volume.name).size(19).width(Fill),
                        text(format!("{} GB", volume.size))
                    ]
                    .spacing(12)
                    .align_y(Center);
                    if attached {
                        title = title.push(badge(labels.busy, GOLD));
                    }
                    let actions = row![
                        text(format!("{id}  ·  {}  ·  {}", volume.location, volume.tier))
                            .color(MUTED)
                            .width(Fill),
                        btn(
                            labels.gpu_finder,
                            Some(Msg::Live(Event::Catalog(CatalogEvent::FindGpus(
                                volume.location.clone()
                            ))))
                        ),
                        btn(
                            labels.migrate_volume,
                            (!self.live.transfers.volume_busy(id)).then(|| Msg::Live(
                                Event::VolumeMigration(VolumeMigrationEvent::Open(VolumeId::from(
                                    id
                                )))
                            ))
                        ),
                        btn(
                            labels.edit_volume,
                            (!self.live.transfers.volume_busy(id)).then(|| {
                                Msg::Live(Event::Editor(EditorEvent::Open(Draft::EditVolume(
                                    VolumeId::from(id),
                                ))))
                            })
                        ),
                        btn(
                            labels.delete,
                            (!attached
                                && !self.live.transfers.volume_busy(id)
                                && snapshot.pods.is_ok())
                            .then(|| {
                                Msg::Live(Event::Editor(EditorEvent::Open(Draft::DeleteVolume(
                                    VolumeId::from(id),
                                ))))
                            })
                        )
                        .style(danger)
                    ]
                    .spacing(8)
                    .align_y(Center);
                    let mut card = column![title, actions].spacing(8);
                    if let Some(progress) = self.volume_transfer_progress(id) {
                        card = card.push(progress);
                    }
                    list = list.push(panel(self.design.colors(), card));
                }
            }
        }
        scrollable(list.padding([0, 12])).height(Fill).into()
    }
}
