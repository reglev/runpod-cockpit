//! Process UI messages and apply state changes.
use crate::{App, Design, Msg, live::EditorEvent};
use iced::Task;
use std::time::{Duration, Instant};

impl App {
    pub(super) fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Boot => {
                if self.boot_pending {
                    self.boot_pending = false;
                    if self.accounts.screen == crate::accounts::Screen::Setup {
                        return self.accounts.auto_connect().map(Msg::Account);
                    }
                }
            }
            Msg::Shortcut(shortcut) => {
                if let Some(action) = shortcut.action(self) {
                    return self.update(action);
                }
            }
            Msg::Live(crate::live::Event::Profiles(crate::live::profiles::Message::Execute(
                token,
                request,
            ))) => {
                use crate::live::profiles::{actions, msg};
                if self.is_demo() {
                    return self.demo_profile_execute(token, &request);
                }
                let b = &self.live.profiles;
                if let Some(session) = &self.accounts.session
                    && let Some(run) = &b.running
                    && run.token == token
                {
                    return actions::launch(session.client.clone(), *request, run, b.options.retry)
                        .map(msg);
                }
                return Task::none();
            }
            Msg::Live(event) => return self.update_live(event),
            Msg::PodStart(message) => return self.update_start(message),
            Msg::Account(event) => {
                if matches!(event, crate::accounts::Event::Demo) {
                    self.enter_demo();
                    return Task::none();
                }
                if matches!(event, crate::accounts::Event::Disconnect) {
                    if self.live.busy {
                        return Task::none();
                    }
                    self.live.transfers.cancel_all();
                    self.live = if self.is_demo() {
                        crate::live::Dashboard::blank()
                    } else {
                        crate::live::Dashboard::default()
                    };
                }
                return self.accounts.update(event).map(Msg::Account);
            }
            Msg::Theme(design) => {
                self.design = design;
                if !self.is_demo() {
                    let _ = design.save();
                }
            }
            Msg::Language(language) => self.change_language(language),
            Msg::Tick(now) => {
                self.tick(now);
                if !self.is_demo()
                    && !self.live.busy
                    && !self.accounts.busy
                    && self
                        .live
                        .editor
                        .as_ref()
                        .is_some_and(|form| form.retry_due(now))
                {
                    return self.update_live(crate::live::Event::Editor(EditorEvent::RetryDeploy));
                }
                if !self.is_demo()
                    && !self.live.busy
                    && !self.accounts.busy
                    && self.live.editor.is_none()
                    && let Some(message) = self.live.starts.due(now)
                {
                    return self.update_start(message);
                }
                if self.live.tab == crate::live::Tab::Gpus
                    && self.live.finder.auto
                    && self.live.editor.is_none()
                    && !self.live.busy
                    && self
                        .live
                        .finder
                        .updated
                        .is_some_and(|stamp| now.duration_since(stamp) >= Duration::from_secs(60))
                {
                    return self.update_live(crate::live::Event::Refresh);
                }
                if self.live.tab == crate::live::Tab::Pods && !self.live.busy && !self.accounts.busy
                {
                    return self.monitor_pods(now);
                }
                if self.live.tab == crate::live::Tab::Profiles
                    && !self.live.busy
                    && !self.accounts.busy
                    && let Some(message) = self.live.profiles.due(now)
                {
                    return self.update_live(crate::live::Event::Profiles(message));
                }
            }
        }
        Task::none()
    }

    pub(super) fn change_language(&mut self, language: crate::Language) {
        self.language = language;
        if !self.is_demo() {
            let _ = language.save();
        }
    }

    fn tick(&mut self, now: Instant) {
        let speed = match self.design {
            Design::Aurora => 1.,
            Design::Darkmode if self.live.starts.pending() || self.live.busy => 4.8,
            Design::Darkmode => 2.4,
            Design::Paper => 0.,
        };
        let elapsed = now.duration_since(self.last_frame).as_secs_f32();
        self.phase += elapsed.min(0.12) * speed;
        self.last_frame = now;
    }
}
