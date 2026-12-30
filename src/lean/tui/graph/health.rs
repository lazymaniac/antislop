use super::*;
use crate::lean::task_role;
use crate::lean::tui::view::Agent;

mod cards;
pub(super) use cards::{activity_line, card_lines, effect_lines};

/// How an agent is doing, which decides its icon and color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Health {
    Idle,
    Working,
    Waiting,
    Problem,
    Done,
}

impl Health {
    /// Every state, in the order the graph filter lists them.
    pub const ALL: [Self; 5] = [
        Self::Working,
        Self::Waiting,
        Self::Problem,
        Self::Idle,
        Self::Done,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Idle => "queued",
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Problem => "failed",
            Self::Done => "done",
        }
    }

    pub(in crate::lean::tui) fn stage_glyph(self, view: &View, key: &str, theme: &Theme) -> String {
        if self == Self::Waiting
            && let Some(position) = view.queued_position(key)
        {
            return format!("{position} {}", if theme.ascii { "||" } else { "⏸" });
        }
        theme.status_glyph(self.name()).into()
    }
}

fn activity_problem(agent: &Agent) -> bool {
    agent.activity.starts_with(['✗', '⚠'])
}

pub fn health(view: &View, key: &str) -> Health {
    let agent = view.agents.get(key);
    if view.queued_position(key).is_some() || agent.is_some_and(|a| a.parked.is_some()) {
        return Health::Waiting;
    }
    let Some((task, role)) = task_card(view, key) else {
        return match agent {
            Some(a) if a.running => Health::Working,
            Some(a) if activity_problem(a) => Health::Problem,
            Some(a) if a.turns > 0 => Health::Done,
            _ => Health::Idle,
        };
    };
    // A shared options card reflects both agents, whichever stage is selected.
    let peer = if role == Role::Pair {
        let other = if key.starts_with("worker:") {
            "reviewer"
        } else {
            "worker"
        };
        view.agents.get(&format!("{other}:{}", task.id))
    } else {
        None
    };
    if peer.is_some_and(|a| a.parked.is_some()) {
        return Health::Waiting;
    }
    let mut agents = agent.into_iter().chain(peer);
    let status = task.status.as_str();
    if agents.clone().any(activity_problem)
        || matches!(status, "failed" | "needs_user")
        || (status == "coordinating" && role != Role::Reviewer)
    {
        return Health::Problem;
    }
    if agents.any(|a| a.running) {
        return Health::Working;
    }
    // The worker is done when it hands a round to the reviewer.
    match (role, status) {
        (_, "approved") | (Role::Worker, "reviewing") => Health::Done,
        (_, "reviewing") | (Role::Worker | Role::Pair, "working") => Health::Working,
        (Role::Worker | Role::Pair, "waiting") => Health::Waiting,
        _ => Health::Idle,
    }
}

/// The CLI that runs this card's agent; on a shared options card the
/// reviewer's while it checks, else the worker's, else whichever ran before.
pub(super) fn provider_of<'a>(view: &'a View, key: &str) -> Option<&'a str> {
    let provider = |key: &str| {
        view.agents
            .get(key)
            .map(|agent| agent.provider.trim())
            .filter(|provider| !provider.is_empty())
    };
    match task_card(view, key) {
        Some((task, Role::Pair)) => {
            let id = &task.id;
            let (first, second) = if task.status == "reviewing" {
                ("reviewer", "worker")
            } else {
                ("worker", "reviewer")
            };
            provider(&format!("{first}:{id}")).or_else(|| provider(&format!("{second}:{id}")))
        }
        None if task_role(key).is_some() => None,
        _ => provider(key),
    }
}

/// Every provider a card's agents run on: both of a shared options card.
pub(super) fn providers_of<'a>(view: &'a View, key: &str) -> Vec<&'a str> {
    let Some((task, Role::Pair)) = task_card(view, key) else {
        return provider_of(view, key).into_iter().collect();
    };
    let id = task.id.as_str();
    ["worker", "reviewer"]
        .iter()
        .filter_map(|role| view.agents.get(&format!("{role}:{id}")))
        .map(|agent| agent.provider.trim())
        .filter(|provider| !provider.is_empty())
        .collect()
}

/// The providers the team's agents run on, sorted, for the graph filter.
pub fn providers(view: &View) -> Vec<String> {
    let mut found: Vec<String> = view
        .agents
        .values()
        .map(|agent| agent.provider.trim().to_owned())
        .filter(|provider| !provider.is_empty())
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

pub(super) fn describe(view: &View, key: &str, theme: &Theme) -> String {
    match task_card(view, key) {
        Some((task, Role::Worker | Role::Pair)) => taskinfo::worker_status(task),
        Some((task, Role::Reviewer)) => taskinfo::reviewer_status(task),
        None if task_role(key).is_some() => "?".into(),
        None => describe_agent(view, key, theme),
    }
}

fn describe_agent(view: &View, key: &str, theme: &Theme) -> String {
    let agent = view.agents.get(key);
    let working = health(view, key) == Health::Working;
    let doing = taskinfo::doing(view, key);
    let text = activity_label(agent, working);
    match doing {
        Some(doing) => format!("{text} {} {doing}", theme.chrome("·")),
        None => text,
    }
}

fn activity_label(agent: Option<&Agent>, working: bool) -> String {
    if working {
        return "working".to_owned();
    }
    let activity = agent
        .map_or("", |agent| agent.activity.as_str())
        .trim_start_matches(['✗', '⚠', '✓', ' ']);
    if activity.is_empty() {
        "idle".to_owned()
    } else {
        activity.to_owned()
    }
}

pub fn mark(status: &str) -> (&'static str, Color) {
    match status {
        "approved" => ("✓", super::super::theme::ayu::GREEN),
        "coordinating" | "needs_user" | "waiting" => ("!", super::super::theme::ayu::YELLOW),
        "failed" => ("✗", super::super::theme::ayu::RED),
        "skipped" | "cancelled" | "revised" => ("–", super::super::theme::ayu::DIM),
        "working" | "reviewing" => ("●", super::super::theme::ayu::BLUE),
        _ => ("○", super::super::theme::ayu::DIM),
    }
}
