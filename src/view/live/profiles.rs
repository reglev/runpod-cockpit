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
                Action, Confirm, Failure, PodState, ProfileStatus, RenameError, Repair, SourcePod,
                Stage, TotalState, TunnelState, VolumeState,
            },
            msg,
            plugins::{Dialog as PluginDialog, Error as PluginError, Event as PluginEvent},
        },
    },
    view::components::{btn, btn_owned, danger},
};
use crate::{
    i18n::Labels,
    live::profiles::{Browser, Finished, RetryWait, TimedStatus},
};
use iced::{
    Alignment::Center,
    Color, Fill, FillPortion, border,
    widget::{
        center, checkbox, column, container, opaque, pick_list, progress_bar, row, scrollable,
        stack, text, text_input, tooltip,
    },
};
use runpod_plugin_api::Kind;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Choice {
    id: String,
    active: bool,
}

impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.active {
            f.write_str("● ")?;
        }
        f.write_str(&self.id)
    }
}

fn title(l: &Labels, action: Action) -> &'static str {
    match action {
        Action::Status => l.profile_check,
        Action::Start => l.start,
        Action::Switch => l.profile_switch,
        Action::Stop => l.remove_pod,
        Action::Tunnel => l.profile_repair_tunnel,
        Action::Repair => l.fix,
    }
}

fn status_lines(l: &Labels, r: ProfileStatus) -> [(&'static str, Color); 3] {
    let volume = match r.volume {
        VolumeState::Ready => (l.profile_volume_ready, GREEN),
        VolumeState::Full => (l.profile_volume_full, RED),
        VolumeState::Unknown => (l.profile_status_unknown, MUTED),
    };
    let pod = match r.pod {
        PodState::Ready => (l.profile_pod_ready, GREEN),
        PodState::Starting => (l.profile_pod_starting, GOLD),
        PodState::RunningUnresponsive => (l.profile_pod_unresponsive, GOLD),
        PodState::Stopped => (l.profile_pod_stopped, MUTED),
        PodState::Unknown => (l.profile_status_unknown, MUTED),
    };
    let tunnel = match r.tunnel {
        TunnelState::Ready => (l.profile_tunnel_ready, GREEN),
        TunnelState::Missing => (l.profile_tunnel_missing, GOLD),
        TunnelState::NotRequired => (l.profile_tunnel_not_required, MUTED),
        TunnelState::Unknown => (l.profile_status_unknown, MUTED),
    };
    [volume, pod, tunnel]
}

fn summary(b: &Browser, l: &Labels, accent: Color) -> (String, Color) {
    let checking = b
        .running
        .as_ref()
        .is_some_and(|run| run.action == Action::Status);
    if let Some(run) = &b.running
        && !checking
    {
        if run.cancelling {
            return (l.profile_stopping.into(), GOLD);
        }
        if let Some(RetryWait { attempt, until }) = b.retry_wait {
            let seconds = until
                .saturating_duration_since(std::time::Instant::now())
                .as_secs_f32()
                .ceil();
            return (
                l.profile_retry_wait
                    .replace("{attempt}", &attempt.to_string())
                    .replace("{delay}", &seconds.to_string()),
                GOLD,
            );
        }
        let color = if run.stage == Stage::Error {
            RED
        } else {
            accent
        };
        return (stage_text(l, run.stage).into(), color);
    }
    if b.current().failed {
        return (l.profile_read_error.into(), RED);
    }
    if let Some(conflict) = &b.conflict {
        return (l.profile_other_active.replace("{pod}", &conflict.pod), GOLD);
    }
    if b.probe.diagnosing {
        return (l.profile_probe_failed.into(), GOLD);
    }
    if b.health.error == Some(Failure::Status) {
        return (l.profile_status_error.into(), RED);
    }
    if let Some(err) = b.health.error {
        return (
            format!("{} · {}", l.profile_status_error, failure_text(l, err)),
            RED,
        );
    }
    if b.setup_failed() {
        return (l.profile_service_failed.into(), RED);
    }
    if let Some(report) = b.health.report {
        let (label, color) = match (report.volume, report.pod, report.tunnel, report.total) {
            (VolumeState::Full, ..) => (l.profile_volume_full, RED),
            (_, PodState::Starting, ..) => (l.profile_pod_starting, accent),
            (_, PodState::Stopped, ..) => (l.profile_pod_stopped, MUTED),
            (_, PodState::RunningUnresponsive, ..) => (l.profile_pod_unresponsive, GOLD),
            (_, _, TunnelState::Missing, _) => (l.no_tunnel, GOLD),
            (_, _, TunnelState::Ready, TotalState::Ready) => (l.tunnel_ready, GREEN),
            (_, _, TunnelState::NotRequired, TotalState::Ready) => (l.server_ready, GREEN),
            (_, _, _, TotalState::Ready) => (l.profile_total_ready, GREEN),
            (_, _, _, TotalState::NotReady) => (l.profile_total_not_ready, GOLD),
            _ => (l.profile_status_unknown, MUTED),
        };
        return (label.into(), color);
    }
    if checking {
        return (l.profile_status_checking.into(), MUTED);
    }
    if let Some(Finished {
        action,
        result: Err(err),
    }) = b.outcome
        && action != Action::Status
    {
        return (failure_text(l, err), RED);
    }
    if let Some(id) = &b.rename.done {
        return (l.profile_renamed.replace("{name}", id), GREEN);
    }
    (l.profile_status_unknown.into(), MUTED)
}

// Long profile names and diagnostics must never change the toolbar height.
fn single(value: &str, ink: Color, size: u32) -> Ui<'_> {
    tooltip(
        container(
            text(value)
                .size(size)
                .color(ink)
                .wrapping(iced::widget::text::Wrapping::None),
        )
        .clip(true)
        .width(Fill)
        .height(size + 3),
        container(text(value).size(14))
            .max_width(480)
            .padding(6)
            .style(container::rounded_box),
        tooltip::Position::Top,
    )
    .into()
}

