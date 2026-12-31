//! The checks: every one there is, and which agents' work is reviewed for it.
//! A check is written once; each agent has it switched on or off.

use super::super::view::flaw;
use super::SettingsScreen;
use super::agents::{Agent, everyone};
use super::item::{Enter, Item};
use super::page::Page;
use super::prompt::{Question, Text};
use crate::config::review_risks::library;
use crate::config::{Change, Config, EVERY_CHANGE};
use crate::lean::tasks::{hygiene_obligations, work_kind_name};
use std::iter;

const OWN: &str = "Your checks";

/// Whose checks these are, by the name of an agent or of [`EVERY_CHANGE`].
fn heading(config: &Config, group: Option<&str>) -> String {
    let Some(group) = group else {
        return OWN.into();
    };
    let mut agents = everyone(config);
    let agent = agents.find(|(_, agent)| agent.name().as_deref() == Some(group));
    agent.map_or("Every code change".into(), |(_, agent)| {
        agent.title().to_owned()
    })
}

/// One check of the library.
struct Check {
    id: String,
    /// Whose it is unless the settings say otherwise; `None` for an own one.
    home: Option<&'static str>,
    problem: String,
    detect: String,
}

impl Check {
    /// The problem in a few words.
    fn words(&self) -> String {
        flaw(&self.id).map_or_else(|| self.problem.clone(), str::to_owned)
    }

    fn about(&self) -> String {
        match self.detect.is_empty() {
            true => self.problem.clone(),
            false => format!("{} How to find it: {}", self.problem, self.detect),
        }
    }

    fn is_on(&self, config: &Config, group: &str) -> bool {
        config.has_check(group, &self.id, self.home == Some(group))
    }

    /// Whether the work of `group` is reviewed for it.
    fn switch(&self, config: &Config, group: &str) -> Item {
        let path = ["checks", group, &self.id];
        let item = Item::switched(self.words(), &path, self.is_on(config, group));
        let note = if self.home.is_none() {
            "your check"
        } else {
            ""
        };
        item.about(self.about()).noted(note)
    }
}

/// Every check, the user's own first. Left out are those for work that no
/// agent here does.
fn everything(config: &Config) -> Vec<Check> {
    let every_change = hygiene_obligations().into_iter().map(|(id, text)| Check {
        id,
        home: Some(EVERY_CHANGE),
        problem: text,
        detect: String::new(),
    });
    let known = library(config).map(|(kind, check)| Check {
        id: check.id,
        home: kind.map(work_kind_name),
        problem: check.problem,
        detect: check.detect,
    });
    let mut checks: Vec<_> = every_change.chain(known).collect();
    let agents: Vec<_> = names(config).collect();
    let place = |check: &Check| match check.home {
        None => Some(0),
        Some(EVERY_CHANGE) => Some(1),
        Some(home) => {
            let mut agents = agents.iter();
            agents.position(|name| name == home).map(|at| at + 2)
        }
    };
    checks.retain(|check| place(check).is_some());
    checks.sort_by_key(place);
    checks
}

/// The agents that do tasks, as the settings call them.
fn names(config: &Config) -> impl Iterator<Item = String> {
    everyone(config).filter_map(|(_, agent)| agent.name())
}

/// The agents that have a check, in words. The one it stands under is left out
/// when there is no other.
fn users(config: &Config, check: &Check) -> String {
    let agents = everyone(config).filter_map(|(_, agent)| {
        let name = agent.name()?;
        let is_on = check.is_on(config, &name);
        is_on.then(|| agent.title().to_owned())
    });
    let agents = agents.collect::<Vec<_>>().join(", ");
    match agents.as_str() {
        "" => "nobody".into(),
        one if one == heading(config, check.home) => String::new(),
        _ => agents,
    }
}

impl SettingsScreen {
    pub(super) fn check_items(&self, config: &Config) -> Vec<Item> {
        let checks = everything(config).into_iter();
        let items = checks.map(|check| {
            let item = match check.home {
                Some(EVERY_CHANGE) => check.switch(config, EVERY_CHANGE),
                home => {
                    let item = Item::new(check.words(), users(config, &check))
                        .about(check.about())
                        .enter(Enter::Open(Page::Check(check.id.clone())));
                    match home {
                        None => item.at(&["own_checks", &check.id]),
                        Some(_) => item,
                    }
                }
            };
            item.under(heading(config, check.home))
        });
        items.collect()
    }

    /// The checks that an agent has, or has unless they are switched off.
    pub(super) fn checks_of(&self, config: &Config, agent: &str) -> Vec<Item> {
        let checks = everything(config).into_iter();
        let its = checks.filter(|check| check.home == Some(agent) || check.is_on(config, agent));
        let items = its.map(|check| {
            let page = Page::Check(check.id.clone());
            let item = check.switch(config, agent).under("Checks");
            item.enter(Enter::Open(page))
        });
        items.collect()
    }

    /// The checks that an agent can get beside those that are made for it.
    pub(super) fn library_items(&self, config: &Config, agent: &Agent) -> Vec<Item> {
        let Some(name) = agent.name() else {
            return Vec::new();
        };
        let checks = everything(config).into_iter();
        let others =
            checks.filter(|check| ![Some(EVERY_CHANGE), Some(&*name)].contains(&check.home));
        let items = others.map(|check| {
            let switch = check.switch(config, &name);
            switch.under(heading(config, check.home))
        });
        items.collect()
    }

    pub(super) fn check_page(&self, config: &Config, id: &str) -> Vec<Item> {
        let Some(check) = everything(config).into_iter().find(|check| check.id == id) else {
            return Vec::new();
        };
        let text = |label, value: &str, text: Text| {
            let item = Item::new(label, value).about(value);
            match check.home {
                Some(_) => item,
                None => item
                    .at(&["own_checks", id, text.key()])
                    .enter(Enter::Ask(Question::Check(id.to_owned(), text))),
            }
        };
        let agents = everyone(config).filter_map(|(_, agent)| {
            let name = agent.name()?;
            let path = ["checks", &name, id];
            let item = Item::switched(agent.title(), &path, check.is_on(config, &name));
            Some(item.under("Whose work is checked for it"))
        });
        iter::once(text("Problem", &check.problem, Text::Problem))
            .chain(iter::once(text(
                "How to find it",
                &check.detect,
                Text::Detect,
            )))
            .chain(agents)
            .collect()
    }

    /// The changes that write a new check, for `agent` if one is given.
    pub(super) fn new_check(
        &self,
        (problem, detect): (&str, &str),
        agent: Option<&Agent>,
    ) -> (String, Vec<Change>) {
        let id = self.free_id("own_checks");
        let at = |key| ["own_checks", id.as_str(), key];
        let mut changes = vec![
            Change::set(&at(Text::Problem.key()), problem),
            Change::set(&at(Text::Detect.key()), detect),
        ];
        let agent = agent.and_then(Agent::name);
        changes.extend(agent.map(|agent| Change::set(&["checks", &agent, &id], true)));
        (id, changes)
    }
}
