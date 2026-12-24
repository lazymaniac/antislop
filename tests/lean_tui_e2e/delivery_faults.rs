//! Composer delivery faults and a real daemon restart against the live
//! frontend.
//!
//! Original case `UI-ED-006` (send failure, lost ACK retry idempotency and
//! late reply draft safety), variant `lost-ack-session-switch`: the fault
//! relay from `faults.rs` drops one send reply after the real daemon
//! committed it, then holds a later reply across an A→B→A conversation
//! switch with a newer draft, a duplicate submit while the send is pending,
//! and the late acknowledgement.
//!
//! Original case `UI-MO-004` (daemon restart/disconnect mid-session with
//! zero draft loss), variant `killed-mid-work`: the owned direct-daemon
//! fixture works on its owned provider while the frontend holds open
//! composer and comment drafts, the daemon is SIGKILLed as a crash would,
//! the frontend's raw transport diagnostic is observed, the same owned state
//! is served again, the interrupted turn is recovered and the hold policy
//! keeps continuation on manual controls.
//!
//! Every acceptance action drives the Cargo-built `antislop chat` on its
//! controlling PTY; durable effects are checked independently against the
//! owned store.

use crate::faults::{
    Phase, Relay, SEND_KEY, attach, is_request, is_upstream, send_from, send_from_composer,
};
use crate::support::{Fixture, Foreground, Keyboard, cases};
use antislop::lean::daemon::{self, Client, ControlRequest, Request};
use serde_json::json;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CTRL_O: &[u8] = b"\x0f";
const CTRL_T: &[u8] = b"\x14";
const F6: &[u8] = b"\x1b[17~";
const DROPPED_TEXT: &str = "hello world";
const HELD_TEXT: &str = "second send under a late ack";
const B_DRAFT: &str = "B draft 👩‍💻 kept exactly";
const A_DRAFT: &str = "A newer draft café e\u{301} intact";
const WORK_TEXT: &str = "restart probe work";
const COMPOSER_DRAFT: &str = "composer draft 👩‍💻 e\u{301} retained";
const COMMENT_DRAFT: &str = "comment draft ☕ retained";
const PLAN_TITLE: &str = "Restart fixture task";
const PLAN_DOCUMENT: &str = "# Restart fixture plan witness";
const EDITOR_MARKER: &str = "Enter send · Alt+Enter newline · Esc cancel";
const FOCUSED_COMPOSER: &str = "ctrl r recipient";

cases! {
    ui_ed_006_lost_ack_session_switch => ("UI-ED-006", "lost-ack-session-switch", lost_ack_session_switch);
    ui_mo_004_killed_mid_work => ("UI-MO-004", "killed-mid-work", killed_mid_work);
    ui_mo_005_force_stop_space_continues_only_selected_conversation => ("UI-MO-005", "force-stop-space-continues-only-selected-conversation", force_stop_space_continues_only_selected_conversation);
}

