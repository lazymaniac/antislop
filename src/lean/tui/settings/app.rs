//! Connects the panel with the daemon and with the agent CLIs. Whatever takes
//! time runs in a thread and comes back as an update.

use super::super::keymap;
use super::super::*;
use super::programs::Program;
use super::{Act, Launch, SettingsScreen, Tab};
use crate::config::{Change, DISCOVERY_TIMEOUT, DiscoveryRun, Scope, Settings};
use crate::lean::daemon::{Client, ControlRequest};
use crate::lean::first_start::{FirstStart, first_start};
use crate::lean::{cli, doctor};
use ratatui::layout::Position;

/// A question to a CLI for its models. It ends when it is dropped.
pub(in crate::lean::tui) type ModelRun = DiscoveryRun;

/// What the panel hears back.
pub enum SettingsReply {
    /// The settings; `saved` after a change of them.
    Settings {
        saved: bool,
        result: std::result::Result<Settings, String>,
    },
    Programs(Vec<Program>),
    Models(Launch, crate::config::ModelListing),
    FirstStart(FirstStart),
}

/// Asks for the settings, or changes them.
pub(in crate::lean::tui) fn ask(
    client: &Client,
    request: ControlRequest,
) -> std::result::Result<Settings, String> {
    let reply = client.call(&Request::Control(request));
    let settings = reply.and_then(|reply| Ok(serde_json::from_value(reply)?));
    settings.map_err(|error: crate::Error| error.to_string())
}

/// The agent CLIs that are here, as the settings start them.
fn programs(client: &Client) -> SettingsReply {
    let settings = ask(client, ControlRequest::GetSettings);
    let config = settings.ok().and_then(|settings| settings.config().ok());
    let programs = config.map(|config| doctor::look_for_programs(&config));
    SettingsReply::Programs(programs.unwrap_or_default())
}

fn welcome(start: FirstStart) -> Option<String> {
    match start {
        FirstStart::Over => None,
        FirstStart::Chose(name) => Some(format!(
            "Welcome. {name} does all the work for now. Here you can give agents other programs and models; Esc starts."
        )),
        FirstStart::NothingFound => Some(
            "Welcome. No agent CLI was found on this computer. Install one of these, sign in, and press r."
                .into(),
        ),
    }
}

impl App {
    pub(in crate::lean::tui) fn open_settings(&mut self) {
        if let Some(cover) = self.landing_cover.as_mut() {
            cover.settings = false;
        }
        self.settings.get_or_insert_default().visible = true;
        self.read_settings();
    }

    /// Runs `task` in a thread and sends the panel what it returns.
    fn for_settings(&self, task: impl FnOnce(&Client) -> SettingsReply + Send + 'static) {
        let client = self.client.clone();
        let updates = self.updates.clone();
        std::thread::spawn(move || {
            let reply = task(&client);
            let project = client.state_dir().to_owned();
            let _ = updates.send(Update::Settings { project, reply });
        });
    }

    fn read_settings(&self) {
        self.for_settings(|client| SettingsReply::Settings {
            saved: false,
            result: ask(client, ControlRequest::GetSettings),
        });
        self.for_settings(programs);
    }

    /// Lets the first agent CLI that is ready do the work, if the user has
    /// never chosen one, and shows the panel.
    pub(in crate::lean::tui) fn begin_first_start(&self) {
        self.for_settings(|client| {
            let start = first_start(client).unwrap_or(FirstStart::Over);
            SettingsReply::FirstStart(start)
        });
    }

    pub(in crate::lean::tui) fn settings_key(&mut self, key: event::KeyEvent) {
        let Some(screen) = self.settings.as_mut() else {
            return;
        };
        if !screen.is_typing() && keymap::plain_char(key) == Some('?') {
            return self.show_help(Help::Config);
        }
        let act = screen.key(key);
        self.perform_settings(act);
    }

