//! The agents: which profile each works with, who reviews it and what for.

use super::super::agent_choice::rows::{PARTS, Row, Seat, profile_of, rows, setting};
use super::SettingsScreen;
use super::choice::Choice;
use super::item::{Enter, Item};
use super::page::Page;
use super::prompt::Question;
use crate::config::{Config, RoleKind, WorkKind};
use crate::lean::tasks::{OptionalAgent, work_kind_name};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean::tui) enum Agent {
    /// Talks to the user. Its profile does all work that names no other one.
    Orchestrator,
    Team(Row),
    /// Tasks that a plan can have beside those of the team.
    Task(WorkKind),
}

const TASKS: [WorkKind; 4] = [
    WorkKind::Research,
    WorkKind::Writing,
    WorkKind::Planning,
    WorkKind::Delivery,
];

/// The agents under their headings. The final audit has no settings of its own.
pub(super) fn everyone(config: &Config) -> impl Iterator<Item = (&'static str, Agent)> {
    let heading = |at: usize| {
        let mut parts = PARTS.iter().rev();
        let part = parts.find(|(first, _)| *first <= at);
        part.map_or("", |(_, heading)| *heading)
    };
    let team = rows(&config.agents).into_iter().enumerate();
    let team = team.filter(|(_, row)| *row != Row::Optional(OptionalAgent::FinalAudit));
    let team = team.map(move |(at, row)| (heading(at), Agent::Team(row)));
    let tasks = TASKS.map(|kind| ("Other tasks of a plan", Agent::Task(kind)));
    std::iter::once((PARTS[0].1, Agent::Orchestrator))
        .chain(team)
        .chain(tasks)
}

/// The agent that sits in a seat, for a sentence.
pub(super) fn seat_title(config: &Config, seat: &Seat) -> String {
    let named = |agent: &Agent| agent.seat().as_ref() == Some(seat);
    if let Some((_, agent)) = everyone(config).find(|(_, agent)| named(agent)) {
        return agent.title().into();
    }
    let (name, _) = seat;
    let reviewed = |agent: &Agent| agent.name().as_ref() == Some(name);
    let agent = everyone(config).find(|(_, agent)| reviewed(agent));
    agent.map_or_else(
        || name.clone(),
        |(_, agent)| format!("the reviewer of {}", agent.title()),
    )
}

impl Agent {
    /// One that the user added.
    pub(super) fn own(name: &str) -> Self {
        Self::Team(Row::Optional(OptionalAgent::Own(name.to_owned())))
    }

    /// Its name if the user added it.
    pub(super) fn own_name(&self) -> Option<&str> {
        match self {
            Self::Team(Row::Optional(OptionalAgent::Own(name))) => Some(name),
            _ => None,
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Self::Orchestrator => "Orchestrator",
            Self::Team(row) => row.title(),
            Self::Task(WorkKind::Research) => "Research",
            Self::Task(WorkKind::Writing) => "Writing",
            Self::Task(WorkKind::Planning) => "Planning tasks",
            Self::Task(_) => "Delivery",
        }
    }

