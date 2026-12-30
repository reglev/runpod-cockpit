//! Account setup is separate from the demo. A checked key can either be saved
//! to the OS vault or used once until the user disconnects.
use crate::settings;
use iced::Task;
use runpod_cockpit::{
    runpod::{self, Identity, Runpod, Snapshot},
    runpodctl,
    vault::{self, Account, Secret},
};
use std::{fmt, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Screen {
    Setup,
    Dashboard,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Error {
    Config(runpodctl::Error),
    Api(runpod::Error),
    Vault(vault::Error),
    Browser,
    Mismatch,
}

// Diagnostic text only. The interface shows translated labels instead.
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(error) => write!(f, "runpodctl configuration error: {error:?}"),
            Self::Api(error) => write!(f, "Runpod API error: {error:?}"),
            Self::Vault(error) => write!(f, "credential vault error: {error:?}"),
            Self::Browser => f.write_str("the browser could not be opened"),
            Self::Mismatch => f.write_str("the saved key belongs to a different account"),
        }
    }
}

impl std::error::Error for Error {}

fn connection_preference() -> String {
    settings::load(settings::Key::Connection).unwrap_or_default()
}

#[derive(Debug, Clone, PartialEq)]
enum AutoTarget {
    Config,
    Account(Account),
}

fn auto_target(preference: &str, saved: &[Account], config: bool) -> Option<AutoTarget> {
    if preference == "runpodctl" && config {
        return Some(AutoTarget::Config);
    }
    if let Some(id) = preference.strip_prefix("account:")
        && let Some(account) = saved.iter().find(|a| a.id == id)
    {
        return Some(AutoTarget::Account(account.clone()));
    }
    if config {
        Some(AutoTarget::Config)
    } else {
        saved.first().cloned().map(AutoTarget::Account)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Source {
    Temporary,
    Vault,
    Runpodctl,
    Demo,
}

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Name(String),
    Key(Secret),
    Reveal,
    Credentials,
    Check,
    Save,
    Temporary,
    Connect(Account),
    ConnectConfig,
    Remove(Account),
    ConfirmRemoval,
    CancelRemoval,
    Refresh,
    Disconnect,
    Demo,
    Checked(Result<Identity, Error>),
    Connected(Result<(Account, Secret, Source), Error>),
    Saved(Result<Vec<Account>, vault::Error>),
    Removed(Result<Vec<Account>, vault::Error>),
    Loaded(Arc<Snapshot>),
}

#[derive(Debug, Default)]
pub(crate) struct Form {
    pub name: String,
    pub key: Secret,
    pub revealed: bool,
    pub verified: Option<Identity>,
}

pub(crate) struct Session {
    pub account: Account,
    pub source: Source,
    pub(crate) client: Runpod,
    pub snapshot: Option<Arc<Snapshot>>,
}

// The API client holds the key and is deliberately left out.
impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("account", &self.account)
            .field("source", &self.source)
            .field("snapshot", &self.snapshot)
            .finish_non_exhaustive()
    }
}

impl Session {
    pub(crate) fn is_demo(&self) -> bool {
        self.source == Source::Demo
    }
}

#[derive(Debug)]
pub(crate) struct Accounts {
    pub screen: Screen,
    pub saved: Vec<Account>,
    pub config_available: bool,
    pub form: Form,
    pub session: Option<Session>,
    pub removal: Option<Account>,
    pub busy: bool,
    pub connecting: bool,
    pub error: Option<Error>,
}

impl Accounts {
    pub(crate) fn new() -> Self {
        let saved = vault::accounts();
        let config_available = runpodctl::available();
        let accounts = saved.as_ref().map_or(&[][..], Vec::as_slice);
        // Start on the connecting screen whenever an automatic target exists,
        // so the login form is never rendered for a single startup frame.
        let connecting =
            auto_target(&connection_preference(), accounts, config_available).is_some();
        Self {
            screen: Screen::Setup,
            error: saved.as_ref().err().copied().map(Error::Vault),
            saved: saved.unwrap_or_default(),
            config_available,
            form: Form::default(),
            session: None,
            removal: None,
            busy: false,
            connecting,
        }
    }

