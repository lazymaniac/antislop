//! The daemon's replies about a code review, as far as the screen reads them.

use super::findings::{FindingText, Page};
use crate::lean::code_review::{
    Check, CheckStatus, Choices, FixRounds, Offered, Scope, Source, Suggestions, Topic,
};
use crate::lean::store::{PartKind, PartState, ReviewState};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;

mod fix;
pub use fix::{Advice, FixCheck, FixShown, Fresh};

/// What a review of the checked scope would cover.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Preview {
    /// Left out by a daemon that knows no other than the usual one.
    #[serde(default)]
    pub topic: Topic,
    pub commit: String,
    pub files: u64,
    pub lines: u64,
    /// The first reviewed files.
    pub paths: Vec<String>,
    /// `None` for a scope that takes nothing from the working tree.
    pub uncommitted: Option<u64>,
    pub new: Option<u64>,
    pub skipped: Vec<SkippedFile>,
    /// Switched-on checks per source.
    pub checks: BTreeMap<String, u64>,
    pub switched_off: Vec<Check>,
    /// The project lets one agent work at a time.
    #[serde(default)]
    pub one_at_a_time: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SkippedFile {
    pub path: String,
    pub reason: String,
    pub unreadable: bool,
}

/// The review a session holds.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ReviewInfo {
    pub scope: Scope,
    /// What was chosen for it; may change while it runs.
    #[serde(default)]
    pub choices: Option<Choices>,
    /// The project lets one agent work at a time, whatever was chosen.
    #[serde(default)]
    pub one_at_a_time: bool,
    pub state: ReviewState,
    pub reason: Option<String>,
    pub results: Vec<CheckInfo>,
    /// Reviewed files.
    pub files: u64,
    pub skipped: u64,
    pub unreadable: u64,
    #[serde(default)]
    pub parts: Vec<PartInfo>,
    /// Parts that a continue would run.
    pub missing: u64,
    pub marked: u64,
    /// How its marked findings are fixed in rounds, while they are.
    #[serde(default)]
    pub rounds: Option<FixRounds>,
    /// Raised by every change of the review.
    #[serde(default)]
    pub revision: u64,
}

impl ReviewInfo {
    pub fn topic(&self) -> Topic {
        self.choices.map_or(Topic::Quality, |choices| choices.topic)
    }
}

/// A part of the review, as far as the screen reads it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct PartInfo {
    pub kind: PartKind,
    pub state: PartState,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct CheckInfo {
    pub check: String,
    /// `None` for a check the review's inventory does not list.
    pub source: Option<Source>,
    pub text: Option<String>,
    pub status: CheckStatus,
    /// Why it did not pass or was not judged.
    #[serde(default)]
    pub note: String,
    /// Findings of this check by their state.
    pub findings: BTreeMap<String, u64>,
    /// Reviewed files the check has not reached.
    #[serde(default)]
    pub files_left: u64,
}

impl ReviewInfo {
    /// The part that writes the summary; only a review of a change has one.
    pub fn written_summary(&self) -> Option<&PartInfo> {
        let mut parts = self.parts.iter();
        parts.find(|part| part.kind == PartKind::Summary)
    }

    /// The checks that are switched on.
    pub fn checks_total(&self) -> usize {
        let on = |result: &&CheckInfo| result.status != CheckStatus::SwitchedOff;
        self.results.iter().filter(on).count()
    }

    pub fn checks_done(&self) -> usize {
        let done = |result: &&CheckInfo| {
            matches!(
                result.status,
                CheckStatus::Passed | CheckStatus::Failed | CheckStatus::NotApplicable
            )
        };
        self.results.iter().filter(done).count()
    }

    /// A paused review is stored as running but does not run.
    pub fn runs(&self, paused: bool) -> bool {
        self.state == ReviewState::Running && !paused
    }

    /// Whether something is missing that a continue would run.
    pub fn can_continue(&self, paused: bool) -> bool {
        self.missing > 0 && !self.runs(paused)
    }

