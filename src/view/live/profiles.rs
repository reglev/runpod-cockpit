//! Profile browser, readiness checks and explicit local workflow controls.
use super::{App, Ui, panel, primary};
use crate::{
    Msg,
    design::{GOLD, GREEN, MUTED, RED},
    live::{
        Event as LiveEvent, Tab,
        profiles::{
            Message,
            actions::{
                Action, Confirm, Failure, PodState, RenameError, Stage, TotalState, TunnelState,
                VolumeState,
            },
            msg,
        },
    },
    view::components::{btn, danger},
};
use iced::{
    Alignment::Center,
    Fill,
    widget::{checkbox, column, container, pick_list, row, scrollable, text, text_input},
};
use runpod_plugin_api::Kind;

fn failure_text(labels: &crate::i18n::Labels, failure: Failure) -> String {
    match failure {
        Failure::MissingScript => labels.profile_script_missing.into(),
        Failure::Launch => labels.profile_launch_failed.into(),
        Failure::Exit(code) => labels
            .profile_action_failed
            .replace("{code}", &code.to_string()),
        Failure::Cancelled => labels.profile_cancelled.into(),
    }
}

fn rename_error_text(labels: &crate::i18n::Labels, error: RenameError) -> String {
    match error {
        RenameError::Root => labels.profile_rename_error_root.into(),
        RenameError::Invalid => labels.profile_rename_invalid.into(),
        RenameError::Missing => labels.profile_rename_missing.into(),
        RenameError::Exists => labels.profile_rename_exists.into(),
        RenameError::Io => labels.profile_rename_io.into(),
    }
}

fn stage_text(labels: &crate::i18n::Labels, stage: Stage) -> &'static str {
    match stage {
        Stage::Preparing => labels.profile_stage_preparing,
        Stage::Provisioning => labels.profile_stage_provisioning,
        Stage::Downloading => labels.profile_stage_downloading,
        Stage::Starting => labels.profile_stage_starting,
        Stage::Tunnel => labels.profile_stage_tunnel,
        Stage::Ready => labels.profile_stage_ready,
        Stage::Stopped => labels.profile_stage_stopped,
        Stage::Error => labels.profile_stage_error,
    }
}

