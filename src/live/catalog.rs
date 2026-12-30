//! GPU offers and data centers for the finder and the volume forms.
use super::{Dashboard, Filter, Finder, Gate, Notice, Tab};
use crate::{App, Msg, accounts};
use iced::Task;
use runpod_cockpit::runpod::{
    Error,
    catalog::{Center, Offer},
};
use std::{sync::Arc, time::Instant};

#[derive(Clone, Debug)]
pub(crate) enum Event {
    /// Open the finder filtered to one location.
    FindGpus(String),
    Filter(Filter),
    Offers(Result<Arc<Vec<Offer>>, Error>),
    Centers(Result<Arc<Vec<Center>>, Error>),
}

impl Event {
    pub(super) fn gate(&self) -> Gate {
        match self {
            Self::FindGpus(_) | Self::Filter(_) => Gate::Request,
            Self::Offers(_) | Self::Centers(_) => Gate::Response,
        }
    }
}

fn msg(event: Event) -> Msg {
    Msg::Live(super::Event::Catalog(event))
}

impl App {
    pub(super) fn update_catalog(&mut self, event: Event) -> Task<Msg> {
        let Some(session) = &self.accounts.session else {
            return Task::none();
        };
        let live = &mut self.live;
        match event {
            Event::FindGpus(location) => {
                live.tab = Tab::Gpus;
                live.finder = Finder {
                    search: location,
                    ..Default::default()
                };
                return live.load_catalog(session);
            }
            Event::Filter(filter) => {
                if live.finder.update(filter) {
                    return live.load_catalog(session);
                }
            }
            Event::Offers(Ok(offers)) => {
                live.finder.offers = offers;
                live.finder.updated = Some(Instant::now());
            }
            Event::Centers(Ok(centers)) => live.centers = centers,
            Event::Centers(Err(error)) | Event::Offers(Err(error)) => {
                live.notice = Some(Notice::Failure(error));
            }
        }
        Task::none()
    }
}

impl Dashboard {
    /// Load what the current tab shows: GPU offers on the finder, data
    /// centers everywhere else.
    pub(super) fn load_catalog(&mut self, session: &accounts::Session) -> Task<Msg> {
        if session.is_demo() {
            if self.tab == Tab::Gpus {
                self.finder.offers = crate::demo::offers(self.finder.cloud, self.finder.count);
                self.finder.updated = Some(Instant::now());
            } else {
                self.centers = crate::demo::centers();
            }
            self.busy = false;
            return Task::none();
        }
        let client = session.client.clone();
        self.busy = true;
        if self.tab == Tab::Gpus {
            let (cloud, count) = (self.finder.cloud, self.finder.count);
            self.finder.offers = Arc::default();
            self.finder.updated = None;
            Task::perform(
                async move { client.offers(cloud, count).await.map(Arc::new) },
                |offers| msg(Event::Offers(offers)),
            )
        } else {
            Task::perform(
                async move { client.centers().await.map(Arc::new) },
                |centers| msg(Event::Centers(centers)),
            )
        }
    }
}
