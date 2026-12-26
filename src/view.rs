use super::*;
use design::{Art, Colors, GOLD, GREEN, INK, MUTED, RED};
use iced::{
    Alignment::Center,
    Color, Element, Fill, FillPortion, Font, border, color,
    widget::{
        button, canvas, center, checkbox, column, container, image as picture, opaque, pick_list,
        row, scrollable, space, stack, text, text_editor, text_input,
    },
};

type Ui<'a> = Element<'a, Msg>;
fn panel<'a>(c: Colors, body: impl Into<Ui<'a>>) -> container::Container<'a, Msg> {
    container(body).padding(14).style(move |_| {
        container::Style::default()
            .background(c.panel)
            .border(border::rounded(12).width(1).color(c.edge))
    })
}
fn badge(label: &str, ink: Color) -> Ui<'_> {
    container(text(label).color(ink).size(13))
        .padding([4, 9])
        .style(move |_| {
            container::Style::default()
                .background(ink.scale_alpha(0.12))
                .border(border::rounded(6))
        })
        .into()
}
fn btn(label: &str, msg: Option<Msg>) -> button::Button<'_, Msg> {
    button(text(label).size(15))
        .padding([8, 13])
        .on_press_maybe(msg)
        .style(secondary)
}
fn secondary(theme: &iced::Theme, status: button::Status) -> button::Style {
    let palette = theme.extended_palette();
    let (bg, ink, edge) = match status {
        button::Status::Hovered => (
            palette.background.strong.color,
            INK,
            theme.palette().primary,
        ),
        button::Status::Pressed => (
            theme.palette().primary,
            theme.palette().background,
            theme.palette().primary,
        ),
        button::Status::Disabled => (
            Color::TRANSPARENT,
            MUTED.scale_alpha(0.65),
            MUTED.scale_alpha(0.14),
        ),
        _ => (palette.background.weak.color, INK, MUTED.scale_alpha(0.28)),
    };
    button::Style {
        background: Some(bg.into()),
        text_color: ink,
        border: border::rounded(7).width(1).color(edge),
        ..Default::default()
    }
}
fn primary(theme: &iced::Theme, status: button::Status) -> button::Style {
    if status == button::Status::Disabled {
        return secondary(theme, status);
    }
    button::Style {
        border: border::rounded(7),
        ..button::primary(theme, status)
    }
}
fn danger(theme: &iced::Theme, status: button::Status) -> button::Style {
    if status == button::Status::Disabled {
        return secondary(theme, status);
    }
    if status == button::Status::Active {
        return button::Style {
            background: Some(RED.scale_alpha(0.1).into()),
            text_color: RED,
            border: border::rounded(7).width(1).color(RED.scale_alpha(0.5)),
            ..Default::default()
        };
    }
    button::Style {
        border: border::rounded(7),
        ..button::danger(theme, status)
    }
}
fn gap() -> iced::widget::Space {
    space().width(Fill)
}
fn open(d: Dialog) -> Option<Msg> {
    Some(Msg::Open(d))
}

