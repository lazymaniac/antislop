use super::*;
use crate::lean::content::Content;
use crate::lean::daemon::SessionActionKind;
use crate::lean::interview::Choice;
use crate::lean::store::{ApprovalRequest, Task, TurnStatus};
use crate::lean::tasks::needs_user_action;
use crate::lean::{
    AUDITOR, Core, ORCHESTRATOR, PLAN_REVIEWER, PLANNER, RecoveryAction, TaskRecoveryRequest, git,
};
use serde_json::json;
use std::fs;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::sync::Arc;
use tempfile::TempDir;

fn core() -> (TempDir, Arc<Core>, String) {
    let dir = tempfile::tempdir().unwrap();
    let core = Core::open_example(&dir.path().join("state"));
    let conversation = core.store.create_conversation("/worktree-a").unwrap().id;
    (dir, core, conversation)
}

fn plan(store: &Store, conversation: &str, ids: &[&str]) -> Vec<Task> {
    let specs: Vec<Value> = ids
        .iter()
        .map(|id| {
            json!({"id":id,"title":id,"goal":"g","kind":"implementation","change_kind":"code",
                "acceptance_criteria":[{"id":"C1","text":"verified"}],"reviewer":{"summary":"Check"}})
        })
        .collect();
    store.add_plan(conversation, &specs).unwrap()
}

fn items(core: &Core) -> Vec<AttentionItem> {
    core.attention().unwrap().items
}

fn of(core: &Core, kind: AttentionKind) -> Vec<AttentionItem> {
    let mut items = items(core);
    items.retain(|item| item.kind == kind);
    items
}

fn last_seq(store: &Store) -> u64 {
    store.attention_snapshot().unwrap().watermark
}

/// A turn that ended and was published the way the runtime publishes it.
fn ended_turn(store: &Store, conversation: &str, role: &str, status: TurnStatus) -> u64 {
    ended_plan_turn(store, conversation, role, status, None)
}

fn ended_plan_turn(
    store: &Store,
    conversation: &str,
    role: &str,
    status: TurnStatus,
    plan: Option<&str>,
) -> u64 {
    let turn = store
        .start_turn(conversation, role, "codex", 0, plan)
        .unwrap();
    let error = (status != TurnStatus::Done).then_some("raw: exit 7");
    store.finish_turn(&turn.id, status, error).unwrap();
    store
        .append_event(
            conversation,
            Some(&turn.id),
            None,
            "turn_finished",
            &json!({"role":role,"status":status,"error":error}),
        )
        .unwrap()
}

#[test]
fn attention_task_stop_keeps_its_entry_and_a_restop_is_a_new_occurrence() {
    let (_dir, core, conversation) = core();
    let mut tasks = plan(&core.store, &conversation, &["a", "b"]);
    core.stop(&conversation, &mut tasks[0], status::FAILED, Some("boom a"))
        .unwrap();
    let entry = core
        .store
        .events_since(&conversation, 0, 100)
        .unwrap()
        .into_iter()
        .find(|event| event.kind == "task")
        .unwrap()
        .seq;
    core.stop(
        &conversation,
        &mut tasks[1],
        status::NEEDS_USER,
        Some("why b"),
    )
    .unwrap();
    core.announce_task(&conversation, &tasks[0], Some("repeat"));
    core.stop(&conversation, &mut tasks[0], status::FAILED, Some("boom a"))
        .unwrap();

    let first = of(&core, AttentionKind::TaskStop);
    assert_eq!(first.len(), 2);
    assert_eq!(first[0].arrival_seq, entry);
    assert_eq!(first[0].reason.as_deref(), Some("boom a"));
    assert_eq!(first[0].task.as_deref(), Some(tasks[0].id.as_str()));
    assert_eq!(first, of(&core, AttentionKind::TaskStop), "stable reads");

    tasks[0].status = status::QUEUED.into();
    core.publish_task(&conversation, &tasks[0], None).unwrap();
    assert_eq!(of(&core, AttentionKind::TaskStop), first[1..]);

    core.stop(&conversation, &mut tasks[0], status::FAILED, Some("again"))
        .unwrap();
    let again = of(&core, AttentionKind::TaskStop);
    assert_eq!(again[0], first[1]);
    assert_ne!(again[1].identity, first[0].identity);
    assert!(again[1].arrival_seq > entry);

    // A writer that leaves the stop without an event still ends the occurrence.
    core.store
        .db()
        .execute(
            "UPDATE tasks SET status='queued' WHERE id=?1",
            [&tasks[0].id],
        )
        .unwrap();
    core.stop(&conversation, &mut tasks[0], status::FAILED, Some("third"))
        .unwrap();
    assert!(of(&core, AttentionKind::TaskStop)[1].arrival_seq > again[1].arrival_seq);

    // A newer plan supersedes the old stops.
    plan(&core.store, &conversation, &["c"]);
    assert!(of(&core, AttentionKind::TaskStop).is_empty());
}

