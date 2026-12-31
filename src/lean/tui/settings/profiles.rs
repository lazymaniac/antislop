//! The profiles: which there are, what is in one, and who works with it.

use super::choice::Choice;
use super::item::{Enter, Item};
use super::page::Page;
use super::programs::title;
use super::prompt::Question;
use super::{Launch, SettingsScreen};
use crate::config::{Change, Config, Effort, Profile, ProfileUser};
use crate::lean::doctor::Presence;
use toml::Value;

pub(super) fn effort_name(effort: Effort) -> &'static str {
    match effort {
        Effort::Low => "low",
        Effort::Medium => "medium",
        Effort::High => "high",
        Effort::Xhigh => "very high",
    }
}

/// As in "Claude Code · opus · high".
pub(super) fn summary(profile: &Profile) -> String {
    let model = profile.model.as_deref().unwrap_or("its own model");
    let program = title(profile.provider);
    format!("{program} · {model} · {}", effort_name(profile.effort))
}

impl SettingsScreen {
    pub(super) fn profile_items(&self, config: &Config) -> Vec<Item> {
        let names = self.offered_profiles(config).into_iter();
        let items = names.map(|name| {
            let profile = &config.profiles[&name];
            Item::new(&name, summary(profile))
                .about(format!("Used by {}.", users(config, &name)))
                .at(&["profiles", &name])
                .enter(Enter::Open(Page::Profile(name.clone())))
        });
        items.collect()
    }

    /// The profiles that can work here, are in use or were made by the user.
    pub(super) fn offered_profiles(&self, config: &Config) -> Vec<String> {
        let settings = self.known.as_ref().map(|known| &known.settings.shared);
        let made = settings.and_then(|settings| settings.get("profiles")?.as_table());
        let offered = config.profiles.iter().filter(|(name, profile)| {
            self.presence(profile.provider) != Some(&Presence::Missing)
                || made.is_some_and(|made| made.contains_key(*name))
                || !config.users_of(name).is_empty()
        });
        offered.map(|(name, _)| name.clone()).collect()
    }

    pub(super) fn profile_page(&self, config: &Config, name: &str) -> Vec<Item> {
        let Some(profile) = config.profiles.get(name) else {
            return Vec::new();
        };
        let command = profile.command.as_ref();
        let own = command.map_or("as under Programs".into(), ToString::to_string);
        let fallback = match profile.fallback.is_empty() {
            true => "nobody".into(),
            false => profile.fallback.join(", then "),
        };
        let rest = [
            Item::new("Takes over", fallback)
                .about("Who goes on with the work when this profile cannot: its quota is used up, or its login has ended.")
                .at(&["profiles", name, "fallback"])
                .enter(Enter::Open(Page::Fallbacks(name.to_owned()))),
            Item::new("Command", own)
                .about("Starts the program in another way for this profile only.")
                .at(&["profiles", name, "command"])
                .enter(Enter::Ask(Question::ProfileCommand(name.to_owned()))),
            Item::new("Used by", users(config, name))
                .about("Agents get their profile in the tab Agents."),
        ];
        model_items(profile, name).into_iter().chain(rest).collect()
    }

    pub(super) fn fallback_items(&self, config: &Config, name: &str) -> Vec<Item> {
        let Some(profile) = config.profiles.get(name) else {
            return Vec::new();
        };
        let offered = self.offered_profiles(config);
        let others = offered.iter().filter(|other| *other != name);
        let items = others.map(|other| {
            let at = profile.fallback.iter().position(|taken| taken == other);
            let mut fallback = profile.fallback.clone();
            match at {
                Some(at) => drop(fallback.remove(at)),
                None => fallback.push(other.clone()),
            }
            let place = at.map_or(String::new(), |at| format!("{}. ", at + 1));
            let summary = summary(&config.profiles[other]);
            let path = ["profiles", name, "fallback"];
            let mut item = Item::switched(other, &path, at.is_some())
                .about("They take over in the order in which you tick them.");
            item.value = format!("{place}{summary}");
            if let Some(switch) = &mut item.switch {
                switch.change = Change::set(&path, fallback);
            }
            item
        });
        items.collect()
    }

    /// The changes that make a profile like `profile` with another name.
    pub(super) fn new_profile(name: &str, profile: &Profile) -> Vec<Change> {
        let profile = Value::try_from(profile).expect("a profile is a table");
        vec![Change::set(&["profiles", name], profile)]
    }

    /// How the program of a profile is started.
    pub(super) fn launch_of(&self, name: &str) -> Option<Launch> {
        let config = self.config()?;
        let profile = config.profiles.get(name)?;
        let shared = config.providers.get(&profile.provider)?;
        Some(Launch {
            provider: profile.provider,
            command: profile.command.as_ref().unwrap_or(&shared.command).clone(),
        })
    }

    pub(super) fn listing(&self, launch: &Launch) -> Option<&crate::config::ModelListing> {
        self.models.get(launch)
    }
}

/// Who works with a profile, in words.
pub(super) fn users(config: &Config, name: &str) -> String {
    let users = config.users_of(name).into_iter().map(|user| match user {
        ProfileUser::Orchestrator => "everybody without a profile of their own".into(),
        ProfileUser::Agent(name, role) => super::agents::seat_title(config, &(name, role)),
        ProfileUser::Profile(other) => format!("{other}, when it cannot work"),
    });
    let users: Vec<String> = users.collect();
    match users.is_empty() {
        true => "nobody".into(),
        false => users.join(", "),
    }
}

/// What a profile chooses from a list: the program, its model and the effort.
fn model_items(profile: &Profile, name: &str) -> [Item; 3] {
    let item = |label, value: &str, key, choice: Choice| {
        Item::new(label, value)
            .at(&["profiles", name, key])
            .enter(Enter::Open(Page::Choice(choice)))
    };
    let (program, effort) = (title(profile.provider), effort_name(profile.effort));
    let model = profile.model.as_deref().unwrap_or("its own model");
    let of = || name.to_owned();
    [
        item("Program", program, "provider", Choice::Program(of()))
            .about("The agent CLI that works."),
        item("Model", model, "model", Choice::Model(of()))
            .about("Without a model of its own the profile uses the one set in the program."),
        item("Effort", effort, "effort", Choice::Effort(of()))
            .about("How long the model thinks. More is slower and costs more."),
    ]
}
