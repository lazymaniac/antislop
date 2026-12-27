use super::*;
use crate::lean::daemon::Client;
use crate::lean::terminal::Input;
use crate::lean::tui::{
    App, InputBuffer, Kind, Picker, Update, details::Composer, workspace::ProjectConn,
};
use ratatui::{Terminal, backend::TestBackend};
use serde_json::json;

const A: &str = "/dev/null";
const B: &str = "/nonexistent/daemon-b";

fn item(conversation: &str, kind: &str, identity: &str, seq: u64, ms: i64) -> Value {
    json!({
        "conversation": conversation, "project": format!("/owner/{conversation}"),
        "label": conversation, "kind": kind, "identity": identity,
        "arrival_seq": seq, "created_ms": ms, "title": identity, "status": "open",
    })
}

fn task_stop(conversation: &str, task: &str, seq: u64) -> Value {
    let mut value = item(
        conversation,
        "task_stop",
        &format!("task:p:{task}:0:0:{seq}"),
        seq,
        seq as i64,
    );
    value["plan"] = json!("p");
    value["task"] = json!(task);
    value
}

fn snapshot(watermark: u64, items: &[Value]) -> Value {
    json!({"items": items, "watermark": watermark, "complete": true})
}

struct Daemons {
    app: App,
    a: Arc<DaemonScope>,
    b: Arc<DaemonScope>,
}

fn daemons() -> Daemons {
    let mut app = App::test_app();
    let a = app
        .attention
        .register(Path::new(A), Path::new("/project/a"));
    let b = app
        .attention
        .register(Path::new(B), Path::new("/project/b"));
    Daemons { app, a, b }
}

fn poll(app: &mut App, scope: &DaemonScope, reply: Result<Value, String>) {
    let project = scope.representative.lock().unwrap().0.clone();
    let (generation, serial) = scope.poll_turn(&project).unwrap();
    deliver(app, scope, generation, serial, reply);
}

fn deliver(
    app: &mut App,
    scope: &DaemonScope,
    generation: u64,
    serial: u64,
    reply: Result<Value, String>,
) {
    app.apply_update(Update::Attention {
        daemon: scope.daemon.clone(),
        generation,
        serial,
        reply,
    });
}

fn of(scope: &DaemonScope, conversation: &str) -> ConversationKey {
    ConversationKey::new(&scope.daemon, conversation)
}

fn identities(app: &App) -> Vec<String> {
    app.attention_queue()
        .records()
        .into_iter()
        .map(|record| {
            format!(
                "{}:{}:{}",
                if record.key.conversation.daemon == Path::new(A) {
                    "a"
                } else {
                    "b"
                },
                record.key.conversation.conversation,
                record.item.identity
            )
        })
        .collect()
}

fn events(app: &mut App, events: Vec<Value>) {
    app.apply_update(Update::Events {
        conversation: app.active_conversation_key(),
        generation: app.generation,
        events,
        idle: false,
        observer: false,
    });
}

fn event(seq: u64, kind: &str, payload: Value) -> Value {
    json!({"seq": seq, "kind": kind, "plan_id": "p", "payload": payload})
}

#[test]
fn queue_merges_daemons_stably_through_polls_and_switches() {
    let Daemons { mut app, a, b } = daemons();
    let active = app.conversation.clone();
    // Daemon a's clock runs backwards; its own sequence order still holds.
    let first = snapshot(
        9,
        &[
            item("other", "session_completion", "completion:5", 5, 10),
            item(&active, "approval", "approval:x", 3, 50),
            item(&active, "approval", "approval:x", 3, 50),
        ],
    );
    let second = snapshot(
        4,
        &[
            item("other", "approval", "approval:x", 2, 50),
            item("third", "interview_question", "question:q:4", 4, 60),
        ],
    );
    poll(&mut app, &a, Ok(first.clone()));
    poll(&mut app, &b, Ok(second.clone()));
    let expected = [
        format!("a:{active}:approval:x"),
        "a:other:completion:5".into(),
        "b:other:approval:x".into(),
        "b:third:question:q:4".into(),
    ];
    // Equal times fall back to the daemon key: /dev/null before /nonexistent.
    assert_eq!(identities(&app), expected);
    let records = app.attention_queue().records();
    for record in &records {
        assert_eq!(
            app.attention_queue().get(&record.key).as_ref(),
            Some(record)
        );
        assert_eq!(
            app.attention_queue().owner(&record.key.conversation),
            Some(record.owner.as_path())
        );
    }
    poll(&mut app, &b, Ok(second));
    poll(&mut app, &a, Ok(first));
    app.open("other".into());
    assert_eq!(app.attention_queue().records(), records);
}

