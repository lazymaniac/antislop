//! The agents a goal can do without, and the ones the user chose for it.

use super::GATES;
use crate::config::WorkKind;
use crate::lean::prompts;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// An agent that works on a goal only when it is chosen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OptionalAgent {
    Analysis,
    Architecture,
    UiDesign,
    Options,
    /// `CodeQuality` cut down to formatting, compiling and linting.
    StaticChecks,
    CodeQuality,
    Testing,
    SecurityPerformance,
    FinalAudit,
}

impl OptionalAgent {
    /// In the order they work.
    pub const ALL: [Self; 9] = [
        Self::Analysis,
        Self::Architecture,
        Self::UiDesign,
        Self::Options,
        Self::StaticChecks,
        Self::CodeQuality,
        Self::Testing,
        Self::SecurityPerformance,
        Self::FinalAudit,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Analysis => "analysis",
            Self::Architecture => "architecture",
            Self::UiDesign => "ui_design",
            Self::Options => "options",
            Self::StaticChecks => "static_checks",
            Self::CodeQuality => "code_quality",
            Self::Testing => "testing",
            Self::SecurityPerformance => "security_performance",
            Self::FinalAudit => "final_audit",
        }
    }

    /// What the user reads.
    pub fn title(self) -> &'static str {
        match self {
            Self::Analysis => "Impact analysis",
            Self::Architecture => "Solution design",
            Self::UiDesign => "UI design",
            Self::Options => "Compare options",
            Self::StaticChecks => "Static checks",
            Self::CodeQuality => "Code quality",
            Self::Testing => "Regression and edge cases",
            Self::SecurityPerformance => "Security and performance",
            Self::FinalAudit => "Final audit",
        }
    }

    /// The work whose configured route does the agent's job.
    pub fn kind(self) -> Option<WorkKind> {
        match self {
            Self::Analysis => Some(WorkKind::Analysis),
            Self::Architecture => Some(WorkKind::Architecture),
            Self::UiDesign => Some(WorkKind::UiDesign),
            Self::Options => Some(WorkKind::Options),
            Self::StaticChecks | Self::CodeQuality => Some(WorkKind::CodeQuality),
            Self::Testing => Some(WorkKind::Testing),
            Self::SecurityPerformance => Some(WorkKind::SecurityPerformance),
            Self::FinalAudit => None,
        }
    }

    /// What the agent does and which work needs it.
    pub fn purpose(self) -> &'static str {
        match self {
            Self::Analysis => prompts::ANALYSIS_PURPOSE,
            Self::Architecture => prompts::ARCHITECTURE_PURPOSE,
            Self::UiDesign => prompts::UI_DESIGN_PURPOSE,
            Self::Options => prompts::OPTIONS_PURPOSE,
            Self::StaticChecks => prompts::STATIC_CHECKS_PURPOSE,
            Self::CodeQuality => prompts::CODE_QUALITY_PURPOSE,
            Self::Testing => prompts::TESTING_PURPOSE,
            Self::SecurityPerformance => prompts::SECURITY_PERFORMANCE_PURPOSE,
            Self::FinalAudit => prompts::FINAL_AUDIT_PURPOSE,
        }
    }

    /// What an agent that prepares the plan does and why, for the user.
    pub fn role(self) -> Option<&'static str> {
        match self {
            Self::Analysis => Some(prompts::PLANNING_ANALYSIS_ROLE),
            Self::Architecture => Some(prompts::PLANNING_ARCHITECTURE_ROLE),
            Self::UiDesign => Some(prompts::PLANNING_UI_DESIGN_ROLE),
            _ => None,
        }
    }

    /// Whether the agent reports to the planner, so that it is of no use once
    /// planning has started.
    pub fn prepares_plan(self) -> bool {
        matches!(self, Self::Analysis | Self::Architecture | Self::UiDesign)
    }

    fn bit(self) -> u16 {
        1 << self as u16
    }
}

impl FromStr for OptionalAgent {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self> {
        let known = Self::ALL.into_iter().find(|agent| agent.name() == name);
        known.ok_or_else(|| {
            let names = Self::ALL.map(Self::name).join(", ");
            Error::Invalid(format!("unknown agent `{name}`; choose from: {names}"))
        })
    }
}

