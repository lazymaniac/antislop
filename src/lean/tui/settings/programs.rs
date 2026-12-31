//! The agent CLIs: whether they are here, and how they are started.

use super::SettingsScreen;
use super::item::{Enter, Item};
use super::prompt::Question;
use crate::config::{Config, ProviderKind};
use crate::lean::agent;
use crate::lean::doctor::Presence;

/// An agent CLI as it was found on this computer.
pub type Program = (ProviderKind, Presence);

/// The name that its maker gave it.
pub(in crate::lean::tui) fn title(provider: ProviderKind) -> &'static str {
    match provider {
        ProviderKind::Agy => "Agy",
        ProviderKind::Codex => "Codex",
        ProviderKind::Claude => "Claude Code",
        ProviderKind::Gemini => "Gemini CLI",
        ProviderKind::Opencode => "OpenCode",
        ProviderKind::Pi => "Pi",
    }
}

const READY: &str = "Agents can work with it. Enter changes the command that starts it.";
const NEEDS_SETUP: &str =
    "It is installed, but it cannot reach antislop yet. s sets it up; that is needed once.";
const MISSING: &str = "It was not found. Install it and sign in, then press r. If it is somewhere else, Enter changes the command.";

/// Gemini has one place for this on the whole machine, which only the
/// administrator can write.
pub(super) const GEMINI_SETUP: &str = "sudo antislop setup gemini";

impl SettingsScreen {
    pub(super) fn program_items(&self, config: &Config) -> Vec<Item> {
        let programs = config.providers.iter();
        let mut items: Vec<_> = programs
            .map(|(provider, settings)| {
                let command = settings.command.to_string();
                let name = agent::name(*provider);
                let (state, about) = self.state_of(*provider);
                let value = match command == name {
                    true => state,
                    false => format!("{state} · {command}"),
                };
                let path = ["providers", name, "command"];
                Item::new(title(*provider), value)
                    .about(about)
                    .at(&path)
                    .enter(Enter::Ask(Question::Program(*provider)))
            })
            .collect();
        items.sort_by_key(|item| item.value.starts_with("not installed"));
        items
    }

    /// What the row says, and what that means.
    fn state_of(&self, provider: ProviderKind) -> (String, &'static str) {
        match self.presence(provider) {
            None => ("looking for it".into(), READY),
            Some(Presence::Ready(version)) => (format!("ready · {version}"), READY),
            Some(Presence::NeedsSetup) => ("needs setup".into(), NEEDS_SETUP),
            Some(Presence::Missing) => ("not installed".into(), MISSING),
        }
    }

    pub(super) fn presence(&self, provider: ProviderKind) -> Option<&Presence> {
        let mut programs = self.programs.iter();
        let found = programs.find(|(program, _)| *program == provider);
        found.map(|(_, presence)| presence)
    }

    /// The program of the row with the cursor.
    pub(super) fn program_here(&self) -> Option<ProviderKind> {
        match self.current()?.enter {
            Enter::Ask(Question::Program(provider)) => Some(provider),
            _ => None,
        }
    }
}
