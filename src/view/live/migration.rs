//! Dedicated dialogs for direct pod migration and independent volume migration.
use super::editor::storage_label;
use crate::view::{
    Ui,
    components::{badge, btn, gap, panel, primary},
};
use crate::{
    App, Msg,
    accounts::Error as AccountError,
    design::{GOLD, GREEN, MUTED, RED},
    domain::VolumeId,
    i18n::Labels,
    live::{
        Edit, EditorEvent, Event, PodMigrationEvent, S3Event, VolumeMigrationEvent,
        relocate::{
            OfferBlock, PodMigration, PodStage, TargetBlocker, VolumeBlocker, VolumeDialogStage,
            VolumeFailure, VolumeMigration, VolumeStage, ranked_offers, target_blockers,
            volume_blockers,
        },
    },
};
use iced::{
    Alignment::Center,
    Fill,
    widget::{checkbox, column, container, row, scrollable, text, text_input},
};
use runpod_cockpit::{
    runpod::{Error as ApiError, Snapshot, catalog::Stock},
    s3::{Progress, TransferError},
};

fn edit(change: Edit) -> Msg {
    Msg::Live(Event::Editor(EditorEvent::Edit(change)))
}

/// One status line for a running transfer: its stage plus file and byte progress.
pub(super) fn transfer_detail(labels: &Labels, stage: &str, progress: &Progress) -> String {
    use std::fmt::Write as _;
    const MEGABYTE: f64 = 1_048_576.0;
    let mut detail = format!("{}: {stage}", labels.relocation);
    if progress.files_total > 0 {
        // Writing to a `String` cannot fail.
        let _ = write!(
            detail,
            " · {}: {}/{} · {:.1}/{:.1} MB",
            labels.files,
            progress.files_done,
            progress.files_total,
            progress.bytes_done as f64 / MEGABYTE,
            progress.bytes_total as f64 / MEGABYTE
        );
        if progress.verifying {
            detail.push_str(" · ✓");
        }
        if !progress.current.is_empty() {
            let _ = write!(detail, " · {}", progress.current);
        }
    }
    detail
}

fn stock_label(labels: &Labels, stock: Stock) -> &'static str {
    match stock {
        Stock::High => labels.high,
        Stock::Medium => labels.medium,
        Stock::Low => labels.low,
        Stock::None => labels.none,
    }
}

fn location_label<'a>(labels: &'a Labels, location: &'a str) -> &'a str {
    if location.is_empty() {
        labels.unknown_dc
    } else {
        location
    }
}

fn offer_block_label(labels: &Labels, block: OfferBlock) -> &'static str {
    match block {
        OfferBlock::Incompatible => labels.incompatible_offer,
        OfferBlock::NoStock => labels.no_stock,
        OfferBlock::LocationRequired => labels.volume_location_required,
        OfferBlock::S3Unsupported => labels.s3_not_supported,
    }
}

fn volume_blocker_label(labels: &Labels, blocker: VolumeBlocker) -> &'static str {
    match blocker {
        VolumeBlocker::Attached => labels.volume_attached_constraint,
        VolumeBlocker::PodsUnknown => labels.volume_attachment_unknown,
        VolumeBlocker::SourceS3Unsupported => labels.volume_source_unsupported,
        VolumeBlocker::SizeUnsupported => labels.volume_size_unsupported,
    }
}

fn target_blocker_label(labels: &Labels, blocker: TargetBlocker) -> &'static str {
    match blocker {
        TargetBlocker::CenterUnavailable => labels.unavailable,
        TargetBlocker::SameLocation => labels.volume_same_location,
        TargetBlocker::S3Unsupported => labels.s3_not_supported,
        TargetBlocker::TierUnsupported => labels.tier_unavailable,
    }
}

fn pod_summary(fresh: Option<&Snapshot>, id: &str) -> String {
    let Some(pod) = fresh
        .and_then(|snapshot| snapshot.pods.as_ref().ok())
        .and_then(|pods| pods.iter().find(|pod| pod.id == id))
    else {
        return id.to_owned();
    };
    format!("{} · {} · {}", pod.name, pod.id, pod.status)
}

