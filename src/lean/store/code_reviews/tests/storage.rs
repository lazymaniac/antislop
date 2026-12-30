use super::*;
use crate::lean::code_review::{Choices, DEFAULT_REVIEWERS, Topic};
use crate::lean::tasks::{DETAIL_LIMIT, EFFECT_LIMIT};
use rusqlite::types::ValueRef;
use std::fs;

pub(super) const MARKER: &str = "EVIDENCE-MARKER";

#[test]
fn code_review_tables_install_on_reopen() {
    let fixture = Fixture::new();
    fixture
        .store
        .add_message(&fixture.conversation, "user", "keep me")
        .unwrap();
    let messages = fixture.store.messages_after(&fixture.conversation, 0);
    let messages = messages.unwrap();
    for table in ["fixes", "findings", "results", "parts", "skipped"] {
        let drop = format!("DROP TABLE code_review_{table}");
        fixture.store.db().execute_batch(&drop).unwrap();
    }
    fixture
        .store
        .db()
        .execute_batch("DROP TABLE code_reviews")
        .unwrap();

    let fixture = fixture.reopen();

    let version: u32 = fixture
        .store
        .db()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 17);
    assert_eq!(fixture.store.conversations().unwrap().len(), 1);
    let kept = fixture.store.messages_after(&fixture.conversation, 0);
    assert_eq!(kept.unwrap(), messages);
    let review = fixture.review();
    assert_eq!(fixture.read().id, review);
}

#[test]
fn a_review_from_before_goes_on_with_the_usual_reviewers_and_all_severities() {
    let fixture = Fixture::new();
    let review = fixture.review();
    let drop = "ALTER TABLE code_reviews DROP COLUMN reviewers;
                ALTER TABLE code_reviews DROP COLUMN trifles;";
    fixture.store.db().execute_batch(drop).unwrap();

    let fixture = fixture.reopen();

    let usual = Choices {
        reviewers: DEFAULT_REVIEWERS,
        trifles: true,
        topic: Topic::Everything,
    };
    assert_eq!(fixture.store.code_review_choices(&review).unwrap(), usual);
    assert_eq!(fixture.read().choices, usual);
}

/// Fills a review with every kind of stored data.
fn filled(fixture: &Fixture) -> (String, Vec<ReviewFinding>) {
    let review = fixture.review();
    let done = PartDone {
        results: vec![result(CheckStatus::Failed, "leak")],
        findings: vec![long_finding(), finding(FindingState::Note)],
        text: None,
    };
    let store = &fixture.store;
    store.finish_code_review_part(&review, 0, &done).unwrap();
    let unreached = PartDone {
        results: vec![result(CheckStatus::NotReached, "timed out")],
        ..PartDone::default()
    };
    store
        .finish_code_review_part(&review, 1, &unreached)
        .unwrap();
    let summary = PartDone {
        text: Some("All read.".into()),
        ..PartDone::default()
    };
    store.finish_code_review_part(&review, 2, &summary).unwrap();
    let findings = fixture.page(&review, (0, 0), 10);
    let ids = [findings[0].id.clone()];
    store
        .mark_code_review_findings(&review, &ids, true)
        .unwrap();
    fixture.set_outcome(&review, &findings[1].id, Outcome::Left, "by hand");
    store
        .set_code_review_state(&review, ReviewState::Stopped, Some("out of quota"))
        .unwrap();
    (review.clone(), fixture.page(&review, (0, 0), 10))
}

fn long_finding() -> NewFinding {
    NewFinding {
        problem: format!("{}{MARKER}-problem", "word ".repeat(100)),
        evidence: format!("{MARKER}-evidence"),
        suggestion: format!("{MARKER}-suggestion"),
        ..finding(FindingState::Open)
    }
}

#[test]
fn everything_reads_back_identically_after_reopening() {
    let fixture = Fixture::new();
    let (review, findings) = filled(&fixture);
    let read = fixture.read();
    let skipped = fixture.store.code_review_skipped(&review, "", 2).unwrap();
    let detail = |fixture: &Fixture, id: &str| {
        let detail = fixture.store.code_review_finding(&review, id);
        detail.unwrap()
    };
    let details: Vec<_> = findings.iter().map(|f| detail(&fixture, &f.id)).collect();

    let fixture = fixture.reopen();

    assert_eq!(fixture.read(), read);
    assert_eq!(fixture.page(&review, (0, 0), 10), findings);
    let again = fixture.store.code_review_skipped(&review, "", 2).unwrap();
    assert_eq!(again, skipped);
    for before in details {
        assert_eq!(detail(&fixture, &before.finding.id), before);
    }
}

#[test]
fn a_review_reads_with_its_parts_folded_results_and_skipped_pages() {
    let fixture = Fixture::new();
    let (review, _) = filled(&fixture);
    let read = fixture.read();
    let new = new_review();
    assert_eq!((read.scope, read.limits), (new.scope, new.limits));
    assert_eq!(read.inventory, new.inventory);
    assert_eq!(read.state, ReviewState::Stopped);
    assert_eq!(read.reason.as_deref(), Some("out of quota"));
    let folded = result(
        CheckStatus::Failed,
        "leak; 1 of 2 parts not reached: timed out",
    );
    let summary = CheckResult {
        check: "R002".into(),
        ..result(CheckStatus::NotReached, "")
    };
    assert_eq!(read.results, [folded, summary]);
    assert_eq!(read.parts[2].files, new.parts[2].files);
    assert_eq!(read.parts[2].state, PartState::Done);
    let text = read.parts[2].text.as_ref().unwrap();
    assert_eq!(fixture.store.content.read_plain(text).unwrap(), "All read.");
    let first = fixture.store.code_review_skipped(&review, "", 2).unwrap();
    assert_eq!(first, [skipped("a.lock"), skipped("b.bin")]);
    let rest = fixture.store.code_review_skipped(&review, "b.bin", 2);
    assert_eq!(rest.unwrap(), [skipped("c.key")]);
}