/// UI-ED-006 `lost-ack-session-switch`: one frontend serves two owned
/// conversations. A dropped send reply surfaces the raw error and restores
/// the draft; the TUI retry reuses the same operation identity and the
/// committed message is never duplicated. A later send reply is held across
/// an A→B→A switch with a newer draft and a duplicate submit while pending;
/// releasing the late reply preserves both drafts exactly and mutates
/// nothing twice.
fn lost_ack_session_switch() {
    let second = Arc::new(Mutex::new(None::<(String, String)>));
    let mut fixture = Fixture::configured(
        {
            let second = Arc::clone(&second);
            move |_, project| {
                *second.lock().unwrap() =
                    Some((project.to_string_lossy().into_owned(), String::new()));
            }
        },
        {
            let second = Arc::clone(&second);
            move |store, _| {
                let (project, _) = second.lock().unwrap().clone().unwrap();
                let conversation = store.create_conversation(&project).unwrap();
                *second.lock().unwrap() = Some((project, conversation.id));
            }
        },
    );
    let (_second_project, second_id) = second.lock().unwrap().clone().unwrap();
    assert_ne!(second_id, fixture.conversation);

    let mut relay = Relay::install(&fixture.state);
    let mut tui = attach(&mut fixture);
    let client = relay.wait_clients(1).remove(0);
    focus_composer(&mut tui);

    // A dropped send reply after the daemon committed: raw error, restored
    // draft, and an idempotent retry from the TUI.
    relay.drop_next(send_from(&client));
    let mark = relay.mark();
    send_from_composer(&mut tui, DROPPED_TEXT);
    let dropped = relay.wait_from(mark, "the dropped send reply", |observation| {
        observation.phase == Phase::Dropped && observation.op == "send"
    });
    assert_eq!(dropped.client.as_deref(), Some(client.as_str()));
    assert_eq!(
        fixture.sent_count(DROPPED_TEXT),
        1,
        "the daemon must commit the message before the relay drops its reply"
    );
    tui.wait_text("(draft restored)");
    let notice = line_containing(&tui, "(draft restored)");
    assert!(
        notice.trim_start().starts_with('✗'),
        "the raw error must lead the restored-draft notice: {notice:?}"
    );
    assert_eq!(
        fixture.sent_count(DROPPED_TEXT),
        1,
        "the lost reply must not roll back the committed message"
    );

    // Retry from the TUI: the same restored draft goes out under the same
    // operation identity and counts exactly one durable message.
    let retry_mark = relay.mark();
    tui.key(SEND_KEY);
    let retried = relay.wait_from(
        retry_mark,
        "the retried send request",
        is_request("send", &client),
    );
    let operations = send_request_operations(&relay, &client);
    let operation = retried
        .request
        .as_ref()
        .and_then(|request| {
            request["request"]["operation_id"]
                .as_str()
                .map(str::to_owned)
        })
        .expect("the retry carries an operation id");
    assert_eq!(
        operations,
        vec![operation.clone(), operation.clone()],
        "exactly the dropped send and its retry share one operation identity"
    );
    relay.wait_from(
        retry_mark,
        "the retried send acknowledgement",
        is_upstream("send", &client),
    );
    assert_eq!(
        fixture.sent_count(DROPPED_TEXT),
        1,
        "the idempotent retry must not duplicate the committed message"
    );

    // Hold the next reply after its commit, then cross A→B→A with newer
    // drafts while the send is still pending.
    relay.hold_next(send_from(&client));
    let hold_mark = relay.mark();
    leave_workbench(&mut tui);
    focus_composer(&mut tui);
    send_from_composer(&mut tui, HELD_TEXT);
    relay.wait_from(hold_mark, "the held send reply", |observation| {
        observation.phase == Phase::Held && observation.op == "send"
    });
    assert_eq!(
        fixture.sent_count(HELD_TEXT),
        1,
        "the held send must be committed upstream while its reply is held"
    );

    switch_conversation(&mut tui, &second_id[..8]);
    tui.wait_for("conversation B active", |display| {
        display.find("No messages yet.").is_some()
    });
    focus_composer(&mut tui);
    type_text(&mut tui, B_DRAFT);
    tui.wait_text(B_DRAFT);

    switch_conversation(&mut tui, DROPPED_TEXT);
    // The returned transcript keeps the newest messages in view; the held
    // send is the newest durable evidence that session A is active.
    tui.wait_text(HELD_TEXT);
    focus_composer(&mut tui);
    type_text(&mut tui, A_DRAFT);
    tui.wait_text(A_DRAFT);

    // A duplicate submit while the send is in flight is rejected locally.
    tui.key(SEND_KEY);
    tui.wait_text("Sending in progress; draft preserved.");
    tui.pump_for(Duration::from_millis(500));
    assert_eq!(
        send_request_operations(&relay, &client).len(),
        3,
        "the duplicate submit must never reach the daemon: {:#?}",
        relay.snapshot()
    );
    tui.wait_text(A_DRAFT);

    // Release the late reply: it completes the send without touching either
    // draft, and no message mutates twice.
    assert!(
        tui.display.find("(draft restored)").is_none(),
        "no restore notice may linger before the release"
    );
    relay.release();
    relay.wait_from(hold_mark, "the released send reply", |observation| {
        observation.phase == Phase::Released
    });
    tui.pump_for(Duration::from_secs(2));
    tui.wait_text(A_DRAFT);
    assert!(
        tui.display.find("(draft restored)").is_none(),
        "the late acknowledgement must not restore or error: {}",
        tui.display.text()
    );
    assert_eq!(fixture.sent_count(DROPPED_TEXT), 1);
    assert_eq!(fixture.sent_count(HELD_TEXT), 1);
    let operations = send_request_operations(&relay, &client);
    assert_eq!(operations.len(), 3);
    assert_ne!(
        operations[0], operations[2],
        "the held send is a distinct operation: {operations:?}"
    );
    assert_eq!(operations[0], operations[1]);

    // Both drafts survive the late reply exactly: A keeps its newer draft
    // and B keeps its own, with nothing added to B.
    switch_conversation(&mut tui, &second_id[..8]);
    // The restored surface leaves the composer unfocused, where the dock
    // shows its placeholder; focusing it must reveal the exact draft.
    focus_composer(&mut tui);
    tui.wait_text(B_DRAFT);
    assert_eq!(messages_containing(&fixture, &second_id, B_DRAFT), 0);
    assert_eq!(
        messages_containing(&fixture, &second_id, HELD_TEXT),
        0,
        "session B must never receive session A's message"
    );

    drop(tui);
    relay.stop();
    fixture.stop();
    eprintln!(
        "lost-ack-session-switch: retry correlated by {operation}; both drafts exact after the late reply"
    );
}

