//! Account setup and local credential management. Saved tokens are never displayed.
use super::{
    Ui,
    components::{badge, btn, danger, gap, panel, primary},
};
use crate::{
    App, Msg,
    accounts::{Error, Event},
    design::{Activity, Art, GOLD, GREEN, MUTED, RED},
};
use iced::{
    Alignment::Center,
    Fill,
    widget::{canvas, column, container, image, row, scrollable, text, text_input},
};
use runpod_cockpit::{
    runpod,
    vault::{self, Secret},
};

impl App {
    pub(super) fn account_header(&self, live: bool) -> Ui<'_> {
        let labels = self.language.labels();
        let activity = if self.accounts.busy || self.live.busy {
            Activity::Starting
        } else if self.accounts.screen == crate::accounts::Screen::Dashboard
            && self.live.tab == crate::live::Tab::Profiles
        {
            self.live.profiles.activity()
        } else if live || self.accounts.form.verified.is_some() {
            Activity::Ready
        } else {
            Activity::Idle
        };
        row![
            image(self.icon.clone()).width(44).height(44),
            column![
                text("Runpod Cockpit").size(26),
                text(format!("v{}", crate::VERSION)).size(13).color(MUTED)
            ],
            canvas(Art::Banner(self.design, self.phase, activity))
                .width(Fill)
                .height(58),
            btn(
                if live { labels.disconnect } else { labels.demo },
                (!self.accounts.busy && !self.live.busy).then_some(Msg::Account(if live {
                    Event::Disconnect
                } else {
                    Event::Demo
                }))
            ),
            self.preferences()
        ]
        .spacing(12)
        .align_y(Center)
        .into()
    }

    pub(super) fn account_connecting(&self) -> Ui<'_> {
        let labels = self.language.labels();
        let colors = self.design.colors();
        let body = container(
            panel(
                colors,
                column![
                    text(labels.connecting_account).size(22),
                    text(labels.working).color(MUTED)
                ]
                .spacing(8),
            )
            .padding(24)
            .max_width(460),
        )
        .center_x(Fill)
        .center_y(Fill);
        column![self.account_header(false), body]
            .padding([14, 20])
            .spacing(12)
            .into()
    }

    pub(super) fn account_setup(&self) -> Ui<'_> {
        let labels = self.language.labels();
        let c = self.design.colors();
        let accounts = &self.accounts;
        let idle = !accounts.busy;
        let mut body = column![].spacing(14);
        if let Some(account) = &accounts.removal {
            body = body.push(
                panel(
                    c,
                    column![
                        text(&account.name).size(22),
                        text(labels.remove_prompt),
                        row![
                            btn(labels.cancel, Some(Msg::Account(Event::CancelRemoval))),
                            gap(),
                            btn(
                                labels.remove_local,
                                Some(Msg::Account(Event::ConfirmRemoval))
                            )
                            .style(danger)
                        ]
                        .spacing(10)
                    ]
                    .spacing(18),
                )
                .padding(24),
            );
        } else {
            if accounts.config_available {
                body = body.push(
                    panel(
                        c,
                        row![
                            column![
                                text("runpodctl").size(19),
                                text("~/.runpod/config.toml").size(14).color(MUTED)
                            ]
                            .spacing(4),
                            gap(),
                            badge(labels.temporary, MUTED),
                            btn(
                                labels.connect,
                                idle.then_some(Msg::Account(Event::ConnectConfig))
                            )
                            .style(primary)
                        ]
                        .spacing(12)
                        .align_y(Center),
                    )
                    .padding(18),
                );
            }
            if !accounts.saved.is_empty() {
                let mut saved = column![text(labels.saved_accounts).size(19)].spacing(10);
                for account in &accounts.saved {
                    saved = saved.push(
                        row![
                            text(&account.name).width(Fill),
                            btn(
                                labels.connect,
                                idle.then(|| Msg::Account(Event::Connect(account.clone())))
                            )
                            .style(primary),
                            btn(
                                labels.remove_local,
                                idle.then(|| Msg::Account(Event::Remove(account.clone())))
                            )
                            .style(danger)
                        ]
                        .spacing(10)
                        .align_y(Center),
                    );
                }
                body = body.push(
                    panel(c, scrollable(saved).height(iced::Length::Shrink))
                        .max_height(175)
                        .padding(18),
                );
            }
            body = body.push(self.connection_form());
        }
        let content = container(body).max_width(780).width(Fill).padding([12, 0]);
        column![
            self.account_header(false),
            scrollable(container(content).center_x(Fill)).height(Fill)
        ]
        .padding([14, 20])
        .spacing(12)
        .into()
    }

    fn connection_form(&self) -> Ui<'_> {
        let labels = self.language.labels();
        let accounts = &self.accounts;
        let form = &accounts.form;
        let idle = !accounts.busy;
        let check = (idle && !form.key.expose().is_empty()).then_some(Msg::Account(Event::Check));
        let mut body = column![
            text(labels.welcome).size(26),
            text(labels.intro).color(MUTED),
            column![
                text(labels.account_name).size(14),
                text_input(labels.name_hint, &form.name)
                    .padding(11)
                    .on_input_maybe(idle.then_some(|s| Msg::Account(Event::Name(s))))
            ]
            .spacing(6),
            column![
                row![
                    text(labels.api_key).size(14),
                    gap(),
                    btn(
                        labels.create_key,
                        idle.then_some(Msg::Account(Event::Credentials))
                    )
                    .padding([4, 9])
                ]
                .align_y(Center),
                row![
                    text_input("", form.key.expose())
                        .secure(!form.revealed)
                        .padding(11)
                        .on_input_maybe(
                            idle.then_some(|s| Msg::Account(Event::Key(Secret::new(s))))
                        )
                        .on_submit_maybe(check.clone()),
                    btn(
                        if form.revealed {
                            labels.hide
                        } else {
                            labels.show
                        },
                        idle.then_some(Msg::Account(Event::Reveal))
                    )
                ]
                .align_y(Center)
                .spacing(9)
            ]
            .spacing(6),
            text(labels.vault_hint).size(15).color(MUTED)
        ]
        .spacing(16);
        if let Some(user) = &form.verified {
            body = body.push(
                row![badge(labels.verified, GREEN), text(&user.email)]
                    .align_y(Center)
                    .spacing(10),
            );
        }
        if let Some(error) = accounts.error {
            body = body.push(text(self.account_error(error)).color(RED));
        }
        if accounts.busy {
            body = body.push(text(labels.working).color(GOLD));
        }
        if let Some(account) = accounts.verified_account() {
            let replace = accounts.saved.iter().any(|a| a.id == account.id);
            body = body.push(
                row![
                    gap(),
                    btn(
                        labels.temporary,
                        idle.then_some(Msg::Account(Event::Temporary))
                    ),
                    btn(
                        if replace {
                            labels.replace_connect
                        } else {
                            labels.save_connect
                        },
                        idle.then_some(Msg::Account(Event::Save))
                    )
                    .style(primary)
                ]
                .spacing(10),
            );
        } else if form.verified.is_some() {
            body = body.push(text(labels.name_error).color(GOLD));
        } else {
            body = body.push(row![gap(), btn(labels.verify, check).style(primary)]);
        }
        panel(self.design.colors(), body)
            .padding(24)
            .width(Fill)
            .into()
    }

    pub(super) fn account_error(&self, error: Error) -> &'static str {
        let labels = self.language.labels();
        match error {
            Error::Api(runpod::Error::Conflict) => labels.conflict,
            Error::Api(runpod::Error::Rejected) => labels.rejected,
            Error::Api(runpod::Error::UnknownOutcome) => labels.uncertain,
            Error::Config(runpod_cockpit::runpodctl::Error::Unreadable) => labels.config_unreadable,
            Error::Config(runpod_cockpit::runpodctl::Error::Invalid) => labels.config_invalid,
            Error::Api(runpod::Error::Authentication) => labels.auth_error,
            Error::Api(runpod::Error::Forbidden) => labels.forbidden,
            Error::Api(runpod::Error::RateLimited) => labels.limited,
            Error::Api(runpod::Error::Network) => labels.unreachable,
            Error::Api(runpod::Error::InvalidResponse) => labels.invalid_response,
            Error::Vault(vault::Error::Missing) => labels.key_missing,
            Error::Vault(vault::Error::Index) => labels.index_error,
            Error::Vault(vault::Error::Unavailable) => labels.vault_unavailable,
            Error::Browser => labels.browser_error,
            Error::Mismatch => labels.mismatch,
        }
    }
}