#[test]
fn attention_events_settle_one_occurrence_and_older_replies_cannot_restore_it() {
    let Daemons { mut app, a, b } = daemons();
    let active = app.conversation.clone();
    let open = [
        task_stop(&active, "t1", 2),
        task_stop(&active, "t2", 3),
        item(&active, "approval", "approval:x", 4, 4),
        item(&active, "approval", "approval:y", 5, 5),
        item(&active, "interview_question", "question:q1:6", 6, 6),
        item("other", "approval", "approval:x", 7, 7),
    ];
    let elsewhere = [item(&active, "approval", "approval:x", 1, 100)];
    poll(&mut app, &a, Ok(snapshot(7, &open)));
    poll(&mut app, &b, Ok(snapshot(7, &elsewhere)));
    let question = json!({"id":"q1", "context":"Choosing", "question":"Which?",
        "options":[{"label":"one"}, {"label":"two"}]});
    events(&mut app, vec![event(6, "interview_question", question)]);
    assert_eq!(identities(&app).len(), 7);
    assert!(app.view.interview_question.is_some());

    events(
        &mut app,
        vec![event(7, "approval_resolved", json!({"request":"y"}))],
    );
    assert_eq!(identities(&app).len(), 7, "the snapshot covers seq 7");

    events(
        &mut app,
        vec![event(10, "approval_resolved", json!({"request":"x"}))],
    );
    events(
        &mut app,
        vec![event(11, "task", json!({"task":"t1", "status":"working"}))],
    );
    events(
        &mut app,
        vec![event(
            12,
            "message",
            json!({"author":"user", "text":"Interview answer (q1)\none"}),
        )],
    );
    let remaining = [
        format!("a:{active}:task:p:t2:0:0:3"),
        format!("a:{active}:approval:y"),
        "a:other:approval:x".into(),
        format!("b:{active}:approval:x"),
    ];
    assert_eq!(identities(&app), remaining);

    // A reply read before the answers still lists them.
    poll(&mut app, &a, Ok(snapshot(9, &open)));
    assert_eq!(identities(&app), remaining);

    let mut again = open[1..2].to_vec();
    again.extend([
        open[3].clone(),
        open[5].clone(),
        task_stop(&active, "t1", 13),
    ]);
    poll(&mut app, &a, Ok(snapshot(13, &again)));
    assert!(identities(&app).contains(&format!("a:{active}:task:p:t1:0:0:13")));
    // Replayed history settles nothing a newer snapshot reported.
    events(
        &mut app,
        vec![event(11, "task", json!({"task":"t1", "status":"working"}))],
    );
    assert_eq!(identities(&app).len(), 5);
}

#[test]
fn attention_completion_and_question_resolutions_name_one_occurrence() {
    let Daemons { mut app, a, .. } = daemons();
    let active = app.conversation.clone();
    let open = [
        item(&active, "session_completion", "completion:3", 3, 3),
        item(&active, "scope_confirmation", "question:s:4", 4, 4),
        item(&active, "session_stop", "session:planner:t", 5, 5),
    ];
    poll(&mut app, &a, Ok(snapshot(5, &open)));
    let completed = event(9, "session_completed", json!({}));
    let settled: Vec<_> =
        Resolution::from_event(&completed, (Some(4), None), (Some(3), Some(9))).collect();
    assert_eq!(
        settled,
        [Resolution::Question(4), Resolution::Completion(3)]
    );
    let daemon = a.daemon.clone();
    for resolution in settled {
        app.attention.resolve(&daemon, &active, resolution, 9);
    }
    assert_eq!(identities(&app), [format!("a:{active}:session:planner:t")]);
}

