//! What an agent of a review works on, for the people who watch it. None of it
//! steers the agent.

use super::{Check, PartFile, Source, files_text};
use crate::lean::WorkKind;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentWork {
    pub step: Step,
    /// Where it looks, such as `src/tui (8 files)`.
    pub place: String,
    /// What it looks at there, in plain words.
    pub topics: Vec<String>,
    /// Which of the lists of checks for these files it is at, from 1, and how
    /// many there are.
    pub list: usize,
    pub lists: usize,
    /// How many findings it tests.
    pub findings: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    /// It looks for problems.
    Check,
    /// It tests what was found.
    Confirm,
    /// It checks again what was fixed.
    Recheck,
}

impl AgentWork {
    pub fn new(step: Step, files: &[PartFile], checks: &[Check]) -> Self {
        let mut topics: Vec<&str> = checks.iter().map(|check| topic(check.source)).collect();
        let mut seen = HashSet::new();
        topics.retain(|topic| seen.insert(*topic));
        Self {
            step,
            place: files_text(files),
            topics: topics.into_iter().map(str::to_owned).collect(),
            list: 1,
            lists: 1,
            findings: 0,
        }
    }

    /// What it does there, such as `looks at tests, code quality · list 2 of 4`.
    pub fn activity(&self) -> String {
        match self.step {
            Step::Check => self.looking(),
            Step::Confirm => format!("tests {} found here", findings_text(self.findings)),
            Step::Recheck => format!("tests whether {} fixed", are_text(self.findings)),
        }
    }

    fn looking(&self) -> String {
        let looks = format!("looks at {}", self.topics.join(", "));
        match self.lists {
            0 | 1 => looks,
            lists => format!("{looks} · list {} of {lists}", self.list),
        }
    }
}

fn findings_text(count: usize) -> String {
    match count {
        1 => "1 finding".into(),
        count => format!("{count} findings"),
    }
}

fn are_text(count: usize) -> String {
    let verb = if count == 1 { "is" } else { "are" };
    format!("{} {verb}", findings_text(count))
}

/// What the checks of a source are about, for a reader who knows no check ids.
fn topic(source: Source) -> &'static str {
    match source {
        Source::Size => "code size",
        Source::Command => "project checks",
        Source::Hygiene => "clean code",
        Source::Security => "security",
        Source::Dependency => "dependencies",
        Source::Risk(kind) | Source::Gate(kind) => work_topic(kind),
    }
}

fn work_topic(kind: WorkKind) -> &'static str {
    match kind {
        WorkKind::Orchestration => "coordination",
        WorkKind::Options => "choices made",
        WorkKind::Planning => "planning",
        WorkKind::Architecture => "architecture",
        WorkKind::Implementation => "correct behavior",
        WorkKind::CodeQuality => "code quality",
        WorkKind::Testing => "tests",
        WorkKind::SecurityPerformance => "security and speed",
        WorkKind::Research => "sources",
        WorkKind::Writing => "texts",
        WorkKind::Analysis => "analysis",
        WorkKind::Delivery => "messages and instructions",
        WorkKind::UiDesign => "user interface",
        WorkKind::Custom => "checks of your own agents",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(step: Step, findings: usize) -> AgentWork {
        AgentWork {
            step,
            place: "src/tui (8 files)".into(),
            topics: vec!["tests".into(), "code quality".into()],
            list: 2,
            lists: 4,
            findings,
        }
    }

    #[test]
    fn the_activity_says_in_plain_words_what_happens() {
        let said = |step, findings| work(step, findings).activity();
        assert_eq!(
            said(Step::Check, 0),
            "looks at tests, code quality · list 2 of 4"
        );
        assert_eq!(said(Step::Confirm, 1), "tests 1 finding found here");
        assert_eq!(said(Step::Recheck, 1), "tests whether 1 finding is fixed");
        assert_eq!(said(Step::Recheck, 2), "tests whether 2 findings are fixed");
        let only = AgentWork {
            lists: 1,
            ..work(Step::Check, 0)
        };
        assert_eq!(only.activity(), "looks at tests, code quality");
    }
}
