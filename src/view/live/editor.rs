//! Forms and confirmations for live requests. A review always names the account and target.
use crate::view::{
    Ui,
    components::{btn, danger, gap, panel, primary},
};
use crate::{
    App, Msg,
    design::{GOLD, GREEN, MUTED, RED},
    live::{Draft, Edit, EditorEvent, Event, Form, ImageEvent, S3Event, retry},
};
use iced::{
    Alignment::Center,
    Fill,
    widget::{checkbox, column, container, pick_list, row, rule, scrollable, text, text_input},
};
use runpod_cockpit::runpod::{Snapshot, operations::Action};
use std::time::Instant;

fn edit(change: Edit) -> Msg {
    Msg::Live(Event::Editor(EditorEvent::Edit(change)))
}

#[derive(Debug, Clone, PartialEq)]
struct Mount {
    id: Option<String>,
    label: String,
}
impl std::fmt::Display for Mount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

pub(super) fn storage_label(
    plan: &runpod_cockpit::runpod::migration::Plan,
    labels: &crate::i18n::Labels,
) -> &'static str {
    if !plan.storage_known {
        labels.unknown_storage
    } else if plan.disk.is_some() {
        labels.local_empty
    } else if !plan.mounts.is_empty() {
        labels.same_site
    } else if !plan.global.is_empty() {
        labels.global_storage
    } else {
        labels.empty_storage
    }
}

