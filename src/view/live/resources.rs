//! Actions are offered by resource ID and by the current API capability list.
use crate::view::{
    Ui,
    components::{badge, btn, danger, gap, panel, primary},
};
use crate::{
    App, Msg,
    accounts::Error,
    design::{GOLD, GREEN, MUTED},
    live::{Draft, Event, Tab},
};
use iced::{
    Alignment::Center,
    Fill,
    widget::{column, pick_list, row, scrollable, text},
};
use runpod_cockpit::runpod::{Snapshot, operations::Action};

impl App {
    pub(super) fn live_pods<'a>(&'a self, snapshot: &'a Snapshot) -> Ui<'a> {
        let labels = self.language.labels();
        let mut list = column![
            row![
                text(labels.ssh_identity).color(MUTED).size(14),
                pick_list(
                    self.live.identities.choices.as_slice(),
                    Some(self.live.identities.selected),
                    |identity| Msg::Live(Event::Identity(identity))
                )
                .padding(8),
                gap(),
                btn(labels.deploy, Some(Msg::Live(Event::Tab(Tab::Gpus)))).style(primary)
            ]
            .spacing(10)
            .align_y(Center),
            text(labels.ssh_hint).color(MUTED).size(14)
        ]
        .spacing(12);
        match &snapshot.pods {
            Err(e) => list = list.push(text(self.account_error(Error::Api(*e))).color(GOLD)),
            Ok(pods) if pods.is_empty() => list = list.push(text(labels.empty)),
            Ok(pods) => {
                for pod in pods {
                    let id = &pod.id;
                    let gpu = pod
                        .gpu
                        .as_ref()
                        .map_or_else(|| "CPU".into(), |gpu| format!("{} × {}", gpu.count, gpu.id));
                    let running = pod.status == "RUNNING";
                    let mut title = row![
                        text(&pod.name).size(19).width(Fill),
                        badge(&pod.status, if running { GREEN } else { MUTED })
                    ]
                    .align_y(Center)
                    .spacing(10);
                    if pod.locked {
                        title = title.push(badge(labels.locked, GOLD));
                    }
                    if running {
                        title = title.push(text(format!("${:.2}/h", pod.cost)).color(GREEN));
                    }
                    let action = |action| {
                        pod.permits(action)
                            .then(|| Msg::Live(Event::Open(Draft::Pod(id.clone(), action))))
                    };
                    let ssh = pod.proxy_user().is_some();
                    let buttons = row![
                        btn(labels.start, action(Action::Start)).style(primary),
                        btn(labels.stop, action(Action::Stop)),
                        btn(labels.restart, action(Action::Restart)),
                        btn(
                            labels.rename,
                            Some(Msg::Live(Event::Open(Draft::Rename(id.clone()))))
                        ),
                        btn("SSH", ssh.then(|| Msg::Live(Event::Shell(id.clone())))),
                        btn(
                            labels.copy_ssh,
                            ssh.then(|| Msg::Live(Event::Copy(id.clone())))
                        ),
                        btn(labels.delete, action(Action::Terminate)).style(danger)
                    ]
                    .spacing(6)
                    .wrap();
                    list = list.push(panel(
                        self.design.colors(),
                        column![
                            title,
                            text(format!(
                                "{}  ·  {}  ·  {}",
                                id,
                                gpu,
                                pod.location.as_deref().unwrap_or("—")
                            ))
                            .color(MUTED),
                            buttons
                        ]
                        .spacing(11),
                    ));
                }
            }
        }
        scrollable(list.padding([0, 12])).height(Fill).into()
    }

    pub(super) fn live_volumes<'a>(&self, snapshot: &'a Snapshot) -> Ui<'a> {
        let labels = self.language.labels();
        let mut list = column![row![
            gap(),
            btn(
                labels.create_volume,
                (!self.live.centers.is_empty()).then_some(Msg::Live(Event::Open(Draft::NewVolume)))
            )
            .style(primary)
        ]]
        .spacing(12);
        match &snapshot.volumes {
            Err(e) => list = list.push(text(self.account_error(Error::Api(*e))).color(GOLD)),
            Ok(volumes) if volumes.is_empty() => list = list.push(text(labels.empty)),
            Ok(volumes) => {
                for volume in volumes {
                    let id = &volume.id;
                    let attached = snapshot.attached(id);
                    let mut title = row![
                        text(&volume.name).size(19).width(Fill),
                        text(format!("{} GB", volume.size))
                    ]
                    .spacing(12)
                    .align_y(Center);
                    if attached {
                        title = title.push(badge(labels.busy, GOLD));
                    }
                    let actions = row![
                        text(format!("{id}  ·  {}  ·  {}", volume.location, volume.tier))
                            .color(MUTED)
                            .width(Fill),
                        btn(
                            labels.gpu_finder,
                            Some(Msg::Live(Event::FindGpus(volume.location.clone())))
                        ),
                        btn(
                            labels.edit_volume,
                            Some(Msg::Live(Event::Open(Draft::EditVolume(id.clone()))))
                        ),
                        btn(
                            labels.delete,
                            (!attached && snapshot.pods.is_ok())
                                .then(|| Msg::Live(Event::Open(Draft::DeleteVolume(id.clone()))))
                        )
                        .style(danger)
                    ]
                    .spacing(8)
                    .align_y(Center);
                    list = list.push(panel(
                        self.design.colors(),
                        column![title, actions].spacing(8),
                    ));
                }
            }
        }
        scrollable(list.padding([0, 12])).height(Fill).into()
    }
}
