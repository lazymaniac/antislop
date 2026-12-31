//! The agents a goal can do without, and the ones the user chose for it.

use super::gate_ids;
use crate::config::{OwnAgents, WorkKind};
use crate::lean::prompts;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fmt;
use std::str::FromStr;

/// An agent that works on a goal only when it is chosen.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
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
    /// One that the user added in the settings, by its name.
    Own(String),
}

impl OptionalAgent {
    /// Those that antislop ships, in the order they work.
    pub const SHIPPED: [Self; 9] = [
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

    pub fn name(&self) -> &str {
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
            Self::Own(name) => name,
        }
    }

    /// What the user reads.
    pub fn title(&self) -> &str {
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
            Self::Own(name) => name,
        }
    }

    /// The kind of its tasks, if it does any.
    pub fn kind(&self) -> Option<WorkKind> {
        match self {
            Self::Analysis => Some(WorkKind::Analysis),
            Self::Architecture => Some(WorkKind::Architecture),
            Self::UiDesign => Some(WorkKind::UiDesign),
            Self::Options => Some(WorkKind::Options),
            Self::StaticChecks | Self::CodeQuality => Some(WorkKind::CodeQuality),
            Self::Testing => Some(WorkKind::Testing),
            Self::SecurityPerformance => Some(WorkKind::SecurityPerformance),
            Self::Own(_) => Some(WorkKind::Custom),
            Self::FinalAudit => None,
        }
    }

    /// What the agent does and which work needs it. The settings say it of the
    /// user's own.
    pub fn purpose(&self) -> &'static str {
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
            Self::Own(_) => "",
        }
    }

    /// What an agent that prepares the plan does and why, for the user.
    pub fn role(&self) -> Option<&'static str> {
        match self {
            Self::Analysis => Some(prompts::PLANNING_ANALYSIS_ROLE),
            Self::Architecture => Some(prompts::PLANNING_ARCHITECTURE_ROLE),
            Self::UiDesign => Some(prompts::PLANNING_UI_DESIGN_ROLE),
            _ => None,
        }
    }

    /// Whether the agent reports to the planner, so that it is of no use once
    /// planning has started.
    pub fn prepares_plan(&self) -> bool {
        matches!(self, Self::Analysis | Self::Architecture | Self::UiDesign)
    }

    /// Whether antislop ships it or the user has it.
    pub fn is_known(&self, own: &OwnAgents) -> bool {
        match self {
            Self::Own(name) => own.contains_key(name),
            _ => true,
        }
    }

    /// Whether both do the same work, one of them perhaps in its short form.
    pub fn stands_for(&self, other: &Self) -> bool {
        let forms = [Self::StaticChecks, Self::CodeQuality];
        self == other || forms.contains(self) && forms.contains(other)
    }
}

/// A name that antislop does not ship is one of the user's own.
impl FromStr for OptionalAgent {
    type Err = Error;

    fn from_str(name: &str) -> Result<Self> {
        crate::require(!name.is_empty(), "an agent needs a name")?;
        let mut shipped = Self::SHIPPED.into_iter();
        let shipped = shipped.find(|agent| agent.name() == name);
        Ok(shipped.unwrap_or_else(|| Self::Own(name.to_owned())))
    }
}

impl TryFrom<String> for OptionalAgent {
    type Error = Error;

    fn try_from(name: String) -> Result<Self> {
        name.parse()
    }
}

