//! What the daemon answers about a fix of the marked findings.

use crate::lean::tasks::Team;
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
    pub recommendation: Option<Advice>,
    /// What the fix request is sent with.
    pub token: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Previewed {
    pub id: String,
    #[serde(flatten)]
    pub freshness: Fresh,
}

/// Where the code of a marked finding is, compared with the local `main`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(tag = "group", rename_all = "snake_case")]
pub enum Fresh {
    Ready,
    NotOnMain,
    Outdated,
}

/// The rigor the daemon recommends for the fix.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Advice {
    pub team: Team,
    pub reason: String,
}
