use super::*;
use crate::lean::daemon::{self, Client};
use crate::lean::store::Task;
use crate::lean::tui::UpdateReceiver;
use crate::lean::tui::attention::{AttentionKey, ConversationKey, Occurrence, daemon_key};
use crate::lean::tui::decision_queue::tests::{assert_no_dispatch, dispatched};
use crate::lean::tui::decision_queue::{PromptFocus, QueueId};
use crate::lean::tui::planview::BottomButton;
use crate::lean::tui::tests::terminal_text;
use crate::lean::tui::workspace::ProjectConn;
use crate::lean::{COMMENT_ORCHESTRATOR, Config, Core, PLANNER};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Terminal, backend::TestBackend};
use serde_json::{Value, json};
use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process;
use std::slice;
use std::sync::{Arc, atomic::Ordering, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn press(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn control(app: &mut App, key: char) {
    app.key(KeyEvent::new(KeyCode::Char(key), KeyModifiers::CONTROL));
}

fn frame_text(app: &mut App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    terminal_text(&terminal)
}

fn attention_snapshot(watermark: u64, items: &[Value]) -> Value {
    json!({"items": items, "watermark": watermark, "complete": true})
}

fn approval_item(conv: &str, project: &Path, request: &str, seq: u64) -> Value {
    json!({
        "conversation": conv,
        "project": project.to_string_lossy(),
        "label": conv,
        "kind": "approval",
        "identity": format!("approval:{request}"),
        "arrival_seq": seq,
        "created_ms": seq as i64,
        "title": format!("Approve {request}"),
        "status": "open",
        "role": "worker:t1",
    })
}

fn task_stop_item(
    conv: &str,
    project: &Path,
    plan: &str,
    task: &str,
    seq: u64,
    status: &str,
    reason: &str,
) -> Value {
    // As the daemon does: the task goes by its database id, not its plan id.
    let task = format!("uuid-{task}");
    let identity = if seq == 0 {
        format!("legacy-task:{plan}:{task}:1:0")
    } else {
        format!("task:{plan}:{task}:1:0:{seq}")
    };
    json!({
        "conversation": conv,
        "project": project.to_string_lossy(),
        "label": conv,
        "plan": plan,
        "task": task,
        "kind": "task_stop",
        "subtype": status,
        "identity": identity,
        "arrival_seq": seq,
        "created_ms": seq as i64,
        "title": format!("Task {task}"),
        "status": status,
        "reason": reason,
    })
}

fn session_stop_item(
    conv: &str,
    project: &Path,
    role: &str,
    plan: Option<&str>,
    seq: u64,
    status: &str,
    reason: &str,
) -> Value {
    json!({
        "conversation": conv,
        "project": project.to_string_lossy(),
        "label": conv,
        "plan": plan,
        "role": role,
        "kind": "session_stop",
        "subtype": status,
        "identity": format!("session:{role}:turn-{seq}"),
        "arrival_seq": seq,
        "created_ms": seq as i64,
        "title": format!("{role} {status}"),
        "status": status,
        "reason": reason,
    })
}

fn approval_event(seq: u64, request: &str, summary: &str) -> Value {
    json!({
        "seq": seq,
        "kind": "approval_requested",
        "payload": {
            "request": request,
            "role": "worker:t1",
            "provider": "codex",
            "summary": summary,
            "decider": "user",
            "options": [
                {"id": "allow", "label": "Allow", "decision": "allow_once"},
                {"id": "deny", "label": "Deny", "decision": "deny"}
            ]
        }
    })
}

fn plan_and_stopped_task_events(plan: &str, task: &str, status: &str, reason: &str) -> Vec<Value> {
    vec![
        json!({
            "seq": 1,
            "kind": "plan_proposed",
            "plan_id": plan,
            "payload": {
                "plan": plan,
                "document": "# Plan",
                "tasks": [
                    {"id": "t1", "title": "First task", "status": "working", "change_kind": "code"},
                    {"id": task, "title": "Target stopped task", "status": "queued", "change_kind": "code"}
                ]
            }
        }),
        json!({
            "seq": 2,
            "kind": "task",
            "plan_id": plan,
            "payload": {
                "id": task,
                "task": format!("uuid-{task}"),
                "status": status,
                "round": 1,
                "reason": reason,
                "stop_entry": true
            }
        }),
    ]
}

fn poll_attention(app: &mut App, scope: &attention::DaemonScope, items: &[Value], watermark: u64) {
    let project = app
        .projects
        .iter()
        .find(|p| daemon_key(p.client.state_dir()) == scope.daemon)
        .map(|p| p.path.clone())
        .unwrap_or_else(|| PathBuf::from("/project/a"));
    let (generation, serial) = scope.poll_turn(&project).unwrap();
    app.apply_update(Update::Attention {
        daemon: scope.daemon.clone(),
        generation,
        serial,
        reply: Ok(attention_snapshot(watermark, items)),
    });
}

fn deliver_events(app: &mut App, events: Vec<Value>, bound: Option<u64>) {
    let active = app.active_conversation_key();
    if let Some(bound) = bound {
        app.history_bounds
            .entry(active.clone())
            .or_default()
            .store(bound, Ordering::SeqCst);
    }
    app.apply_update(Update::Events {
        conversation: active,
        generation: app.generation,
        events,
        idle: false,
        observer: false,
    });
}

#[test]
fn attention_jump_same_conversation_lands_on_decision_task_stop_and_session_stop() {
    let dir = tempfile::tempdir().unwrap();
    let proj = dir.path().canonicalize().unwrap();
    let mut app = App::test_app();
    let scope = app.attention.register(app.client.state_dir(), &proj);
    app.projects = vec![ProjectConn::new(proj.clone(), app.client.clone())];
    app.active_project = 0;
    app.conversation = "conv-1".into();

    // Seed events: two approvals (seq 3, seq 4), a stopped task (t2, seq 2), and no recovery invoked.
    let mut evs = plan_and_stopped_task_events("p1", "t2", "failed", "raw task crash E_BOOM");
    evs.push(approval_event(3, "req-old", "Older approval"));
    evs.push(approval_event(4, "req-new", "Later approval"));
    evs.push(json!({
        "seq": 5,
        "kind": "turn_finished",
        "turn_id": "turn-5",
        "payload": {"role": "orchestrator", "status": "failed", "error": "raw orchestrator failure 503"}
    }));
    deliver_events(&mut app, evs, Some(5));

    let items = [
        task_stop_item(
            "conv-1",
            &proj,
            "p1",
            "t2",
            2,
            "failed",
            "raw task crash E_BOOM",
        ),
        approval_item("conv-1", &proj, "req-old", 3),
        approval_item("conv-1", &proj, "req-new", 4),
        session_stop_item(
            "conv-1",
            &proj,
            "orchestrator",
            Some("p1"),
            5,
            "failed",
            "raw orchestrator failure 503",
        ),
    ];
    poll_attention(&mut app, &scope, &items, 5);

    // 1. Same-conversation jump to later approval selects exact non-head decision.
    let later_key = AttentionKey {
        conversation: app.active_conversation_key(),
        occurrence: Occurrence::Approval("approval:req-new".into()),
    };
    app.jump_to_attention(&later_key).unwrap();
    assert!(!app.has_pending_attention_landing());
    assert_eq!(
        app.selected_decision().map(|d| d.id),
        Some(QueueId::Approval("req-new".into()))
    );
    assert_eq!(app.prompt_focus, PromptFocus::Focused);
    assert!(frame_text(&mut app).contains("Later approval"));

    // 2. Same-conversation jump to stopped task opens exact task workbench summary with raw reason.
    let task_key = AttentionKey {
        conversation: app.active_conversation_key(),
        occurrence: Occurrence::Task("task:p1:uuid-t2:1:0:2".into()),
    };
    app.jump_to_attention(&task_key).unwrap();
    assert_eq!(app.navigation.screen, Screen::Workbench);
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
    assert_eq!(
        app.details.as_ref().map(|d| d.key.as_str()),
        Some("worker:t2")
    );
    assert!(
        app.unblock.is_none(),
        "task stop must not open recovery modal or invoke action"
    );
    let text = frame_text(&mut app);
    assert!(
        text.contains("raw task crash E_BOOM"),
        "raw task stop reason must be visible:\n{text}"
    );

    // 3. Same-conversation jump to session stop opens named recovery surface with raw reason.
    let session_key = AttentionKey {
        conversation: app.active_conversation_key(),
        occurrence: Occurrence::Session("session:orchestrator:turn-5".into()),
    };
    app.jump_to_attention(&session_key).unwrap();
    let unblock = app.unblock.as_ref().expect("named session stop surface");
    assert_eq!(unblock.task, "orchestrator");
    assert_eq!(unblock.reason, "raw orchestrator failure 503");
    assert!(frame_text(&mut app).contains("raw orchestrator failure 503"));
}

#[test]
fn attention_jump_session_stop_presents_raw_reason_even_when_no_tasks_exist() {
    let dir = tempfile::tempdir().unwrap();
    let proj = dir.path().canonicalize().unwrap();
    let mut app = App::test_app();
    let scope = app.attention.register(app.client.state_dir(), &proj);
    app.projects = vec![ProjectConn::new(proj.clone(), app.client.clone())];
    app.active_project = 0;
    app.conversation = "conv-empty".into();

    // No plan, no tasks at all — only a session stop turn_finished.
    deliver_events(
        &mut app,
        vec![json!({
            "seq": 3,
            "kind": "turn_finished",
            "turn_id": "turn-3",
            "payload": {"role": "planner", "status": "failed", "error": "planner raw timeout 42s"}
        })],
        Some(3),
    );
    let items = [session_stop_item(
        "conv-empty",
        &proj,
        "planner",
        None,
        3,
        "failed",
        "planner raw timeout 42s",
    )];
    poll_attention(&mut app, &scope, &items, 3);

    let key = AttentionKey {
        conversation: app.active_conversation_key(),
        occurrence: Occurrence::Session("session:planner:turn-3".into()),
    };
    app.jump_to_attention(&key).unwrap();
    assert!(app.view.tasks.is_empty());
    let unblock = app.unblock.as_ref().expect("named session stop surface");
    assert_eq!(unblock.title, "Planner");
    assert_eq!(unblock.reason, "planner raw timeout 42s");
    assert!(frame_text(&mut app).contains("planner raw timeout 42s"));
}

#[test]
fn attention_jump_delayed_paged_replay_waits_and_stale_or_resolved_cancels_with_notice() {
    let dir = tempfile::tempdir().unwrap();
    let proj = dir.path().canonicalize().unwrap();
    let mut app = App::test_app();
    let scope = app.attention.register(app.client.state_dir(), &proj);
    app.projects = vec![ProjectConn::new(proj.clone(), app.client.clone())];
    app.active_project = 0;
    app.conversation = "conv-a".into();

    // Destination conv-b has target approval at seq 8 (after first replay page!).
    let items = [
        approval_item("conv-b", &proj, "req-early", 2),
        approval_item("conv-b", &proj, "req-target", 8),
    ];
    poll_attention(&mut app, &scope, &items, 10);

    let target_key = AttentionKey {
        conversation: ConversationKey::new(app.client.state_dir(), "conv-b"),
        occurrence: Occurrence::Approval("approval:req-target".into()),
    };
    app.jump_to_attention(&target_key).unwrap();
    assert_eq!(app.conversation, "conv-b");
    assert!(app.has_pending_attention_landing());

    // First replay page arrives (seq 1..=5, bound=10): must NOT land yet.
    deliver_events(
        &mut app,
        vec![approval_event(2, "req-early", "Early approval")],
        Some(10),
    );
    assert!(app.has_pending_attention_landing());
    assert_eq!(
        app.selected_decision().map(|d| d.id),
        Some(QueueId::Approval("req-early".into()))
    );

    // Second replay page reaches seq 8, but history_replay_pending is still true (bound=10).
    deliver_events(
        &mut app,
        vec![approval_event(8, "req-target", "Target approval")],
        Some(10),
    );
    assert!(
        app.has_pending_attention_landing(),
        "must wait for history_replay_pending to clear"
    );

    // Final replay page reaches bound 10: now lands on exact target!
    deliver_events(
        &mut app,
        vec![json!({"seq": 10, "kind": "notice", "payload": {"text": "caught up"}})],
        Some(10),
    );
    assert!(!app.has_pending_attention_landing());
    assert_eq!(
        app.selected_decision().map(|d| d.id),
        Some(QueueId::Approval("req-target".into()))
    );

    // Now test a jump whose target is resolved before replay finishes -> cancels with notice!
    app.open("conv-a".into());
    let items_c = [approval_item("conv-c", &proj, "req-gone", 4)];
    poll_attention(&mut app, &scope, &items_c, 10);
    let gone_key = AttentionKey {
        conversation: ConversationKey::new(app.client.state_dir(), "conv-c"),
        occurrence: Occurrence::Approval("approval:req-gone".into()),
    };
    app.jump_to_attention(&gone_key).unwrap();
    assert!(app.has_pending_attention_landing());
    deliver_events(
        &mut app,
        vec![
            approval_event(4, "req-gone", "Will resolve"),
            json!({"seq": 11, "kind": "approval_resolved", "payload": {"request": "req-gone"}}),
        ],
        Some(11),
    );
    assert!(!app.has_pending_attention_landing());
    assert!(
        app.notice
            .as_deref()
            .is_some_and(|n| n.contains("resolved") || n.contains("no longer present")),
        "expected stale/resolved notice, got: {:?}",
        app.notice
    );
}

#[test]
fn attention_jump_legacy_eventless_record_waits_for_replay_completion_without_synthetic_event() {
    let dir = tempfile::tempdir().unwrap();
    let proj = dir.path().canonicalize().unwrap();
    let mut app = App::test_app();
    let scope = app.attention.register(app.client.state_dir(), &proj);
    app.projects = vec![ProjectConn::new(proj.clone(), app.client.clone())];
    app.active_project = 0;
    app.conversation = "conv-a".into();

    let items = [task_stop_item(
        "conv-legacy",
        &proj,
        "p-legacy",
        "t-legacy",
        0,
        "needs_user",
        "legacy stop reason",
    )];
    poll_attention(&mut app, &scope, &items, 2);
    let key = AttentionKey {
        conversation: ConversationKey::new(app.client.state_dir(), "conv-legacy"),
        occurrence: Occurrence::Task("legacy-task:p-legacy:uuid-t-legacy:1:0".into()),
    };
    app.jump_to_attention(&key).unwrap();
    assert!(
        app.has_pending_attention_landing(),
        "legacy eventless record must wait for replay observation"
    );

    // Replay completes with the plan/task state (no synthetic event required).
    deliver_events(
        &mut app,
        plan_and_stopped_task_events("p-legacy", "t-legacy", "needs_user", "legacy stop reason"),
        Some(2),
    );
    assert!(!app.has_pending_attention_landing());
    assert_eq!(app.navigation.screen, Screen::Workbench);
    assert_eq!(
        app.details.as_ref().map(|d| d.key.as_str()),
        Some("worker:t-legacy")
    );
    assert!(frame_text(&mut app).contains("legacy stop reason"));
}

#[test]
fn attention_jump_preserves_draft_search_overlays_native_input_and_cancels_on_manual_switch() {
    let dir = tempfile::tempdir().unwrap();
    let proj = dir.path().canonicalize().unwrap();
    let mut app = App::test_app();
    let scope = app.attention.register(app.client.state_dir(), &proj);
    app.projects = vec![ProjectConn::new(proj.clone(), app.client.clone())];
    app.active_project = 0;
    app.conversation = "conv-origin".into();

    // Set up origin draft, details with search query and graph filter overlay.
    app.input = InputBuffer::with_text("origin draft 👩‍💻");
    app.open_details("worker:t1".into());
    app.details.as_mut().unwrap().query = "origin search".into();
    app.details.as_mut().unwrap().scroll = 9;
    app.graph_filters = Some(Default::default());

    let items = [
        approval_item("conv-origin", &proj, "req-same", 3),
        approval_item("conv-other", &proj, "req-other", 6),
    ];
    poll_attention(&mut app, &scope, &items, 6);
    deliver_events(
        &mut app,
        vec![approval_event(3, "req-same", "Same conv approval")],
        Some(3),
    );

    // Same-conversation jump suspends overlays, preserves draft, and finishing
    // the landing restores them.
    let same_key = AttentionKey {
        conversation: app.active_conversation_key(),
        occurrence: Occurrence::Approval("approval:req-same".into()),
    };
    app.jump_to_attention(&same_key).unwrap();
    assert!(app.graph_filters.is_none());
    assert_eq!(app.input.text, "origin draft 👩‍💻");

    press(&mut app, KeyCode::Esc);
    assert_eq!(app.input.text, "origin draft 👩‍💻");
    assert!(app.graph_filters.is_some());
    assert_eq!(
        app.details.as_ref().map(|d| (d.query.as_str(), d.scroll)),
        Some(("origin search", 9))
    );

    // Native terminal input blocks jump initiation and is untouched by background arrivals.
    app.graph_filters = None;
    app.navigation.screen = Screen::Workbench;
    app.prompt_focus = PromptFocus::Dismissed;
    app.navigation.target = WorkbenchTarget::Agent("worker:t1".into());
    app.navigation.update_presentation(|p| {
        p.tab = WorkbenchTab::Pty;
        p.native_input = true;
    });
    assert!(app.native_focused());
    let other_key = AttentionKey {
        conversation: ConversationKey::new(app.client.state_dir(), "conv-other"),
        occurrence: Occurrence::Approval("approval:req-other".into()),
    };
    assert!(
        app.jump_to_attention(&other_key).is_err(),
        "must never initiate jump from native input"
    );
    assert_eq!(app.conversation, "conv-origin");
    assert!(app.native_focused());

    // Leave native input, start a cross-conversation jump, then supersede it with a manual switch.
    app.navigation
        .update_presentation(|p| p.native_input = false);
    assert!(!app.native_focused());
    app.jump_to_attention(&other_key).unwrap();
    assert_eq!(app.conversation, "conv-other");
    assert!(app.has_pending_attention_landing());

    // Newer manual switch cancels the pending landing so late events cannot land.
    app.open("conv-manual".into());
    assert!(!app.has_pending_attention_landing());
    assert!(
        app.notice
            .as_deref()
            .is_some_and(|n| n.contains("cancelled"))
    );
    deliver_events(
        &mut app,
        vec![approval_event(6, "req-other", "Other approval")],
        Some(6),
    );
    assert_eq!(app.conversation, "conv-manual");
    assert!(!app.has_pending_attention_landing());
}

#[test]
fn attention_jump_same_id_cross_daemon_and_unregistered_linked_worktree() {
    let temp = tempfile::tempdir().unwrap();
    let state_a = tempfile::tempdir().unwrap();
    let state_b = tempfile::tempdir().unwrap();
    let proj_a = temp.path().join("proj-a");
    let proj_b = temp.path().join("proj-b");
    fs::create_dir_all(&proj_a).unwrap();
    fs::create_dir_all(&proj_b).unwrap();
    let path_a = proj_a.canonicalize().unwrap();
    let path_b = proj_b.canonicalize().unwrap();

    let (seen_a_tx, seen_a_rx) = mpsc::channel::<Value>();
    let listener_a = UnixListener::bind(daemon::socket(state_a.path())).unwrap();
    thread::spawn(move || {
        for stream in listener_a.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) > 0 {
                let parsed: Value = serde_json::from_str(&line).unwrap_or_default();
                let op = parsed["request"]["op"].as_str().unwrap_or_default();
                let data = if op == "events" {
                    json!({"events": [], "idle": true})
                } else {
                    let _ = seen_a_tx.send(parsed);
                    json!({"ok": true})
                };
                let _ = writeln!(reader.get_mut(), "{}", json!({"data": data, "error": null}));
            }
        }
    });

    let (seen_b_tx, seen_b_rx) = mpsc::channel::<Value>();
    let listener_b = UnixListener::bind(daemon::socket(state_b.path())).unwrap();
    thread::spawn(move || {
        for stream in listener_b.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) > 0 {
                let parsed: Value = serde_json::from_str(&line).unwrap_or_default();
                let op = parsed["request"]["op"].as_str().unwrap_or_default();
                let data = if op == "events" {
                    json!({"events": [], "idle": true})
                } else {
                    let _ = seen_b_tx.send(parsed);
                    json!({"ok": true})
                };
                let _ = writeln!(reader.get_mut(), "{}", json!({"data": data, "error": null}));
            }
        }
    });

    let client_a = Client::at(state_a.path());
    let client_b = Client::at(state_b.path());
    let (mut app, updates) = App::test_app_with_client(client_a.clone());
    let scope_a = app.attention.register(state_a.path(), &path_a);
    let scope_b = app.attention.register(state_b.path(), &path_b);
    app.projects = vec![
        ProjectConn::new(path_a.clone(), client_a.clone()),
        ProjectConn::new(path_b.clone(), client_b.clone()),
    ];
    app.active_project = 0;
    app.project = app.projects[0].name.clone();
    app.conversation = "shared-id".into();

    let key_a = ConversationKey::new(state_a.path(), "shared-id");
    let key_b = ConversationKey::new(state_b.path(), "shared-id");

    // Set disjoint state on A: draft, search query, overlay, and decision.
    app.input = InputBuffer::with_text("draft A 👩‍💻");
    app.open_details("worker:t1".into());
    app.details.as_mut().unwrap().query = "query A".into();
    app.graph_filters = Some(Default::default());
    deliver_events(
        &mut app,
        vec![approval_event(3, "req-a", "Approval on daemon A")],
        Some(3),
    );
    poll_attention(
        &mut app,
        &scope_a,
        &[approval_item("shared-id", &path_a, "req-a", 3)],
        3,
    );
    poll_attention(
        &mut app,
        &scope_b,
        &[
            approval_item("shared-id", &path_b, "req-b1", 2),
            approval_item("shared-id", &path_b, "req-b2", 9),
        ],
        9,
    );

    // Jump from A to B's later decision (req-b2 at seq 9).
    let target_b = AttentionKey {
        conversation: key_b.clone(),
        occurrence: Occurrence::Approval("approval:req-b2".into()),
    };
    app.jump_to_attention(&target_b).unwrap();
    assert_eq!(app.active_project, 1);
    assert_eq!(app.active_conversation_key(), key_b);
    assert!(app.has_pending_attention_landing());

    // First page on B (seq 2, bound 9): still waiting for B's own replay bound.
    deliver_events(
        &mut app,
        vec![approval_event(2, "req-b1", "First B approval")],
        Some(9),
    );
    assert!(app.has_pending_attention_landing());

    // Second page on B reaches seq 9: lands on req-b2 (2 of 2).
    deliver_events(
        &mut app,
        vec![approval_event(9, "req-b2", "Later B approval")],
        Some(9),
    );
    assert!(!app.has_pending_attention_landing());
    assert_eq!(
        app.selected_decision().map(|d| d.id),
        Some(QueueId::Approval("req-b2".into()))
    );
    let rendered = frame_text(&mut app);
    assert!(rendered.contains("Later B approval"));
    assert!(rendered.contains("2 of 2"));

    // Submit B's selected item via keyboard -> must go ONLY to B's client for req-b2.
    assert!(app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
    let rpc_b = seen_b_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("B client must receive approval answer");
    assert_eq!(rpc_b["request"]["op"], "answer_approval");
    assert_eq!(rpc_b["request"]["conversation"], "shared-id");
    assert_eq!(rpc_b["request"]["request"], "req-b2");
    assert!(
        seen_a_rx.try_recv().is_err(),
        "A client must never receive B's submission"
    );

    // Drain ApprovalResult update for B.
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Ok(update) = updates.recv_timeout(Duration::from_millis(50)) {
            let done = matches!(update, Update::ApprovalResult { .. });
            app.apply_update(update);
            if done {
                break;
            }
        }
    }

    // Return to A and verify its original draft, query, overlay, and decision are still present.
    app.switch_to_conversation(&key_a, Some(&path_a)).unwrap();
    assert_eq!(app.active_project, 0);
    assert_eq!(app.active_conversation_key(), key_a);
    assert_eq!(app.input.text, "draft A 👩‍💻");
    assert_eq!(
        app.details.as_ref().map(|d| d.query.as_str()),
        Some("query A")
    );
    assert!(app.graph_filters.is_some());
    assert!(
        app.attention_queue()
            .get(&AttentionKey {
                conversation: key_a,
                occurrence: Occurrence::Approval("approval:req-a".into()),
            })
            .is_some()
    );
}