#[test]
fn attention_failures_keep_entries_stale_and_overtaken_replies_are_ignored() {
    let Daemons { mut app, a, b } = daemons();
    let entry = [item("c", "approval", "approval:x", 3, 3)];
    let other = [item("c", "approval", "approval:x", 1, 1)];
    poll(&mut app, &a, Ok(snapshot(5, &entry)));
    poll(&mut app, &b, Ok(snapshot(5, &other)));
    let full = identities(&app);
    let partial = json!({"items": [], "watermark": 8, "complete": false});
    for reply in [
        Err("connection refused".to_owned()),
        Ok(json!({"items": [{"conversation": "c"}], "watermark": 8, "complete": true})),
        Ok(json!("nonsense")),
        Ok(partial),
    ] {
        poll(&mut app, &a, reply);
        assert_eq!(identities(&app), full);
        assert!(app.attention_queue().stale(&of(&a, "c")).is_some());
        assert!(app.attention_queue().stale(&of(&b, "c")).is_none());
        let stale: Vec<_> = app
            .attention_queue()
            .records()
            .iter()
            .map(|record| record.stale)
            .collect();
        assert_eq!(stale, [false, true]);
    }

    // Equal watermark: liveness alone may have changed the entries.
    poll(&mut app, &a, Ok(snapshot(5, &[])));
    assert!(app.attention_queue().stale(&of(&a, "c")).is_none());
    assert_eq!(identities(&app), ["b:c:approval:x"]);
    poll(&mut app, &a, Ok(snapshot(6, &entry)));

    poll(&mut app, &a, Ok(snapshot(4, &[])));
    let (generation, serial) = a.poll_turn(Path::new("/project/a")).unwrap();
    deliver(&mut app, &a, generation, serial - 1, Ok(snapshot(9, &[])));
    deliver(&mut app, &a, generation + 1, serial, Ok(snapshot(9, &[])));
    deliver(&mut app, &a, generation - 1, serial, Err("late".into()));
    assert_eq!(identities(&app), full);
    assert!(app.attention_queue().stale(&of(&a, "c")).is_none());
}

#[test]
fn attention_linked_worktrees_share_one_cache_and_replace_a_lost_representative() {
    let state = tempfile::tempdir().unwrap();
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let independent = tempfile::tempdir().unwrap();
    let mut app = App::test_app();
    let scope = app.attention.register(state.path(), first.path());
    // The same daemon reached by another spelling of its state directory.
    let linked = app
        .attention
        .register(&state.path().join("."), second.path());
    assert!(Arc::ptr_eq(&scope, &linked));
    let other = app
        .attention
        .register(independent.path(), independent.path());

    let owner = |conversation: &str, path: &Path, seq| {
        let mut value = item(conversation, "approval", "approval:x", seq, seq as i64);
        value["project"] = json!(path.to_string_lossy());
        value
    };
    let entries = [
        owner("one", first.path(), 1),
        owner("two", second.path(), 2),
        owner("three", Path::new("/never/registered"), 3),
    ];
    assert_eq!(scope.poll_turn(second.path()), None);
    let (generation, serial) = scope.poll_turn(first.path()).unwrap();
    deliver(
        &mut app,
        &scope,
        generation,
        serial,
        Ok(snapshot(3, &entries)),
    );
    poll(&mut app, &other, Ok(snapshot(1, &entries[..1])));
    let records = app.attention_queue().records();
    assert_eq!(records.len(), 4);
    let unregistered = ConversationKey {
        daemon: scope.daemon.clone(),
        conversation: "three".into(),
    };
    assert_eq!(
        app.attention_queue().owner(&unregistered),
        Some(Path::new("/never/registered"))
    );

    let (generation, serial) = scope.poll_turn(first.path()).unwrap();
    drop(first);
    let promoted = scope.poll_turn(second.path()).unwrap();
    assert!(promoted.0 > generation);
    deliver(&mut app, &scope, generation, serial, Ok(snapshot(9, &[])));
    assert_eq!(app.attention_queue().records(), records);

    app.attention
        .resolve(&scope.daemon, "one", Resolution::Approval("x".into()), 4);
    let kept: Vec<_> = app
        .attention_queue()
        .records()
        .into_iter()
        .map(|record| (record.key.conversation.daemon, record.item.conversation))
        .collect();
    assert_eq!(
        kept,
        [
            (other.daemon.clone(), "one".to_owned()),
            (scope.daemon.clone(), "two".to_owned()),
            (scope.daemon.clone(), "three".to_owned()),
        ]
    );
}

#[test]
fn attention_updates_leave_what_the_user_is_doing_alone() {
    let Daemons { mut app, a, .. } = daemons();
    app.projects
        .push(ProjectConn::new("/project/a".into(), app.client.clone()));
    app.input = InputBuffer::with_text("half-written");
    app.picker = Some(Picker::new(Kind::History));
    app.navigation
        .update_presentation(|state| state.native_input = true);
    let before = (
        app.conversation.clone(),
        app.generation,
        app.active_project,
        app.input.clone(),
        app.navigation.clone(),
        app.prompt_focus,
        app.view.after,
        app.notice.clone(),
    );
    poll(
        &mut app,
        &a,
        Ok(snapshot(
            2,
            &[item("other", "approval", "approval:x", 2, 2)],
        )),
    );
    assert_eq!(identities(&app), ["a:other:approval:x"]);
    let after = (
        app.conversation.clone(),
        app.generation,
        app.active_project,
        app.input.clone(),
        app.navigation.clone(),
        app.prompt_focus,
        app.view.after,
        app.notice.clone(),
    );
    assert!(before == after);
    assert_eq!(app.picker.as_ref().unwrap().kind, Kind::History);
    assert_eq!(app.projects.len(), 1);
}

