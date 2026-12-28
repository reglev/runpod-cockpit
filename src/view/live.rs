//! Account overview and navigation. Live actions never use demo data.
mod editor;
mod gpu;
mod images;
mod migration;
mod profiles;
mod resources;
use super::{
    Ui,
    components::{badge, clickable_panel, gap, panel, primary, shortcut_button},
};
use crate::{
    App,
    accounts::{Error, Source},
    design::{GOLD, GREEN, MUTED, RED},
    live::{Notice, Tab},
    shortcuts::Shortcut,
};
use iced::{
    Alignment::Center,
    Fill,
    widget::{center, column, container, opaque, row, scrollable, stack, text},
};
use runpod_cockpit::runpod::{self, Snapshot};

impl App {
    pub(super) fn live_dashboard(&self) -> Ui<'_> {
        let Some(session) = &self.accounts.session else {
            return self.account_setup();
        };
        let labels = self.language.labels();
        let idle = !self.accounts.busy && !self.live.busy;
        let mut body = column![
            self.account_header(true),
            panel(
                self.design.colors(),
                row![
                    text(&session.account.name).size(21).width(Fill),
                    badge(
                        if session.is_demo() { "DEMO" } else { "LIVE" },
                        if session.is_demo() { GOLD } else { GREEN }
                    ),
                    badge(
                        match session.source {
                            Source::Temporary => labels.temporary,
                            Source::Vault => labels.vault,
                            Source::Runpodctl => "runpodctl",
                            Source::Demo => "Sample data",
                        },
                        MUTED
                    ),
                    shortcut_button(
                        if !idle {
                            labels.working
                        } else {
                            labels.refresh
                        },
                        Shortcut::Refresh.label(self.language),
                        Shortcut::Refresh.action(self)
                    )
                    .style(primary)
                ]
                .spacing(10)
                .align_y(Center)
            )
        ]
        .spacing(14);
        if let Some(snapshot) = &session.snapshot {
            let mut tabs = row![].spacing(8);
            for (tab, title) in [
                (Tab::Overview, labels.overview),
                (Tab::Pods, "Pods"),
                (Tab::Volumes, labels.volumes),
                (Tab::Gpus, labels.gpu_finder),
                (Tab::Profiles, labels.profiles_tab),
            ] {
                let shortcut = Shortcut::Navigate(tab);
                let button =
                    shortcut_button(title, shortcut.label(self.language), shortcut.action(self));
                tabs = tabs.push(if tab == self.live.tab {
                    button.style(primary)
                } else {
                    button
                });
            }
            body = body.push(tabs.wrap());
            if self.live.tab != Tab::Pods && self.live.starts.pending() {
                body = body.push(shortcut_button(
                    labels.pending_starts,
                    Shortcut::Navigate(Tab::Pods).label(self.language),
                    Shortcut::Navigate(Tab::Pods).action(self),
                ));
            }
            if let Some(message) = &self.live.notice {
                let (message, ink) = match message {
                    Notice::Failure(error) => {
                        (self.account_error(Error::Api(*error)).to_owned(), GOLD)
                    }
                    Notice::Success(id) => (
                        format!("{} {}", labels.accepted, id.as_deref().unwrap_or_default()),
                        GREEN,
                    ),
                    Notice::ShellError => (labels.shell_error.to_owned(), GOLD),
                    Notice::Copied => (labels.copied.to_owned(), GREEN),
                    Notice::MissingS3 => (labels.missing_s3.to_owned(), GOLD),
                    Notice::EndpointError => (labels.endpoint_error.to_owned(), GOLD),
                    Notice::Relocated { pod, volumes } => (
                        labels.relocated.replace("{pod}", pod).replace(
                            "{volumes}",
                            &if volumes.is_empty() {
                                "—".into()
                            } else {
                                volumes.join(", ")
                            },
                        ),
                        GREEN,
                    ),
                    Notice::RelocationFailed { reason, volumes } => (
                        labels
                            .relocation_failed
                            .replace("{reason}", &format!("{reason} · {}", labels.check_pods))
                            .replace(
                                "{volumes}",
                                &if volumes.is_empty() {
                                    "—".into()
                                } else {
                                    volumes.join(", ")
                                },
                            ),
                        RED,
                    ),
                    Notice::VolumeMigrated { source, target } => (
                        labels
                            .volume_migrated
                            .replace("{source}", source)
                            .replace("{target}", target),
                        GREEN,
                    ),
                    Notice::VolumeMigrationCancelled { target } => (
                        labels
                            .volume_migration_cancelled
                            .replace("{target}", target.as_deref().unwrap_or("—")),
                        GOLD,
                    ),
                    Notice::VolumeMigrationFailed { reason, target } => (
                        labels
                            .volume_migration_failed
                            .replace("{reason}", &self.volume_failure_text(*reason))
                            .replace("{target}", target.as_deref().unwrap_or("—")),
                        RED,
                    ),
                };
                body = body.push(text(message).color(ink));
            }
            body = body.push(match self.live.tab {
                Tab::Overview => self.overview(snapshot),
                Tab::Pods => self.live_pods(snapshot),
                Tab::Volumes => self.live_volumes(snapshot),
                Tab::Gpus => self.gpu_finder(snapshot),
                Tab::Profiles => self.live_profiles(),
            });
            if let Some(dialog) = &self.live.transfers.pod_migration {
                return stack![
                    body.padding([14, 20]),
                    opaque(center(self.pod_migration_view(dialog)).style(|_| {
                        container::Style::default().background(iced::Color::BLACK.scale_alpha(0.75))
                    }))
                ]
                .into();
            }
            if let Some(dialog) = &self.live.transfers.volume_migration {
                return stack![
                    body.padding([14, 20]),
                    opaque(center(self.volume_migration_view(dialog)).style(|_| {
                        container::Style::default().background(iced::Color::BLACK.scale_alpha(0.75))
                    }))
                ]
                .into();
            }
            if let Some(form) = &self.live.editor {
                return stack![
                    body.padding([14, 20]),
                    opaque(center(self.live_editor(form, snapshot)).style(|_| {
                        container::Style::default().background(iced::Color::BLACK.scale_alpha(0.75))
                    }))
                ]
                .into();
            }
        }
        body.padding([14, 20]).into()
    }

    fn overview(&self, snapshot: &Snapshot) -> Ui<'_> {
        let labels = self.language.labels();
        let pods = self.live_list(Tab::Pods, "Pods", &snapshot.pods, |p| {
            let gpu = p
                .gpu
                .as_ref()
                .map_or_else(|| "CPU".into(), |gpu| format!("{} × {}", gpu.count, gpu.id));
            let rate = if p.status == "RUNNING" {
                format!(" · ${:.2}/h", p.cost)
            } else {
                String::new()
            };
            let status = match p.status.as_str() {
                "RUNNING" => labels.running,
                "EXITED" => labels.stopped,
                other => other,
            };
            (
                p.name.clone(),
                format!(
                    "{status} · {gpu}{rate}\n{} · {}",
                    p.id,
                    p.location.as_deref().unwrap_or("—")
                ),
            )
        });
        let volumes = self.live_list(
            Tab::Volumes,
            labels.network_volumes,
            &snapshot.volumes,
            |v| {
                (
                    v.name.clone(),
                    format!("{} GB · {}\n{}", v.size, v.location, v.id),
                )
            },
        );
        column![
            self.live_metrics(snapshot),
            row![pods, volumes].height(Fill).spacing(12)
        ]
        .spacing(12)
        .into()
    }

    fn live_metrics(&self, snapshot: &Snapshot) -> Ui<'_> {
        let labels = self.language.labels();
        let colors = self.design.colors();
        let rate = snapshot.pods.as_ref().map(|pods| {
            pods.iter()
                .filter(|p| p.status == "RUNNING")
                .fold(0.0, |total, pod| total + pod.cost)
        });
        let mut cards = row![].spacing(10);
        for (label, value) in [
            (labels.balance, snapshot.balance.as_ref().copied()),
            (labels.compute_rate, rate),
        ] {
            let amount = match value {
                Ok(amount) => text(format!("${amount:.2}")).size(24).color(colors.accent),
                Err(error) => text(self.account_error(Error::Api(*error))).color(GOLD),
            };
            cards = cards.push(
                panel(colors, column![text(label).color(MUTED), amount].spacing(5)).width(Fill),
            );
        }
        cards.into()
    }

    fn live_list<T>(
        &self,
        tab: Tab,
        title: &'static str,
        items: &Result<Vec<T>, runpod::Error>,
        describe: impl Fn(&T) -> (String, String),
    ) -> Ui<'_> {
        let mut rows = column![].spacing(14);
        match items {
            Err(error) => {
                rows = rows.push(text(self.account_error(Error::Api(*error))).color(GOLD))
            }
            Ok(items) if items.is_empty() => {
                rows = rows.push(text(self.language.labels().empty).color(MUTED))
            }
            Ok(items) => {
                for item in items {
                    let (name, detail) = describe(item);
                    rows = rows.push(
                        column![text(name).size(18), text(detail).size(14).color(MUTED)].spacing(5),
                    );
                }
            }
        }
        let count = items
            .as_ref()
            .map_or(String::new(), |items| items.len().to_string());
        let shortcut = Shortcut::Navigate(tab);
        let colors = self.design.colors();
        clickable_panel(
            colors,
            column![
                row![
                    text(title).size(20),
                    text(count).size(16).color(MUTED),
                    gap(),
                    text(shortcut.label(self.language)).size(12).color(MUTED),
                    text("→").size(22).color(colors.accent)
                ]
                .align_y(Center)
                .spacing(10),
                scrollable(rows.width(Fill)).height(Fill).width(Fill)
            ]
            .spacing(18)
            .height(Fill),
            shortcut.action(self),
        )
        .width(Fill)
        .height(Fill)
        .into()
    }
}