#[test]
fn attention_legacy_row_is_never_promoted_and_survives_reopening() {
    let (dir, core, conversation) = core();
    let tasks = plan(&core.store, &conversation, &["a"]);
    core.store
        .db()
        .execute("UPDATE tasks SET status='failed'", [])
        .unwrap();
    let legacy = of(&core, AttentionKind::TaskStop);
    assert!(legacy[0].identity.starts_with("legacy-task:"));
    assert_eq!(legacy[0].arrival_seq, 0);
    let mut task = core
        .store
        .task_by_id(&tasks[0].id)
        .unwrap()
        .expect("stored task");
    core.announce_task(&conversation, &task, None);
    core.stop(&conversation, &mut task, status::FAILED, None)
        .unwrap();
    let reopened = Store::open(&dir.path().join("state/core.db")).unwrap();
    assert_eq!(reopened.attention_snapshot().unwrap().items, legacy);
}

#[test]
fn attention_publication_is_one_transaction_and_reads_one_view() {
    let (dir, core, conversation) = core();
    let mut tasks = plan(&core.store, &conversation, &["a"]);
    let before = core.store.attention_snapshot().unwrap();

    // A failing event insert takes the row change with it.
    core.store
        .db()
        .execute_batch(
            "CREATE TRIGGER reject BEFORE INSERT ON events WHEN NEW.kind='task'
             BEGIN SELECT RAISE(FAIL,'injected'); END;",
        )
        .unwrap();
    assert!(
        core.stop(&conversation, &mut tasks[0], status::FAILED, Some("x"))
            .is_err()
    );
    assert_eq!(
        core.store.plan(&tasks[0].plan_id).unwrap()[0].status,
        "proposed"
    );
    core.store
        .db()
        .execute_batch("DROP TRIGGER reject")
        .unwrap();

    // A stale generation publishes neither.
    let mut stale = tasks[0].clone();
    stale.input_generation += 1;
    stale.status = status::FAILED.into();
    assert!(core.publish_task(&conversation, &stale, None).is_err());
    assert_eq!(core.store.attention_snapshot().unwrap(), before);

    // Held between row update and event insert, another reader sees the old
    // state; once committed it sees the stop at its own event.
    let writer = Connection::open(dir.path().join("state/core.db")).unwrap();
    writer
        .execute_batch("BEGIN IMMEDIATE; UPDATE tasks SET status='failed'")
        .unwrap();
    assert_eq!(core.store.attention_snapshot().unwrap(), before);
    writer
        .execute(
            "INSERT INTO events(conversation_id,plan_id,kind,payload,created_ms)
             VALUES(?1,?2,'task',?3,1)",
            params![
                conversation,
                tasks[0].plan_id,
                json!({"task":tasks[0].id,"status":"failed","round":0,"stop_entry":true})
                    .to_string()
            ],
        )
        .unwrap();
    writer.execute_batch("COMMIT").unwrap();
    let stopped = core.store.attention_snapshot().unwrap();
    assert_eq!(stopped.items[0].arrival_seq, stopped.watermark);

    // An uncommitted resolution moves neither membership nor watermark.
    writer
        .execute_batch(
            "BEGIN IMMEDIATE; UPDATE tasks SET status='queued';
             INSERT INTO events(kind,payload,created_ms) VALUES('notice','{}',2)",
        )
        .unwrap();
    assert_eq!(core.store.attention_snapshot().unwrap(), stopped);
    writer.execute_batch("COMMIT").unwrap();
    let resolved = core.store.attention_snapshot().unwrap();
    assert!(resolved.items.is_empty() && resolved.watermark > stopped.watermark);
}

