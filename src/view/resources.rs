//! Pod and volume lists, multi-selection and available actions.
use super::{
    Ui,
    components::{btn, danger, gap, panel, primary},
};
use crate::{
    App, Dialog, List, Msg, Op,
    design::{GOLD, GREEN, MUTED},
};
use iced::{
    Alignment::Center,
    Fill,
    widget::{checkbox, column, row, scrollable, text},
};

impl App {
    fn resource_rows(&self, list: List) -> Ui<'_> {
        let labels = self.language.labels();
        let pods = list == List::Pods;
        let ids = self.indices(list);
        let mut items = column![].spacing(8);
        if ids.is_empty() {
            items = items.push(text(labels.empty));
        }
        for i in ids {
            let (title, desc, state, ink) = if pods {
                let p = &self.data.profiles[i];
                (
                    p.name.as_str(),
                    format!("{}   ·   {}   ·   ${:.2}/h", p.engine, p.gpu, p.hourly),
                    labels.pod_state(p.pod).into(),
                    if p.pod.active() { GREEN } else { MUTED },
                )
            } else {
                let v = &self.data.volumes[i];
                let Some(gb) = v.gb else { continue };
                let names = self
                    .data
                    .profiles
                    .iter()
                    .filter(|p| p.volume == i)
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                (
                    v.name,
                    format!("{}   ·   {names}", v.dc),
                    format!("{gb} GB"),
                    self.design.colors().accent,
                )
            };
            let card = panel(
                self.design.colors(),
                row![
                    checkbox(self.selected.contains(&i)).on_toggle(move |on| Msg::Toggle(i, on)),
                    column![text(title).size(17), text(desc).size(14).color(MUTED)]
                        .width(Fill)
                        .spacing(4),
                    text(state).color(ink)
                ]
                .align_y(Center)
                .spacing(14),
            );
            items = if pods {
                let accent = self.design.colors().accent;
                let highlight = iced::widget::container(iced::widget::space())
                    .width(Fill)
                    .height(Fill)
                    .style(move |_| {
                        iced::widget::container::Style::default()
                            .background(accent.scale_alpha(0.06))
                            .border(iced::border::rounded(12).width(2).color(accent))
                    });
                items.push(
                    iced::widget::mouse_area(iced::widget::hover(card, highlight))
                        .interaction(iced::mouse::Interaction::Pointer)
                        .on_double_click(Msg::ShowProfile(i)),
                )
            } else {
                items.push(card)
            };
        }
        scrollable(items).height(275).into()
    }

    pub(super) fn list(&self, list: List) -> Ui<'_> {
        let labels = self.language.labels();
        let pods = list == List::Pods;
        let mut body = column![
            self.resource_rows(list),
            row![
                btn(labels.select_all, Some(Msg::All(true))),
                btn(labels.deselect, Some(Msg::All(false))),
                gap(),
                text(if pods { labels.double_click } else { "" })
                    .size(14)
                    .color(MUTED),
                btn(labels.refresh, Some(Msg::Refresh))
            ]
            .align_y(Center)
            .spacing(8)
        ]
        .spacing(12);
        let one = self
            .selected
            .first()
            .copied()
            .filter(|_| self.selected.len() == 1);
        let confirm = |op| {
            self.data
                .permits(op, &self.selected)
                .then_some(Msg::Open(Dialog::Confirm(op)))
        };
        if pods {
            body = body.push(
                row![
                    btn(labels.start, confirm(Op::Start)).style(primary),
                    btn(labels.stop, confirm(Op::Stop)),
                    btn(labels.restart, confirm(Op::Restart)),
                    btn(labels.logs, one.map(|i| Msg::Open(Dialog::Logs(i)))),
                    btn(
                        if self.copied {
                            labels.copied
                        } else {
                            labels.copy_ssh
                        },
                        one.map(Msg::CopySsh)
                    ),
                    gap(),
                    btn(labels.delete, confirm(Op::Delete)).style(danger)
                ]
                .spacing(7),
            );
        } else {
            let delete = confirm(Op::DeleteVolumes);
            let busy = !self.selected.is_empty() && delete.is_none();
            body = body.push(
                row![
                    btn(labels.expand, one.map(|i| Msg::Open(Dialog::Resize(i)))).style(primary),
                    gap(),
                    text(if busy { labels.busy } else { "" }).color(GOLD),
                    btn(labels.delete, delete).style(danger)
                ]
                .align_y(Center)
                .spacing(10),
            );
        }
        body.into()
    }
}
