//! `x`: makes a setting as if the user had never touched it.

use super::item::Item;
use super::{Act, SettingsScreen};
use crate::config::Change;

/// What the user can add, and so delete.
const THINGS: [&str; 4] = ["profiles", "agents", "own_checks", "commands"];

impl SettingsScreen {
    /// Makes the row as if the user had never touched it. What nothing would be
    /// left of is deleted, once `x` was pressed twice.
    pub(super) fn take_back(&mut self, doomed: Option<Vec<String>>) -> Act {
        let Some(item) = self.current().filter(|item| self.can_take_back(item)) else {
            return Act::None;
        };
        if self.deletes(&item) && doomed.as_ref() != Some(&item.path) {
            let used = item.path.first().is_some_and(|table| table == "profiles");
            let used = used.then(|| self.still_used(&item.path[1])).flatten();
            if used.is_none() {
                self.doomed = Some(item.path.clone());
            }
            let ask = || format!("Press x again to delete: {}", item.label);
            self.problem = Some(used.unwrap_or_else(ask));
            return Act::None;
        }
        let mut paths: Vec<_> = item.paths().cloned().collect();
        if self.deletes(&item) {
            paths.extend(self.belongings(&item));
        }
        let changes = paths.into_iter();
        let changes = changes.map(|path| Change { path, value: None });
        self.change(changes.collect(), None)
    }

    /// What the settings say about a thing in other places. It goes too, so
    /// that the next thing with this name begins anew.
    fn belongings(&self, item: &Item) -> Vec<Vec<String>> {
        let [table, name] = item.path.as_slice() else {
            return Vec::new();
        };
        let at = |path: &[&str]| path.iter().map(|key| (*key).to_owned()).collect();
        match table.as_str() {
            "agents" => vec![at(&["routing", name]), at(&["checks", name])],
            "own_checks" => {
                let config = self.config().into_iter();
                let agents = config.flat_map(|config| config.checks.keys());
                agents.map(|agent| at(&["checks", agent, name])).collect()
            }
            _ => Vec::new(),
        }
    }

    /// Whether `x` leaves nothing of what the row shows.
    pub fn deletes(&self, item: &Item) -> bool {
        let [table, _] = item.path.as_slice() else {
            return false;
        };
        let settings = self.known.as_ref().map(|known| &known.settings);
        THINGS.contains(&table.as_str())
            && settings.is_some_and(|settings| !settings.falls_back(self.scope(), &item.path))
    }

    /// Whether `x` does anything on the row with the cursor.
    pub fn can_take_back(&self, item: &Item) -> bool {
        let settings = self.known.as_ref().map(|known| &known.settings);
        let needed = settings.is_some_and(|settings| settings.needs(self.scope(), &item.path));
        self.sets(self.scope(), item) && !needed
    }
}
