//! In-app search over Runpod's pod catalog for the selected GPU.
use crate::view::{
    Ui,
    components::{badge, btn, gap, panel, primary},
};
use crate::{
    App, Msg,
    accounts::Error,
    design::{GOLD, GREEN, MUTED},
    live::{Event, ImageEvent},
};
use iced::{
    Alignment::Center,
    Fill,
    widget::{column, row, scrollable, text, text_input},
};
use runpod_cockpit::runpod::catalog::Offer;

fn message(event: ImageEvent) -> Msg {
    Msg::Live(Event::Images(event))
}

impl App {
    pub(super) fn image_picker<'a>(&'a self, offer: &'a Offer) -> Ui<'a> {
        let picker = &self.live.images;
        let labels = self.language.labels();
        let colors = self.design.colors();
        let idle = !self.live.busy;
        let mut sources = row![].spacing(8).align_y(Center);
        for (community, label) in [(false, labels.curated), (true, labels.popular)] {
            let tab = btn(
                label,
                idle.then_some(message(ImageEvent::Community(community))),
            );
            sources = sources.push(if community == picker.community {
                tab.style(primary)
            } else {
                tab
            });
        }
        sources = sources.push(gap()).push(btn(
            labels.refresh,
            idle.then_some(message(ImageEvent::Refresh)),
        ));
        let mut results = column![].spacing(8);
        let mut count = 0;
        for (index, item) in picker.items().iter().enumerate() {
            if !item.supports(offer) || !item.matches(&picker.query) {
                continue;
            }
            count += 1;
            let source = if item.official {
                badge(labels.official, colors.accent)
            } else if item.verified {
                badge(labels.verified, GREEN)
            } else {
                badge("Community", GOLD)
            };
            let card = column![
                row![text(&item.name).size(17).width(Fill), source]
                    .spacing(10)
                    .align_y(Center),
                text(&item.image).size(14).color(MUTED),
                row![
                    text(format!("{} GB", item.disk)).color(MUTED),
                    gap(),
                    btn(labels.use_image, Some(message(ImageEvent::UseImage(index)))),
                    btn(
                        labels.use_template,
                        Some(message(ImageEvent::UseTemplate(index)))
                    )
                    .style(primary)
                ]
                .spacing(8)
                .align_y(Center)
            ]
            .spacing(7);
            results = results.push(panel(colors, card).width(Fill).padding(12));
        }
        if self.live.busy {
            results = results.push(text(labels.working).color(MUTED));
        } else if let Some(error) = picker.error {
            results = results.push(text(self.account_error(Error::Api(error))).color(GOLD));
        } else if count == 0 {
            results = results.push(text(labels.empty).color(MUTED));
        }
        let contents = column![
            row![
                text(labels.browse_images).size(22),
                badge(&offer.name, colors.accent),
                gap(),
                btn(labels.back, idle.then_some(message(ImageEvent::Back)))
            ]
            .spacing(12)
            .align_y(Center),
            sources,
            row![
                text_input(labels.search_images, &picker.query)
                    .padding(10)
                    .on_input_maybe(idle.then_some(|s| message(ImageEvent::Search(s)))),
                text(count).color(MUTED)
            ]
            .spacing(10)
            .align_y(Center),
            scrollable(results.padding([0, 12])).height(Fill),
            text(labels.image_help).size(14).color(MUTED)
        ]
        .spacing(12);
        panel(colors, contents)
            .width(740)
            .height(586)
            .padding(19)
            .into()
    }
}