/// One project whose conversations "conv-a" and "conv-b" each wait on an approval.
fn two_conversations(proj: &Path) -> (App, AttentionKey, AttentionKey) {
    let mut app = App::test_app();
    let scope = app.attention.register(app.client.state_dir(), proj);
    app.projects = vec![ProjectConn::new(proj.to_owned(), app.client.clone())];
    app.active_project = 0;
    app.conversation = "conv-a".into();
    poll_attention(
        &mut app,
        &scope,
        &[
            approval_item("conv-a", proj, "req-a", 3),
            approval_item("conv-b", proj, "req-b", 4),
        ],
        4,
    );
    deliver_events(
        &mut app,
        vec![approval_event(3, "req-a", "Approval A")],
        Some(3),
    );
    let key = |conversation: &str, request: &str| AttentionKey {
        conversation: ConversationKey::new(app.client.state_dir(), conversation),
        occurrence: Occurrence::Approval(format!("approval:{request}")),
    };
    let (a, b) = (key("conv-a", "req-a"), key("conv-b", "req-b"));
    (app, a, b)
}

#[test]
fn attention_jump_finishing_keeps_newer_draft_delivery_state_and_place() {
    let dir = tempfile::tempdir().unwrap();
    let proj = dir.path().canonicalize().unwrap();
    let (mut app, same, _) = two_conversations(&proj);
    app.input = InputBuffer::with_text("before");
    app.sending = true;
    app.pending_send = Some("in flight".into());
    app.selected = "worker:t1".into();
    app.graph_filters = Some(Default::default());

    app.jump_to_attention(&same).unwrap();
    assert!(app.graph_filters.is_none());
    app.sending = false;
    app.pending_send = None;
    app.input = InputBuffer::with_text("typed after landing");
    app.selected = "reviewer:t1".into();

    press(&mut app, KeyCode::Esc);
    assert_eq!(app.input.text, "typed after landing");
    assert!(!app.sending && app.pending_send.is_none());
    assert_eq!(app.selected, "reviewer:t1");
    assert!(app.graph_filters.is_some());
}