/// UI-MO-004 `killed-mid-work`: the owned daemon is SIGKILLed while an
/// in-flight turn works on the owned provider and the frontend holds open
/// composer and comment drafts. The frontend surfaces the raw transport
/// diagnostic, restarts on the same owned state, the interrupted turn is
/// marked and the restart hold keeps continuation on the manual F6 control,
/// which resumes the interrupted work exactly once.
fn killed_mid_work() {
    let release = Arc::new(Mutex::new(None::<std::path::PathBuf>));
    let mut fixture = Fixture::configured(
        {
            let release = Arc::clone(&release);
            move |root, _| {
                // Replace the instant fixture provider with one that keeps
                // the in-flight turn working until the test releases it.
                let marker = root.join("release-work");
                std::fs::write(
                    root.join("provider"),
                    format!(
                        "#!/usr/bin/env python3\nimport json, os, time\nroot = os.path.dirname(os.path.abspath(__file__))\nrelease = {:?}\ncounter = os.path.join(root, \"provider-runs\")\nruns = int(open(counter).read() or \"0\") if os.path.exists(counter) else 0\nopen(counter, \"w\").write(str(runs + 1))\nif runs == 0:\n    # The killed daemon's in-flight provider: it works until released,\n    # then exits so the owned fixture reaps it.\n    while not os.path.exists(release):\n        time.sleep(0.1)\n    print(json.dumps({{\"type\":\"item.completed\",\"item\":{{\"type\":\"agent_message\",\"text\":\"Foreground provider fixture.\"}}}}), flush=True)\nelse:\n    # The continued turn's provider keeps the resumed turn in flight.\n    while True:\n        time.sleep(0.1)\n",
                        marker
                    ),
                )
                .unwrap();
                *release.lock().unwrap() = Some(marker);
            }
        },
        seed_plan,
    );
    let marker = release.lock().unwrap().clone().unwrap();

    let mut tui = fixture.foreground(140, 45, Keyboard::Enhanced);
    tui.wait_text(PLAN_TITLE);
    if tui.display.find("Description (v)").is_some() {
        // A proposed plan opens the Plan View first; back out to the
        // conversation surface before driving the composer.
        tui.key(b"\x1b");
        tui.wait_for("the Plan View closed", |display| {
            display.find("Description (v)").is_none()
        });
    }
    tui.wait_text("ctrl k");

    // Real work: an in-flight turn runs on the owned provider.
    focus_composer(&mut tui);
    send_from_composer(&mut tui, WORK_TEXT);
    crate::common::wait_until("the owned provider started its turn", || {
        fixture.provider_started() && running_turns(&fixture) >= 1
    });
    leave_workbench(&mut tui);

    // The composer draft, then the comment editor with its own draft, stay
    // open across the kill.
    focus_composer(&mut tui);
    type_text(&mut tui, COMPOSER_DRAFT);
    tui.wait_text(COMPOSER_DRAFT);
    // Escape leaves the composer keeping the draft; the graph surface's `c`
    // opens the comment editor over the selected work.
    tui.key(b"\x1b");
    tui.pump_for(Duration::from_millis(300));
    tui.key(b"c");
    tui.wait_text(EDITOR_MARKER);
    tui.paste(COMMENT_DRAFT);
    tui.wait_text(COMMENT_DRAFT);
    // Escape retains the comment draft (reopening restores it exactly) and
    // leaves the composer status line visible for the transport diagnostic.
    tui.key(b"\x1b");
    tui.wait_for("the comment editor closed with its draft", |display| {
        display.find(EDITOR_MARKER).is_none()
    });
    // The transport diagnostic surfaces on the focused composer's status row.
    focus_composer(&mut tui);

    // Kill the owned daemon as a crash would, with the socket path blocked
    // so no restarted daemon can rebind before the diagnostic is observed.
    let pid = Client::at(&fixture.state)
        .call(&Request::Control(ControlRequest::Identity))
        .unwrap()["pid"]
        .as_i64()
        .expect("daemon pid") as libc::pid_t;
    let socket = daemon::socket(&fixture.state);
    std::fs::remove_file(&socket).unwrap();
    std::fs::create_dir(&socket).unwrap();
    // SAFETY: kills the test's own daemon, as a crash would.
    unsafe { libc::kill(pid, libc::SIGKILL) };

    // The event-following request fails against the dead daemon and the
    // restart cannot bind, so the frontend surfaces the raw diagnostic.
    tui.wait_text("daemon is not responding");
    tui.pump_for(Duration::from_millis(500));
    tui.wait_text(COMPOSER_DRAFT);

    // Unblock the endpoint: the frontend restarts the daemon on the same
    // owned state and replays the recovery.
    std::fs::remove_dir(&socket).unwrap();

    // The interrupted turn is visible as soon as the replay lands, and the
    // durable store agrees.
    tui.wait_text("interrupted: the daemon");
    tui.pump_for(Duration::from_millis(500));
    assert_eq!(
        turn_statuses(&fixture),
        vec![("interrupted".to_owned(), 1)],
        "the killed daemon's in-flight turn must be marked interrupted"
    );

    // The restart hold policy is stated in the conversation transcript.
    // Escape first: from the composer Ctrl+T cycles the delivery mode.
    tui.key(b"\x1b");
    tui.pump_for(Duration::from_millis(300));
    tui.key(CTRL_T);
    tui.wait_text("SESSION TASKS");
    tui.key(b"3");
    tui.wait_text("paused: new steps wait");
    tui.wait_text("the daemon restarted while this session");
    // The hold policy never auto-continues: no second turn runs by itself.
    tui.pump_for(Duration::from_secs(2));
    assert_eq!(turn_statuses(&fixture).len(), 1);
    go_graph(&mut tui);

    // Both drafts survive the interruption: the composer draft never moved
    // and the retained comment draft returns when its editor reopens.
    focus_composer(&mut tui);
    tui.wait_text(COMPOSER_DRAFT);
    tui.key(b"\x1b");
    tui.pump_for(Duration::from_millis(300));
    tui.key(b"c");
    tui.wait_text(EDITOR_MARKER);
    tui.wait_text(COMMENT_DRAFT);
    tui.key(b"\x1b");
    tui.wait_for("the comment editor closed again", |display| {
        display.find(EDITOR_MARKER).is_none()
    });

    // Manual continuation: F6 continues the held session and the interrupted
    // work runs again on a fresh provider launch.
    std::fs::write(&marker, b"release").unwrap();
    tui.key(F6);
    crate::common::wait_until("the continued turn never ran again", || {
        let statuses = turn_statuses(&fixture);
        statuses.len() >= 2
            && statuses.contains(&("interrupted".to_owned(), 1))
            && fixture.provider_pids().len() >= 2
    });
    let statuses = turn_statuses(&fixture);
    assert_eq!(
        statuses.len(),
        2,
        "exactly one interrupted and one continued turn: {statuses:?}"
    );
    assert!(
        statuses.contains(&("running".to_owned(), 1)),
        "the continued turn works in flight: {statuses:?}"
    );

    drop(tui);
    fixture.stop();
    eprintln!("killed-mid-work: interrupted turn recovered and continued by manual control");
}

