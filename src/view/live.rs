//! Read-only account overview. No demo data or simulated actions are used here.
use super::{
    Ui,
    components::{badge, btn, gap, panel, primary},
};
use crate::{
    App, Msg,
    accounts::{Error, Event, Source},
    design::{GOLD, GREEN, MUTED},
};
use iced::{
    Alignment::Center,
    Fill,
    widget::{column, row, scrollable, text},
};
use runpod_cockpit::runpod::{self, Snapshot};

impl App {
    pub(super) fn live_dashboard(&self) -> Ui<'_> {
        let Some(session) = &self.accounts.session else {
            return self.account_setup();
        };
        let labels = self.language.labels();
        let mut body = column![
            self.account_header(true),
            panel(
                self.design.colors(),
                row![
                    text(&session.account.name).size(21).width(Fill),
                    badge(labels.read_only, GREEN),
                    badge(
                        match session.source {
                            Source::Temporary => labels.temporary,
                            Source::Vault => labels.vault,
                            Source::Runpodctl => "runpodctl",
                        },
                        MUTED
                    ),
                    btn(
                        if self.accounts.busy {
                            labels.working
                        } else {
                            labels.refresh
                        },
                        (!self.accounts.busy).then_some(Msg::Account(Event::Refresh))
                    )
                    .style(primary)
                ]
                .spacing(10)
                .align_y(Center)
            )
        ]
        .spacing(14);
        if let Some(snapshot) = &session.snapshot {
            body = body.push(self.live_metrics(snapshot));
            let pods = self.live_list("Pods", &snapshot.pods, |p| {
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
            let volumes = self.live_list(labels.network_volumes, &snapshot.volumes, |v| {
                (
                    v.name.clone(),
                    format!("{} GB · {}\n{}", v.size, v.location, v.id),
                )
            });
            body = body.push(row![pods, volumes].height(Fill).spacing(12));
        }
        body.padding([14, 20]).into()
    }

    fn live_metrics(&self, snapshot: &Snapshot) -> Ui<'_> {
        let labels = self.language.labels();
        let colors = self.design.colors();
        let rate = snapshot.pods.as_ref().map(|pods| {
            pods.iter()
                .filter(|p| p.status == "RUNNING")
                .map(|p| p.cost)
                .sum::<f64>()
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
        panel(
            self.design.colors(),
            column![
                row![text(title).size(20), gap(), text(count).color(MUTED)],
                scrollable(rows).height(Fill)
            ]
            .spacing(18),
        )
        .width(Fill)
        .height(Fill)
        .into()
    }
}
