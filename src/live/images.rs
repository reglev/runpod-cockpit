//! Keep the catalog cache scoped to the current Runpod session.
use super::{Dashboard, Event};
use crate::{Msg, accounts::Session};
use iced::Task;
use runpod_cockpit::runpod::{Error, images::Template};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub(crate) enum ImageEvent {
    Browse,
    Search(String),
    Community(bool),
    Refresh,
    Loaded(Result<Arc<Vec<Template>>, Error>),
    UseImage(usize),
    UseTemplate(usize),
    Back,
}

#[derive(Debug, Default)]
pub(crate) struct ImagePicker {
    pub open: bool,
    pub community: bool,
    pub query: String,
    pub error: Option<Error>,
    curated: Option<Arc<Vec<Template>>>,
    popular: Option<Arc<Vec<Template>>>,
}

impl ImagePicker {
    fn cache(&mut self) -> &mut Option<Arc<Vec<Template>>> {
        if self.community {
            &mut self.popular
        } else {
            &mut self.curated
        }
    }

    pub(crate) fn items(&self) -> &[Template] {
        let cache = if self.community {
            &self.popular
        } else {
            &self.curated
        };
        cache.as_ref().map_or(&[], |items| items.as_slice())
    }
}

impl Dashboard {
    pub(super) fn update_images(&mut self, event: ImageEvent, session: &Session) -> Task<Msg> {
        let Some(form) = self.editor.as_mut().filter(|form| form.review.is_none()) else {
            return Task::none();
        };
        let Some(offer) = &form.offer else {
            return Task::none();
        };
        let picker = &mut self.images;
        match event {
            ImageEvent::Browse => {
                picker.open = true;
                picker.community = false;
                picker.query.clear();
            }
            ImageEvent::Community(value) => picker.community = value,
            ImageEvent::Search(query) => {
                picker.query = query;
                return Task::none();
            }
            ImageEvent::Refresh => *picker.cache() = None,
            ImageEvent::Loaded(result) => {
                match result {
                    Ok(items) => *picker.cache() = Some(items),
                    Err(error) => picker.error = Some(error),
                }
                return Task::none();
            }
            ImageEvent::UseTemplate(index) | ImageEvent::UseImage(index) => {
                if let Some(item) = picker
                    .items()
                    .get(index)
                    .filter(|item| item.supports(offer))
                {
                    form.choose_image(item, matches!(event, ImageEvent::UseTemplate(_)));
                    picker.open = false;
                }
                return Task::none();
            }
            ImageEvent::Back => {
                picker.open = false;
                return Task::none();
            }
        }
        picker.error = None;
        if session.is_demo() {
            *picker.cache() = Some(crate::demo::templates(picker.community));
            return Task::none();
        }
        if picker.cache().is_some() {
            return Task::none();
        }
        self.busy = true;
        let client = session.client.clone();
        let community = picker.community;
        Task::perform(
            async move { client.templates(community).await.map(Arc::new) },
            |result| Msg::Live(Event::Images(ImageEvent::Loaded(result))),
        )
    }
}
