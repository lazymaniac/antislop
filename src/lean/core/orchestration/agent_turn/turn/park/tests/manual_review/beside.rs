//! What finishes while a manual snapshot reviewer is parked.

use super::*;
use crate::lean::core::task::execution::task_execution::worker::writer_worktree;
use crate::lean::git;
use crate::lean::tasks::TaskContract;

#[test]
fn parked_manual_review_blocks_nothing() {
    let manual = Manual::new(false);
    let (review, turn) = manual.parked_review();
    let core = manual.harness.core.clone();
    let task = manual.task.clone();
    let project = manual.project.clone();
    promptly("a writer allocation", move || {
        let spec: TaskContract = serde_json::from_value(task.spec.clone()).unwrap();
        core.writer_base(&task.plan_id, &spec, &project).unwrap()
    });
    deliver_artifact(&manual);
    let core = manual.harness.core.clone();
    let retry = manual
        .harness
        .recovery_request(&manual.other, RecoveryAction::RetryWithGuidance);
    promptly("a retry of another task", move || {
        core.recover_task(retry).unwrap()
    });
    // A message names the round it is for, so the retried one must have begun.
    until("the retried task started", || {
        let store = &manual.harness.core.store;
        let retried = store.task_by_id(&manual.other.id).unwrap().unwrap();
        retried.round > manual.other.round
    });
    let core = manual.harness.core.clone();
    let conversation = manual.harness.conversation.clone();
    let recipient = manual.other.id.clone();
    promptly("an addressed message", move || {
        core.submit_addressed(&conversation, "Look again", Some(&recipient))
            .unwrap()
    });
    manual.assert_parked();
    manual.wake(&turn);
    assert_eq!(join(review).unwrap().status, status::NEEDS_USER);
    stop(&manual.harness);
}

/// Delivers an untracked document from another conversation of the project.
fn deliver_artifact(manual: &Manual) {
    let core = manual.harness.core.clone();
    let project = manual.project.clone();
    promptly("an artifact delivery", move || deliver(&core, &project));
}

fn deliver(core: &Core, project: &Path) {
    let conversation = core.store.test_conversation(project).id;
    let value = json!({"id":"report","title":"Report","goal":"Write report",
        "kind":"analysis","change_kind":"artifact","delivery":"untracked",
        "outputs":["delivered.md"],"acceptance_criteria":[{"id":"C1","text":"Written"}]});
    let spec: TaskContract = serde_json::from_value(value).unwrap();
    let encoded = serde_json::to_value(&spec).unwrap();
    let mut task = core.store.add_plan(&conversation, &[encoded]).unwrap();
    let change = committed_report(core, &mut task[0], &spec, project);
    let base = task[0].base.clone().unwrap();
    let cancel = AtomicBool::new(false);
    let outcome = core
        .deliver_artifact_change(&task[0], &spec, project, &base, &change, &cancel)
        .unwrap();
    assert_eq!(outcome, git::Integration::Applied);
}

fn committed_report(
    core: &Core,
    task: &mut store::Task,
    spec: &TaskContract,
    project: &Path,
) -> String {
    let worktree = writer_worktree(core, task, spec, project).unwrap().unwrap();
    std::fs::write(worktree.join("delivered.md"), "report\n").unwrap();
    let purpose = git::CommitPurpose::TestFixture;
    git::commit_artifacts(&worktree, &spec.outputs, purpose, true).unwrap()
}

#[test]
fn parked_manual_review_single_agent_leaves_the_slot_holder_able_to_retry() {
    let manual = Manual::new(true);
    let (review, turn) = manual.parked_review();
    let core = manual.harness.core.clone();
    let conversation = manual.harness.conversation.clone();
    let orchestrator = orchestrator_turn(&manual);
    let cancel = AtomicBool::new(false);
    let slot = core
        .execution
        .enter(&orchestrator, &conversation, ORCHESTRATOR, &cancel)
        .unwrap();
    manual.wake(&turn);
    std::thread::sleep(Duration::from_secs(1));
    let reply = retry_from(&manual, orchestrator);
    assert_eq!(reply["retried"], manual.other.id.as_str());
    assert!(!review.is_finished(), "the review waits for the slot");
    drop(slot);
    assert_eq!(join(review).unwrap().status, status::NEEDS_USER);
    assert_eq!(manual.row().verdict.unwrap()["approved"], true);
    stop(&manual.harness);
}

/// The slot holder's `retry_task` for the other task.
fn retry_from(manual: &Manual, turn: String) -> Value {
    let core = manual.harness.core.clone();
    let conversation = manual.harness.conversation.clone();
    let task = manual.other.id.clone();
    promptly("retry_task replies", move || {
        core.retry_failed_task(&conversation, ORCHESTRATOR, &turn, &task, "Again")
            .unwrap()
    })
}

/// An orchestrator turn bound to the accepted plan, as `retry_task` needs.
fn orchestrator_turn(manual: &Manual) -> String {
    let store = &manual.harness.core.store;
    let plan = Some(manual.task.plan_id.as_str());
    store
        .start_turn(
            &manual.harness.conversation,
            ORCHESTRATOR,
            "fixture",
            0,
            plan,
        )
        .unwrap()
        .id
}