fn seed_plan(store: &antislop::lean::store::Store, conversation: &str) {
    let spec = json!({
        "id": "restart-fixture", "title": PLAN_TITLE,
        "goal": "Check the daemon restart", "kind": "analysis", "change_kind": "none",
    });
    let tasks = store
        .add_plan(conversation, std::slice::from_ref(&spec))
        .unwrap();
    let plan = &tasks[0].plan_id;
    store
        .append_event(
            conversation,
            None,
            Some(plan),
            "plan_proposed",
            &json!({"plan": plan, "document": PLAN_DOCUMENT, "tasks": [spec]}),
        )
        .unwrap();
}

/// Open the conversation picker, narrow it to one session with a query the
/// session's picker row carries and open it. The composer keeps Ctrl+O for
/// text editing, so the surface is defocused with Escape before the global
/// shortcut claims it.
fn switch_conversation(tui: &mut Foreground, query: &str) {
    tui.key(b"\x1b");
    tui.pump_for(Duration::from_millis(300));
    tui.key(CTRL_O);
    tui.wait_text("switch conversation");
    for byte in query.bytes() {
        tui.key(&[byte]);
    }
    tui.key(b"\r");
    tui.wait_for("the conversation picker closed", |display| {
        display.find("switch conversation").is_none()
    });
}

