use super::*;
use crate::lean::code_review::Outcome;
use FindingState::{Candidate, Note, Open, Outside, Rejected};
use Outcome::{Checking, Failing, Fixed, Fixing, Left, Waiting};

/// Findings in the given states, each with its outcome.
fn prepared(fixture: &Fixture, cases: &[(FindingState, Option<Outcome>)]) -> (String, Vec<String>) {
    let review = fixture.review();
    let findings = cases.iter().map(|(state, _)| finding(*state)).collect();
    let findings = fixture.findings(&review, findings);
    let ids: Vec<String> = findings.into_iter().map(|finding| finding.id).collect();
    for (id, (_, outcome)) in ids.iter().zip(cases) {
        let Some(outcome) = outcome else { continue };
        let set = fixture
            .store
            .set_code_review_outcome(&review, id, *outcome, "");
        set.unwrap();
    }
    (review, ids)
}

fn mark(fixture: &Fixture, review: &str, ids: &[String], marked: bool) -> Result<()> {
    fixture.store.mark_code_review_findings(review, ids, marked)
}

/// Everything a refused or repeated change must leave as it was.
fn snapshot(fixture: &Fixture, review: &str) -> (u64, Vec<ReviewFinding>) {
    (fixture.read().revision, fixture.page(review, (0, 0), 100))
}

#[test]
fn marking_twice_changes_nothing_and_a_mark_can_always_be_removed() {
    let fixture = Fixture::new();
    let cases = [(Open, None), (Note, Some(Failing)), (Open, Some(Left))];
    let (review, ids) = prepared(&fixture, &cases);
    mark(&fixture, &review, &ids, true).unwrap();
    let marked = snapshot(&fixture, &review);
    assert!(marked.1.iter().all(|finding| finding.marked));
    mark(&fixture, &review, &ids, true).unwrap();
    assert_eq!(snapshot(&fixture, &review), marked);
    let again = fixture
        .store
        .set_code_review_outcome(&review, &ids[1], Failing, "");
    again.unwrap();
    assert_eq!(snapshot(&fixture, &review), marked);
    let set = fixture
        .store
        .set_code_review_outcome(&review, &ids[0], Fixing, "");
    set.unwrap();
    mark(&fixture, &review, &ids, false).unwrap();
    assert!(snapshot(&fixture, &review).1.iter().all(|f| !f.marked));
}

#[test]
fn a_finding_that_may_not_be_marked_refuses_the_whole_list() {
    let fixture = Fixture::new();
    let cases = [
        (Open, None),
        (Candidate, None),
        (Rejected, None),
        (Outside, None),
        (Open, Some(Fixed)),
        (Open, Some(Waiting)),
        (Note, Some(Fixing)),
        (Open, Some(Checking)),
    ];
    let (review, ids) = prepared(&fixture, &cases);
    let before = snapshot(&fixture, &review);
    for (number, refused) in ids.iter().enumerate().skip(1) {
        let list = [ids[0].clone(), refused.clone()];
        let error = mark(&fixture, &review, &list, true).unwrap_err();
        let named = format!("F{} may not be marked", number + 1);
        assert!(error.to_string().contains(&named), "{error}");
        assert_eq!(snapshot(&fixture, &review), before);
    }
    let error = mark(&fixture, &review, &ids, true).unwrap_err().to_string();
    assert!(error.contains("F2 ") && error.contains("F8 "), "{error}");
}

#[test]
fn an_id_of_another_review_refuses_the_whole_list() {
    let fixture = Fixture::new();
    let (review, ids) = prepared(&fixture, &[(Open, None)]);
    let other = fixture.store.create_conversation("/p").unwrap().id;
    let other = fixture
        .store
        .create_code_review(&other, &new_review())
        .unwrap();
    let foreign = fixture.findings(&other, vec![finding(Open)]);
    let list = [ids[0].clone(), foreign[0].id.clone()];
    let before = snapshot(&fixture, &review);
    for marked in [true, false] {
        let error = mark(&fixture, &review, &list, marked).unwrap_err();
        assert!(error.to_string().contains(&foreign[0].id), "{error}");
        assert_eq!(snapshot(&fixture, &review), before);
    }
    let set = fixture
        .store
        .set_code_review_outcome(&review, &foreign[0].id, Left, "");
    assert!(set.is_err());
    assert_eq!(snapshot(&fixture, &review), before);
}

#[test]
fn pages_return_each_of_many_findings_once_and_then_only_changes() {
    let fixture = Fixture::new();
    let review = fixture.review();
    fixture.findings(&review, vec![finding(Open); 2500]);
    let mut cursor = (0, 0);
    let mut numbers = Vec::new();
    loop {
        let page = fixture.page(&review, cursor, 500);
        let Some(last) = page.last() else { break };
        cursor = (last.revision, last.number);
        numbers.extend(page.iter().map(|finding| finding.number));
    }
    assert_eq!(numbers, (1..=2500).collect::<Vec<_>>());

    let target = fixture.page(&review, (0, 0), 1234).pop().unwrap();
    mark(&fixture, &review, std::slice::from_ref(&target.id), true).unwrap();

    let changed = fixture.page(&review, cursor, 500);
    let marked = ReviewFinding {
        marked: true,
        revision: cursor.0 + 1,
        ..target
    };
    assert_eq!(changed, [marked]);
}

#[test]
fn a_part_finishes_once_and_numbers_run_across_parts() {
    let fixture = Fixture::new();
    let review = fixture.review();
    let store = &fixture.store;
    let running = PartChange {
        state: PartState::Running,
        turn: Some("turn-1".into()),
        reason: None,
    };
    store.set_code_review_part(&review, 1, &running).unwrap();
    let failed = PartChange {
        state: PartState::Failed,
        turn: None,
        reason: Some("exit 1".into()),
    };
    store.set_code_review_part(&review, 1, &failed).unwrap();
    let part = fixture.read().parts.remove(1);
    assert_eq!(part.turn.as_deref(), Some("turn-1"));
    assert_eq!(part.reason.as_deref(), Some("exit 1"));
    assert_eq!((part.state, part.revision), (PartState::Failed, 3));

    fixture.findings(&review, vec![finding(Open)]);
    let done = PartDone {
        findings: vec![finding(Open)],
        ..PartDone::default()
    };
    store.finish_code_review_part(&review, 1, &done).unwrap();
    let numbers: Vec<u32> = fixture
        .page(&review, (0, 0), 10)
        .iter()
        .map(|finding| finding.number)
        .collect();
    assert_eq!(numbers, [1, 2]);
    let before = snapshot(&fixture, &review);
    assert!(store.finish_code_review_part(&review, 1, &done).is_err());
    assert!(store.set_code_review_part(&review, 1, &running).is_err());
    assert_eq!(snapshot(&fixture, &review), before);
}
