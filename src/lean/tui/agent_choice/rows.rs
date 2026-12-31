//! The agents in the popup: those that always work and those the user chooses.

use crate::config::{Config, OwnAgents, RoleKind, WorkKind};
use crate::lean::tasks::{OptionalAgent, work_kind_name};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean::tui) enum Row {
    Planner,
    Workers,
    PlanReviewer,
    Optional(OptionalAgent),
}

/// Those that antislop ships. Both forms of the code quality check share one row.
pub(in crate::lean::tui) static ROWS: [Row; 11] = [
    Row::Planner,
    Row::Workers,
    Row::PlanReviewer,
    Row::Optional(OptionalAgent::Analysis),
    Row::Optional(OptionalAgent::Architecture),
    Row::Optional(OptionalAgent::UiDesign),
    Row::Optional(OptionalAgent::Options),
    Row::Optional(OptionalAgent::CodeQuality),
    Row::Optional(OptionalAgent::Testing),
    Row::Optional(OptionalAgent::SecurityPerformance),
    Row::Optional(OptionalAgent::FinalAudit),
];

/// The first row of each part, and its heading.
pub(in crate::lean::tui) const PARTS: [(usize, &str); 3] =
    [(0, "Always"), (3, "Before coding"), (7, "After coding")];

/// All rows; the agents that the user added come last.
pub(in crate::lean::tui) fn rows(own: &OwnAgents) -> Vec<Row> {
    let own = own.keys().cloned().map(OptionalAgent::Own);
    ROWS.iter().cloned().chain(own.map(Row::Optional)).collect()
}

/// Where an agent, by its name in the settings, or its reviewer sits. The user
/// can change the profile there.
pub(in crate::lean::tui) type Seat = (String, RoleKind);

/// Where the settings name the profile of a seat.
pub(in crate::lean::tui) fn setting((agent, role): &Seat) -> [&str; 3] {
    let role = match role {
        RoleKind::Reviewer => "reviewer",
        _ => "executor",
    };
    ["routing", agent, role]
}

/// The name of the profile that a seat has.
pub(in crate::lean::tui) fn profile_of<'a>(config: &'a Config, (agent, role): &Seat) -> &'a str {
    match role {
        RoleKind::Reviewer => config.reviewer_profile(agent),
        _ => config.executor_profile(agent),
    }
}

impl Row {
    pub(super) fn optional(&self) -> Option<&OptionalAgent> {
        match self {
            Self::Optional(agent) => Some(agent),
            _ => None,
        }
    }

    pub(in crate::lean::tui) fn title(&self) -> &str {
        match self {
            Self::Planner => "Planner",
            Self::Workers => "Workers",
            Self::PlanReviewer => "Plan reviewer",
            Self::Optional(agent) => agent.title(),
        }
    }

    pub(in crate::lean::tui) fn purpose<'a>(&self, own: &'a OwnAgents) -> &'a str {
        match self {
            Self::Planner => "Writes the plan.",
            Self::Workers => "Write the code. A reviewer checks the result of every task.",
            Self::PlanReviewer => {
                "Reviews the plan. Its profile also reviews all work for which the settings name no other reviewer."
            }
            Self::Optional(OptionalAgent::Own(name)) => {
                own.get(name).map_or("", |agent| agent.task.as_str())
            }
            Self::Optional(agent) => agent.purpose(),
        }
    }

    /// The final audit does no tasks of its own and shares the profile of the
    /// plan reviewer.
    pub(in crate::lean::tui) fn seat(&self) -> Seat {
        let agent = match self {
            Self::Planner => work_kind_name(WorkKind::Planning),
            Self::Workers => work_kind_name(WorkKind::Implementation),
            Self::PlanReviewer | Self::Optional(OptionalAgent::FinalAudit) => {
                let plans = work_kind_name(WorkKind::Orchestration);
                return (plans.to_owned(), RoleKind::Reviewer);
            }
            Self::Optional(OptionalAgent::StaticChecks) => work_kind_name(WorkKind::CodeQuality),
            Self::Optional(agent) => agent.name(),
        };
        (agent.to_owned(), RoleKind::Executor)
    }
}