#[test]
fn attention_coordination_waiting_and_quiet_states() {
    let (_dir, core, conversation) = core();
    let mut tasks = plan(&core.store, &conversation, &["a", "b"]);
    assert!(items(&core).is_empty(), "proposed work is not stopped");
    core.stop(
        &conversation,
        &mut tasks[0],
        status::COORDINATING,
        Some("blocked"),
    )
    .unwrap();
    core.set_status(&conversation, &mut tasks[1], status::WORKING)
        .unwrap();
    assert!(items(&core).is_empty(), "coordination while work continues");
    core.stop(&conversation, &mut tasks[1], status::FAILED, Some("raw"))
        .unwrap();
    assert_eq!(items(&core).len(), 2);

    core.activity.set_plan_running_for_test(&conversation, true);
    let live = items(&core);
    assert_eq!(live.len(), 1, "failure stays, coordination does not");
    assert_eq!(live[0].status, status::FAILED);
    core.activity
        .set_plan_running_for_test(&conversation, false);

    core.store.set_paused(&conversation, true).unwrap();
    assert!(items(&core).is_empty());
    core.store.set_paused(&conversation, false).unwrap();

    for quiet in [status::CANCELLED, status::SKIPPED, status::APPROVED] {
        core.store
            .db()
            .execute("UPDATE tasks SET status=?1", [quiet])
            .unwrap();
        assert!(items(&core).is_empty(), "{quiet}");
    }

    core.stop(
        &conversation,
        &mut tasks[0],
        status::WAITING,
        Some("awaiting an answer"),
    )
    .unwrap();
    assert!(items(&core).is_empty(), "the question owns this wait");
    core.stop(
        &conversation,
        &mut tasks[0],
        status::WAITING,
        Some("usage limit reached"),
    )
    .unwrap();
    assert!(needs_user_action("usage limit reached"));
    assert_eq!(items(&core).len(), 1);
}

#[test]
fn attention_restart_interruption_stays_stopped_until_a_turn_resumes() {
    let (_dir, core, conversation) = core();
    let mut tasks = plan(&core.store, &conversation, &["a"]);
    core.set_status(&conversation, &mut tasks[0], status::WORKING)
        .unwrap();
    let role = format!("worker:{}", tasks[0].id);
    core.store
        .start_turn(&conversation, &role, "codex", 0, None)
        .unwrap();
    core.store.interrupt_running_turns().unwrap();
    core.store.interrupt_unfinished_tasks().unwrap();

    let stopped = items(&core);
    core.activity.set_plan_running_for_test(&conversation, true);
    assert!(items(&core).is_empty(), "busy work may still resume it");
    core.activity
        .set_plan_running_for_test(&conversation, false);
    assert_eq!(items(&core), stopped);
    assert_eq!(stopped.len(), 1);
    assert_eq!(stopped[0].status, "interrupted");
    assert_eq!(stopped[0].arrival_seq, last_seq(&core.store));
    assert!(
        stopped[0]
            .reason
            .as_deref()
            .unwrap()
            .contains("daemon stopped")
    );

    core.store
        .start_turn(&conversation, &role, "codex", 0, None)
        .unwrap();
    assert!(items(&core).is_empty());
}

