#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
//! Application state. `view` renders it and `update` processes incoming messages.
mod accounts;
mod demo;
mod design;
mod domain;
mod i18n;
mod live;
mod log;
mod settings;
mod shortcuts;
#[cfg(test)]
mod tests;
mod update;
mod view;

use demo::{Demo, GROUPS, Op, Pod};
use design::Design;
use i18n::Language;
use iced::{
    Size, Subscription, time,
    widget::{
        image::Handle,
        text_editor::{Action, Content, Motion},
    },
    window,
};
use log::LogEntry;
use std::time::{Duration, Instant};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn logo() -> image::RgbaImage {
    image::load_from_memory(include_bytes!("../assets/runpod-icon-64.png"))
        .expect("embedded PNG")
        .into_rgba8()
}
fn main() -> iced::Result {
    if runpod_workflows::tunnel_helper() {
        return Ok(());
    }
    let arg = std::env::args_os().nth(1);
    let option = arg.as_deref().and_then(std::ffi::OsStr::to_str);
    if matches!(option, Some("--version" | "-V" | "--help" | "-h")) {
        #[cfg(windows)]
        // SAFETY: attach this GUI process to the invoking terminal for CLI output.
        unsafe {
            use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
        println!("Runpod Cockpit {VERSION}");
        if matches!(option, Some("--help" | "-h")) {
            println!(
                "Usage: runpod-cockpit [--demo | --version | --help]\n  --demo  Open the offline \
                    demo without connecting to Runpod"
            );
        }
        return Ok(());
    }
    if option == Some("--ssh-console") {
        let user = std::env::args_os().nth(2).unwrap_or_default();
        let identity = std::env::args_os()
            .nth(3)
            .unwrap_or_else(|| "OpenSSH".into());
        live::ssh::run_console(&user.to_string_lossy(), &identity.to_string_lossy());
        return Ok(());
    }
    let img = logo();
    let demo = option == Some("--demo");
    iced::application(
        move || if demo { App::demo() } else { App::new() },
        App::update,
        App::view,
    )
    .title("Runpod Cockpit")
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
enum Console {
    Status,
    Log,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum List {
    Pods,
    Volumes,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Dialog {
    List(List),
    Rename,
    Resize(usize),
    Confirm(Op),
    FinalVolumeDeletion,
    Commands,
    Logs(usize),
}
#[derive(Clone, Debug)]
enum Msg {
    Boot,
    PodStart(live::starts::Message),
    Shortcut(shortcuts::Shortcut),
    Live(live::Event),
    Account(accounts::Event),
    Theme(Design),
    Language(Language),
    Group(&'static str),
    Profile(String),
    Refresh,
    Start,
    Cancel,
    Fix,
    /// Navigate without changing the pod's runtime state.
    ShowProfile(usize),
    Retry(bool),
    Delay(String),
    Auto(bool),
    Tick(Instant),
    Clear,
    Console(Console, Action),
    Open(Dialog),
    Close,
    Input(String),
    Apply,
    Toggle(usize, bool),
    All(bool),
    Confirm,
    CopySsh(usize),
}
/// Start preferences of the offline demo.
#[derive(Debug)]
struct StartOptions {
    retry: bool,
    /// Seconds between retries as typed; validated before a start.
    delay: String,
    auto: bool,
}

impl Default for StartOptions {
    fn default() -> Self {
        Self {
            retry: true,
            delay: live::starts::DEFAULT_SECONDS.to_string(),
            auto: true,
        }
    }
}

#[derive(Debug)]
struct App {
    live: live::Dashboard,
    // Main window and data source
    boot_pending: bool,
    accounts: accounts::Accounts,
    language: Language,
    design: Design,
    icon: Handle,
    data: Demo,
    // Current dialog and its input
    dialog: Option<Dialog>,
    /// Indices in the current pod or volume list.
    selected: Vec<usize>,
    input: String,
    copied: bool,
    // Consoles and preferences
    status: Content,
    log: Content,
    entries: std::collections::VecDeque<LogEntry>,
    options: StartOptions,
    // Refresh, simulated startup and animation clocks
    last_check: Instant,
    starting: Option<Instant>,
    last_frame: Instant,
    phase: f32,
}
impl App {
    fn demo() -> Self {
        let mut app = Self::new();
        app.boot_pending = false;
        app.accounts.screen = accounts::Screen::Demo;
        app
    }

    fn new() -> Self {
        let img = logo();
        let now = Instant::now();
        let mut app = Self {
            live: live::Dashboard::default(),
            boot_pending: true,
            accounts: accounts::Accounts::new(),
            language: Language::load(),
            design: Design::load(),
            icon: Handle::from_rgba(img.width(), img.height(), img.into_raw()),
            data: Demo::default(),
            dialog: None,
            selected: vec![],
            input: String::new(),
            status: Content::new(),
            log: Content::new(),
            entries: std::collections::VecDeque::new(),
            options: StartOptions::default(),
            last_check: now,
            starting: None,
            last_frame: now,
            phase: 0.,
            copied: false,
        };
        app.refresh();
        app.note(LogEntry::Initial);
        app
    }

    fn subscription(&self) -> Subscription<Msg> {
        Subscription::batch([
            self.timer(),
            iced::keyboard::listen().filter_map(shortcuts::Shortcut::pressed),
            if self.boot_pending {
                time::every(Duration::from_millis(40)).map(|_| Msg::Boot)
            } else {
                Subscription::none()
            },
        ])
    }

    fn timer(&self) -> Subscription<Msg> {
        let dashboard = self.accounts.screen == accounts::Screen::Dashboard;
        let period = if dashboard && self.live.transfers.running() {
            200
        } else if self.design != Design::Paper {
            40
        } else if dashboard
            && (matches!(
                self.live.tab,
                live::Tab::Gpus | live::Tab::Pods | live::Tab::Profiles
            ) || self.live.starts.pending())
        {
            1000
        } else if self.accounts.screen != accounts::Screen::Demo {
            return Subscription::none();
        } else if self.starting.is_some() {
            200
        } else if self.options.auto {
            1000
        } else {
            return Subscription::none();
        };
        time::every(Duration::from_millis(period)).map(Msg::Tick)
    }

    fn refresh(&mut self) {
        let labels = self.language.labels();
        let p = self.data.profile();
        let v = &self.data.volumes[p.volume];
        self.status = Content::with_text(&format!(
            "{:<11}{}\n{:<11}{}\n{:<11}{}\n{:<11}{}\n\n{:<11}{}\n{:<11}{}\n{:<11}{}",
            labels.profile,
            p.name,
            labels.engine,
            p.engine,
            "Pod",
            labels.pod_state(p.pod),
            "GPU",
            p.gpu,
            labels.location,
            v.dc,
            labels.volume,
            v.gb.map_or(labels.removed.into(), |gb| format!("{} · {gb} GB", v.name)),
            "API",
            if p.pod == Pod::Running {
                labels.online
            } else {
                labels.offline
            }
        ));
        self.last_check = Instant::now();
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

    fn valid_delay(&self) -> bool {
        !self.options.retry
            || self
                .options
                .delay
                .parse::<u32>()
                .is_ok_and(|s| (5..=3600).contains(&s))
    }

    fn can_start(&self) -> bool {
        self.starting.is_none() && self.valid_delay() && self.data.can_start_profile()
    }
}