#[test]
fn attention_jump_keeps_overlays_of_every_conversation_it_covers() {
    let dir = tempfile::tempdir().unwrap();
    let proj = dir.path().canonicalize().unwrap();
    let (mut app, same, other) = two_conversations(&proj);
    let comment = |text: &str| Editor {
        diff_anchor: None,
        target: "plan".into(),
        input: InputBuffer::with_text(text),
    };
    app.open("conv-b".into());
    app.editor = Some(comment("unsent B"));
    app.graph_filters = Some(Default::default());
    app.open("conv-a".into());
    deliver_events(
        &mut app,
        vec![approval_event(3, "req-a", "Approval A")],
        Some(3),
    );
    app.editor = Some(comment("unsent A"));

    // Two jumps without finishing in between: neither draft may be dropped.
    app.jump_to_attention(&same).unwrap();
    assert!(app.editor.is_none());
    app.jump_to_attention(&other).unwrap();
    deliver_events(
        &mut app,
        vec![approval_event(4, "req-b", "Approval B")],
        Some(4),
    );
    assert!(!app.has_pending_attention_landing());
    assert!(app.editor.is_none() && app.graph_filters.is_none());

    app.open("conv-a".into());
    assert_eq!(app.editor, Some(comment("unsent A")));
    app.open("conv-b".into());
    assert_eq!(app.editor, Some(comment("unsent B")));
    assert!(app.graph_filters.is_some());
}

#[test]
fn attention_jump_started_by_a_key_survives_that_key_but_not_the_next_navigation() {
    let dir = tempfile::tempdir().unwrap();
    let proj = dir.path().canonicalize().unwrap();
    let (mut app, _, other) = two_conversations(&proj);
    let revision = app.navigation_revision;
    app.jump_to_attention(&other).unwrap();
    // `key` and `mouse` count a navigation only if the revision stood still.
    assert_ne!(app.navigation_revision, revision);
    assert!(app.has_pending_attention_landing());

    app.start_composer();
    app.key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE));
    assert_eq!(app.input.text, "x");
    assert!(
        app.has_pending_attention_landing(),
        "typing is no navigation"
    );
    app.leave_composer();
    app.key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE));
    assert!(app.help.is_some(), "? opens help");
    assert!(!app.has_pending_attention_landing());
    assert!(
        app.notice
            .as_deref()
            .is_some_and(|text| text.contains("cancelled"))
    );
}

#[test]
fn attention_jump_waiting_for_history_ends_when_a_confirmation_or_card_menu_opens() {
    for (key, opened) in [
        ('X', (|app| app.confirm.is_some()) as fn(&App) -> bool),
        ('m', |app| app.agent_menu.is_some()),
    ] {
        let (_fixture, mut app) = Landings::new();
        let target = Landings::approval(&app, "conv-a");
        app.jump_to_attention(&target).unwrap();
        assert!(app.has_pending_attention_landing(), "{key}");
        let events = plan_and_stopped_task_events("p1", "t2", "failed", "raw crash");
        deliver_events(&mut app, events, Some(4));
        app.set_focus(Focus::Graph);
        app.select_node("worker:t2".into());
        press(&mut app, KeyCode::Char(key));
        assert!(opened(&app), "{key}: {:?}", app.notice);
        assert!(!app.has_pending_attention_landing(), "{key}");
        deliver_events(&mut app, vec![approval_event(4, "req", "Run?")], Some(4));
        assert!(opened(&app), "{key}: nothing took its place");
    }
}

#[test]
fn attention_jump_from_the_composer_gives_the_decision_the_keys_and_keeps_the_draft() {
    let (_fixture, mut app, updates) = Landings::sending();
    replay(&mut app, true);
    app.start_composer();
    app.input = InputBuffer::with_text("draft 👩‍💻");
    let target = Landings::approval(&app, "conv-a");
    jump_by_f9(&mut app, &target);
    drain(&updates);
    assert_eq!(
        app.input_owner(input_owner::InputKind::Key),
        InputOwner::Decision
    );
    press(&mut app, KeyCode::Enter);
    assert_no_dispatch(&updates);
    press(&mut app, KeyCode::Char('1'));
    press(&mut app, KeyCode::Enter);
    let Update::ApprovalResult { request, .. } = dispatched(&updates) else {
        panic!("expected the approval to be answered");
    };
    assert_eq!(request, "req");
    assert_eq!(app.input.text, "draft 👩‍💻");
}

#[test]
fn attention_jump_covered_overlays_are_dropped_with_their_deleted_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let proj = dir.path().canonicalize().unwrap();
    let (mut app, same, _) = two_conversations(&proj);
    app.graph_filters = Some(Default::default());
    app.jump_to_attention(&same).unwrap();
    assert!(app.graph_filters.is_none());
    app.apply_update(Update::ConversationDeleted {
        conversation: same.conversation,
        project: proj.to_string_lossy().into_owned(),
        result: Ok(json!({})),
    });
    press(&mut app, KeyCode::Esc);
    assert!(app.graph_filters.is_none());
}

#[test]
fn attention_jump_refuses_a_session_of_this_daemon_awaiting_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let proj = dir.path().canonicalize().unwrap();
    let (mut app, _, other) = two_conversations(&proj);
    app.projects.clear();
    app.conversation_deletions
        .insert(other.conversation.clone());
    let error = app.jump_to_attention(&other).unwrap_err();
    assert!(error.contains("deletion is pending"), "{error}");
    assert_eq!(app.conversation, "conv-a");
    assert!(!app.has_pending_attention_landing());
}

#[test]
fn attention_entries_leave_with_their_deleted_conversation() {
    let dir = tempfile::tempdir().unwrap();
    let proj = dir.path().canonicalize().unwrap();
    let (mut app, same, other) = two_conversations(&proj);
    let scope = app.attention.register(app.client.state_dir(), &proj);
    let delete = |app: &mut App, result: std::result::Result<Value, String>| {
        app.apply_update(Update::ConversationDeleted {
            conversation: other.conversation.clone(),
            project: proj.to_string_lossy().into_owned(),
            result,
        });
    };
    delete(&mut app, Err("busy".into()));
    assert_eq!(app.attention.count(), 2, "a failed delete keeps them");

    delete(&mut app, Ok(json!({})));
    assert_eq!(app.attention.count(), 1);
    assert!(app.jump_to_attention(&other).is_err());
    assert_eq!(app.conversation, "conv-a");

    poll_attention(
        &mut app,
        &scope,
        &[
            approval_item("conv-a", &proj, "req-a", 3),
            approval_item("conv-b", &proj, "req-b", 4),
        ],
        4,
    );
    assert_eq!(app.attention.count(), 1);
    assert!(app.attention.get(&same).is_some());
}

/// A real daemon core whose plan has task "a" working after a long goal.
struct RealTask {
    _dir: TempDir,
    core: Arc<Core>,
    conversation: String,
    task: Task,
}

impl RealTask {
    fn working() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&dir.path().join("state"), config).unwrap();
        let conversation = core.store.create_conversation("/project/a").unwrap().id;
        let spec = json!({"id": "a", "title": "Task a", "goal": "long goal\n".repeat(60),
            "kind": "implementation", "change_kind": "code",
            "acceptance_criteria": [{"id": "C1", "text": "verified"}],
            "reviewer": {"summary": "Check"}});
        let mut task = core
            .store
            .add_plan(&conversation, slice::from_ref(&spec))
            .unwrap()
            .remove(0);
        core.store
            .append_event(
                &conversation,
                None,
                Some(&task.plan_id),
                "plan_proposed",
                &json!({"plan": task.plan_id, "document": "# Plan", "tasks": [spec]}),
            )
            .unwrap();
        task.round = 1;
        core.set_status(&conversation, &mut task, "working")
            .unwrap();
        Self {
            _dir: dir,
            core,
            conversation,
            task,
        }
    }

    /// The app after jumping to the one stopped task from another
    /// conversation, fed the daemon's own snapshot and events.
    fn jump(&self) -> App {
        let snapshot = serde_json::to_value(self.core.attention().unwrap()).unwrap();
        let stops: Vec<_> = snapshot["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["kind"] == "task_stop")
            .collect();
        assert_eq!(stops.len(), 1, "{snapshot}");
        assert_eq!(stops[0]["task"], self.task.id.as_str());
        let project = PathBuf::from("/project/a");
        let mut app = App::test_app();
        app.conversation = "elsewhere".into();
        let scope = app.attention.register(app.client.state_dir(), &project);
        let (generation, serial) = scope.poll_turn(&project).unwrap();
        app.apply_update(Update::Attention {
            daemon: scope.daemon.clone(),
            generation,
            serial,
            reply: Ok(snapshot.clone()),
        });
        app.jump_to_attention(&AttentionKey {
            conversation: ConversationKey::new(app.client.state_dir(), &self.conversation),
            occurrence: Occurrence::Task(stops[0]["identity"].as_str().unwrap().into()),
        })
        .unwrap();
        assert!(app.has_pending_attention_landing());
        let events = self
            .core
            .store
            .events_since(&self.conversation, 0, 100)
            .unwrap()
            .into_iter()
            .map(|event| serde_json::to_value(event).unwrap())
            .collect();
        deliver_events(&mut app, events, snapshot["watermark"].as_u64());
        assert!(!app.has_pending_attention_landing());
        app
    }
}

fn assert_landed_on_worker_a(app: &App) {
    assert_eq!(
        app.details.as_ref().map(|details| details.key.as_str()),
        Some("worker:a"),
        "notice: {:?}",
        app.notice
    );
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Summary);
    assert!(app.unblock.is_none());
}

#[test]
fn attention_jump_lands_on_a_real_stopped_task_with_its_whole_reason() {
    let mut real = RealTask::working();
    let reason = format!("{}TAIL_MARK", "error detail ".repeat(80));
    let RealTask {
        core,
        conversation,
        task,
        ..
    } = &mut real;
    core.stop(conversation, task, "failed", Some(&reason))
        .unwrap();

    let mut app = real.jump();
    assert_landed_on_worker_a(&app);
    let row = app.view.tasks[0].reason.as_deref().unwrap();
    assert!(!row.contains("TAIL_MARK"), "the event carries a cut line");
    assert!(frame_text(&mut app).contains("TAIL_MARK"));
}

#[test]
fn attention_jump_lands_on_a_real_task_interrupted_by_a_restart() {
    let real = RealTask::working();
    let store = &real.core.store;
    store
        .start_turn(
            &real.conversation,
            &format!("worker:{}", real.task.id),
            "codex",
            0,
            Some(&real.task.plan_id),
        )
        .unwrap();
    store.interrupt_running_turns().unwrap();
    store.interrupt_unfinished_tasks().unwrap();
    let reason = real.core.attention().unwrap().items[0]
        .reason
        .clone()
        .expect("interruption reason");

    let mut app = real.jump();
    assert_landed_on_worker_a(&app);
    assert_eq!(app.view.tasks[0].status, "working", "no event tells of it");
    let text = frame_text(&mut app);
    assert!(text.contains(&format!("Reason: {reason}")), "{text}");
}

#[test]
fn attention_jump_shows_the_current_round_of_a_stop_viewed_at_an_older_one() {
    let mut app = stopped_task_app("t2");
    app.open_details("worker:t2".into());
    let details = app.details.as_mut().unwrap();
    details.available_rounds = vec![0, 1];
    details.selected_round = Some(0);
    let key = app.attention.records()[0].key.clone();
    app.jump_to_attention(&key).unwrap();
    assert_eq!(app.details.as_ref().unwrap().selected_round, None);
    assert_eq!(app.navigation.presentation().round, None);
    assert!(frame_text(&mut app).contains("raw crash"));
}

