use super::*;
use crate::lean::task_role;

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
}

pub(in crate::lean::tui) fn stage_glyph(view: &View, key: &str, theme: &Theme) -> String {
    view.queued_position(key).map_or_else(
        || theme.status_glyph(health(view, key).name()).into(),
        |position| format!("{position} {}", if theme.ascii { "||" } else { "⏸" }),
    )
}

pub fn health(view: &View, key: &str) -> Health {
    if view.queued_position(key).is_some() || parked(view, key) {
        return Health::Waiting;
    }
    match task_card(view, key) {
        Some((task, Role::Worker)) => worker_health(view, task),
        Some((task, Role::Reviewer)) => reviewer_health(view, task),
        Some((task, Role::Pair)) => task_health(view, task),
        None => admin_health(view, key),
    }
}

fn parked(view: &View, key: &str) -> bool {
    let parked = |key: &str| view.agents.get(key).is_some_and(|a| a.parked.is_some());
    match task_card(view, key) {
        Some((task, Role::Worker)) => parked(&format!("worker:{}", task.id)),
        Some((task, Role::Reviewer)) => parked(&format!("reviewer:{}", task.id)),
        Some((task, Role::Pair)) => ["worker", "reviewer"]
            .iter()
            .any(|role| parked(&format!("{role}:{}", task.id))),
        None => parked(key),
    }
}

/// Whether the agent runs a turn, and whether its last one went wrong.
fn agent_flags(view: &View, key: &str) -> (bool, bool) {
    view.agents.get(key).map_or((false, false), |agent| {
        (
            agent.running,
            agent.activity.starts_with('✗') || agent.activity.starts_with('⚠'),
        )
    })
}

/// The worker is done once its round is handed to the reviewer.
fn worker_health(view: &View, task: &TaskRow) -> Health {
    let (running, problem) = agent_flags(view, &format!("worker:{}", task.id));
    if problem
        || matches!(
            task.status.as_str(),
            "failed" | "coordinating" | "needs_user"
        )
    {
        return Health::Problem;
    }
    if running {
        return Health::Working;
    }
    match task.status.as_str() {
        "waiting" => Health::Waiting,
        "working" => Health::Working,
        "approved" | "reviewing" => Health::Done,
        _ => Health::Idle,
    }
}

/// The reviewer waits for the worker until a round reaches it.
fn reviewer_health(view: &View, task: &TaskRow) -> Health {
    let (running, problem) = agent_flags(view, &format!("reviewer:{}", task.id));
    if problem || matches!(task.status.as_str(), "failed" | "needs_user") {
        return Health::Problem;
    }
    if running {
        return Health::Working;
    }
    match task.status.as_str() {
        "reviewing" => Health::Working,
        "approved" => Health::Done,
        _ => Health::Idle,
    }
}

fn task_health(view: &View, task: &TaskRow) -> Health {
    let id = task.id.as_str();
    if task_problem(view, task, id) {
        return Health::Problem;
    }
    if task_running(view, id) {
        return Health::Working;
    }
    match task.status.as_str() {
        "waiting" => Health::Waiting,
        "approved" => Health::Done,
        "working" | "reviewing" => Health::Working,
        _ => Health::Idle,
    }
}

fn task_problem(view: &View, task: &TaskRow, id: &str) -> bool {
    matches!(
        task.status.as_str(),
        "failed" | "coordinating" | "needs_user"
    ) || ["worker", "reviewer"].iter().any(|role| {
        view.agents
            .get(&format!("{role}:{id}"))
            .is_some_and(|agent| agent.activity.starts_with('✗') || agent.activity.starts_with('⚠'))
    })
}

fn task_running(view: &View, id: &str) -> bool {
    ["worker", "reviewer"].iter().any(|role| {
        view.agents
            .get(&format!("{role}:{id}"))
            .is_some_and(|agent| agent.running)
    })
}

fn admin_health(view: &View, key: &str) -> Health {
    let members = card_members(view, key);
    let agents: Vec<_> = members
        .iter()
        .filter_map(|member| view.agents.get(*member))
        .collect();
    if agents.iter().any(|agent| agent.running) {
        Health::Working
    } else if current_round(view, &members)
        .and_then(|round| view.agents.get(round))
        .is_some_and(|agent| agent.activity.starts_with('✗') || agent.activity.starts_with('⚠'))
    {
        Health::Problem
    } else if agents.iter().any(|agent| agent.turns > 0) {
        Health::Done
    } else {
        Health::Idle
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
        Some((_, Role::Worker | Role::Reviewer)) => return provider(key),
        None if task_role(key).is_some() => return None,
        _ => {}
    }
    if let Some((id, _)) = task_role(key) {
        let task = view.tasks.iter().find(|task| task.id == id)?;
        let (first, second) = if task.status == "reviewing" {
            ("reviewer", "worker")
        } else {
            ("worker", "reviewer")
        };
        return provider(&format!("{first}:{id}")).or_else(|| provider(&format!("{second}:{id}")));
    }
    let members = card_members(view, key);
    provider(current_round(view, &members).unwrap_or(key))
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
    let members = card_members(view, key);
    let round = current_round(view, &members);
    let agent = round.or(Some(key)).and_then(|round| view.agents.get(round));
    let working = health(view, key) == Health::Working;
    let doing = taskinfo::doing(view, round.unwrap_or(key));
    let text = activity_label(agent, working);
    match doing {
        Some(doing) => format!("{text} {} {doing}", theme.chrome("·")),
        None => text,
    }
}

fn activity_label(agent: Option<&super::super::view::Agent>, working: bool) -> String {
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