fn send_request_operations(relay: &Relay, client: &str) -> Vec<String> {
    relay
        .snapshot()
        .iter()
        .filter(|observation| {
            observation.phase == Phase::Request
                && observation.op == "send"
                && observation.client.as_deref() == Some(client)
        })
        .map(|observation| {
            observation
                .request
                .as_ref()
                .and_then(|request| {
                    request["request"]["operation_id"]
                        .as_str()
                        .map(str::to_owned)
                })
                .expect("every send request carries an operation id")
        })
        .collect()
}

/// The visible row that contains the needle, as its exact cell text.
fn line_containing(tui: &Foreground, needle: &str) -> String {
    let (x, y) = tui
        .display
        .find(needle)
        .unwrap_or_else(|| panic!("no visible row contains {needle:?}"));
    tui.display
        .cells()
        .into_iter()
        .filter(|cell| cell.y == y as usize && cell.x <= x as usize + needle.len())
        .fold(String::new(), |mut line, cell| {
            line.push_str(&cell.text);
            line
        })
}

fn messages_containing(fixture: &Fixture, conversation: &str, needle: &str) -> usize {
    let db = fixture.db();
    let content = antislop::lean::content::Content::new(&fixture.state.join("core.db"));
    let mut statement = db
        .prepare("SELECT text FROM messages WHERE conversation_id=?1")
        .unwrap();
    statement
        .query_map([conversation], |row| content.sql_text(row, 0))
        .unwrap()
        .map(Result::unwrap)
        .filter(|message| message.contains(needle))
        .count()
}

fn query_rows(fixture: &Fixture, sql: &str) -> Vec<(String, i64)> {
    let db = fixture.db();
    db.prepare(sql)
        .unwrap()
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .filter(|(_, count)| *count > 0)
        .collect()
}

fn running_turns(fixture: &Fixture) -> i64 {
    query_rows(
        fixture,
        "SELECT status, count(*) FROM turns GROUP BY status",
    )
    .into_iter()
    .find(|(status, _)| status == "running")
    .map_or(0, |(_, count)| count)
}