impl App {
    pub(super) fn live_profiles(&self) -> Ui<'_> {
        let browser = &self.live.profiles;
        let group = browser.current();
        let labels = self.language.labels();
        let colors = self.design.colors();
        let running = browser.running.is_some();
        let locked = running || browser.pending.is_some() || browser.renaming.is_some();
        let mut groups = row![text(labels.group).color(MUTED)]
            .spacing(10)
            .align_y(Center);
        for (kind, title) in [(Kind::Llm, labels.llm), (Kind::Comfyui, labels.comfy)] {
            let button = btn(title, (!locked).then(|| msg(Message::Group(kind))));
            groups = groups.push(if browser.kind == kind {
                button.style(primary)
            } else {
                button
            });
        }
        let loading = group.loading.is_some();
        let root = &group.selection.root;
        let controls = row![
            text_input(labels.project_root, root)
                .on_input(|value| msg(Message::Root(value)))
                .on_submit(msg(Message::Load))
                .padding(10),
            btn(
                if loading {
                    labels.working
                } else {
                    labels.reload
                },
                (!loading && !root.is_empty() && !locked).then(|| msg(Message::Load))
            )
            .style(primary)
        ]
        .spacing(10)
        .align_y(Center);
        let mut body = column![
            groups,
            text(labels.project_root).size(14).color(MUTED),
            controls,
            row![
                checkbox(browser.auto)
                    .label(labels.profile_auto)
                    .on_toggle(|value| msg(Message::Auto(value))),
                checkbox(browser.retry)
                    .label(labels.profile_retry)
                    .on_toggle(|value| msg(Message::Retry(value))),
                pick_list([15, 30, 60, 120, 300], Some(browser.delay), |delay| msg(
                    Message::Delay(delay)
                )),
                text(labels.seconds).size(14).color(MUTED),
            ]
            .spacing(8)
            .align_y(Center)
            .wrap()
        ]
        .spacing(12);
        if group.failed {
            body = body.push(text(labels.profile_read_error).color(GOLD));
        }
        if let Some(renamed) = &browser.renamed {
            body = body.push(
                text(labels.profile_renamed.replace("{name}", renamed))
                    .color(GREEN)
                    .size(15),
            );
        }
        if let Some(data) = &group.data {
            if data.profiles.is_empty() {
                body = body.push(text(labels.empty));
            } else {
                let ids = data
                    .profiles
                    .iter()
                    .map(|profile| profile.id.clone())
                    .collect::<Vec<_>>();
                body = body.push(
                    row![
                        text(labels.profile),
                        pick_list(ids, group.selection.id.clone(), |id| msg(Message::Select(
                            id
                        )))
                    ]
                    .spacing(12)
                    .align_y(Center),
                );
            }
        }
        if let Some(profile) = group.selected() {
            let mut details = column![text(labels.profile_local).size(14).color(MUTED)].spacing(10);
            for (title, value) in [
                (labels.engine, Some(&profile.engine)),
                ("Pod", profile.pod_name.as_ref()),
                (labels.volume, profile.volume_name.as_ref()),
                ("GPU", profile.gpu.as_ref()),
                (labels.location, profile.location.as_ref()),
            ] {
                details = details.push(row![
                    text(title).width(145).color(MUTED),
                    text(value.map_or("—", String::as_str)).width(Fill)
                ]);
            }
            body = body.push(panel(colors, details));

            let mut status = column![].spacing(8);
            if let Some(report) = browser.status {
                let state_row = |title: &'static str, value: &'static str, ink| {
                    row![text(title).width(165).color(MUTED), text(value).color(ink)]
                };
                let volume = match report.volume {
                    VolumeState::Ready => (labels.profile_volume_ready, GREEN),
                    VolumeState::Full => (labels.profile_volume_full, RED),
                    VolumeState::Unknown => (labels.profile_status_unknown, MUTED),
                };
                let pod = match report.pod {
                    PodState::Ready => (labels.profile_pod_ready, GREEN),
                    PodState::Starting => (labels.profile_pod_starting, GOLD),
                    PodState::RunningUnresponsive => (labels.profile_pod_unresponsive, GOLD),
                    PodState::Stopped => (labels.profile_pod_stopped, MUTED),
                    PodState::Unknown => (labels.profile_status_unknown, MUTED),
                };
                let tunnel = match report.tunnel {
                    TunnelState::Ready => (labels.profile_tunnel_ready, GREEN),
                    TunnelState::Missing => (labels.profile_tunnel_missing, GOLD),
                    TunnelState::NotRequired => (labels.profile_tunnel_not_required, MUTED),
                    TunnelState::Unknown => (labels.profile_status_unknown, MUTED),
                };
                let total = match report.total {
                    TotalState::Ready => (labels.profile_total_ready, GREEN),
                    TotalState::NotReady => (labels.profile_total_not_ready, GOLD),
                    TotalState::Unknown => (labels.profile_status_unknown, MUTED),
                };
                status = status
                    .push(state_row(labels.volume, volume.0, volume.1))
                    .push(state_row("Pod", pod.0, pod.1))
                    .push(state_row("Tunnel", tunnel.0, tunnel.1))
                    .push(state_row(labels.status, total.0, total.1));
            } else if let Some(error) = browser.status_error {
                status = status.push(
                    text(format!(
                        "{} · {}",
                        labels.profile_status_error,
                        failure_text(labels, error)
                    ))
                    .color(GOLD),
                );
            } else {
                status = status.push(
                    text(
                        if browser
                            .running
                            .as_ref()
                            .is_some_and(|run| run.action == Action::Status)
                        {
                            labels.working
                        } else {
                            labels.profile_status_unknown
                        },
                    )
                    .color(MUTED),
                );
            }
            if let Some(conflict) = &browser.conflict {
                status = status.push(
                    row![
                        text(labels.profile_other_active.replace("{pod}", &conflict.pod))
                            .color(GOLD)
                            .width(Fill),
                        btn(
                            labels.show_active,
                            conflict
                                .profile
                                .as_ref()
                                .map(|_| msg(Message::SelectActive))
                        ),
                        btn(
                            labels.profile_inplace_switch,
                            conflict.inplace.then(|| msg(Message::InPlace))
                        )
                    ]
                    .spacing(10)
                    .align_y(Center),
                );
            }
            if browser.volume_help {
                status = status.push(
                    row![
                        text(labels.profile_volume_help).color(GOLD).width(Fill),
                        btn(
                            labels.open_volumes,
                            Some(Msg::Live(LiveEvent::Tab(Tab::Volumes)))
                        )
                    ]
                    .spacing(10)
                    .align_y(Center),
                );
            }
            body = body.push(panel(colors, status));

            let ready = browser
                .status
                .is_some_and(|status| status.total == TotalState::Ready);
            let mut actions = row![
                btn(
                    labels.profile_check,
                    (!running).then(|| msg(Message::Check))
                ),
                btn(
                    labels.start,
                    (!locked && !ready).then(|| msg(Message::Start))
                )
                .style(primary),
                btn(
                    labels.remove_pod,
                    (!locked && profile.pod_name.is_some()).then(|| msg(Message::Stop))
                )
                .style(danger),
                btn(
                    labels.rename,
                    (!locked && profile.id != "@root").then(|| msg(Message::RenameStart))
                ),
            ]
            .spacing(8);
            if let Some(status) = browser.status
                && let Some(repair) = match status.repair() {
                    crate::live::profiles::actions::Repair::None => None,
                    crate::live::profiles::actions::Repair::Volume => None,
                    crate::live::profiles::actions::Repair::Tunnel => {
                        Some((labels.profile_repair_tunnel, Message::Repair))
                    }
                    crate::live::profiles::actions::Repair::Start => {
                        Some((labels.fix, Message::Repair))
                    }
                }
            {
                actions =
                    actions.push(btn(repair.0, (!locked).then(|| msg(repair.1))).style(primary));
            }
            if let Some(running) = &browser.running {
                actions = actions.push(btn(
                    if running.cancelling {
                        labels.profile_stopping
                    } else {
                        labels.cancel
                    },
                    (!running.cancelling).then(|| msg(Message::Cancel)),
                ));
            }
            body = body.push(panel(colors, actions.wrap()));

            if let Some(confirm) = &browser.pending {
                let (question, warning) = match confirm {
                    Confirm::Start => (labels.profile_start_question, labels.profile_start_warning),
                    Confirm::Repair => (
                        labels.profile_repair_question,
                        labels.profile_repair_warning,
                    ),
                    Confirm::Stop => (labels.profile_stop_question, labels.profile_stop_warning),
                    Confirm::InPlace => (
                        labels.profile_inplace_question,
                        labels.profile_inplace_warning,
                    ),
                };
                body = body.push(panel(
                    colors,
                    column![
                        text(question).size(17),
                        text(warning).color(GOLD).size(14),
                        row![
                            btn(labels.confirm, Some(msg(Message::Confirm))).style(primary),
                            btn(labels.cancel, Some(msg(Message::Dismiss)))
                        ]
                        .spacing(8)
                    ]
                    .spacing(9),
                ));
            }
            if let Some(old) = &browser.renaming {
                let mut rename = column![
                    text(labels.profile_new_name).size(15).color(MUTED),
                    text_input(old, &browser.rename_value)
                        .on_input(|value| msg(Message::RenameInput(value)))
                        .on_submit(msg(Message::RenameConfirm))
                        .padding(9),
                    text(
                        labels
                            .profile_rename_warning
                            .replace("{old}", old)
                            .replace("{new}", browser.rename_value.trim())
                    )
                    .size(13)
                    .color(MUTED)
                ]
                .spacing(8);
                if let Some(error) = browser.rename_error {
                    rename = rename.push(text(rename_error_text(labels, error)).color(RED));
                }
                rename = rename.push(
                    row![
                        btn(labels.apply, Some(msg(Message::RenameConfirm))).style(primary),
                        btn(labels.cancel, Some(msg(Message::RenameCancel)))
                    ]
                    .spacing(8),
                );
                body = body.push(panel(colors, rename));
            }

            if let Some((_, result)) = &browser.outcome
                && result.is_ok()
            {
                body = body.push(text(labels.profile_success).color(GREEN).size(15));
            } else if let Some((action, Err(failure))) = &browser.outcome
                && *action != Action::Status
            {
                body = body.push(text(failure_text(labels, *failure)).color(GOLD));
            }

            let action_log = browser.running.as_ref().filter(|run| !run.quiet);
            if action_log.is_some() || browser.log_action.is_some() {
                let mut job = column![].spacing(8);
                if let Some(run) = action_log {
                    job = job.push(
                        row![
                            text(stage_text(labels, run.stage)).color(GOLD).width(Fill),
                            text(
                                labels
                                    .profile_elapsed
                                    .replace("{seconds}", &run.elapsed().to_string())
                            )
                            .size(13)
                            .color(MUTED)
                        ]
                        .align_y(Center),
                    );
                    if run.attempt > 1 {
                        job = job.push(
                            text(
                                labels
                                    .profile_attempt
                                    .replace("{attempt}", &run.attempt.to_string()),
                            )
                            .size(13)
                            .color(MUTED),
                        );
                    }
                    if let Some((attempt, delay)) = browser.retry_wait {
                        job = job.push(
                            text(
                                labels
                                    .profile_retry_wait
                                    .replace("{attempt}", &attempt.to_string())
                                    .replace("{delay}", &delay.to_string()),
                            )
                            .size(14)
                            .color(GOLD),
                        );
                    }
                }
                let log_title = browser
                    .log_action
                    .map(|action| match action {
                        Action::Status => labels.profile_check,
                        Action::Start => labels.start,
                        Action::Repair => labels.fix,
                        Action::Stop => labels.remove_pod,
                        Action::Tunnel => labels.profile_repair_tunnel,
                    })
                    .unwrap_or(labels.log);
                job = job.push(
                    row![
                        text(labels.log).size(16).width(Fill),
                        text(log_title).size(13).color(MUTED)
                    ]
                    .align_y(Center),
                );
                let recent = browser
                    .logs
                    .iter()
                    .skip(browser.logs.len().saturating_sub(220))
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n");
                let log = if recent.is_empty() {
                    text(labels.empty).size(13).color(MUTED)
                } else {
                    text(recent)
                        .font(iced::Font::MONOSPACE)
                        .size(13)
                        .color(MUTED)
                };
                job = job.push(
                    container(scrollable(log).anchor_bottom())
                        .max_height(250)
                        .width(Fill),
                );
                body = body.push(panel(colors, job));
            }
        }
        scrollable(panel(colors, body).width(Fill))
            .height(Fill)
            .into()
    }
}
