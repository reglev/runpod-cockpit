//! Dialog layout, input forms, confirmations and detail views.
use super::{
    Ui,
    components::{badge, btn, danger, gap, panel, primary},
};
use crate::{
    App, Dialog, List, Msg, Op,
    design::{GOLD, MUTED},
};
use iced::{
    Alignment::Center,
    Font,
    widget::{column, row, text, text_input},
};

impl App {
    pub(super) fn dialog_view(&self, d: Dialog) -> Ui<'_> {
        let labels = self.language.labels();
        let c = self.design.colors();
        let close = btn(labels.close, Some(Msg::Close));
        let (title, body): (&str, Ui) = match d {
            Dialog::List(l) => (
                if l == List::Pods {
                    "Pods"
                } else {
                    labels.network_volumes
                },
                self.list(l),
            ),
            Dialog::Rename => (
                labels.rename_profile,
                self.input_form(labels.name_help.into(), self.data.valid_name(&self.input)),
            ),
            Dialog::Resize(id) => (labels.grow_volume, self.resize_form(id)),
            Dialog::Confirm(op) => self.confirmation(op),
            Dialog::FinalVolumeDeletion => self.confirmation(Op::DeleteVolumes),
            Dialog::Commands => (
                labels.commands,
                text(format!(
                    "{} {}\n\nup.sh --conf {}\nstatus.sh --conf {}\ndown.sh --conf {}",
                    labels.example,
                    labels.group_choice(self.data.profile().group),
                    self.data.profile().name,
                    self.data.profile().name,
                    self.data.profile().name
                ))
                .font(Font::MONOSPACE)
                .into(),
            ),
            Dialog::Logs(i) => {
                let p = &self.data.profiles[i];
                (
                    labels.pod_logs,
                    text(format!(
                        "[Demo] {} · {}\n[GPU] {}\n[{}] {}",
                        p.name,
                        p.engine,
                        p.gpu,
                        labels.status,
                        labels.pod_state(p.pod)
                    ))
                    .font(Font::MONOSPACE)
                    .into(),
                )
            }
        };
        panel(
            c,
            column![
                row![text(title).size(23), badge("DEMO", GOLD), gap(), close]
                    .align_y(Center)
                    .spacing(10),
                body
            ]
            .spacing(20),
        )
        .padding(22)
        .width(if matches!(d, Dialog::List(_)) {
            790
        } else {
            510
        })
        .into()
    }

    fn resize_form(&self, id: usize) -> Ui<'_> {
        let labels = self.language.labels();
        let Some(current) = self.data.volumes.get(id).and_then(|v| v.gb) else {
            return text(labels.volume_gone).into();
        };
        let cost = self.data.resize_cost(id, &self.input);
        let help = match cost {
            Some((_, price)) => labels
                .extra_price
                .replace("{price}", &format!("{price:.2}")),
            None => labels.size_help.replace("{size}", &current.to_string()),
        };
        self.input_form(help, cost.is_some())
    }

    fn input_form(&self, help: String, valid: bool) -> Ui<'_> {
        let labels = self.language.labels();
        column![
            text_input("", &self.input)
                .on_input(Msg::Input)
                .on_submit_maybe(valid.then_some(Msg::Apply))
                .padding(10),
            text(help).color(MUTED),
            row![
                gap(),
                btn(labels.apply, valid.then_some(Msg::Apply)).style(primary)
            ]
        ]
        .spacing(14)
        .into()
    }

    fn confirmation(&self, op: Op) -> (&'static str, Ui<'_>) {
        let labels = self.language.labels();
        let second = self.dialog == Some(Dialog::FinalVolumeDeletion);
        let names = if op == Op::Switch {
            labels
                .switch_question
                .replace("{name}", &self.data.profile().name)
        } else {
            self.selected
                .iter()
                .map(|&i| {
                    if op == Op::DeleteVolumes {
                        self.data.volumes[i].name
                    } else {
                        &self.data.profiles[i].name
                    }
                })
                .collect::<Vec<&str>>()
                .join(", ")
        };
        let destructive = matches!(op, Op::Delete | Op::DeleteVolumes);
        (
            if second {
                labels.delete_question
            } else {
                labels.operation(op)
            },
            column![
                text(names).size(18),
                text(labels.demo_only).color(MUTED),
                row![
                    gap(),
                    btn(
                        if second {
                            labels.delete_final
                        } else {
                            labels.confirm
                        },
                        Some(Msg::Confirm)
                    )
                    .style(if destructive { danger } else { primary })
                ]
            ]
            .spacing(18)
            .into(),
        )
    }
}