fn turn_statuses(fixture: &Fixture) -> Vec<(String, i64)> {
    let mut statuses = query_rows(
        fixture,
        "SELECT status, count(*) FROM turns GROUP BY status",
    );
    statuses.sort();
    statuses
}

/// Click the composer hint until the frame proves the composer took focus:
/// the focused composer keybar carries the recipient shortcut, the unfocused
/// surface carries the `ctrl k` hint instead.
fn focus_composer(tui: &mut Foreground) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if tui.display.find(FOCUSED_COMPOSER).is_some() {
            return;
        }
        let (x, y) = tui.wait_text("ctrl k");
        tui.click(x, y);
        tui.pump_for(Duration::from_millis(200));
    }
    tui.wait_text(FOCUSED_COMPOSER);
}

/// Type text as key bytes: the composer takes keyboard input on every
/// surface, without the paste-owner gating a bracketed paste needs.
fn type_text(tui: &mut Foreground, text: &str) {
    tui.key(text.as_bytes());
}

/// A successful send opens the session workbench; Escape back to the
/// ordinary conversation surface keeps the remaining delivery actions on
/// the chat composer they are specified for.
fn leave_workbench(tui: &mut Foreground) {
    tui.wait_for("the successful send opened its session view", |display| {
        display.find("SESSION TASKS").is_some()
    });
    for _ in 0..3 {
        if tui.display.find("SESSION TASKS").is_none() {
            return;
        }
        tui.key(b"\x1b");
        tui.pump_for(Duration::from_millis(300));
    }
    tui.wait_for("the session workbench closed", |display| {
        display.find("SESSION TASKS").is_none()
    });
}

/// Escape back from the session workbench to the conversation graph.
fn go_graph(tui: &mut Foreground) {
    for _ in 0..4 {
        if tui.display.find("SESSION TASKS").is_none() {
            return;
        }
        tui.key(b"\x1b");
        tui.pump_for(Duration::from_millis(300));
    }
    tui.wait_for("the session workbench closed", |display| {
        display.find("SESSION TASKS").is_none()
    });
}

