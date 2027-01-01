//! Fixing many findings one round after another: what a round takes.

use super::PreviewedFinding;
use crate::lean::store::ReviewFinding;
use crate::lean::tasks::AgentSet;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

/// The most findings of one round. Each of them is a criterion of its plan, and a
/// plan for many more than this is too long to write and to check.
pub const ROUND: usize = 100;

/// How the marked findings of a review are fixed in rounds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FixRounds {
    /// The optional agents of every round; `None` takes those recommended for
    /// the findings of each.
    #[serde(default)]
    pub agents: Option<AgentSet>,
    /// Whether the plan of a round starts once its reviewer approved it.
    /// Otherwise it waits for the user.
    #[serde(default)]
    pub accept_plans: bool,
}

/// The findings of each round, the files with the worst ones first. A file stays
/// in one round where it can: fixing it moves the lines its other findings name.
pub fn rounds<'a>(findings: &[&'a ReviewFinding]) -> Vec<Vec<&'a ReviewFinding>> {
    let mut files: BTreeMap<Option<&str>, Vec<&ReviewFinding>> = BTreeMap::new();
    for finding in findings {
        let file = files.entry(finding.path.as_deref()).or_default();
        file.push(finding);
    }
    let mut files: Vec<_> = files.into_values().collect();
    for file in &mut files {
        file.sort_by_key(|finding| (finding.severity, finding.number));
    }
    // Files that are equally bad stay in the order of their paths.
    files.sort_by_key(|file| file[0].severity);
    let mut rounds: Vec<Vec<&ReviewFinding>> = Vec::new();
    for part in files.iter().flat_map(|file| file.chunks(ROUND)) {
        match rounds.last_mut() {
            Some(round) if round.len() + part.len() <= ROUND => round.extend(part),
            _ => rounds.push(part.to_vec()),
        }
    }
    rounds
}

/// The findings of the next round; `None` when a fix can take none of the marked
/// ones.
pub fn next_round<'a>(
    marked: &'a [ReviewFinding],
    previewed: &[PreviewedFinding],
) -> Option<Vec<&'a ReviewFinding>> {
    rounds(&fixable(marked, previewed)).into_iter().next()
}

/// The marked findings that a fix can take, as their preview judged them.
pub(super) fn fixable<'a>(
    marked: &'a [ReviewFinding],
    previewed: &[PreviewedFinding],
) -> Vec<&'a ReviewFinding> {
    let fixable = previewed.iter().filter(|found| found.freshness.fixable());
    let fixable: HashSet<&str> = fixable.map(|found| found.id.as_str()).collect();
    let marked = marked.iter();
    marked
        .filter(|finding| fixable.contains(finding.id.as_str()))
        .collect()
}

#[cfg(test)]
pub(super) mod tests;