    pub(in crate::lean::tui) fn settings_mouse(
        &mut self,
        mouse: event::MouseEvent,
        highlight_only: bool,
    ) {
        let at = Position::new(mouse.column, mouse.row);
        let pressed = mouse.kind == MouseEventKind::Down(MouseButton::Left);
        let mut hints = self.chrome_keys.iter();
        if let Some(&(_, code, modifiers)) = hints.find(|(area, ..)| pressed && area.contains(at)) {
            return self.press_hint(code, modifiers, highlight_only);
        }
        let Some(screen) = self.settings.as_mut() else {
            return;
        };
        let act = match mouse.kind {
            MouseEventKind::ScrollUp => {
                screen.wheel(false);
                Act::None
            }
            MouseEventKind::ScrollDown => {
                screen.wheel(true);
                Act::None
            }
            _ if pressed => screen.click(at),
            _ => Act::None,
        };
        self.perform_settings(act);
    }

    fn perform_settings(&mut self, act: Act) {
        match act {
            Act::None => {}
            Act::Close => self.hide_settings(),
            Act::Change(scope, changes) => self.change_settings(scope, changes),
            Act::LookAgain => self.for_settings(programs),
            Act::ListModels(launch) => self.list_models(launch),
            Act::SetUpAgy => self.set_up_agy(),
            Act::Copy(text) => self.pending_clipboard = Some(text.to_owned()),
        }
    }

    fn change_settings(&self, scope: Scope, changes: Vec<Change>) {
        self.for_settings(move |client| SettingsReply::Settings {
            saved: true,
            result: ask(client, ControlRequest::ChangeSettings { scope, changes }),
        });
    }

    fn list_models(&mut self, launch: Launch) {
        let Some(command) = launch.command.split() else {
            return;
        };
        let updates = self.updates.clone();
        let project = self.client.state_dir().to_owned();
        let directory = self.projects.get(self.active_project);
        self.model_run = Some(DiscoveryRun::start(
            launch.provider,
            command,
            DISCOVERY_TIMEOUT,
            directory.map(|project| project.path.clone()),
            move |listing| {
                let reply = SettingsReply::Models(launch, listing);
                let _ = updates.send(Update::Settings { project, reply });
            },
        ));
    }

    fn set_up_agy(&self) {
        self.for_settings(|client| match cli::set_up_agy() {
            Ok(()) => programs(client),
            Err(error) => SettingsReply::Settings {
                saved: false,
                result: Err(error.to_string()),
            },
        });
    }

    /// An answer that comes after the user has left the project is dropped.
    pub(in crate::lean::tui) fn apply_settings(
        &mut self,
        project: std::path::PathBuf,
        reply: SettingsReply,
    ) {
        if project != self.client.state_dir() {
            return;
        }
        match (reply, &mut self.settings) {
            (SettingsReply::FirstStart(start), _) => self.welcome(start),
            (SettingsReply::Settings { saved, result }, Some(screen)) => {
                screen.show(result, saved);
                if saved {
                    self.go_on_after_saving();
                }
            }
            (SettingsReply::Programs(programs), Some(screen)) => screen.show_programs(programs),
            (SettingsReply::Models(launch, listing), Some(screen)) => {
                screen.show_models(launch, listing);
            }
            (_, None) => {}
        }
    }

    fn welcome(&mut self, start: FirstStart) {
        if let Some(welcome) = welcome(start) {
            self.open_settings();
            self.settings.get_or_insert_default().welcome = Some(welcome);
        }
    }

    fn go_on_after_saving(&mut self) {
        let tab = self.settings.as_ref().map(SettingsScreen::tab);
        // It may be a program that is started in another way now.
        if tab == Some(Tab::Programs) {
            self.for_settings(programs);
        }
        self.press_waiting();
    }

    /// Presses the keys that came while a change was being saved. One of them
    /// can start the next change, for which the others wait again.
    fn press_waiting(&mut self) {
        let screen = self.settings.as_mut();
        for key in screen.map_or_else(Vec::new, SettingsScreen::take_waiting) {
            if self.settings_visible() {
                self.settings_key(key);
            }
        }
    }

    pub(in crate::lean::tui) fn settings_visible(&self) -> bool {
        self.settings.as_ref().is_some_and(|screen| screen.visible)
    }

    pub(in crate::lean::tui) fn hide_settings(&mut self) {
        if let Some(screen) = self.settings.as_mut() {
            screen.visible = false;
        }
    }
}