fn force_stop_space_continues_only_selected_conversation() {
    let other_conversation = Arc::new(Mutex::new(None::<String>));
    let launches_path = Arc::new(Mutex::new(None::<PathBuf>));
    let hold_path = Arc::new(Mutex::new(None::<PathBuf>));
    let entered_path = Arc::new(Mutex::new(None::<PathBuf>));

    let mut fixture = Fixture::configured(
        {
            let launches_path = Arc::clone(&launches_path);
            let hold_path = Arc::clone(&hold_path);
            let entered_path = Arc::clone(&entered_path);
            move |root, _| {
                let launches = root.join("launches.jsonl");
                let hold = root.join("hold");
                let entered = root.join("entered");
                std::fs::write(
                    root.join("provider"),
                    format!(
                        r#"#!/usr/bin/env python3
import json, os, sys, time
launches = {launches:?}
hold = {hold:?}
entered = {entered:?}
argv = sys.argv[1:]
prompt = argv[-1] if argv else ""
with open(launches, "a") as fh:
    fh.write(json.dumps({{"argv": argv, "prompt": prompt}}) + "\n")
    fh.flush()
if os.path.exists(hold):
    open(entered, "w").write("entered\n")
    while os.path.exists(hold):
        time.sleep(0.01)
tid = "E2E-S2" if "resume" not in argv and os.path.exists(launches) and len(open(launches).readlines()) > 1 else "E2E-S1"
print(json.dumps({{"type": "thread.started", "thread_id": tid}}), flush=True)
print(json.dumps({{"type": "item.completed", "item": {{"type": "agent_message", "text": "e2e-ok"}}}}), flush=True)
print(json.dumps({{"type": "turn.completed", "usage": {{"input_tokens": 1, "output_tokens": 1}}}}), flush=True)
"#,
                        launches = launches.to_string_lossy(),
                        hold = hold.to_string_lossy(),
                        entered = entered.to_string_lossy(),
                    ),
                )
                .unwrap();
                crate::common::interactive(&root.join("provider"));
                *launches_path.lock().unwrap() = Some(launches);
                *hold_path.lock().unwrap() = Some(hold);
                *entered_path.lock().unwrap() = Some(entered);
            }
        },
        {
            let other_conversation = Arc::clone(&other_conversation);
            move |store, conversation| {
                let project = store.conversation(conversation).unwrap().project;
                let other = store.create_conversation(&project).unwrap().id;
                let msg = store
                    .add_message(&other, "user", "other-paused-work")
                    .unwrap();
                let turn = store
                    .start_turn(&other, "orchestrator", "codex", msg.seq, None)
                    .unwrap();
                store.set_session(&turn.id, "OTHER-S1").unwrap();
                store.set_paused(&other, true).unwrap();
                *other_conversation.lock().unwrap() = Some(other);
            }
        },
    );

    let other = other_conversation.lock().unwrap().clone().unwrap();
    let launches_file = launches_path.lock().unwrap().clone().unwrap();
    let hold_file = hold_path.lock().unwrap().clone().unwrap();
    let entered_file = entered_path.lock().unwrap().clone().unwrap();

    let read_launches = || -> Vec<serde_json::Value> {
        match std::fs::read_to_string(&launches_file) {
            Ok(text) => text
                .lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| serde_json::from_str(line).unwrap())
                .collect(),
            Err(_) => Vec::new(),
        }
    };
    let conversation_paused = |fixture: &Fixture, id: &str| -> bool {
        fixture
            .db()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pauses WHERE conversation_id=?1)",
                [id],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
            != 0
    };
    let conversation_turns = |fixture: &Fixture, id: &str| -> Vec<(String, Option<String>)> {
        let db = fixture.db();
        let mut statement = db
            .prepare("SELECT status, session_id FROM turns WHERE conversation_id=?1 ORDER BY rowid")
            .unwrap();
        statement
            .query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };

    // Turn 1 completes normally on the selected conversation so E2E-S1 is saved
    // and retained history exists.
    let mut tui = fixture.foreground(140, 45, Keyboard::Enhanced);
    tui.wait_text("ctrl k");
    focus_composer(&mut tui);
    send_from_composer(&mut tui, "first-retained-e2e");
    crate::common::wait_until("first turn did not complete", || {
        conversation_turns(&fixture, &fixture.conversation)
            .iter()
            .any(|(status, session)| status == "done" && session.as_deref() == Some("E2E-S1"))
    });
    leave_workbench(&mut tui);

    // Turn 2 enters the active barrier with E2E-S1 bound, then daemon force-stops and restarts.
    std::fs::write(&hold_file, "hold-1").unwrap();
    focus_composer(&mut tui);
    send_from_composer(&mut tui, "second-compatible-e2e");
    crate::common::wait_until("second turn did not reach barrier", || {
        entered_file.exists()
    });
    drop(tui);

    fixture.restart_daemon();
    let _ = std::fs::remove_file(fixture.state.join("stopped"));
    let _ = std::fs::remove_file(&hold_file);
    let _ = std::fs::remove_file(&entered_file);

    // Before Space: selected conversation is held/paused, other conversation stays paused,
    // and no new provider launch happens.
    let launches_before_space = read_launches().len();
    let mut tui = fixture.foreground(140, 45, Keyboard::Enhanced);
    tui.wait_text("ctrl k");
    tui.pump_for(Duration::from_millis(800));
    assert!(conversation_paused(&fixture, &fixture.conversation));
    assert!(conversation_paused(&fixture, &other));
    assert_eq!(read_launches().len(), launches_before_space);

    // Press actual Space on the graph surface to continue ONLY the selected conversation.
    tui.key(b" ");
    crate::common::wait_until("Space did not continue compatible interrupted turn", || {
        let turns = conversation_turns(&fixture, &fixture.conversation);
        turns.len() == 3 && turns[2].0 == "done"
    });
    let launches_after_compatible = read_launches();
    assert_eq!(launches_after_compatible.len(), launches_before_space + 1);
    let compat_argv: Vec<String> =
        serde_json::from_value(launches_after_compatible.last().unwrap()["argv"].clone()).unwrap();
    assert!(
        compat_argv.iter().any(|arg| arg == "--resume")
            && compat_argv.iter().any(|arg| arg == "E2E-S1"),
        "compatible Space continuation must reuse E2E-S1: {compat_argv:?}"
    );
    assert!(
        conversation_paused(&fixture, &other),
        "other paused conversation must stay paused"
    );
    assert_eq!(
        conversation_turns(&fixture, &other).len(),
        1,
        "other paused conversation must not launch any successor"
    );

    // Phase 2: interrupt another turn, change execution config while held, then press Space
    // and verify visible reason plus fresh retained-context continuation.
    std::fs::write(&hold_file, "hold-2").unwrap();
    focus_composer(&mut tui);
    send_from_composer(&mut tui, "third-incompatible-e2e");
    crate::common::wait_until("third turn did not reach barrier", || entered_file.exists());
    drop(tui);

    // Modify execution config (profile effort) so the saved E2E-S1 session is incompatible.
    let config_path = fixture.project.join("antislop.toml");
    let updated = std::fs::read_to_string(&config_path)
        .unwrap()
        .replace("effort = \"high\"", "effort = \"low\"");
    assert!(
        updated.contains("effort = \"low\""),
        "fixture config did not contain effort = \"high\""
    );
    std::fs::write(&config_path, updated).unwrap();

    fixture.restart_daemon();
    let _ = std::fs::remove_file(fixture.state.join("stopped"));
    let _ = std::fs::remove_file(&hold_file);
    let _ = std::fs::remove_file(&entered_file);

    let launches_before_fresh = read_launches().len();
    let mut tui = fixture.foreground(140, 45, Keyboard::Enhanced);
    tui.wait_text("ctrl k");
    tui.pump_for(Duration::from_millis(800));
    assert!(conversation_paused(&fixture, &fixture.conversation));
    assert!(conversation_paused(&fixture, &other));
    assert_eq!(read_launches().len(), launches_before_fresh);

    tui.key(b" ");
    crate::common::wait_until("Space did not run fresh retained-context fallback", || {
        let turns = conversation_turns(&fixture, &fixture.conversation);
        turns.len() == 5 && turns[4].0 == "done"
    });
    let launches_after_fresh = read_launches();
    assert_eq!(launches_after_fresh.len(), launches_before_fresh + 1);
    let fresh = launches_after_fresh.last().unwrap();
    let fresh_argv: Vec<String> = serde_json::from_value(fresh["argv"].clone()).unwrap();
    assert!(
        !fresh_argv.iter().any(|arg| arg == "E2E-S1"),
        "incompatible config must start a fresh session instead of reusing E2E-S1: {fresh_argv:?}"
    );
    let fresh_prompt = fresh["prompt"].as_str().unwrap();
    assert!(
        fresh_prompt.contains("first-retained-e2e")
            && fresh_prompt.contains("third-incompatible-e2e"),
        "fresh fallback must reconstruct original unfinished input with retained history: {fresh_prompt}"
    );
    // The reason is recorded once and shown to the user on screen.
    tui.key(b"\x14"); // Ctrl+T opens the session workbench.
    tui.wait_text("3 Conversation");
    tui.key(b"3");
    tui.wait_text("Starting a new orchestrator session with the retained context");
    tui.wait_text("settings changed");
    let notices: Vec<String> = {
        let db = fixture.db();
        let mut statement = db
            .prepare("SELECT payload FROM events WHERE conversation_id=?1 AND kind='notice'")
            .unwrap();
        statement
            .query_map([&fixture.conversation], |row| row.get::<_, String>(0))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    assert!(
        notices.iter().any(|payload| {
            payload.contains("retained context") && payload.contains("execution settings changed")
        }),
        "visible fresh-fallback reason missing from notices: {notices:?}"
    );
    assert!(conversation_paused(&fixture, &other));
    assert_eq!(conversation_turns(&fixture, &other).len(), 1);
}