    fn purpose<'a>(&self, config: &'a Config) -> &'a str {
        match self {
            Self::Orchestrator => {
                "Talks to you and leads the others. Its profile also does the work of everybody who has none of their own."
            }
            Self::Team(row) => row.purpose(&config.agents),
            Self::Task(WorkKind::Research) => "Looks for answers in sources before others decide.",
            Self::Task(WorkKind::Writing) => "Writes documents instead of code.",
            Self::Task(WorkKind::Planning) => "Works out one part of a plan as a task of its own.",
            Self::Task(_) => "Sums up what was made, how to use it and what is left to do.",
        }
    }

    fn seat(&self) -> Option<Seat> {
        match self {
            Self::Orchestrator => None,
            Self::Team(row) => Some(row.seat()),
            Self::Task(kind) => Some((work_kind_name(*kind).to_owned(), RoleKind::Executor)),
        }
    }

    /// What the settings call it, if it does tasks. What the planner and the
    /// reviewer of the plan do is no task.
    pub(super) fn name(&self) -> Option<String> {
        match self {
            Self::Team(Row::Planner | Row::PlanReviewer) => None,
            _ => self.seat().map(|(name, _)| name),
        }
    }

    pub(super) fn profile_path(&self) -> Vec<String> {
        match self.seat() {
            Some(seat) => setting(&seat).map(str::to_owned).into(),
            None => vec!["orchestrator".to_owned(), "profile".to_owned()],
        }
    }

    pub(super) fn profile<'a>(&self, config: &'a Config) -> &'a str {
        match self.seat() {
            Some(seat) => profile_of(config, &seat),
            None => &config.orchestrator.profile,
        }
    }

    pub(super) fn reviewer_path(&self) -> Option<Vec<String>> {
        let seat = (self.name()?, RoleKind::Reviewer);
        Some(setting(&seat).map(str::to_owned).into())
    }

    /// The profile that reviews its tasks.
    pub(super) fn reviewer<'a>(&self, config: &'a Config) -> Option<&'a str> {
        self.name().map(|name| config.reviewer_profile(&name))
    }
}

impl SettingsScreen {
    pub(super) fn agent_items(&self, config: &Config) -> Vec<Item> {
        let items = everyone(config).map(|(heading, agent)| {
            let profile = agent.profile(config);
            let value = match agent.reviewer(config) {
                Some(reviewer) => format!("{profile} · reviewed by {reviewer}"),
                None => profile.to_owned(),
            };
            let item = Item::new(agent.title(), value)
                .under(heading)
                .about(agent.purpose(config));
            let item = match agent.own_name() {
                Some(name) => item.at(&["agents", name]).noted("your agent"),
                None => item.at(&agent.profile_path()),
            };
            item.enter(Enter::Open(Page::Agent(agent)))
        });
        items.collect()
    }

    pub(super) fn agent_page(&self, config: &Config, agent: &Agent) -> Vec<Item> {
        let own = agent.own_name().and_then(|name| own_items(config, name));
        let worker = Item::new("Profile", agent.profile(config))
            .about("The profile that it works with.")
            .at(&agent.profile_path())
            .enter(Enter::Open(Page::Choice(Choice::Worker(agent.clone()))));
        let reviewer = agent.reviewer_path().zip(agent.reviewer(config));
        let reviewer = reviewer.map(|(path, reviewer)| {
            Item::new("Reviewer", reviewer)
                .about("Checks the result of every task before it is accepted.")
                .at(&path)
                .enter(Enter::Open(Page::Choice(Choice::Reviewer(agent.clone()))))
        });
        let checks = agent.name().map(|name| self.checks_of(config, &name));
        let own = own.into_iter().flatten();
        own.chain([worker])
            .chain(reviewer)
            .chain(checks.into_iter().flatten())
            .collect()
    }

    /// The agent of the row with the cursor, or of the page.
    pub(super) fn agent_here(&self) -> Option<Agent> {
        let row = match self.page() {
            Page::Agent(agent) => return Some(agent.clone()),
            _ => self.current()?.enter,
        };
        match row {
            Enter::Open(Page::Agent(agent)) => Some(agent),
            _ => None,
        }
    }
}

/// What only an agent of the user's own can be told.
fn own_items(config: &Config, name: &str) -> Option<[Item; 2]> {
    let agent = config.agents.get(name)?;
    let task = Item::new("What it does", &agent.task)
        .about("It works once the code of a plan is written, when it is chosen for a goal.")
        .at(&["agents", name, "task"])
        .enter(Enter::Ask(Question::AgentTask(name.to_owned())));
    let path = ["agents", name, "changes_code"];
    let changes = Item::switched("May change code", &path, agent.changes_code)
        .about("Without it the agent only reports. With it, its changes pass the checks of every code change too.");
    Some([task, changes])
}
