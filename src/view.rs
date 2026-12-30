//! Main window. `view` assembles the visible sections from top to bottom.
mod accounts;
mod components;
mod dialogs;
mod live;
mod resources;
mod status;

use crate::{
    App, Console, Design, Dialog, GROUPS, Language, List, Msg, Op, Pod,
    accounts::{Event, Screen},
    design::{self, Art, GOLD, INK, MUTED, RED},
};
use components::{badge, btn, danger, gap, panel, primary};
use iced::{
    Alignment::Center,
    Color, Element, Fill, FillPortion, Font, border, color,
    widget::{
        canvas, center, checkbox, column, container, image as picture, opaque, pick_list, row,
        stack, text, text_editor, text_input,
    },
};
use status::Banner;

type Ui<'a> = Element<'a, Msg>;

impl App {
    pub(crate) fn view(&self) -> Ui<'_> {
        match self.accounts.screen {
            Screen::Setup => {
                return if self.accounts.connecting {
                    self.account_connecting()
                } else {
                    self.account_setup()
                };
            }
            Screen::Dashboard => return self.live_dashboard(),
            Screen::Demo => (),
        }
        let banner = self.banner();
        let body = column![
            self.header(banner.activity),
            self.metrics(),
            self.controls(banner),
            row![self.console(Console::Status), self.console(Console::Log)]
                .spacing(12)
                .height(Fill)
        ]
        .spacing(12)
        .padding([14, 20]);
        if let Some(dialog) = self.dialog {
            stack![
                body,
                opaque(center(self.dialog_view(dialog)).style(|_| {
                    container::Style::default().background(Color::BLACK.scale_alpha(0.68))
                }))
            ]
            .into()
        } else {
            body.into()
        }
    }

    fn header(&self, activity: design::Activity) -> Ui<'_> {
        let labels = self.language.labels();
        let idle = self.starting.is_none();
        let header = row![
            picture(self.icon.clone()).width(44).height(44),
            column![
                text("Runpod Cockpit").size(22),
                text(format!("v{}", crate::VERSION)).size(13).color(MUTED)
            ],
            badge("DEMO", GOLD),
            canvas(Art::Banner(self.design, self.phase, activity))
                .width(Fill)
                .height(58),
            btn("Pods", idle.then_some(Msg::Open(Dialog::List(List::Pods)))),
            btn(
                labels.volumes,
                idle.then_some(Msg::Open(Dialog::List(List::Volumes)))
            ),
            btn(
                labels.accounts,
                idle.then_some(Msg::Account(Event::Disconnect))
            ),
            self.preferences()
        ]
        .align_y(Center)
        .spacing(7);
        header.into()
    }

    fn preferences(&self) -> Ui<'_> {
        let labels = self.language.labels();
        row![
            iced::widget::tooltip(
                pick_list(
                    Design::ALL.map(|d| labels.theme_choice(d)),
                    Some(labels.theme_choice(self.design)),
                    |choice| Msg::Theme(choice.value)
                )
                .padding(8),
                text(labels.theme),
                iced::widget::tooltip::Position::Bottom
            ),
            pick_list(Language::ALL, Some(self.language), Msg::Language).padding(8)
        ]
        .align_y(Center)
        .spacing(9)
        .into()
    }

    fn metrics(&self) -> Ui<'_> {
        let labels = self.language.labels();
        let c = self.design.colors();
        let compact = self.design == Design::Darkmode;
        let titles = if compact {
            [labels.balance, labels.pod_cost, labels.hourly, labels.limit]
        } else {
            [
                labels.balance,
                labels.active_cost,
                labels.hourly_cost,
                labels.spend_limit,
            ]
        };
        let mut metrics = row![].spacing(if compact { 2 } else { 10 });
        for (i, value) in self.data.metrics().iter().enumerate() {
            let name = text(titles[i]).size(14).color(MUTED);
            let amount = text(format!("${value:.2}"))
                .size(if compact { 19 } else { 25 })
                .color(if i == 0 { c.accent } else { INK });
            let body = if compact {
                row![name, gap(), amount]
            } else {
                row![
                    column![name, amount].spacing(4).width(Fill),
                    canvas(Art::Metric(i, c)).height(40).width(40)
                ]
            };
            metrics = metrics.push(panel(c, body.align_y(Center)).width(Fill));
        }
        metrics.into()
    }

    fn selectors(&self) -> Ui<'_> {
        let labels = self.language.labels();
        let p = self.data.profile();
        let c = self.design.colors();
        let names = self
            .data
            .profiles
            .iter()
            .filter(|q| q.group == p.group)
            .map(|q| q.name.clone())
            .collect::<Vec<_>>();
        let selectors = row![
            column![
                text(labels.group).size(14).color(MUTED),
                pick_list(
                    GROUPS.map(|group| labels.group_choice(group)),
                    Some(labels.group_choice(p.group)),
                    |choice| Msg::Group(choice.value)
                )
                .width(Fill)
                .padding(8)
            ]
            .spacing(5)
            .width(170),
            column![
                text(labels.profile).size(14).color(MUTED),
                pick_list(names, Some(p.name.clone()), Msg::Profile)
                    .width(Fill)
                    .padding(8)
            ]
            .spacing(5)
            .width(Fill),
            container(badge(p.engine, c.accent)).padding([6, 0]),
            btn(labels.rename, Some(Msg::Open(Dialog::Rename))),
            btn(labels.reload, Some(Msg::Refresh))
        ]
        .align_y(iced::Alignment::End)
        .spacing(10);
        selectors.into()
    }

    fn controls(&self, banner: Banner) -> Ui<'_> {
        let labels = self.language.labels();
        let p = self.data.profile();
        let v = &self.data.volumes[p.volume];
        let idle = self.starting.is_none();
        let valid_delay = self.valid_delay();
        let actions = row![
            btn(
                if p.pod.active() {
                    labels.already_running
                } else {
                    labels.start
                },
                self.can_start().then_some(Msg::Start)
            )
            .style(primary),
            btn(labels.status, idle.then_some(Msg::Refresh)),
            btn(
                labels.remove_pod,
                (idle && p.pod != Pod::Missing).then_some(Msg::Open(Dialog::Confirm(Op::Delete)))
            )
            .style(danger),
            gap(),
            btn(labels.cancel, (!idle).then_some(Msg::Cancel))
        ]
        .spacing(9);
        let options = row![
            checkbox(self.options.retry)
                .label(labels.retry)
                .on_toggle(Msg::Retry),
            text_input("30", &self.options.delay)
                .on_input_maybe(self.options.retry.then_some(Msg::Delay))
                .width(70),
            text(if valid_delay {
                labels.seconds
            } else {
                "5–3600 s"
            })
            .color(if valid_delay { MUTED } else { RED }),
            gap(),
            checkbox(self.options.auto)
                .label(labels.auto)
                .on_toggle(Msg::Auto)
        ]
        .align_y(Center)
        .spacing(9);
        let controls = panel(
            self.design.colors(),
            column![
                self.selectors(),
                text(format!(
                    "{}    /    {}    /    {}    /    {}",
                    p.gpu,
                    v.name,
                    v.gb.map_or(labels.removed.into(), |gb| format!("{gb} GB")),
                    v.dc
                ))
                .color(MUTED)
                .size(15),
                self.status_bar(banner),
                actions,
                options
            ]
            .spacing(11),
        );
        controls.into()
    }

    fn console(&self, console: Console) -> Ui<'_> {
        let labels = self.language.labels();
        let log = console == Console::Log;
        let c = self.design.colors();
        let (share, bg, ink) = match self.design {
            Design::Aurora => (4, c.panel, INK),
            Design::Darkmode => (3, c.bg, color!(0xd7e1d4)),
            Design::Paper => (
                5,
                if log { Color::WHITE } else { color!(0xe5ebf0) },
                color!(0x142230),
            ),
        };
        let (title, label, msg, content) = if log {
            (labels.log, labels.clear, Msg::Clear, &self.log)
        } else {
            (
                labels.system,
                labels.commands,
                Msg::Open(Dialog::Commands),
                &self.status,
            )
        };
        let editor = text_editor(content)
            .font(Font::MONOSPACE)
            .size(14)
            .padding(9)
            .height(Fill)
            .on_action(move |a| Msg::Console(console, a))
            .style(move |_, _| text_editor::Style {
                background: bg.into(),
                value: ink,
                placeholder: MUTED,
                border: border::rounded(6),
                selection: c.secondary.scale_alpha(0.4),
            });
        panel(
            c,
            column![
                row![
                    text(title).size(18),
                    gap(),
                    btn(label, Some(msg)).padding([5, 10])
                ]
                .align_y(Center),
                editor
            ]
            .spacing(9),
        )
        .height(Fill)
        .width(FillPortion(if log { 10 - share } else { share }))
        .into()
    }
}
