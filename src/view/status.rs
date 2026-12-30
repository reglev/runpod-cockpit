//! A single status drives the animation, message, color and available actions.
use super::{
    Ui,
    components::{btn, gap, primary},
};
use crate::{App, Dialog, List, Msg, Pod, design::Activity};
use iced::{
    Alignment::Center,
    border,
    widget::{container, row, text},
};

#[derive(Debug)]
pub(super) struct Banner {
    pub(super) activity: Activity,
    message: &'static str,
    action: Option<(&'static str, Msg)>,
    target: Option<usize>,
}

impl App {
    pub(super) fn banner(&self) -> Banner {
        let labels = self.language.labels();
        let profile = self.data.profile();
        let volume = &self.data.volumes[profile.volume];
        let starting = self.starting.is_some();
        let target = self.data.active_navigation_target().filter(|_| !starting);
        let (activity, message, action) = if starting {
            (Activity::Starting, labels.starting, None)
        } else if volume.gb.is_none() {
            (
                Activity::Error,
                labels.missing,
                Some((labels.open_volumes, Msg::Open(Dialog::List(List::Volumes)))),
            )
        } else if profile.pod == Pod::Offline {
            (
                Activity::Warning,
                labels.no_tunnel,
                Some((labels.fix, Msg::Fix)),
            )
        } else if profile.pod == Pod::Running {
            (
                Activity::Ready,
                if matches!(profile.engine, "ComfyUI" | "Ollama") {
                    labels.server_ready
                } else {
                    labels.tunnel_ready
                },
                None,
            )
        } else if let Some(i) = target {
            (
                Activity::Other,
                if self.data.profiles[i].volume == profile.volume {
                    labels.same_volume
                } else {
                    labels.other_active
                },
                None,
            )
        } else {
            (Activity::Idle, labels.idle, None)
        };
        Banner {
            activity,
            message,
            action,
            target,
        }
    }

    pub(super) fn status_bar(&self, banner: Banner) -> Ui<'_> {
        let labels = self.language.labels();
        let Banner {
            activity,
            message,
            action,
            target,
        } = banner;
        let signal = activity.color(self.design);
        let mut status = row![
            text("●").color(signal),
            text(message).size(17).color(signal),
            gap()
        ]
        .align_y(Center)
        .spacing(10);
        if let Some((label, msg)) = action {
            status = status.push(btn(label, Some(msg)).style(primary));
        }
        if let Some(i) = target {
            status = status.push(btn(labels.show_active, Some(Msg::ShowProfile(i))).style(primary));
        }
        let status = container(status)
            .padding([0, 12])
            .center_y(46)
            .style(move |_| {
                container::Style::default()
                    .background(signal.scale_alpha(0.09))
                    .border(border::rounded(8))
            });
        status.into()
    }
}
