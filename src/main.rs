#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
//! Application state. `view` renders it and `update` processes incoming messages.
mod accounts;
mod demo;
mod design;
mod domain;
mod i18n;
mod live;
mod settings;
mod shortcuts;
#[cfg(test)]
mod tests;
mod update;
mod view;

use design::Design;
use i18n::Language;
use iced::{Size, Subscription, time, widget::image::Handle, window};
use std::time::{Duration, Instant};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn logo() -> image::RgbaImage {
    image::load_from_memory(include_bytes!("../assets/runpod-icon-64.png"))
        .expect("embedded PNG")
        .into_rgba8()
}
/// Under WSL, open the window through X11 instead of Wayland.
///
/// WSLg's Wayland compositor has been seen to crash on the first pointer
/// click (WSLg 1.0.71), which closes the connection and ends the Cockpit.
/// Its X server is not affected. Without an X display nothing changes.
#[cfg(target_os = "linux")]
fn prefer_x11_under_wsl() {
    let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if (set("WSL_DISTRO_NAME") || set("WSL_INTEROP")) && set("DISPLAY") {
        // SAFETY: called first in `main`, before any other thread exists.
        unsafe {
            std::env::remove_var("WAYLAND_DISPLAY");
            std::env::remove_var("WAYLAND_SOCKET");
        }
    }
}

fn main() -> iced::Result {
    #[cfg(target_os = "linux")]
    prefer_x11_under_wsl();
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

#[derive(Clone, Debug)]
enum Msg {
    Boot,
    PodStart(live::starts::Message),
    Shortcut(shortcuts::Shortcut),
    Live(live::Event),
    Account(accounts::Event),
    Theme(Design),
    Language(Language),
    Tick(Instant),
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
    // Animation clock
    last_frame: Instant,
    phase: f32,
}
impl App {
    fn demo() -> Self {
        // The offline demo must not read local preferences or other files.
        Self::build(
            accounts::Accounts::demo(),
            demo::dashboard(),
            false,
            Language::English,
            Design::Aurora,
        )
    }

    fn new() -> Self {
        Self::build(
            accounts::Accounts::new(),
            live::Dashboard::default(),
            true,
            Language::load(),
            Design::load(),
        )
    }

    fn build(
        accounts: accounts::Accounts,
        live: live::Dashboard,
        boot_pending: bool,
        language: Language,
        design: Design,
    ) -> Self {
        let img = logo();
        Self {
            live,
            boot_pending,
            accounts,
            language,
            design,
            icon: Handle::from_rgba(img.width(), img.height(), img.into_raw()),
            last_frame: Instant::now(),
            phase: 0.,
        }
    }

    pub(crate) fn enter_demo(&mut self) {
        self.boot_pending = false;
        self.live = demo::dashboard();
        self.accounts.screen = accounts::Screen::Dashboard;
        self.accounts.session = Some(demo::session());
        self.accounts.form = accounts::Form::default();
        self.accounts.removal = None;
        self.accounts.error = None;
        self.accounts.busy = false;
        self.accounts.connecting = false;
    }

    pub(crate) fn is_demo(&self) -> bool {
        self.accounts
            .session
            .as_ref()
            .is_some_and(accounts::Session::is_demo)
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
            ) || self.live.starts.pending()
                || self
                    .live
                    .editor
                    .as_ref()
                    .is_some_and(|form| form.retry_wait.is_some()))
        {
            1000
        } else {
            return Subscription::none();
        };
        time::every(Duration::from_millis(period)).map(Msg::Tick)
    }
}
