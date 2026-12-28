//! The long texts of one save share one content file, and no file stays that
//! no row names.

use super::locks::{MANY, held_at_sync};
use super::storage::{MARKER, cells_holding};
use super::*;
use crate::lean::turn_result::{Decision, Tested, TurnResult};
use std::collections::BTreeSet;
use std::fs;

/// Unicode and a NUL character, as an agent or a command may write them.
const AWKWARD: &str = "Zażółć 👩‍💻 e\u{301}\u{0}end";

/// A finding whose problem, evidence and suggestion are all long texts.
fn long(number: usize, state: FindingState) -> NewFinding {
    let words = "word ".repeat(60);
    NewFinding {
        problem: format!("{words}{number} {AWKWARD}"),
        evidence: format!("{MARKER} {number} {AWKWARD}"),
        suggestion: format!("suggestion {number} {AWKWARD}"),
        ..finding(state)
    }
}

fn many(state: FindingState) -> Vec<NewFinding> {
    (0..MANY).map(|number| long(number, state)).collect()
}

fn reason(number: usize) -> String {
    format!("{}{MARKER} {number} {AWKWARD}", "because ".repeat(100))
}

fn files(fixture: &Fixture) -> BTreeSet<String> {
    let content = fixture.directory.path().join("session-content");
    let Ok(entries) = fs::read_dir(content) else {
        return BTreeSet::new();
    };
    let names = entries.map(|entry| entry.unwrap().file_name());
    names.map(|name| name.into_string().unwrap()).collect()
}

fn report(findings: Vec<NewFinding>) -> TurnResult {
    TurnResult::CheckReport {
        checks: Vec::new(),
        findings,
    }
}

fn rejection(labels: impl Iterator<Item = usize>) -> TurnResult {
    let decide = |number: usize| Decision {
        finding: format!("F{number}"),
        verdict: Tested::Rejected,
        severity: None,
        same_as: None,
        reason: reason(number),
    };
    TurnResult::Confirmation {
        decisions: labels.map(decide).collect(),
    }
}

fn assert_texts(fixture: &Fixture, review: &str, sent: &[NewFinding]) -> Vec<FindingDetail> {
    let ids = fixture.every_id(review);
    assert_eq!(ids.len(), sent.len());
    let detail = |id: &String| fixture.store.code_review_finding(review, id).unwrap();
    let details: Vec<_> = ids.iter().map(detail).collect();
    for (detail, sent) in details.iter().zip(sent) {
        assert_eq!(detail.text.problem, sent.problem);
        assert_eq!(detail.text.evidence, sent.evidence);
        assert_eq!(detail.text.suggestion, sent.suggestion);
    }
    details
}

#[test]
fn a_finished_part_puts_all_its_long_texts_in_one_file() {
    let fixture = Fixture::new();
    let review = fixture.review();
    let mut findings = many(FindingState::Open);
    findings[1] = NewFinding {
        problem: format!("short {AWKWARD}"),
        ..finding(FindingState::Open)
    };
    let done = PartDone {
        findings: findings.clone(),
        text: Some(format!("summary {AWKWARD}")),
        ..PartDone::default()
    };
    let store = &fixture.store;
    store.finish_code_review_part(&review, 0, &done).unwrap();
    assert_eq!(files(&fixture).len(), 1);
    assert_eq!(cells_holding(store, MARKER), 0);

    let fixture = fixture.reopen();

    assert_texts(&fixture, &review, &findings);
    let text = fixture.read().parts[0].text.clone().unwrap();
    let read = fixture.store.content.read_plain(&text).unwrap();
    assert_eq!(Some(read), done.text);
}

