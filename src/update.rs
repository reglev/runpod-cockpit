//! Process UI messages and apply state changes.
use crate::{App, Console, Design, Dialog, List, LogEntry, Msg, Op, Pod};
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
                let b = &self.live.profiles;
                if let Some(session) = &self.accounts.session
                    && let Some(run) = &b.running
                    && run.token == token
                {
                    return actions::launch(
                        session.client.clone(),
                        *request,
                        run,
                        b.options.retry,
                        b.options.delay,
                    )
                    .map(msg);
                }
                return Task::none();
            }
            Msg::Live(event) => return self.update_live(event),
            Msg::PodStart(message) => return self.update_start(message),
            Msg::Account(event) => {
                if matches!(event, crate::accounts::Event::Disconnect) {
                    if self.live.busy {
                        return Task::none();
                    }
                    self.live.transfers.cancel_all();
                    self.live = crate::live::Dashboard::default();
                }
                return self.accounts.update(event).map(Msg::Account);
            }
            Msg::Theme(d) => {
                self.design = d;
                if let Err(e) = d.save() {
                    self.note(LogEntry::PreferenceError(e.to_string()));
                }
            }
            Msg::Language(language) => {
                self.change_language(language);
                if let Err(e) = language.save() {
                    self.note(LogEntry::PreferenceError(e.to_string()));
                }
            }
            Msg::Group(_) | Msg::Profile(_) | Msg::ShowProfile(_) if self.starting.is_some() => (),
            Msg::Group(group) => {
                if let Some(index) = self.data.last_profile(group) {
                    self.select(index);
                }
            }
            Msg::Profile(name) => {
                if let Some(i) = self
                    .data
                    .profiles
                    .iter()
                    .position(|p| p.group == self.data.profile().group && p.name == name)
                {
                    self.select(i);
                }
            }
            Msg::ShowProfile(i) => {
                self.dialog = None;
                self.selected.clear();
                self.select(i);
            }
            Msg::Refresh => {
                self.refresh();
                self.note(LogEntry::Refreshed);
            }
            Msg::Start if !self.can_start() => (),
            Msg::Start => {
                if self.data.active_on_volume().is_some() {
                    self.open(Dialog::Confirm(Op::Switch));
                } else {
                    self.starting = Some(Instant::now());
                    self.note(LogEntry::Starting);
                }
            }
            Msg::Cancel => {
                self.starting = None;
                self.note(LogEntry::Cancelled);
            }
            Msg::Fix => {
                self.data.profiles[self.data.current].pod = Pod::Running;
                self.refresh();
                self.note(LogEntry::Repaired);
            }
            Msg::Retry(v) => self.options.retry = v,
            Msg::Delay(v) => self.options.delay = v,
            Msg::Auto(v) => self.options.auto = v,
            Msg::Tick(now) => {
                self.tick(now);
                if !self.live.busy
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
            Msg::Clear => {
                self.entries.clear();
                self.render_log();
            }
            Msg::Console(console, action) => {
                if !action.is_edit() {
                    match console {
                        Console::Status => self.status.perform(action),
                        Console::Log => self.log.perform(action),
                    }
                }
            }
            Msg::Open(d) => {
                if d == Dialog::Confirm(Op::Delete) && self.dialog.is_none() {
                    self.selected = vec![self.data.current];
                }
                self.open(d);
            }
            Msg::Close => {
                self.dialog = match self.dialog {
                    Some(Dialog::Resize(_)) => Some(Dialog::List(List::Volumes)),
                    Some(Dialog::Logs(_)) => Some(Dialog::List(List::Pods)),
                    _ => None,
                }
            }
            Msg::Input(v) => self.input = v,
            Msg::Apply => self.apply_input(),
            Msg::Toggle(i, on) => {
                self.copied = false;
                self.selected.retain(|j| *j != i);
                if on {
                    self.selected.push(i);
                }
            }
            Msg::All(on) => {
                if let Some(Dialog::List(l)) = self.dialog {
                    self.copied = false;
                    self.selected = if on { self.indices(l) } else { vec![] };
                }
            }
            Msg::Confirm => self.confirm(),
            Msg::CopySsh(i) => {
                self.copied = true;
                return iced::clipboard::write(format!("ssh demo@pod-{i}.example.invalid"));
            }
        }
        Task::none()
    }

    pub(super) fn change_language(&mut self, language: crate::Language) {
        self.language = language;
        self.refresh();
        self.render_log();
    }

    fn open(&mut self, dialog: Dialog) {
        self.input = match dialog {
            Dialog::Rename => self.data.profile().name.clone(),
            Dialog::Resize(i) => {
                let Some(gb) = self.data.volumes.get(i).and_then(|v| v.gb) else {
                    return;
                };
                gb.to_string()
            }
            _ => String::new(),
        };
        if matches!(dialog, Dialog::List(_)) {
            self.selected.clear();
            self.copied = false;
        }
        self.dialog = Some(dialog);
    }

    fn select(&mut self, i: usize) {
        self.data.select(i);
        self.refresh();
        self.note(LogEntry::Selected(self.data.profile().name.clone()));
    }

    fn confirm(&mut self) {
        let op = match self.dialog {
            Some(Dialog::Confirm(Op::DeleteVolumes)) => {
                return self.open(Dialog::FinalVolumeDeletion);
            }
            Some(Dialog::FinalVolumeDeletion) => Op::DeleteVolumes,
            Some(Dialog::Confirm(op)) => op,
            _ => return,
        };
        match self.data.execute(op, &self.selected) {
            Ok(()) => self.note(LogEntry::Completed(op)),
            Err(_) => self.note(LogEntry::InvalidSelection),
        }
        self.dialog = None;
        self.refresh();
    }

    fn tick(&mut self, now: Instant) {
        let speed = match self.design {
            Design::Aurora => 1.,
            Design::Darkmode if self.starting.is_some() => 4.8,
            Design::Darkmode => 2.4,
            Design::Paper => 0.,
        };
        let elapsed = now.duration_since(self.last_frame).as_secs_f32();
        self.phase += elapsed.min(0.12) * speed;
        self.last_frame = now;
        if self.accounts.screen != crate::accounts::Screen::Demo {
            return;
        }
        if self
            .starting
            .is_some_and(|t| now.duration_since(t) >= Duration::from_secs(3))
        {
            self.starting = None;
            self.data.profiles[self.data.current].pod = Pod::Running;
            self.note(LogEntry::Ready);
            self.refresh();
        } else if self.options.auto
            && now.duration_since(self.last_check) >= Duration::from_secs(15)
        {
            self.refresh();
            self.note(LogEntry::AutoRefreshed);
        }
    }

    fn apply_input(&mut self) {
        match self.dialog {
            Some(Dialog::Rename) if self.data.valid_name(&self.input) => {
                self.data.profiles[self.data.current]
                    .name
                    .clone_from(&self.input);
                self.note(LogEntry::Renamed(self.input.clone()));
            }
            Some(Dialog::Resize(i)) => {
                let Some((gb, _)) = self.data.resize_cost(i, &self.input) else {
                    return;
                };
                self.data.volumes[i].gb = Some(gb);
                self.note(LogEntry::Resized(gb));
            }
            _ => return,
        }
        self.dialog = None;
        self.refresh();
    }
}