#[test]
fn late_updates_from_inactive_daemon_same_id_never_mutate_active_conversation() {
    use crate::lean::daemon::{Client, SessionActionKind, SessionActionResult};
    use crate::lean::tui::decision_queue::{PromptFocus, QueueId, Submit};
    use crate::lean::tui::{Details, DiffView, Editor, PlanView};

    let state_a = tempfile::tempdir().unwrap();
    let state_b = tempfile::tempdir().unwrap();
    let proj_a = tempfile::tempdir().unwrap();
    let proj_b = tempfile::tempdir().unwrap();

    let client_a = Client::at(state_a.path());
    let client_b = Client::at(state_b.path());
    let (mut app, _updates) = App::test_app_with_client(client_a.clone());
    app.projects = vec![
        ProjectConn::new(proj_a.path().canonicalize().unwrap(), client_a),
        ProjectConn::new(proj_b.path().canonicalize().unwrap(), client_b),
    ];
    app.active_project = 0;
    app.conversation = "shared-conv".into();

    let key_a = ConversationKey::new(state_a.path(), "shared-conv");
    let key_b = ConversationKey::new(state_b.path(), "shared-conv");

    app.sending = true;
    app.send_request_id = 11;
    app.sending_comment = true;
    app.comment_request_id = 12;
    app.open_details("worker:t1".into());
    let task_req_a = {
        let details = app.details.as_mut().unwrap();
        details.fetched_round = Some(1);
        details.fetched_generation = Some(app.generation);
        details.fetched_plan = Some("plan-a".into());
        app.task_request_id = 13;
        13
    };
    app.diff = Some(DiffView::new("t1".into()));
    app.diff_request_id = 14;
    let gen_a = app.generation;
    app.view.interview_question = Some((
        10,
        serde_json::from_value(json!({
            "id": "q1", "context": "A", "question": "A?", "options": [{"label": "A1"}]
        }))
        .unwrap(),
    ));
    app.sync_interview();
    app.interview_forms.get_mut(&key_a).unwrap().sending = true;
    app.decision_submissions.insert(
        (key_a.clone(), QueueId::Approval("req-1".into())),
        Submit::Sending {
            operation_id: "op-a".into(),
            answer: "allow".into(),
        },
    );
    app.agent_drafts.borrow_mut().insert(
        (key_a.clone(), "orchestrator".into()),
        Composer {
            sending: true,
            operation: Some("mail-op-a".into()),
            address: Some("orchestrator".into()),
            ..Default::default()
        },
    );
    app.history_bounds
        .entry(key_a.clone())
        .or_default()
        .store(40, Ordering::SeqCst);

    app.switch_project(1, Some("shared-conv".into()));
    app.input = InputBuffer::with_text("draft B untouched");
    app.plan_view = Some(PlanView::new("plan-b".into()));
    app.prompt_focus = PromptFocus::Focused;
    app.navigation
        .update_presentation(|p| p.native_input = true);
    app.history_bounds
        .entry(key_b.clone())
        .or_default()
        .store(3, Ordering::SeqCst);
    app.view.after = 3;
    app.view.plan = Some("plan-b".into());
    app.view.interview_question = Some((
        10,
        serde_json::from_value(json!({
            "id": "q1", "context": "B", "question": "B?", "options": [{"label": "B1"}]
        }))
        .unwrap(),
    ));
    app.sync_interview();
    app.interview_forms
        .get_mut(&key_b)
        .unwrap()
        .paste("form B draft");
    app.decision_submissions.insert(
        (key_b.clone(), QueueId::Approval("req-1".into())),
        Submit::Sending {
            operation_id: "op-b".into(),
            answer: "deny".into(),
        },
    );
    app.notice = None;
    let gen_b = app.generation;

    app.apply_update(Update::SendResult {
        conversation: key_a.clone(),
        generation: gen_b,
        request_id: 11,
        sent_text: "late failed send A".into(),
        result: Err("socket closed".into()),
    });
    app.apply_update(Update::CommentResult {
        conversation: key_a.clone(),
        plan: Some("plan-a".into()),
        operation_id: "c-op-a".into(),
        generation: gen_b,
        request_id: 12,
        editor: Editor {
            diff_anchor: None,
            target: "worker:t1".into(),
            input: InputBuffer::with_text("late failed comment A"),
        },
        result: Err("comment failed".into()),
    });
    app.apply_update(Update::Task {
        conversation: key_a.clone(),
        plan: Some("plan-a".into()),
        generation: gen_a,
        request_id: task_req_a,
        key: "worker:t1".into(),
        round: 1,
        task: json!({"round": 1, "report": "A report"}),
        documents: Default::default(),
    });
    app.apply_update(Update::Diff {
        conversation: key_a.clone(),
        plan: Some("plan-a".into()),
        generation: gen_a,
        request_id: 14,
        task: "t1".into(),
        reply: Ok(json!({"files": [{"path": "a.rs", "status": "modified", "added": 1, "removed": 0, "binary": false, "lines": []}]})),
    });
    app.apply_update(Update::Events {
        conversation: key_a.clone(),
        generation: gen_b,
        events: vec![
            json!({"seq": 99, "kind": "mail_delivered", "payload": {"recipient": "orchestrator", "ids": [7]}}),
            json!({"seq": 100, "kind": "notice", "payload": {"text": "must not reach B"}}),
        ],
        idle: true,
        observer: true,
    });
    app.apply_update(Update::InterviewResult {
        conversation: key_a.clone(),
        question: 10,
        result: Ok(()),
    });
    app.apply_update(Update::ApprovalResult {
        conversation: key_a.clone(),
        request: "req-1".into(),
        operation_id: "op-a".into(),
        result: Err("A refused".into()),
        delivery_uncertain: false,
    });
    app.apply_update(Update::SessionAction {
        conversation: key_a.clone(),
        completion: 20,
        operation_id: "sa-a".into(),
        action: SessionActionKind::CreatePr,
        result: SessionActionResult::Queued { message: 9 },
        delivery_uncertain: false,
    });
    app.apply_update(Update::NativeInputRejected {
        conversation: key_a.clone(),
        role: "orchestrator".into(),
        input: Input::Paste {
            text: "recovered A".into(),
        },
        error: "pty closed".into(),
    });

    assert_eq!(app.input.text, "draft B untouched");
    assert_eq!(app.view.after, 3);
    assert_eq!(app.view.plan.as_deref(), Some("plan-b"));
    assert!(!app.observer);
    assert_eq!(app.prompt_focus, PromptFocus::Focused);
    assert_eq!(
        app.plan_view.as_ref().map(|p| p.plan_id.as_str()),
        Some("plan-b")
    );
    assert!(app.navigation.presentation().native_input);
    assert_eq!(app.history_bounds[&key_b].load(Ordering::SeqCst), 3);
    assert_eq!(app.interview_forms[&key_b].input.text, "form B draft");
    assert!(!app.interview_forms[&key_b].sent);
    assert!(matches!(
        app.decision_submissions.get(&(key_b.clone(), QueueId::Approval("req-1".into()))),
        Some(Submit::Sending { operation_id, .. }) if operation_id == "op-b"
    ));
    assert!(app.notice.is_none());

    assert_eq!(
        app.conversation_states[&key_a].input.text,
        "late failed send A"
    );
    assert!(!app.conversation_states[&key_a].sending);
    assert_eq!(
        app.conversation_states[&key_a]
            .editor
            .as_ref()
            .map(|e| e.input.text.as_str()),
        Some("late failed comment A")
    );
    assert_eq!(
        app.conversation_states[&key_a]
            .details
            .as_ref()
            .and_then(|d| d.task.as_ref())
            .and_then(|t| t["report"].as_str()),
        Some("A report")
    );
    assert!(app.interview_forms[&key_a].sent);
    assert!(matches!(
        app.decision_submissions.get(&(key_a.clone(), QueueId::Approval("req-1".into()))),
        Some(Submit::Failed { error, .. }) if error == "A refused"
    ));
    assert_eq!(
        app.agent_drafts.borrow()[&(key_a.clone(), "orchestrator".into())]
            .delivery
            .as_deref(),
        Some("delivered")
    );
    assert_eq!(
        app.agent_drafts.borrow()[&(key_a.clone(), "orchestrator".into())]
            .input
            .text,
        "recovered A"
    );

    app.conversation_deletions.insert(key_a.clone());
    assert!(app.refuse_pending_deletion(&key_a));
    app.notice = None;
    assert!(!app.refuse_pending_deletion(&key_b));
    assert!(app.notice.is_none());
    app.apply_update(Update::Events {
        conversation: key_b.clone(),
        generation: gen_b - 1,
        events: vec![json!({"seq": 4, "kind": "notice", "payload": {"text": "stale gen"}})],
        idle: false,
        observer: false,
    });
    assert_eq!(app.view.after, 3);
    app.apply_update(Update::Events {
        conversation: key_b,
        generation: gen_b,
        events: vec![json!({"seq": 4, "kind": "notice", "payload": {"text": "current gen"}})],
        idle: false,
        observer: false,
    });
    assert_eq!(app.view.after, 4);
    let _ = Details::new("unused".into());
}

