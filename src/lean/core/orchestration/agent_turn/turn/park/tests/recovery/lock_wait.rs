//! A restart or cancel asked for while the result of a recovered turn waits
//! for the worktree lock.

use super::*;
use crate::lean::git::{self, worktree_lock::*};
use crate::lean::{RecoveryAction, TaskRecoveryRequest};
use std::fs;

/// A code task whose worker finished while parked, held after a restart.
fn finished_worker() -> (Harness, PathBuf, store::Task, String) {
    let mut harness = Harness::new(ProviderKind::Claude);
    let project = harness.directory.path().join("project");
    fs::create_dir(&project).unwrap();
    git::ok(&project, &["init", "-q", "-b", "main"]).unwrap();
    fs::write(project.join("a.txt"), "base\n").unwrap();
    git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
    let project = project.canonicalize().unwrap();
    harness.conversation = harness.core.store.test_conversation(&project).id;
    let spec = json!({"id":"write","title":"Write","goal":"Create hello.txt",
        "kind":"implementation","change_kind":"code",
        "acceptance_criteria":[{"id":"C1","text":"The file exists"}]});
    let store = &harness.core.store;
    let mut task = store.add_plan(&harness.conversation, &[spec]).unwrap();
    let mut task = task.remove(0);
    harness.accept(&task.plan_id);
    task.status = "working".into();
    task.round = 1;
    harness.core.store.update_task(&task).unwrap();
    let turn = settled_turn(&harness, &task, &project);
    harness.reopen(Startup::Hold);
    (harness, project, task, turn)
}

fn settled_turn(harness: &Harness, task: &store::Task, project: &Path) -> String {
    let record = Parked {
        continuation: Continuation::TaskWorker {
            task: task.id.clone(),
            round: 1,
        },
        cwd: Some(project.to_path_buf()),
        ..parked(&format!("worker:{}", task.id))
    };
    let turn = harness.running(&record, Some(&task.plan_id));
    harness.park_record(&record, &turn, None);
    let result = json!({"type":"completed","report":"done","summary":"done",
        "commit_message":"feat: add hello"});
    settle_with(harness, &turn, &result);
    turn
}

/// Continues the session and asks for `action` while the result waits.
fn ask_while_waiting(
    harness: &Harness,
    project: &Path,
    task: &store::Task,
    action: RecoveryAction,
) {
    let held = hold_worktrees(project);
    let conversation = &harness.conversation;
    harness.core.pause(conversation, false).unwrap();
    until("the result waits for the lock", || {
        worktree_waiters(project) == 1
    });
    let freshness_token = harness
        .core
        .task_freshness_token(conversation, &task.plan_id, &task.id)
        .unwrap();
    let request = TaskRecoveryRequest {
        conversation: conversation.clone(),
        plan: task.plan_id.clone(),
        task: task.id.clone(),
        action,
        freshness_token,
        message: None,
        consent_files: None,
    };
    harness.core.recover_task(request).unwrap();
    drop(held);
}

fn status_of(harness: &Harness, task: &store::Task) -> String {
    let task = harness.core.store.task_by_id(&task.id).unwrap();
    task.unwrap().status
}

fn restart_queued(harness: &Harness, task: &store::Task) -> bool {
    let restarts = harness.core.activity.task_restarts.lock().unwrap();
    restarts.contains_key(&task.id)
}

#[test]
fn parked_recovery_lock_wait_restarts_the_agent() {
    let (harness, project, task, turn) = finished_worker();
    ask_while_waiting(&harness, &project, &task, RecoveryAction::RestartAgent);
    let role = format!("worker:{}", task.id);
    until("the task runs again", || {
        harness.turn(&role).is_some_and(|latest| latest.id != turn)
    });
    assert!(!restart_queued(&harness, &task));
    assert_ne!(status_of(&harness, &task), "cancelled");
    harness.core.cancel(&harness.conversation);
    harness.idle();
}

#[test]
fn parked_recovery_lock_wait_cancels_the_task() {
    let (harness, project, task, turn) = finished_worker();
    ask_while_waiting(&harness, &project, &task, RecoveryAction::CancelTask);
    until("the request is carried out", || {
        !restart_queued(&harness, &task)
    });
    harness.idle();
    assert_eq!(status_of(&harness, &task), "cancelled");
    let role = format!("worker:{}", task.id);
    assert_eq!(harness.turn(&role).unwrap().id, turn);
}
