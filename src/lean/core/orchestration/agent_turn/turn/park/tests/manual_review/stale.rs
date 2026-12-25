//! A review that ran in this process, finishing after its subject moved on.

use super::*;

#[test]
fn parked_manual_review_stale_snapshot_asks_for_a_new_review() {
    let manual = Manual::new(false);
    let (review, turn) = manual.parked_review();
    std::fs::write(manual.project.join("base.txt"), "newer edit\n").unwrap();
    manual.wake(&turn);
    assert_eq!(join(review).unwrap().notice, CHANGED);
    let row = manual.row();
    assert_eq!(row.status, status::NEEDS_USER);
    assert!(row.verdict.is_none(), "{:?}", row.verdict);
    assert!(row.feedback.unwrap().get("manual_snapshot").is_none());
    assert!(row.report.unwrap().contains(CHANGED));
    assert_eq!(manual.outcomes(), [CHANGED]);
    let again = manual.recover(RecoveryAction::ReviewManualSnapshot);
    assert_eq!(again.unwrap().status, status::NEEDS_USER);
    assert_eq!(manual.row().verdict.unwrap()["approved"], true);
}

#[test]
fn parked_manual_review_stale_ignores_an_unrelated_file() {
    let manual = Manual::new(false);
    let (review, turn) = manual.parked_review();
    std::fs::write(manual.project.join("unrelated.txt"), "other work\n").unwrap();
    manual.wake(&turn);
    join(review).unwrap();
    assert_eq!(manual.row().verdict.unwrap()["approved"], true);
}

#[test]
fn parked_manual_review_stale_task_keeps_its_row() {
    for change in ["generation", "round", "result", "status"] {
        let manual = Manual::new(false);
        let (review, turn) = manual.parked_review();
        take_over(&manual, manual.row(), change);
        manual.wake(&turn);
        let error = join(review).unwrap_err().to_string();
        assert!(error.contains("discarded"), "{change}: {error}");
        let row = manual.row();
        assert!(row.verdict.is_none(), "{change}: {:?}", row.verdict);
        assert!(row.feedback.unwrap().get("manual_snapshot").is_none());
        let kept = match change {
            "status" => row.status == status::COORDINATING,
            "round" => row.round == 2,
            "result" => row.result == row.base,
            _ => row.input_generation == 7,
        };
        assert!(kept, "{change}");
        assert_eq!(manual.outcomes().len(), 1, "{change}");
    }
}
