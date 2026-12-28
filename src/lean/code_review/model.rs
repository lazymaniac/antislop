//! The data a review records and the rules on it.

use crate::lean::prompts;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Failed,
    Passed,
    NotApplicable,
    NotReached,
    SwitchedOff,
}

impl CheckStatus {
    pub fn name(self) -> &'static str {
        match self {
            Self::Failed => "failed",
            Self::Passed => "passed",
            Self::NotApplicable => "not_applicable",
            Self::NotReached => "not_reached",
            Self::SwitchedOff => "switched_off",
        }
    }

    /// The status with the lowest rank decides for a check with several parts
    /// and is listed first among the checks of a file.
    pub fn rank(self) -> u8 {
        match self {
            Self::Failed => 0,
            Self::NotReached => 1,
            Self::Passed => 2,
            Self::NotApplicable => 3,
            Self::SwitchedOff => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Measured,
    Judged,
    Command,
}

impl Origin {
    pub const ALL: [Self; 3] = [Self::Measured, Self::Judged, Self::Command];

    pub fn name(self) -> &'static str {
        match self {
            Self::Measured => "measured",
            Self::Judged => "judged",
            Self::Command => "command",
        }
    }
}

/// The worst comes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Critical,
    High,
    Medium,
    Low,
}

impl Severity {
    pub const ALL: [Self; 4] = [Self::Critical, Self::High, Self::Medium, Self::Low];

