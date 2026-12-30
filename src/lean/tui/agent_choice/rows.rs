//! The agents in the popup: those that always work and those the user chooses.

use super::profiles::Seat;
use crate::config::{RoleKind, WorkKind};
use crate::lean::tasks::OptionalAgent;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Row {
    Planner,
    Workers,
    PlanReviewer,
    Optional(OptionalAgent),
}

/// Both forms of the code quality check share one row.
pub(super) const ROWS: [Row; 11] = [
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
pub(super) const PARTS: [(usize, &str); 3] =
    [(0, "Always"), (3, "Before coding"), (7, "After coding")];

impl Row {
    pub(super) fn optional(self) -> Option<OptionalAgent> {
        match self {
            Self::Optional(agent) => Some(agent),
            _ => None,
        }
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Planner => "Planner",
            Self::Workers => "Workers",
            Self::PlanReviewer => "Plan reviewer",
            Self::Optional(agent) => agent.title(),
        }
    }

    pub(super) fn purpose(self) -> &'static str {
        match self {
            Self::Planner => "Writes the plan.",
            Self::Workers => "Write the code. A reviewer checks the result of every task.",
            Self::PlanReviewer => {
                "Reviews the plan. Its profile also reviews all work for which the configuration names no other reviewer."
            }
            Self::Optional(agent) => agent.purpose(),
        }
    }

    /// The work whose profile the agent uses. The final audit has no work of its
    /// own and shares the profile of the plan reviewer.
    pub(super) fn seat(self) -> Seat {
        let own = match self {
            Self::Planner => Some(WorkKind::Planning),
            Self::Workers => Some(WorkKind::Implementation),
            Self::PlanReviewer => None,
            Self::Optional(agent) => agent.kind(),
        };
        own.map_or((WorkKind::Orchestration, RoleKind::Reviewer), |kind| {
            (kind, RoleKind::Executor)
        })
    }
}