impl App {
    fn s3_key_prompt(&self) -> Ui<'_> {
        let labels = self.language.labels();
        let transfers = &self.live.transfers;
        if transfers.s3_unavailable {
            return text(labels.vault_unavailable).color(GOLD).into();
        }
        if transfers.s3_secret.is_some() {
            return text(labels.s3_help).size(14).color(MUTED).into();
        }
        let mut body = column![
            text(labels.s3_key).size(14),
            text(labels.s3_help).size(14).color(MUTED),
            row![
                text_input("", &transfers.s3_input)
                    .secure(true)
                    .padding(9)
                    .on_input(|value| Msg::Live(Event::S3(S3Event::Input(value))))
                    .width(Fill),
                btn(labels.save_key, Some(Msg::Live(Event::S3(S3Event::Save))))
            ]
            .spacing(8)
            .align_y(Center),
        ]
        .spacing(6);
        if transfers.save_error {
            body = body.push(text(labels.vault_unavailable).color(RED));
        }
        body.into()
    }

    pub(super) fn pod_migration_view(&self, dialog: &PodMigration) -> Ui<'_> {
        let labels = self.language.labels();
        let colors = self.design.colors();
        let account = self
            .accounts
            .session
            .as_ref()
            .map_or("", |session| session.account.name.as_str());
        let (content, footer): (Ui<'_>, Ui<'_>) = match dialog.stage {
            PodStage::Loading => (text(labels.working).color(MUTED).into(), row![].into()),
            PodStage::Failed => {
                let error = dialog.error.unwrap_or(ApiError::Conflict);
                let message = self.account_error(AccountError::Api(error)).to_owned();
                (text(message).color(RED).into(), row![].into())
            }
            PodStage::StopFirst { can_stop } => {
                let mut body = column![
                    text(labels.migrate_stop_first).color(GOLD),
                    text(pod_summary(dialog.fresh.as_deref(), dialog.pod_id.as_str()))
                        .color(MUTED)
                        .size(14),
                ]
                .spacing(10);
                if !can_stop {
                    body = body.push(text(labels.stop_unavailable).color(RED).size(14));
                }
                let mut actions = row![gap()].align_y(Center).spacing(10);
                if can_stop && !self.live.busy {
                    actions = actions.push(
                        btn(
                            labels.stop_first,
                            Some(Msg::Live(Event::PodMigration(PodMigrationEvent::Stop(
                                dialog.pod_id.clone(),
                            )))),
                        )
                        .style(primary),
                    );
                }
                (body.into(), actions.into())
            }
            PodStage::Unavailable => {
                let body = column![
                    text(labels.direct_migration_unavailable).color(GOLD),
                    text(pod_summary(dialog.fresh.as_deref(), dialog.pod_id.as_str()))
                        .color(MUTED)
                        .size(14),
                ]
                .spacing(10);
                (body.into(), row![].into())
            }
            PodStage::Choose => {
                let (Some(plan), Some(offers)) = (&dialog.plan, &dialog.offers) else {
                    return self.pod_migration_shell(
                        account,
                        text(labels.invalid).color(GOLD).into(),
                        row![].into(),
                    );
                };
                let mut rows = column![].spacing(8);
                let ranked = ranked_offers(plan, offers);
                if ranked.is_empty() {
                    rows = rows.push(text(labels.empty).color(MUTED));
                }
                let mut recommended_shown = false;
                for item in &ranked {
                    let offer = &offers[item.index];
                    match item.block {
                        None => {
                            let recommended = !recommended_shown;
                            recommended_shown = true;
                            let cross = plan.needs_s3(offer);
                            let note = if cross {
                                labels.new_site
                            } else {
                                storage_label(plan, labels)
                            };
                            let mut title =
                                row![text(format!("{} × {}", offer.count, offer.name)).size(17)]
                                    .align_y(Center)
                                    .spacing(8);
                            if recommended {
                                title = title.push(badge(labels.recommended, GREEN));
                            }
                            let mut select = btn(
                                labels.select_offer,
                                Some(Msg::Live(Event::PodMigration(
                                    PodMigrationEvent::PickOffer(item.index),
                                ))),
                            );
                            if recommended {
                                select = select.style(primary);
                            }
                            rows = rows.push(
                                panel(
                                    colors,
                                    row![
                                        column![
                                            title,
                                            text(format!(
                                                "{} · {} · ${:.2}/h · {}",
                                                location_label(labels, &offer.location.id),
                                                offer.cloud,
                                                offer.hourly,
                                                stock_label(labels, offer.location.availability)
                                            ))
                                            .color(MUTED)
                                            .size(14),
                                            text(note)
                                                .color(if cross { GOLD } else { GREEN })
                                                .size(13)
                                        ]
                                        .width(Fill)
                                        .spacing(4),
                                        select
                                    ]
                                    .align_y(Center)
                                    .spacing(10),
                                )
                                .padding(10),
                            );
                        }
                        Some(block) => {
                            rows = rows.push(
                                panel(
                                    colors,
                                    row![
                                        column![
                                            text(format!("{} × {}", offer.count, offer.name))
                                                .size(17),
                                            text(format!(
                                                "{} · {} · ${:.2}/h",
                                                location_label(labels, &offer.location.id),
                                                offer.cloud,
                                                offer.hourly
                                            ))
                                            .color(MUTED)
                                            .size(14),
                                            text(offer_block_label(labels, block))
                                                .color(GOLD)
                                                .size(13)
                                        ]
                                        .width(Fill)
                                        .spacing(4),
                                        badge(labels.unavailable, MUTED)
                                    ]
                                    .align_y(Center)
                                    .spacing(10),
                                )
                                .padding(10),
                            );
                        }
                    }
                }
                let body = column![
                    text(pod_summary(dialog.fresh.as_deref(), dialog.pod_id.as_str())).color(MUTED),
                    text(labels.pod_migration_hint).color(MUTED).size(13),
                    rows
                ]
                .spacing(10);
                (body.into(), row![].into())
            }
            PodStage::Confirm => {
                let (Some(plan), Some(offer)) = (&dialog.plan, dialog.selected.as_ref()) else {
                    return self.pod_migration_shell(
                        account,
                        text(labels.invalid).color(GOLD).into(),
                        row![].into(),
                    );
                };
                let cross = plan.needs_s3(offer);
                let needs_s3 = cross && self.live.transfers.s3_secret.is_none();
                let mut body = column![
                    text(format!("Pod · {} · ${:.2}/h", plan.source, plan.max_hourly)).color(MUTED),
                    text(format!(
                        "{} × {} · {} · {} · ${:.2}/h · {}",
                        offer.count,
                        offer.name,
                        offer.cloud,
                        location_label(labels, &offer.location.id),
                        offer.hourly,
                        stock_label(labels, offer.location.availability)
                    ))
                    .color(colors.accent),
                    text(
                        labels
                            .migration_price_confirm
                            .replace("{price}", &format!("{:.2}", offer.hourly))
                            .replace("{old}", &format!("{:.2}", plan.max_hourly))
                    )
                    .size(15),
                ]
                .spacing(10);
                if offer.hourly > plan.max_hourly + 0.00001 {
                    body = body.push(text(labels.price_higher).color(GOLD).size(14));
                }
                body = body.push(
                    text(if cross {
                        labels.new_site
                    } else {
                        storage_label(plan, labels)
                    })
                    .color(if cross { GOLD } else { GREEN })
                    .size(14),
                );
                if plan.disk.is_some() {
                    body = body
                        .push(
                            checkbox(dialog.copy_disk)
                                .label(labels.local_copy)
                                .on_toggle(|value| edit(Edit::CopyDisk(value))),
                        )
                        .push(
                            text(if dialog.copy_disk {
                                labels.local_warn
                            } else {
                                labels.local_empty
                            })
                            .color(GOLD)
                            .size(14),
                        );
                }
                if cross {
                    body = body.push(container(scrollable(self.s3_key_prompt())).max_height(150));
                }
                body = body.push(text(labels.relocation_keeps_source).color(GOLD).size(14));
                let actions = row![
                    btn(
                        labels.back,
                        Some(Msg::Live(Event::PodMigration(
                            PodMigrationEvent::BackToOffers
                        )))
                    ),
                    gap(),
                    btn(
                        labels.confirm_migration,
                        (!needs_s3)
                            .then_some(Msg::Live(Event::PodMigration(PodMigrationEvent::Confirm)))
                    )
                    .style(primary)
                ]
                .align_y(Center)
                .spacing(10);
                (body.into(), actions.into())
            }
        };
        self.pod_migration_shell(account, content, footer)
    }

    fn pod_migration_shell<'a>(
        &'a self,
        account: &'a str,
        content: Ui<'a>,
        footer: Ui<'a>,
    ) -> Ui<'a> {
        let labels = self.language.labels();
        let colors = self.design.colors();
        let loading = self
            .live
            .transfers
            .pod_migration
            .as_ref()
            .is_some_and(|dialog| dialog.stage == PodStage::Loading);
        let card = column![
            row![
                text(labels.migrate_pod).size(22),
                gap(),
                btn(
                    labels.cancel,
                    (!loading && !self.live.busy).then_some(Msg::Live(Event::Cancel))
                )
            ]
            .align_y(Center)
            .spacing(10),
            text(account).size(15).color(colors.accent),
            container(scrollable(content)).max_height(360),
            footer
        ]
        .spacing(13);
        panel(colors, card)
            .padding(22)
            .width(720)
            .max_height(570)
            .into()
    }

    pub(super) fn volume_migration_view(&self, dialog: &VolumeMigration) -> Ui<'_> {
        let labels = self.language.labels();
        let colors = self.design.colors();
        let account = self
            .accounts
            .session
            .as_ref()
            .map_or("", |session| session.account.name.as_str());
        let (content, footer): (Ui<'_>, Ui<'_>) = match dialog.stage {
            VolumeDialogStage::Loading => (text(labels.working).color(MUTED).into(), row![].into()),
            VolumeDialogStage::Failed => {
                let error = dialog.error.unwrap_or(ApiError::Conflict);
                let message = self.account_error(AccountError::Api(error)).to_owned();
                (text(message).color(RED).into(), row![].into())
            }
            VolumeDialogStage::Ready => {
                let (Some(fresh), Some(centers)) =
                    (dialog.fresh.as_deref(), dialog.centers.as_deref())
                else {
                    return self.volume_migration_shell(
                        account,
                        text(labels.invalid).color(GOLD).into(),
                        row![].into(),
                    );
                };
                let Some(volume) =
                    fresh.volumes.as_ref().ok().and_then(|volumes| {
                        volumes.iter().find(|item| item.id == dialog.volume_id)
                    })
                else {
                    return self.volume_migration_shell(
                        account,
                        text(labels.volume_gone).color(GOLD).into(),
                        row![].into(),
                    );
                };
                let source_blockers = volume_blockers(volume, fresh);
                let target = dialog.selected.as_ref().and_then(|target| {
                    let center = centers.iter().find(|center| center.id == *target)?;
                    (source_blockers.is_empty()
                        && target_blockers(volume, centers, target).is_empty())
                    .then_some(center)
                });
                if let Some(center) = target {
                    let target_id = center.id.clone();
                    let new_name = format!("{}-migrated", volume.name);
                    let mut body = column![
                        text(format!(
                            "{} · {} · {} GB · {} · {}",
                            volume.name, volume.id, volume.size, volume.tier, volume.location
                        ))
                        .size(17),
                        text(format!(
                            "{}: {} · {} · {} · {} GB",
                            labels.new_volume, new_name, center.name, target_id, volume.size
                        ))
                        .color(colors.accent),
                        text(format!("{}: {}", labels.tier, volume.tier))
                            .color(MUTED)
                            .size(14),
                    ]
                    .spacing(10);
                    if let Some(cost) = center.monthly_price(&volume.tier, volume.size) {
                        body = body.push(
                            text(format!("{}: ${cost:.2}", labels.monthly)).color(colors.accent),
                        );
                    }
                    body = body.push(text(labels.volume_migration_keeps).color(GOLD).size(14));
                    body = body.push(container(scrollable(self.s3_key_prompt())).max_height(150));
                    let needs_s3 = self.live.transfers.s3_secret.is_none();
                    let actions = row![
                        btn(
                            labels.back,
                            Some(Msg::Live(Event::VolumeMigration(
                                VolumeMigrationEvent::BackToTargets
                            )))
                        ),
                        gap(),
                        btn(
                            labels.confirm_volume_migration,
                            (!needs_s3).then_some(Msg::Live(Event::VolumeMigration(
                                VolumeMigrationEvent::Confirm
                            )))
                        )
                        .style(primary)
                    ]
                    .align_y(Center)
                    .spacing(10);
                    (body.into(), actions.into())
                } else {
                    let mut body = column![
                        text(format!(
                            "{} · {} · {} GB · {} · {}",
                            volume.name, volume.id, volume.size, volume.tier, volume.location
                        ))
                        .size(17)
                    ]
                    .spacing(10);
                    if source_blockers.is_empty() {
                        body = body.push(text(labels.volume_migration_hint).color(MUTED).size(14));
                    } else {
                        for blocker in &source_blockers {
                            body = body.push(
                                text(volume_blocker_label(labels, *blocker))
                                    .color(GOLD)
                                    .size(14),
                            );
                        }
                    }
                    let mut rows = column![].spacing(8);
                    for center in centers {
                        let blockers = target_blockers(volume, centers, &center.id);
                        let unavailable = !source_blockers.is_empty() || !blockers.is_empty();
                        let mut detail = column![
                            text(format!("{} · {}", center.name, center.id)).size(17),
                            text(format!(
                                "{}: {}",
                                labels.tier,
                                center.network_volume_types.join(", ")
                            ))
                            .color(MUTED)
                            .size(14),
                        ]
                        .width(Fill)
                        .spacing(4);
                        if let Some(cost) = center.monthly_price(&volume.tier, volume.size) {
                            detail = detail.push(
                                text(format!("{}: ${cost:.2}", labels.monthly))
                                    .color(MUTED)
                                    .size(13),
                            );
                        }
                        if !blockers.is_empty() {
                            let reasons = blockers
                                .iter()
                                .map(|blocker| target_blocker_label(labels, *blocker))
                                .collect::<Vec<_>>()
                                .join(" · ");
                            detail = detail.push(text(reasons).color(GOLD).size(13));
                        } else if !source_blockers.is_empty() {
                            detail = detail.push(text(labels.unavailable).color(GOLD).size(13));
                        }
                        let trailing: Ui<'_> = if unavailable {
                            badge(labels.unavailable, MUTED)
                        } else {
                            btn(
                                labels.select_offer,
                                Some(Msg::Live(Event::VolumeMigration(
                                    VolumeMigrationEvent::PickTarget(center.id.clone()),
                                ))),
                            )
                            .into()
                        };
                        rows = rows.push(
                            panel(colors, row![detail, trailing].align_y(Center).spacing(10))
                                .padding(10),
                        );
                    }
                    if centers.is_empty() {
                        rows = rows.push(text(labels.empty).color(MUTED));
                    }
                    body = body.push(rows);
                    (body.into(), row![].into())
                }
            }
        };
        self.volume_migration_shell(account, content, footer)
    }

    fn volume_migration_shell<'a>(
        &'a self,
        account: &'a str,
        content: Ui<'a>,
        footer: Ui<'a>,
    ) -> Ui<'a> {
        let labels = self.language.labels();
        let colors = self.design.colors();
        let loading = self
            .live
            .transfers
            .volume_migration
            .as_ref()
            .is_some_and(|dialog| dialog.stage == VolumeDialogStage::Loading);
        let card = column![
            row![
                text(labels.migrate_volume).size(22),
                gap(),
                btn(
                    labels.cancel,
                    (!loading && !self.live.busy).then_some(Msg::Live(Event::Cancel))
                )
            ]
            .align_y(Center)
            .spacing(10),
            text(account).size(15).color(colors.accent),
            container(scrollable(content)).max_height(360),
            footer
        ]
        .spacing(13);
        panel(colors, card)
            .padding(22)
            .width(720)
            .max_height(570)
            .into()
    }

    pub(super) fn volume_transfer_progress(&self, id: &str) -> Option<Ui<'static>> {
        let transfer = self.live.transfers.volume_active.get(id)?;
        let stage = transfer.stage.lock().ok().map(|state| state.clone());
        let progress = transfer
            .progress
            .lock()
            .ok()
            .map(|progress| progress.clone())
            .unwrap_or_default();
        let labels = self.language.labels();
        let stage_text = match stage {
            Some(VolumeStage::Preparing) => labels.revalidating.to_owned(),
            Some(VolumeStage::Creating) => labels.creating_volumes.to_owned(),
            Some(VolumeStage::Copying) => labels.copying.to_owned(),
            Some(VolumeStage::Done { target }) => {
                format!("{}: {target}", labels.completed)
            }
            Some(VolumeStage::Failed { reason }) => self.volume_failure_text(reason),
            Some(VolumeStage::Cancelled) => labels.cancelled.to_owned(),
            None => labels.revalidating.to_owned(),
        };
        let detail = transfer_detail(labels, &stage_text, &progress);
        let card = column![
            text(detail).color(self.design.colors().accent).size(14),
            row![btn(
                labels.cancel_transfer,
                Some(Msg::Live(Event::VolumeMigration(
                    VolumeMigrationEvent::Cancel(VolumeId::from(id))
                )))
            )]
            .spacing(8)
        ]
        .spacing(8);
        Some(card.into())
    }

    pub(super) fn volume_failure_text(&self, reason: VolumeFailure) -> String {
        let labels = self.language.labels();
        match reason {
            VolumeFailure::Conflict => labels.conflict.to_owned(),
            VolumeFailure::Cancelled => labels.cancelled.to_owned(),
            VolumeFailure::Api(error) => self.account_error(AccountError::Api(error)).to_owned(),
            VolumeFailure::Transfer(error) => match error {
                TransferError::Config => labels.s3_config_error,
                TransferError::Auth => labels.s3_auth_error,
                TransferError::Network => labels.s3_network_error,
                TransferError::Conflict => labels.s3_conflict_error,
                TransferError::Cancelled => labels.cancelled,
            }
            .to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Language,
        accounts::{Event as AccountEvent, Source},
        live::{Event as Live, Tab, relocate::VolumeMigrationFailure},
    };
    use runpod_cockpit::{
        runpod::{
            Identity, Pod, Volume,
            catalog::{Center, Cloud, Location, Offer},
            migration::Plan,
            operations::Action,
        },
        vault::Secret,
    };
    use std::sync::Arc;

    fn send(app: &mut App, messages: impl IntoIterator<Item = Msg>) {
        for message in messages {
            let _ = app.update(message);
        }
    }

    fn has(app: &App, label: &str) -> bool {
        let mut ui = iced_test::Simulator::with_size(
            iced::Settings::default(),
            iced::Size::new(860., 640.),
            app.view(),
        );
        ui.find(label).is_ok()
    }

    fn click(app: &mut App, label: &'static str) {
        let mut ui = iced_test::Simulator::with_size(
            iced::Settings::default(),
            iced::Size::new(860., 640.),
            app.view(),
        );
        ui.click(label).unwrap();
        let messages: Vec<_> = ui.into_messages().collect();
        assert!(!messages.is_empty(), "No action for {label}");
        send(app, messages);
    }

    fn loaded_app(language: Language, snapshot: Arc<Snapshot>) -> App {
        let mut app = App::new();
        app.accounts.saved.clear();
        send(
            &mut app,
            [
                Msg::Account(AccountEvent::Key(Secret::new("test-credential".into()))),
                Msg::Account(AccountEvent::Check),
                Msg::Account(AccountEvent::Checked(Ok(Identity {
                    id: "test-user".into(),
                    email: "test@example.invalid".into(),
                }))),
            ],
        );
        app.change_language(language);
        send(
            &mut app,
            [
                Msg::Account(AccountEvent::Temporary),
                Msg::Account(AccountEvent::Loaded(snapshot)),
            ],
        );
        assert_eq!(
            app.accounts.session.as_ref().map(|session| session.source),
            Some(Source::Temporary)
        );
        app
    }

    fn centers() -> Vec<Center> {
        serde_json::from_value(serde_json::json!([
            {
                "id": "EU-CZ-1",
                "name": "EU Central",
                "networkVolumeTypes": ["STANDARD"],
                "networkVolumePrice": {"standardPerGbMonth": 0.08}
            },
            {
                "id": "US-KS-2",
                "name": "US Kansas",
                "networkVolumeTypes": ["STANDARD"],
                "networkVolumePrice": {"standardPerGbMonth": 0.07}
            },
            {
                "id": "XX-1",
                "name": "Unsupported S3",
                "networkVolumeTypes": ["STANDARD"],
                "networkVolumePrice": {"standardPerGbMonth": 0.05}
            }
        ]))
        .unwrap()
    }

    fn volume() -> Volume {
        serde_json::from_value(serde_json::json!({
            "id": "vol1",
            "name": "models",
            "size": 100,
            "type": "STANDARD",
            "dataCenter": "EU-CZ-1"
        }))
        .unwrap()
    }

    #[test]
    fn running_pod_direct_migrate_explains_stop_first_and_never_auto_stops() {
        let pod: Pod = serde_json::from_value(serde_json::json!({
            "id": "source",
            "name": "work",
            "cost": 0.8,
            "gpu": {"id": "gpu", "count": 1},
            "dataCenterId": "EU-CZ-1",
            "cloud": "SECURE",
            "status": "RUNNING",
            "actions": ["stop", "terminate"],
            "mounts": {"network": [{"volumeId": "vol1", "path": "/workspace"}]}
        }))
        .unwrap();
        let snapshot = Arc::new(Snapshot {
            pods: Ok(vec![pod]),
            volumes: Ok(vec![volume()]),
            balance: Ok(1.),
        });
        let mut app = loaded_app(Language::English, snapshot.clone());
        app.live.tab = Tab::Pods;
        let labels = app.language.labels();
        click(&mut app, labels.migrate_pod);
        assert!(app.live.busy);
        assert_eq!(
            app.live.transfers.pod_migration.as_ref().unwrap().stage,
            PodStage::Loading
        );
        send(
            &mut app,
            [Msg::Live(Live::PodMigration(PodMigrationEvent::Loaded {
                account: "test-user".into(),
                base: snapshot.clone(),
                pod: "source".into(),
                fresh: snapshot.clone(),
                plan: None,
                offers: Ok(Arc::new(vec![])),
            }))],
        );
        assert!(!app.live.busy);
        assert_eq!(
            app.live.transfers.pod_migration.as_ref().unwrap().stage,
            PodStage::StopFirst { can_stop: true }
        );
        assert!(has(&app, labels.migrate_stop_first));
        assert!(has(&app, labels.stop_first));
        click(&mut app, labels.stop_first);
        assert!(app.live.transfers.pod_migration.is_none());
        let form = app.live.editor.as_ref().expect("existing stop form opens");
        assert!(matches!(
            &form.draft,
            crate::live::Draft::Pod(id, Action::Stop) if id == "source"
        ));
        assert!(!app.live.transfers.busy("source"));
        let snapshot = app
            .accounts
            .session
            .as_ref()
            .unwrap()
            .snapshot
            .as_ref()
            .unwrap();
        assert_eq!(snapshot.pods.as_ref().unwrap()[0].status, "RUNNING");
    }

    #[test]
    fn stopped_pod_direct_migrate_ranks_offers_and_requires_price_confirmation() {
        let pod: Pod = serde_json::from_value(serde_json::json!({
            "id": "source",
            "name": "work",
            "cost": 0.8,
            "gpu": {"id": "gpu", "count": 1},
            "dataCenterId": "EU-CZ-1",
            "cloud": "SECURE",
            "status": "EXITED",
            "actions": ["start", "terminate"]
        }))
        .unwrap();
        let snapshot = Arc::new(Snapshot {
            pods: Ok(vec![pod.clone()]),
            volumes: Ok(vec![volume()]),
            balance: Ok(1.),
        });
        let plan = Plan::available(&pod, &snapshot).unwrap();
        let offers = vec![
            Offer {
                id: "gpu".into(),
                name: "GPU".into(),
                memory: 24,
                count: 1,
                cloud: Cloud::Secure,
                hourly: 0.8,
                location: Location {
                    id: "EU-CZ-1".into(),
                    name: "EU-CZ-1".into(),
                    availability: Stock::High,
                },
            },
            Offer {
                id: "gpu2".into(),
                name: "GPU 2".into(),
                memory: 24,
                count: 1,
                cloud: Cloud::Secure,
                hourly: 0.5,
                location: Location {
                    id: "US-KS-2".into(),
                    name: "US-KS-2".into(),
                    availability: Stock::High,
                },
            },
            Offer {
                id: "gpu".into(),
                name: "GPU".into(),
                memory: 24,
                count: 1,
                cloud: Cloud::Secure,
                hourly: 0.1,
                location: Location {
                    id: "EU-CZ-1".into(),
                    name: "EU-CZ-1".into(),
                    availability: Stock::None,
                },
            },
        ];
        let mut app = loaded_app(Language::English, snapshot.clone());
        app.live.tab = Tab::Pods;
        let labels = app.language.labels();
        click(&mut app, labels.migrate_pod);
        assert!(app.live.busy);
        send(
            &mut app,
            [Msg::Live(Live::PodMigration(PodMigrationEvent::Loaded {
                account: "test-user".into(),
                base: snapshot.clone(),
                pod: "source".into(),
                fresh: snapshot.clone(),
                plan: Some(Box::new(plan)),
                offers: Ok(Arc::new(offers)),
            }))],
        );
        assert!(!app.live.busy);
        let dialog = app.live.transfers.pod_migration.as_ref().unwrap();
        assert_eq!(dialog.stage, PodStage::Choose);
        assert!(has(&app, labels.recommended));
        assert!(has(&app, labels.migrate_pod));
        // Select the manual alternative, not the recommended offer.
        send(
            &mut app,
            [Msg::Live(Live::PodMigration(PodMigrationEvent::PickOffer(
                1,
            )))],
        );
        let dialog = app.live.transfers.pod_migration.as_ref().unwrap();
        assert_eq!(dialog.stage, PodStage::Confirm);
        assert_eq!(dialog.selected.as_ref().unwrap().id, "gpu2");
        assert!(!app.live.transfers.busy("source"));
        let expected_price = labels
            .migration_price_confirm
            .replace("{price}", "0.50")
            .replace("{old}", "0.80");
        assert!(has(&app, &expected_price));
        assert!(has(&app, labels.confirm_migration));
        click(&mut app, labels.confirm_migration);
        assert!(app.live.transfers.pod_migration.is_none());
        assert!(app.live.transfers.busy("source"));
    }

    #[test]
    fn volume_migration_lists_constraints_confirms_with_s3_and_cancels() {
        let snapshot = Arc::new(Snapshot {
            pods: Ok(vec![]),
            volumes: Ok(vec![volume()]),
            balance: Ok(1.),
        });
        let mut app = loaded_app(Language::English, snapshot.clone());
        app.live.tab = Tab::Volumes;
        let labels = app.language.labels();
        click(&mut app, labels.migrate_volume);
        assert!(app.live.busy);
        send(
            &mut app,
            [Msg::Live(Live::VolumeMigration(
                VolumeMigrationEvent::Loaded {
                    account: "test-user".into(),
                    base: snapshot.clone(),
                    volume: "vol1".into(),
                    fresh: snapshot.clone(),
                    centers: Ok(Arc::new(centers())),
                },
            ))],
        );
        assert!(!app.live.busy);
        assert_eq!(
            app.live.transfers.volume_migration.as_ref().unwrap().stage,
            VolumeDialogStage::Ready
        );
        assert!(has(&app, labels.volume_migration_hint));
        assert!(has(&app, labels.volume_same_location));
        assert!(has(&app, labels.s3_not_supported));
        assert!(has(&app, labels.migrate_volume));
        // Only the supported, different datacenter is selectable.
        send(
            &mut app,
            [Msg::Live(Live::VolumeMigration(
                VolumeMigrationEvent::PickTarget("EU-CZ-1".into()),
            ))],
        );
        assert!(
            app.live
                .transfers
                .volume_migration
                .as_ref()
                .unwrap()
                .selected
                .is_none()
        );
        send(
            &mut app,
            [Msg::Live(Live::VolumeMigration(
                VolumeMigrationEvent::PickTarget("XX-1".into()),
            ))],
        );
        assert!(
            app.live
                .transfers
                .volume_migration
                .as_ref()
                .unwrap()
                .selected
                .is_none()
        );
        send(
            &mut app,
            [Msg::Live(Live::VolumeMigration(
                VolumeMigrationEvent::PickTarget("US-KS-2".into()),
            ))],
        );
        assert_eq!(
            app.live
                .transfers
                .volume_migration
                .as_ref()
                .unwrap()
                .selected
                .as_deref(),
            Some("US-KS-2")
        );
        assert!(has(&app, labels.volume_migration_keeps));
        assert!(has(&app, labels.confirm_volume_migration));
        // Without an S3 key, confirmation is blocked and nothing is created.
        send(
            &mut app,
            [Msg::Live(Live::VolumeMigration(
                VolumeMigrationEvent::Confirm,
            ))],
        );
        assert!(matches!(
            app.live.notice,
            Some(crate::live::Notice::MissingS3)
        ));
        assert!(app.live.transfers.volume_active.is_empty());
        assert!(app.live.transfers.volume_migration.is_some());
        send(
            &mut app,
            [Msg::Live(Live::S3(S3Event::Loaded(
                "test-user".into(),
                Ok(Secret::new("s3-secret".into())),
            )))],
        );
        assert!(app.live.transfers.s3_secret.is_some());
        click(&mut app, labels.confirm_volume_migration);
        assert!(app.live.transfers.volume_migration.is_none());
        assert!(!app.live.busy);
        let transfer = app
            .live
            .transfers
            .volume_active
            .get("vol1")
            .expect("volume transfer starts");
        assert_eq!(*transfer.stage.lock().unwrap(), VolumeStage::Preparing);
        assert!(app.live.editor.is_none());
        let snapshot = app
            .accounts
            .session
            .as_ref()
            .unwrap()
            .snapshot
            .as_ref()
            .unwrap();
        assert!(snapshot.pods.as_ref().unwrap().is_empty());
        assert_eq!(snapshot.volumes.as_ref().unwrap().len(), 1);
        assert!(has(&app, labels.cancel_transfer));
        let token = transfer.cancel.clone();
        send(
            &mut app,
            [Msg::Live(Live::VolumeMigration(
                VolumeMigrationEvent::Cancel("vol1".into()),
            ))],
        );
        assert!(token.load(std::sync::atomic::Ordering::Relaxed));
        send(
            &mut app,
            [Msg::Live(Live::VolumeMigration(
                VolumeMigrationEvent::Finished(
                    "vol1".into(),
                    token,
                    Err(VolumeMigrationFailure {
                        reason: VolumeFailure::Cancelled,
                        target: Some("vol-new".into()),
                    }),
                ),
            ))],
        );
        assert!(app.live.transfers.volume_active.is_empty());
        assert!(matches!(
            &app.live.notice,
            Some(crate::live::Notice::VolumeMigrationCancelled {
                target: Some(target)
            }) if target == "vol-new"
        ));
        let snapshot = app
            .accounts
            .session
            .as_ref()
            .unwrap()
            .snapshot
            .as_ref()
            .unwrap();
        assert_eq!(snapshot.volumes.as_ref().unwrap()[0].id, "vol1");
    }

    #[test]
    fn attached_volume_migration_shows_constraint_and_does_not_touch_pods() {
        let pod: Pod = serde_json::from_value(serde_json::json!({
            "id": "source",
            "name": "work",
            "cost": 0.8,
            "gpu": {"id": "gpu", "count": 1},
            "dataCenterId": "EU-CZ-1",
            "cloud": "SECURE",
            "status": "RUNNING",
            "actions": ["stop", "terminate"],
            "mounts": {"network": [{"volumeId": "vol1", "path": "/workspace"}]}
        }))
        .unwrap();
        let snapshot = Arc::new(Snapshot {
            pods: Ok(vec![pod]),
            volumes: Ok(vec![volume()]),
            balance: Ok(1.),
        });
        let mut app = loaded_app(Language::English, snapshot.clone());
        app.live.tab = Tab::Volumes;
        let labels = app.language.labels();
        click(&mut app, labels.migrate_volume);
        send(
            &mut app,
            [Msg::Live(Live::VolumeMigration(
                VolumeMigrationEvent::Loaded {
                    account: "test-user".into(),
                    base: snapshot.clone(),
                    volume: "vol1".into(),
                    fresh: snapshot.clone(),
                    centers: Ok(Arc::new(centers())),
                },
            ))],
        );
        assert!(has(&app, labels.volume_attached_constraint));
        assert!(!has(&app, labels.select_offer));
        send(
            &mut app,
            [Msg::Live(Live::VolumeMigration(
                VolumeMigrationEvent::PickTarget("US-KS-2".into()),
            ))],
        );
        assert!(
            app.live
                .transfers
                .volume_migration
                .as_ref()
                .unwrap()
                .selected
                .is_none()
        );
        assert!(app.live.transfers.volume_active.is_empty());
        let snapshot = app
            .accounts
            .session
            .as_ref()
            .unwrap()
            .snapshot
            .as_ref()
            .unwrap();
        assert_eq!(snapshot.pods.as_ref().unwrap()[0].status, "RUNNING");
    }

    #[test]
    fn volume_attached_only_to_stopped_pod_can_migrate_without_stopping_it() {
        let pod: Pod = serde_json::from_value(serde_json::json!({
            "id": "source",
            "name": "work",
            "cost": 0.8,
            "gpu": {"id": "gpu", "count": 1},
            "dataCenterId": "EU-CZ-1",
            "cloud": "SECURE",
            "status": "EXITED",
            "actions": ["start", "terminate"],
            "mounts": {"network": [{"volumeId": "vol1", "path": "/workspace"}]}
        }))
        .unwrap();
        let snapshot = Arc::new(Snapshot {
            pods: Ok(vec![pod]),
            volumes: Ok(vec![volume()]),
            balance: Ok(1.),
        });
        let mut app = loaded_app(Language::English, snapshot.clone());
        app.live.tab = Tab::Volumes;
        let labels = app.language.labels();
        click(&mut app, labels.migrate_volume);
        send(
            &mut app,
            [Msg::Live(Live::VolumeMigration(
                VolumeMigrationEvent::Loaded {
                    account: "test-user".into(),
                    base: snapshot.clone(),
                    volume: "vol1".into(),
                    fresh: snapshot.clone(),
                    centers: Ok(Arc::new(centers())),
                },
            ))],
        );
        assert!(has(&app, labels.volume_migration_hint));
        assert!(!has(&app, labels.volume_attached_constraint));
        send(
            &mut app,
            [Msg::Live(Live::VolumeMigration(
                VolumeMigrationEvent::PickTarget("US-KS-2".into()),
            ))],
        );
        assert_eq!(
            app.live
                .transfers
                .volume_migration
                .as_ref()
                .unwrap()
                .selected
                .as_deref(),
            Some("US-KS-2")
        );
        assert!(app.live.transfers.volume_active.is_empty());
        let snapshot = app
            .accounts
            .session
            .as_ref()
            .unwrap()
            .snapshot
            .as_ref()
            .unwrap();
        assert_eq!(snapshot.pods.as_ref().unwrap()[0].status, "EXITED");
    }

    #[test]
    fn migration_translations_keep_dynamic_fields_in_all_languages() {
        for language in Language::ALL {
            let labels = language.labels();
            for (template, placeholder) in [
                (labels.migration_price_confirm, "{price}"),
                (labels.migration_price_confirm, "{old}"),
                (labels.volume_migrated, "{source}"),
                (labels.volume_migrated, "{target}"),
                (labels.volume_migration_cancelled, "{target}"),
                (labels.volume_migration_failed, "{reason}"),
                (labels.volume_migration_failed, "{target}"),
            ] {
                assert_eq!(
                    template.matches(placeholder).count(),
                    1,
                    "{language}: {template}"
                );
            }
            assert!(!labels.migrate_pod.is_empty());
            assert!(!labels.migrate_volume.is_empty());
            assert!(!labels.volume_attached_constraint.is_empty());
        }
    }
}