#[test]
fn attention_jump_tells_an_unknown_task_from_a_resolved_one() {
    let mut app = stopped_task_app("other");
    let key = app.attention.records()[0].key.clone();
    app.jump_to_attention(&key).unwrap();

    assert!(!app.has_pending_attention_landing());
    assert!(app.details.is_none() && app.unblock.is_none());
    let notice = app.notice.clone().unwrap();
    assert!(notice.contains("still needs attention"), "{notice}");
    assert!(notice.contains("raw crash"), "{notice}");
    assert!(!notice.contains("resolved"), "{notice}");
}

/// One conversation with task "t2" stopped, whose queue names `queued`.
fn stopped_task_app(queued: &str) -> App {
    let project = PathBuf::from("/project/a");
    let mut app = App::test_app();
    app.conversation = "conv-1".into();
    let scope = app.attention.register(app.client.state_dir(), &project);
    deliver_events(
        &mut app,
        plan_and_stopped_task_events("p1", "t2", "failed", "raw crash"),
        Some(2),
    );
    let item = task_stop_item("conv-1", &project, "p1", queued, 2, "failed", "raw crash");
    poll_attention(&mut app, &scope, &[item], 2);
    app
}

/// A CLI error whose end lies far below what one screen shows.
fn long_reason() -> String {
    let tail: String = (0..60)
        .map(|row| format!("terminal row {row} {}\n", "error detail ".repeat(12)))
        .collect();
    format!("CLI exited with status 1\n{tail}TAIL_MARK")
}

fn session_stop_app(role: &str, reason: &str) -> App {
    let project = PathBuf::from("/project/a");
    let mut app = App::test_app();
    app.conversation = "conv-1".into();
    let scope = app.attention.register(app.client.state_dir(), &project);
    let mut events = plan_and_stopped_task_events("p1", "t2", "working", "");
    events.push(json!({
        "seq": 3,
        "kind": "turn_finished",
        "turn_id": "turn-3",
        "plan_id": "p1",
        "payload": {"role": role, "status": "failed", "error": "cut"}
    }));
    deliver_events(&mut app, events, Some(3));
    let item = session_stop_item("conv-1", &project, role, Some("p1"), 3, "failed", reason);
    poll_attention(&mut app, &scope, &[item], 3);
    let conversation = app.active_conversation_key();
    app.jump_to_attention(&AttentionKey {
        conversation,
        occurrence: Occurrence::Session(format!("session:{role}:turn-3")),
    })
    .unwrap();
    assert!(!app.has_pending_attention_landing());
    app
}

#[test]
fn attention_jump_shows_the_whole_reason_of_every_session_stop() {
    let short = format!(
        "CLI exited with status 1\n{}TAIL_MARK",
        "error detail ".repeat(12)
    );
    for role in [
        ORCHESTRATOR,
        PLANNER,
        COMMENT_ORCHESTRATOR,
        view::AUDITOR,
        view::PLAN_REVIEWER,
    ] {
        let mut app = session_stop_app(role, &short);
        let text = frame_text(&mut app);
        assert!(text.contains("CLI exited with status 1"), "{role}:\n{text}");
        assert!(text.contains("TAIL_MARK"), "{role}:\n{text}");

        let mut app = session_stop_app(role, &long_reason());
        let text = frame_text(&mut app);
        assert!(text.contains("CLI exited with status 1"), "{role}:\n{text}");
        assert!(!text.contains("TAIL_MARK"), "{role}:\n{text}");
        let mut seen = text;
        for _ in 0..20 {
            app.key(KeyEvent::new(KeyCode::PageDown, KeyModifiers::NONE));
            seen.push_str(&frame_text(&mut app));
        }
        assert!(frame_text(&mut app).contains("TAIL_MARK"), "{role}");
        for row in 0..60 {
            assert!(
                seen.contains(&format!("terminal row {row} ")),
                "{role} {row}"
            );
        }
    }
}

/// Moves to the entry of `key` in the open attention list and opens it.
fn pick(app: &mut App, key: &AttentionKey) {
    assert!(app.attention_list.is_some(), "the list is open");
    let index = app
        .attention
        .records()
        .iter()
        .position(|record| record.key == *key)
        .expect("listed entry");
    for _ in 0..index {
        press(app, KeyCode::Down);
    }
    press(app, KeyCode::Enter);
    assert!(app.attention_list.is_none(), "notice: {:?}", app.notice);
}

fn jump_by_f9(app: &mut App, key: &AttentionKey) {
    press(app, KeyCode::F(9));
    pick(app, key);
}

/// The palette's Attention command. Settings may appear below an open palette,
/// though they have no key that opens it.
fn jump_by_palette(app: &mut App, key: &AttentionKey) {
    app.picker = Some(Picker::new(Kind::Commands));
    for letter in "attention".chars() {
        press(app, KeyCode::Char(letter));
    }
    press(app, KeyCode::Enter);
    pick(app, key);
}

/// Conversations of one project, each with stopped task t2 beside working t1.
/// "conv-a" and "conv-b" also wait on an approval, and "conv-a" has a stopped
/// orchestrator.
struct Landings {
    _dir: TempDir,
    project: PathBuf,
}

impl Landings {
    fn new() -> (Self, App) {
        Self::seed(App::test_app())
    }

    /// As `new`, keeping the replies to what the app sends.
    fn sending() -> (Self, App, UpdateReceiver) {
        let (app, updates) = App::test_app_with_client(Client::at(Path::new("/dev/null")));
        let (fixture, app) = Self::seed(app);
        (fixture, app, updates)
    }

    fn seed(mut app: App) -> (Self, App) {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().canonicalize().unwrap();
        let scope = app.attention.register(app.client.state_dir(), &project);
        app.projects = vec![ProjectConn::new(project.clone(), app.client.clone())];
        app.active_project = 0;
        app.conversation = "conv-a".into();
        let items = Self::seeded_items(&project);
        poll_attention(&mut app, &scope, &items, 4);
        (Self { _dir: dir, project }, app)
    }

    fn seeded_items(project: &Path) -> Vec<Value> {
        let mut items = vec![session_stop_item(
            "conv-a",
            project,
            "orchestrator",
            Some("p1"),
            3,
            "failed",
            "orchestrator 503",
        )];
        for conversation in ["conv-a", "conv-b"] {
            items.push(approval_item(conversation, project, "req", 4));
            items.push(task_stop_item(
                conversation,
                project,
                "p1",
                "t2",
                2,
                "failed",
                "raw crash",
            ));
        }
        items
    }

    fn key(app: &App, conversation: &str, occurrence: Occurrence) -> AttentionKey {
        AttentionKey {
            conversation: ConversationKey::new(app.client.state_dir(), conversation),
            occurrence,
        }
    }

    fn approval(app: &App, conversation: &str) -> AttentionKey {
        Self::key(
            app,
            conversation,
            Occurrence::Approval("approval:req".into()),
        )
    }

    fn task(app: &App, conversation: &str) -> AttentionKey {
        let identity = "task:p1:uuid-t2:1:0:2".into();
        Self::key(app, conversation, Occurrence::Task(identity))
    }

    fn orchestrator(app: &App) -> AttentionKey {
        let identity = "session:orchestrator:turn-3".into();
        Self::key(app, "conv-a", Occurrence::Session(identity))
    }
}

/// Replays the conversation on screen: its plan, the orchestrator's failure
/// and, once `approval` is asked for, the waiting approval.
fn replay(app: &mut App, approval: bool) {
    let mut events = plan_and_stopped_task_events("p1", "t2", "failed", "raw crash");
    // Long enough for the review's cursor to have somewhere to go.
    events[0]["payload"]["document"] = "# Plan\n\nFirst step\nSecond step\nThird step".into();
    events.push(json!({
        "seq": 3,
        "kind": "turn_finished",
        "turn_id": "turn-3",
        "plan_id": "p1",
        "payload": {"role": "orchestrator", "status": "failed", "error": "orchestrator 503"}
    }));
    if approval {
        events.push(approval_event(4, "req", "Run the tests?"));
    }
    deliver_events(app, events, Some(if approval { 4 } else { 3 }));
}

/// Opens the plan review and moves off its first line, to tell it from a new one.
fn open_plan(app: &mut App) -> Option<PlanView> {
    press(app, KeyCode::Char('p'));
    assert!(app.plan_view.is_some(), "notice: {:?}", app.notice);
    press(app, KeyCode::Down);
    app.plan_view.clone()
}

/// Leaves the Workbench with Esc, asserting nothing returns before that.
fn leave_workbench(app: &mut App) {
    for _ in 0..4 {
        if app.navigation.screen != Screen::Workbench {
            return;
        }
        assert!(app.plan_view.is_none(), "returned inside the Workbench");
        press(app, KeyCode::Esc);
    }
    assert_eq!(app.navigation.screen, Screen::Graph);
}

#[test]
fn attention_jump_decision_landing_returns_the_plan_view_when_dismissed_or_answered() {
    let (_fixture, mut app) = Landings::new();
    app.open("conv-b".into());
    replay(&mut app, false);
    let plan_b = open_plan(&mut app);
    app.open("conv-a".into());
    replay(&mut app, false);
    let plan_a = open_plan(&mut app);

    // Another conversation with its own plan view open.
    let target = Landings::approval(&app, "conv-b");
    jump_by_f9(&mut app, &target);
    assert!(app.has_pending_attention_landing());
    replay(&mut app, true);
    assert!(!app.has_pending_attention_landing());
    assert!(app.plan_view.is_none());
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.plan_view, plan_b);
    app.open("conv-a".into());
    assert_eq!(app.plan_view, plan_a);

    // Within one conversation, dismissed.
    replay(&mut app, true);
    let target = Landings::approval(&app, "conv-a");
    jump_by_f9(&mut app, &target);
    assert!(app.plan_view.is_none());
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.plan_view, plan_a);

    // And answered: the landing stays open while the answer is pending or
    // failed, until the decision is resolved.
    jump_by_f9(&mut app, &target);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    let id = QueueId::Approval("req".into());
    let answered = |app: &mut App, result: std::result::Result<(), String>| {
        let operation_id = app.submission(&id).operation().unwrap().to_owned();
        app.apply_update(Update::ApprovalResult {
            conversation: app.active_conversation_key(),
            request: "req".into(),
            operation_id,
            result,
            delivery_uncertain: false,
        });
    };
    assert!(app.submission(&id).pending());
    assert!(app.plan_view.is_none());
    answered(&mut app, Err("daemon refused".into()));
    assert_eq!(app.submission(&id).error(), Some("daemon refused"));
    assert!(app.plan_view.is_none());
    press(&mut app, KeyCode::Enter);
    answered(&mut app, Ok(()));
    assert!(app.plan_view.is_none());
    deliver_events(
        &mut app,
        vec![json!({"seq": 5, "kind": "approval_resolved", "payload": {"request": "req"}})],
        Some(5),
    );
    assert_eq!(app.plan_view, plan_a);
}

#[test]
fn attention_jump_stopped_task_returns_the_overlay_only_on_leaving_the_workbench() {
    let (_fixture, mut app) = Landings::new();
    replay(&mut app, false);
    let plan = open_plan(&mut app);
    let target = Landings::task(&app, "conv-a");
    jump_by_f9(&mut app, &target);
    assert!(app.plan_view.is_none());

    press(&mut app, KeyCode::Right);
    assert_ne!(app.navigation.presentation().tab, WorkbenchTab::Summary);
    deliver_events(
        &mut app,
        vec![json!({
            "seq": 4,
            "kind": "task",
            "plan_id": "p1",
            "payload": {"id": "t2", "task": "uuid-t2", "status": "failed", "round": 2}
        })],
        Some(4),
    );
    app.details.as_mut().unwrap().load_task(json!({
        "id": "uuid-t2",
        "round": 2,
        "_rounds": [{"round": 1}, {"round": 2}]
    }));
    press(&mut app, KeyCode::Char(','));
    assert_eq!(app.details.as_ref().unwrap().selected_round, Some(1));
    assert!(app.plan_view.is_none(), "another round is not leaving");
    app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::SHIFT));
    assert_ne!(app.details.as_ref().unwrap().key, "worker:t2");
    deliver_events(
        &mut app,
        vec![json!({
            "seq": 5,
            "kind": "task",
            "plan_id": "p1",
            "payload": {"id": "t2", "task": "uuid-t2", "status": "working", "round": 3}
        })],
        Some(5),
    );
    assert!(
        app.plan_view.is_none(),
        "a resolved stop pulls nothing over"
    );
    leave_workbench(&mut app);
    assert_eq!(app.plan_view, plan);
}

