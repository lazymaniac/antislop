//! One part of a review: what a check agent and its confirm agent work on.

use crate::lean::prompts;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fmt;

/// Role prefix of the agent that looks for problems in a part.
pub const CHECK_ROLE: &str = "code-check:";
/// Role prefix of the agent that tests the findings of a part on its own.
pub const CONFIRM_ROLE: &str = "code-confirm:";

/// Role of the agent that writes the summary of a review of a change.
pub const SUMMARY_ROLE: &str = "code-review-summary";

/// The position of the part that a check or confirm agent of `role` works on.
pub fn role_position(role: &str) -> Option<u32> {
    let check = role.strip_prefix(CHECK_ROLE);
    let part = check.or_else(|| role.strip_prefix(CONFIRM_ROLE));
    part?.parse().ok()
}

/// The number of the finding that a confirm agent of `role` checks again after
/// a fix.
pub fn rechecked_finding(role: &str) -> Option<u32> {
    finding_number(role.strip_prefix(CONFIRM_ROLE)?)
}

/// Whether `role` is an agent of a review, which has one turn only.
pub fn works_one_turn(role: &str) -> bool {
    role == SUMMARY_ROLE || role_position(role).is_some() || rechecked_finding(role).is_some()
}

/// The id under which the confirm agent decides on finding `number`.
pub fn finding_label(number: u32) -> String {
    format!("F{number}")
}

/// The number in a label that [`finding_label`] made.
pub fn finding_number(label: &str) -> Option<u32> {
    label.strip_prefix('F')?.parse().ok()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Part {
    pub checks: Vec<String>,
    pub files: Vec<PartFile>,
    /// Ids of the findings to decide; empty for a check agent.
    pub candidates: Vec<String>,
    /// Ids of findings of other parts that a candidate may repeat.
    pub known: Vec<String>,
    /// Set for the check agent of a gate, which may say that it could not run
    /// and may name any of these files of the reviewed commit, each with its
    /// number of lines.
    pub gate_files: Option<HashMap<String, usize>>,
}

/// A range of lines of one file, both ends included.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartFile {
    pub path: String,
    pub first_line: usize,
    pub last_line: usize,
}

impl PartFile {
    pub fn covers(&self, path: &str, first: usize, last: usize) -> bool {
        self.path == path && self.first_line <= first && last <= self.last_line
    }
}

impl fmt::Display for PartFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            prompts::template!(PART_FILE),
            path = self.path,
            first = self.first_line,
            last = self.last_line
        )
    }
}