#[test]
fn a_finding_keeps_its_long_text_outside_the_row() {
    let fixture = Fixture::new();
    let (review, findings) = filled(&fixture);
    let by_number = |number| findings.iter().find(|f| f.number == number).unwrap();
    let store = &fixture.store;
    let long = store
        .code_review_finding(&review, &by_number(1).id)
        .unwrap();
    assert_eq!(long.text.problem, long_finding().problem);
    assert_eq!(long.text.evidence, long_finding().evidence);
    assert_eq!(long.text.suggestion, long_finding().suggestion);
    assert!(long.finding.problem.len() <= EFFECT_LIMIT);
    let short = store
        .code_review_finding(&review, &by_number(2).id)
        .unwrap();
    assert_eq!(short.text.problem, "Leaks a handle");
    assert_eq!(short.finding.outcome, Some(Outcome::Left));
    assert_eq!(short.finding.outcome_note, "by hand");
}

/// Finishes a part that passed R001.
fn finish_passed(fixture: &Fixture, review: &str, part: u32) {
    let done = PartDone {
        results: vec![result(CheckStatus::Passed, "")],
        ..PartDone::default()
    };
    let store = &fixture.store;
    store.finish_code_review_part(review, part, &done).unwrap();
}

#[test]
fn a_check_is_not_reached_while_a_part_listing_it_has_no_result() {
    let fixture = Fixture::new();
    let review = fixture.review();
    let status = || fixture.read().results[0].status;
    let finish = |part| finish_passed(&fixture, &review, part);
    finish(0);
    assert_eq!(status(), CheckStatus::NotReached);
    for state in [
        PartState::Running,
        PartState::Failed,
        PartState::Interrupted,
    ] {
        let change = PartChange {
            state,
            turn: None,
            reason: Some("exit 1".into()),
        };
        let set = fixture.store.set_code_review_part(&review, 1, &change);
        set.unwrap();
        assert_eq!(status(), CheckStatus::NotReached, "{state:?}");
    }
    finish(1);
    assert_eq!(status(), CheckStatus::Passed);
}

/// Records `note` and returns the review revision and the finding.
fn set_note(fixture: &Fixture, review: &str, id: &str, note: &str) -> (u64, FindingDetail) {
    fixture.set_outcome(review, id, Outcome::Failing, note);
    let detail = fixture.store.code_review_finding(review, id).unwrap();
    (fixture.read().revision, detail)
}

#[test]
fn a_long_outcome_note_is_kept_whole_outside_the_row() {
    let fixture = Fixture::new();
    let review = fixture.review();
    let id = fixture.findings(&review, vec![finding(FindingState::Open)])[0]
        .id
        .clone();
    let note = format!("{}{MARKER}", "word ".repeat(200));
    let set = |fixture: &Fixture, note: &str| set_note(fixture, &review, &id, note);
    let (revision, detail) = set(&fixture, &note);
    assert_eq!(detail.outcome_note, note);
    assert!(detail.finding.outcome_note.len() <= DETAIL_LIMIT);
    assert_eq!(cells_holding(&fixture.store, MARKER), 0);

    let fixture = fixture.reopen();

    let kept = fixture.store.code_review_finding(&review, &id).unwrap();
    assert_eq!(kept, detail);
    let (later, detail) = set(&fixture, &format!("{note} again"));
    assert_eq!(later, revision + 1);
    assert_eq!(detail.outcome_note, format!("{note} again"));
    assert_eq!(set(&fixture, "by hand").1.outcome_note, "by hand");
}

#[test]
fn deleting_the_conversation_removes_every_review_row() {
    let fixture = Fixture::new();
    filled(&fixture);
    assert_eq!(cells_holding(&fixture.store, MARKER), 0);
    assert!(cells_holding(&fixture.store, "Leaks a handle") > 0);
    let content = fixture.directory.path().join("session-content");
    assert!(fs::read_dir(&content).unwrap().next().is_some());

    fixture.store.delete_session(&fixture.conversation).unwrap();

    let db = fixture.store.db();
    for table in ["s", "_skipped", "_parts", "_results", "_findings"] {
        let count = format!("SELECT COUNT(*) FROM code_review{table}");
        let rows: i64 = db.query_row(&count, [], |row| row.get(0)).unwrap();
        assert_eq!(rows, 0, "code_review{table}");
    }
    assert!(fs::read_dir(&content).unwrap().next().is_none());
}

/// How many values in any column of any table contain `text`.
pub(super) fn cells_holding(store: &Store, text: &str) -> usize {
    let db = store.db();
    let mut tables = db
        .prepare("SELECT name FROM sqlite_schema WHERE type='table'")
        .unwrap();
    let tables = tables.query_map([], |row| row.get::<_, String>(0)).unwrap();
    tables
        .map(|table| table_cells_holding(&db, &table.unwrap(), text))
        .sum()
}

fn table_cells_holding(db: &Connection, table: &str, text: &str) -> usize {
    let mut statement = db.prepare(&format!("SELECT * FROM \"{table}\"")).unwrap();
    let columns = statement.column_count();
    let holds = |row: &Row<'_>| {
        let cells = (0..columns).map(|column| row.get_ref_unwrap(column));
        let cells = cells.filter(|cell| match cell {
            ValueRef::Text(bytes) => String::from_utf8_lossy(bytes).contains(text),
            _ => false,
        });
        Ok(cells.count())
    };
    let rows = statement.query_map([], holds).unwrap();
    rows.map(|row| row.unwrap()).sum()
}