#[test]
fn attention_jump_stopped_orchestrator_returns_the_overlay_when_the_panel_closes() {
    let (_fixture, mut app) = Landings::new();
    replay(&mut app, false);
    let plan = open_plan(&mut app);
    let target = Landings::orchestrator(&app);
    jump_by_f9(&mut app, &target);
    assert!(app.unblock.is_some() && app.plan_view.is_none());
    press(&mut app, KeyCode::Down);
    assert!(app.plan_view.is_none());
    press(&mut app, KeyCode::Esc);
    assert!(app.unblock.is_none());
    assert_eq!(app.plan_view, plan);
}

#[test]
fn attention_jump_left_before_finishing_reopens_with_its_overlays() {
    let targets: [fn(&App) -> AttentionKey; 2] =
        [|app| Landings::task(app, "conv-a"), Landings::orchestrator];
    for target in targets {
        let (_fixture, mut app) = Landings::new();
        replay(&mut app, false);
        let plan = open_plan(&mut app);
        let target = target(&app);
        jump_by_f9(&mut app, &target);
        assert!(app.plan_view.is_none());
        app.open("conv-c".into());
        assert!(app.plan_view.is_none(), "never in another conversation");
        app.open("conv-a".into());
        assert_eq!(app.plan_view, plan);
    }
}

#[test]
fn attention_jump_does_not_replace_a_newer_overlay() {
    let (_fixture, mut app) = Landings::new();
    replay(&mut app, false);
    let old = open_plan(&mut app);
    let target = Landings::task(&app, "conv-a");
    jump_by_f9(&mut app, &target);
    press(&mut app, KeyCode::Char('p'));
    let newer = app.plan_view.clone();
    assert!(newer.is_some() && newer != old);
    app.open("conv-c".into());
    app.open("conv-a".into());
    assert_eq!(app.plan_view, newer);
}

#[test]
fn attention_jump_second_jump_keeps_the_overlays_of_the_first() {
    let (_fixture, mut app) = Landings::new();
    app.open("conv-b".into());
    replay(&mut app, false);
    let plan_b = open_plan(&mut app);
    app.open("conv-a".into());
    replay(&mut app, false);
    let plan_a = open_plan(&mut app);

    let task = Landings::task(&app, "conv-a");
    jump_by_f9(&mut app, &task);
    // Again within the conversation, then into the other one.
    let orchestrator = Landings::orchestrator(&app);
    jump_by_f9(&mut app, &orchestrator);
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.plan_view, plan_a);

    jump_by_f9(&mut app, &task);
    let other = Landings::task(&app, "conv-b");
    jump_by_f9(&mut app, &other);
    replay(&mut app, false);
    assert!(app.plan_view.is_none());
    leave_workbench(&mut app);
    assert_eq!(app.plan_view, plan_b);
    app.open("conv-a".into());
    assert_eq!(app.plan_view, plan_a);
}

#[test]
fn attention_jump_cancelled_landing_leaves_the_overlays() {
    let (fixture, mut app) = Landings::new();
    replay(&mut app, false);
    let plan = open_plan(&mut app);

    // Nothing to land on: the plan is not the one of the item.
    let scope = app
        .attention
        .register(app.client.state_dir(), &fixture.project);
    let unknown = task_stop_item(
        "conv-a",
        &fixture.project,
        "p1",
        "absent",
        2,
        "failed",
        "raw",
    );
    let later = approval_item("conv-a", &fixture.project, "later", 9);
    poll_attention(&mut app, &scope, &[unknown, later], 9);
    let key = Landings::key(
        &app,
        "conv-a",
        Occurrence::Task("task:p1:uuid-absent:1:0:2".into()),
    );
    jump_by_f9(&mut app, &key);
    assert!(app.notice.as_deref().unwrap().contains("still needs"));
    assert_eq!(app.plan_view, plan);

    // Resolved while the landing waited for history.
    let key = Landings::key(
        &app,
        "conv-a",
        Occurrence::Approval("approval:later".into()),
    );
    jump_by_f9(&mut app, &key);
    assert!(app.has_pending_attention_landing());
    deliver_events(
        &mut app,
        vec![json!({"seq": 9, "kind": "notice", "payload": {"text": "caught up"}})],
        Some(9),
    );
    assert!(!app.has_pending_attention_landing());
    assert_eq!(app.plan_view, plan);
}

#[test]
fn attention_jump_keeps_text_typed_after_the_landing() {
    let (_fixture, mut app) = Landings::new();
    replay(&mut app, false);
    let target = "worker:t1";
    // A direct jump: F9 is not reachable from an editor.
    let task = Landings::task(&app, "conv-a");
    let land_over_editor = |app: &mut App| {
        app.editor = Some(draft("before"));
        app.jump_to_attention(&task).unwrap();
        assert!(app.editor.is_none());
    };

    land_over_editor(&mut app);
    let input = app.get_comment_draft(target);
    app.editor = Some(Editor { input, ..draft("") });
    press(&mut app, KeyCode::Char('!'));
    press(&mut app, KeyCode::Esc);
    app.input = InputBuffer::with_text("chat typed after");
    leave_workbench(&mut app);
    assert_eq!(app.editor, Some(draft("before!")));
    assert_eq!(app.input.text, "chat typed after");

    // Sent or removed since: it does not come back.
    press(&mut app, KeyCode::Esc);
    replay(&mut app, false);
    land_over_editor(&mut app);
    app.remove_sent_comment_draft(&draft("before"));
    leave_workbench(&mut app);
    assert!(app.editor.is_none());
}

#[test]
fn attention_jump_keeps_a_comment_editor_below_an_interview_form() {
    let (_fixture, mut app) = Landings::new();
    replay(&mut app, false);
    deliver_events(
        &mut app,
        vec![
            json!({"seq": 4, "kind": "workflow", "payload": {"phase": "interview"}}),
            json!({"seq": 5, "kind": "interview_question", "payload": {
                "id": "q1",
                "context": "Context",
                "question": "Which one?",
                "options": [{"label": "One"}, {"label": "Two"}]
            }}),
        ],
        Some(5),
    );
    let editor = draft("below the form");
    app.editor = Some(editor.clone());
    app.prompt_focus = PromptFocus::Dismissed;
    app.sync_interview();
    app.interview_forms
        .get_mut(&app.active_conversation_key())
        .unwrap()
        .summon();
    assert!(app.interview_visible());

    let task = Landings::task(&app, "conv-a");
    jump_by_f9(&mut app, &task);
    assert!(app.editor.is_none());
    leave_workbench(&mut app);
    assert_eq!(app.editor, Some(editor));
}

#[test]
fn attention_jump_empty_comment_editor_returns_with_a_newer_draft() {
    let (_fixture, mut app) = Landings::new();
    replay(&mut app, false);
    let task = Landings::task(&app, "conv-a");

    app.editor = Some(draft(""));
    app.jump_to_attention(&task).unwrap();
    assert!(app.editor.is_none());
    app.save_comment_draft("worker:t1", InputBuffer::with_text("newer"));
    leave_workbench(&mut app);
    assert_eq!(app.editor, Some(draft("newer")));
    press(&mut app, KeyCode::Esc);
    assert_eq!(app.get_comment_draft("worker:t1").text, "newer");

    // With nothing newer it comes back as it was.
    app.editor = Some(draft(""));
    app.jump_to_attention(&task).unwrap();
    leave_workbench(&mut app);
    assert_eq!(app.editor, Some(draft("")));
}

#[test]
fn attention_jump_comment_editor_returns_after_the_plan_changes() {
    // The second jump closes no editor, so the first one's text stays findable.
    for jumps in [1, 2] {
        let (_fixture, mut app) = Landings::new();
        replay(&mut app, false);
        let editor = draft("before the replan");
        app.editor = Some(editor.clone());
        let task = Landings::task(&app, "conv-a");
        for _ in 0..jumps {
            app.jump_to_attention(&task).unwrap();
        }
        assert!(app.editor.is_none());

        let mut replan = plan_and_stopped_task_events("p2", "t2", "failed", "raw crash");
        replan.truncate(1);
        replan[0]["seq"] = 4.into();
        deliver_events(&mut app, replan, Some(4));
        assert_eq!(app.view.plan.as_deref(), Some("p2"));
        leave_workbench(&mut app);
        assert_eq!(app.editor, Some(editor), "jumps: {jumps}");
    }
}

#[test]
fn attention_jump_waiting_is_cancelled_by_a_click_that_opens_an_overlay() {
    let (_fixture, mut app) = Landings::new();
    replay(&mut app, false);
    let target = Landings::approval(&app, "conv-b");
    jump_by_f9(&mut app, &target);
    assert!(app.has_pending_attention_landing());

    frame_text(&mut app);
    let (area, _) = *app
        .brand_actions
        .iter()
        .find(|(_, command)| *command == Command::SwitchConversation)
        .expect("conversation switcher in the header");
    app.mouse(event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x,
        row: area.y,
        modifiers: KeyModifiers::NONE,
    });
    assert!(app.picker.is_some());
    assert!(!app.has_pending_attention_landing());
    replay(&mut app, true);
    assert!(app.picker.is_some(), "a late replay lands nothing");
}

/// Settings open with an edited, unsaved field.
fn edited_settings() -> config::ConfigEditor {
    let source = include_str!("../../../../examples/antislop.toml");
    let mut editor = config::ConfigEditor::new(source, "antislop.toml".into()).unwrap();
    editor.selected = 1;
    editor.key(KeyEvent::new(KeyCode::Char('7'), KeyModifiers::NONE));
    assert!(editor.is_dirty());
    editor
}

fn settings(app: &App) -> (bool, usize, String, String) {
    let editor = app.config_editor.as_ref().expect("settings");
    (
        editor.visible,
        editor.selected,
        editor.status.clone(),
        format!("{:?}", editor.fields),
    )
}

fn deliver_config(app: &mut App) {
    app.apply_update(Update::Config {
        project: app.client.state_dir().to_string_lossy().into_owned(),
        save: false,
        reply: Ok(json!({
            "toml": include_str!("../../../../examples/antislop.toml"),
            "path": "antislop.toml",
        })),
    });
}

fn settings_visible(app: &App) -> bool {
    app.config_editor
        .as_ref()
        .is_some_and(|editor| editor.visible)
}

#[test]
fn attention_jump_settings_return_with_their_edits() {
    for decision in [true, false] {
        for conversation in ["conv-a", "conv-b"] {
            for leave in [false, true] {
                let (_fixture, mut app) = Landings::new();
                replay(&mut app, decision);
                app.config_editor = Some(edited_settings());
                let before = settings(&app);
                let target = if decision {
                    Landings::approval(&app, conversation)
                } else {
                    Landings::task(&app, conversation)
                };
                jump_by_palette(&mut app, &target);
                if app.has_pending_attention_landing() {
                    replay(&mut app, decision);
                }
                assert!(!app.has_pending_attention_landing());
                assert!(!settings_visible(&app), "{decision} {conversation}");

                if leave {
                    app.open("conv-c".into());
                } else if decision {
                    press(&mut app, KeyCode::Esc);
                } else {
                    leave_workbench(&mut app);
                }
                assert_eq!(settings(&app), before, "{decision} {conversation} {leave}");
            }
        }
    }
}

#[test]
fn attention_jump_settings_opened_while_waiting_return_and_later_choices_stand() {
    let (_fixture, mut app) = Landings::new();
    replay(&mut app, false);
    let mut editor = edited_settings();
    editor.visible = false;
    app.config_editor = Some(editor);

    // Opened while the landing waits for history.
    let other = Landings::task(&app, "conv-b");
    jump_by_f9(&mut app, &other);
    assert!(app.has_pending_attention_landing());
    press(&mut app, KeyCode::Char('C'));
    assert!(settings_visible(&app));
    replay(&mut app, false);
    assert!(!settings_visible(&app));
    leave_workbench(&mut app);
    assert!(settings_visible(&app));

    // Opened and closed after the landing: closed stays. The editor takes no
    // key until its reload is answered.
    deliver_config(&mut app);
    let task = Landings::task(&app, "conv-b");
    jump_by_palette(&mut app, &task);
    assert!(!settings_visible(&app));
    press(&mut app, KeyCode::Char('C'));
    assert!(settings_visible(&app));
    deliver_config(&mut app);
    press(&mut app, KeyCode::Esc);
    assert!(!settings_visible(&app));
    leave_workbench(&mut app);
    assert!(!settings_visible(&app));
}

