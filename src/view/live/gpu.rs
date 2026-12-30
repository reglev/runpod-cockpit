//! Compare one row per GPU and datacenter. Cloud and count are server filters.
use crate::view::{
    Ui,
    components::{badge, btn, clickable_panel, gap, panel, primary},
};
use crate::{
    App, Msg,
    design::{GOLD, GREEN, MUTED},
    live::{CatalogEvent, Draft, EditorEvent, Event, Filter, Sort},
};
use iced::{
    Alignment::Center,
    Fill, FillPortion,
    widget::{button, checkbox, column, pick_list, row, scrollable, text, text_input},
};
use runpod_cockpit::runpod::{
    Snapshot,
    catalog::{Cloud, Stock},
};

fn filter(value: Filter) -> Msg {
    Msg::Live(Event::Catalog(CatalogEvent::Filter(value)))
}

impl App {
    pub(super) fn gpu_finder(&self, snapshot: &Snapshot) -> Ui<'_> {
        let labels = self.language.labels();
        let colors = self.design.colors();
        let finder = &self.live.finder;
        let matches = finder.matches(snapshot);
        let age = finder.updated.map_or(String::new(), |stamp| {
            format!("{}: {} s", labels.updated, stamp.elapsed().as_secs())
        });
        let filters = column![
            row![
                text_input(labels.search_gpu, &finder.search)
                    .on_input(|s| filter(Filter::Search(s)))
                    .padding(9)
                    .width(Fill),
                pick_list([Cloud::Secure, Cloud::Community], Some(finder.cloud), |v| {
                    filter(Filter::Cloud(v))
                })
                .padding(9),
                text(labels.gpu_count).size(14).color(MUTED),
                pick_list([1, 2, 3, 4, 6, 8], Some(finder.count), |v| filter(
                    Filter::Count(v)
                ))
                .padding(9),
                text("VRAM ≥ GB").size(14).color(MUTED),
                pick_list(
                    [0, 8, 12, 16, 24, 32, 40, 48, 64, 80, 96, 120, 141, 180, 192],
                    Some(finder.memory),
                    |v| filter(Filter::Memory(v))
                )
                .padding(9)
            ]
            .align_y(Center)
            .spacing(10),
            row![
                checkbox(finder.available)
                    .label(labels.available_only)
                    .on_toggle(|v| filter(Filter::Available(v))),
                checkbox(finder.with_volume)
                    .label(labels.my_locations)
                    .on_toggle(|v| filter(Filter::WithVolume(v))),
                checkbox(finder.auto)
                    .label("Auto · 60 s")
                    .on_toggle(|v| filter(Filter::Auto(v))),
                gap(),
                text(age).size(14).color(MUTED),
                badge_count(matches.len(), finder.offers.len())
            ]
            .spacing(18)
            .align_y(Center),
        ]
        .spacing(13);
        let header = |title: &'static str, sort| {
            let selected = sort == finder.sort;
            let arrow = if !selected {
                ""
            } else if matches!(sort, Sort::Memory | Sort::Stock) {
                " ↓"
            } else {
                " ↑"
            };
            button(text(format!("{title}{arrow}")).size(14))
                .padding([4, 0])
                .style(move |_, status| {
                    let hovered =
                        matches!(status, button::Status::Hovered | button::Status::Pressed);
                    button::Style {
                        text_color: if selected || hovered {
                            colors.accent
                        } else {
                            MUTED
                        },
                        background: hovered.then_some(colors.field.into()),
                        border: iced::border::rounded(5),
                        ..Default::default()
                    }
                })
                .on_press(filter(Filter::Sort(sort)))
        };
        let columns = row![
            header("GPU", Sort::Model).width(FillPortion(3)),
            header("VRAM", Sort::Memory).width(85),
            header(labels.location, Sort::Location).width(FillPortion(3)),
            header(labels.availability, Sort::Stock).width(115),
            header(labels.list_price, Sort::Price).width(125),
            iced::widget::space().width(130)
        ]
        .spacing(6)
        .padding([0, 12]);
        let mut rows = column![].spacing(5);
        if matches.is_empty() && !self.live.busy {
            rows = rows.push(text(labels.empty).color(MUTED));
        }
        for (index, offer) in matches {
            let dc = &offer.location;
            let owned = snapshot
                .volumes
                .as_ref()
                .is_ok_and(|volumes| volumes.iter().any(|v| v.location == dc.id));
            let (level, ink) = match dc.availability {
                Stock::High => (labels.high, GREEN),
                Stock::Medium => (labels.medium, colors.secondary),
                Stock::Low => (labels.low, GOLD),
                Stock::None => (labels.none, MUTED),
            };
            let mut site = column![
                text(if dc.id.is_empty() {
                    labels.unknown_dc
                } else {
                    &dc.id
                })
                .size(15)
            ]
            .width(FillPortion(3));
            if owned {
                site = site.push(text(labels.volumes).color(colors.accent).size(12));
            } else if dc.name != dc.id {
                site = site.push(text(&dc.name).size(12).color(MUTED));
            }
            let deploy = (dc.availability != Stock::None).then_some(Msg::Live(Event::Editor(
                EditorEvent::Open(Draft::Deploy(index)),
            )));
            let line = row![
                text(&offer.name).width(FillPortion(3)),
                text(format!("{} GB", offer.memory)).width(85).color(MUTED),
                site,
                iced::widget::container(badge(level, ink)).width(115),
                text(format!("${:.2}", offer.hourly)).width(125),
                btn(labels.deploy, deploy.clone())
                    .style(primary)
                    .width(130)
                    .padding([6, 10])
            ]
            .align_y(Center)
            .spacing(6);
            rows = rows.push(clickable_panel(colors, line, deploy).padding([8, 12]));
        }
        column![
            panel(colors, filters),
            columns,
            scrollable(rows).height(Fill),
            text(labels.stock_hint).size(14).color(MUTED)
        ]
        .spacing(8)
        .into()
    }
}

fn badge_count(filtered: usize, total: usize) -> Ui<'static> {
    text(format!("{filtered} / {total}")).size(15).into()
}
