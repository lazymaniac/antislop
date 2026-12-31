//! The keys that work where the panel is, for its last row.

use super::SettingsScreen;
use super::item::{Enter, Item};
use super::page::{Page, Tab};
use crate::config::Scope;
use crate::lean::doctor::Presence;

impl SettingsScreen {
    /// The keys that work here, the most useful first.
    pub fn keys(&self) -> Vec<&'static str> {
        if self.prompt.is_some() {
            return vec!["enter save", "esc cancel"];
        }
        if self.place().searching {
            return vec!["enter keep", "esc clear"];
        }
        let item = self.current().unwrap_or_default();
        let mut keys = row_keys(&item);
        keys.extend(self.page_keys());
        if self.can_take_back(&item) {
            keys.push(match self.scope() {
                _ if self.deletes(&item) => "x delete",
                Scope::Project => "x use shared",
                Scope::Shared => "x reset",
            });
        }
        if self.page().is_searchable() {
            keys.push("/ search");
        }
        keys.push("? help");
        keys.push(if self.places.len() > 1 {
            "esc back"
        } else {
            "esc close"
        });
        keys
    }

    fn page_keys(&self) -> Vec<&'static str> {
        match self.page() {
            Page::Tab(Tab::Programs) => {
                let program = self.program_here();
                let presence = program.and_then(|program| self.presence(program));
                let setup = presence == Some(&Presence::NeedsSetup);
                let setup = setup.then_some("s set up");
                setup.into_iter().chain(["r look again"]).collect()
            }
            Page::Tab(Tab::Profiles) => vec!["n new"],
            Page::Profile(_) => vec!["y copy"],
            Page::Tab(Tab::Agents) => vec!["n new agent", "p next profile"],
            Page::Agent(agent) if agent.name().is_some() => {
                vec!["p next profile", "a add a check", "n new check"]
            }
            Page::Tab(Tab::Checks) => vec!["n new check"],
            Page::Tab(Tab::Project) => vec!["n new command"],
            _ => Vec::new(),
        }
    }
}

/// What Enter and Space do on a row.
fn row_keys(item: &Item) -> Vec<&'static str> {
    let enter = match (&item.enter, &item.switch) {
        (Enter::Switch, None) => "↑/↓ move",
        (Enter::Switch, Some(_)) => return vec!["space on/off"],
        (Enter::Open(_), _) => "enter open",
        (Enter::Ask(_), _) => "enter change",
        (Enter::Take(_), _) => "enter choose",
    };
    let space = item.switch.as_ref().map(|_| "space on/off");
    [enter].into_iter().chain(space).collect()
}
