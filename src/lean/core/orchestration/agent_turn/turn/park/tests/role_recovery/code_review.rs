//! A finished code review is published from what was recorded, so a restart
//! needs nothing of the reviewed change.

use super::*;

#[test]
fn parked_role_recovery_publishes_a_code_review_whose_checkout_is_gone() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let (mut task, turn, _) = park_code_review(&mut harness);
    settle_with(&harness, &turn, &approval("passed"));
    let worktree = worktree_path(&harness.core.state, &task).unwrap();
    std::fs::remove_dir_all(&worktree).unwrap();
    task.result = None;
    harness.core.store.update_task(&task).unwrap();

    harness.reopen(Startup::Resume);
    until("the review is published", || harness.owed() == 0);
    assert_eq!(finished_code_reviews(&harness), 1);
    assert_eq!(code_review_messages(&harness), 1);
    stop(&harness);
}
