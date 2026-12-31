//! The profiles that do the work, as the settings say and as the user changes
//! them in the popup.

use super::rows::{Seat, profile_of, setting};
use crate::config::{Change, Config, OwnAgents, Settings};
use crate::lean::doctor;
use std::collections::BTreeMap;

#[derive(Debug)]
pub(super) struct Profiles {
    config: Config,
    /// The names of the profiles to choose from.
    offered: Vec<String>,
    changed: BTreeMap<Seat, String>,
}

impl Profiles {
    pub(super) fn read(settings: &Settings) -> Result<Self, String> {
        let config = settings.config().map_err(|error| error.to_string())?;
        Ok(Self {
            offered: doctor::usable_profiles(&config),
            config,
            changed: BTreeMap::new(),
        })
    }

    /// The agents that the user added.
    pub(super) fn own_agents(&self) -> &OwnAgents {
        &self.config.agents
    }

    pub(super) fn of(&self, seat: &Seat) -> &str {
        let changed = self.changed.get(seat);
        changed.map_or_else(|| profile_of(&self.config, seat), String::as_str)
    }

    pub(super) fn is_changed(&self, seat: &Seat) -> bool {
        self.changed.contains_key(seat)
    }

    /// Gives the seat the profile that follows in the order of names. Returns
    /// whether there is another one.
    pub(super) fn next(&mut self, seat: Seat) -> bool {
        let next = following(&self.offered, self.of(&seat));
        if next == profile_of(&self.config, &seat) {
            self.changed.remove(&seat);
        } else {
            self.changed.insert(seat, next);
        }
        self.offered.len() > 1
    }

    /// What to save.
    pub(super) fn changes(&self) -> Vec<Change> {
        let changed = self.changed.iter();
        let changes = changed.map(|(seat, name)| Change::set(&setting(seat), name.as_str()));
        changes.collect()
    }
}

/// The name after `current`, and after the last one the first.
pub(in crate::lean::tui) fn following(names: &[String], current: &str) -> String {
    let at = names.iter().position(|name| name == current);
    let next = names.get(at.map_or(0, |at| at + 1)).or(names.first());
    next.map_or(current, String::as_str).to_owned()
}