#[test]
fn linked_worktree_attention_switch_registers_recorded_owner_and_rejects_mismatched_or_missing_owner()
 {
    use crate::lean::daemon::{self, Client};
    use crate::lean::paths::open_project_state;
    use std::fs;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixListener;
    use std::process::Command;
    use std::sync::mpsc;
    use std::thread;

    let temp = tempfile::tempdir().unwrap();
    let repo_a = temp.path().join("repo-a");
    let wt2 = temp.path().join("repo-a-wt2");
    let repo_b = temp.path().join("repo-b");
    fs::create_dir_all(&repo_a).unwrap();
    fs::create_dir_all(&repo_b).unwrap();

    for repo in [&repo_a, &repo_b] {
        assert!(
            Command::new("git")
                .args(["init", "-q"])
                .current_dir(repo)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("git")
                .args([
                    "-c",
                    "user.name=Test",
                    "-c",
                    "user.email=test@example.com",
                    "commit",
                    "--allow-empty",
                    "-q",
                    "-m",
                    "init",
                ])
                .current_dir(repo)
                .status()
                .unwrap()
                .success()
        );
    }
    assert!(
        Command::new("git")
            .args(["worktree", "add", "-q", "-b", "wt2", wt2.to_str().unwrap(),])
            .current_dir(&repo_a)
            .status()
            .unwrap()
            .success()
    );

    let wt1_canon = repo_a.canonicalize().unwrap();
    let wt2_canon = wt2.canonicalize().unwrap();
    let repo_b_canon = repo_b.canonicalize().unwrap();

    let state_shared = open_project_state(&wt1_canon).unwrap().path;
    let state_wt2 = open_project_state(&wt2_canon).unwrap().path;
    let state_other = open_project_state(&repo_b_canon).unwrap().path;
    fs::create_dir_all(&state_shared).unwrap();
    fs::create_dir_all(&state_other).unwrap();
    let daemon_shared = daemon_key(&state_shared);
    let daemon_other = daemon_key(&state_other);
    assert_eq!(daemon_key(&state_wt2), daemon_shared);
    assert_ne!(daemon_shared, daemon_other);

    let _ = fs::remove_file(daemon::socket(&daemon_shared));
    let listener = UnixListener::bind(daemon::socket(&daemon_shared)).unwrap();
    let (created_tx, created_rx) = mpsc::channel::<String>();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) > 0 {
                if line.contains("\"start\"") || line.contains("\"start_in\"") {
                    let _ = created_tx.send(line.clone());
                }
                let data = if line.contains("\"events\"") {
                    json!({"events": [], "idle": true})
                } else {
                    json!([])
                };
                let _ = writeln!(reader.get_mut(), "{}", json!({"data": data, "error": null}));
            }
        }
    });

    let client_shared = Client::at(&daemon_shared);
    let client_other = Client::at(&daemon_other);
    let (mut app, _updates) = App::test_app_with_client(client_shared.clone());
    let scope_shared = app.attention.register(&daemon_shared, &wt1_canon);
    let scope_other = app.attention.register(&daemon_other, &repo_b_canon);
    app.projects = vec![
        ProjectConn::new(wt1_canon.clone(), client_shared.clone()),
        ProjectConn::new(repo_b_canon.clone(), client_other.clone()),
    ];
    app.active_project = 0;
    app.project = app.projects[0].name.clone();
    app.conversation = "wt1-conv".into();
    app.input = InputBuffer::with_text("wt1 draft");

    let mut wt2_item = item("shared-id", "approval", "approval:1", 2, 2);
    wt2_item["project"] = json!(wt2_canon.to_string_lossy());
    let mut other_item = item("shared-id", "approval", "approval:1", 2, 2);
    other_item["project"] = json!(repo_b_canon.to_string_lossy());
    poll(&mut app, &scope_shared, Ok(snapshot(2, &[wt2_item])));
    poll(&mut app, &scope_other, Ok(snapshot(2, &[other_item])));
    assert_eq!(app.attention_queue().records().len(), 2);

    let missing_record = AttentionRecord {
        key: AttentionKey {
            conversation: ConversationKey {
                daemon: daemon_shared.clone(),
                conversation: "missing-conv".into(),
            },
            occurrence: Occurrence::Approval("approval:missing".into()),
        },
        owner: temp.path().join("does-not-exist"),
        item: serde_json::from_value(item("missing-conv", "approval", "approval:missing", 3, 3))
            .unwrap(),
        stale: false,
    };
    assert!(app.switch_to_attention(&missing_record).is_err());
    assert!(app.notice.as_deref().unwrap().contains("unavailable"));
    assert_eq!(app.conversation, "wt1-conv");
    assert_eq!(app.input.text, "wt1 draft");
    assert_eq!(app.projects.len(), 2);
    assert_eq!(app.attention_queue().records().len(), 2);

    let mismatched_record = AttentionRecord {
        key: AttentionKey {
            conversation: ConversationKey {
                daemon: daemon_shared.clone(),
                conversation: "shared-id".into(),
            },
            occurrence: Occurrence::Approval("approval:1".into()),
        },
        owner: repo_b_canon.clone(),
        item: serde_json::from_value(item("shared-id", "approval", "approval:1", 2, 2)).unwrap(),
        stale: false,
    };
    assert!(app.switch_to_attention(&mismatched_record).is_err());
    assert!(app.notice.as_deref().unwrap().contains("belongs to daemon"));
    assert_eq!(app.conversation, "wt1-conv");
    assert_eq!(app.input.text, "wt1 draft");
    assert_eq!(app.projects.len(), 2);
    assert_eq!(app.attention_queue().records().len(), 2);

    let wt2_key = AttentionKey {
        conversation: ConversationKey {
            daemon: daemon_shared.clone(),
            conversation: "shared-id".into(),
        },
        occurrence: Occurrence::Approval("approval:1".into()),
    };
    let record = app.attention_queue().get(&wt2_key).unwrap();
    assert!(app.switch_to_attention(&record).is_ok());
    assert_eq!(app.projects.len(), 3);
    assert_eq!(app.projects[app.active_project].path, wt2_canon);
    assert_eq!(app.conversation, "shared-id");
    assert_eq!(app.active_conversation_key(), wt2_key.conversation);
    assert_eq!(
        app.conversation_owner(&wt2_key.conversation),
        Some(wt2_canon.clone())
    );
    assert!(
        created_rx.try_recv().is_err(),
        "attention switch must never create a new conversation"
    );
    app.input = InputBuffer::with_text("wt2 draft");

    let other_key = ConversationKey {
        daemon: daemon_other.clone(),
        conversation: "shared-id".into(),
    };
    assert!(app.switch_to_conversation(&other_key, None).is_ok());
    assert_eq!(app.projects[app.active_project].path, repo_b_canon);
    assert_eq!(app.active_conversation_key(), other_key);
    assert!(app.input.is_empty());
    app.input = InputBuffer::with_text("repo-b draft");

    assert!(
        app.switch_to_conversation(&wt2_key.conversation, None)
            .is_ok()
    );
    assert_eq!(app.projects[app.active_project].path, wt2_canon);
    assert_eq!(app.input.text, "wt2 draft");
    let wt1_conv = ConversationKey {
        daemon: daemon_shared,
        conversation: "wt1-conv".into(),
    };
    assert!(app.switch_to_conversation(&wt1_conv, None).is_ok());
    assert_eq!(app.projects[app.active_project].path, wt1_canon);
    assert_eq!(app.input.text, "wt1 draft");
}