/// An agent the orchestrator suggests for a goal, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SuggestedAgent {
    pub agent: OptionalAgent,
    #[serde(default)]
    pub reason: String,
}

/// Work that may lack a `[routing.<kind>]` table of its own: it then takes the
/// route of research or analysis.
pub const OPTIONAL_ROUTES: &[WorkKind] = &[WorkKind::UiDesign];

/// The chosen agents. Never holds both forms of the code quality check, nor a
/// design without the analysis it builds on.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<OptionalAgent>", into = "Vec<OptionalAgent>")]
pub struct AgentSet(u16);

impl AgentSet {
    pub const NONE: Self = Self(0);

    pub fn all() -> Self {
        OptionalAgent::ALL.into_iter().collect()
    }

    pub fn has(self, agent: OptionalAgent) -> bool {
        self.0 & agent.bit() != 0
    }

    pub fn with(self, agent: OptionalAgent) -> Self {
        let rest = match agent {
            OptionalAgent::StaticChecks => self.without(OptionalAgent::CodeQuality),
            OptionalAgent::CodeQuality => self.without(OptionalAgent::StaticChecks),
            OptionalAgent::Architecture => self.with(OptionalAgent::Analysis),
            _ => self,
        };
        Self(rest.0 | agent.bit())
    }

    pub fn without(self, agent: OptionalAgent) -> Self {
        let rest = match agent {
            OptionalAgent::Analysis => self.without(OptionalAgent::Architecture),
            _ => self,
        };
        Self(rest.0 & !agent.bit())
    }

    pub fn iter(self) -> impl Iterator<Item = OptionalAgent> {
        let all = OptionalAgent::ALL.into_iter();
        all.filter(move |agent| self.has(*agent))
    }

    /// Whether the agent for this kind of work is chosen, in either form.
    pub fn includes(self, kind: WorkKind) -> bool {
        self.iter().any(|agent| agent.kind() == Some(kind))
    }

    /// Whether anything is examined before the plan is drafted.
    pub fn prepares_plan(self) -> bool {
        self.iter().any(OptionalAgent::prepares_plan)
    }

    /// What the planner and the reviewer of the plan are told about the choice.
    pub(in crate::lean) fn plan_note(self) -> String {
        let gates = GATES.iter().filter(|gate| self.includes(gate.kind));
        let gates: Vec<_> = gates.map(|gate| format!("`{}`", gate.id)).collect();
        let options = self.has(OptionalAgent::Options);
        let audit = self.has(OptionalAgent::FinalAudit);
        let added: Vec<_> = [
            options.then(|| prompts::RUNTIME_ADDS_OPTIONS.to_owned()),
            (!gates.is_empty()).then(|| {
                let gates = gates.join(", ");
                format!(prompts::template!(RUNTIME_ADDS_GATES), gates = gates)
            }),
            audit.then(|| prompts::RUNTIME_ADDS_AUDIT.to_owned()),
        ]
        .into_iter()
        .flatten()
        .collect();
        let added = if added.is_empty() {
            prompts::RUNTIME_ADDS_NOTHING.to_owned()
        } else {
            added.join("; ")
        };
        format!(
            prompts::template!(CHOSEN_AGENTS),
            agents = self,
            added = added
        )
    }

    /// What the user reads.
    pub fn titles(self) -> String {
        self.listed(OptionalAgent::title)
    }

    fn listed(self, text: fn(OptionalAgent) -> &'static str) -> String {
        if self == Self::NONE {
            return "none".to_owned();
        }
        self.iter().map(text).collect::<Vec<_>>().join(", ")
    }
}

/// Everything but the user interface design, which few goals need.
impl Default for AgentSet {
    fn default() -> Self {
        Self::all().without(OptionalAgent::UiDesign)
    }
}

impl FromIterator<OptionalAgent> for AgentSet {
    fn from_iter<T: IntoIterator<Item = OptionalAgent>>(agents: T) -> Self {
        agents.into_iter().fold(Self::NONE, Self::with)
    }
}

impl From<Vec<OptionalAgent>> for AgentSet {
    fn from(agents: Vec<OptionalAgent>) -> Self {
        agents.into_iter().collect()
    }
}

