//! Ways into a running pod: the SSH console, the copied SSH command and the
//! HTTP endpoints. All of them require the pod to be ready.
use super::{Notice, ssh};
use crate::{App, Msg, domain::PodId};
use iced::Task;

#[derive(Clone, Debug)]
pub(crate) enum Event {
    Shell(PodId),
    Copy(PodId),
    Identity(ssh::Identity),
    OpenEndpoint(PodId, u16),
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
                if ssh::open(user, live.identities.selected).is_err() {
                    live.notice = Some(Notice::ShellError);
                }
            }
        }
        Task::none()
    }
}
