//! One defect that several agents report, and findings nobody could test.

use super::*;
use crate::lean::turn_result::{Decision, Tested, TurnResult};
use FindingState::{NotChecked, Open, Outside, Rejected, Repeated};

struct Judging {
    fixture: Fixture,
    review: String,
}

fn reported(check: &str, severity: Severity) -> NewFinding {
    NewFinding {
        check: check.into(),
        severity,
        ..finding(FindingState::Candidate)
    }
}

/// `finding` tested with `verdict` and `severity`.
fn tested(finding: &str, verdict: Tested, severity: Severity) -> Decision {
    Decision {
        finding: finding.into(),
        verdict,
        severity: Some(severity),
        same_as: None,
        reason: format!("reason of {finding}"),
    }
}

/// `finding` holds and repeats `same`.
fn repeats(finding: &str, same: &str, severity: Severity) -> Decision {
    Decision {
        same_as: Some(same.into()),
        ..tested(finding, Tested::Holds, severity)
    }
}

impl Judging {
    /// Part 0 reported F1 of check R001, part 1 F2 of R002 and F3 of R003.
    fn new() -> Self {
        let fixture = Fixture::new();
        let mut created = new_review();
        // The size part lists the files of the scope.
        let mut size = created.parts[0].clone();
        size.kind = PartKind::Size;
        created.parts.push(size);
        created.parts[0].checks = ["R001", "D001", "D002", "D003"].map(String::from).into();
        created.parts[1].checks = ["R002", "R003"].map(String::from).into();
        let store = &fixture.store;
        let review = store.create_code_review(&fixture.conversation, &created);
        let review = review.unwrap();
        let judging = Self { fixture, review };
        judging.report(0, vec![reported("R001", Severity::Medium)]);
        let second = ["R002", "R003"].map(|check| reported(check, Severity::Medium));
        judging.report(1, second.into());
        judging
    }

    /// The agent of `role` takes up `part` and answers with `result`.
    fn save(&self, role: &str, part: u32, result: &TurnResult) -> Result<()> {
        let turn = self.fixture.turn_on(&self.review, role, Work::Part(part));
        self.fixture.store.save_judged_result(&turn, result)
    }

    fn report(&self, part: u32, findings: Vec<NewFinding>) {
        let result = TurnResult::CheckReport {
            checks: Vec::new(),
            findings,
        };
        self.save("code-reviewer:1", part, &result).unwrap();
    }

    fn try_decide(&self, part: u32, decisions: Vec<Decision>) -> Result<()> {
        let result = TurnResult::Confirmation { decisions };
        self.save("code-verifier:1", part, &result)
    }

    fn decide(&self, part: u32, decisions: Vec<Decision>) {
        self.try_decide(part, decisions).unwrap();
    }

    fn details(&self) -> Vec<FindingDetail> {
        let store = &self.fixture.store;
        let ids = self.fixture.every_id(&self.review).into_iter();
        ids.map(|id| store.code_review_finding(&self.review, &id).unwrap())
            .collect()
    }

    fn states(&self) -> Vec<FindingState> {
        let details = self.details().into_iter();
        details.map(|detail| detail.finding.state).collect()
    }

    /// The listed findings as `F1 medium R002,R003`: with the other checks.
    fn listed(&self) -> Vec<String> {
        let mut page = self.fixture.page(&self.review, (0, 0), 100);
        page.sort_by_key(|row| row.number);
        let rows = page.iter();
        rows.map(|row| {
            let also = row.also.join(",");
            format!("F{} {} {also}", row.number, row.severity.name())
        })
        .collect()
    }

    fn status(&self, check: &str) -> CheckStatus {
        let results = self.fixture.store.code_review_part_results(&self.review);
        let results = results.unwrap();
        let mut found = results.values().filter(|result| result.check == check);
        found.next().unwrap().status
    }
}

