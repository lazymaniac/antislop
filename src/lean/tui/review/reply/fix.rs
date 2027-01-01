//! What the daemon answers about a fix of the marked findings.

use crate::lean::tasks::AgentSet;
use serde::Deserialize;

/// What a fix of the marked findings would take, or why none can start.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum FixCheck {
    Blocked { blocked: String },
    Shown(Box<FixShown>),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FixShown {
    pub findings: Vec<Previewed>,
    /// How many of the findings go into the fix.
    pub fixes: u64,
    /// In how many rounds they can be fixed; 0 from a daemon that knows none.
    #[serde(default)]
    pub rounds: u64,
    pub recommendation: Option<Advice>,
    /// The branch the fix starts from.
    #[serde(default = "main_branch")]
    pub start: String,
    /// Whether the plan of the fix takes the place of an unfinished one.
    #[serde(default)]
    pub replaces_plan: bool,
    /// What the fix request is sent with.
    pub token: String,
}

/// Where every fix started before the daemon named the branch.
fn main_branch() -> String {
    "main".into()
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Previewed {
    pub id: String,
    #[serde(flatten)]
    pub freshness: Fresh,
}

/// Where the code of a marked finding is, compared with where a fix starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(tag = "group", rename_all = "snake_case")]
pub enum Fresh {
    Ready,
    NotOnMain,
    Outdated,
}

/// The agents the daemon recommends for the fix.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Advice {
    pub agents: AgentSet,
    pub reason: String,
}
