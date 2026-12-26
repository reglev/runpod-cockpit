//! Read-only project browser, shared with the profile CLIs.
use super::{App, Ui, panel, primary};
use crate::{
    design::{GOLD, MUTED},
    live::profiles::{Message, msg},
    view::components::btn,
};
use iced::{
    Alignment::Center,
    Fill,
    widget::{column, pick_list, row, scrollable, text, text_input},
};
use runpod_plugin_api::Kind;

impl App {
    pub(super) fn live_profiles(&self) -> Ui<'_> {
        let browser = &self.live.profiles;
        let group = browser.current();
        let labels = self.language.labels();
        let colors = self.design.colors();
        let mut groups = row![text(labels.group).color(MUTED)]
            .spacing(10)
            .align_y(Center);
        for (kind, title) in [(Kind::Llm, labels.llm), (Kind::Comfyui, labels.comfy)] {
            let button = btn(title, Some(msg(Message::Group(kind))));
            groups = groups.push(if browser.kind == kind {
                button.style(primary)
            } else {
                button
            });
        }
        let busy = group.loading.is_some();
        let root = &group.selection.root;
        let controls = row![
            text_input(labels.project_root, root)
                .on_input(|value| msg(Message::Root(value)))
                .on_submit(msg(Message::Load))
                .padding(10),
            btn(
                if busy { labels.working } else { labels.reload },
                (!busy && !root.is_empty()).then(|| msg(Message::Load))
            )
            .style(primary)
        ]
        .spacing(10)
        .align_y(Center);
        let mut body = column![
            groups,
            text(labels.project_root).size(14).color(MUTED),
            controls
        ]
        .spacing(12);
        if group.failed {
            body = body.push(text(labels.profile_read_error).color(GOLD));
        }
        if let Some(data) = &group.data {
            if data.profiles.is_empty() {
                body = body.push(text(labels.empty));
            } else {
                let ids = data
                    .profiles
                    .iter()
                    .map(|p| p.id.clone())
                    .collect::<Vec<_>>();
                body = body.push(
                    row![
                        text(labels.profile),
                        pick_list(ids, group.selection.id.clone(), |id| msg(Message::Select(
                            id
                        )))
                    ]
                    .spacing(12)
                    .align_y(Center),
                );
            }
        }
        if let Some(profile) = group.selected() {
            let mut details = column![text(labels.profile_local).size(14).color(MUTED)].spacing(10);
            for (title, value) in [
                (labels.engine, Some(&profile.engine)),
                ("Pod", profile.pod_name.as_ref()),
                (labels.volume, profile.volume_name.as_ref()),
                ("GPU", profile.gpu.as_ref()),
                (labels.location, profile.location.as_ref()),
            ] {
                details = details.push(row![
                    text(title).width(145).color(MUTED),
                    text(value.map_or("—", String::as_str)).width(Fill)
                ]);
            }
            body = body.push(panel(colors, details));
        }
        scrollable(panel(colors, body).width(Fill))
            .height(Fill)
            .into()
    }
}