#[test]
fn attention_jump_settings_asked_for_before_the_landing_arrive_covered() {
    let (_fixture, mut app) = Landings::new();
    replay(&mut app, false);
    let other = Landings::task(&app, "conv-b");
    jump_by_f9(&mut app, &other);
    press(&mut app, KeyCode::Char('C'));
    replay(&mut app, false);
    assert!(!app.has_pending_attention_landing());

    deliver_config(&mut app);
    assert!(!settings_visible(&app));
    leave_workbench(&mut app);
    assert!(settings_visible(&app));
}

/// Adds a project with a daemon of its own, whose conversation "conv-x" waits
/// on an approval. Returns its directories and the key of that approval.
fn other_daemon(app: &mut App) -> ([TempDir; 2], AttentionKey) {
    let state = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let path = elsewhere.path().canonicalize().unwrap();
    let client = Client::at(state.path());
    let scope = app.attention.register(state.path(), &path);
    app.projects.push(ProjectConn::new(path.clone(), client));
    poll_attention(app, &scope, &[approval_item("conv-x", &path, "req", 4)], 4);
    let target = AttentionKey {
        conversation: ConversationKey::new(state.path(), "conv-x"),
        occurrence: Occurrence::Approval("approval:req".into()),
    };
    ([state, elsewhere], target)
}

#[test]
fn attention_jump_to_another_project_leaves_settings_closed_with_their_text() {
    let (_fixture, mut app) = Landings::new();
    replay(&mut app, false);
    let (_elsewhere, target) = other_daemon(&mut app);
    app.config_editor = Some(edited_settings());
    let (_, _, _, text) = settings(&app);
    let home = app.client.state_dir().to_string_lossy().into_owned();

    jump_by_palette(&mut app, &target);
    assert_eq!(app.active_project, 1);
    deliver_events(
        &mut app,
        vec![approval_event(4, "req", "Elsewhere?")],
        Some(4),
    );
    assert!(!app.has_pending_attention_landing());
    press(&mut app, KeyCode::Esc);
    assert!(!settings_visible(&app));
    let kept = &app.config_drafts[&home];
    assert!(!kept.visible);
    assert_eq!(format!("{:?}", kept.fields), text);

    app.switch_project(0, Some("conv-a".into()));
    assert!(!settings_visible(&app));
    assert_eq!(settings(&app).3, text);
}

#[test]
fn attention_jump_settings_request_does_not_follow_to_another_daemon() {
    let (_fixture, mut app) = Landings::new();
    replay(&mut app, false);
    let (_elsewhere, target) = other_daemon(&mut app);
    // That daemon's settings were closed with an unsaved edit.
    let mut draft = edited_settings();
    draft.visible = false;
    let other = app.projects[1].client.state_dir().to_string_lossy();
    app.config_drafts.insert(other.into_owned(), draft);

    // Asked for here and not yet answered.
    press(&mut app, KeyCode::Char('C'));
    app.switch_project(1, Some("conv-x".into()));
    jump_by_f9(&mut app, &target);
    deliver_events(
        &mut app,
        vec![approval_event(4, "req", "Elsewhere?")],
        Some(4),
    );
    assert!(!app.has_pending_attention_landing());
    press(&mut app, KeyCode::Esc);
    assert!(!settings_visible(&app), "closed settings popped up");
}

#[test]
fn attention_jump_second_jump_keeps_the_settings_of_the_first() {
    let (_fixture, mut app) = Landings::new();
    replay(&mut app, false);
    app.config_editor = Some(edited_settings());
    let before = settings(&app);
    let task = Landings::task(&app, "conv-a");
    jump_by_palette(&mut app, &task);
    let orchestrator = Landings::orchestrator(&app);
    jump_by_f9(&mut app, &orchestrator);
    assert!(app.unblock.is_some() && !settings_visible(&app));
    press(&mut app, KeyCode::Esc);
    assert_eq!(settings(&app), before);
}

#[test]
fn attention_jump_returns_nothing_while_the_native_cli_has_focus() {
    let (_fixture, mut app) = Landings::new();
    replay(&mut app, true);
    app.open_details("worker:t1".into());
    app.workbench_select_tab(WorkbenchTab::Pty);
    app.graph_filters = Some(Default::default());
    let approval = Landings::approval(&app, "conv-a");
    app.jump_to_attention(&approval).unwrap();
    assert!(app.graph_filters.is_none());

    // The decision keeps the keys from a CLI left in native input. Once it is
    // resolved elsewhere, they go to the CLI.
    app.navigation
        .update_presentation(|presentation| presentation.native_input = true);
    assert!(!app.native_focused());
    deliver_events(
        &mut app,
        vec![json!({"seq": 5, "kind": "approval_resolved", "payload": {"request": "req"}})],
        Some(5),
    );
    assert!(app.native_focused());
    assert!(app.graph_filters.is_none(), "it would take the CLI's keys");
    control(&mut app, ']');
    assert!(app.graph_filters.is_some());
}

/// Opens the Diff of worker t1, still waiting for its reply.
fn open_worker_diff(app: &mut App, card: bool) {
    if card {
        app.set_focus(Focus::Graph);
        app.selected = "worker:t1".into();
        app.graph_expanded = Some("worker:t1".into());
        press(app, KeyCode::Char('3'));
    } else {
        app.open_details("worker:t1".into());
        app.workbench_select_tab(WorkbenchTab::Diff);
    }
}

/// Answers the latest Diff request with two files.
fn deliver_diff(app: &mut App) {
    let files = ["src/first.rs", "src/second.rs"].map(|path| {
        json!({
            "path": path, "old_path": null, "status": "modified", "binary": false,
            "added": 1, "removed": 0,
            "lines": [{"kind": "add", "old": null, "new": 1, "text": "new line"}]
        })
    });
    app.apply_update(Update::Diff {
        conversation: app.active_conversation_key(),
        plan: Some("p1".into()),
        generation: app.generation,
        request_id: app.diff_request_id,
        task: "t1".into(),
        reply: Ok(json!({"files": files})),
    });
}

/// The Diff of worker t1, loaded and moved off its first file.
fn read_diff(app: &mut App, card: bool) -> Option<DiffView> {
    open_worker_diff(app, card);
    deliver_diff(app);
    press(app, KeyCode::Char(']'));
    let target = app.diff.as_ref().expect("diff").target();
    assert_eq!(target.as_deref(), Some("diff:t1:src/second.rs:1"));
    app.diff.clone()
}

#[test]
fn attention_jump_to_a_task_leaves_no_hidden_diff() {
    for (card, leave) in [(false, false), (false, true), (true, false), (true, true)] {
        let (_fixture, mut app) = Landings::new();
        replay(&mut app, false);
        let shown = read_diff(&mut app, card);
        let task = Landings::task(&app, "conv-a");
        jump_by_f9(&mut app, &task);
        assert!(app.graph_expanded.is_none() && app.diff.is_none());
        assert!(frame_text(&mut app).contains("raw crash"));
        if leave {
            app.open("conv-c".into());
            app.open("conv-a".into());
            replay(&mut app, false);
        }

        leave_workbench(&mut app);
        assert!(app.diff.is_none(), "{card} {leave}");
        press(&mut app, KeyCode::Char('?'));
        assert_eq!(app.help, Some(Help::Graph), "{card} {leave}");
        press(&mut app, KeyCode::Esc);
        let selected = app.selected.clone();
        for arrow in [KeyCode::Up, KeyCode::Left, KeyCode::Down, KeyCode::Right] {
            if app.selected == selected {
                press(&mut app, arrow);
            }
        }
        assert_ne!(app.selected, selected, "{card} {leave}");

        app.open_diff("worker:t1");
        assert_eq!(app.diff, shown, "{card} {leave}");
    }
}

#[test]
fn attention_jump_to_a_decision_shows_the_diff_again() {
    for (card, leave) in [(false, false), (false, true), (true, false), (true, true)] {
        let (_fixture, mut app) = Landings::new();
        replay(&mut app, false);
        let shown = read_diff(&mut app, card);
        replay(&mut app, true);
        let approval = Landings::approval(&app, "conv-a");
        jump_by_f9(&mut app, &approval);
        assert!(app.diff.is_none(), "{card} {leave}");
        if leave {
            app.open("conv-c".into());
            assert!(app.diff.is_none());
            app.open("conv-a".into());
        } else {
            press(&mut app, KeyCode::Esc);
        }
        assert_eq!(app.diff, shown, "{card} {leave}");
        assert_eq!(app.graph_expanded.is_some(), card);
    }
}

#[test]
fn attention_jump_keeps_a_diff_reply_that_arrives_while_covered() {
    for card in [false, true] {
        let (_fixture, mut app) = Landings::new();
        replay(&mut app, false);
        open_worker_diff(&mut app, card);
        replay(&mut app, true);
        let approval = Landings::approval(&app, "conv-a");
        jump_by_f9(&mut app, &approval);
        assert!(app.diff.is_none(), "{card}");
        deliver_diff(&mut app);
        press(&mut app, KeyCode::Esc);
        assert_eq!(
            app.diff.as_ref().and_then(DiffView::target).as_deref(),
            Some("diff:t1:src/first.rs:1"),
            "{card}"
        );
    }
}

/// As `replay`, with a plan that still waits for the user to accept it.
fn replay_proposed(app: &mut App) {
    let mut events = plan_and_stopped_task_events("p1", "t2", "queued", "");
    events.truncate(1);
    events[0]["payload"]["tasks"][0]["status"] = "queued".into();
    events[0]["payload"]["document"] = "# Plan\n\nFirst step\nSecond step\nThird step".into();
    events.push(json!({
        "seq": 3,
        "kind": "turn_finished",
        "turn_id": "turn-3",
        "plan_id": "p1",
        "payload": {"role": "orchestrator", "status": "failed", "error": "orchestrator 503"}
    }));
    deliver_events(app, events, Some(3));
    assert!(app.view.plan_proposed());
}

fn drain(updates: &UpdateReceiver) {
    while updates.recv_timeout(Duration::from_millis(200)).is_ok() {}
}

/// No request of any kind has left the app: each would reply.
fn assert_quiet(updates: &UpdateReceiver) {
    assert!(
        updates.recv_timeout(Duration::from_millis(150)).is_err(),
        "held input sent a request"
    );
}

fn assert_sent_once(updates: &UpdateReceiver) {
    updates
        .recv_timeout(Duration::from_secs(3))
        .expect("nothing was sent");
    assert_quiet(updates);
}

fn resolve(app: &mut App, seq: u64, request: &str) {
    let resolved =
        json!({"seq": seq, "kind": "approval_resolved", "payload": {"request": request}});
    deliver_events(app, vec![resolved], Some(seq));
}

/// Jumps to an approval that arrives over what is open, then has it resolved
/// elsewhere, so what the jump covered comes back without a key.
fn cover_and_return(app: &mut App) {
    deliver_events(
        app,
        vec![approval_event(4, "req", "Run the tests?")],
        Some(4),
    );
    let target = Landings::approval(app, "conv-a");
    app.jump_to_attention(&target).unwrap();
    assert!(app.open_overlays().is_empty(), "the landing covers");
    resolve(app, 5, "req");
}

/// The plan review, covered and returned.
fn held_review() -> (Landings, App, UpdateReceiver) {
    let (fixture, mut app, updates) = Landings::sending();
    replay_proposed(&mut app);
    open_plan(&mut app);
    cover_and_return(&mut app);
    drain(&updates);
    assert!(app.plan_view.is_some());
    (fixture, app, updates)
}

#[test]
fn attention_jump_returned_review_waits_for_the_second_approval() {
    let (_fixture, mut app, updates) = Landings::sending();
    replay(&mut app, false);
    let plan = open_plan(&mut app);
    let arrived = vec![
        approval_event(4, "req", "Run the tests?"),
        approval_event(5, "req2", "Push it?"),
    ];
    deliver_events(&mut app, arrived, Some(5));
    let target = Landings::approval(&app, "conv-a");
    jump_by_f9(&mut app, &target);
    drain(&updates);
    resolve(&mut app, 6, "req");
    assert!(app.plan_view.is_none(), "the second approval waits");

    press(&mut app, KeyCode::Char('1'));
    press(&mut app, KeyCode::Enter);
    let Update::ApprovalResult { request, .. } = dispatched(&updates) else {
        panic!("expected the second approval to be answered");
    };
    assert_eq!(request, "req2");
    assert_no_dispatch(&updates);
    assert_quiet(&updates);
    assert!(app.plan_view.is_none());
    resolve(&mut app, 7, "req2");
    assert_eq!(app.plan_view, plan);
}

