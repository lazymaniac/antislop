//! The profiles that do the work, as the configuration says and as the user
//! changes them in the popup.

use super::super::config::{ConfigEditor, with_routing};
use crate::config::{Config, RoleKind, RoleRouting, WorkKind};
use serde_json::Value;

/// The work of an agent, whose profile the user can change.
pub(super) type Seat = (WorkKind, RoleKind);

#[derive(Debug)]
pub(super) struct Profiles {
    source: String,
    /// The file that `source` is the text of.
    pub(super) path: String,
    saved: Config,
    wanted: Config,
}

/// The new text of the configuration, and the revision it replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean::tui) struct ProfileEdit {
    pub toml: String,
    pub revision: String,
}

impl Profiles {
    pub(super) fn read(reply: Value) -> Result<Self, String> {
        let editor = ConfigEditor::from_reply(reply)?;
        let saved = Config::from_toml(&editor.base_source).map_err(|error| error.to_string())?;
        Ok(Self {
            source: editor.base_source,
            path: editor.path,
            wanted: saved.clone(),
            saved,
        })
    }

    pub(super) fn of(&self, seat: Seat) -> &str {
        in_effect(&self.wanted, seat)
    }

    pub(super) fn is_changed(&self, seat: Seat) -> bool {
        self.of(seat) != in_effect(&self.saved, seat)
    }

    /// Gives the seat the profile that follows in the order of names. Returns
    /// whether there is another one.
    pub(super) fn next(&mut self, seat: Seat) -> bool {
        let names: Vec<_> = self.wanted.profiles.keys().cloned().collect();
        let at = names.iter().position(|name| name == self.of(seat));
        let next = &names[at.map_or(0, |at| at + 1) % names.len()];
        self.name(seat, None);
        // A name that the file has beside the same default stays there.
        let own = named(&self.saved, seat) == Some(next);
        if own || self.of(seat) != next {
            self.name(seat, Some(next.clone()));
        }
        names.len() > 1
    }

    fn name(&mut self, (kind, role): Seat, profile: Option<String>) {
        let mut route = self.wanted.routing.remove(&kind).unwrap_or_default();
        if role == RoleKind::Reviewer {
            route.reviewer = profile;
        } else {
            route.executor = profile;
        }
        if route != RoleRouting::default() {
            self.wanted.routing.insert(kind, route);
        }
    }

    /// What to save, if the user changed a profile.
    pub(super) fn edit(&self) -> Result<Option<ProfileEdit>, String> {
        let toml = with_routing(&self.source, &self.saved.routing, &self.wanted.routing)?;
        let revision = crate::hash(&self.source);
        Ok((toml != self.source).then_some(ProfileEdit { toml, revision }))
    }
}

fn in_effect(config: &Config, (kind, role): Seat) -> &str {
    if role == RoleKind::Reviewer {
        config.reviewer_profile(kind)
    } else {
        config.executor_profile(kind)
    }
}

fn named(config: &Config, (kind, role): Seat) -> Option<&String> {
    let route = config.routing.get(&kind)?;
    if role == RoleKind::Reviewer {
        route.reviewer.as_ref()
    } else {
        route.executor.as_ref()
    }
}