impl From<OptionalAgent> for String {
    fn from(agent: OptionalAgent) -> Self {
        agent.name().to_owned()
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

/// The chosen agents. Never holds both forms of the code quality check, nor a
/// design without the analysis it builds on.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<OptionalAgent>")]
pub struct AgentSet(BTreeSet<OptionalAgent>);

impl AgentSet {
    pub const NONE: Self = Self(BTreeSet::new());

    /// Every agent that antislop ships.
    pub fn all() -> Self {
        OptionalAgent::SHIPPED.into_iter().collect()
    }

    pub fn has(&self, agent: &OptionalAgent) -> bool {
        self.0.contains(agent)
    }

    pub fn with(self, agent: OptionalAgent) -> Self {
        let mut rest = match agent {
            OptionalAgent::StaticChecks => self.without(&OptionalAgent::CodeQuality),
            OptionalAgent::CodeQuality => self.without(&OptionalAgent::StaticChecks),
            OptionalAgent::Architecture => self.with(OptionalAgent::Analysis),
            _ => self,
        };
        rest.0.insert(agent);
        rest
    }

    pub fn without(mut self, agent: &OptionalAgent) -> Self {
        self.0.remove(agent);
        if *agent == OptionalAgent::Analysis {
            self.0.remove(&OptionalAgent::Architecture);
        }
        self
    }

    /// Leaves out the user's own agents that the settings do not have.
    pub fn known(mut self, own: &OwnAgents) -> Self {
        self.0.retain(|agent| agent.is_known(own));
        self
    }

    pub fn iter(&self) -> impl Iterator<Item = &OptionalAgent> {
        self.0.iter()
    }

    /// Whether the agent for this kind of work is chosen, in either form.
    pub fn includes(&self, kind: WorkKind) -> bool {
        self.iter().any(|agent| agent.kind() == Some(kind))
    }

    /// Whether anything is examined before the plan is drafted.
    pub fn prepares_plan(&self) -> bool {
        self.iter().any(OptionalAgent::prepares_plan)
    }

    /// What the planner and the reviewer of the plan are told about the choice.
    pub(in crate::lean) fn plan_note(&self) -> String {
        let gates: Vec<_> = gate_ids(self).map(|id| format!("`{id}`")).collect();
        let options = self.has(&OptionalAgent::Options);
        let audit = self.has(&OptionalAgent::FinalAudit);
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
    pub fn titles(&self) -> String {
        self.listed(OptionalAgent::title)
    }

    fn listed(&self, text: fn(&OptionalAgent) -> &str) -> String {
        if *self == Self::NONE {
            return "none".to_owned();
        }
        self.iter().map(text).collect::<Vec<_>>().join(", ")
    }
}

/// Everything but the user interface design, which few goals need.
impl Default for AgentSet {
    fn default() -> Self {
        Self::all().without(&OptionalAgent::UiDesign)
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
        assert!("".parse::<AgentSet>().is_err());
    }

    #[test]
    fn a_name_that_antislop_does_not_ship_is_an_agent_of_the_user() {
        let menus = Own("Menus".into());
        let agents = set([Analysis, menus.clone()]);
        assert_eq!("analysis, Menus".parse::<AgentSet>().unwrap(), agents);
        let json = serde_json::to_string(&agents).unwrap();
        assert_eq!(serde_json::from_str::<AgentSet>(&json).unwrap(), agents);
        assert!(!menus.is_known(&OwnAgents::default()));
        assert_eq!(
            agents.known(&OwnAgents::default()),
            set([Analysis]),
            "one that was deleted"
        );
    }

    #[test]
    fn names_match_the_routes_of_the_configuration() {
        for agent in OptionalAgent::SHIPPED {
            let json = serde_json::to_value(&agent).unwrap();
            assert_eq!(json, agent.name());
            assert_eq!(agent.name().parse::<OptionalAgent>().unwrap(), agent);
        }
    }

    #[test]
    fn the_two_forms_of_the_quality_check_exclude_each_other() {
        let short = set([CodeQuality, StaticChecks]);
        assert!(short.has(&StaticChecks) && !short.has(&CodeQuality));
        let full = short.clone().with(CodeQuality);
        assert!(full.has(&CodeQuality) && !full.has(&StaticChecks));
        assert!(short.includes(WorkKind::CodeQuality) && full.includes(WorkKind::CodeQuality));
        assert!(AgentSet::all().has(&CodeQuality));
    }

    #[test]
    fn a_design_comes_and_goes_with_its_analysis() {
        let designed = AgentSet::NONE.with(Architecture);
        assert_eq!(designed, set([Analysis, Architecture]));
        assert_eq!(designed.clone().without(&Analysis), AgentSet::NONE);
        assert_eq!(designed.without(&Architecture), set([Analysis]));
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