#[test]
fn sent_clipboard_images_are_removed_through_a_symlinked_state_root() {
    use std::fs;
    use std::os::unix::fs::symlink;

    let state = tempfile::tempdir().unwrap();
    let links = tempfile::tempdir().unwrap();
    let link = links.path().join("state");
    symlink(state.path(), &link).unwrap();
    let (mut app, _updates) = App::test_app_with_client(Client::at(&link));
    let key = app.active_conversation_key();
    fs::create_dir(link.join("clipboard-images")).unwrap();
    let path = link.join("clipboard-images/x.png");
    fs::write(&path, b"png").unwrap();
    app.send_images.insert((key.clone(), 1), vec![path.clone()]);
    app.apply_update(Update::SendResult {
        conversation: key,
        generation: app.generation,
        request_id: 1,
        sent_text: "image".into(),
        result: Ok(()),
    });
    assert!(!path.exists());
}

#[test]
fn composer_capture_fixtures_render_their_draft() {
    use crate::lean::tui::capture::apply_fixture;

    for fixture in ["composer-broadcast", "composer-steer", "composer-interrupt"] {
        let mut app = App::test_app();
        apply_fixture(&mut app, fixture);
        let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let text: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(text.contains("Please coordinate"), "{fixture}");
    }
}

/// A snapshot that could not read each of `unread`, as (conversation, error).
fn partial(watermark: u64, items: &[Value], unread: &[(&str, &str)]) -> Value {
    let failures: Vec<_> = unread
        .iter()
        .map(|(conversation, error)| {
            json!({"conversation": conversation, "project": format!("/owner/{conversation}"),
                "label": null, "error": error})
        })
        .collect();
    json!({"items": items, "watermark": watermark, "complete": false, "failures": failures})
}

