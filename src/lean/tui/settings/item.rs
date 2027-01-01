//! A row of the panel. Every page is a list of them, so that all of it is
//! drawn, moved through and saved the same way.

use super::SettingsScreen;
use super::page::{Page, Tab};
use super::project::command_page;
use super::prompt::Question;
use crate::config::Change;

/// What Enter does on a row.
#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::lean::tui) enum Enter {
    /// The same as Space; nothing on a row without a checkbox.
    #[default]
    Switch,
    Open(Page),
    /// Asks for a text.
    Ask(Question),
    /// Saves this and goes back to the page before.
    Take(Change),
}

/// A checkbox, and what Space saves.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::lean::tui) struct Switch {
    pub on: bool,
    pub change: Change,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(in crate::lean::tui) struct Item {
    /// Rows with one heading stand together under it.
    pub heading: String,
    pub switch: Option<Switch>,
    pub label: String,
    pub value: String,
    /// Such as whose check it is.
    pub note: &'static str,
    /// What it is for, shown while the cursor is on the row.
    pub about: String,
    /// The setting that the row shows; `x` takes it back.
    pub path: Vec<String>,
    pub enter: Enter,
}

impl Item {
    pub fn new(label: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            ..Self::default()
        }
    }

    /// The setting at `path`, which is on or off.
    pub fn switched(label: impl Into<String>, path: &[&str], on: bool) -> Self {
        Self::new(label, "").with_switch(path, on)
    }

    pub fn with_switch(mut self, path: &[&str], on: bool) -> Self {
        let change = Change::set(path, !on);
        self.switch = Some(Switch { on, change });
        self
    }

    pub fn under(mut self, heading: impl Into<String>) -> Self {
        self.heading = heading.into();
        self
    }

    pub fn about(mut self, about: impl Into<String>) -> Self {
        self.about = about.into();
        self
    }

    pub fn at(mut self, path: &[impl AsRef<str>]) -> Self {
        self.path = path.iter().map(|key| key.as_ref().to_owned()).collect();
        self
    }

    pub fn enter(mut self, enter: Enter) -> Self {
        self.enter = enter;
        self
    }

    pub fn noted(mut self, note: &'static str) -> Self {
        self.note = note;
        self
    }

    /// Everything that `x` takes back.
    pub fn paths(&self) -> impl Iterator<Item = &Vec<String>> {
        let own = (!self.path.is_empty()).then_some(&self.path);
        let switch = self.switch.as_ref().map(|switch| &switch.change.path);
        own.into_iter().chain(switch)
    }

    fn matches(&self, words: &str) -> bool {
        let text = [&self.label, &self.value, &self.about].map(|text| text.to_lowercase());
        let mut words = words.split_whitespace();
        words.all(|word| text.iter().any(|text| text.contains(word)))
    }
}

impl SettingsScreen {
    /// The rows of the page on top that fit the search.
    pub fn items(&self) -> Vec<Item> {
        let Some(config) = self.config() else {
            return Vec::new();
        };
        let mut items = match self.page() {
            Page::Tab(Tab::Programs) => self.program_items(config),
            Page::Tab(Tab::Profiles) => self.profile_items(config),
            Page::Tab(Tab::Agents) => self.agent_items(config),
            Page::Tab(Tab::Checks) => self.check_items(config),
            Page::Tab(Tab::Project) => self.project_items(config),
            Page::Profile(name) => self.profile_page(config, name),
            Page::Fallbacks(name) => self.fallback_items(config, name),
            Page::Agent(agent) => self.agent_page(config, agent),
            Page::Check(id) => self.check_page(config, id),
            Page::Library(agent) => self.library_items(config, agent),
            Page::Command(number) => command_page(config, number),
            Page::Choice(choice) => self.choices(config, choice),
        };
        let words = self.search().text.to_lowercase();
        items.retain(|item| item.matches(&words));
        items
    }

    /// The row with the cursor.
    pub fn current(&self) -> Option<Item> {
        self.items().into_iter().nth(self.cursor())
    }
}