    pub(crate) fn demo() -> Self {
        Self {
            screen: Screen::Dashboard,
            saved: Vec::new(),
            config_available: false,
            form: Form::default(),
            session: Some(crate::demo::session()),
            removal: None,
            busy: false,
            connecting: false,
            error: None,
        }
    }

    pub(crate) fn verified_account(&self) -> Option<Account> {
        let identity = self.form.verified.as_ref()?;
        let name = self.form.name.trim();
        if name.is_empty()
            || name.chars().count() > 48
            || name.chars().any(char::is_control)
            || name.contains(self.form.key.expose())
        {
            return None;
        }
        Some(Account {
            id: identity.id.clone(),
            name: name.to_owned(),
        })
    }

    /// Called once after startup. Never runs after a manual disconnect or in
    /// the demo, so switching connections stays under user control.
    pub(crate) fn auto_connect(&mut self) -> Task<Event> {
        if self.busy || self.session.is_some() || self.screen != Screen::Setup {
            self.connecting = false;
            return Task::none();
        }
        let preference = connection_preference();
        match auto_target(&preference, &self.saved, runpodctl::available()) {
            Some(AutoTarget::Config) => {
                self.form = Form::default();
                self.busy = true;
                self.connecting = true;
                Task::perform(connect_config(), Event::Connected)
            }
            Some(AutoTarget::Account(account)) => {
                self.form = Form::default();
                self.busy = true;
                self.connecting = true;
                Task::perform(connect(account), Event::Connected)
            }
            None => {
                self.connecting = false;
                Task::none()
            }
        }
    }

    fn enter(&mut self, account: Account, key: Secret, source: Source) -> Task<Event> {
        match source {
            Source::Runpodctl => settings::remember(settings::Key::Connection, "runpodctl"),
            Source::Vault => settings::remember(
                settings::Key::Connection,
                &format!("account:{}", account.id),
            ),
            Source::Temporary | Source::Demo => {}
        }
        let client = match Runpod::new(key) {
            Ok(client) => client,
            Err(error) => {
                self.error = Some(Error::Api(error));
                return Task::none();
            }
        };
        self.form = Form::default();
        self.session = Some(Session {
            account,
            source,
            client,
            snapshot: None,
        });
        self.screen = Screen::Dashboard;
        self.refresh()
    }

    fn refresh(&mut self) -> Task<Event> {
        let Some(session) = &self.session else {
            return Task::none();
        };
        if session.is_demo() {
            self.busy = false;
            return Task::none();
        }
        let client = session.client.clone();
        self.busy = true;
        Task::perform(
            async move { Arc::new(client.snapshot().await) },
            Event::Loaded,
        )
    }

