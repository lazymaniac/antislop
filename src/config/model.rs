//! Configuration types shared by routing and runtime setup.

use crate::lean::code_size::Limits;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Agy,
    Codex,
    Claude,
    Gemini,
    Opencode,
    Pi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkKind {
    /// Coordinates agents, task dependencies, and progress toward the overall goal.
    Orchestration,
    /// Compares realistic alternatives against common criteria and selects an approach.
    Options,
    /// Breaks the goal into actionable tasks with dependencies and completion criteria.
    Planning,
    /// Designs how components and interfaces fit the existing project structure.
    Architecture,
    /// Implements the requested behavior in the project's source files.
    Implementation,
    /// Improves code structure while preserving behavior and runs configured static analyzers.
    CodeQuality,
    /// Implements and runs tests that verify behavior through meaningful assertions.
    Testing,
    /// Assesses security threats and audits runtime, I/O, and memory performance.
    SecurityPerformance,
    /// Gathers evidence from sources to answer questions and resolve unknowns.
    Research,
    /// Produces documentation or other written content consistent with the brief and sources.
    Writing,
    /// Examines data and assumptions to derive reproducible conclusions.
    Analysis,
    /// Summarizes delivered results, usage instructions, limitations, and remaining risks.
    Delivery,
    /// Designs user-interface layouts, interaction flows and visual structure for the brief.
    UiDesign,
}

impl WorkKind {
    pub const ALL: [WorkKind; 13] = [
        WorkKind::Orchestration,
        WorkKind::Options,
        WorkKind::Planning,
        WorkKind::Architecture,
        WorkKind::Implementation,
        WorkKind::CodeQuality,
        WorkKind::Testing,
        WorkKind::SecurityPerformance,
        WorkKind::Research,
        WorkKind::Writing,
        WorkKind::Analysis,
        WorkKind::Delivery,
        WorkKind::UiDesign,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RoleKind {
    Executor,
    Reviewer,
    Orchestrator,
    /// Drafts the first plan from the agreed requirements.
    Planner,
}

impl ProviderKind {
    /// Pass the requested effort to the CLI; model-specific support is checked
    /// by the provider. Gemini has no native effort flag.
    pub fn native_effort(self, effort: Effort) -> Option<&'static str> {
        match self {
            Self::Codex | Self::Agy | Self::Claude | Self::Opencode | Self::Pi => {
                Some(match effort {
                    Effort::Low => "low",
                    Effort::Medium => "medium",
                    Effort::High => "high",
                    Effort::Xhigh => "xhigh",
                })
            }
            Self::Gemini => None,
        }
    }
}

/// Command line tokens for launching an agent CLI, specified either as a
/// whitespace-separated string (`"omlx launch codex"`) or an explicit array
/// (`["omlx", "launch", "codex"]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct CommandLine(pub Vec<String>);

impl CommandLine {
    pub(super) const EXPECTED: &'static str = "command must be a string or an array of strings";
}

impl<'de> Deserialize<'de> for CommandLine {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Text(String),
            Args(Vec<String>),
        }
        let expected = |_| serde::de::Error::custom(Self::EXPECTED);
        match Raw::deserialize(deserializer).map_err(expected)? {
            Raw::Text(text) => Ok(Self(text.split_whitespace().map(str::to_owned).collect())),
            Raw::Args(args) => Ok(Self(args)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderConfig {
    #[serde(default)]
    pub binary: PathBuf,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<CommandLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub provider: ProviderKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binary: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<CommandLine>,
    pub model: Option<String>,
    pub effort: Effort,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallback: Vec<String>,
}

/// The exceptions for one kind of work. What it leaves out follows the default.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleRouting {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrchestratorConfig {
    pub profile: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub local_commits: bool,
    /// Queue agent turns across roles and conversations instead of running them concurrently.
    #[serde(default)]
    pub single_agent: bool,
}

/// Checks the runtime runs on every committed code result before its review.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Verification {
    /// Shell commands, run in order from the root of the task's checkout.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<String>,
}

impl Verification {
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RiskCheck {
    pub id: String,
    pub problem: String,
    pub detect: String,
    /// What a code review judges with it; without a value the shipped entry of
    /// the same id decides, then the work kind.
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
            | WorkKind::UiDesign => Self::Code,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub schema_version: u32,
    pub providers: BTreeMap<ProviderKind, ProviderConfig>,
    pub profiles: BTreeMap<String, Profile>,
    pub orchestrator: OrchestratorConfig,
    /// The kinds of work whose profiles are not the default ones.
    #[serde(default)]
    pub routing: BTreeMap<WorkKind, RoleRouting>,
    pub policy: Policy,
    #[serde(default, skip_serializing_if = "Verification::is_empty")]
    pub verification: Verification,
    /// Whole-list overrides keyed by work kind. An omitted key inherits the
    /// shipped catalog; an explicitly empty vector disables that kind.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub review_risks: BTreeMap<WorkKind, Vec<RiskCheck>>,
    /// How large the code a task writes may get before it is sent back.
    #[serde(default, skip_serializing_if = "Limits::is_default")]
    pub code_size: Limits,
}