#[test]
fn attention_partial_snapshot_keeps_only_what_it_could_not_read() {
    let Daemons { mut app, a, b } = daemons();
    let bad = app.conversation.clone();
    let open = [
        item(&bad, "approval", "approval:x", 3, 3),
        item(&bad, "approval", "approval:y", 4, 4),
        task_stop(&bad, "t1", 5),
        item("good", "approval", "approval:old", 6, 6),
        item("gone", "approval", "approval:gone", 7, 7),
    ];
    poll(&mut app, &a, Ok(snapshot(7, &open)));
    poll(&mut app, &b, Err("connection refused".into()));

    let new = [item("good", "approval", "approval:new", 8, 8)];
    let unreadable: &[_] = &[(bad.as_str(), "bad record")];
    poll(&mut app, &a, Ok(partial(20, &new, unreadable)));
    let kept = [
        format!("a:{bad}:approval:x"),
        format!("a:{bad}:approval:y"),
        format!("a:{bad}:task:p:t1:0:0:5"),
        "a:good:approval:new".into(),
    ];
    assert_eq!(identities(&app), kept);
    let queue = app.attention_queue();
    let stale: Vec<_> = queue.records().iter().map(|record| record.stale).collect();
    assert_eq!(stale, [true, true, true, false]);
    assert_eq!(queue.stale(&of(&a, &bad)), Some("bad record"));
    assert_eq!(queue.stale(&of(&a, "good")), None);
    assert_eq!(
        queue.problems()[0],
        AttentionProblem {
            key: ProblemKey {
                daemon: a.daemon.clone(),
                conversation: Some(bad.clone()),
            },
            project: format!("/owner/{bad}").into(),
            session: Some(bad.clone()),
            error: Some("bad record".into()),
        }
    );
    assert_eq!(queue.problems().len(), 2);

    // Both are at or below the watermark of 20; only the second is later than
    // the snapshot at 7 that last read the conversation.
    let resolved = |seq, request| event(seq, "approval_resolved", json!({"request": request}));
    events(&mut app, vec![resolved(6, "x")]);
    assert_eq!(identities(&app), kept);
    events(&mut app, vec![resolved(9, "y")]);
    assert_eq!(identities(&app).len(), 3);
    assert!(!identities(&app).contains(&kept[1]));

    // Still unreadable: the last snapshot to read it stays the one at 7.
    poll(&mut app, &a, Ok(partial(21, &new, unreadable)));
    events(
        &mut app,
        vec![event(10, "task", json!({"task":"t1", "status":"working"}))],
    );
    assert_eq!(identities(&app), [kept[0].clone(), kept[3].clone()]);

    poll(&mut app, &a, Ok(snapshot(22, &open[..1])));
    let queue = app.attention_queue();
    assert_eq!(queue.stale(&of(&a, &bad)), None);
    assert!(queue.records().iter().all(|record| !record.stale));
    let remaining: Vec<_> = queue.problems().into_iter().map(|p| p.key).collect();
    assert_eq!(
        remaining,
        [ProblemKey {
            daemon: b.daemon.clone(),
            conversation: None,
        }],
        "the other daemon keeps its own"
    );
}

