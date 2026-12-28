//! One part of a review: what a check agent and its confirm agent work on.

use crate::lean::prompts;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::fmt;

/// Role prefix of a reviewer, which looks for problems. What follows names its
/// desk; what it works on is stored, because it changes during the review.
pub const CHECK_ROLE: &str = "code-reviewer:";
/// Role prefix of a fact checker, which tests the findings of the reviewer at
/// the same desk.
pub const CONFIRM_ROLE: &str = "code-verifier:";
/// Role prefixes of the agents that earlier versions started anew for each part.
pub const PART_ROLES: [&str; 2] = ["code-check:", "code-confirm:"];

/// The desk of the agents that build and test the project as a whole.
pub const PROJECT_DESK: &str = "project";
/// The desk of the agent that checks fixed findings again.
pub const FIXES_DESK: &str = "fixes";

/// Role of the agent that writes the summary of a review of a change.
pub const SUMMARY_ROLE: &str = "code-review-summary";

/// Whether `role` is an agent of a review. Its CLI ends with each of its turns.
pub fn is_review_agent(role: &str) -> bool {
    let prefixes = [CHECK_ROLE, CONFIRM_ROLE].into_iter().chain(PART_ROLES);
    role == SUMMARY_ROLE || prefixes.into_iter().any(|prefix| role.starts_with(prefix))
}

/// What an agent of a review takes up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    /// A part, by its position.
    Part(u32),
    /// A finding to check again after its fix, by its number.
    Finding(u32),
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
    /// The checks of every list over these files. The reviewer takes one list
    /// after another in one conversation, whose tools must stay the same.
    pub portion_checks: Vec<String>,
    pub files: Vec<PartFile>,
    /// Ids of the findings to decide; empty for a check agent.
    pub candidates: Vec<String>,
    /// Ids of findings of other parts that a candidate may repeat.
    pub known: Vec<String>,
    /// Set for the check agent of a gate, which may say that it could not run
    /// and may name any of these files of the reviewed commit, each with its
    /// number of lines.
    pub gate_files: Option<HashMap<String, usize>>,
    /// Whether findings of low severity are left out.
    pub no_trifles: bool,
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

/// Which files these are, short enough for a line of the screen.
pub fn files_text(files: &[PartFile]) -> String {
    let paths: BTreeSet<&str> = files.iter().map(|file| file.path.as_str()).collect();
    let (Some(first), Some(last)) = (paths.first(), paths.last()) else {
        return "the whole project".to_owned();
    };
    match paths.len() {
        1 if files[0].first_line > 1 => format!("{first} from line {}", files[0].first_line),
        1 => (*first).to_owned(),
        count => match common_directory(first, last) {
            "" => format!("{first} and {} more files", count - 1),
            directory => format!("{directory} ({count} files)"),
        },
    }
}

/// The directory that holds everything between two paths in sorted order.
fn common_directory<'a>(first: &'a str, last: &str) -> &'a str {
    let shared = first.bytes().zip(last.bytes()).take_while(|(a, b)| a == b);
    let shared = &first.as_bytes()[..shared.count()];
    let end = shared
        .iter()
        .rposition(|byte| *byte == b'/')
        .unwrap_or_default();
    &first[..end]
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