/// Lands over the open review and starts a message while the decision waits.
fn land_from_composer(by_key: bool) -> (Landings, App, UpdateReceiver, Option<PlanView>) {
    let (fixture, mut app, updates) = Landings::sending();
    replay(&mut app, false);
    let plan = open_plan(&mut app);
    deliver_events(&mut app, vec![approval_event(4, "req", "Run?")], Some(4));
    let target = Landings::approval(&app, "conv-a");
    jump_by_f9(&mut app, &target);
    if by_key {
        press(&mut app, KeyCode::Char('i'));
    } else {
        app.start_composer();
    }
    drain(&updates);
    (fixture, app, updates, plan)
}

#[test]
fn attention_jump_returned_review_leaves_the_composer_its_letters() {
    for by_key in [true, false] {
        let (_fixture, mut app, updates, plan) = land_from_composer(by_key);
        resolve(&mut app, 5, "req");
        assert!(app.plan_view.is_none(), "the composer has the keys");
        for letter in "hjklgGva".chars() {
            press(&mut app, KeyCode::Char(letter));
        }
        assert_eq!(app.input.text, "hjklgGva", "key: {by_key}");
        assert!(app.plan_view.is_none());
        assert_quiet(&updates);
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.plan_view, plan, "key: {by_key}");
    }
}

#[test]
fn attention_jump_returned_review_waits_for_panels_and_questions() {
    let openers: [fn(&mut App); 4] = [
        |app| press(app, KeyCode::Char('?')),
        |app| press(app, KeyCode::Char(':')),
        |app| press(app, KeyCode::F(9)),
        |app| {
            let question = json!({"id": "q1", "context": "Context", "question": "Which?",
                "options": [{"label": "One"}, {"label": "Two"}]});
            let events = vec![
                json!({"seq": 5, "kind": "workflow", "payload": {"phase": "interview"}}),
                json!({"seq": 6, "kind": "interview_question", "payload": question}),
            ];
            deliver_events(app, events, Some(6));
        },
    ];
    for (index, open) in openers.into_iter().enumerate() {
        let (_fixture, mut app) = Landings::new();
        replay(&mut app, false);
        let plan = open_plan(&mut app);
        deliver_events(&mut app, vec![approval_event(4, "req", "Run?")], Some(4));
        let target = Landings::approval(&app, "conv-a");
        jump_by_f9(&mut app, &target);
        open(&mut app);
        resolve(&mut app, 7, "req");
        assert!(app.plan_view.is_none(), "opener {index}");
        press(&mut app, KeyCode::Esc);
        assert_eq!(app.plan_view, plan, "opener {index}");
    }
}

#[test]
fn attention_jump_newer_review_closed_while_waiting_drops_the_older_one() {
    let (_fixture, mut app, _updates, _plan) = land_from_composer(false);
    resolve(&mut app, 5, "req");
    // As a click on the dock's plan row does.
    app.run(Command::Plan);
    app.settle_attention_landing();
    assert!(app.plan_view.is_some(), "notice: {:?}", app.notice);
    press(&mut app, KeyCode::Esc);
    assert!(app.plan_view.is_none());
    press(&mut app, KeyCode::Esc);
    assert_ne!(app.navigation.focus, NavigationFocus::Composer);
    assert!(app.plan_view.is_none(), "the older review is dropped");
}

/// Every key that acts in the review, and the letters that walk it.
fn review_keys() -> Vec<KeyEvent> {
    let plain = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let mut keys = vec![plain(KeyCode::Char('1')), plain(KeyCode::Enter)];
    keys.extend(
        "axcWVMrdDbgGjk2345CRothlv"
            .chars()
            .map(|c| plain(KeyCode::Char(c))),
    );
    keys.push(plain(KeyCode::Backspace));
    keys.push(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL));
    keys.push(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
    keys
}

fn assert_review_holds(app: &mut App, updates: &UpdateReceiver) {
    let returned = app.plan_view.clone().expect("returned review");
    for key in review_keys() {
        app.key(key);
        app.key(key);
        assert_eq!(app.plan_view.as_ref(), Some(&returned), "{key:?}");
        assert!(app.editor.is_none() && app.flow_editor.is_none(), "{key:?}");
        assert!(app.picker.is_none() && !app.native_focused(), "{key:?}");
    }
    assert_quiet(updates);
}

fn select_accept(app: &mut App) {
    for _ in 0..4 {
        let button = app.plan_view.as_ref().map(|plan| plan.button);
        if button == Some(BottomButton::Accept) {
            return;
        }
        press(app, KeyCode::BackTab);
    }
    panic!("Accept is not reachable");
}

#[test]
fn attention_jump_review_holds_after_the_stopped_panel_restarts() {
    for accept_selected in [false, true] {
        let (_fixture, mut app, updates) = Landings::sending();
        replay_proposed(&mut app);
        open_plan(&mut app);
        if accept_selected {
            select_accept(&mut app);
        }
        let target = Landings::orchestrator(&app);
        jump_by_f9(&mut app, &target);
        drain(&updates);
        press(&mut app, KeyCode::Char('1'));
        assert_sent_once(&updates);
        assert_review_holds(&mut app, &updates);

        press(&mut app, KeyCode::Down);
        let accept = if accept_selected {
            KeyCode::Enter
        } else {
            KeyCode::Char('1')
        };
        press(&mut app, accept);
        assert!(app.plan_view.is_none(), "selected: {accept_selected}");
        assert_sent_once(&updates);
    }
}

#[test]
fn attention_jump_a_repeated_arrow_does_not_end_the_hold() {
    let (_fixture, mut app, updates) = Landings::sending();
    replay_proposed(&mut app);
    let plan = open_plan(&mut app);
    deliver_events(&mut app, vec![approval_event(4, "req", "Run?")], Some(4));
    let target = Landings::approval(&app, "conv-a");
    jump_by_f9(&mut app, &target);
    press(&mut app, KeyCode::Down);
    drain(&updates);
    resolve(&mut app, 5, "req");
    for _ in 0..3 {
        press(&mut app, KeyCode::Down);
    }
    assert_eq!(app.plan_view, plan, "repeats are consumed");
    press(&mut app, KeyCode::Char('1'));
    assert_eq!(app.plan_view, plan, "still held");
    assert_quiet(&updates);
    press(&mut app, KeyCode::Down);
    assert_ne!(app.plan_view, plan, "a different move acts");
    press(&mut app, KeyCode::Char('1'));
    assert_sent_once(&updates);
}

#[test]
fn attention_jump_esc_closes_the_returned_review_also_as_a_repeat() {
    let (_fixture, mut app, updates) = Landings::sending();
    replay(&mut app, false);
    open_plan(&mut app);
    deliver_events(&mut app, vec![approval_event(4, "req", "Run?")], Some(4));
    let target = Landings::approval(&app, "conv-a");
    jump_by_f9(&mut app, &target);
    drain(&updates);
    press(&mut app, KeyCode::Esc);
    assert!(app.plan_view.is_some(), "dismissing ends the landing");
    press(&mut app, KeyCode::Esc);
    assert!(app.plan_view.is_none());
    assert_quiet(&updates);
}

fn draft(text: &str) -> Editor {
    Editor {
        diff_anchor: None,
        target: "worker:t1".into(),
        input: InputBuffer::with_text(text),
    }
}

/// Covers what `open` opens, returns it and keeps what was sent apart.
fn returned(open: impl FnOnce(&mut App)) -> (Landings, App, UpdateReceiver) {
    let (fixture, mut app, updates) = Landings::sending();
    replay_proposed(&mut app);
    app.plan_view = None;
    open(&mut app);
    cover_and_return(&mut app);
    drain(&updates);
    assert!(!app.open_overlays().is_empty(), "it comes back");
    (fixture, app, updates)
}

/// Repeats every key of `keys`; none may send anything.
fn press_twice(app: &mut App, updates: &UpdateReceiver, keys: &[KeyEvent]) {
    for key in keys {
        app.key(*key);
        app.key(*key);
    }
    assert_quiet(updates);
}

fn confirming_keys() -> Vec<KeyEvent> {
    let plain = |code| KeyEvent::new(code, KeyModifiers::NONE);
    let mut keys = vec![plain(KeyCode::Enter)];
    keys.extend("y1 ".chars().map(|c| plain(KeyCode::Char(c))));
    keys.push(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    keys.push(KeyEvent::new(KeyCode::Char('y'), KeyModifiers::CONTROL));
    keys
}

#[test]
fn attention_jump_returned_comment_editor_keeps_text_and_holds_sending() {
    let (_fixture, mut app, updates) = returned(|app| app.editor = Some(draft("text")));
    let commands = [
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL),
    ];
    press_twice(&mut app, &updates, &commands);
    press(&mut app, KeyCode::Char('y'));
    app.paste(" pasted");
    assert_eq!(app.editor.as_ref().unwrap().input.text, "texty pasted");
    press_twice(&mut app, &updates, &commands);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(app.editor.is_none(), "notice: {:?}", app.notice);
    assert_sent_once(&updates);
}

#[test]
fn attention_jump_returned_retirement_is_not_sent_or_discarded_before_a_move() {
    let (_fixture, mut app, updates) = returned(|app| app.open_flow_retire_task("t2"));
    let mut keys = confirming_keys();
    keys.push(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
    press_twice(&mut app, &updates, &keys);
    let form = app.flow_editor.as_ref().expect("Esc is held");
    assert!(!form.sending && !form.request_ai_review);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Enter);
    assert!(app.flow_editor.as_ref().unwrap().sending);
    assert_sent_once(&updates);
}

fn flow_text(app: &App) -> String {
    let form = app.flow_editor.as_ref().expect("flow editor");
    [&form.id_input, &form.title_input, &form.goal_input]
        .map(|input| input.text.as_str())
        .join("|")
}

#[test]
fn attention_jump_returned_flow_editor_keeps_typed_and_pasted_text() {
    let (_fixture, mut app, updates) = returned(|app| {
        app.flow_editor = Some(flow_editor::FlowEditor::add_dependent(&app.view, "t2"));
    });
    let before = flow_text(&app);
    press(&mut app, KeyCode::Char('y'));
    app.paste("pasted");
    let typed = flow_text(&app);
    assert!(typed.contains("ypasted"), "{before} -> {typed}");
    let commands = [
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL),
        KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
    ];
    press_twice(&mut app, &updates, &commands);
    let form = app.flow_editor.as_ref().expect("Esc is held");
    assert!(!form.sending && form.error.is_none());
    assert_eq!(flow_text(&app), typed);
    press(&mut app, KeyCode::Tab);
    app.paste("after the move");
    assert!(flow_text(&app).contains("after the move"), "still kept");
    press(&mut app, KeyCode::Enter);
    let form = app.flow_editor.as_ref().unwrap();
    assert!(form.sending || form.error.is_some(), "Enter acts again");
}

#[test]
fn attention_jump_returned_recovery_panel_runs_nothing_before_a_move() {
    let (_fixture, mut app, updates) = returned(|app| app.open_unblock(Some(ORCHESTRATOR.into())));
    press_twice(&mut app, &updates, &confirming_keys());
    assert!(app.unblock.is_some() && app.editor.is_none());
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Enter);
    assert!(app.unblock.is_none());
    assert_sent_once(&updates);
}

#[test]
fn attention_jump_returned_graph_filters_change_nothing_before_a_move() {
    let (_fixture, mut app, updates) = returned(|app| app.graph_filters = Some(Default::default()));
    let before = (app.relations, app.graph_scope.clone());
    let mut keys = confirming_keys();
    keys.push(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE));
    press_twice(&mut app, &updates, &keys);
    assert_eq!((app.relations, app.graph_scope.clone()), before);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char(' '));
    assert_ne!((app.relations, app.graph_scope.clone()), before);
}

fn consent_to_confirm() -> consent::RecoveryConsent {
    consent::RecoveryConsent {
        plan: "p1".into(),
        task: "t2".into(),
        status: "needs_user".into(),
        target: "project working tree".into(),
        base: "base123456".into(),
        result: "result123456".into(),
        token: "token".into(),
        require_all: false,
        files: vec![("src/a.rs".into(), true)],
        selected: 0,
        scroll: 0,
        confirming: true,
        error: None,
    }
}

#[test]
fn attention_jump_returned_consent_integrates_nothing_before_a_move() {
    let (_fixture, mut app, updates) =
        returned(|app| app.recovery_consent = Some(consent_to_confirm()));
    control(&mut app, 'y');
    assert_eq!(app.recovery_consent, Some(consent_to_confirm()));
    assert_quiet(&updates);
    press_twice(&mut app, &updates, &confirming_keys());
    assert_eq!(app.recovery_consent, Some(consent_to_confirm()));
    press(&mut app, KeyCode::Up);
    press(&mut app, KeyCode::Char('y'));
    assert_sent_once(&updates);
}

