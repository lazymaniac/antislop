//! The checks: what one is, and which of them are switched on.

use super::{CommandTime, Config, ProjectCommand, WorkKind};
use crate::lean::code_size::{Limits, Rule};
use serde::{Deserialize, Serialize};

/// The group of checks that every change of code has to pass, whoever wrote it.
pub const EVERY_CHANGE: &str = "every_change";

/// A check that the user wrote. Which agents it is for is in `Config::checks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnCheck {
    /// What must not be there.
    pub problem: String,
    /// How a reviewer finds it.
    pub detect: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RiskCheck {
    pub id: String,
    pub problem: String,
    pub detect: String,
    /// What a code review judges with it; without a value the work kind decides.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_review: Option<CodeReviewUse>,
}

/// What a code review, which has no task and no report, judges with a check.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodeReviewUse {
    Never,
    /// Every file that is no document.
    Code,
    /// As `Code`, but only in the review of a change.
    Change,
    Documents,
    #[default]
    All,
}

impl CodeReviewUse {
    /// The use of the checks of a work kind that do not name one. The other
    /// kinds judge a plan, a report or how a task went.
    pub fn of_kind(kind: WorkKind) -> Self {
        match kind {
            WorkKind::Architecture
            | WorkKind::Implementation
            | WorkKind::CodeQuality
            | WorkKind::Testing
            | WorkKind::SecurityPerformance
            | WorkKind::UiDesign
            | WorkKind::Custom => Self::Code,
            WorkKind::Writing => Self::Documents,
            WorkKind::Options
            | WorkKind::Planning
            | WorkKind::Research
            | WorkKind::Analysis
            | WorkKind::Delivery
            | WorkKind::Orchestration => Self::Never,
        }
    }

    /// Whether a code review judges the risk in documents (`true`), or in the
    /// files that are no documents (`false`).
    pub fn concerns(self, documents: bool) -> bool {
        match self {
            Self::Never => false,
            Self::Code | Self::Change => !documents,
            Self::Documents => documents,
            Self::All => true,
        }
    }
}

impl Config {
    /// The project's own commands that are switched on, in the order they run.
    pub fn commands(&self) -> Vec<String> {
        self.commands_where(|_| true)
    }

    /// Those of them that run at this time of a plan.
    pub fn commands_at(&self, when: CommandTime) -> Vec<String> {
        self.commands_where(|command| command.when == when)
    }

    fn commands_where(&self, wanted: impl Fn(&ProjectCommand) -> bool) -> Vec<String> {
        let enabled = self.commands.values().filter(|command| command.enabled);
        let wanted = enabled.filter(|command| wanted(command));
        wanted.map(|command| command.run.clone()).collect()
    }

    /// The largest values that need no attention, without the rules that are
    /// switched off.
    pub fn limits(&self) -> Limits {
        let off = |rule: &Rule| !self.has_check(EVERY_CHANGE, &rule.check_id(), true);
        Limits {
            off: Rule::ALL.into_iter().filter(off).collect(),
            ..self.code_size.clone()
        }
    }

    /// Whether `group` has the check `id`, which it has `by_default` or not.
    pub fn has_check(&self, group: &str, id: &str, by_default: bool) -> bool {
        let switched = self.checks.get(group).and_then(|checks| checks.get(id));
        switched.copied().unwrap_or(by_default)
    }
}