#[test]
fn attention_session_stops_name_their_role_and_clear_when_superseded() {
    let (_dir, core, conversation) = core();
    let planner = ended_turn(&core.store, &conversation, PLANNER, TurnStatus::Failed);
    let audit = ended_turn(&core.store, &conversation, AUDITOR, TurnStatus::Interrupted);
    let stops = of(&core, AttentionKind::SessionStop);
    assert_eq!(stops.len(), 2);
    assert_eq!(stops[0].arrival_seq, planner);
    assert_eq!(stops[0].role.as_deref(), Some(PLANNER));
    assert_eq!(stops[0].task, None);
    assert_eq!(stops[0].reason.as_deref(), Some("raw: exit 7"));
    assert_eq!(stops[1].arrival_seq, audit);

    ended_turn(&core.store, &conversation, ORCHESTRATOR, TurnStatus::Done);
    assert_eq!(of(&core, AttentionKind::SessionStop), stops[1..]);
    core.store
        .append_event(&conversation, None, None, "session_completed", &json!({}))
        .unwrap();
    assert!(of(&core, AttentionKind::SessionStop).is_empty());
    ended_turn(
        &core.store,
        &conversation,
        ORCHESTRATOR,
        TurnStatus::Cancelled,
    );
    assert!(of(&core, AttentionKind::SessionStop).is_empty());
}

fn approval(store: &Store, conversation: &str, decider: &str) -> String {
    store
        .open_approval(
            conversation,
            &ApprovalRequest {
                turn: "turn",
                role: "worker:t",
                provider: "codex",
                kind: "permission",
                summary: "Run tests?",
                options: &json!([{"id":"yes","label":"Yes"},{"id":"no","label":"No"}]),
                fingerprint: decider,
                decider,
            },
        )
        .unwrap()
}

#[test]
fn attention_approvals_arrive_when_the_user_owns_them() {
    let (_dir, core, conversation) = core();
    let held = approval(&core.store, &conversation, "orchestrator");
    let user = approval(&core.store, &conversation, "user");
    let requested = last_seq(&core.store);
    let first = items(&core);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].identity, format!("approval:{user}"));
    assert_eq!(first[0].arrival_seq, requested);

    core.store.escalate_approval(&conversation, &held).unwrap();
    let both = items(&core);
    assert_eq!(both[1].identity, format!("approval:{held}"));
    assert_eq!(both[1].arrival_seq, last_seq(&core.store));
    assert_eq!(core.store.approval_state(&held).unwrap().0, "open");

    core.store
        .close_approval(&conversation, &user, "settled")
        .unwrap();
    assert_eq!(items(&core), both[1..]);
}

fn question(id: &str) -> Question {
    let choice = |label: &str| Choice {
        label: label.into(),
        description: "d".into(),
    };
    Question {
        id: id.into(),
        context: "c".into(),
        question: format!("{id}?"),
        options: vec![choice("Yes"), choice("No")],
    }
}

#[test]
fn attention_questions_follow_supersession_and_answers() {
    let (_dir, core, conversation) = core();
    let say = |text: &str| {
        core.store.add_message(&conversation, "user", text).unwrap();
    };
    core.store
        .ask_interview_question(&conversation, &question("q1"))
        .unwrap();
    assert_eq!(items(&core)[0].kind, AttentionKind::InterviewQuestion);
    say("[user comment #1 on plan] note");
    say("what do you mean by that?");
    assert_eq!(
        items(&core).len(),
        1,
        "comments and free text answer nothing"
    );
    say("Interview answer (q1)\nAnswer: Yes");
    assert!(items(&core).is_empty());

    core.store
        .interview_summary(&conversation, "Export CSV", 9999)
        .unwrap();
    core.store.finish_interview(&conversation).unwrap();
    assert_eq!(items(&core)[0].kind, AttentionKind::ScopeConfirmation);

    core.store
        .ask_user_decision(&conversation, &question("d1"))
        .unwrap();
    core.store
        .ask_user_decision(&conversation, &question("d2"))
        .unwrap();
    let open = items(&core);
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].subtype.as_deref(), Some("d2"));
    assert_eq!(open[0].kind, AttentionKind::UserDecision);
    say("unrelated");
    assert_eq!(items(&core), open);
    say("Interview answer (d2)\nAnswer: Yes");
    assert!(items(&core).is_empty());
}