#[test]
fn attention_jump_returned_settings_hold_commands_and_keep_text() {
    let (_fixture, mut app, updates) = returned(|app| app.config_editor = Some(edited_settings()));
    let before = settings(&app);
    let mut commands = vec![KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)];
    commands.extend(
        "sndro"
            .chars()
            .map(|c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)),
    );
    press_twice(&mut app, &updates, &commands);
    assert_eq!(settings(&app), before);
    press(&mut app, KeyCode::Char('8'));
    app.paste("9");
    assert_ne!(settings(&app).3, before.3, "text is kept");
    press_twice(&mut app, &updates, &commands);
    press(&mut app, KeyCode::Backspace);
    press(&mut app, KeyCode::Backspace);
    assert_eq!(settings(&app).3, before.3);
    press(&mut app, KeyCode::Backspace);
    press(&mut app, KeyCode::Down);
    control(&mut app, 's');
    assert!(app.config_editor.as_ref().unwrap().pending);
    assert_sent_once(&updates);
}

#[test]
fn attention_jump_settings_over_a_review_each_need_their_own_move() {
    let (_fixture, mut app, updates) = returned(|app| {
        open_plan(app);
        app.config_editor = Some(edited_settings());
    });
    let plan = app.plan_view.clone();
    let selected = app.config_editor.as_ref().unwrap().selected;
    press(&mut app, KeyCode::Up);
    assert_ne!(app.config_editor.as_ref().unwrap().selected, selected);
    press(&mut app, KeyCode::Esc);
    assert!(!settings_visible(&app));
    press(&mut app, KeyCode::Char('1'));
    assert_eq!(app.plan_view, plan);
    assert_quiet(&updates);
    press(&mut app, KeyCode::Down);
    press(&mut app, KeyCode::Char('1'));
    assert_sent_once(&updates);
}

/// The cell where `needle` was last drawn.
fn cell_of(app: &mut App, needle: &str) -> (u16, u16) {
    let text = frame_text(app);
    let cells = text.chars().collect::<Vec<_>>();
    let rows = cells.chunks(120).map(|row| row.iter().collect::<String>());
    rows.enumerate()
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .find_map(|(row, line)| {
            let column = line[..line.rfind(needle)?].chars().count();
            Some((column as u16, row as u16))
        })
        .unwrap_or_else(|| panic!("{needle} is not drawn:\n{text}"))
}

fn mouse(app: &mut App, kind: MouseEventKind, (column, row): (u16, u16)) {
    app.mouse(event::MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    });
    frame_text(app);
}

fn click(app: &mut App, at: (u16, u16)) {
    mouse(app, MouseEventKind::Down(MouseButton::Left), at);
}

/// Covers what `open` opens, clicks where `needle` was drawn over the landing
/// and lets the overlay return under that cell.
fn returned_under_pointer(
    open: fn(&mut App),
    needle: &str,
) -> (Landings, App, UpdateReceiver, (u16, u16)) {
    let (fixture, mut app, updates) = Landings::sending();
    replay_proposed(&mut app);
    app.plan_view = None;
    open(&mut app);
    let at = cell_of(&mut app, needle);
    deliver_events(&mut app, vec![approval_event(4, "req", "Run?")], Some(4));
    let target = Landings::approval(&app, "conv-a");
    app.jump_to_attention(&target).unwrap();
    frame_text(&mut app);
    click(&mut app, at);
    resolve(&mut app, 5, "req");
    drain(&updates);
    frame_text(&mut app);
    (fixture, app, updates, at)
}

fn open_review(app: &mut App) {
    open_plan(app);
}

#[test]
fn attention_jump_repeated_clicks_under_a_returned_review_do_nothing() {
    let (_fixture, mut app, updates, accept) = returned_under_pointer(open_review, "accept");
    let plan = app.plan_view.clone().expect("returned review");
    for _ in 0..3 {
        click(&mut app, accept);
    }
    assert!(app.plan_view.is_some() && app.editor.is_none());
    assert_eq!(app.plan_view.as_ref().unwrap().cursor, plan.cursor);
    assert_quiet(&updates);
    let reject = cell_of(&mut app, "reject");
    click(&mut app, reject);
    assert!(app.editor.is_none(), "the first click only selects");
    click(&mut app, accept);
    assert!(app.plan_view.is_none());
    assert_sent_once(&updates);
}

#[test]
fn attention_jump_first_click_on_accept_only_selects() {
    let (_fixture, mut app, updates) = held_review();
    let accept = cell_of(&mut app, "accept");
    click(&mut app, accept);
    assert!(app.plan_view.is_some());
    assert_quiet(&updates);
    click(&mut app, accept);
    assert!(app.plan_view.is_none());
    assert_sent_once(&updates);
}

#[test]
fn attention_jump_scrolling_movement_and_releases_keep_the_hold() {
    let (_fixture, mut app, updates) = held_review();
    let hint = cell_of(&mut app, "Esc close");
    click(&mut app, hint);
    for kind in [
        MouseEventKind::ScrollDown,
        MouseEventKind::ScrollUp,
        MouseEventKind::Moved,
        MouseEventKind::Up(MouseButton::Left),
    ] {
        mouse(&mut app, kind, (10, 10));
    }
    app.key(KeyEvent::new_with_kind(
        KeyCode::Down,
        KeyModifiers::NONE,
        event::KeyEventKind::Release,
    ));
    press(&mut app, KeyCode::Char('1'));
    assert!(app.plan_view.is_some(), "still held");
    assert_quiet(&updates);
}

#[test]
fn attention_jump_first_click_on_a_returned_filter_row_only_selects() {
    let open = |app: &mut App| app.graph_filters = Some(Default::default());
    let (_fixture, mut app, updates, row) = returned_under_pointer(open, "[");
    let before = (app.relations, app.graph_scope.clone());
    for _ in 0..3 {
        click(&mut app, row);
    }
    assert_eq!((app.relations, app.graph_scope.clone()), before);
    let other = (row.0, row.1 - 1);
    click(&mut app, other);
    assert_eq!((app.relations, app.graph_scope.clone()), before);
    click(&mut app, other);
    assert_ne!((app.relations, app.graph_scope.clone()), before);
    assert_quiet(&updates);
}

#[test]
fn attention_jump_first_click_on_a_returned_recovery_choice_only_selects() {
    let open = |app: &mut App| app.open_unblock(Some(ORCHESTRATOR.into()));
    let (_fixture, mut app, updates, choice) = returned_under_pointer(open, "Restart");
    for _ in 0..3 {
        click(&mut app, choice);
    }
    assert!(app.unblock.is_some());
    assert_quiet(&updates);
    click(&mut app, (0, 0));
    click(&mut app, choice);
    assert!(app.unblock.is_some());
    assert_quiet(&updates);
    click(&mut app, choice);
    assert!(app.unblock.is_none());
    assert_sent_once(&updates);
}

#[test]
fn attention_jump_click_that_closes_filters_is_spent_for_the_review_below() {
    let mut accept = (0, 0);
    let (_fixture, mut app, updates) = returned(|app| {
        open_plan(app);
        accept = cell_of(app, "accept");
        app.graph_filters = Some(Default::default());
    });
    press(&mut app, KeyCode::Up);
    frame_text(&mut app);
    for _ in 0..3 {
        click(&mut app, accept);
    }
    assert!(app.graph_filters.is_none(), "the first click closes them");
    assert!(app.plan_view.is_some() && app.editor.is_none());
    assert_quiet(&updates);
}

#[test]
fn attention_jump_reopened_review_accepts_with_its_first_key() {
    let (_fixture, mut app, updates) = held_review();
    press(&mut app, KeyCode::Esc);
    press(&mut app, KeyCode::Char('p'));
    drain(&updates);
    press(&mut app, KeyCode::Char('1'));
    assert!(app.plan_view.is_none(), "notice: {:?}", app.notice);
    assert_sent_once(&updates);
}

#[test]
fn attention_jump_review_shown_after_a_session_switch_is_not_held() {
    let (_fixture, mut app, updates) = held_review();
    app.open("conv-c".into());
    app.open("conv-a".into());
    replay_proposed(&mut app);
    drain(&updates);
    assert!(app.plan_view.is_some());
    press(&mut app, KeyCode::Char('1'));
    assert!(app.plan_view.is_none(), "notice: {:?}", app.notice);
    assert_sent_once(&updates);
}

#[test]
fn attention_jump_leaves_a_decision_arriving_normally_one_enter_away() {
    let (_fixture, mut app, updates) = held_review();
    press(&mut app, KeyCode::Esc);
    deliver_events(&mut app, vec![approval_event(6, "new", "Again?")], Some(6));
    drain(&updates);
    press(&mut app, KeyCode::Enter);
    let Update::ApprovalResult { request, .. } = dispatched(&updates) else {
        panic!("expected the new approval to be answered");
    };
    assert_eq!(request, "new");
}

/// An overlay, what its usual texts offer and what none may say while held.
struct Shown {
    name: &'static str,
    open: fn(&mut App),
    usual: &'static str,
    offers: &'static [&'static str],
}

const SHOWN_OVERLAYS: [Shown; 8] = [
    Shown {
        name: "plan review",
        open: open_review,
        usual: "Tab action",
        offers: &[
            "a accept",
            "x reject",
            "Tab action",
            "[M]",
            "(b)",
            "? help",
            "Enter",
        ],
    },
    Shown {
        name: "comment editor",
        open: |app| app.editor = Some(draft("text")),
        usual: "Enter send",
        offers: &["Enter send", "Ctrl+S"],
    },
    Shown {
        name: "retirement",
        open: |app| app.open_flow_retire_task("t2"),
        usual: "Enter confirm",
        offers: &[
            "Enter confirm",
            "Ctrl+S",
            "Space immediate",
            "(Space)",
            "Esc cancel",
        ],
    },
    Shown {
        name: "flow editor",
        open: |app| app.flow_editor = Some(flow_editor::FlowEditor::add_dependent(&app.view, "t2")),
        usual: "Ctrl+S save",
        offers: &["Enter/Ctrl+S", "Ctrl+S save", "(Space)", "Esc close"],
    },
    Shown {
        name: "graph filters",
        open: |app| app.graph_filters = Some(Default::default()),
        usual: "space toggle",
        offers: &["space toggle", "1-4 relations", "r reset"],
    },
    Shown {
        name: "recovery consent",
        open: |app| app.recovery_consent = Some(consent_to_confirm()),
        usual: "Enter integrates",
        offers: &["Enter integrates", "Enter review"],
    },
    Shown {
        name: "recovery panel",
        open: |app| app.open_unblock(Some(ORCHESTRATOR.into())),
        usual: "Enter",
        offers: &["Enter or", "1-9", "1. "],
    },
    Shown {
        name: "settings",
        open: |app| app.config_editor = Some(edited_settings()),
        usual: "Ctrl+S save",
        offers: &["Enter", "Ctrl+S", "Ctrl+R", "Ctrl+O", "Ctrl+N"],
    },
];

fn text_at(app: &mut App, width: u16, height: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    terminal_text(&terminal)
}

fn assert_names_the_move(shown: &Shown) {
    let theme = Theme::from_env();
    let (_fixture, mut app, _updates) = returned(shown.open);
    let name = shown.name;
    for (width, height, movement) in [(120, 40, "↑/↓ first"), (12, 5, "↑/↓")] {
        let text = text_at(&mut app, width, height);
        let movement = theme.chrome(movement);
        assert!(text.contains(&movement), "{name} {width}x{height}:\n{text}");
        for offer in shown.offers {
            let offer = theme.chrome(offer);
            assert!(
                !text.contains(&offer),
                "{name} {width}x{height}: {offer}\n{text}"
            );
        }
    }
    press(&mut app, KeyCode::Up);
    let text = text_at(&mut app, 120, 40);
    assert!(text.contains(shown.usual), "{name}:\n{text}");
    assert!(
        !text.contains(&theme.chrome("↑/↓ first")),
        "{name}:\n{text}"
    );
}

/// The character set comes from the environment, so each one runs in a process
/// of its own.
#[test]
fn attention_jump_held_overlays_name_the_move_instead_of_keys() {
    const CHILD: &str = "ANTISLOP_TEST_HELD_HINTS";
    if env::var_os(CHILD).is_some() {
        SHOWN_OVERLAYS.iter().for_each(assert_names_the_move);
        return;
    }
    let name = thread::current().name().unwrap().to_owned();
    for ascii in ["", "1"] {
        let output = process::Command::new(env::current_exe().unwrap())
            .args(["--exact", &name])
            .env(CHILD, "1")
            .env("LC_ALL", "en_US.UTF-8")
            .env("ANTISLOP_ASCII", ascii)
            .output()
            .unwrap();
        let report = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "ascii={ascii}\n{report}");
        assert!(report.contains("1 passed"), "{report}");
    }
}