impl App {
    fn plugin_setup<'a>(&'a self, d: &'a PluginDialog) -> Ui<'a> {
        let l = self.language.labels();
        let colors = self.design.colors();
        let send = |event| msg(Message::Plugin(event));
        let enabled = |event| (!d.busy).then(|| send(event));
        let saved = &self.live.profiles.plugins.saved;
        let mut packs = column![].spacing(6);
        if !saved.is_empty() {
            packs = packs.push(text(l.plugin_saved).size(15).color(colors.accent));
        }
        for (i, item) in saved.iter().enumerate() {
            packs = packs.push(
                row![
                    btn(&item.name, enabled(PluginEvent::Use(i))),
                    single(item.workspace.to_str().unwrap_or("—"), MUTED, 14),
                    btn(l.plugin_remove, enabled(PluginEvent::Remove(i)))
                ]
                .spacing(8)
                .align_y(Center),
            );
        }
        if !d.found.is_empty() {
            packs = packs.push(text(l.plugin_found).size(15).color(colors.accent));
        }
        for pack in d.found.iter() {
            let path = pack.source.to_str().unwrap_or("—");
            packs = packs.push(
                row![
                    btn(&pack.name, enabled(PluginEvent::Source(path.into()))),
                    single(path, MUTED, 14)
                ]
                .spacing(8)
                .align_y(Center),
            );
        }
        let mut source = text_input(l.plugin_source, &d.source).size(14).padding(7);
        let mut dest = text_input(l.plugin_workspace, &d.destination)
            .size(14)
            .padding(7);
        if !d.busy {
            source = source.on_input(|v| msg(Message::Plugin(PluginEvent::Source(v))));
            dest = dest.on_input(|v| msg(Message::Plugin(PluginEvent::Destination(v))));
        }
        let mut form = column![
            text(l.plugin_add).size(21),
            scrollable(packs).height(Fill),
            row![
                text(l.plugin_source).width(160).size(14),
                source,
                btn(l.plugin_browse, enabled(PluginEvent::Browse(false)))
            ]
            .spacing(8)
            .align_y(Center),
            text(l.plugin_help).size(14).color(MUTED),
            row![
                text(l.plugin_workspace).width(160).size(14),
                dest,
                btn(l.plugin_browse, enabled(PluginEvent::Browse(true)))
            ]
            .spacing(8)
            .align_y(Center)
        ]
        .spacing(10);
        if let Some(error) = &d.error {
            form = form.push(
                text(match error {
                    PluginError::Invalid => l.plugin_invalid,
                    PluginError::NotEmpty => l.plugin_not_empty,
                    PluginError::Io => l.plugin_io,
                })
                .color(RED)
                .size(14),
            );
        }
        let install = (!d.source.trim().is_empty() && !d.destination.trim().is_empty() && !d.busy)
            .then(|| send(PluginEvent::Install));
        form = form.push(
            row![
                btn(l.cancel, enabled(PluginEvent::Close)),
                iced::widget::space::horizontal(),
                btn(if d.busy { l.working } else { l.plugin_install }, install).style(primary)
            ]
            .spacing(8),
        );
        panel(colors, form).height(Fill).width(Fill).into()
    }