#[test]
fn attention_question_ends_when_a_fix_gives_the_session_another_goal() {
    let (_dir, core, conversation) = core();
    let started = || {
        let event = "code_review_fix_started";
        core.store
            .append_event(&conversation, None, None, event, &json!({}))
            .unwrap()
    };
    core.store
        .ask_user_decision(&conversation, &question("d1"))
        .unwrap();
    assert_eq!(items(&core).len(), 1);

    started();
    assert!(items(&core).is_empty());

    core.store
        .ask_user_decision(&conversation, &question("d2"))
        .unwrap();
    assert_eq!(items(&core)[0].subtype.as_deref(), Some("d2"));
}

#[test]
fn attention_completion_matches_action_admission() {
    let (_dir, core, conversation) = core();
    let complete = || {
        core.store
            .append_event(
                &conversation,
                None,
                None,
                "session_completed",
                &json!({"summary":"Finished","cleanup_complete":true}),
            )
            .unwrap()
    };
    let first = complete();
    core.store.set_paused(&conversation, true).unwrap();
    core.store
        .add_message(&conversation, "user", "[user comment #1 on plan] nit")
        .unwrap();
    let card = items(&core);
    assert_eq!(card[0].arrival_seq, first);
    assert_eq!(card[0].identity, format!("completion:{first}"));

    core.store
        .queue_completion_action(
            &conversation,
            first,
            SessionActionKind::ContinueWork,
            &crate::id(),
        )
        .unwrap();
    assert!(items(&core).is_empty(), "the receipt withdraws the card");
    let second = complete();
    assert_eq!(items(&core)[0].arrival_seq, second);
    core.store
        .add_message(&conversation, "user", "one more thing")
        .unwrap();
    assert!(items(&core).is_empty());
}

#[test]
fn attention_deferred_question_and_later_failure_are_both_visible() {
    let (_dir, core, conversation) = core();
    let mut task = plan(&core.store, &conversation, &["a"]).remove(0);
    core.set_status(&conversation, &mut task, status::WORKING)
        .unwrap();
    let turn = core
        .store
        .start_turn(
            &conversation,
            &format!("worker:{}", task.id),
            "codex",
            0,
            Some(&task.plan_id),
        )
        .unwrap();
    let request = core
        .store
        .ask_agent_question(&conversation, &turn.id, "format", "Which format?")
        .unwrap();
    core.wait_for_question(&conversation, &mut task, &request, false)
        .unwrap();
    core.store
        .finish_turn(&turn.id, TurnStatus::Done, None)
        .unwrap();
    assert!(items(&core).is_empty(), "the orchestrator holds it");

    core.store
        .defer_question_to_user(&conversation, &request, "Your call")
        .unwrap();
    let deferred = last_seq(&core.store);
    core.store
        .defer_question_to_user(&conversation, &request, "Still your call")
        .unwrap();
    let open = items(&core);
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].kind, AttentionKind::AgentQuestion);
    assert_eq!(open[0].arrival_seq, deferred);
    assert_eq!(open[0].task.as_deref(), Some(task.id.as_str()));

    core.stop(&conversation, &mut task, status::FAILED, Some("boom"))
        .unwrap();
    let stop = of(&core, AttentionKind::TaskStop);
    assert!(stop[0].identity.starts_with("task:"), "{stop:?}");
    assert!(stop[0].arrival_seq > deferred);

    assert_eq!(of(&core, AttentionKind::AgentQuestion), open);
    plan(&core.store, &conversation, &["b"]);
    assert!(of(&core, AttentionKind::AgentQuestion).is_empty());
}

