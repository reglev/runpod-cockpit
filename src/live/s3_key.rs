//! The S3 API key that cross-site migrations use to copy volume data. It is
//! stored in the OS vault per account and never written to disk in clear.
use super::Gate;
use crate::{App, Msg, domain::AccountId};
use iced::Task;
use runpod_cockpit::vault::{self, Secret};

const VAULT_ENTRY: &str = "runpod-cockpit.s3";

#[derive(Clone)]
pub(crate) enum Event {
    Loaded(AccountId, Result<Secret, vault::Error>),
    /// The key as typed so far. Never formatted.
    Input(String),
    Save,
    Saved(AccountId, Result<(), vault::Error>),
}

// `Input` carries the key in clear on every keystroke, so it is redacted.
impl std::fmt::Debug for Event {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Loaded(account, result) => f
                .debug_tuple("Loaded")
                .field(account)
                .field(result)
                .finish(),
            Self::Input(_) => f.write_str("Input([REDACTED])"),
            Self::Save => f.write_str("Save"),
            Self::Saved(account, result) => {
                f.debug_tuple("Saved").field(account).field(result).finish()
            }
        }
    }
}

impl Event {
    pub(super) fn gate(&self) -> Gate {
        match self {
            Self::Save => Gate::Request,
            Self::Loaded(..) | Self::Input(_) | Self::Saved(..) => Gate::Free,
        }
    }
}

fn msg(event: Event) -> Msg {
    Msg::Live(super::Event::S3(event))
}

/// Read the account's key from the vault. The result arrives as
/// [`Event::Loaded`].
pub(super) fn load(account: AccountId) -> Task<Msg> {
    Task::perform(
        async move {
            let result = vault::load_named(VAULT_ENTRY, account.to_string()).await;
            Event::Loaded(account, result)
        },
        msg,
    )
}

impl App {
    pub(super) fn update_s3(&mut self, event: Event) -> Task<Msg> {
        match event {
            Event::Loaded(id, result) => {
                if self
                    .accounts
                    .session
                    .as_ref()
                    .is_none_or(|s| s.account.id != id)
                    || self.live.transfers.s3_secret.is_some()
                {
                    return Task::none();
                }
                match result {
                    Ok(secret) => {
                        self.live.transfers.s3_secret = Some(secret);
                        self.live.transfers.s3_unavailable = false;
                    }
                    Err(runpod_cockpit::vault::Error::Missing) => (),
                    Err(_) => self.live.transfers.s3_unavailable = true,
                }
                Task::none()
            }
            Event::Input(value) => {
                self.live.transfers.s3_input = value;
                Task::none()
            }
            Event::Saved(id, result) => {
                if self
                    .accounts
                    .session
                    .as_ref()
                    .is_none_or(|s| s.account.id != id)
                {
                    return Task::none();
                }
                if result.is_err() {
                    self.live.transfers.s3_secret = None;
                    self.live.transfers.save_error = true;
                }
                Task::none()
            }
            Event::Save => {
                let Some(session) = &self.accounts.session else {
                    return Task::none();
                };
                let transfers = &mut self.live.transfers;
                let key = std::mem::take(&mut transfers.s3_input);
                if key.is_empty() {
                    return Task::none();
                }
                transfers.save_error = false;
                let secret = Secret::new(key);
                transfers.s3_secret = Some(secret.clone());
                let account = AccountId::from(&session.account.id);
                Task::perform(
                    async move {
                        let result =
                            vault::save_named(VAULT_ENTRY, account.to_string(), secret).await;
                        Event::Saved(account, result)
                    },
                    msg,
                )
            }
        }
    }
}
