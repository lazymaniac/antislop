//! The tabs of the panel and the pages that open from them.

use super::super::InputBuffer;
use super::super::view::flaw;
use super::agents::Agent;
use super::choice::Choice;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::lean::tui) enum Tab {
    #[default]
    Programs,
    Profiles,
    Agents,
    Checks,
    Project,
}

impl Tab {
    pub const ALL: [Self; 5] = [
        Self::Programs,
        Self::Profiles,
        Self::Agents,
        Self::Checks,
        Self::Project,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Programs => "Programs",
            Self::Profiles => "Profiles",
            Self::Agents => "Agents",
            Self::Checks => "Checks",
            Self::Project => "Project",
        }
    }

    /// What the tab is for.
    pub fn about(self) -> &'static str {
        match self {
            Self::Programs => "The agent CLIs on this computer that antislop can start.",
            Self::Profiles => {
                "A profile is a program with a model and an effort. Agents work with profiles."
            }
            Self::Agents => "Who does the work, and with which profile.",
            Self::Checks => "What reviewers look for. A check can be for several agents.",
            Self::Project => {
                "Commands that every change has to pass, size limits and how antislop works here."
            }
        }
    }

    /// Whether a project can have its own values.
    pub fn differs_by_project(self) -> bool {
        !matches!(self, Self::Programs | Self::Profiles)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean::tui) enum Page {
    Tab(Tab),
    /// One profile, by its name.
    Profile(String),
    /// The profiles that take over from this one.
    Fallbacks(String),
    Agent(Agent),
    /// One check, by its id, and the agents it is for.
    Check(String),
    /// All checks, to choose those of an agent.
    Library(Agent),
    /// One command of the project, by its number, and when it runs.
    Command(String),
    Choice(Choice),
}

impl Page {
    pub fn title(&self) -> String {
        match self {
            Self::Tab(tab) => tab.title().into(),
            Self::Profile(name) => name.clone(),
            Self::Fallbacks(name) => format!("When {name} cannot work"),
            Self::Agent(agent) => agent.title().into(),
            Self::Check(id) => flaw(id).map_or_else(|| format!("Check {id}"), str::to_owned),
            Self::Library(agent) => format!("Checks for {}", agent.title()),
            Self::Command(_) => "Command that has to pass".into(),
            Self::Choice(choice) => choice.title(),
        }
    }

    /// Whether its rows can be searched.
    pub fn is_searchable(&self) -> bool {
        match self {
            Self::Tab(tab) => *tab == Tab::Checks,
            Self::Library(_) | Self::Agent(_) => true,
            Self::Choice(choice) => matches!(choice, Choice::Model(_)),
            _ => false,
        }
    }
}

/// An open page and where the user is on it.
#[derive(Debug, Clone)]
pub(super) struct Place {
    pub page: Page,
    pub cursor: usize,
    pub search: InputBuffer,
    pub searching: bool,
}

impl Place {
    pub fn new(page: Page) -> Self {
        Self {
            page,
            cursor: 0,
            search: InputBuffer::new(),
            searching: false,
        }
    }
}
