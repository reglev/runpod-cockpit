//! Main window. `view` assembles the visible sections from top to bottom.
mod accounts;
mod components;
mod live;

use crate::{
    App, Msg,
    accounts::Screen,
    design::{Art, MUTED},
};
use components::btn;
use iced::{
    Alignment::Center,
    Element, Fill,
    widget::{canvas, image, row, text},
};

type Ui<'a> = Element<'a, Msg>;

impl App {
    pub(crate) fn view(&self) -> Ui<'_> {
        match self.accounts.screen {
            Screen::Setup => {
                if self.accounts.connecting {
                    self.account_connecting()
                } else {
                    self.account_setup()
                }
            }
            Screen::Dashboard => self.live_dashboard(),
        }
    }

    fn preferences(&self) -> Ui<'_> {
        let labels = self.language.labels();
        row![
            iced::widget::tooltip(
                iced::widget::pick_list(
                    crate::Design::ALL.map(|d| labels.theme_choice(d)),
                    Some(labels.theme_choice(self.design)),
                    |choice| Msg::Theme(choice.value)
                )
                .padding(8),
                text(labels.theme),
                iced::widget::tooltip::Position::Bottom
            ),
            iced::widget::pick_list(crate::Language::ALL, Some(self.language), Msg::Language)
                .padding(8)
        ]
        .align_y(Center)
        .spacing(9)
        .into()
    }

    pub(super) fn account_header(&self, live: bool) -> Ui<'_> {
        let labels = self.language.labels();
        let activity = self.account_activity(live);
        row![
            image(self.icon.clone()).width(44).height(44),
            iced::widget::column![
                text("Runpod Cockpit").size(26),
                text(format!("v{}", crate::VERSION)).size(13).color(MUTED)
            ],
            canvas(Art::Banner(self.design, self.phase, activity))
                .width(Fill)
                .height(58),
            btn(
                if live { labels.disconnect } else { labels.demo },
                (!self.accounts.busy && !self.live.busy).then_some(Msg::Account(if live {
                    crate::accounts::Event::Disconnect
                } else {
                    crate::accounts::Event::Demo
                }))
            ),
            self.preferences()
        ]
        .spacing(12)
        .align_y(Center)
        .into()
    }
}
