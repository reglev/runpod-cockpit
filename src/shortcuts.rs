//! Navigation only: shortcuts never submit forms or change cloud resources.
use crate::{
    App, Dialog, Language, List, Msg,
    accounts::Screen,
    live::{Event, Tab},
};
use iced::keyboard::{self, Key, Modifiers};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Shortcut {
    Navigate(Tab),
    Refresh,
}

impl Shortcut {
    const ALL: [Self; 6] = [
        Self::Navigate(Tab::Overview),
        Self::Navigate(Tab::Pods),
        Self::Navigate(Tab::Volumes),
        Self::Navigate(Tab::Gpus),
        Self::Navigate(Tab::Profiles),
        Self::Refresh,
    ];

    fn letter(self) -> &'static str {
        match self {
            Self::Navigate(Tab::Overview) => "O",
            Self::Navigate(Tab::Pods) => "P",
            Self::Navigate(Tab::Volumes) => "N",
            Self::Navigate(Tab::Gpus) => "G",
            Self::Navigate(Tab::Profiles) => "L",
            Self::Refresh => "R",
        }
    }

    pub(crate) fn label(self, language: Language) -> String {
        let modifier = if cfg!(target_os = "macos") {
            "Cmd"
        } else if language == Language::German {
            "Strg"
        } else {
            "Ctrl"
        };
        format!("{modifier}+{}", self.letter())
    }

    pub(crate) fn pressed(event: keyboard::Event) -> Option<Msg> {
        let keyboard::Event::KeyPressed {
            key: Key::Character(key),
            modifiers,
            repeat: false,
            ..
        } = event
        else {
            return None;
        };
        if modifiers != Modifiers::COMMAND {
            return None;
        }
        Self::ALL
            .into_iter()
            .find(|shortcut| key.eq_ignore_ascii_case(shortcut.letter()))
            .map(Msg::Shortcut)
    }

    pub(crate) fn action(self, app: &App) -> Option<Msg> {
        if app.accounts.busy
            || app.live.busy
            || app.live.editor.is_some()
            || app.dialog.is_some()
            || app.starting.is_some()
        {
            return None;
        }
        match (app.accounts.screen, self) {
            (Screen::Dashboard, Self::Navigate(tab)) => Some(Msg::Live(Event::Tab(tab))),
            (Screen::Dashboard, Self::Refresh) => Some(Msg::Live(Event::Refresh)),
            (Screen::Demo, Self::Navigate(Tab::Pods)) => Some(Msg::Open(Dialog::List(List::Pods))),
            (Screen::Demo, Self::Navigate(Tab::Volumes)) => {
                Some(Msg::Open(Dialog::List(List::Volumes)))
            }
            (Screen::Demo, Self::Refresh) => Some(Msg::Refresh),
            _ => None,
        }
    }
}
