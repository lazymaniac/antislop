//! The daemon's replies about a code review, as far as the screen reads them.

use super::findings::{FindingText, Page};
use crate::lean::code_review::{Check, CheckStatus, Scope, Source};
use crate::lean::store::ReviewState;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// What a review of the checked scope would cover.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Preview {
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
    pub state: ReviewState,
    pub reason: Option<String>,
    pub results: Vec<CheckInfo>,
    /// Reviewed files.
    pub files: u64,
    pub skipped: u64,
    pub unreadable: u64,
    /// Parts that a continue would run.
    pub missing: u64,
    pub marked: u64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct CheckInfo {
    pub check: String,
    /// `None` for a check the review's inventory does not list.
    pub source: Option<Source>,
    pub text: Option<String>,
    pub status: CheckStatus,
    /// Findings of this check by their state.
    pub findings: BTreeMap<String, u64>,
}

impl ReviewInfo {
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

    /// Findings in `state`, or all of them.
    pub fn findings(&self, state: Option<&str>) -> u64 {
        let states = self.results.iter().flat_map(|result| &result.findings);
        let wanted = states.filter(|(found, _)| state.is_none_or(|state| *found == state));
        wanted.map(|(_, count)| count).sum()
    }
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
}