impl From<AgentSet> for Vec<OptionalAgent> {
    fn from(agents: AgentSet) -> Self {
        agents.iter().collect()
    }
}

/// The names, as [`FromStr`] reads them.
impl fmt::Display for AgentSet {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.listed(OptionalAgent::name))
    }
}

impl fmt::Debug for AgentSet {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "AgentSet({self})")
    }
}

impl FromStr for AgentSet {
    type Err = Error;

    fn from_str(names: &str) -> Result<Self> {
        if names.trim() == "none" {
            return Ok(Self::NONE);
        }
        names.split(',').map(|name| name.trim().parse()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::OptionalAgent::*;
    use super::*;

    fn set<const N: usize>(agents: [OptionalAgent; N]) -> AgentSet {
        agents.into_iter().collect()
    }

    #[test]
    fn a_set_survives_its_text_and_its_json() {
        for agents in [
            AgentSet::NONE,
            AgentSet::default(),
            AgentSet::all(),
            set([StaticChecks, FinalAudit]),
        ] {
            assert_eq!(agents.to_string().parse::<AgentSet>().unwrap(), agents);
            let json = serde_json::to_string(&agents).unwrap();
            assert_eq!(serde_json::from_str::<AgentSet>(&json).unwrap(), agents);
        }
        assert_eq!(
            set([StaticChecks, Testing]).to_string(),
            "static_checks, testing"
        );
        assert!("analysis, auditor".parse::<AgentSet>().is_err());
        assert!("".parse::<AgentSet>().is_err());
    }

    #[test]
    fn names_match_the_routes_of_the_configuration() {
        for agent in OptionalAgent::ALL {
            let json = serde_json::to_value(agent).unwrap();
            assert_eq!(json, agent.name());
            assert_eq!(agent.name().parse::<OptionalAgent>().unwrap(), agent);
        }
    }

    #[test]
    fn the_two_forms_of_the_quality_check_exclude_each_other() {
        let short = set([CodeQuality, StaticChecks]);
        assert!(short.has(StaticChecks) && !short.has(CodeQuality));
        let full = short.with(CodeQuality);
        assert!(full.has(CodeQuality) && !full.has(StaticChecks));
        assert!(short.includes(WorkKind::CodeQuality) && full.includes(WorkKind::CodeQuality));
        assert!(AgentSet::all().has(CodeQuality));
    }

    #[test]
    fn a_design_comes_and_goes_with_its_analysis() {
        let designed = AgentSet::NONE.with(Architecture);
        assert_eq!(designed, set([Analysis, Architecture]));
        assert_eq!(designed.without(Analysis), AgentSet::NONE);
        assert_eq!(designed.without(Architecture), set([Analysis]));
    }

    #[test]
    fn ui_design_prompts_are_frontend_agnostic() {
        // No repository paths and no single framework names: the specialist
        // discovers the frontend stack from the target project itself.
        let forbidden = [
            "src/", "lean/", ".rs", ".tsx", ".jsx", "react", "vue", "svelte", "angular", "flutter",
            "swiftui", "swift", "jetpack", "compose", "electron", "gtk", "qt", "wpf", "terminal",
            "tui", "css", "html",
        ];
        for text in [
            prompts::PLANNING_UI_DESIGN_ROLE,
            prompts::PLANNING_UI_DESIGN_REPORT,
        ] {
            let lower = text.to_lowercase();
            for term in forbidden {
                assert!(
                    !lower.contains(term),
                    "the UI Design prompts must stay frontend-agnostic; found {term:?} in {text:?}"
                );
            }
        }
    }

    #[test]
    fn the_planner_learns_what_the_runtime_adds() {
        let note = set([Options, StaticChecks, FinalAudit]).plan_note();
        assert!(
            note.contains("options, static_checks, final_audit"),
            "{note}"
        );
        for added in ["options task before", "`code-quality`", "final audit"] {
            assert!(note.contains(added), "{note}");
        }
        assert!(!note.contains("`review-testing`"), "{note}");
        let nothing = AgentSet::NONE.plan_note();
        assert!(nothing.contains("adds to the plan: nothing."), "{nothing}");
    }
}
