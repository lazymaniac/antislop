//! What the store takes and returns for a code review.

use crate::config::ResolvedProfile;
use crate::lean::code_review::{
    Check, CheckResult, Choices, FindingState, NewFinding, Origin, Outcome, PartFile, Scope,
    Severity, Skipped,
};
use crate::lean::code_size::Limits;
use crate::lean::content::TextReference;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    Running,
    Stopped,
    Interrupted,
    Complete,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartKind {
    Size,
    Command,
    Gate,
    Judged,
    Summary,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartState {
    Pending,
    Running,
    Done,
    Failed,
    Interrupted,
}

#[derive(Clone, Debug)]
pub struct NewCodeReview {
    /// Chosen by the caller, who pins the snapshot under it before storing.
    pub id: String,
    pub scope: Scope,
    pub snapshot: String,
    pub base: Option<String>,
    pub inventory: Vec<Check>,
    pub limits: Limits,
    pub choices: Choices,
    /// In the order they run; a part is addressed by its index here.
    pub parts: Vec<NewReviewPart>,
    pub skipped: Vec<Skipped>,
}

#[derive(Clone, Debug)]
pub struct NewReviewPart {
    pub kind: PartKind,
    pub files: Vec<PartFile>,
    pub checks: Vec<String>,
    /// Who judges a gate or judged part, fixed when the review starts.
    pub reviewer: Option<ResolvedProfile>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CodeReview {
    pub id: String,
    pub conversation: String,
    pub scope: Scope,
    pub snapshot: String,
    pub base: Option<String>,
    pub state: ReviewState,
    pub reason: Option<String>,
    /// The session is paused: a running review starts no further part.
    pub paused: bool,
    pub inventory: Vec<Check>,
    pub limits: Limits,
    /// As they were when the review was read.
    pub choices: Choices,
    pub revision: u64,
    pub created_ms: i64,
    pub updated_ms: i64,
    pub parts: Vec<ReviewPart>,
    /// One result per check, joined over every part that lists it.
    pub results: Vec<CheckResult>,
    /// The findings whose recheck after a fix gave no answer and that
    /// continuing the review checks again.
    pub unanswered: Vec<String>,
}

/// The files of the scope, each as a whole; the size part lists them all.
pub(super) fn scope_files(parts: &[ReviewPart]) -> impl Iterator<Item = &PartFile> {
    let size = parts.iter().filter(|part| part.kind == PartKind::Size);
    size.flat_map(|part| &part.files)
}

impl CodeReview {
    /// The files of the scope, each as a whole.
    pub fn files_in_full(&self) -> impl Iterator<Item = &PartFile> {
        scope_files(&self.parts)
    }
}

/// What an announcement and a lookup by review id need.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewHead {
    pub conversation: String,
    pub state: ReviewState,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReviewPart {
    pub position: u32,
    pub kind: PartKind,
    pub files: Vec<PartFile>,
    pub checks: Vec<String>,
    pub reviewer: Option<ResolvedProfile>,
    pub state: PartState,
    pub turn: Option<String>,
    pub reason: Option<String>,
    /// The text result, used by the summary.
    pub text: Option<TextReference>,
    pub revision: u64,
}

/// A new state of a part that has not finished.
#[derive(Clone, Debug)]
pub struct PartChange {
    pub state: PartState,
    /// `None` keeps the turn recorded before.
    pub turn: Option<String>,
    pub reason: Option<String>,
}

/// Everything a finished part records at once.
#[derive(Clone, Debug, Default)]
pub struct PartDone {
    pub results: Vec<CheckResult>,
    pub findings: Vec<NewFinding>,
    pub text: Option<String>,
}

/// A finding without its long text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewFinding {
    pub id: String,
    /// Counts from 1 within the review; shown as F1, F2.
    pub number: u32,
    pub part: u32,
    pub check: String,
    pub origin: Origin,
    pub severity: Severity,
    pub state: FindingState,
    pub path: Option<String>,
    pub line: Option<usize>,
    pub end_line: Option<usize>,
    pub function: Option<String>,
    /// Cut to a short length; [`FindingText::problem`] is whole.
    pub problem: String,
    pub marked: bool,
    pub outcome: Option<Outcome>,
    /// What a fix reported, or why the finding was rejected or could not be
    /// tested. Cut to a short length; [`FindingDetail::outcome_note`] is whole.
    pub outcome_note: String,
    /// The newest fix that took the finding, unless its session was deleted.
    pub fix: Option<FixRef>,
    /// Its recheck gave no answer and may be repeated.
    pub unchecked: bool,
    /// Other checks that reported the same defect.
    pub also: Vec<String>,
    pub revision: u64,
}

/// The session of a fix.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixRef {
    pub conversation: String,
    /// Higher for a later fix.
    pub order: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FindingText {
    pub problem: String,
    pub evidence: String,
    pub suggestion: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindingDetail {
    pub finding: ReviewFinding,
    pub text: FindingText,
    pub outcome_note: String,
}