#[test]
fn attention_deleted_conversation_takes_its_failure_along() {
    let Daemons { mut app, a, .. } = daemons();
    let entry = [item("c", "approval", "approval:x", 3, 3)];
    poll(&mut app, &a, Ok(snapshot(3, &entry)));
    let unreadable = [("c", "bad record"), ("d", "another")];
    poll(&mut app, &a, Ok(partial(4, &[], &unreadable)));
    app.attention.forget(&of(&a, "c"));
    let sessions = |app: &App| -> Vec<_> {
        let problems = app.attention_queue().problems();
        problems
            .into_iter()
            .filter(|problem| problem.key.daemon == a.daemon)
            .map(|problem| problem.session.unwrap())
            .collect()
    };
    assert_eq!(sessions(&app), ["d"]);
    assert!(identities(&app).is_empty());
    assert_eq!(app.attention_queue().stale(&of(&a, "c")), None);
    poll(&mut app, &a, Ok(partial(5, &[], &unreadable)));
    assert_eq!(sessions(&app), ["d"], "a late listing does not restore it");

    // Without failures there is nothing to say what is missing.
    let unexplained = json!({"items": [], "watermark": 6, "complete": false});
    poll(&mut app, &a, Ok(unexplained));
    assert_eq!(
        app.attention_queue().stale(&of(&a, "c")),
        Some("incomplete attention snapshot")
    );
}