    fn profile_banner(&self, active: Option<&Choice>) -> Ui<'_> {
        let b = &self.live.profiles;
        let l = self.language.labels();
        let (message, ink) = summary(b, l, self.design.colors().accent);
        let mut bar = row![text("●").color(ink)].spacing(10).align_y(Center);
        if let Some(run) = &b.running
            && run.action != Action::Status
            && !run.quiet
        {
            bar = bar.push(text(title(l, run.action)).size(15));
        }
        bar = bar.push(
            container(
                text(message)
                    .color(ink)
                    .size(16)
                    .wrapping(iced::widget::text::Wrapping::None),
            )
            .clip(true)
            .height(22)
            .width(Fill),
        );
        if let Some(run) = &b.running {
            if run.action == Action::Status {
                if b.health.report.is_some() {
                    bar = bar.push(text(l.profile_status_checking).size(13).color(MUTED));
                }
            } else if !run.quiet {
                if run.action.retryable() && b.retry_wait.is_none() {
                    bar = bar.push(
                        text(
                            l.profile_attempt
                                .replace("{attempt}", &run.attempt.to_string()),
                        )
                        .size(13),
                    );
                }
                if let Some(percent) = b.percent {
                    bar = bar
                        .push(
                            progress_bar(0.0..=100., f32::from(percent))
                                .length(90)
                                .girth(6),
                        )
                        .push(text(format!("{percent}%")).size(14));
                }
                bar = bar.push(
                    text(
                        l.profile_elapsed
                            .replace("{seconds}", &run.elapsed().to_string()),
                    )
                    .size(14),
                );
            }
        }
        if b.running
            .as_ref()
            .is_none_or(|run| run.action == Action::Status)
        {
            if let Some(other) = &b.conflict {
                if other.profile.is_some() {
                    bar = bar.push(btn(l.show_active, Some(msg(Message::SelectActive))));
                }
                if other.inplace {
                    bar = bar.push(
                        btn(l.profile_inplace_switch, Some(msg(Message::InPlace))).style(primary),
                    );
                }
            } else {
                if let Some(active) = active {
                    let name: String = active.id.chars().take(24).collect();
                    bar = bar.push(tooltip(
                        btn_owned(
                            format!("● {name}"),
                            Some(msg(Message::Select(active.id.clone()))),
                        ),
                        text(l.show_active),
                        tooltip::Position::Top,
                    ));
                }
                if let Some(status) = b.health.report {
                    let repair = match status.repair() {
                        Repair::None if b.setup_failed() => Some((l.fix, msg(Message::Repair))),
                        Repair::None => None,
                        Repair::Volume => {
                            Some((l.open_volumes, Msg::Live(LiveEvent::Tab(Tab::Volumes))))
                        }
                        Repair::Tunnel => Some((l.profile_repair_tunnel, msg(Message::Repair))),
                        Repair::Start if status.pod == PodState::RunningUnresponsive => {
                            Some((l.fix, msg(Message::Repair)))
                        }
                        Repair::Start => None,
                    };
                    if let Some((label, action)) = repair {
                        bar = bar.push(btn(label, Some(action)).style(primary));
                    }
                }
            }
        }
        container(bar)
            .padding([0, 10])
            .center_y(44)
            .width(Fill)
            .style(move |_| {
                container::Style::default()
                    .background(ink.scale_alpha(0.11))
                    .border(border::rounded(8))
            })
            .into()
    }

    pub(super) fn live_profiles(&self) -> Ui<'_> {
        let b = &self.live.profiles;
        if let Some(d) = &b.plugins.dialog {
            return self.plugin_setup(d);
        }
        let group = b.current();
        let l = self.language.labels();
        let colors = self.design.colors();
        let loading = group.loading.is_some();
        let checking = b
            .running
            .as_ref()
            .is_some_and(|run| run.action == Action::Status);
        let locked = b
            .running
            .as_ref()
            .is_some_and(|run| run.action != Action::Status)
            || b.review.pending.is_some()
            || b.rename.editing.is_some()
            || loading;
        let mut groups = row![].spacing(6).align_y(Center);
        for (kind, label) in [(Kind::Llm, l.llm), (Kind::Comfyui, l.comfy)] {
            let button = btn(label, (!locked).then(|| msg(Message::Group(kind))));
            groups = groups.push(if b.kind == kind {
                button.style(primary)
            } else {
                button
            });
        }
        let root = &group.selection.root;
        let mut path = text_input(l.project_root, root).size(14).padding(7);
        if !locked {
            path = path
                .on_input(|v| msg(Message::Root(v)))
                .on_submit(msg(Message::Load));
        }
        let pack: Ui<'_> = if !locked && !b.plugins.saved.is_empty() {
            use crate::live::profiles::plugins::Choice as Pack;
            let options = b
                .plugins
                .saved
                .iter()
                .enumerate()
                .map(|(i, p)| Pack(i, p.name.clone()))
                .collect::<Vec<_>>();
            let selected = options
                .iter()
                .find(|pack| b.plugins.saved[pack.0].workspace == std::path::Path::new(root))
                .cloned();
            pick_list(options, selected, |choice| {
                msg(Message::Plugin(PluginEvent::Use(choice.0)))
            })
            .placeholder(l.plugin_saved)
            .width(165)
            .text_size(14)
            .into()
        } else {
            text(l.project_root).size(14).color(MUTED).into()
        };
        let directory = row![
            pack,
            path,
            btn(
                if loading { l.working } else { l.reload },
                (!locked && !root.is_empty()).then(|| msg(Message::Load))
            ),
            btn(
                l.plugin_add,
                (!locked).then(|| msg(Message::Plugin(PluginEvent::Open)))
            )
        ]
        .align_y(Center)
        .spacing(8);
        let Some(profile) = group.selected() else {
            let mut setup = column![groups, directory].spacing(12);
            if group.failed {
                setup = setup.push(text(l.profile_read_error).color(RED));
            } else if group.data.is_some() {
                setup = setup.push(text(l.empty).color(MUTED));
            }
            return panel(colors, setup).width(Fill).into();
        };
        let snapshot = self
            .accounts
            .session
            .as_ref()
            .and_then(|s| s.snapshot.as_deref());
        let choices = group
            .data
            .iter()
            .flat_map(|c| &c.profiles)
            .map(|p| Choice {
                id: p.id.clone(),
                active: crate::live::profiles::active_pod(p, snapshot).is_some(),
            })
            .collect::<Vec<_>>();
        let selected = choices.iter().find(|p| p.id == profile.id).cloned();
        let banner = self.profile_banner(choices.iter().find(|p| p.active && p.id != profile.id));
        groups = groups.push(text(l.profile).size(14).color(MUTED));
        if locked {
            groups = groups.push(single(&profile.id, colors.accent, 16));
        } else {
            groups = groups.push(
                pick_list(choices, selected, |p| msg(Message::Select(p.id)))
                    .width(Fill)
                    .text_size(15),
            );
        }
        groups = groups
            .push(super::badge(&profile.engine, colors.accent))
            .push(btn(
                l.rename,
                (!locked && profile.id != "@root").then(|| msg(Message::RenameStart)),
            ));
        let ready = b
            .health
            .report
            .is_some_and(|r| r.total == TotalState::Ready || r.pod == PodState::Starting);
        let mut actions = row![
            btn(l.start, (!locked && !ready).then(|| msg(Message::Start))).style(primary),
            btn(
                if checking { l.working } else { l.profile_check },
                (!locked && !checking).then(|| msg(Message::Check)),
            ),
            btn(
                l.remove_pod,
                (!locked && profile.pod_name.is_some()).then(|| msg(Message::Stop))
            )
            .style(danger),
            iced::widget::space::horizontal(),
        ]
        .align_y(Center)
        .spacing(6);
        if let Some(run) = &b.running
            && run.action != Action::Status
        {
            actions = actions.push(
                btn(
                    if run.cancelling {
                        l.profile_stopping
                    } else {
                        l.cancel
                    },
                    (!run.cancelling).then(|| msg(Message::Cancel)),
                )
                .style(danger),
            );
        }
        let options = row![
            checkbox(b.options.auto)
                .label(l.profile_auto)
                .text_size(14)
                .on_toggle(|v| msg(Message::Auto(v))),
            checkbox(b.options.retry)
                .label(l.profile_retry)
                .text_size(14)
                .on_toggle(|v| msg(Message::Retry(v))),
            pick_list([15, 30, 60, 120, 300], Some(b.options.delay), |v| msg(
                Message::Delay(v)
            ))
            .text_size(14)
            .padding(4),
            text(l.seconds).size(14).color(MUTED)
        ]
        .spacing(10)
        .align_y(Center);
        let controls = column![groups, directory, banner, actions, options].spacing(7);
        let mut details = column![text(l.system).size(15)].spacing(2);
        for (label, value) in [
            ("Pod", &profile.pod_name),
            (l.volume, &profile.volume_name),
            ("GPU", &profile.gpu),
            (l.location, &profile.location),
        ] {
            details = details.push(row![
                text(label).size(13).width(82).color(MUTED),
                single(value.as_deref().unwrap_or("—"), crate::design::INK, 13)
            ]);
        }
        if let Some(r) = b.health.report {
            for (label, ink) in status_lines(l, r) {
                details = details.push(single(label, ink, 13));
            }
            if r.volume == VolumeState::Full {
                details = details.push(single(l.profile_volume_help, GOLD, 13));
            }
        } else {
            details = details.push(single(l.profile_local, MUTED, 13));
        }
        let mut log_header = row![text(l.log).size(17).width(Fill)].align_y(Center);
        if let Some(Finished { action, result }) = b.outcome
            && b.running.is_none()
            && action != Action::Status
        {
            let (message, ink) = match result {
                Ok(()) => (l.profile_success.to_owned(), GREEN),
                Err(error) => (failure_text(l, error), RED),
            };
            log_header = log_header.push(text(message).size(13).color(ink));
        } else if let Some(action) = b.log.action {
            log_header = log_header.push(text(title(l, action)).size(13).color(MUTED));
        }
        let output = if let Some(TimedStatus { elapsed, result }) = b.log.status {
            let lines = match result {
                Err(err) => failure_text(l, err),
                Ok(report) => status_lines(l, report).map(|(label, _)| label).join("\n"),
            };
            format!("{} · {} ms\n{lines}", profile.id, elapsed.as_millis())
        } else if b.log.lines.is_empty() {
            l.empty.to_owned()
        } else {
            b.log.lines.iter().cloned().collect::<Vec<_>>().join("\n")
        };
        let log = scrollable(
            text(output)
                .font(iced::Font::MONOSPACE)
                .size(13)
                .width(Fill)
                .wrapping(iced::widget::text::Wrapping::WordOrGlyph),
        )
        .anchor_bottom()
        .width(Fill)
        .height(Fill);
        let panes = row![
            panel(colors, details)
                .padding(9)
                .width(FillPortion(2))
                .height(Fill)
                .clip(true),
            panel(colors, column![log_header, log].spacing(6))
                .padding(9)
                .width(FillPortion(3))
                .height(Fill)
        ]
        .spacing(10)
        .height(Fill);
        let body = column![panel(colors, controls).padding(8).width(Fill), panes]
            .spacing(9)
            .height(Fill);
        let dialog = if let Some(confirm) = &b.review.pending {
            let (question, warning) = match confirm {
                Confirm::Start => (l.profile_start_question, l.profile_start_warning),
                Confirm::Repair => (l.profile_repair_question, l.profile_repair_warning),
                Confirm::Tunnel => (l.profile_repair_tunnel, l.profile_tunnel_warning),
                Confirm::Stop => (l.profile_stop_question, l.profile_stop_warning),
                Confirm::InPlace => (l.profile_inplace_question, l.profile_inplace_warning),
            };
            let submit = btn(l.confirm, b.can_confirm().then(|| msg(Message::Confirm)));
            let mut form = column![
                text(question).size(20),
                text(&profile.id).color(colors.accent),
                text(warning).color(GOLD),
            ];
            if let Some(SourcePod { id, name }) = &b.review.source {
                form = form.push(text(format!("Pod: {name} · {id}")));
            }
            if *confirm == Confirm::Stop {
                if let Some(SourcePod { name, .. }) = &b.review.source {
                    form = form.push(
                        text_input(name, &b.review.confirm_name)
                            .on_input(|v| msg(Message::ConfirmName(v)))
                            .padding(8),
                    );
                } else {
                    form = form.push(text(l.profile_source_changed).color(RED));
                }
            } else if *confirm == Confirm::Start {
                form = form.push(
                    text(b.review.guard_hours.map_or_else(
                        || l.profile_no_guard.to_owned(),
                        |hours| l.profile_guard.replace("{hours}", &hours.to_string()),
                    ))
                    .size(14),
                );
            }
            form.push(
                row![
                    btn(l.cancel, Some(msg(Message::Dismiss))),
                    if *confirm == Confirm::Stop {
                        submit.style(danger)
                    } else {
                        submit.style(primary)
                    }
                ]
                .spacing(10),
            )
        } else if let Some(old) = &b.rename.editing {
            let mut form = column![
                text(l.profile_new_name).size(18),
                text_input(old, &b.rename.value)
                    .on_input(|v| msg(Message::RenameInput(v)))
                    .on_submit(msg(Message::RenameConfirm))
                    .padding(8),
                text(l.profile_rename_warning.replace("{old}", old).replace(
                    "{new}",
                    &b.rename.value.chars().take(64).collect::<String>()
                ))
                .size(14)
                .color(MUTED)
            ];
            if let Some(error) = b.rename.error {
                form = form.push(text(rename_error_text(l, error)).color(RED));
            }
            form.push(
                row![
                    btn(l.cancel, Some(msg(Message::RenameCancel))),
                    btn(l.apply, Some(msg(Message::RenameConfirm))).style(primary)
                ]
                .spacing(8),
            )
        } else {
            return body.into();
        };
        stack![
            body,
            opaque(
                center(panel(colors, dialog.spacing(12)).max_width(520)).style(|_| {
                    container::Style::default().background(Color::BLACK.scale_alpha(0.76))
                })
            )
        ]
        .into()
    }
}

fn failure_text(labels: &crate::i18n::Labels, failure: Failure) -> String {
    match failure {
        Failure::Workflow(error) => {
            use runpod_workflows::Failure as Native;
            match error {
                Native::Config => labels.profile_script_missing,
                Native::Ssh | Native::Tunnel => labels.profile_launch_failed,
                Native::Conflict => labels.profile_source_changed,
                Native::Capacity => labels.profile_no_gpu,
                Native::Setup | Native::Service => labels.profile_service_failed,
                Native::Api(e) => labels.api_error(e),
                Native::Cancelled => labels.profile_cancelled,
                Native::Busy | Native::Local => {
                    return labels
                        .profile_action_failed
                        .replace("{code}", &error.to_string());
                }
            }
            .into()
        }
        Failure::Cancelled => labels.profile_cancelled.into(),
        Failure::Api(error) => labels.api_error(error).into(),
        Failure::Timeout => labels.profile_timeout.into(),
        Failure::Status => labels.profile_status_error.into(),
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
