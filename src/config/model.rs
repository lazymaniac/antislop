//! Configuration types shared by routing and runtime setup.

use super::OwnCheck;
use crate::lean::code_size::Limits;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt;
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
    /// Does what the user wrote for an agent of their own.
    Custom,
}

impl WorkKind {
    /// The kinds that antislop ships an agent for.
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

/// What starts an agent CLI: the program, then its arguments.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CommandLine(pub Vec<String>);

impl CommandLine {
    /// The program and its arguments; `None` for a command of nothing.
    pub fn split(&self) -> Option<(PathBuf, Vec<String>)> {
        let (program, arguments) = self.0.split_first()?;
        Some((program.into(), arguments.to_vec()))
    }

    /// Reads a command as the user types it in a shell: spaces part the words,
    /// and quotes keep them together. `None` when a quote has no end.
    pub fn typed(text: &str) -> Option<Self> {
        let mut words = Vec::new();
        let mut word: Option<String> = None;
        let mut quote = None;
        for letter in text.chars() {
            match quote {
                Some(end) if letter == end => quote = None,
                None if matches!(letter, '\'' | '"') => {
                    quote = Some(letter);
                    word.get_or_insert_default();
                }
                None if letter.is_whitespace() => words.extend(word.take()),
                _ => word.get_or_insert_default().push(letter),
            }
        }
        words.extend(word);
        quote.is_none().then_some(Self(words))
    }
}

/// As [`CommandLine::typed`] reads it.
impl fmt::Display for CommandLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let words = self.0.iter().map(|word| {
            let special = |letter: char| letter.is_whitespace() || matches!(letter, '\'' | '"');
            match word.is_empty() || word.contains(special) {
                true => format!("'{}'", word.replace('\'', r#"'"'"'"#)),
                false => word.clone(),
            }
        });
        f.write_str(&words.collect::<Vec<_>>().join(" "))
    }
}

#[cfg(test)]
impl From<PathBuf> for CommandLine {
    fn from(program: PathBuf) -> Self {
        Self(vec![program.to_str().unwrap().to_owned()])
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderConfig {
    pub command: CommandLine,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub provider: ProviderKind,
    /// Starts the CLI in place of the provider's command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<CommandLine>,
    pub model: Option<String>,
    pub effort: Effort,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fallback: Vec<String>,
}

/// The profiles of one agent. What it leaves out follows the default.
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

/// A shell command that the runtime runs on committed code, from the root of
/// its checkout.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectCommand {
    pub run: String,
    #[serde(default = "switched_on")]
    pub enabled: bool,
    #[serde(default)]
    pub when: CommandTime,
}

/// When a command of the project runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandTime {
    /// On the result of every task that changes code, before its review.
    #[default]
    EveryTask,
    /// Once, on what all tasks of a plan built together, before its audit.
    PlanEnd,
}

fn switched_on() -> bool {
    true
}

/// An agent that the user added. It gets a task of its own once the code of a
/// plan is written. Like every agent it has its profiles in `Config::routing`
/// and its checks in `Config::checks`, under its name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnAgent {
    /// What it does, in the words of the user.
    pub task: String,
    #[serde(default)]
    pub changes_code: bool,
}

/// By name.
pub type OwnAgents = BTreeMap<String, OwnAgent>;

/// What holds for one project: the shipped settings with those of the user on
/// top. [`super::Settings`] puts them together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub providers: BTreeMap<ProviderKind, ProviderConfig>,
    pub profiles: BTreeMap<String, Profile>,
    pub orchestrator: OrchestratorConfig,
    #[serde(default)]
    pub agents: OwnAgents,
    /// The profiles of the agents that do not have the default ones. An agent is
    /// a kind of work or one of `agents`; other names mean nobody.
    #[serde(default)]
    pub routing: BTreeMap<String, RoleRouting>,
    pub policy: Policy,
    /// By number, in the order they run.
    #[serde(default)]
    pub commands: BTreeMap<String, ProjectCommand>,
    /// By id, like the shipped checks.
    #[serde(default)]
    pub own_checks: BTreeMap<String, OwnCheck>,
    /// The checks that are switched on or off for an agent, as in `routing`, or
    /// for [`super::EVERY_CHANGE`]. What is not named here is as shipped.
    #[serde(default)]
    pub checks: BTreeMap<String, BTreeMap<String, bool>>,
    /// How large the code a task writes may get before it is sent back.
    #[serde(default)]
    pub code_size: Limits,
}
