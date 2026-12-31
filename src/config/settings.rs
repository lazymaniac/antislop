//! The settings as the application keeps them. What the user sets for every
//! project is in one file of the user's configuration directory; what one
//! project does differently is in the state directory of that project. Both
//! hold only what differs from the shipped settings, and only the application
//! writes them.

use super::Config;
use crate::lean::paths::write_user_text;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;
use toml::{Table, Value};

/// The name of both files.
pub const SETTINGS_FILE: &str = "settings.toml";

/// The keys whose value is the name of a profile.
const NAMES_PROFILE: [&str; 3] = ["profile", "executor", "reviewer"];

/// What the user can add and a project can differ in, with the parts that it is
/// never without.
const ADDED: [(&str, &[&str]); 3] = [
    ("agents", &["task"]),
    ("commands", &["run"]),
    ("own_checks", &["problem", "detect"]),
];

/// The same for profiles, which are the same in every project.
const PROFILES: (&str, &[&str]) = ("profiles", &["provider", "effort"]);

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    /// For every project.
    pub shared: Table,
    /// The exceptions of one project.
    pub project: Table,
}

/// Where a change holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Shared,
    Project,
}

/// A new value for the setting at `path`; without one the setting is as if the
/// user had never touched it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    pub path: Vec<String>,
    pub value: Option<Value>,
}

impl Change {
    pub fn set(path: &[&str], value: impl Into<Value>) -> Self {
        Self {
            value: Some(value.into()),
            ..Self::reset(path)
        }
    }

    pub fn reset(path: &[&str]) -> Self {
        Self {
            path: path.iter().map(|key| (*key).to_owned()).collect(),
            value: None,
        }
    }
}

impl Settings {
    /// Reads the file of the user and the one in the `state` of a project.
    pub fn load(shared: &Path, state: Option<&Path>) -> Result<Self> {
        let project = state.map(|state| read(&state.join(SETTINGS_FILE)));
        Ok(Self {
            shared: read(shared)?,
            project: project.transpose()?.unwrap_or_default(),
        })
    }

    /// Makes `changes` in the file of `scope`, unless they would leave settings
    /// that nothing could run with. Every antislop process may change the shared
    /// file, so nobody else writes between reading and writing it.
    pub fn change(
        shared: &Path,
        state: Option<&Path>,
        scope: Scope,
        changes: &[Change],
    ) -> Result<Self> {
        let _alone = lock_directory(shared)?;
        let mut settings = Self::load(shared, state)?;
        settings.apply(scope, changes)?;
        settings.config()?;
        let project = || state.map(|state| state.join(SETTINGS_FILE));
        let file = match scope {
            Scope::Shared => Some(shared.to_owned()),
            Scope::Project => project(),
        };
        let file = file.ok_or_else(|| Error::Invalid("no project to change".into()))?;
        write_user_text(&file, &settings.of(scope).to_string())?;
        Ok(settings)
    }

    /// What holds for the project.
    pub fn config(&self) -> Result<Config> {
        let mut settings = shipped();
        merge(&mut settings, self.shared.clone());
        let mut project = self.project.clone();
        if let Some(Value::Table(profiles)) = settings.get("profiles") {
            forget_lost_profiles(&mut project, profiles);
        }
        merge(&mut settings, project);
        forget_lost_things(&mut settings);
        let config: Config = settings
            .try_into()
            .map_err(|error| Error::Invalid(error.to_string()))?;
        config.validate()?;
        Ok(config)
    }

    pub fn of(&self, scope: Scope) -> &Table {
        match scope {
            Scope::Shared => &self.shared,
            Scope::Project => &self.project,
        }
    }

    /// Whether the user set the value at `path` in `scope`.
    pub fn sets(&self, scope: Scope, path: &[String]) -> bool {
        holds(self.of(scope), path)
    }

    /// Whether there is a value at `path` without what `scope` sets.
    pub fn falls_back(&self, scope: Scope, path: &[String]) -> bool {
        holds(&shipped(), path) || scope == Scope::Project && holds(&self.shared, path)
    }