#[test]
fn attention_deferred_question_leaves_with_its_settled_task() {
    let (dir, core, _) = core();
    let project = dir.path().join("project");
    fs::create_dir(&project).unwrap();
    git::ok(&project, &["init", "-q"]).unwrap();
    let conversation = core
        .store
        .create_conversation(project.to_str().unwrap())
        .unwrap()
        .id;
    let mut task = plan(&core.store, &conversation, &["a"]).remove(0);
    let turn = core
        .store
        .start_turn(
            &conversation,
            &format!("worker:{}", task.id),
            "codex",
            0,
            Some(&task.plan_id),
        )
        .unwrap();
    let request = core
        .store
        .ask_agent_question(&conversation, &turn.id, "format", "Which format?")
        .unwrap();
    core.wait_for_question(&conversation, &mut task, &request, false)
        .unwrap();
    core.store
        .finish_turn(&turn.id, TurnStatus::Done, None)
        .unwrap();
    core.store
        .defer_question_to_user(&conversation, &request, "Your call")
        .unwrap();
    let listed = || of(&core, AttentionKind::AgentQuestion).len();

    for settled in [status::APPROVED, status::SKIPPED, "superseded"] {
        core.set_status(&conversation, &mut task, status::WAITING)
            .unwrap();
        assert_eq!(listed(), 1);
        core.set_status(&conversation, &mut task, settled).unwrap();
        assert_eq!(listed(), 0, "{settled}");
    }

    core.set_status(&conversation, &mut task, status::WAITING)
        .unwrap();
    assert_eq!(listed(), 1);
    core.recover_task(TaskRecoveryRequest {
        conversation: conversation.clone(),
        plan: task.plan_id.clone(),
        task: task.id.clone(),
        action: RecoveryAction::CancelTask,
        consent_files: None,
        freshness_token: core
            .task_freshness_token(&conversation, &task.plan_id, &task.id)
            .unwrap(),
        message: None,
    })
    .unwrap();
    assert_eq!(listed(), 0, "cancelled");
}

#[test]
fn attention_liveness_is_sampled_before_and_after_the_snapshot_read() {
    let (_dir, core, conversation) = core();
    ended_turn(&core.store, &conversation, AUDITOR, TurnStatus::Failed);
    let read_while_plan_becomes = |running: bool| {
        core.attention_reading(|| {
            let snapshot = core.store.attention_snapshot();
            core.activity
                .set_plan_running_for_test(&conversation, running);
            snapshot
        })
        .unwrap()
        .items
    };
    assert!(read_while_plan_becomes(true).is_empty(), "work started");
    assert!(read_while_plan_becomes(false).is_empty(), "work ended");
    assert_eq!(items(&core).len(), 1);
}

#[test]
fn attention_liveness_covers_more_conversations_than_are_listed() {
    let (_dir, core, oldest) = core();
    core.store
        .db()
        .execute("UPDATE conversations SET created_ms=0", [])
        .unwrap();
    for _ in 0..200 {
        core.store.create_conversation("/worktree-b").unwrap();
    }
    assert!(
        core.store
            .conversations()
            .unwrap()
            .iter()
            .all(|conversation| conversation.id != oldest)
    );
    ended_turn(&core.store, &oldest, AUDITOR, TurnStatus::Failed);
    assert_eq!(items(&core).len(), 1);
    core.activity.set_plan_running_for_test(&oldest, true);
    assert!(items(&core).is_empty());
}