#[test]
fn a_report_and_its_rejections_each_write_one_file() {
    let fixture = Fixture::new();
    let review = fixture.review();
    let findings = many(FindingState::Candidate);
    let store = &fixture.store;
    let check = fixture.turn_on(&review, "code-reviewer:1", Work::Part(0));
    let reported = report(findings.clone());
    store.save_judged_result(&check, &reported).unwrap();
    let after_report = files(&fixture).len();
    assert_eq!(after_report, 1);
    let confirm = fixture.turn_on(&review, "code-verifier:1", Work::Part(0));
    let rejected = rejection(1..=MANY);
    store.save_judged_result(&confirm, &rejected).unwrap();
    assert_eq!(files(&fixture).len(), after_report + 1);

    let fixture = fixture.reopen();

    let details = assert_texts(&fixture, &review, &findings);
    for (number, detail) in (1..).zip(details) {
        assert_eq!(detail.finding.state, FindingState::Rejected);
        assert_eq!(detail.outcome_note, reason(number));
    }
}

/// Refuses the third finding of any insert, after the first two went in.
fn refuse_third_finding(fixture: &Fixture) {
    let sql = "CREATE TEMP TRIGGER refuse BEFORE INSERT ON code_review_findings
               WHEN NEW.number=3 BEGIN SELECT RAISE(ABORT,'injected'); END";
    fixture.store.db().execute_batch(sql).unwrap();
}

#[test]
fn a_failed_save_stores_neither_the_part_nor_a_finding_nor_a_file() {
    let fixture = Fixture::new();
    let review = fixture.review();
    refuse_third_finding(&fixture);
    let done = PartDone {
        results: vec![result(CheckStatus::Failed, "leak")],
        findings: (0..5).map(|n| long(n, FindingState::Open)).collect(),
        text: Some("summary".into()),
    };
    let before = fixture.read();
    let error = fixture.store.finish_code_review_part(&review, 0, &done);
    assert!(error.unwrap_err().to_string().contains("injected"));
    let check = fixture.turn_on(&review, "code-reviewer:1", Work::Part(0));
    let reported = report(done.findings.clone());
    let error = fixture.store.save_judged_result(&check, &reported);
    assert!(error.unwrap_err().to_string().contains("injected"));
    let confirm = fixture.turn_on(&review, "code-verifier:1", Work::Part(0));
    let unknown = rejection(9..10);
    assert!(
        fixture
            .store
            .save_judged_result(&confirm, &unknown)
            .is_err()
    );

    assert_eq!(fixture.read(), before);
    assert!(fixture.every_id(&review).is_empty());
    assert!(files(&fixture).is_empty());
}

#[test]
fn a_finished_part_and_a_repeated_report_leave_no_further_file() {
    let fixture = Fixture::new();
    let review = fixture.review();
    let store = &fixture.store;
    let check = fixture.turn_on(&review, "code-reviewer:1", Work::Part(0));
    let reported = report(vec![long(0, FindingState::Candidate)]);
    store.save_judged_result(&check, &reported).unwrap();
    let kept = files(&fixture);
    assert_eq!(kept.len(), 1);

    store.save_judged_result(&check, &reported).unwrap();
    assert_eq!(files(&fixture), kept);

    let first = PartDone {
        findings: vec![long(1, FindingState::Open)],
        ..PartDone::default()
    };
    store.finish_code_review_part(&review, 1, &first).unwrap();
    let kept = files(&fixture);
    assert!(store.finish_code_review_part(&review, 1, &first).is_err());
    assert_eq!(files(&fixture), kept);
    assert_eq!(fixture.every_id(&review).len(), 2);
}

#[test]
fn a_review_deleted_while_its_texts_are_written_leaves_no_file() {
    let fixture = Fixture::new();
    let review = fixture.review();
    let store = &fixture.store;
    let done = PartDone {
        findings: vec![long(0, FindingState::Open)],
        ..PartDone::default()
    };
    let saved = held_at_sync(
        store,
        || store.finish_code_review_part(&review, 0, &done),
        || {
            store.delete_session(&fixture.conversation).unwrap();
            assert_eq!(files(&fixture).len(), 1);
        },
    );
    assert!(saved.unwrap_err().to_string().contains("no code review"));
    assert!(files(&fixture).is_empty());
}