    pub(crate) fn update(&mut self, event: Event) -> Task<Event> {
        // One outstanding task at a time. Input cannot change between checking a
        // key and receiving the identity associated with that exact key.
        let response = matches!(
            event,
            Event::Checked(_)
                | Event::Connected(_)
                | Event::Saved(_)
                | Event::Removed(_)
                | Event::Loaded(_)
        );
        if self.busy != response {
            return Task::none();
        }
        self.busy = false;
        self.error = None;
        match event {
            Event::Name(value) => self.form.name = value,
            Event::Key(value) => {
                self.form.key = value;
                self.form.verified = None;
            }
            Event::Reveal => self.form.revealed = !self.form.revealed,
            Event::Credentials => {
                if open::that_detached("https://console.runpod.io/user/credentials").is_err() {
                    self.error = Some(Error::Browser);
                }
            }
            Event::Check => {
                self.form.revealed = false;
                self.form.verified = None;
                let key = self.form.key.clone();
                self.busy = true;
                return Task::perform(async move { check(key).await }, Event::Checked);
            }
            Event::Checked(Ok(identity)) => {
                if self.form.name.trim().is_empty() {
                    self.form.name = self
                        .saved
                        .iter()
                        .find(|a| a.id == identity.id)
                        .map_or_else(|| identity.email.clone(), |a| a.name.clone());
                }
                self.form.verified = Some(identity);
            }
            Event::Save | Event::Temporary => {
                let Some(account) = self.verified_account() else {
                    return Task::none();
                };
                self.form.revealed = false;
                if matches!(event, Event::Temporary) {
                    return self.enter(account, self.form.key.clone(), Source::Temporary);
                }
                self.busy = true;
                return Task::perform(vault::save(account, self.form.key.clone()), Event::Saved);
            }
            Event::Saved(Ok(list)) => {
                self.saved = list;
                if let Some(account) = self.verified_account() {
                    return self.enter(account, self.form.key.clone(), Source::Vault);
                }
            }
            Event::Connect(account) => {
                self.form = Form::default();
                self.busy = true;
                return Task::perform(connect(account), Event::Connected);
            }
            Event::ConnectConfig => {
                self.form = Form::default();
                self.busy = true;
                return Task::perform(connect_config(), Event::Connected);
            }
            Event::Connected(Ok((account, key, source))) => {
                self.connecting = false;
                return self.enter(account, key, source);
            }
            Event::Connected(Err(error)) => {
                self.connecting = false;
                self.error = Some(error);
            }
            Event::Checked(Err(error)) => self.error = Some(error),
            Event::Remove(account) => {
                self.form.revealed = false;
                self.removal = Some(account);
            }
            Event::CancelRemoval => self.removal = None,
            Event::ConfirmRemoval => {
                if let Some(account) = self.removal.take() {
                    self.busy = true;
                    return Task::perform(vault::remove(account.id), Event::Removed);
                }
            }
            Event::Removed(Ok(list)) => self.saved = list,
            Event::Removed(Err(error)) | Event::Saved(Err(error)) => {
                self.error = Some(Error::Vault(error));
            }
            Event::Refresh => return self.refresh(),
            Event::Loaded(snapshot) => {
                if let Some(session) = &mut self.session {
                    session.snapshot = Some(snapshot);
                }
            }
            Event::Demo => {}
            Event::Disconnect => {
                let was_demo = self.session.as_ref().is_some_and(Session::is_demo);
                self.connecting = false;
                if !was_demo {
                    self.config_available = runpodctl::available();
                }
                self.session = None;
                self.form = Form::default();
                self.removal = None;
                self.screen = Screen::Setup;
            }
        }
        Task::none()
    }
}

async fn check(key: Secret) -> Result<Identity, Error> {
    Runpod::new(key)
        .map_err(Error::Api)?
        .identity()
        .await
        .map_err(Error::Api)
}

async fn connect_config() -> Result<(Account, Secret, Source), Error> {
    let key = runpodctl::load().await.map_err(Error::Config)?;
    let user = check(key.clone()).await?;
    let account = Account {
        id: user.id,
        name: user.email,
    };
    Ok((account, key, Source::Runpodctl))
}

async fn connect(account: Account) -> Result<(Account, Secret, Source), Error> {
    let key = vault::load(account.id.clone())
        .await
        .map_err(Error::Vault)?;
    let user = check(key.clone()).await?;
    if user.id != account.id {
        return Err(Error::Mismatch);
    }
    Ok((account, key, Source::Vault))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_output_never_contains_the_api_key() {
        let key = Secret::new("rpa_debug_canary".to_owned());
        let form = Form {
            key: key.clone(),
            ..Form::default()
        };
        let session = Session {
            account: Account {
                id: "one".into(),
                name: "One".into(),
            },
            source: Source::Temporary,
            client: Runpod::new(key).expect("client"),
            snapshot: None,
        };
        let output = format!("{form:?} {session:?}");
        assert!(output.contains("Session"));
        assert!(!output.contains("rpa_debug_canary"));
    }

    #[test]
    fn startup_uses_saved_preference_then_falls_back() {
        let a = Account {
            id: "one".into(),
            name: "One".into(),
        };
        let b = Account {
            id: "two".into(),
            name: "Two".into(),
        };
        let saved = [a.clone(), b.clone()];
        assert_eq!(
            auto_target("account:two", &saved, true),
            Some(AutoTarget::Account(b.clone()))
        );
        assert_eq!(
            auto_target("runpodctl", &saved, true),
            Some(AutoTarget::Config)
        );
        assert_eq!(
            auto_target("runpodctl", &saved, false),
            Some(AutoTarget::Account(a.clone()))
        );
        assert_eq!(
            auto_target("account:gone", &saved, true),
            Some(AutoTarget::Config)
        );
        assert_eq!(auto_target("", &saved, false), Some(AutoTarget::Account(a)));
        assert_eq!(auto_target("", &[], false), None);
    }
}
