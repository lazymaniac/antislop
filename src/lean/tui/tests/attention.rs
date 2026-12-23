use super::*;
use crate::lean::tui::{App, InputBuffer, Kind, Picker, Update, workspace::ProjectConn};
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
        conversation: app.conversation.clone(),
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
        assert!(app.attention_queue().stale(&a.daemon).is_some());
        assert!(app.attention_queue().stale(&b.daemon).is_none());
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
    assert!(app.attention_queue().stale(&a.daemon).is_none());
    assert_eq!(identities(&app), ["b:c:approval:x"]);
    poll(&mut app, &a, Ok(snapshot(6, &entry)));

    poll(&mut app, &a, Ok(snapshot(4, &[])));
    let (generation, serial) = a.poll_turn(Path::new("/project/a")).unwrap();
    deliver(&mut app, &a, generation, serial - 1, Ok(snapshot(9, &[])));
    deliver(&mut app, &a, generation + 1, serial, Ok(snapshot(9, &[])));
    deliver(&mut app, &a, generation - 1, serial, Err("late".into()));
    assert_eq!(identities(&app), full);
    assert!(app.attention_queue().stale(&a.daemon).is_none());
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