    /// Whether agents work on it or would after a continue.
    pub fn may_go_on(&self) -> bool {
        self.missing > 0 || self.state == ReviewState::Running
    }

    /// Findings in `state`, or all of them.
    pub fn findings(&self, state: Option<&str>) -> u64 {
        let states = self.results.iter().flat_map(|result| &result.findings);
        let wanted = states.filter(|(found, _)| state.is_none_or(|state| *found == state));
        wanted.map(|(_, count)| count).sum()
    }
}

/// One reply of `review_skipped`.
#[derive(Debug, Clone, Deserialize)]
pub struct SkippedPage {
    pub skipped: Vec<SkippedFile>,
    pub more: bool,
}

/// How many checks of a reviewed file have each result.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FileRow {
    pub path: String,
    pub failed: u64,
    pub passed: u64,
    pub not_applicable: u64,
    pub not_reached: u64,
}

/// One reply of `review_files` without a path.
#[derive(Debug, Clone, Deserialize)]
pub struct FilesPage {
    pub files: Vec<FileRow>,
    pub more: bool,
}

/// What a check found in one file.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct FileCheck {
    pub check: String,
    pub status: CheckStatus,
    pub note: String,
    /// Findings of the check in the file that no fix removed.
    pub places: u64,
    /// Those that a fix removed.
    #[serde(default)]
    pub fixed: u64,
}

/// The reply of `review_files` with a path.
#[derive(Debug, Clone, Deserialize)]
pub struct FileChecks {
    pub checks: Vec<FileCheck>,
}

/// Why a start did not answer with a review.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub reason: String,
    /// The reply was lost, so the review may run.
    pub uncertain: bool,
}

impl Failure {
    pub fn refused(reason: String) -> Self {
        Self {
            reason,
            uncertain: false,
        }
    }
}

/// The session's review as the daemon answered, or why it could not be read.
pub type Read = Result<Option<ReviewInfo>, String>;

/// A review that was started, possibly in a session made for it.
#[derive(Debug, Clone)]
pub struct Started {
    /// The project of the session made for the review; `None` when it started
    /// in the asked one.
    pub moved_to: Option<PathBuf>,
    pub conversation: String,
    /// The session's review as read back after the start.
    pub review: Read,
    /// Why a start in a session made for it may not run, when that session is
    /// kept.
    pub failed: Option<Failure>,
}

impl Started {
    /// The review was not read back after the start.
    fn unread(&self) -> bool {
        !matches!(self.review, Ok(Some(_)))
    }

    /// The failure, unless the session shows the review after all.
    pub fn unsettled(&self) -> Option<&Failure> {
        self.failed.as_ref().filter(|_| self.unread())
    }
}

#[derive(Debug, Clone)]
pub enum Reply {
    Read {
        request: u64,
        result: Read,
    },
    Checked {
        request: u64,
        result: Result<Preview, String>,
    },
    /// What a field of the scope can be chosen from.
    Suggested {
        offered: Offered,
        result: Result<Suggestions, String>,
    },
    Started(Result<Started, Failure>),
    /// A page of the findings that changed since the last listed one.
    Findings(Result<Page, String>),
    /// The whole texts of the finding `id`.
    Finding {
        id: String,
        result: Result<FindingText, String>,
    },
    Marked {
        request: u64,
        result: Result<(), String>,
    },
    Skipped(Result<Vec<SkippedFile>, String>),
    /// Every wanted file.
    Files(Result<Vec<FileRow>, String>),
    FileChecks {
        path: String,
        result: Result<Vec<FileCheck>, String>,
    },
    /// What became of a stop or a continue.
    Controlled(Result<(), String>),
    /// What became of a choice for the running review.
    Chosen(Result<(), String>),
    /// What the Fix tab asked for.
    Fix(FixReply),
}

#[derive(Debug, Clone)]
pub enum FixReply {
    Checked {
        request: u64,
        result: Result<FixCheck, String>,
    },
    /// The session that plans the fix, or why none was made.
    Started(Result<String, Failure>),
    /// What became of a change of the rounds.
    Rounds(Result<(), String>),
}