#[test]
fn a_repeated_finding_is_seen_by_the_first_one_and_still_fails_its_check() {
    let judging = Judging::new();
    judging.decide(0, vec![tested("F1", Tested::Holds, Severity::Low)]);
    let before = judging.fixture.page(&judging.review, (0, 0), 100);
    let read = (before[0].revision, before[0].number);
    let second = vec![
        repeats("F2", "F1", Severity::High),
        repeats("F3", "F2", Severity::Medium),
    ];
    judging.decide(1, second);

    assert_eq!(judging.states(), [Open, Repeated, Repeated]);
    assert_eq!(judging.listed(), ["F1 high R002,R003"]);
    let again = judging.fixture.page(&judging.review, read, 100);
    assert_eq!(again.len(), 1, "a reader learns of the change");
    for check in ["R001", "R002", "R003"] {
        assert_eq!(judging.status(check), CheckStatus::Failed, "{check}");
    }
    let store = &judging.fixture.store;
    let places = store.code_review_failing_places(&judging.review).unwrap();
    assert_eq!(places.len(), 3);
    let counts = store.code_review_finding_counts(&judging.review).unwrap();
    assert_eq!(counts["R002"]["repeated"], 1);
}

#[test]
fn a_fix_of_the_first_finding_covers_those_behind_it() {
    let judging = Judging::new();
    judging.decide(0, vec![tested("F1", Tested::Holds, Severity::Low)]);
    let other = tested("F3", Tested::Rejected, Severity::Low);
    judging.decide(1, vec![repeats("F2", "F1", Severity::Low), other]);
    let first = judging.fixture.every_id(&judging.review).remove(0);
    let fixture = &judging.fixture;
    fixture.set_outcome(&judging.review, &first, Outcome::Fixed, "");

    let store = &fixture.store;
    let places = store.code_review_failing_places(&judging.review).unwrap();
    assert!(places.iter().all(|place| place.fixed), "{places:?}");
    let counts = store.code_review_finding_counts(&judging.review).unwrap();
    assert_eq!(counts["R002"]["fixed"], 1);
}

#[test]
fn a_finding_joined_before_the_first_is_decided_follows_its_decision() {
    for (verdict, states, listed) in [
        (
            Tested::Holds,
            [Open, Repeated, Repeated],
            "F1 high R002,R003",
        ),
        (
            Tested::NotChecked,
            [Open, Repeated, Repeated],
            "F1 high R002,R003",
        ),
        (Tested::Rejected, [Rejected, Open, Repeated], "F2 high R003"),
    ] {
        let judging = Judging::new();
        let second = vec![
            repeats("F2", "F1", Severity::Medium),
            repeats("F3", "F1", Severity::High),
        ];
        judging.decide(1, second);
        assert!(judging.listed().is_empty(), "F1 is not decided yet");

        judging.decide(0, vec![tested("F1", verdict, Severity::Low)]);

        assert_eq!(judging.states(), states, "{verdict:?}");
        assert_eq!(judging.listed(), [listed], "{verdict:?}");
        let kept = judging.details();
        let kept = kept.iter().filter(|detail| detail.finding.state == Open);
        assert!(kept.clone().all(|detail| detail.outcome_note.is_empty()));
    }
}

#[test]
fn a_finding_that_repeats_a_rejected_one_stands_on_its_own() {
    let judging = Judging::new();
    judging.decide(0, vec![tested("F1", Tested::Rejected, Severity::Low)]);
    let second = vec![
        repeats("F2", "F1", Severity::Medium),
        tested("F3", Tested::Rejected, Severity::Low),
    ];
    judging.decide(1, second);
    assert_eq!(judging.states(), [Rejected, Open, Rejected]);
    assert_eq!(judging.status("R001"), CheckStatus::Passed);
}

#[test]
fn a_finding_nobody_could_test_is_listed_with_the_reason() {
    let judging = Judging::new();
    judging.decide(0, vec![tested("F1", Tested::NotChecked, Severity::High)]);
    assert_eq!(judging.states()[0], NotChecked);
    assert_eq!(judging.listed(), ["F1 high "]);
    assert_eq!(judging.status("R001"), CheckStatus::Failed);
    assert_eq!(judging.details()[0].outcome_note, "reason of F1");
    let ids = judging.fixture.every_id(&judging.review);
    let store = &judging.fixture.store;
    let marked = store.mark_code_review_findings(&judging.review, &ids[..1], true);
    marked.unwrap();

    let other = tested("F3", Tested::Rejected, Severity::Low);
    judging.decide(1, vec![repeats("F2", "F1", Severity::Low), other]);

    let first = judging.details().remove(0);
    assert_eq!(first.finding.state, Open, "another agent reproduced it");
    assert!(first.finding.marked && first.outcome_note.is_empty());
}