fn clean_up(store: &Store) {
    let _content_write = store.content_write.lock().unwrap();
    let removed = store.content.remove_unreferenced(&mut store.db());
    assert_eq!(removed.unwrap(), 0);
}

#[test]
fn cleanup_between_the_write_and_the_commit_keeps_the_texts() {
    let fixture = Fixture::new();
    let review = fixture.review();
    let store = &fixture.store;
    let done = PartDone {
        findings: vec![long(0, FindingState::Open)],
        ..PartDone::default()
    };
    let finish = || store.finish_code_review_part(&review, 0, &done);
    held_at_sync(store, finish, || clean_up(store)).unwrap();
    let check = fixture.turn_on(&review, "code-reviewer:1", Work::Part(1));
    let reported = report(vec![long(1, FindingState::Candidate)]);
    let judge = || store.save_judged_result(&check, &reported);
    held_at_sync(store, judge, || clean_up(store)).unwrap();

    let sent = [done.findings[0].clone(), long(1, FindingState::Candidate)];
    assert_texts(&fixture, &review, &sent);
}

#[test]
fn a_turn_that_checks_a_fix_again_writes_no_file() {
    let fixture = Fixture::new();
    let review = fixture.review();
    let recheck = fixture.turn_on(&review, "code-verifier:fixes", Work::Finding(1));
    fixture
        .store
        .content
        .set_directory_sync_hook(|| panic!("a recheck wrote a text"));
    let answer = rejection(1..2);
    fixture.store.save_judged_result(&recheck, &answer).unwrap();
    assert!(files(&fixture).is_empty());
}

/// Stores a finding as it was stored before the texts of a save shared a file:
/// each long text in a file of its own, referenced by its id and size.
fn insert_old_finding(fixture: &Fixture, review: &str, finding: &NewFinding) -> String {
    let own = |text: &str| {
        let reference = fixture.store.content.write(text).unwrap();
        serde_json::to_string(&reference).unwrap()
    };
    let text = serde_json::to_string(&FindingText {
        problem: finding.problem.clone(),
        evidence: finding.evidence.clone(),
        suggestion: finding.suggestion.clone(),
    });
    let id = crate::id();
    let sql =
        "INSERT INTO code_review_findings(id,review,number,part,check_id,origin,severity,state,
         problem,content_ref,outcome_note,outcome_note_ref,revision)
         VALUES(?1,?2,1,0,'R001','judged','high','rejected','cut',?3,'cut',?4,1)";
    let values = params![id, review, own(&text.unwrap()), own(&reason(1))];
    fixture.store.db().execute(sql, values).unwrap();
    let part =
        "UPDATE code_review_parts SET state='done',content_ref=?2 WHERE review=?1 AND position=2";
    let values = params![review, own(&format!("summary {AWKWARD}"))];
    fixture.store.db().execute(part, values).unwrap();
    id
}

#[test]
fn a_review_stored_with_a_file_per_text_reads_as_before() {
    let fixture = Fixture::new();
    let review = fixture.review();
    let sent = long(1, FindingState::Rejected);
    let id = insert_old_finding(&fixture, &review, &sent);
    let marked = "UPDATE code_review_findings SET marked=1";
    fixture.store.db().execute(marked, []).unwrap();

    let fixture = fixture.reopen();

    let detail = fixture.store.code_review_finding(&review, &id).unwrap();
    assert_texts(&fixture, &review, &[sent]);
    assert_eq!(detail.outcome_note, reason(1));
    assert!(detail.finding.marked);
    let text = fixture.read().parts[2].text.clone().unwrap();
    let summary = fixture.store.content.read_plain(&text).unwrap();
    assert_eq!(summary, format!("summary {AWKWARD}"));
    let version = "PRAGMA user_version";
    let version: u32 = fixture
        .store
        .db()
        .query_row(version, [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 17);
}
