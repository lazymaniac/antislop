use crate::lean::*;
use serde::{Deserialize, Serialize};

mod repair;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(in crate::lean) struct RepairContext {
    pub(in crate::lean) onto: String,
    pub(in crate::lean) change: String,
    pub(in crate::lean) files: Vec<String>,
    pub(in crate::lean) outcome: Outcome,
    base: String,
    after: i64,
    repaired: Option<String>,
}

impl RepairContext {
    pub(in crate::lean) fn of(task: &Task) -> Option<Self> {
        serde_json::from_value(task.feedback.as_ref()?.get("repair")?.clone()).ok()
    }
}

pub(super) fn conflict_basis(tree: &Path, base: &str, change: &str, onto: &str) -> Result<String> {
    crate::hash_json(&(
        git::tree_identity(tree, base)?,
        git::tree_identity(tree, change)?,
        git::tree_identity(tree, onto)?,
    ))
}