impl App {
    pub(super) fn live_editor<'a>(&'a self, form: &'a Form, snapshot: &'a Snapshot) -> Ui<'a> {
        let labels = self.language.labels();
        if self.live.transfers.picking {
            return self.replacement_picker();
        }
        if self.live.images.open
            && let Some(offer) = &form.offer
        {
            return self.image_picker(offer);
        }
        let colors = self.design.colors();
        let account = self
            .accounts
            .session
            .as_ref()
            .map_or("", |s| s.account.name.as_str());
        let title = match form.draft {
            Draft::Pod(_, Action::Start) => labels.start,
            Draft::Pod(_, Action::Stop) => labels.stop,
            Draft::Pod(_, Action::Restart) => labels.restart,
            Draft::Pod(_, Action::Terminate) | Draft::DeleteVolume(_) => labels.delete,
            Draft::Rename(_) => labels.rename,
            Draft::Deploy(_) => labels.deploy,
            Draft::NewVolume => labels.create_volume,
            Draft::EditVolume(_) => labels.edit_volume,
        };
        let contents = if form.review.is_some() {
            self.review_live(form, snapshot)
        } else {
            self.edit_live(form, snapshot)
        };
        let deploy = matches!(form.draft, Draft::Deploy(_));
        let pending = deploy && form.review.is_some() && (self.live.busy || self.accounts.busy);
        let max_height = if form.deploy_error.is_some() {
            if deploy { 250 } else { 235 }
        } else {
            370
        };
        let mut card = column![
            row![
                text(title).size(22),
                gap(),
                btn(
                    labels.cancel,
                    (!pending).then_some(Msg::Live(Event::Cancel))
                )
            ]
            .align_y(Center),
            text(account).size(15).color(colors.accent),
            container(scrollable(contents)).max_height(max_height),
        ]
        .spacing(13);
        if deploy && form.review.is_some() {
            let mut options = row![
                checkbox(form.retry.enabled)
                    .label(labels.retry)
                    .on_toggle(|value| edit(Edit::Retry(value)))
            ]
            .spacing(9)
            .align_y(Center);
            if form.retry.enabled {
                options = options
                    .push(pick_list(
                        retry::CHOICES,
                        Some(form.retry.seconds),
                        |delay| edit(Edit::Delay(delay)),
                    ))
                    .push(text(labels.seconds));
            }
            card = card.push(options);
        }
        card = card.push(rule::horizontal(1));
        if pending {
            card = card.push(
                text(if self.live.busy {
                    labels.deploy_pending
                } else {
                    labels.working
                })
                .color(colors.accent)
                .size(17),
            );
        } else {
            if let Some(error) = &form.deploy_error {
                use runpod_cockpit::runpod::start::Failure;
                let message = match error {
                    Failure::Api(error) => self
                        .account_error(crate::accounts::Error::Api(*error))
                        .to_owned(),
                    Failure::Refused { message, capacity } => format!(
                        "{}\n{message}",
                        if *capacity {
                            labels.no_capacity
                        } else {
                            labels.rejected
                        }
                    ),
                };
                let mut detail = column![].spacing(4);
                if let Some(deadline) = form.retry_wait {
                    let seconds = retry::remaining_seconds(deadline, Instant::now());
                    detail = detail.push(
                        text(
                            labels
                                .profile_retry_wait
                                .replace("{attempt}", &form.deploy_attempt.to_string())
                                .replace("{delay}", &seconds.to_string()),
                        )
                        .size(15)
                        .color(GOLD),
                    );
                }
                detail = detail.push(text(message).size(15).color(RED));
                card = card.push(container(scrollable(detail)).max_height(120));
            }
            card = card.push(self.editor_actions(form, snapshot));
        }
        panel(colors, card).padding(22).width(620).into()
    }

    fn editor_actions(&self, form: &Form, snapshot: &Snapshot) -> Ui<'_> {
        let labels = self.language.labels();
        let deploy = matches!(form.draft, Draft::Deploy(_));
        let Some(change) = &form.review else {
            let valid = form
                .change()
                .is_some_and(|change| change.valid_for(snapshot));
            let hint = if valid {
                ""
            } else if deploy && !form.review_requested {
                labels.pod_requirements
            } else if form.name.trim().is_empty() {
                labels.need_name
            } else if deploy
                && (form.image.trim().is_empty()
                    || form.image.trim().chars().any(char::is_whitespace))
            {
                if form.template {
                    labels.need_template
                } else {
                    labels.need_image
                }
            } else if deploy && !form.size.parse::<u32>().is_ok_and(|size| size > 0) {
                labels.need_disk
            } else if deploy {
                labels.conflict
            } else {
                labels.invalid
            };
            let title = if deploy {
                labels.review_pod
            } else {
                labels.review
            };
            return row![
                text("1 / 2").color(MUTED),
                text(hint).size(14).color(GOLD).width(Fill),
                btn(title, Some(Msg::Live(Event::Editor(EditorEvent::Review))))
                    .style(primary)
                    .padding([11, 20])
            ]
            .align_y(Center)
            .spacing(12)
            .into();
        };
        let deletion = change.deletion_id().is_some();
        let title = if deletion {
            labels.delete_final
        } else if deploy {
            labels.create_now
        } else if form.replacement.is_some() {
            labels.migrate_now
        } else {
            labels.confirm
        };
        let needs_s3 = form.replacement.as_ref().is_some_and(|offer| {
            form.migration
                .as_ref()
                .is_some_and(|plan| plan.needs_s3(offer))
        }) && self.live.transfers.s3_secret.is_none();
        let submit = btn(
            title,
            if needs_s3 {
                None
            } else {
                form.confirmed()
                    .map(|_| Msg::Live(Event::Editor(EditorEvent::Confirm)))
            },
        )
        .style(if deletion { danger } else { primary })
        .padding([11, 20]);
        let mut actions = row![].align_y(Center).spacing(12);
        if form.editable() {
            actions = actions.push(text("2 / 2").color(MUTED)).push(btn(
                labels.back,
                Some(Msg::Live(Event::Editor(EditorEvent::Back))),
            ));
        }
        if form.retry_wait.is_some() {
            actions = actions.push(btn(
                labels.end_retry,
                Some(Msg::Live(Event::Editor(EditorEvent::StopDeployRetry))),
            ));
        }
        actions.push(gap()).push(submit).into()
    }

    fn replacement_picker(&self) -> Ui<'_> {
        let labels = self.language.labels();
        let colors = self.design.colors();
        let transfers = &self.live.transfers;
        let plan = self
            .accounts
            .session
            .as_ref()
            .and_then(|s| s.snapshot.as_ref())
            .and_then(|snap| {
                self.live
                    .editor
                    .as_ref()
                    .and_then(|form| match &form.draft {
                        Draft::Pod(id, Action::Start) => snap
                            .pods
                            .as_ref()
                            .ok()
                            .and_then(|p| p.iter().find(|p| &p.id == id)),
                        _ => None,
                    })
                    .and_then(|pod| runpod_cockpit::runpod::migration::Plan::available(pod, snap))
            });
        let mut rows = column![].spacing(8);
        if self.live.busy {
            rows = rows.push(text(labels.working).color(MUTED));
        } else if let Some(offers) = &transfers.alternatives {
            let Some(plan) = &plan else {
                return text(labels.conflict).into();
            };
            let mut shown = 0;
            for (index, offer) in offers.iter().enumerate() {
                if offer.location.availability == runpod_cockpit::runpod::catalog::Stock::None {
                    continue;
                }
                let cross = plan.needs_s3(offer);
                let blocked = (offer.location.id.is_empty() && !plan.mounts.is_empty())
                    || (cross
                        && (!runpod_cockpit::s3::s3_supported(&offer.location.id)
                            || !runpod_cockpit::s3::s3_supported(&plan.location)));
                let note = if cross {
                    if blocked {
                        labels.s3_not_supported
                    } else {
                        labels.new_site
                    }
                } else {
                    storage_label(plan, labels)
                };
                shown += 1;
                rows = rows.push(
                    panel(
                        colors,
                        row![
                            column![
                                text(format!("{} × {}", offer.count, offer.name)).size(17),
                                text(format!(
                                    "{} · {} · ${:.2}/h",
                                    if offer.location.id.is_empty() {
                                        labels.unknown_dc
                                    } else {
                                        &offer.location.id
                                    },
                                    offer.cloud,
                                    offer.hourly
                                ))
                                .color(MUTED)
                                .size(14),
                                text(note).color(if cross { GOLD } else { GREEN }).size(13)
                            ]
                            .width(Fill)
                            .spacing(4),
                            btn(
                                labels.select_offer,
                                (!blocked).then_some(Msg::Live(Event::Editor(
                                    EditorEvent::PickOffer(index)
                                )))
                            )
                            .style(primary)
                        ]
                        .align_y(Center)
                        .spacing(10),
                    )
                    .padding(10),
                );
            }
            if shown == 0 {
                rows = rows.push(text(labels.empty).color(MUTED));
            }
        }
        panel(
            colors,
            column![
                row![
                    text(labels.other_gpu).size(21),
                    gap(),
                    btn(
                        labels.back,
                        Some(Msg::Live(Event::Editor(EditorEvent::ClosePicker)))
                    )
                ]
                .align_y(Center)
                .spacing(10),
                text(labels.migration_hint).size(13).color(MUTED),
                scrollable(rows).height(Fill)
            ]
            .spacing(12),
        )
        .padding(18)
        .width(700)
        .max_height(560)
        .into()
    }

    fn edit_live<'a>(&'a self, form: &'a Form, snapshot: &'a Snapshot) -> Ui<'a> {
        let labels = self.language.labels();
        let mut body = column![
            text_input(labels.name, &form.name)
                .padding(9)
                .on_input(|s| edit(Edit::Name(s)))
        ]
        .spacing(13);
        if let Some(offer) = &form.offer {
            let mut mounts = vec![Mount {
                id: None,
                label: labels.no_mount.into(),
            }];
            if let Ok(volumes) = &snapshot.volumes {
                mounts.extend(
                    volumes
                        .iter()
                        .filter(|v| v.location == form.location)
                        .map(|v| Mount {
                            id: Some(v.id.clone()),
                            label: format!("{} · {} · /workspace", v.name, v.id),
                        }),
                );
            }
            let selected = mounts.iter().find(|item| item.id == form.mount).cloned();
            body = body
                .push(text(format!(
                    "{} × {} · {} · {} · ${:.2}/h",
                    offer.count,
                    offer.name,
                    offer.cloud,
                    if form.location.is_empty() {
                        labels.unknown_dc
                    } else {
                        &form.location
                    },
                    offer.hourly
                )))
                .push(
                    row![
                        checkbox(form.template)
                            .label(labels.select_template)
                            .on_toggle(|v| edit(Edit::Template(v))),
                        gap(),
                        btn(
                            labels.browse_images,
                            Some(Msg::Live(Event::Images(ImageEvent::Browse)))
                        )
                    ]
                    .align_y(Center),
                )
                .push(
                    text_input(
                        if form.template {
                            "Template ID"
                        } else {
                            "Docker image · namespace/image:tag"
                        },
                        &form.image,
                    )
                    .padding(9)
                    .on_input(|s| edit(Edit::Image(s))),
                );
            if let Some(item) = &form.selected_image {
                body = body.push(text(&item.name).size(14).color(self.design.colors().accent));
            }
            body = body
                .push(
                    row![
                        text(labels.disk).width(Fill),
                        text_input("GB", &form.size)
                            .width(110)
                            .on_input(|s| edit(Edit::Size(s)))
                    ]
                    .align_y(Center),
                )
                .push(pick_list(mounts, selected, |item| edit(Edit::Mount(item.id))).width(Fill))
                .push(
                    checkbox(form.ssh)
                        .label(labels.enable_ssh)
                        .on_toggle(|v| edit(Edit::Ssh(v))),
                );
        }
        if matches!(form.draft, Draft::NewVolume | Draft::EditVolume(_)) {
            let center = self.live.centers.iter().find(|dc| dc.id == form.location);
            if matches!(form.draft, Draft::NewVolume) {
                let options = self
                    .live
                    .centers
                    .iter()
                    .map(|dc| dc.id.clone())
                    .collect::<Vec<_>>();
                let tiers = center
                    .map(|dc| dc.network_volume_types.clone())
                    .unwrap_or_default();
                body = body.push(
                    row![
                        column![
                            text(labels.location),
                            pick_list(options, Some(form.location.clone()), |id| edit(
                                Edit::Location(id)
                            ))
                            .width(Fill)
                        ]
                        .spacing(6)
                        .width(Fill),
                        column![
                            text(labels.tier),
                            pick_list(tiers, Some(form.tier.clone()), |tier| edit(Edit::Tier(
                                tier
                            )))
                            .width(Fill)
                        ]
                        .spacing(6)
                        .width(Fill)
                    ]
                    .spacing(12),
                );
            } else {
                body = body.push(text(format!("{} · {}", form.location, form.tier)).color(MUTED));
            }
            body = body.push(
                row![
                    text(labels.size).width(Fill),
                    text_input("GB", &form.size)
                        .width(110)
                        .on_input(|s| edit(Edit::Size(s)))
                ]
                .align_y(Center),
            );
            if let Some(cost) =
                center.and_then(|dc| dc.monthly_price(&form.tier, form.size.parse().ok()?))
            {
                body = body.push(
                    text(format!("{}: ${cost:.2}", labels.monthly))
                        .color(self.design.colors().accent),
                );
            }
        }
        body.into()
    }

    fn review_live<'a>(&'a self, form: &'a Form, snapshot: &'a Snapshot) -> Ui<'a> {
        let labels = self.language.labels();
        let mut body = column![text(form.name.trim()).size(20)].spacing(
            if matches!(form.draft, Draft::Deploy(_)) {
                8
            } else {
                12
            },
        );
        if !form.location.is_empty() {
            body = body.push(text(&form.location).color(MUTED));
        }
        let warning = match &form.draft {
            Draft::Pod(id, action) => {
                if let Some(p) = snapshot
                    .pods
                    .as_ref()
                    .ok()
                    .and_then(|pods| pods.iter().find(|p| p.id == *id))
                {
                    body = body.push(text(format!(
                        "Pod · {} · {} · ${:.2}/h",
                        id, p.status, p.cost
                    )));
                    if *action == Action::Start && p.gpu.is_some() {
                        use crate::live::starts::{Message, msg};
                        let starts = &self.live.starts;
                        let mut options = row![
                            checkbox(starts.retry.enabled)
                                .label(labels.retry)
                                .on_toggle(|v| msg(Message::Retry(v)))
                        ]
                        .spacing(9)
                        .align_y(Center);
                        if starts.retry.enabled {
                            options = options
                                .push(pick_list(
                                    retry::CHOICES,
                                    Some(starts.retry.seconds),
                                    |delay| msg(Message::Delay(delay)),
                                ))
                                .push(text(labels.seconds));
                        }
                        if form.replacement.is_none() {
                            body = body.push(options);
                        }
                        let plan = runpod_cockpit::runpod::migration::Plan::available(p, snapshot);
                        if let Some(plan) = &plan {
                            if let Some(disk) = &plan.disk {
                                body = body.push(text(format!(
                                    "Volume Disk · {} GB · {}",
                                    disk.size, disk.path
                                )));
                            }
                            if !plan.global.is_empty() {
                                body = body.push(text(labels.global_storage));
                            }
                            if plan.mounts.is_empty()
                                && plan.global.is_empty()
                                && plan.disk.is_none()
                            {
                                body = body.push(text(storage_label(plan, labels)).color(GOLD));
                            }
                            if plan.automatic() && form.replacement.is_none() {
                                body = body.push(
                                    checkbox(form.auto_migrate)
                                        .label(labels.auto_migrate)
                                        .on_toggle(|v| edit(Edit::AutoMigrate(v))),
                                );
                                if form.auto_migrate {
                                    let volumes = plan
                                        .mounts
                                        .iter()
                                        .map(|m| format!("{} → {}", m.volume_id, m.path))
                                        .collect::<Vec<_>>()
                                        .join(" · ");
                                    body = body
                                        .push(
                                            text(format!(
                                                "{} × {} · {} · {} · ≤ ${:.2}/h\n{volumes}",
                                                plan.gpu.count,
                                                plan.gpu.id,
                                                plan.location,
                                                plan.cloud,
                                                plan.max_hourly
                                            ))
                                            .color(self.design.colors().accent)
                                            .size(14),
                                        )
                                        .push(text(labels.migration_hint).size(14));
                                }
                            }
                        } else {
                            body = body.push(text(labels.no_migration).color(MUTED).size(14));
                        }
                        if plan.is_some() {
                            body = body.push(
                                row![btn(
                                    labels.other_gpu,
                                    Some(Msg::Live(Event::Editor(EditorEvent::Alternatives)))
                                )]
                                .align_y(Center),
                            );
                        }
                        if let (Some(plan), Some(offer)) = (&plan, &form.replacement) {
                            let cross = plan.needs_s3(offer);
                            if plan.disk.is_some() {
                                body = body
                                    .push(
                                        checkbox(form.copy_disk)
                                            .label(labels.local_copy)
                                            .on_toggle(|v| edit(Edit::CopyDisk(v))),
                                    )
                                    .push(
                                        text(if form.copy_disk {
                                            labels.local_warn
                                        } else {
                                            labels.local_empty
                                        })
                                        .color(GOLD)
                                        .size(14),
                                    );
                            }
                            body = body
                                .push(
                                    text(format!(
                                        "{} × {} · {} · {} · ${:.2}/h · {}",
                                        offer.count,
                                        offer.name,
                                        offer.cloud,
                                        if offer.location.id.is_empty() {
                                            labels.unknown_dc
                                        } else {
                                            &offer.location.id
                                        },
                                        offer.hourly,
                                        if cross {
                                            labels.new_site
                                        } else if form.copy_disk {
                                            labels.local_copy
                                        } else {
                                            storage_label(plan, labels)
                                        }
                                    ))
                                    .color(self.design.colors().accent),
                                )
                                .push(
                                    row![btn(
                                        labels.back,
                                        Some(Msg::Live(Event::Editor(EditorEvent::ClearOffer)))
                                    )]
                                    .align_y(Center),
                                );
                            if cross {
                                if self.live.transfers.s3_unavailable {
                                    body = body.push(text(labels.vault_unavailable).color(GOLD));
                                } else if self.live.transfers.s3_secret.is_none() {
                                    body = body
                                        .push(text(labels.s3_key).size(14))
                                        .push(text(labels.s3_help).size(14).color(MUTED))
                                        .push(
                                            row![
                                                text_input("", &self.live.transfers.s3_input)
                                                    .secure(true)
                                                    .padding(9)
                                                    .on_input(|v| Msg::Live(Event::S3(
                                                        S3Event::Input(v)
                                                    )))
                                                    .width(Fill),
                                                btn(
                                                    labels.save_key,
                                                    Some(Msg::Live(Event::S3(S3Event::Save)))
                                                )
                                            ]
                                            .spacing(8)
                                            .align_y(Center),
                                        );
                                    if self.live.transfers.save_error {
                                        body = body.push(text(labels.vault_unavailable).color(RED));
                                    }
                                } else {
                                    body = body.push(text(labels.s3_help).size(14).color(MUTED));
                                }
                            }
                        }
                    }
                }
                match action {
                    Action::Terminate => labels.destroy_pod,
                    Action::Start => labels.charges,
                    _ => labels.interrupt,
                }
            }
            Draft::Rename(id) => {
                body = body.push(text(format!("Pod · {id}")));
                ""
            }
            Draft::Deploy(_) => {
                if let Some(item) = &form.selected_image {
                    body = body.push(text(&item.name).color(self.design.colors().accent));
                    if form.template {
                        body = body.push(text(&item.image).size(14).color(MUTED));
                    }
                }
                if let Some(gpu) = &form.offer {
                    body = body.push(text(format!(
                        "{} × {} · {} · ${:.2}/h\n{} · {} GB",
                        gpu.count, gpu.name, gpu.cloud, gpu.hourly, form.image, form.size
                    )));
                }
                if let Some(id) = &form.mount {
                    body = body.push(text(format!("{id} → /workspace")));
                }
                if form.ssh {
                    body = body.push(text(labels.enable_ssh));
                }
                labels.charges
            }
            Draft::DeleteVolume(id) => {
                body = body.push(text(format!("{id} · {} GB", form.size)));
                labels.destroy_volume
            }
            Draft::NewVolume | Draft::EditVolume(_) => {
                if let Draft::EditVolume(id) = &form.draft {
                    body = body.push(text(id.as_str()));
                }
                body = body.push(text(format!("{} · {} GB", form.tier, form.size)));
                if let Some(cost) = self
                    .live
                    .centers
                    .iter()
                    .find(|dc| dc.id == form.location)
                    .and_then(|dc| dc.monthly_price(&form.tier, form.size.parse().ok()?))
                {
                    body = body.push(text(format!("{}: ${cost:.2}", labels.monthly)));
                }
                labels.storage_cost
            }
        };
        if !warning.is_empty() {
            body = body.push(text(warning).color(GOLD));
        }
        let deletion = form.review.as_ref().and_then(|c| c.deletion_id()).is_some();
        if deletion {
            body = body.push(
                text_input(labels.type_id, &form.confirmation)
                    .padding(9)
                    .on_input(|s| edit(Edit::Confirmation(s))),
            );
        }
        body.into()
    }
}
