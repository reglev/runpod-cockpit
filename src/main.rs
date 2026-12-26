#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod demo;
mod design;
#[cfg(test)]
mod tests;
mod view;

use demo::{Demo, GROUPS, Pod};
use design::Design;
use iced::{
    Size, Subscription, Task, time,
    widget::{
        image::Handle,
        text_editor::{Action, Content, Motion},
    },
    window,
};
use std::time::{Duration, Instant};

fn logo() -> image::RgbaImage {
    image::load_from_memory(include_bytes!("../assets/runpod-icon-64.png"))
        .expect("embedded PNG")
        .into_rgba8()
}
fn main() -> iced::Result {
    let img = logo();
    iced::application(App::new, App::update, App::view)
        .title("Runpod Cockpit · UI-Demo")
        .window(window::Settings {
            size: Size::new(1180., 820.),
            min_size: Some(Size::new(860., 640.)),
            icon: window::icon::from_rgba(img.to_vec(), img.width(), img.height()).ok(),
            ..Default::default()
        })
        .theme(|app: &App| app.design.theme())
        .default_font(iced::Font::with_name("Fira Sans"))
        .subscription(App::subscription)
        .run()
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum List {
    Pods,
    Volumes,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Start,
    Stop,
    Restart,
    Delete,
    DeleteVolumes,
    Switch,
}
impl Op {
    fn label(self) -> &'static str {
        match self {
            Self::Start => "Starten",
            Self::Stop => "Stoppen",
            Self::Restart => "Neustart",
            Self::Delete | Self::DeleteVolumes => "Löschen",
            Self::Switch => "Profil wechseln",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Dialog {
    List(List),
    Rename,
    Resize(usize),
    Confirm(Op, bool),
    Commands,
    Logs(usize),
}
#[derive(Clone, Debug)]
enum Msg {
    Theme(Design),
    Group(&'static str),
    Profile(String),
    Refresh,
    Start,
    Cancel,
    Fix,
    Go(usize),
    Retry(bool),
    Delay(String),
    Auto(bool),
    Tick(Instant),
    Clear,
    Console(bool, Action),
    Open(Dialog),
    Close,
    Input(String),
    Apply,
    Toggle(usize, bool),
    All(bool),
    Confirm,
    CopySsh(usize),
}
struct App {
    design: Design,
    icon: Handle,
    data: Demo,
    dialog: Option<Dialog>,
    selected: Vec<usize>,
    input: String,
    status: Content,
    log: Content,
    retry: bool,
    delay: String,
    auto: bool,
    last_check: Instant,
    starting: Option<Instant>,
    last_frame: Instant,
    phase: f32,
    copied: bool,
}
impl App {
    fn new() -> Self {
        let img = logo();
        let now = Instant::now();
        let mut app = Self {
            design: Design::load(),
            icon: Handle::from_rgba(img.width(), img.height(), img.into_raw()),
            data: Demo::default(),
            dialog: None,
            selected: vec![],
            input: String::new(),
            status: Content::new(),
            log: Content::with_text(
                "[Demo] Lokale Beispieldaten geladen.\n[Pods] qwen-32b · NVIDIA A100 · EU-RO-1\n[vLLM] Modell geladen.\n[SSH] Tunnel bereit.\n[API] Server erreichbar.",
            ),
            retry: true,
            delay: "60".into(),
            auto: true,
            last_check: now,
            starting: None,
            last_frame: now,
            phase: 0.,
            copied: false,
        };
        app.refresh();
        app
    }
    fn subscription(&self) -> Subscription<Msg> {
        let period = if self.design != Design::Papier {
            40
        } else if self.starting.is_some() {
            200
        } else if self.auto {
            1000
        } else {
            return Subscription::none();
        };
        time::every(Duration::from_millis(period)).map(Msg::Tick)
    }
    fn refresh(&mut self) {
        let p = self.data.profile();
        let v = &self.data.volumes[p.volume];
        self.status = Content::with_text(&format!(
            "Profil     {}\nEngine     {}\nPod        {}\nGPU        {}\n\nStandort   {}\nVolume     {}\nAPI        {}",
            p.name,
            p.engine,
            p.pod.label(),
            p.gpu,
            v.dc,
            v.gb.map_or("Entfernt".into(), |gb| format!("{} · {gb} GB", v.name)),
            if p.pod == Pod::Running {
                "Erreichbar"
            } else {
                "Offline"
            }
        ));
        self.last_check = Instant::now();
    }
    fn note(&mut self, line: impl AsRef<str>) {
        let current = self.log.text();
        let line = line.as_ref();
        let start = current
            .match_indices('\n')
            .rev()
            .nth(198)
            .map_or(0, |(i, _)| i + 1);
        self.log = Content::with_text(&format!(
            "{}{}[Demo] {line}",
            &current[start..],
            if current.is_empty() { "" } else { "\n" }
        ));
        self.log.perform(Action::Move(Motion::DocumentEnd));
    }
    fn indices(&self, list: List) -> Vec<usize> {
        match list {
            List::Pods => self
                .data
                .profiles
                .iter()
                .enumerate()
                .filter(|(_, p)| p.pod != Pod::Missing)
                .map(|(i, _)| i)
                .collect(),
            List::Volumes => self
                .data
                .volumes
                .iter()
                .enumerate()
                .filter(|(_, v)| v.gb.is_some())
                .map(|(i, _)| i)
                .collect(),
        }
    }
    fn open(&mut self, dialog: Dialog) {
        self.input = match dialog {
            Dialog::Rename => self.data.profile().name.clone(),
            Dialog::Resize(i) => self.data.volumes[i].gb.unwrap().to_string(),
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
        self.note(format!("Profil: {}", self.data.profile().name));
    }
    fn confirm(&mut self, op: Op, second: bool) {
        if op == Op::DeleteVolumes && !second {
            self.open(Dialog::Confirm(op, true));
            return;
        }
        if op == Op::Switch {
            if let Some(i) = self.data.active_on_volume() {
                self.data.profiles[i].pod = Pod::Missing;
            }
            self.data.profiles[self.data.current].pod = Pod::Running;
        } else {
            for &i in &self.selected {
                if op == Op::DeleteVolumes {
                    self.data.volumes[i].gb = None;
                } else {
                    self.data.profiles[i].pod = match op {
                        Op::Delete => Pod::Missing,
                        Op::Stop => Pod::Stopped,
                        Op::Restart if self.data.profiles[i].engine == "vLLM" => Pod::Offline,
                        _ => Pod::Running,
                    };
                }
            }
        }
        self.note(format!("{} abgeschlossen.", op.label()));
        self.dialog = None;
        self.refresh();
    }
    fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Theme(d) => {
                self.design = d;
                if let Err(e) = d.save() {
                    self.note(format!("Design nicht gespeichert: {e}"));
                }
            }
            Msg::Group(_) | Msg::Profile(_) if self.starting.is_some() => (),
            Msg::Group(g) => self.select(self.data.last[usize::from(g == GROUPS[1])]),
            Msg::Profile(name) => {
                if let Some(i) = self
                    .data
                    .profiles
                    .iter()
                    .position(|p| p.group == self.data.profile().group && p.name == name)
                {
                    self.select(i)
                }
            }
            Msg::Go(i) => {
                self.dialog = None;
                self.selected.clear();
                self.select(i);
            }
            Msg::Refresh => {
                self.refresh();
                self.note("Ansicht aktualisiert.");
            }
            Msg::Start => {
                if self.data.active_on_volume().is_some() {
                    self.open(Dialog::Confirm(Op::Switch, false));
                } else {
                    self.starting = Some(Instant::now());
                    self.note("Pod wird gestartet …");
                }
            }
            Msg::Cancel => {
                self.starting = None;
                self.note("Start abgebrochen.");
            }
            Msg::Fix => {
                self.data.profiles[self.data.current].pod = Pod::Running;
                self.refresh();
                self.note("Tunnel wiederhergestellt.");
            }
            Msg::Retry(v) => self.retry = v,
            Msg::Delay(v) => self.delay = v,
            Msg::Auto(v) => self.auto = v,
            Msg::Tick(now) => {
                let speed = match self.design {
                    Design::Aurora => 0.74,
                    Design::Darkmode if self.starting.is_some() => 4.8,
                    Design::Darkmode => 2.4,
                    Design::Papier => 0.,
                };
                let elapsed = now.duration_since(self.last_frame).as_secs_f32();
                self.phase += elapsed.min(0.12) * speed;
                self.last_frame = now;
                if self
                    .starting
                    .is_some_and(|t| now.duration_since(t) >= Duration::from_secs(3))
                {
                    self.starting = None;
                    self.data.profiles[self.data.current].pod = Pod::Running;
                    self.note("Pod und Server bereit.");
                    self.refresh();
                } else if self.auto
                    && now.duration_since(self.last_check) >= Duration::from_secs(15)
                {
                    self.refresh();
                    self.note("Status automatisch aktualisiert.");
                }
            }
            Msg::Clear => self.log = Content::new(),
            Msg::Console(log, a) => {
                if !a.is_edit() {
                    if log { &mut self.log } else { &mut self.status }.perform(a)
                }
            }
            Msg::Open(d) => {
                if d == Dialog::Confirm(Op::Delete, false) && self.dialog.is_none() {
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
            Msg::Apply => {
                match self.dialog {
                    Some(Dialog::Rename) if self.data.valid_name(&self.input) => {
                        self.data.profiles[self.data.current].name = self.input.clone();
                        self.note(format!("Profil umbenannt: {}", self.input));
                    }
                    Some(Dialog::Resize(i)) => {
                        if let Some((gb, _)) = self.data.resize_cost(i, &self.input) {
                            self.data.volumes[i].gb = Some(gb);
                            self.note(format!("Volume auf {gb} GB vergrößert."));
                        } else {
                            return Task::none();
                        }
                    }
                    _ => return Task::none(),
                }
                self.dialog = None;
                self.refresh();
            }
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
            Msg::Confirm => {
                if let Some(Dialog::Confirm(op, second)) = self.dialog {
                    self.confirm(op, second)
                }
            }
            Msg::CopySsh(i) => {
                self.copied = true;
                return iced::clipboard::write(format!("ssh demo@pod-{i}.example.invalid"));
            }
        }
        Task::none()
    }
}