    /// Whether something that the user added would be lost without the value at
    /// `path` in `scope`.
    pub fn needs(&self, scope: Scope, path: &[String]) -> bool {
        let [things, _, part] = path else {
            return false;
        };
        let mut added = ADDED.iter().chain([&PROFILES]);
        let needed = added.any(|(name, needed)| name == things && needed.contains(&part.as_str()));
        needed && !self.falls_back(scope, path)
    }

    pub fn apply(&mut self, scope: Scope, changes: &[Change]) -> Result<()> {
        let table = match scope {
            Scope::Shared => &mut self.shared,
            Scope::Project => &mut self.project,
        };
        for change in changes {
            match &change.value {
                Some(value) => set(table, &change.path, value.clone())?,
                None => reset(table, &change.path),
            }
        }
        Ok(())
    }
}

fn holds(table: &Table, path: &[String]) -> bool {
    let [key, rest @ ..] = path else { return true };
    match table.get(key) {
        Some(Value::Table(inner)) => holds(inner, rest),
        found => found.is_some() && rest.is_empty(),
    }
}

/// Locks the directory of `file` until the result is dropped.
fn lock_directory(file: &Path) -> Result<File> {
    let directory = file.parent().unwrap_or(Path::new("."));
    let directory = File::open(directory)?;
    directory.lock()?;
    Ok(directory)
}

fn shipped() -> Table {
    include_str!("default_settings.toml")
        .parse()
        .expect("the shipped settings are valid TOML")
}

/// A file that is not there yet changes nothing.
fn read(path: &Path) -> Result<Table> {
    let invalid =
        |error: &dyn std::fmt::Display| Error::Invalid(format!("{}: {error}", path.display()));
    match std::fs::read_to_string(path) {
        Ok(text) => text.parse().map_err(|error| invalid(&error)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Table::new()),
        Err(error) => Err(invalid(&error)),
    }
}

/// Puts `over` on top of `base`, key by key.
fn merge(base: &mut Table, over: Table) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(Value::Table(base)), Value::Table(over)) => merge(base, over),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

/// Drops the exceptions that name a profile which another project deleted
/// since, so that the shared choice holds again.
fn forget_lost_profiles(project: &mut Table, profiles: &Table) {
    project.retain(|key, value| match value {
        Value::Table(inner) => {
            forget_lost_profiles(inner, profiles);
            true
        }
        Value::String(name) => {
            !NAMES_PROFILE.iter().any(|naming| *key == **naming) || profiles.contains_key(name)
        }
        _ => true,
    });
}

/// Drops the exceptions for what another project deleted since: nothing but the
/// exception is left of it.
fn forget_lost_things(settings: &mut Table) {
    for (things, needed) in ADDED {
        if let Some(Value::Table(things)) = settings.get_mut(things) {
            things.retain(|_, thing| needed.iter().all(|part| thing.get(part).is_some()));
        }
    }
}

fn set(table: &mut Table, path: &[String], value: Value) -> Result<()> {
    match path {
        [] => Err(Error::Invalid("a setting needs a path".into())),
        [key] => {
            table.insert(key.clone(), value);
            Ok(())
        }
        [key, rest @ ..] => {
            let inner = table
                .entry(key.clone())
                .or_insert_with(|| Value::Table(Table::new()));
            let inner = inner.as_table_mut();
            let inner =
                inner.ok_or_else(|| Error::Invalid(format!("the setting {key} has no parts")))?;
            set(inner, rest, value)
        }
    }
}

/// Takes the setting out, and the tables that it leaves empty.
fn reset(table: &mut Table, path: &[String]) {
    let [key, rest @ ..] = path else { return };
    let inner = table.get_mut(key).and_then(Value::as_table_mut);
    let keep = inner.is_some_and(|inner| {
        reset(inner, rest);
        !rest.is_empty() && !inner.is_empty()
    });
    if !keep {
        table.remove(key);
    }
}

#[cfg(test)]
mod tests;