#[test]
fn attention_session_stops_hide_while_their_role_may_still_act() {
    let (_dir, core, conversation) = core();
    let activity = &core.activity;
    let roles = || -> Vec<String> {
        of(&core, AttentionKind::SessionStop)
            .into_iter()
            .filter_map(|item| item.role)
            .collect()
    };
    ended_turn(&core.store, &conversation, PLANNER, TurnStatus::Failed);
    ended_turn(&core.store, &conversation, AUDITOR, TurnStatus::Failed);
    assert_eq!(roles(), [PLANNER, AUDITOR]);

    activity.set_orchestrator_running_for_test(&conversation, true);
    assert_eq!(roles(), [AUDITOR], "a retry may be on its way");
    activity.set_orchestrator_running_for_test(&conversation, false);
    assert_eq!(roles(), [PLANNER, AUDITOR]);

    activity.set_plan_running_for_test(&conversation, true);
    assert_eq!(roles(), [PLANNER]);
    activity.set_plan_running_for_test(&conversation, false);
    assert_eq!(roles(), [PLANNER, AUDITOR]);

    activity.set_agent_review_running_for_test(&conversation, true);
    assert!(roles().is_empty());
    activity.set_agent_review_running_for_test(&conversation, false);
    assert_eq!(roles(), [PLANNER, AUDITOR]);
}

#[test]
fn attention_reviewing_role_stops_leave_with_their_plan() {
    let (_dir, core, conversation) = core();
    let old = plan(&core.store, &conversation, &["a"]).remove(0).plan_id;
    for role in [AUDITOR, PLAN_REVIEWER] {
        ended_plan_turn(
            &core.store,
            &conversation,
            role,
            TurnStatus::Failed,
            Some(&old),
        );
    }
    assert_eq!(of(&core, AttentionKind::SessionStop).len(), 2);

    plan(&core.store, &conversation, &["b"]);
    assert!(of(&core, AttentionKind::SessionStop).is_empty());
}

#[test]
fn attention_planner_blocker_is_a_session_stop() {
    let (_dir, core, conversation) = core();
    ended_turn(&core.store, &conversation, PLANNER, TurnStatus::Done);
    assert!(items(&core).is_empty());
    core.store
        .add_message(&conversation, "planner-blocker", "need the target")
        .unwrap();
    let stop = of(&core, AttentionKind::SessionStop);
    assert_eq!(stop.len(), 1);
    assert_eq!(stop[0].arrival_seq, last_seq(&core.store));
    assert_eq!(stop[0].reason.as_deref(), Some("need the target"));
    assert_eq!(stop[0].status, "blocked");
    ended_turn(&core.store, &conversation, ORCHESTRATOR, TurnStatus::Done);
    assert!(items(&core).is_empty());
}

fn hide_message(store: &Store, conversation: &str, nth: u32) -> (PathBuf, PathBuf) {
    let stored: String = store
        .db()
        .query_row(
            "SELECT text FROM messages WHERE conversation_id=?1 AND author='user'
             ORDER BY seq LIMIT 1 OFFSET ?2",
            params![conversation, nth],
            |row| row.get(0),
        )
        .unwrap();
    let reference = Content::reference(&stored).unwrap();
    let path = store.content.path(&reference).unwrap();
    let hidden = path.with_extension("hidden");
    fs::rename(&path, &hidden).unwrap();
    (hidden, path)
}

