//! Ways into a running pod: the SSH console, the copied SSH command and the
//! HTTP endpoints. All of them require the pod to be ready.
use super::{Gate, Notice, ssh};
use crate::{App, Msg, domain::PodId};
use iced::Task;

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Shell(PodId),
    Copy(PodId),
    Identity(ssh::Identity),
    OpenEndpoint(PodId, u16),
    /// No terminal could be started for the SSH console.
    ShellFailed,
}

impl Event {
    pub(super) fn gate(&self) -> Gate {
        match self {
            Self::Shell(_) | Self::Copy(_) | Self::Identity(_) | Self::OpenEndpoint(..) => {
                Gate::Request
            }
            Self::ShellFailed => Gate::Free,
        }
    }
}

fn msg(event: Event) -> Msg {
    Msg::Live(super::Event::Access(event))
}

impl App {
    pub(super) fn update_access(&mut self, event: Event) -> Task<Msg> {
        let Some(snapshot) = self
            .accounts
            .session
            .as_ref()
            .and_then(|session| session.snapshot.clone())
        else {
            return Task::none();
        };
        let live = &mut self.live;
        match event {
            Event::OpenEndpoint(id, port) => {
                let Some(url) = snapshot
                    .pods
                    .as_ref()
                    .ok()
                    .and_then(|pods| {
                        pods.iter()
                            .find(|p| p.id == id && live.ready(p) && p.http_ports().contains(&port))
                    })
                    .and_then(|_| runpod_cockpit::runpod::proxy_endpoint(id.as_str(), port))
                else {
                    return Task::none();
                };
                if open::that_detached(&url).is_err() {
                    live.notice = Some(Notice::EndpointError);
                }
            }
            Event::Identity(identity) => live.identities.selected = identity,
            Event::ShellFailed => live.notice = Some(Notice::ShellError),
            Event::Shell(ref id) | Event::Copy(ref id) => {
                let user = snapshot
                    .pods
                    .as_ref()
                    .ok()
                    .and_then(|pods| pods.iter().find(|p| p.id == *id))
                    .filter(|p| live.ready(p))
                    .and_then(|p| p.proxy_user());
                let Some(user) = user else {
                    return Task::none();
                };
                if matches!(event, Event::Copy(_)) {
                    live.notice = Some(Notice::Copied);
                    return iced::clipboard::write(live.identities.selected.clipboard(user));
                }
                // Finding a terminal that stays up can take a moment, so it
                // runs off the interface thread.
                let (user, identity) = (user.to_owned(), live.identities.selected);
                return Task::future(async move {
                    tokio::task::spawn_blocking(move || ssh::open(&user, identity))
                        .await
                        .is_ok_and(|opened| opened.is_ok())
                })
                .then(|opened| {
                    if opened {
                        Task::none()
                    } else {
                        Task::done(msg(Event::ShellFailed))
                    }
                });
            }
        }
        Task::none()
    }
}
