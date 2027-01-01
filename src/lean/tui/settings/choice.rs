//! Choosing one of the values that a setting can have.

use super::SettingsScreen;
use super::agents::Agent;
use super::item::{Enter, Item};
use super::profiles::{effort_name, summary};
use super::programs::title;
use super::prompt::Question;
use crate::config::{Change, Config, Effort, ListingSource};
use crate::lean::agent;
use crate::lean::doctor::Presence;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean::tui) enum Choice {
    /// The program of this profile.
    Program(String),
    Model(String),
    Effort(String),
    /// The profile that an agent works with.
    Worker(Agent),
    /// The profile that reviews what an agent did.
    Reviewer(Agent),
}

impl Choice {
    pub fn title(&self) -> String {
        match self {
            Self::Program(name) => format!("Program of {name}"),
            Self::Model(name) => format!("Model of {name}"),
            Self::Effort(name) => format!("Effort of {name}"),
            Self::Worker(agent) => format!("Profile of {}", agent.title()),
            Self::Reviewer(agent) => format!("Reviewer of {}", agent.title()),
        }
    }
}

/// The value in effect is the one with a mark.
pub(super) fn value(
    label: impl Into<String>,
    about: impl Into<String>,
    (now, change): (bool, Change),
) -> Item {
    let mark = if now { "in use" } else { "" };
    let item = Item::new(label, about).noted(mark);
    item.enter(Enter::Take(change))
}

impl SettingsScreen {
    pub(super) fn choices(&self, config: &Config, choice: &Choice) -> Vec<Item> {
        match choice {
            Choice::Program(name) => self.programs_for(config, name),
            Choice::Model(name) => self.models_for(config, name),
            Choice::Effort(name) => efforts_for(config, name),
            Choice::Worker(agent) => {
                self.profiles_for(config, agent.profile(config), &agent.profile_path())
            }
            Choice::Reviewer(agent) => match agent.reviewer_path().zip(agent.reviewer(config)) {
                Some((path, now)) => self.profiles_for(config, now, &path),
                None => Vec::new(),
            },
        }
    }

    fn programs_for(&self, config: &Config, name: &str) -> Vec<Item> {
        let now = config.profiles.get(name).map(|profile| profile.provider);
        let installed = config.providers.keys().filter(|provider| {
            now == Some(**provider) || self.presence(**provider) != Some(&Presence::Missing)
        });
        let items = installed.map(|provider| {
            let path = ["profiles", name, "provider"];
            let change = Change::set(&path, agent::name(*provider));
            value(title(*provider), "", (now == Some(*provider), change))
        });
        items.collect()
    }

    fn models_for(&self, config: &Config, name: &str) -> Vec<Item> {
        let path = ["profiles", name, "model"];
        let now = config.profiles.get(name);
        let now = now.and_then(|profile| profile.model.as_deref());
        let none = value("its own model", "", (now.is_none(), Change::reset(&path)))
            .about("The one that is set in the program.");
        let typed = Item::new("another one…", "")
            .about("Type the name as the program expects it.")
            .enter(Enter::Ask(Question::Model(name.to_owned())));
        let launch = self.launch_of(name);
        let listing = launch.as_ref().and_then(|launch| self.listing(launch));
        let Some(listing) = listing else {
            let waiting = "The program is being asked for its models.";
            return vec![none.about(waiting), typed.about(waiting)];
        };
        let about = match (&listing.failure, &listing.source) {
            (Some(failure), _) => failure.clone(),
            (None, ListingSource::Catalog) => "Models known when this antislop was made.".into(),
            (None, ListingSource::Live) => String::new(),
        };
        let models = listing.models.iter().map(|model| {
            let change = Change::set(&path, model.as_str());
            value(model, "", (now == Some(model.as_str()), change)).about(about.clone())
        });
        [none, typed].into_iter().chain(models).collect()
    }

    fn profiles_for(&self, config: &Config, now: &str, path: &[String]) -> Vec<Item> {
        let names = self.offered_profiles(config).into_iter();
        let items = names.map(|name| {
            let summary = summary(&config.profiles[&name]);
            let path: Vec<_> = path.iter().map(String::as_str).collect();
            let change = Change::set(&path, name.as_str());
            value(&name, summary, (now == name, change))
        });
        items.collect()
    }
}

fn efforts_for(config: &Config, name: &str) -> Vec<Item> {
    let now = config.profiles.get(name).map(|profile| profile.effort);
    let efforts = [Effort::Low, Effort::Medium, Effort::High, Effort::Xhigh];
    let items = efforts.map(|effort| {
        let saved = toml::Value::try_from(effort).expect("an effort is a word");
        let change = Change::set(&["profiles", name, "effort"], saved);
        value(effort_name(effort), "", (now == Some(effort), change))
    });
    items.into()
}