    pub fn name(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingState {
    Candidate,
    Open,
    Note,
    Outside,
    Rejected,
    /// The confirm agent could not test it, so the user has to judge it.
    NotChecked,
    /// It holds, but another finding already reports the same defect.
    Repeated,
}

impl FindingState {
    pub fn name(self) -> &'static str {
        match self {
            Self::Candidate => "candidate",
            Self::Open => "open",
            Self::Note => "note",
            Self::Outside => "outside",
            Self::Rejected => "rejected",
            Self::NotChecked => "not_checked",
            Self::Repeated => "repeated",
        }
    }

    /// The state of a finding that holds, by whether its file is in the scope.
    pub fn open_or_outside(in_scope: bool) -> Self {
        match in_scope {
            true => Self::Open,
            false => Self::Outside,
        }
    }
}

/// How far a finding that was sent to a fix has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Waiting,
    Fixing,
    Checking,
    Fixed,
    Failing,
    Left,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewFinding {
    pub check: String,
    pub origin: Origin,
    pub severity: Severity,
    pub state: FindingState,
    pub path: Option<String>,
    pub line: Option<usize>,
    pub end_line: Option<usize>,
    pub function: Option<String>,
    pub problem: String,
    pub evidence: String,
    pub suggestion: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckResult {
    pub check: String,
    pub status: CheckStatus,
    pub note: String,
}

/// Joins the results of one check over several parts; `None` without parts.
pub fn fold(results: &[CheckResult]) -> Option<CheckResult> {
    let check = results.first()?.check.clone();
    let statuses = results.iter().map(|result| result.status);
    let status = statuses.min_by_key(|status| status.rank())?;
    let note = folded_note(results, status);
    Some(CheckResult {
        check,
        status,
        note,
    })
}

/// The distinct notes of the parts that decided the status. A failed check
/// also says why other parts did not reach it, which nothing else would show.
fn folded_note(results: &[CheckResult], status: CheckStatus) -> String {
    let mut notes = distinct_notes(results, status);
    let parts = results.iter();
    let unreached = parts.filter(|result| result.status == CheckStatus::NotReached);
    let unreached = unreached.count();
    if status == CheckStatus::Failed && unreached > 0 {
        let mut missed = format!(
            prompts::template!(CHECK_PARTS_NOT_REACHED),
            unreached = unreached,
            parts = results.len()
        );
        let reasons = distinct_notes(results, CheckStatus::NotReached);
        if !reasons.is_empty() {
            missed = format!("{missed}: {}", reasons.join("; "));
        }
        notes.push(missed);
    }
    notes.join("; ")
}

fn distinct_notes(results: &[CheckResult], status: CheckStatus) -> Vec<String> {
    let mut notes: Vec<String> = Vec::new();
    for result in results.iter().filter(|result| result.status == status) {
        if !result.note.is_empty() && !notes.contains(&result.note) {
            notes.push(result.note.clone());
        }
    }
    notes
}

/// Whether a user may mark a finding, for instance to send it to a fix.
pub fn markable(state: FindingState, outcome: Option<Outcome>) -> bool {
    use FindingState::{NotChecked, Note, Open};
    matches!(state, Open | Note | NotChecked)
        && matches!(outcome, None | Some(Outcome::Failing | Outcome::Left))
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUSES: [CheckStatus; 5] = [
        CheckStatus::Failed,
        CheckStatus::NotReached,
        CheckStatus::Passed,
        CheckStatus::NotApplicable,
        CheckStatus::SwitchedOff,
    ];

    fn part(status: CheckStatus, note: &str) -> CheckResult {
        CheckResult {
            check: "R001".into(),
            status,
            note: note.into(),
        }
    }

    /// Every sequence of `length` statuses, repeats included.
    fn sequences(length: usize) -> Vec<Vec<CheckStatus>> {
        (0..length).fold(vec![Vec::new()], |sequences, _| {
            let longer = sequences.iter().flat_map(|sequence| {
                STATUSES.map(|status| [sequence.as_slice(), &[status]].concat())
            });
            longer.collect()
        })
    }

    #[test]
    fn fold_takes_the_first_status_in_precedence_for_every_order() {
        for sequence in (1..=STATUSES.len()).flat_map(sequences) {
            let parts: Vec<_> = sequence.iter().map(|status| part(*status, "")).collect();
            let expected = STATUSES.into_iter().find(|s| sequence.contains(s));
            let folded = fold(&parts).unwrap();
            assert_eq!(Some(folded.status), expected, "{sequence:?}");
            assert_eq!(folded.check, "R001");
        }
        assert_eq!(fold(&[]), None);
    }

    #[test]
    fn failed_check_with_unreached_parts_says_how_much_was_not_reached() {
        let folded = fold(&[
            part(CheckStatus::NotReached, "timed out"),
            part(CheckStatus::Failed, "leak"),
            part(CheckStatus::Passed, "clean"),
            part(CheckStatus::NotReached, ""),
            part(CheckStatus::Failed, "leak"),
        ]);
        assert_eq!(
            folded.unwrap().note,
            "leak; 2 of 5 parts not reached: timed out"
        );

        let silent = fold(&[
            part(CheckStatus::Failed, ""),
            part(CheckStatus::NotReached, ""),
        ]);
        assert_eq!(silent.unwrap().note, "1 of 2 parts not reached");
    }

    #[test]
    fn folded_note_keeps_only_the_deciding_parts() {
        let folded = fold(&[
            part(CheckStatus::Passed, "clean"),
            part(CheckStatus::NotReached, "timed out"),
            part(CheckStatus::NotReached, "no access"),
        ]);
        assert_eq!(folded.unwrap().note, "timed out; no access");
    }

    #[test]
    fn findings_survive_storage_under_snake_case_names() {
        let finding = NewFinding {
            check: "size:nesting".into(),
            origin: Origin::Measured,
            severity: Severity::Low,
            state: FindingState::Candidate,
            path: Some("src/lib.rs".into()),
            line: Some(3),
            end_line: None,
            function: None,
            problem: "Too deep".into(),
            evidence: String::new(),
            suggestion: String::new(),
        };
        let stored = serde_json::to_value(&finding).unwrap();
        assert_eq!(stored["origin"], "measured");
        assert_eq!(stored["severity"], "low");
        assert_eq!(stored["state"], "candidate");
        let read: NewFinding = serde_json::from_value(stored).unwrap();
        assert_eq!(read, finding);
    }

    #[test]
    fn names_are_the_stored_words() {
        use CheckStatus::{Failed, NotApplicable, NotReached, Passed, SwitchedOff};
        use FindingState::{Candidate, NotChecked, Note, Open, Outside, Rejected, Repeated};
        for status in [Failed, Passed, NotApplicable, NotReached, SwitchedOff] {
            assert_eq!(serde_json::to_value(status).unwrap(), status.name());
        }
        for state in [
            Candidate, Open, Note, Outside, Rejected, NotChecked, Repeated,
        ] {
            assert_eq!(serde_json::to_value(state).unwrap(), state.name());
        }
    }

    #[test]
    fn markable_holds_only_for_settled_open_findings_and_notes() {
        use FindingState::{Candidate, NotChecked, Note, Open, Outside, Rejected, Repeated};
        use Outcome::{Checking, Failing, Fixed, Fixing, Left, Waiting};
        let states = [
            Candidate, Open, Note, Outside, Rejected, NotChecked, Repeated,
        ];
        let outcomes = [Waiting, Fixing, Checking, Fixed, Failing, Left];
        let outcomes: Vec<_> = [None].into_iter().chain(outcomes.map(Some)).collect();
        let allowed = [
            (Open, None),
            (Open, Some(Failing)),
            (Open, Some(Left)),
            (Note, None),
            (Note, Some(Failing)),
            (Note, Some(Left)),
            (NotChecked, None),
            (NotChecked, Some(Failing)),
            (NotChecked, Some(Left)),
        ];
        for state in states {
            for outcome in &outcomes {
                let expected = allowed.contains(&(state, *outcome));
                assert_eq!(markable(state, *outcome), expected, "{state:?} {outcome:?}");
            }
        }
    }
}