impl App {
    pub fn view(&self) -> Ui<'_> {
        let c = self.design.colors();
        let p = self.data.profile();
        let v = &self.data.volumes[p.volume];
        let idle = self.starting.is_none();
        let target = self.data.active_navigation_target().filter(|_| idle);
        use design::Activity;
        let (activity, message, action) = if !idle {
            (Activity::Starting, "Pod wird gestartet …", None)
        } else if v.gb.is_none() {
            (
                Activity::Error,
                "Volume fehlt",
                Some(("Volumes öffnen", Msg::Open(Dialog::List(List::Volumes)))),
            )
        } else if p.pod == Pod::Offline {
            (
                Activity::Warning,
                "Pod läuft, Tunnel fehlt",
                Some(("Problem beheben", Msg::Fix)),
            )
        } else if p.pod == Pod::Running {
            (
                Activity::Ready,
                if matches!(p.engine, "ComfyUI" | "Ollama") {
                    "Pod und Server laufen"
                } else {
                    "Pod und Tunnel laufen"
                },
                None,
            )
        } else if let Some(i) = target {
            (
                Activity::Other,
                if self.data.profiles[i].volume == p.volume {
                    "Anderes Profil auf diesem Volume aktiv"
                } else {
                    "Anderes Profil aktiv"
                },
                None,
            )
        } else {
            (Activity::Idle, "Kein Pod aktiv", None)
        };
        let signal = activity.color(self.design);
        let header = row![
            picture(self.icon.clone()).width(44).height(44),
            text("Runpod Cockpit").size(26),
            badge("DEMO", GOLD),
            canvas(Art::Banner(self.design, self.phase, activity))
                .width(Fill)
                .height(58),
            btn("Pods", idle.then_some(Msg::Open(Dialog::List(List::Pods)))),
            btn(
                "Volumes",
                idle.then_some(Msg::Open(Dialog::List(List::Volumes)))
            ),
            text("Design").size(14).color(MUTED),
            pick_list(Design::ALL, Some(self.design), Msg::Theme).padding(8)
        ]
        .align_y(Center)
        .spacing(12);
        let compact = self.design == Design::Darkmode;
        let titles = if compact {
            ["Guthaben", "Podkosten", "Pro Stunde", "Limit"]
        } else {
            [
                "Guthaben",
                "Aktive Pods bisher",
                "Verbrauch / Stunde",
                "Ausgabenlimit",
            ]
        };
        let rate: f32 = self
            .data
            .profiles
            .iter()
            .filter(|p| p.pod.active())
            .map(|p| p.hourly)
            .sum();
        let mut metrics = row![].spacing(if compact { 2 } else { 10 });
        for (i, value) in [124.58, rate * 2., rate, 250.].iter().enumerate() {
            let name = text(titles[i]).size(14).color(MUTED);
            let amount = text(format!("${value:.2}"))
                .size(if compact { 19 } else { 25 })
                .color(if i == 0 { c.accent } else { INK });
            let body = if compact {
                row![name, gap(), amount]
            } else {
                row![
                    column![name, amount].spacing(4).width(Fill),
                    canvas(Art::Metric(i, c)).height(40).width(40)
                ]
            };
            metrics = metrics.push(panel(c, body.align_y(Center)).width(Fill));
        }
        let names = self
            .data
            .profiles
            .iter()
            .filter(|q| q.group == p.group)
            .map(|q| q.name.clone())
            .collect::<Vec<_>>();
        let selectors = row![
            column![
                text("Gruppe").size(14).color(MUTED),
                pick_list(GROUPS, Some(p.group), Msg::Group)
                    .width(Fill)
                    .padding(8)
            ]
            .spacing(5)
            .width(170),
            column![
                text("Profil").size(14).color(MUTED),
                pick_list(names, Some(p.name.clone()), Msg::Profile)
                    .width(Fill)
                    .padding(8)
            ]
            .spacing(5)
            .width(Fill),
            container(badge(p.engine, c.accent)).padding([6, 0]),
            btn("Umbenennen", open(Dialog::Rename)),
            btn("Profile neu laden", Some(Msg::Refresh))
        ]
        .align_y(iced::Alignment::End)
        .spacing(10);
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
            status = status.push(btn("Zum aktiven Profil", Some(Msg::Go(i))).style(primary));
        }
        let status = container(status)
            .padding([0, 12])
            .center_y(46)
            .style(move |_| {
                container::Style::default()
                    .background(signal.scale_alpha(0.09))
                    .border(border::rounded(8))
            });
        let valid_delay = !self.retry
            || self
                .delay
                .parse::<u32>()
                .is_ok_and(|s| (5..=3600).contains(&s));
        let actions = row![
            btn(
                if p.pod.active() {
                    "Läuft bereits"
                } else {
                    "Starten"
                },
                (idle && !p.pod.active() && v.gb.is_some() && valid_delay).then_some(Msg::Start)
            )
            .style(primary),
            btn("Status", idle.then_some(Msg::Refresh)),
            btn(
                "Stoppen (Pod entfernen)",
                (idle && p.pod != Pod::Missing)
                    .then_some(Msg::Open(Dialog::Confirm(Op::Delete, false)))
            )
            .style(danger),
            gap(),
            btn("Aktion abbrechen", (!idle).then_some(Msg::Cancel))
        ]
        .spacing(9);
        let options = row![
            checkbox(self.retry)
                .label("Bei GPU-Engpass erneut starten alle")
                .on_toggle(Msg::Retry),
            text_input("60", &self.delay)
                .on_input_maybe(self.retry.then_some(Msg::Delay))
                .width(70),
            text(if valid_delay {
                "Sekunden"
            } else {
                "5–3600 s"
            })
            .color(if valid_delay { MUTED } else { RED }),
            gap(),
            checkbox(self.auto)
                .label("Status alle 15 s aktualisieren")
                .on_toggle(Msg::Auto)
        ]
        .align_y(Center)
        .spacing(9);
        let controls = panel(
            c,
            column![
                selectors,
                text(format!(
                    "{}    /    {}    /    {}    /    {}",
                    p.gpu,
                    v.name,
                    v.gb.map_or("Entfernt".into(), |gb| format!("{gb} GB")),
                    v.dc
                ))
                .color(MUTED)
                .size(15),
                status,
                actions,
                options
            ]
            .spacing(11),
        );
        let body = column![
            header,
            metrics,
            controls,
            row![self.console(false), self.console(true)]
                .spacing(12)
                .height(Fill)
        ]
        .spacing(12)
        .padding([14, 20]);
        if let Some(dialog) = self.dialog {
            stack![
                body,
                opaque(center(self.dialog_view(dialog)).style(|_| {
                    container::Style::default().background(Color::BLACK.scale_alpha(0.68))
                }))
            ]
            .into()
        } else {
            body.into()
        }
    }
    fn console(&self, log: bool) -> Ui<'_> {
        let c = self.design.colors();
        let (share, bg, ink) = match self.design {
            Design::Aurora => (4, c.panel, INK),
            Design::Darkmode => (3, c.bg, color!(0xd7e1d4)),
            Design::Papier => (
                5,
                if log { Color::WHITE } else { color!(0xe5ebf0) },
                color!(0x142230),
            ),
        };
        let (title, label, msg, content) = if log {
            ("Ausgabe / Log", "Leeren", Msg::Clear, &self.log)
        } else {
            (
                "Systemstatus",
                "Befehle",
                Msg::Open(Dialog::Commands),
                &self.status,
            )
        };
        let editor = text_editor(content)
            .font(Font::MONOSPACE)
            .size(14)
            .padding(9)
            .height(Fill)
            .on_action(move |a| Msg::Console(log, a))
            .style(move |_, _| text_editor::Style {
                background: bg.into(),
                value: ink,
                placeholder: MUTED,
                border: border::rounded(6),
                selection: c.secondary.scale_alpha(0.4),
            });
        panel(
            c,
            column![
                row![
                    text(title).size(18),
                    gap(),
                    btn(label, Some(msg)).padding([5, 10])
                ]
                .align_y(Center),
                editor
            ]
            .spacing(9),
        )
        .height(Fill)
        .width(FillPortion(if log { 10 - share } else { share }))
        .into()
    }
    fn dialog_view(&self, d: Dialog) -> Ui<'_> {
        let c = self.design.colors();
        let close = btn("Schließen", Some(Msg::Close));
        let (title, body): (&str, Ui) = match d {
            Dialog::List(l) => (
                if l == List::Pods {
                    "Pods"
                } else {
                    "Network Volumes"
                },
                self.list(l),
            ),
            Dialog::Rename | Dialog::Resize(_) => {
                let (title, help, valid) = if let Dialog::Resize(i) = d {
                    let cost = self.data.resize_cost(i, &self.input);
                    (
                        "Volume vergrößern",
                        cost.map_or_else(
                            || {
                                format!(
                                    "Mehr als {} GB eingeben.",
                                    self.data.volumes[i].gb.unwrap()
                                )
                            },
                            |(_, price)| {
                                format!("Zusätzlich ${price:.2} pro Monat (Beispielpreis)")
                            },
                        ),
                        cost.is_some(),
                    )
                } else {
                    (
                        "Profil umbenennen",
                        "Neuer, eindeutiger Name in dieser Gruppe (max. 48 Zeichen)".into(),
                        self.data.valid_name(&self.input),
                    )
                };
                (
                    title,
                    column![
                        text_input("", &self.input)
                            .on_input(Msg::Input)
                            .on_submit_maybe(valid.then_some(Msg::Apply))
                            .padding(10),
                        text(help).color(MUTED),
                        row![
                            gap(),
                            btn("Übernehmen", valid.then_some(Msg::Apply)).style(primary)
                        ]
                    ]
                    .spacing(14)
                    .into(),
                )
            }
            Dialog::Confirm(op, second) => {
                let names = if op == Op::Switch {
                    format!("Aktiven Pod auf {} umstellen?", self.data.profile().name)
                } else {
                    self.selected
                        .iter()
                        .map(|&i| {
                            if op == Op::DeleteVolumes {
                                self.data.volumes[i].name
                            } else {
                                &self.data.profiles[i].name
                            }
                        })
                        .collect::<Vec<&str>>()
                        .join(", ")
                };
                let destructive = matches!(op, Op::Delete | Op::DeleteVolumes);
                (
                    if second {
                        "Endgültig löschen?"
                    } else {
                        op.label()
                    },
                    column![
                        text(names).size(18),
                        text("Die Aktion betrifft nur lokale Demodaten.").color(MUTED),
                        row![
                            gap(),
                            btn(
                                if second {
                                    "Endgültig löschen"
                                } else {
                                    "Bestätigen"
                                },
                                Some(Msg::Confirm)
                            )
                            .style(if destructive {
                                danger
                            } else {
                                primary
                            })
                        ]
                    ]
                    .spacing(18)
                    .into(),
                )
            }
            Dialog::Commands => (
                "Befehle",
                text(format!(
                    "Beispiel für {}\n\nup.sh --conf {}\nstatus.sh --conf {}\ndown.sh --conf {}",
                    self.data.profile().group,
                    self.data.profile().name,
                    self.data.profile().name,
                    self.data.profile().name
                ))
                .font(Font::MONOSPACE)
                .into(),
            ),
            Dialog::Logs(i) => {
                let p = &self.data.profiles[i];
                (
                    "Pod-Logs",
                    text(format!(
                        "[Demo] {} · {}\n[GPU] {}\n[Status] {}",
                        p.name,
                        p.engine,
                        p.gpu,
                        p.pod.label()
                    ))
                    .font(Font::MONOSPACE)
                    .into(),
                )
            }
        };
        panel(
            c,
            column![
                row![text(title).size(23), badge("DEMO", GOLD), gap(), close]
                    .align_y(Center)
                    .spacing(10),
                body
            ]
            .spacing(20),
        )
        .padding(22)
        .width(if matches!(d, Dialog::List(_)) {
            790
        } else {
            510
        })
        .into()
    }
    fn list(&self, l: List) -> Ui<'_> {
        let pods = l == List::Pods;
        let ids = self.indices(l);
        let mut items = column![].spacing(8);
        if ids.is_empty() {
            items = items.push(text("Keine Einträge vorhanden."));
        }
        for i in ids {
            let (title, desc, state, ink) = if pods {
                let p = &self.data.profiles[i];
                (
                    p.name.as_str(),
                    format!("{}   ·   {}   ·   ${:.2}/h", p.engine, p.gpu, p.hourly),
                    p.pod.label().into(),
                    if p.pod.active() { GREEN } else { MUTED },
                )
            } else {
                let v = &self.data.volumes[i];
                let names = self
                    .data
                    .profiles
                    .iter()
                    .filter(|p| p.volume == i)
                    .map(|p| p.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                (
                    v.name,
                    format!("{}   ·   {names}", v.dc),
                    format!("{} GB", v.gb.unwrap()),
                    self.design.colors().accent,
                )
            };
            let card = panel(
                self.design.colors(),
                row![
                    checkbox(self.selected.contains(&i)).on_toggle(move |on| Msg::Toggle(i, on)),
                    column![text(title).size(17), text(desc).size(14).color(MUTED)]
                        .width(Fill)
                        .spacing(4),
                    text(state).color(ink)
                ]
                .align_y(Center)
                .spacing(14),
            );
            items = if pods {
                items.push(
                    iced::widget::mouse_area(card)
                        .interaction(iced::mouse::Interaction::Pointer)
                        .on_double_click(Msg::Go(i)),
                )
            } else {
                items.push(card)
            };
        }
        let mut body = column![
            scrollable(items).height(275),
            row![
                btn("Alle auswählen", Some(Msg::All(true))),
                btn("Auswahl aufheben", Some(Msg::All(false))),
                gap(),
                text(if pods {
                    "Doppelklick öffnet das Pod-Profil"
                } else {
                    ""
                })
                .size(14)
                .color(MUTED),
                btn("Aktualisieren", Some(Msg::Refresh))
            ]
            .align_y(Center)
            .spacing(8)
        ]
        .spacing(12);
        let one = self
            .selected
            .first()
            .copied()
            .filter(|_| self.selected.len() == 1);
        let any = !self.selected.is_empty();
        let confirm = |op| Msg::Open(Dialog::Confirm(op, false));
        if pods {
            let can_start = any
                && self.selected.iter().all(|&i| {
                    let p = &self.data.profiles[i];
                    !p.pod.active() && self.data.volumes[p.volume].gb.is_some()
                });
            let running = any
                && self
                    .selected
                    .iter()
                    .all(|&i| self.data.profiles[i].pod.active());
            body = body.push(
                row![
                    btn("Start", can_start.then(|| confirm(Op::Start))).style(primary),
                    btn("Stop", running.then(|| confirm(Op::Stop))),
                    btn("Neustart", running.then(|| confirm(Op::Restart))),
                    btn("Logs", one.map(|i| Msg::Open(Dialog::Logs(i)))),
                    btn(
                        if self.copied {
                            "Kopiert"
                        } else {
                            "SSH-Befehl kopieren"
                        },
                        one.map(Msg::CopySsh)
                    ),
                    gap(),
                    btn("Löschen", any.then(|| confirm(Op::Delete))).style(danger)
                ]
                .spacing(7),
            );
        } else {
            let busy = self
                .data
                .profiles
                .iter()
                .any(|p| p.pod.active() && self.selected.contains(&p.volume));
            body = body.push(
                row![
                    btn("Vergrößern", one.map(|i| Msg::Open(Dialog::Resize(i)))).style(primary),
                    gap(),
                    text(if busy { "Volume in Benutzung" } else { "" }).color(GOLD),
                    btn(
                        "Löschen",
                        (any && !busy).then(|| confirm(Op::DeleteVolumes))
                    )
                    .style(danger)
                ]
                .align_y(Center)
                .spacing(10),
            );
        }
        body.into()
    }
}