#[test]
fn places_outside_the_scope_stay_apart() {
    let judging = Judging::new();
    let elsewhere = NewFinding {
        path: Some("src/other.rs".into()),
        ..reported("R002", Severity::High)
    };
    judging.report(2, vec![elsewhere]);
    judging.decide(2, vec![tested("F4", Tested::Holds, Severity::High)]);
    assert_eq!(judging.states()[3], Outside);
}

#[test]
fn an_unknown_finding_changes_nothing() {
    let judging = Judging::new();
    let candidates = judging.states();
    let second = vec![
        repeats("F2", "F9", Severity::Low),
        tested("F3", Tested::Holds, Severity::Low),
    ];
    let error = judging.try_decide(1, second).unwrap_err().to_string();
    assert!(
        error.contains("F9 is not a finding of this review"),
        "{error}"
    );
    assert_eq!(judging.states(), candidates);
}

#[test]
fn a_report_on_the_checks_of_another_part_finishes_nothing() {
    let judging = Judging::new();
    let other = TurnResult::CheckReport {
        checks: vec![result(CheckStatus::Passed, "")],
        findings: Vec::new(),
    };
    let error = judging.save("code-reviewer:1", 2, &other).unwrap_err();
    let expected = "checks.R001: not a check of this part; report exactly: R002";
    assert!(error.to_string().contains(expected), "{error}");
    let store = &judging.fixture.store;
    assert!(!store.judged_reported(&judging.review, 2).unwrap());
}

#[test]
fn a_confirm_agent_is_told_what_others_reported_in_its_files() {
    let judging = Judging::new();
    let store = &judging.fixture.store;
    let known = |part: u32| {
        let rows = store.judged_elsewhere(&judging.review, part).unwrap();
        rows.iter().map(|row| row.number).collect::<Vec<_>>()
    };
    assert_eq!(known(1), [1]);
    assert!(known(0).is_empty(), "only lower numbers can be named");
    let conversation = &judging.fixture.conversation;
    let role = "code-verifier:1";
    let work = Work::Part(1);
    store
        .take_up_review_work(&judging.review, role, work)
        .unwrap();
    let bound = store.judged_part(conversation, role).unwrap();
    assert_eq!(bound.unwrap().0.known, ["F1"]);

    judging.decide(0, vec![tested("F1", Tested::Rejected, Severity::Low)]);
    assert!(known(1).is_empty());
}

#[test]
fn a_review_from_before_is_opened_with_the_new_column() {
    let judging = Judging::new();
    let drop = "DROP INDEX code_review_findings_by_kept;
                ALTER TABLE code_review_findings DROP COLUMN same_as;";
    judging.fixture.store.db().execute_batch(drop).unwrap();
    let judging = Judging {
        fixture: judging.fixture.reopen(),
        ..judging
    };
    judging.decide(0, vec![tested("F1", Tested::Holds, Severity::Low)]);
    assert_eq!(judging.listed(), ["F1 low "]);
}

#[test]
fn a_confirmed_upgrade_is_marked_until_the_user_removes_the_mark() {
    let judging = Judging::new();
    let found = ["D001", "D002", "D003", "D001"].map(|check| reported(check, Severity::Low));
    judging.report(0, found.into());
    let holds = |finding| tested(finding, Tested::Holds, Severity::Low);
    judging.decide(
        0,
        vec![
            holds("F1"),
            holds("F4"),
            holds("F5"),
            holds("F6"),
            tested("F7", Tested::Rejected, Severity::Low),
        ],
    );
    let marked = || {
        let details = judging.details().into_iter();
        let marked = details.filter(|detail| detail.finding.marked);
        marked.map(|detail| detail.finding).collect::<Vec<_>>()
    };
    let numbers: Vec<u32> = marked().iter().map(|finding| finding.number).collect();
    assert_eq!(numbers, [4, 5]);

    let store = &judging.fixture.store;
    let first = [marked()[0].id.clone()];
    store
        .mark_code_review_findings(&judging.review, &first, false)
        .unwrap();
    let left: Vec<u32> = marked().iter().map(|finding| finding.number).collect();
    assert_eq!(left, [5]);
}
