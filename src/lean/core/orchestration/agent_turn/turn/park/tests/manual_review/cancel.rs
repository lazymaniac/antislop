//! Actions on the reviewed task while its review is active.

use super::*;

#[test]
fn parked_manual_review_cancel_ends_it_before_anything_else_acts() {
    let manual = Manual::new(false);
    let (review, _) = manual.parked_review();
    // Holding the source scope keeps the cancelled review from ending.
    let source = manual
        .harness
        .core
        .locks
        .source(&manual.harness.conversation);
    let held = source.lock().unwrap();
    let response = manual.recover(RecoveryAction::CancelTask).unwrap();
    assert!(
        response.notice.contains("cancelling"),
        "{}",
        response.notice
    );
    assert_eq!(manual.row().status, status::CANCELLED);
    let early = manual.recover(RecoveryAction::RetryWithGuidance);
    let early = early.unwrap_err().to_string();
    assert!(early.contains("manual recovery is active"), "{early}");
    drop(held);
    assert!(join(review).is_err());
    assert_retry_keeps_the_task(&manual);
    stop(&manual.harness);
}

/// Once the review has ended, a retry is accepted and nothing cancels it again.
fn assert_retry_keeps_the_task(manual: &Manual) {
    let retry = manual.recover(RecoveryAction::RetryWithGuidance).unwrap();
    assert_ne!(retry.status, status::CANCELLED);
    std::thread::sleep(Duration::from_millis(500));
    assert_ne!(manual.row().status, status::CANCELLED);
    let reviewer = manual.harness.turn(&manual.reviewer()).unwrap();
    assert_eq!(manual.harness.status(&manual.reviewer()), "cancelled");
    let typed = manual.harness.prompts();
    let typed = typed.iter().filter(|(turn, _)| *turn == reviewer.id);
    assert_eq!(typed.count(), 1);
}

#[test]
fn parked_manual_review_rejects_other_actions_until_it_ends() {
    let manual = Manual::new(false);
    let (review, turn) = manual.parked_review();
    let retry = manual.recover(RecoveryAction::RetryWithGuidance);
    let retry = retry.unwrap_err().to_string();
    assert!(retry.contains("manual recovery is active"), "{retry}");
    let restart = manual.recover(RecoveryAction::RestartAgent);
    let restart = restart.unwrap_err().to_string();
    assert!(restart.contains("cancel the task"), "{restart}");
    manual.assert_parked();
    manual.wake(&turn);
    join(review).unwrap();
}

#[test]
fn parked_manual_review_failure_before_wake_is_recorded() {
    let manual = Manual::new(false);
    let (review, turn) = manual.parked_review();
    let store = &manual.harness.core.store;
    store
        .finish_parked(&turn, None, store::TurnStatus::Failed, Some("exited"))
        .unwrap();
    manual.wake(&turn);
    let error = join(review).unwrap_err().to_string();
    assert!(error.contains("manual snapshot reviewer failed"), "{error}");
    assert_eq!(manual.row().status, status::FAILED);
}