#[test]
fn attention_unreadable_conversation_is_left_out_and_reported() {
    let (_dir, core, damaged) = core();
    let healthy = core.store.create_conversation("/worktree-b").unwrap().id;
    ended_turn(&core.store, &healthy, ORCHESTRATOR, TurnStatus::Failed);
    let stop = items(&core);
    assert_eq!(stop.len(), 1);
    approval(&core.store, &damaged, "user");
    let say = |text: &str| {
        core.store.add_message(&damaged, "user", text).unwrap();
    };
    say("Export the report");
    core.store
        .ask_interview_question(&damaged, &question("q1"))
        .unwrap();
    say("and keep the header");
    let whole = core.attention().unwrap();
    assert_eq!(whole.items.len(), 3);
    assert!(whole.complete && whole.failures.is_empty());

    let missing = io::Error::from_raw_os_error(libc::ENOENT).to_string();
    for (nth, label) in [(0, None), (1, Some("Export the report"))] {
        let (hidden, path) = hide_message(&core.store, &damaged, nth);
        let partial = core.attention().unwrap();
        assert_eq!(partial.items, stop);
        assert!(!partial.complete);
        let [failure] = &partial.failures[..] else {
            panic!("{:?}", partial.failures);
        };
        assert_eq!(failure.conversation, damaged);
        assert_eq!(failure.project, "/worktree-a");
        assert_eq!(failure.label.as_deref(), label);
        assert!(failure.error.contains(&missing), "{}", failure.error);
        fs::rename(hidden, path).unwrap();
        assert_eq!(core.attention().unwrap(), whole);
    }

    core.store
        .db()
        .execute(
            "UPDATE events SET payload='{' WHERE kind='approval_requested'",
            [],
        )
        .unwrap();
    let partial = core.attention().unwrap();
    assert_eq!(partial.items, stop);
    assert_eq!(partial.failures[0].conversation, damaged);
    assert_eq!(partial.failures[0].error, "malformed JSON");
}

#[test]
fn attention_engine_error_fails_the_whole_snapshot() {
    use rusqlite::{ErrorCode, ffi};

    let (dir, core, conversation) = core();
    ended_turn(&core.store, &conversation, ORCHESTRATOR, TurnStatus::Failed);
    let (page, size): (u64, u64) = {
        let db = core.store.db();
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        db.query_row(
            "SELECT rootpage,(SELECT page_size FROM pragma_page_size)
             FROM sqlite_schema WHERE name='sqlite_autoindex_pauses_1'",
            [],
            |row| Ok((row.get::<_, i64>(0)? as u64, row.get::<_, i64>(1)? as u64)),
        )
        .unwrap()
    };
    let path = dir.path().join("state/core.db");
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .write_all_at(&vec![0xff; size as usize], (page - 1) * size)
        .unwrap();
    let error = Store::open(&path)
        .unwrap()
        .attention_snapshot()
        .unwrap_err();
    assert!(
        matches!(&error, Error::Sql(rusqlite::Error::SqliteFailure(cause, _))
            if cause.code == ErrorCode::DatabaseCorrupt),
        "{error:?}"
    );

    for code in [
        ffi::SQLITE_BUSY,
        ffi::SQLITE_LOCKED,
        ffi::SQLITE_IOERR,
        ffi::SQLITE_CANTOPEN,
        ffi::SQLITE_ERROR,
    ] {
        let cause = rusqlite::Error::SqliteFailure(ffi::Error::new(code), None);
        assert!(!is_record_failure(&Error::Sql(cause)), "{code}");
    }
}

#[test]
fn attention_without_a_question_never_loads_user_messages() {
    let (_dir, core, conversation) = core();
    core.store
        .add_message(&conversation, "user", "Export the report")
        .unwrap();
    core.store
        .db()
        .execute(
            "INSERT INTO session_titles(conversation,title) VALUES(?1,'Export')",
            [&conversation],
        )
        .unwrap();
    hide_message(&core.store, &conversation, 0);
    let snapshot = core.attention().unwrap();
    assert!(snapshot.complete, "{:?}", snapshot.failures);
}

#[test]
fn attention_watermark_survives_deleting_the_newest_conversation() {
    let (_dir, core, _) = core();
    let newest = core.store.create_conversation("/worktree-b").unwrap().id;
    ended_turn(&core.store, &newest, ORCHESTRATOR, TurnStatus::Failed);
    let before = last_seq(&core.store);
    assert!(before > 0);
    core.delete_session(&newest, false).unwrap();
    assert_eq!(last_seq(&core.store), before);
}
