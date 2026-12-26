//! Modal ownership, arriving decisions and the modal pointer matrix
//! (UI-MO-001, UI-MO-002, UI-DQ-005 and the UI-MO-005 modal variants).
//!
//! Every acceptance action drives the Cargo-built `antislop chat` on its
//! controlling PTY through [`Foreground`]; frames are decoded from the live
//! protocol bytes, so hit coordinates are always read from the current
//! decoded frame. Fixture side effects stay inside the owned store, Git
//! project and state directories.

use crate::support::{Fixture, FixtureOptions, Foreground, Keyboard, cases, helpers, providers};
use antislop::lean::daemon::{ConversationRequest, Request};
use rusqlite::params;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

cases! {
    ui_mo_001_help_ownership => ("UI-MO-001", "help-ownership", help_ownership);
    ui_mo_001_stacked_unwind => ("UI-MO-001", "stacked-unwind", stacked_unwind);
    ui_mo_001_modal_adapter_matrix => ("UI-MO-001", "modal-adapter-matrix", modal_adapter_matrix);
    ui_mo_002_arriving_interview_queues_behind_comment_editor => (
        "UI-MO-002",
        "arriving-interview-behind-comment-editor",
        arriving_interview_behind_comment_editor
    );
    ui_mo_002_decisions_queue_behind_config_flow_and_consent => (
        "UI-MO-002",
        "queue-behind-config-flow-consent",
        queue_behind_config_flow_and_consent
    );
    ui_mo_003_workflow_controls => ("UI-MO-003", "pause-cancel-resume", workflow_controls);
    ui_mo_003_single_agent_coordination => (
        "UI-MO-003",
        "single-agent-coordination",
        single_agent_coordination
    );
    ui_dq_005_indicator_persists_under_overlay_editors => (
        "UI-DQ-005",
        "indicator-under-overlay-editors",
        indicator_under_overlay_editors
    );
    ui_mo_005_modal_pointer_matrix => ("UI-MO-005", "modal-variants", run_pointer_matrix);
    ui_mo_005_canvas_pointer_matrix => ("UI-MO-005", "canvas", canvas_pointer_matrix);
    ui_mo_005_workbench_pointer_matrix => ("UI-MO-005", "workbench", workbench_pointer_matrix);
    ui_mo_005_diff_plan_dock_pointer_matrix => (
        "UI-MO-005",
        "diff-plan-dock",
        diff_plan_dock_pointer_matrix
    );
}

/// The AC3 entry point: the frozen filter `modals::pointer_matrix` runs the
/// registered UI-MO-005 modal variants through all three terminal sizes.
#[test]
fn pointer_matrix() {
    run_pointer_matrix();
}

// Keys as they arrive on the wire. An Escape byte is never written directly
// before another character: the parser reads ESC + char as Alt+char, so every
// Escape goes through `escape`, which settles the frame first.
const ESC: &[u8] = b"\x1b";
const ENTER: &[u8] = b"\r";
const DOWN: &[u8] = b"\x1b[B";
const QUIT: &[u8] = b"\x03";

const DRAFT: &str = "dock draft marker";
const HELP_MARKER: &str = "help ·";
const PALETTE_MARKER: &str = "Actions";
const CONFIG_MARKER: &str = "Configuration (project)";
const EDITOR_MARKER: &str = "Enter send · Alt+Enter newline · Esc cancel";
const FLOW_MARKER: &str = "Flow Editor";
const FILTER_MARKER: &str = "Graph filters";
const UNBLOCK_MARKER: &str = "Task actions";
const CONSENT_MARKER: &str = "Recovery integration consent";
const PLAN_MARKER: &str = "Description (b)";
const HEAD_MARKER: &str = "orchestrator question";

/// Drain the PTY until the decoded frame stops changing for a quiet window.
/// The window stays shorter than the frontend's one-second elapsed-clock
/// tick, so a settled frame is observed between ticks even while the app
/// emits small cosmetic protocol bytes.
fn settle(tui: &mut Foreground) {
    tui.settle();
}

/// Press Escape and wait for the frame to settle, never batching it with the
/// next character byte.
fn escape(tui: &mut Foreground) {
    tui.key(ESC);
    settle(tui);
}

fn settle_config_reload(tui: &mut Foreground) {
    settle(tui);
}

fn gone(tui: &mut Foreground, needle: &str) {
    tui.wait_for(&format!("{needle} gone"), |display| {
        display.find(needle).is_none()
    });
}

fn quit(mut tui: Foreground, fixture: &mut Fixture) {
    tui.key(QUIT);
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

fn open_writable(db: &Path) -> rusqlite::Connection {
    let connection = rusqlite::Connection::open(db).unwrap();
    connection
        .busy_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    connection
}

fn git(project: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(project)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn seed_plan(store: &antislop::lean::store::Store, conversation: &str, change_kind: &str) {
    let spec = json!({
        "id": "modal-fixture", "title": "Modal fixture task",
        "goal": "Check the modal surfaces", "kind": "analysis", "change_kind": change_kind,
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
            &json!({"plan": plan, "document": "# Modal plan witness", "tasks": [spec]}),
        )
        .unwrap();
}

fn seed_question(store: &antislop::lean::store::Store, conversation: &str, id: &str) {
    store
        .append_event(
            conversation,
            None,
            None,
            "user_decision_requested",
            &question_payload(id, "Arrive behind the pointer matrix?", &long_context()),
        )
        .unwrap();
}

fn approval_payload(request: &str, summary: &str) -> Value {
    json!({
        "request": request, "role": "worker:modal-fixture", "provider": "codex",
        "decider": "user", "summary": summary,
        "options": [
            {"id": "allow", "label": "Allow", "decision": "allow_once"},
            {"id": "deny", "label": "Deny", "decision": "deny"}
        ]
    })
}

fn question_payload(id: &str, question: &str, context: &str) -> Value {
    json!({
        "id": id, "context": context, "question": question,
        "options": [{"label": "Allow"}, {"label": "Reject"}]
    })
}

fn long_context() -> String {
    (1..=40)
        .map(|line| format!("Context line {line} of the arriving interview fixture."))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A fixture with one proposed plan task.
fn plan_fixture() -> Fixture {
    Fixture::new(|store, conversation| seed_plan(store, conversation, "none"))
}

/// A fixture with one proposed plan task and an arriving interview that the
/// frontend focuses as the decision queue head. The task also sits in
/// needs_user so the task-actions modal offers its full choice list.
fn interview_fixture() -> Fixture {
    Fixture::new(|store, conversation| {
        seed_plan(store, conversation, "code");
        store
            .append_event(
                conversation,
                None,
                None,
                "task",
                &json!({
                    "id": "modal-fixture", "status": "needs_user",
                    "reason": "manual fix pending integration"
                }),
            )
            .unwrap();
        seed_question(store, conversation, "pointer-question");
    })
}

/// A fixture whose task already carries a reviewed change: a needs_user task
/// with an approved verdict over two owned Git commits, so the recovery
/// consent modal loads a real file list from the daemon.
fn consent_fixture() -> Fixture {
    let root: std::rc::Rc<RefCell<Option<PathBuf>>> = std::rc::Rc::new(RefCell::new(None));
    let commits: std::rc::Rc<RefCell<(String, String)>> =
        std::rc::Rc::new(RefCell::new((String::new(), String::new())));
    Fixture::configured(
        {
            let root = root.clone();
            let commits = commits.clone();
            move |owned, project| {
                *root.borrow_mut() = Some(owned.to_path_buf());
                let base = git(project, &["rev-parse", "HEAD"]);
                std::fs::write(project.join("consent-file.txt"), "consent payload\n").unwrap();
                git(project, &["add", "consent-file.txt"]);
                git(
                    project,
                    &[
                        "-c",
                        "user.name=Antislop Test",
                        "-c",
                        "user.email=antislop-test@example.invalid",
                        "commit",
                        "--quiet",
                        "-m",
                        "consent fixture change",
                    ],
                );
                let result = git(project, &["rev-parse", "HEAD"]);
                *commits.borrow_mut() = (base, result);
            }
        },
        {
            let root = root.clone();
            let commits = commits.clone();
            move |store, conversation| {
                seed_plan(store, conversation, "code");
                let (base, result) = commits.borrow().clone();
                let state = root.borrow().as_ref().unwrap().join("s");
                let db = open_writable(&state.join("core.db"));
                db.execute(
                    "UPDATE tasks SET status='needs_user', round=1, base=?1, result=?2, verdict=?3 \
                     WHERE conversation_id=?4",
                    params![
                        base,
                        result,
                        json!({"approved": true, "result": result, "round": 1}).to_string(),
                        conversation
                    ],
                )
                .unwrap();
                store
                    .append_event(
                        conversation,
                        None,
                        None,
                        "task",
                        &json!({
                            "id": "modal-fixture", "status": "needs_user",
                            "reason": "manual fix pending integration"
                        }),
                    )
                    .unwrap();
            }
        },
    )
}

/// A writable handle on the owned fixture database, so a test can deliver a
/// decision while the frontend is running.
fn writable_db(fixture: &Fixture) -> rusqlite::Connection {
    open_writable(&fixture.state.join("core.db"))
}

fn inject_event(db: &rusqlite::Connection, fixture: &Fixture, kind: &str, payload: &Value) {
    db.execute(
        "INSERT INTO events(conversation_id,kind,payload,created_ms) \
         VALUES(?1,?2,?3,CAST(strftime('%s','now') AS INTEGER)*1000)",
        params![fixture.conversation, kind, payload.to_string()],
    )
    .unwrap();
}

fn event_count(fixture: &Fixture, kind: &str) -> i64 {
    let db = fixture.db();
    db.query_row(
        "SELECT count(*) FROM events WHERE conversation_id=?1 AND kind=?2",
        params![fixture.conversation, kind],
        |row| row.get(0),
    )
    .unwrap()
}

/// How many durable user messages carry `needle`, decoded through the owned
/// content store the same way the fixture's sent-count oracle does.
fn user_messages_containing(fixture: &Fixture, needle: &str) -> usize {
    let db = fixture.db();
    let content = antislop::lean::content::Content::new(&fixture.state.join("core.db"));
    let mut statement = db
        .prepare("SELECT text FROM messages WHERE conversation_id=?1 AND author='user'")
        .unwrap();
    statement
        .query_map([&fixture.conversation], |row| content.sql_text(row, 0))
        .unwrap()
        .map(Result::unwrap)
        .filter(|message| message.contains(needle))
        .count()
}

fn user_message_count(fixture: &Fixture) -> i64 {
    let db = fixture.db();
    db.query_row(
        "SELECT count(*) FROM messages WHERE conversation_id=?1 AND author='user'",
        params![fixture.conversation],
        |row| row.get(0),
    )
    .unwrap()
}

/// The y coordinate of a background graph card: a leaked wheel or click would
/// move it.
fn background_anchor(tui: &Foreground) -> Option<usize> {
    tui.display.find("Orchestration").map(|(_, y)| y as usize)
}

/// Whether a queued decision shows on the frame while an overlay is open.
fn queue_indicated(tui: &Foreground, waiting: &str) -> bool {
    tui.display
        .find(&format!("1 of {waiting}"))
        .or_else(|| tui.display.find(&format!("? 1/{waiting}")))
        .is_some()
}

// ---------------------------------------------------------------------------
// UI-MO-001 · strict input ownership and stacked modal isolation
// ---------------------------------------------------------------------------

/// The topmost Help modal exclusively owns keyboard, paste and mouse events:
/// nothing leaks to the composer, the workbench or the graph, and the layer
/// underneath keeps its exact draft with functioning input after dismissal.
fn help_ownership() {
    let mut fixture = plan_fixture();
    let mut tui = fixture.foreground(100, 30, Keyboard::Enhanced);
    tui.wait_text("ready");
    if tui.display.find("Plan  /").is_some() {
        escape(&mut tui);
    }
    tui.wait_text("i type");
    tui.key(b"i");
    tui.paste(DRAFT);
    tui.wait_text(DRAFT);
    escape(&mut tui);
    tui.wait_text("NAV");
    let anchor = background_anchor(&tui);

    tui.key(b"?");
    tui.wait_text(HELP_MARKER);
    settle(&mut tui);

    // Paste and keys belong to Help alone: no leak into the composer draft,
    // the workbench or a comment editor.
    tui.paste("leak-paste");
    settle(&mut tui);
    assert!(tui.display.find("leak-paste").is_none());
    tui.key(b"t");
    tui.key(b"c");
    settle(&mut tui);
    assert!(
        tui.display.find(HELP_MARKER).is_some(),
        "Help closed on a key"
    );
    assert!(tui.display.find("comment on").is_none());

    // A click and a wheel over the background stay with the modal: it stays
    // open, and the graph behind it has not moved when Help lifts.
    tui.click(50, 3);
    tui.mouse(65, 50, 3, true);
    settle(&mut tui);
    assert!(tui.display.find(HELP_MARKER).is_some());

    // The wheel scrolls Help itself from the top: its own rows change and
    // change back without ever touching the graph.
    tui.key(b"\x1b[H");
    settle(&mut tui);
    let help_rows = tui.display.text();
    tui.mouse(65, 50, 5, true);
    tui.mouse(65, 50, 5, true);
    settle(&mut tui);
    assert_ne!(
        tui.display.text(),
        help_rows,
        "the wheel never scrolled Help"
    );
    assert!(tui.display.find(HELP_MARKER).is_some());
    tui.mouse(64, 50, 5, true);
    tui.mouse(64, 50, 5, true);
    settle(&mut tui);
    assert_eq!(
        tui.display.text(),
        help_rows,
        "wheeling back did not restore the Help rows"
    );

    // One Escape closes Help; the restored surface keeps its place, the draft
    // and working input.
    escape(&mut tui);
    gone(&mut tui, HELP_MARKER);
    assert_eq!(background_anchor(&tui), anchor, "the background moved");
    tui.key(b"i");
    tui.wait_text(DRAFT);
    tui.paste("-tail");
    tui.wait_text(&format!("{DRAFT}-tail"));
    quit(tui, &mut fixture);
}

/// Command letters are plain text in a config field and a palette query. Each
/// layer unwinds with one Escape, and the hidden editor keeps its dirty draft.
fn stacked_unwind() {
    let mut fixture = plan_fixture();
    let mut tui = fixture.foreground(100, 30, Keyboard::Enhanced);
    tui.wait_text("ready");
    if tui.display.find("Plan  /").is_some() {
        escape(&mut tui);
    }
    tui.wait_text("i type");

    tui.key(b"C");
    tui.wait_text(CONFIG_MARKER);
    // A text key edits the selected field, which makes the editor dirty.
    tui.key(b"X");
    settle(&mut tui);
    // The fixture's base config is `examples/antislop.toml`, whose first
    // editable field is `[orchestrator].profile = "agent"`.
    assert!(
        tui.display.text().contains("agentX"),
        "the config field did not take the edit: {}",
        tui.display.text()
    );

    // The palette and Help keys are typed into the field, opening nothing.
    tui.key(b":?");
    tui.wait_text("agentX:?");
    assert!(tui.display.find(PALETTE_MARKER).is_none());
    assert!(tui.display.find(HELP_MARKER).is_none());
    escape(&mut tui);
    gone(&mut tui, CONFIG_MARKER);

    // The palette keeps `?` as part of its query.
    tui.key(b":");
    tui.wait_text(PALETTE_MARKER);
    tui.key(b"conf?");
    tui.wait_text("> conf?");
    assert!(tui.display.find(HELP_MARKER).is_none());
    escape(&mut tui);
    gone(&mut tui, PALETTE_MARKER);

    tui.key(b"?");
    tui.wait_text(HELP_MARKER);
    escape(&mut tui);
    gone(&mut tui, HELP_MARKER);

    tui.key(b"C");
    tui.wait_text(CONFIG_MARKER);
    tui.wait_text("agentX:?");
    settle_config_reload(&mut tui);
    escape(&mut tui);
    gone(&mut tui, CONFIG_MARKER);
    quit(tui, &mut fixture);
}

/// Every editable modal owns keys, paste, clicks and wheel: the active target
/// receives its own events while background routes stay untouched, and Escape
/// restores the surface below with a working composer.
fn modal_adapter_matrix() {
    let mut fixture = consent_fixture();
    let mut tui = fixture.foreground(100, 30, Keyboard::Enhanced);
    tui.wait_text("Modal fixture task");
    if tui.display.find(PLAN_MARKER).is_some() {
        escape(&mut tui);
        gone(&mut tui, PLAN_MARKER);
    }
    tui.key(b"i");
    tui.paste(DRAFT);
    tui.wait_text(DRAFT);
    // Yield the composer so the graph keys route again; the draft stays and
    // paste still reaches the chat surface.
    // The unfocused composer shows its placeholder, so the draft is checked
    // by refocusing at the end of the run.
    escape(&mut tui);
    let anchor = background_anchor(&tui);

    // A modal that accepts paste shows it in its own surface; the others
    // swallow it. None of them leaks it into the composer draft.
    for (open, accepts_paste, marker, close) in [
        (b'c', true, EDITOR_MARKER, "comment editor"),
        (b'A', false, FLOW_MARKER, "flow editor"),
        (b'f', false, FILTER_MARKER, "filter menu"),
    ] {
        tui.key(&[open]);
        tui.wait_text(marker);
        tui.paste("leak-paste");
        settle(&mut tui);
        let painted = tui.display.text();
        assert_eq!(
            painted.contains("leak-paste"),
            accepts_paste,
            "paste routing wrong for the {close}"
        );
        // Keys the background would read stay with the modal.
        tui.key(b"x");
        settle(&mut tui);
        assert!(tui.display.find(marker).is_some(), "the {close} closed");
        // A background click and wheel never reach the graph.
        if let Some(y) = background_anchor(&tui) {
            tui.click(50, y as u16);
        }
        tui.mouse(65, 50, anchor.unwrap_or(5) as u16, true);
        settle(&mut tui);
        // The overlay may cover the anchor; while it is readable it has not
        // moved.
        if background_anchor(&tui).is_some() {
            assert_eq!(
                background_anchor(&tui),
                anchor,
                "the background moved for the {close}"
            );
        }
        assert!(tui.display.find(marker).is_some(), "the {close} lost focus");
        escape(&mut tui);
        gone(&mut tui, marker);
    }

    // The task actions (Recovery) modal and the consent modal above it.
    tui.key(DOWN);
    tui.key(b"u");
    tui.wait_text(UNBLOCK_MARKER);
    tui.paste("leak-paste");
    settle(&mut tui);
    assert!(tui.display.find("leak-paste").is_none());
    tui.mouse(65, 50, 5, true);
    settle(&mut tui);
    assert!(tui.display.find(UNBLOCK_MARKER).is_some());
    if background_anchor(&tui).is_some() {
        assert_eq!(background_anchor(&tui), anchor);
    }
    escape(&mut tui);
    gone(&mut tui, UNBLOCK_MARKER);

    tui.key(b"u");
    tui.wait_text(UNBLOCK_MARKER);
    tui.key(DOWN);
    tui.key(ENTER);
    tui.wait_text(CONSENT_MARKER);
    tui.paste("leak-paste");
    settle(&mut tui);
    assert!(tui.display.find("leak-paste").is_none());
    tui.mouse(65, 50, 5, true);
    settle(&mut tui);
    assert!(tui.display.find(CONSENT_MARKER).is_some());
    if background_anchor(&tui).is_some() {
        assert_eq!(background_anchor(&tui), anchor);
    }
    escape(&mut tui);
    gone(&mut tui, CONSENT_MARKER);

    // The composer below kept its exact draft and still works.
    tui.key(b"i");
    tui.wait_text(DRAFT);
    tui.paste("-tail");
    tui.wait_text(&format!("{DRAFT}-tail"));
    quit(tui, &mut fixture);
}

// ---------------------------------------------------------------------------
// UI-MO-002 · live events arriving while modals are open
// ---------------------------------------------------------------------------

/// An arriving interview and approval queue safely behind the Comment Editor:
/// the editor keeps every key, the queue stays indicated, and after closure
/// the decisions are immediately actionable in arrival order while the
/// background draft survives.
fn arriving_interview_behind_comment_editor() {
    let mut fixture = plan_fixture();
    let mut tui = fixture.foreground(100, 30, Keyboard::Enhanced);
    tui.wait_text("Modal fixture task");
    if tui.display.find(PLAN_MARKER).is_some() {
        escape(&mut tui);
        gone(&mut tui, PLAN_MARKER);
    }
    tui.key(b"i");
    tui.paste(DRAFT);
    tui.wait_text(DRAFT);
    escape(&mut tui);

    let db = writable_db(&fixture);

    // The Comment Editor opens, then the interview arrives over it, then the
    // approval joins the wait behind it.
    tui.key(b"c");
    tui.wait_text(EDITOR_MARKER);
    inject_event(
        &db,
        &fixture,
        "user_decision_requested",
        &question_payload(
            "modal-question",
            "Arrive behind the comment editor?",
            "The interview fixture context.",
        ),
    );
    tui.wait_text("1 of 1");
    inject_event(
        &db,
        &fixture,
        "approval_requested",
        &approval_payload("modal-approval", "Arriving approval fixture"),
    );
    tui.wait_text("1 of 2");
    settle(&mut tui);
    assert!(
        tui.display.find(EDITOR_MARKER).is_some(),
        "the interview stole the comment editor"
    );
    assert!(
        queue_indicated(&tui, "2"),
        "the queue stopped indicating under the editor: {}",
        tui.display.text()
    );

    // Typing and pasting stay with the editor, and its Enter sends the
    // comment without answering anything.
    tui.paste("typing inside");
    tui.wait_text("typing inside");
    tui.key(ENTER);
    tui.wait_for("the comment left the editor", |display| {
        display.find(EDITOR_MARKER).is_none()
    });
    assert_eq!(
        event_count(&fixture, "approval_resolved"),
        0,
        "the editor's Enter answered the approval"
    );
    assert!(queue_indicated(&tui, "2"));

    // After closure the question heads the queue in arrival order, ahead of
    // the approval, with its own answer form. Enter answers the highlighted
    // option and posts the answer.
    tui.wait_text("Arrive behind the comment editor?");
    tui.wait_text("1 of 2");
    tui.wait_text("enter answer");
    settle(&mut tui);
    tui.key(ENTER);
    tui.wait_for("the question was answered", |display| {
        display.find("1 of 1").is_some()
    });
    assert_eq!(
        user_messages_containing(&fixture, "Interview answer (modal-question)"),
        1,
        "the answer was not sent"
    );
    assert_eq!(
        event_count(&fixture, "approval_resolved"),
        0,
        "answering the question touched the approval"
    );
    // FIFO: the approval is now the actionable head with its own options.
    assert!(tui.display.text().contains("Allow"));
    escape(&mut tui);
    tui.key(b"i");
    tui.wait_text(DRAFT);
    quit(tui, &mut fixture);
}

/// Approvals and interviews delivered while Config, Flow and the recovery
/// Consent modal are active: Enter and other input stay with the modal, the
/// queue keeps indicating underneath, and nothing is answered until the user
/// reaches the dock.
fn queue_behind_config_flow_and_consent() {
    let mut fixture = consent_fixture();
    let mut tui = fixture.foreground(100, 30, Keyboard::Enhanced);
    tui.wait_text("Modal fixture task");
    if tui.display.find(PLAN_MARKER).is_some() {
        escape(&mut tui);
        gone(&mut tui, PLAN_MARKER);
    }
    let db = writable_db(&fixture);
    inject_event(
        &db,
        &fixture,
        "approval_requested",
        &approval_payload("consent-approval", "Consent approval fixture"),
    );
    inject_event(
        &db,
        &fixture,
        "user_decision_requested",
        &question_payload(
            "consent-question",
            "Queue behind the consent modal?",
            "The consent fixture context.",
        ),
    );
    tui.wait_text("1 of 2");
    escape(&mut tui);

    // Config editor: the indicator stays, keys and Enter change nothing in
    // the queue.
    tui.key(b"C");
    tui.wait_text(CONFIG_MARKER);
    settle(&mut tui);
    assert!(queue_indicated(&tui, "2"), "config hides the queue");
    tui.key(b"z");
    tui.key(ENTER);
    settle(&mut tui);
    assert!(tui.display.find(CONFIG_MARKER).is_some());
    assert!(queue_indicated(&tui, "2"));
    escape(&mut tui);
    gone(&mut tui, CONFIG_MARKER);

    // Flow editor over the wait.
    tui.key(b"A");
    tui.wait_text(FLOW_MARKER);
    settle(&mut tui);
    assert!(queue_indicated(&tui, "2"), "flow hides the queue");
    tui.key(b"T");
    settle(&mut tui);
    assert!(tui.display.find(FLOW_MARKER).is_some());
    assert!(
        queue_indicated(&tui, "2"),
        "the flow editor's keys answered"
    );
    escape(&mut tui);
    gone(&mut tui, FLOW_MARKER);

    // The recovery consent modal, opened from the task's actions.
    tui.key(DOWN);
    tui.key(b"u");
    tui.wait_text(UNBLOCK_MARKER);
    tui.key(DOWN);
    tui.key(ENTER);
    tui.wait_text(CONSENT_MARKER);
    settle(&mut tui);
    assert!(
        queue_indicated(&tui, "2"),
        "consent hides the queue: {}",
        tui.display.text()
    );
    // Space toggles the file and Enter asks for the review confirmation —
    // both stay with the modal, and the queue keeps indicating.
    tui.key(b" ");
    tui.key(ENTER);
    settle(&mut tui);
    assert!(
        tui.display.find("Confirm recovery integration").is_some(),
        "the consent modal's Enter left the modal: {}",
        tui.display.text()
    );
    assert!(queue_indicated(&tui, "2"));
    escape(&mut tui);
    gone(&mut tui, "Confirm recovery integration");
    assert!(tui.display.find(CONSENT_MARKER).is_some());
    escape(&mut tui);
    gone(&mut tui, CONSENT_MARKER);

    // Nothing was answered while the modals were open.
    assert_eq!(event_count(&fixture, "approval_resolved"), 0);
    assert!(queue_indicated(&tui, "2"));
    assert_eq!(user_message_count(&fixture), 0);
    quit(tui, &mut fixture);
}

// ---------------------------------------------------------------------------
// UI-DQ-005 · the queue indicator persists behind overlays
// ---------------------------------------------------------------------------

/// While Plan View, the Comment Editor, the Flow Editor and the Config editor
/// are open over a waiting decision, each keeps its own Enter and keybindings
/// and the `1 of N` indicator stays on the frame's reserved row.
fn indicator_under_overlay_editors() {
    let mut fixture = Fixture::new(|store, conversation| {
        seed_plan(store, conversation, "none");
        store
            .append_event(
                conversation,
                None,
                None,
                "approval_requested",
                &approval_payload("dq-approval", "Indicator approval fixture"),
            )
            .unwrap();
        store
            .append_event(
                conversation,
                None,
                None,
                "user_decision_requested",
                &question_payload(
                    "dq-question",
                    "Wait behind the editors?",
                    "The indicator fixture context.",
                ),
            )
            .unwrap();
    });
    let mut tui = fixture.foreground(100, 30, Keyboard::Enhanced);
    tui.wait_text("Modal fixture task");

    // Plan View opens over the wait on its own, or after the decision focus
    // yields with `p`.
    if tui.display.find(PLAN_MARKER).is_none() {
        escape(&mut tui);
        tui.key(b"p");
    }
    tui.wait_text(PLAN_MARKER);
    settle(&mut tui);
    assert!(queue_indicated(&tui, "2"), "plan view hides the queue");
    tui.key(ENTER);
    settle(&mut tui);
    // The review's own Enter may open its comment editor; neither answers.
    if tui.display.find(EDITOR_MARKER).is_some() {
        escape(&mut tui);
        gone(&mut tui, EDITOR_MARKER);
    }
    assert!(tui.display.find(PLAN_MARKER).is_some());
    assert!(queue_indicated(&tui, "2"));
    assert_eq!(event_count(&fixture, "approval_resolved"), 0);
    // The review may need one Escape to leave the task pane and one to close.
    for _ in 0..3 {
        if tui.display.find(PLAN_MARKER).is_none() {
            break;
        }
        escape(&mut tui);
    }
    gone(&mut tui, PLAN_MARKER);

    // The Comment Editor keeps its own Enter: an empty draft sends nothing.
    escape(&mut tui);
    tui.key(b"c");
    tui.wait_text(EDITOR_MARKER);
    settle(&mut tui);
    assert!(
        queue_indicated(&tui, "2"),
        "the comment editor hides the queue: {}",
        tui.display.text()
    );
    tui.key(ENTER);
    settle(&mut tui);
    assert!(tui.display.find(EDITOR_MARKER).is_some());
    assert_eq!(user_message_count(&fixture), 0);
    assert!(queue_indicated(&tui, "2"));
    escape(&mut tui);
    gone(&mut tui, EDITOR_MARKER);

    // The Flow editor and the Config editor keep the indicator too.
    tui.key(b"A");
    tui.wait_text(FLOW_MARKER);
    settle(&mut tui);
    assert!(
        queue_indicated(&tui, "2"),
        "the flow editor hides the queue"
    );
    escape(&mut tui);
    gone(&mut tui, FLOW_MARKER);

    tui.key(b"C");
    tui.wait_text(CONFIG_MARKER);
    settle(&mut tui);
    assert!(queue_indicated(&tui, "2"), "config hides the queue");
    tui.key(ENTER);
    settle(&mut tui);
    assert!(tui.display.find(CONFIG_MARKER).is_some());
    assert!(queue_indicated(&tui, "2"));
    escape(&mut tui);
    gone(&mut tui, CONFIG_MARKER);

    // After a resize the reserved row survives on the smaller frame.
    tui.resize(80, 24);
    escape(&mut tui);
    tui.key(b"c");
    tui.wait_text(EDITOR_MARKER);
    settle(&mut tui);
    assert!(
        queue_indicated(&tui, "2"),
        "the queue vanished from the resized frame: {}",
        tui.display.text()
    );
    assert_eq!(event_count(&fixture, "approval_resolved"), 0);
    quit(tui, &mut fixture);
}

// ---------------------------------------------------------------------------
// UI-MO-005 · the modal pointer & wheel matrix
// ---------------------------------------------------------------------------

/// Wheel over the scrollable Help and Interview surfaces moves only their own
/// rows; clicks on visible Filter and Unblock rows take exactly that route
/// with no neighbor action and no stale hit after a resize. Hit coordinates
/// are always read from the current decoded frame, and each surface is only
/// exercised when it fits the current terminal.
fn run_pointer_matrix() {
    for (cols, rows) in [(160, 50), (80, 24), (40, 12)] {
        pointer_matrix_at(cols, rows);
    }
}

fn pointer_matrix_at(cols: u16, rows: u16) {
    let mut fixture = interview_fixture();
    let mut tui = fixture.foreground(cols, rows, Keyboard::Enhanced);
    tui.wait_text("antislop");
    settle(&mut tui);
    if tui.display.find(PLAN_MARKER).is_some() {
        escape(&mut tui);
        gone(&mut tui, PLAN_MARKER);
    }
    let anchor = background_anchor(&tui);

    // Wheel over Help: its rows scroll and scroll back, the graph never pans.
    tui.key(b"?");
    tui.wait_text(HELP_MARKER);
    settle(&mut tui);
    let help_rows = tui.display.text();
    // Only the title row says whether the box itself scrolls.
    let help_scrollable = help_rows
        .lines()
        .any(|line| line.contains(HELP_MARKER) && line.contains("↑/↓"));
    if help_scrollable {
        for _ in 0..3 {
            tui.mouse(65, cols / 2, rows / 3, true);
        }
        settle(&mut tui);
        assert_ne!(tui.display.text(), help_rows, "Help did not scroll");
        for _ in 0..3 {
            tui.mouse(64, cols / 2, rows / 3, true);
        }
        settle(&mut tui);
        assert_eq!(tui.display.text(), help_rows, "Help did not scroll back");
    }
    escape(&mut tui);
    gone(&mut tui, HELP_MARKER);
    settle(&mut tui);
    // With Help lifted the whole background is readable again: the wheel
    // never panned it.
    assert_eq!(
        background_anchor(&tui),
        anchor,
        "the Help wheel panned the background at {cols}x{rows}"
    );

    // Wheel over the Interview dock: its own rows move while the background
    // offset stays put. The focused head confirms it is the interview. The
    // dock body only fits the roomier terminals. Leaving the expanded dock
    // collapses it and re-lays the graph, so the background anchor is only
    // meaningful once the dock is already collapsed.
    escape(&mut tui);
    // Selecting a card ends the graph's own moves, so only the wheel can
    // change the frame from here on.
    tui.key(DOWN);
    tui.key(helpers::UP);
    settle(&mut tui);
    let dock_anchor = background_anchor(&tui);
    if rows >= 20 && tui.display.find(HEAD_MARKER).is_some() {
        let before = tui.display.text();
        for _ in 0..3 {
            tui.mouse(65, cols / 2, rows.saturating_sub(5), true);
        }
        settle(&mut tui);
        // Where the body overflows, the wheel scrolls the interview's own
        // rows and back; where it fits, the wheel stays a no-op.
        if tui.display.text() != before {
            assert!(
                tui.display.find(HEAD_MARKER).is_some(),
                "the interview wheel closed the interview: {}",
                tui.display.text()
            );
            for _ in 0..3 {
                tui.mouse(64, cols / 2, rows.saturating_sub(5), true);
            }
            settle(&mut tui);
            assert_eq!(
                tui.display.text(),
                before,
                "the interview did not scroll back"
            );
        }
        // Yield the interview focus so the graph keys work again, then check
        // the background with the dock clear of the wheel's target.
        escape(&mut tui);
        settle(&mut tui);
        assert_eq!(
            background_anchor(&tui),
            dock_anchor,
            "the interview wheel panned the background at {cols}x{rows}"
        );
    }

    // Click a visible Filter row: exactly that toggle flips, its neighbors
    // do not, and a resize leaves no stale hit behind.
    tui.key(b"f");
    settle(&mut tui);
    if tui.display.find(FILTER_MARKER).is_some() {
        if let Some((x, y)) = tui.display.find("[ ] 4 supervision") {
            tui.click(x + 2, y);
            settle(&mut tui);
            assert!(
                tui.display.find("[x] 4 supervision").is_some(),
                "the supervision filter did not toggle"
            );
            assert!(
                tui.display.find("[x] 3 messages").is_some(),
                "a neighbor filter flipped with it"
            );
            assert!(tui.display.find("[ ] working").is_some());
        }
        escape(&mut tui);
        gone(&mut tui, FILTER_MARKER);

        // A resize re-lays the menu; the row hit is read from the new frame.
        tui.resize(cols.saturating_sub(20).max(40), rows);
        tui.key(b"f");
        settle(&mut tui);
        if let Some((x, y)) = tui.display.find("[x] 4 supervision") {
            tui.click(x + 2, y);
            settle(&mut tui);
            assert!(
                tui.display.find("[ ] 4 supervision").is_some(),
                "the stale hit survived the resize"
            );
        }
        escape(&mut tui);
        gone(&mut tui, FILTER_MARKER);
        // The resize re-laid the graph; later background checks read the new
        // anchor from the current frame.
    }

    // Click the visible Unblock row: the guidance editor opens for exactly
    // that choice, and a click on the modal's empty rows chooses nothing.
    tui.key(DOWN);
    tui.key(b"u");
    settle(&mut tui);
    // Selecting the task and opening the modal may re-lay the graph; the
    // clicks below are checked against the frame the modal opened on.
    let anchor = background_anchor(&tui);
    if tui.display.find(UNBLOCK_MARKER).is_some() {
        // The hint row inside the box is not a choice: clicking it takes no
        // route and leaves the modal open.
        if let Some((x, y)) = tui.display.find("Esc back") {
            tui.click(x + 2, y);
            settle(&mut tui);
            assert!(
                tui.display.find(UNBLOCK_MARKER).is_some(),
                "the hint row chose something at {cols}x{rows}:\n{}",
                tui.display.text()
            );
        }
        if let Some((x, y)) = tui.display.find("Retry with a hint") {
            tui.click(x + 2, y);
            settle(&mut tui);
            assert!(
                tui.display.find("Hint for this worker").is_some(),
                "the retry row did not open its guidance editor"
            );
            assert_eq!(
                background_anchor(&tui),
                anchor,
                "the background moved at {cols}x{rows}"
            );
            escape(&mut tui);
            gone(&mut tui, "Hint for this worker");
        }
    }
    quit(tui, &mut fixture);
}

// ---------------------------------------------------------------------------
// UI-MO-003 · workflow controls (pause/continue, cancel, resume, single-agent)
// ---------------------------------------------------------------------------

const DEFAULT_CONFIG_TOML: &str = include_str!("../../examples/antislop.toml");

fn seed_tasks_plan(
    store: &antislop::lean::store::Store,
    conversation: &str,
    document: &str,
    specs: &[Value],
) -> String {
    let tasks = store.add_plan(conversation, specs).unwrap();
    let plan = tasks[0].plan_id.clone();
    let scope = store.create_scope(conversation, document).unwrap();
    store
        .bind_plan_scope(conversation, &plan, &scope.id)
        .unwrap();
    store
        .append_event(
            conversation,
            None,
            Some(&plan),
            "plan_proposed",
            &json!({
                "plan": plan,
                "document": document,
                "tasks": specs,
                "review": {"approved": true},
            }),
        )
        .unwrap();
    plan
}

fn resume_plan_rpc(fixture: &Fixture, plan: &str) {
    let db = writable_db(fixture);
    db.execute(
        "UPDATE session_workflow SET phase='planning' WHERE conversation_id=?1",
        [&fixture.conversation],
    )
    .unwrap();
    drop(db);
    fixture
        .client()
        .call(&Request::Conversation(ConversationRequest::Resume {
            conversation: fixture.conversation.clone(),
            operation_id: Some(antislop::id()),
            plan: plan.to_owned(),
            revision_token: None,
        }))
        .unwrap();
}

/// Sends a paste into the focused worker PTY and waits for the interactive
/// provider's echo. A running worker's long task prompt can scroll the
/// startup PTY-READY banner out of the pane, so the echo is the reliable
/// proof that the session's PTY handle is live and forwarding input.
///
/// Afterwards it clicks the `1 Summary` chrome tab, which deterministically
/// exits native PTY input, so the next Escape unwinds the Workbench instead
/// of being forwarded to the CLI.
fn pty_handle_alive(tui: &mut Foreground, marker: &str) {
    tui.key(b"t");
    tui.paste(marker);
    tui.wait_text(&format!("PASTE:{marker}"));
    let (tab_x, tab_y) = tui.wait_text("1 Summary");
    tui.click(tab_x, tab_y);
    settle(tui);
}

/// Space pauses and continues, `X` cancels and `R` resumes, preserving
/// unsent composer drafts and keeping the live worker PTY handle intact across
/// pause/continue.
fn workflow_controls() {
    let plan_id: std::rc::Rc<RefCell<String>> = std::rc::Rc::new(RefCell::new(String::new()));
    let mut fixture = Fixture::configured(
        |root, _| {
            providers::install_interactive_pty_provider(root);
        },
        {
            let plan_id = plan_id.clone();
            move |store, conversation| {
                let spec = json!({
                    "id": "wf-task",
                    "title": "Workflow control task",
                    "goal": "Stay alive in PTY while testing workflow controls",
                    "kind": "analysis",
                    "change_kind": "none",
                    "acceptance_criteria": [{"id": "C1", "text": "Complete workflow control check"}],
                });
                *plan_id.borrow_mut() =
                    seed_tasks_plan(store, conversation, "# Workflow control plan", &[spec]);
            }
        },
    );
    let plan = plan_id.borrow().clone();
    resume_plan_rpc(&fixture, &plan);

    let mut tui = fixture.foreground(120, 36, Keyboard::Enhanced);
    tui.wait_text("Workflow control task");
    tui.wait_text("running ·");

    // Enter an unsent composer draft before exercising any workflow controls.
    tui.key(b"i");
    tui.paste(DRAFT);
    tui.wait_text(DRAFT);
    escape(&mut tui);

    // Open Workbench on the running worker and verify the live PTY handle.
    tui.key(DOWN);
    tui.key(ENTER);
    tui.wait_text("1 Summary");
    tui.key(b"2");
    tui.wait_text("3 Conversation");
    helpers::wait_for_submits(&mut tui, &fixture.state, 1);
    pty_handle_alive(&mut tui, "mo3-before-pause");
    let pids_before_pause = fixture.provider_pids();
    assert!(
        !pids_before_pause.is_empty(),
        "expected a live provider PID before pause"
    );
    // Return to Canvas so Space toggles pause/continue.
    escape(&mut tui);
    tui.wait_text("Orchestration");

    // 1. Space pauses the workflow; header shows paused, draft and PTY handle stay intact.
    tui.key(b" ");
    tui.wait_text("paused ·");
    tui.key(b"i");
    tui.wait_text(DRAFT);
    escape(&mut tui);

    tui.key(ENTER);
    tui.wait_text("1 Summary");
    tui.key(b"2");
    pty_handle_alive(&mut tui, "mo3-after-pause");
    assert_eq!(
        fixture.provider_pids(),
        pids_before_pause,
        "pausing replaced or killed the live worker PTY"
    );

    // 2. Space continues from Workbench; header returns to running.
    tui.key(b" ");
    tui.wait_text("running ·");

    // Space pauses again and continues on Canvas.
    tui.key(b" ");
    tui.wait_text("paused ·");
    escape(&mut tui);
    tui.wait_text("Orchestration");
    tui.key(b" ");
    tui.wait_text("running ·");

    // 3. `X` cancels the active workflow, once confirmed, without discarding
    // the composer draft.
    tui.key(b"X");
    tui.wait_text("y confirm");
    tui.key(b"y");
    tui.wait_text("cancelled");
    tui.wait_text("ready ·");
    settle(&mut tui);
    tui.key(b"i");
    tui.wait_text(DRAFT);
    escape(&mut tui);

    // 4. `R` resumes the resumable plan, keeping the draft and launching a live PTY again.
    tui.key(b"R");
    tui.wait_text("running ·");
    tui.key(b"i");
    tui.wait_text(DRAFT);
    escape(&mut tui);

    tui.key(ENTER);
    tui.wait_text("1 Summary");
    tui.key(b"2");
    helpers::wait_for_submits(&mut tui, &fixture.state, 2);
    // The view may still show the CLI of the cancelled round.
    gone(&mut tui, "mo3-after-pause");
    pty_handle_alive(&mut tui, "mo3-after-resume");
    quit(tui, &mut fixture);
}

/// Under `policy.single_agent = true`, two ready tasks serialize cleanly:
/// the second task waits without falsely failing while the first holds the
/// single execution slot, and proceeds once the first finishes.
fn single_agent_coordination() {
    let root_cell: std::rc::Rc<RefCell<Option<PathBuf>>> = std::rc::Rc::new(RefCell::new(None));
    let plan_id: std::rc::Rc<RefCell<String>> = std::rc::Rc::new(RefCell::new(String::new()));
    let single_agent_toml =
        DEFAULT_CONFIG_TOML.replace("single_agent = false", "single_agent = true");
    assert!(
        single_agent_toml.contains("single_agent = true"),
        "expected single_agent = true in custom config"
    );

    let workflow_script = r#"
import os, signal, time
ROOT = os.path.dirname(os.path.abspath(__file__))
STARTED = os.path.join(ROOT, "started.log")
RELEASE = os.path.join(ROOT, "release-first")
STOP = False
def _on_term(_s, _f):
    global STOP
    STOP = True
signal.signal(signal.SIGTERM, _on_term)

if ("Task id: sa-1" in prompt or "Task id: sa-2" in prompt) and "worker" in prompt.lower():
    task_id = "sa-1" if "Task id: sa-1" in prompt else "sa-2"
    first = not os.path.exists(STARTED)
    with open(STARTED, "a") as f:
        f.write(task_id + "\n")
    if first:
        while not STOP and not os.path.exists(RELEASE):
            time.sleep(0.05)
        if STOP:
            sys.exit(0)
    _fixture_tool("complete", summary=f"{task_id} done", report=f"{task_id} completed cleanly", commit_message="")
    _fixture_emit(f"{task_id} completed")
elif "reviewer" in prompt.lower() or "review" in prompt.lower():
    _fixture_tool("complete", summary="approved", report="looks good", commit_message="")
    _fixture_emit("approved")
else:
    _fixture_emit("acknowledged")
"#;

    let mut fixture = Fixture::with_options(
        FixtureOptions {
            custom_config_toml: Some(single_agent_toml),
            ..FixtureOptions::default()
        },
        {
            let root_cell = root_cell.clone();
            move |root, _| {
                *root_cell.borrow_mut() = Some(root.to_path_buf());
                providers::install_workflow_provider(root, workflow_script);
            }
        },
        {
            let plan_id = plan_id.clone();
            move |store, conversation| {
                let specs = vec![
                    json!({
                        "id": "sa-1",
                        "title": "First serial task",
                        "goal": "Hold single-agent slot first",
                        "kind": "analysis",
                        "change_kind": "none",
                        "acceptance_criteria": [{"id": "C1", "text": "Finish first"}],
                    }),
                    json!({
                        "id": "sa-2",
                        "title": "Second serial task",
                        "goal": "Wait for single-agent slot",
                        "kind": "analysis",
                        "change_kind": "none",
                        "acceptance_criteria": [{"id": "C1", "text": "Finish second"}],
                    }),
                ];
                *plan_id.borrow_mut() =
                    seed_tasks_plan(store, conversation, "# Single-agent plan", &specs);
            }
        },
    );
    let root = root_cell.borrow().clone().unwrap();
    let started_log = root.join("started.log");
    let release_gate = root.join("release-first");
    let plan = plan_id.borrow().clone();
    resume_plan_rpc(&fixture, &plan);

    let mut tui = fixture.foreground(120, 36, Keyboard::Enhanced);
    tui.wait_text("First serial task");
    tui.wait_text("Second serial task");

    // Wait until the first serial worker has actually started.
    let deadline = Instant::now() + Duration::from_secs(120);
    while std::fs::read_to_string(&started_log)
        .unwrap_or_default()
        .lines()
        .count()
        < 1
    {
        tui.pump_for(Duration::from_millis(50));
        assert!(
            Instant::now() < deadline,
            "first task never started under single_agent:\n{}",
            tui.display.text()
        );
    }

    // Give the daemon time to prove the second task does NOT launch concurrently.
    tui.pump_for(Duration::from_millis(700));
    let started_while_held = std::fs::read_to_string(&started_log).unwrap_or_default();
    assert_eq!(
        started_while_held.lines().count(),
        1,
        "second task launched concurrently under policy.single_agent = true: {started_while_held:?}"
    );
    let screen = tui.display.text();
    assert!(
        !screen.contains("failed"),
        "queued single-agent task falsely showed failure:\n{screen}"
    );

    // Release the first task; the second task must now acquire the single-agent slot and run.
    std::fs::write(&release_gate, "go\n").unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    while {
        let log = std::fs::read_to_string(&started_log).unwrap_or_default();
        !(log.contains("sa-1") && log.contains("sa-2"))
    } {
        tui.pump_for(Duration::from_millis(50));
        assert!(
            Instant::now() < deadline,
            "second task never started after first released the single-agent slot:\n{}",
            tui.display.text()
        );
    }

    quit(tui, &mut fixture);
}

// ---------------------------------------------------------------------------
// UI-MO-005 · non-modal pointer & wheel matrix (Canvas, Workbench, Diff, Plan, Dock)
// ---------------------------------------------------------------------------

/// Canvas pointer matrix: card click, vertical wheel pan, Shift+wheel horizontal
/// pan, `Now` click jumping even when filtered out, Inspector action links, and
/// Inspector message wheel scrolling.
fn canvas_pointer_matrix() {
    let root: std::rc::Rc<RefCell<Option<PathBuf>>> = std::rc::Rc::new(RefCell::new(None));
    let commits: std::rc::Rc<RefCell<(String, String)>> =
        std::rc::Rc::new(RefCell::new((String::new(), String::new())));
    let mut fixture = Fixture::configured(
        {
            let root = root.clone();
            let commits = commits.clone();
            move |owned, project| {
                *root.borrow_mut() = Some(owned.to_path_buf());
                let base = git(project, &["rev-parse", "HEAD"]);
                std::fs::write(project.join("canvas-change.txt"), "canvas diff line\n").unwrap();
                git(project, &["add", "canvas-change.txt"]);
                git(
                    project,
                    &[
                        "-c",
                        "user.name=Antislop Test",
                        "-c",
                        "user.email=antislop-test@example.invalid",
                        "commit",
                        "--quiet",
                        "-m",
                        "canvas pointer change",
                    ],
                );
                let result = git(project, &["rev-parse", "HEAD"]);
                *commits.borrow_mut() = (base, result);
            }
        },
        {
            let root = root.clone();
            let commits = commits.clone();
            move |store, conversation| {
                // Seed a multi-row, multi-column DAG so vertical and horizontal panning have range.
                let specs = vec![
                    json!({
                        "id": "c1", "title": "Root analysis", "goal": "Root goal",
                        "kind": "analysis", "change_kind": "none",
                    }),
                    json!({
                        "id": "c2", "title": "Active worker card", "goal": "Working task goal",
                        "kind": "implementation", "change_kind": "code",
                        "depends_on": ["c1"],
                    }),
                    json!({
                        "id": "c3", "title": "Branch alpha", "goal": "Alpha goal",
                        "kind": "analysis", "change_kind": "none",
                        "depends_on": ["c1"],
                    }),
                    json!({
                        "id": "c4", "title": "Branch beta", "goal": "Beta goal",
                        "kind": "analysis", "change_kind": "none",
                        "depends_on": ["c1"],
                    }),
                    json!({
                        "id": "c5", "title": "Leaf gamma", "goal": "Gamma goal",
                        "kind": "analysis", "change_kind": "none",
                        "depends_on": ["c2", "c3"],
                    }),
                    json!({
                        "id": "c6", "title": "Leaf delta", "goal": "Delta goal",
                        "kind": "analysis", "change_kind": "none",
                        "depends_on": ["c3", "c4"],
                    }),
                    json!({
                        "id": "c7", "title": "Final sink", "goal": "Sink goal",
                        "kind": "analysis", "change_kind": "none",
                        "depends_on": ["c5", "c6"],
                    }),
                ];
                seed_tasks_plan(store, conversation, "# Canvas pointer plan", &specs);
                let (base, result) = commits.borrow().clone();
                let state = root.borrow().as_ref().unwrap().join("s");
                let db = open_writable(&state.join("core.db"));
                db.execute(
                    "UPDATE tasks SET status='needs_user', round=1, base=?1, result=?2 \
                 WHERE conversation_id=?3 AND position=1",
                    params![base, result, conversation],
                )
                .unwrap();
                store
                    .append_event(
                        conversation,
                        None,
                        None,
                        "task",
                        &json!({
                            "id": "c1", "status": "approved"
                        }),
                    )
                    .unwrap();
                store
                    .append_event(
                        conversation,
                        None,
                        None,
                        "task",
                        &json!({
                            "id": "c2", "status": "needs_user",
                            "reason": "needs manual recovery"
                        }),
                    )
                    .unwrap();
                store
                    .append_event(
                        conversation,
                        None,
                        None,
                        "agent",
                        &json!({
                            "agent": "worker:c2",
                            "type": "activity",
                            "text": "working on active card"
                        }),
                    )
                    .unwrap();
                // Seed long orchestrator messages so Inspector Recent messages overflows and scrolls.
                let long_msg = (1..=35)
                    .map(|i| format!("Inspector message row {i} with scrollable detail."))
                    .collect::<Vec<_>>()
                    .join("\n");
                store
                    .append_event(
                        conversation,
                        None,
                        None,
                        "message",
                        &json!({
                            "author": "orchestrator",
                            "text": long_msg,
                        }),
                    )
                    .unwrap();
            }
        },
    );

    let mut tui = fixture.foreground(140, 30, Keyboard::Enhanced);
    tui.wait_text("Orchestration");
    if tui.display.find(PLAN_MARKER).is_some() {
        escape(&mut tui);
        gone(&mut tui, PLAN_MARKER);
    }
    helpers::select_orchestrator(&mut tui);

    // 1. Inspector messages wheel scroll.
    let msg_pos = tui.wait_text("Recent messages");
    let before_msg_scroll = tui.display.text();
    for _ in 0..3 {
        tui.mouse(65, msg_pos.0 + 2, msg_pos.1 + 2, true);
    }
    settle(&mut tui);
    assert_ne!(
        tui.display.text(),
        before_msg_scroll,
        "wheeling over Inspector Recent messages did not scroll messages"
    );
    for _ in 0..3 {
        tui.mouse(64, msg_pos.0 + 2, msg_pos.1 + 2, true);
    }
    settle(&mut tui);
    assert_eq!(
        tui.display.text(),
        before_msg_scroll,
        "wheeling back over Inspector Recent messages did not restore scroll"
    );

    // 2. Canvas vertical wheel pan & Shift+wheel horizontal pan.
    let anchor_before = background_anchor(&tui);
    let graph_x = 20;
    let graph_y = 12;
    for _ in 0..4 {
        tui.mouse(65, graph_x, graph_y, true);
    }
    settle(&mut tui);
    let after_v_pan = tui.display.text();
    for _ in 0..4 {
        tui.mouse(64, graph_x, graph_y, true);
    }
    settle(&mut tui);
    // Shift+ScrollDown (65 + 4 = 69) and Shift+ScrollUp (64 + 4 = 68) pan horizontally.
    let before_h_pan = tui.display.text();
    for _ in 0..4 {
        tui.mouse(69, graph_x, graph_y, true);
    }
    settle(&mut tui);
    let after_h_pan = tui.display.text();
    for _ in 0..4 {
        tui.mouse(68, graph_x, graph_y, true);
    }
    settle(&mut tui);
    assert!(
        after_v_pan != before_h_pan || after_h_pan != before_h_pan,
        "Canvas wheel / Shift+wheel panning did not move the graph viewport"
    );
    assert_eq!(
        background_anchor(&tui),
        anchor_before,
        "wheeling back did not restore Canvas anchor"
    );

    // 3. Navigate so `Active worker card` is visible, click it to select, then click Inspector links.
    tui.key(DOWN);
    tui.key(DOWN);
    settle(&mut tui);
    // Select `Root analysis` first so clicking `Active worker card` proves the click selects it.
    if let Some((rx, ry)) = tui.display.find("Root analysis") {
        tui.click(rx + 2, ry);
        settle(&mut tui);
    }
    let (cx, cy) = tui.wait_text("Active worker card");
    tui.click(cx + 2, cy);
    settle(&mut tui);
    tui.wait_text("Recovery actions · u");

    // Click Inspector `Recovery actions · u` link -> opens Task actions modal.
    let (rx, ry) = tui.wait_text("Recovery actions · u");
    tui.click(rx + 2, ry);
    tui.wait_text(UNBLOCK_MARKER);
    escape(&mut tui);
    gone(&mut tui, UNBLOCK_MARKER);

    // Click Inspector `Changes · v` link -> opens Diff View (inside Workbench).
    let (dx, dy) = tui.wait_text("Changes · v");
    tui.click(dx + 2, dy);
    tui.wait_text("canvas-change.txt");
    for _ in 0..4 {
        if tui.display.find("1 Summary").is_none() {
            break;
        }
        escape(&mut tui);
    }
    gone(&mut tui, "1 Summary");

    // Click Inspector `PTY · t` link -> opens Workbench PTY.
    let (px, py) = tui.wait_text("PTY · t");
    tui.click(px + 2, py);
    tui.wait_text("2 PTY");
    // Exit native PTY / Workbench back to Canvas.
    tui.key(b"\x1d");
    settle(&mut tui);
    for _ in 0..4 {
        if tui.display.find("1 Summary").is_none() {
            break;
        }
        escape(&mut tui);
    }
    gone(&mut tui, "1 Summary");
    tui.wait_text("Active worker card");

    // 4. Flip `c2` to `working` with a live task event so the header Now
    // status carries a clickable row, then filter `c2` out (filter to `done`
    // only) and click the `Now` status chip to jump to the filtered card.
    let db = open_writable(&fixture.state.join("core.db"));
    db.execute(
        "INSERT INTO events(conversation_id,turn_id,plan_id,kind,payload,created_ms) \
         VALUES(?1,NULL,NULL,'task',?2,CAST(unixepoch('subsec')*1000 AS INTEGER))",
        params![
            fixture.conversation,
            json!({"id": "c2", "status": "working"}).to_string()
        ],
    )
    .unwrap();
    drop(db);
    // The live event lands in the projection: the inspector chip follows.
    tui.wait_text("Worker · working");
    tui.key(b"f");
    tui.wait_text(FILTER_MARKER);
    let (fx, fy) = tui.wait_text("[ ] done");
    tui.click(fx + 2, fy);
    settle(&mut tui);
    escape(&mut tui);
    gone(&mut tui, FILTER_MARKER);
    settle(&mut tui);
    // The `done`-only filter hides the working `c2` card from the graph.
    gone(&mut tui, "Waiting for work");
    // The `Now` status chip in the header still tracks `c2`; clicking it
    // selects the hidden card and reveals it despite the filter.
    let (nx, ny) = tui.wait_text("ready ·");
    tui.click(nx + 1, ny);
    settle(&mut tui);
    tui.wait_text("Waiting for work");
    tui.wait_text("Active worker card");

    quit(tui, &mut fixture);
}

/// Workbench pointer matrix: sidebar click and wheel, tab clicks, split
/// separator drag, PTY-relative SGR mouse forwarding (verified via
/// `install_interactive_pty_provider` echo), and Conversation comment click.
fn workbench_pointer_matrix() {
    let root_cell: std::rc::Rc<RefCell<Option<PathBuf>>> = std::rc::Rc::new(RefCell::new(None));
    let plan_id: std::rc::Rc<RefCell<String>> = std::rc::Rc::new(RefCell::new(String::new()));
    let mut fixture = Fixture::configured(
        {
            let root_cell = root_cell.clone();
            move |root, _| {
                *root_cell.borrow_mut() = Some(root.to_path_buf());
                providers::install_interactive_pty_provider(root);
            }
        },
        {
            let plan_id = plan_id.clone();
            move |store, conversation| {
                let specs = vec![
                    json!({
                        "id": "wb-1",
                        "title": "Workbench primary task",
                        "goal": "Run live PTY for workbench pointer matrix",
                        "kind": "analysis",
                        "change_kind": "none",
                        "acceptance_criteria": [{"id": "C1", "text": "Verify PTY mouse"}],
                    }),
                    json!({
                        "id": "wb-2",
                        "title": "Workbench secondary task",
                        "goal": "Second sidebar target",
                        "kind": "analysis",
                        "change_kind": "none",
                        "depends_on": ["wb-1"],
                        "acceptance_criteria": [{"id": "C1", "text": "Verify secondary task"}],
                    }),
                ];
                let plan = seed_tasks_plan(store, conversation, "# Workbench pointer plan", &specs);
                store
                    .add_comment(
                        conversation,
                        &antislop::lean::store::Comment {
                            id: 0,
                            plan_id: Some(plan.clone()),
                            target: "worker:wb-1".into(),
                            label: "worker:wb-1".into(),
                            text: "workbench pointer comment".into(),
                            status: "open".into(),
                            message: 0,
                        },
                        |id| format!("Comment #{id}: workbench pointer comment"),
                    )
                    .unwrap();
                *plan_id.borrow_mut() = plan;
            }
        },
    );
    let root = root_cell.borrow().clone().unwrap();
    let pty_log = root.join("pty-events.log");
    let plan = plan_id.borrow().clone();
    resume_plan_rpc(&fixture, &plan);

    let mut tui = fixture.foreground(140, 42, Keyboard::Enhanced);
    tui.wait_text("Workbench primary task");
    tui.wait_text("running ·");

    // Enter Workbench on wb-1 and toggle split PTY (`s`).
    helpers::select_orchestrator(&mut tui);
    tui.key(DOWN);
    tui.key(ENTER);
    tui.wait_text("1 Summary");
    tui.key(b"s");
    tui.wait_text("⋯");
    // The long prompt can scroll the PTY-READY banner out of the pane; the
    // line that follows the prompt stays.
    helpers::wait_for_submits(&mut tui, &fixture.state, 1);
    tui.wait_text("SUBMIT");

    // 1. Sidebar click: click `Workbench secondary task` in the left sidebar.
    let (sb_x, sb_y) = tui.wait_text("Workbench secondary task");
    tui.click(sb_x + 2, sb_y);
    settle(&mut tui);
    tui.wait_text("Second sidebar target");

    // 2. Sidebar wheel: wheel up over the sidebar steps the selection back to wb-1.
    tui.mouse(64, sb_x + 2, sb_y, true);
    tui.wait_text("Run live PTY for workbench pointer matrix");
    settle(&mut tui);

    // 3. Tab clicks: click `Conversation` tab, scroll to top (`gg`) so `follow`
    // pauses on the seeded comment, then click the comment and resolve it.
    let (conv_x, conv_y) = tui.wait_text("Conversation");
    tui.click(conv_x + 2, conv_y);
    settle(&mut tui);
    tui.key(b"gg");
    settle(&mut tui);
    let (cmt_x, cmt_y) = tui.wait_text("workbench pointer comment");
    tui.click(cmt_x + 2, cmt_y);
    settle(&mut tui);
    tui.key(b"r");
    tui.wait_for("clicked comment resolved in store", |_| {
        let db = fixture.db();
        let status: String = db
            .query_row(
                "SELECT status FROM comments WHERE conversation_id=?1 ORDER BY id DESC LIMIT 1",
                params![fixture.conversation],
                |row| row.get(0),
            )
            .unwrap();
        status == "resolved"
    });

    // Click `1 Summary` tab to return to the split Summary + PTY view.
    let (sum_x, sum_y) = tui.wait_text("1 Summary");
    tui.click(sum_x + 2, sum_y);
    tui.wait_text("⋯");

    // 4. Split separator drag: drag `⋯` upward by 5 rows and verify it moved up.
    let (sep_x, sep_y) = tui.wait_text("⋯");
    let target_y = sep_y.saturating_sub(5);
    tui.mouse(0, sep_x, sep_y, true);
    tui.mouse(32, sep_x, target_y, true);
    tui.mouse(0, sep_x, target_y, false);
    settle(&mut tui);
    let (_, new_sep_y) = tui.wait_text("⋯");
    assert!(
        new_sep_y < sep_y,
        "dragging split separator from y={sep_y} to y={target_y} did not move it (now y={new_sep_y})"
    );

    // 5. PTY-relative SGR mouse forwarding: click inside the PTY panel to focus,
    // then click at a known offset and verify the interactive PTY provider echoed
    // PTY-relative 1-based SGR coordinates.
    let (pty_x, pty_y) = tui.wait_text("SUBMIT");
    // Click 4 columns right on that line to focus + forward.
    let click_x = pty_x + 4;
    let click_y = pty_y;
    tui.click(click_x, click_y);
    settle(&mut tui);
    tui.click(click_x, click_y);

    let deadline = Instant::now() + Duration::from_secs(120);
    let mut forwarded = None;
    while Instant::now() < deadline {
        tui.pump_for(Duration::from_millis(50));
        if let Ok(log) = std::fs::read_to_string(&pty_log)
            && let Some(line) = log.lines().find(|line| line.starts_with("MOUSE:0;"))
        {
            forwarded = Some(line.to_owned());
            break;
        }
    }
    let line = forwarded.unwrap_or_else(|| {
        panic!(
            "interactive PTY never received forwarded SGR mouse event; screen:\n{}",
            tui.display.text()
        )
    });
    let parts: Vec<&str> = line.strip_prefix("MOUSE:").unwrap().split(';').collect();
    assert_eq!(parts.len(), 4, "unexpected SGR mouse log format: {line}");
    let rel_x: u16 = parts[1].parse().unwrap();
    let rel_y: u16 = parts[2].parse().unwrap();
    assert!(
        rel_x < click_x + 1 && rel_y < click_y + 1,
        "forwarded mouse coords ({rel_x}, {rel_y}) were not translated relative to PTY panel origin (screen click was ({}, {}))",
        click_x + 1,
        click_y + 1
    );

    // Release native input by clicking the `1 Summary` tab, then quit cleanly.
    let (sum_x, sum_y) = tui.wait_text("1 Summary");
    tui.click(sum_x + 2, sum_y);
    settle(&mut tui);
    quit(tui, &mut fixture);
}

/// Diff View, Plan View, and Direction Dock & keybar pointer matrix.
fn diff_plan_dock_pointer_matrix() {
    let root: std::rc::Rc<RefCell<Option<PathBuf>>> = std::rc::Rc::new(RefCell::new(None));
    let commits: std::rc::Rc<RefCell<(String, String)>> =
        std::rc::Rc::new(RefCell::new((String::new(), String::new())));
    let mut fixture = Fixture::configured(
        {
            let root = root.clone();
            let commits = commits.clone();
            move |owned, project| {
                *root.borrow_mut() = Some(owned.to_path_buf());
                let base = git(project, &["rev-parse", "HEAD"]);
                let alpha = (1..=45)
                    .map(|i| format!("alpha-line-{i}"))
                    .collect::<Vec<_>>()
                    .join("\n")
                    + "\n";
                std::fs::write(project.join("alpha.txt"), alpha).unwrap();
                std::fs::write(project.join("beta.txt"), "beta-unique-payload\n").unwrap();
                git(project, &["add", "alpha.txt", "beta.txt"]);
                git(
                    project,
                    &[
                        "-c",
                        "user.name=Antislop Test",
                        "-c",
                        "user.email=antislop-test@example.invalid",
                        "commit",
                        "--quiet",
                        "-m",
                        "two-file diff fixture",
                    ],
                );
                let result = git(project, &["rev-parse", "HEAD"]);
                *commits.borrow_mut() = (base, result);
            }
        },
        {
            let root = root.clone();
            let commits = commits.clone();
            move |store, conversation| {
                let doc = (1..=40)
                    .map(|i| format!("Plan description line {i} for split-pane scrolling."))
                    .collect::<Vec<_>>()
                    .join("\n");
                let specs = vec![
                    json!({
                        "id": "dp-1",
                        "title": "Diff and plan primary task",
                        "goal": "Deliver alpha and beta files",
                        "kind": "implementation",
                        "change_kind": "code",
                    }),
                    json!({
                        "id": "dp-2",
                        "title": "Plan second task",
                        "goal": "Second task node in plan graph",
                        "kind": "analysis",
                        "change_kind": "none",
                        "depends_on": ["dp-1"],
                    }),
                ];
                seed_tasks_plan(
                    store,
                    conversation,
                    &format!("# Pointer plan\n\n{doc}"),
                    &specs,
                );
                let (base, result) = commits.borrow().clone();
                let state = root.borrow().as_ref().unwrap().join("s");
                let db = open_writable(&state.join("core.db"));
                db.execute(
                    "UPDATE tasks SET status='needs_user', round=1, base=?1, result=?2 \
                     WHERE conversation_id=?3 AND position=0",
                    params![base, result, conversation],
                )
                .unwrap();
            }
        },
    );

    let mut tui = fixture.foreground(140, 34, Keyboard::Enhanced);
    tui.wait_text("Diff and plan primary task");

    // -----------------------------------------------------------------------
    // 1. Plan View: split pane clicks (Description, Tasks, Bottom button/Regime) & wheel
    // -----------------------------------------------------------------------
    if tui.display.find(PLAN_MARKER).is_none() {
        tui.key(b"p");
    }
    tui.wait_text(PLAN_MARKER);
    settle(&mut tui);

    // Click a Description line and wheel over Description pane.
    let (doc_x, doc_y) = tui.wait_text("Plan description line 1");
    tui.click(doc_x + 2, doc_y + 2);
    settle(&mut tui);
    let before_doc_wheel = tui.display.text();
    for _ in 0..8 {
        tui.mouse(65, doc_x + 2, doc_y + 2, true);
    }
    settle(&mut tui);
    assert_ne!(
        tui.display.text(),
        before_doc_wheel,
        "Plan View wheel over Description pane did not scroll"
    );

    // Click second task node in the Tasks pane and verify focus/selection moves to it.
    let (t2_x, t2_y) = tui.wait_text("Plan second task");
    tui.click(t2_x + 2, t2_y);
    settle(&mut tui);
    tui.wait_text("Second task node in plan graph");

    // Click a bottom button (`Comment`) -> opens Comment Editor over Plan View.
    if let Some((bx, by)) = tui.display.find("Comment") {
        tui.click(bx + 1, by);
        tui.wait_text(EDITOR_MARKER);
        escape(&mut tui);
        gone(&mut tui, EDITOR_MARKER);
    }
    // Close Plan View.
    for _ in 0..3 {
        if tui.display.find(PLAN_MARKER).is_none() {
            break;
        }
        escape(&mut tui);
    }
    gone(&mut tui, PLAN_MARKER);

    // -----------------------------------------------------------------------
    // 2. Diff View: file pane click, diff wheel scroll, hunk/line click
    // -----------------------------------------------------------------------
    tui.key(DOWN);
    tui.key(b"v");
    tui.wait_text("alpha.txt");
    tui.wait_text("beta.txt");
    settle(&mut tui);

    // File pane click: click `beta.txt` -> diff switches to beta.txt.
    let (beta_x, beta_y) = tui.wait_text("beta.txt");
    tui.click(beta_x + 1, beta_y);
    tui.wait_text("beta-unique-payload");

    // Click back on `alpha.txt`.
    let (alpha_x, alpha_y) = tui.wait_text("alpha.txt");
    tui.click(alpha_x + 1, alpha_y);
    let (line5_x, line5_y) = tui.wait_text("alpha-line-5");

    // Hunk/line click: click `alpha-line-5`, then press `c` -> comment editor anchors to `:5`.
    tui.click(line5_x + 2, line5_y);
    settle(&mut tui);
    tui.key(b"c");
    tui.wait_text("alpha.txt:5");
    escape(&mut tui);
    gone(&mut tui, EDITOR_MARKER);

    // Diff wheel scroll: wheel down over the diff lines pane -> later lines appear.
    let before_diff_wheel = tui.display.text();
    for _ in 0..32 {
        tui.mouse(65, line5_x + 2, line5_y, true);
    }
    settle(&mut tui);
    assert_ne!(
        tui.display.text(),
        before_diff_wheel,
        "wheeling over Diff View lines pane did not scroll"
    );
    tui.wait_text("alpha-line-36");
    for _ in 0..4 {
        if tui.display.find("SESSION TASKS").is_none() && tui.display.find("alpha.txt").is_none() {
            break;
        }
        escape(&mut tui);
    }
    gone(&mut tui, "SESSION TASKS");
    tui.wait_text("Orchestration");

    // -----------------------------------------------------------------------
    // 3. Direction Dock & keybar: Cancel/Send clicks and keybar action clicks
    // -----------------------------------------------------------------------
    tui.key(b"i");
    tui.paste("dock click payload");
    tui.wait_text("dock click payload");

    // Click `Cancel` button in Direction Dock -> exits composer, preserves draft.
    let (cancel_x, cancel_y) = tui.wait_text("Cancel");
    tui.click(cancel_x + 1, cancel_y);
    settle(&mut tui);

    // Refocus composer -> draft is still there; click `Send` button -> sends message.
    tui.key(b"i");
    tui.wait_text("dock click payload");
    let (send_x, send_y) = tui.wait_text("Send");
    tui.click(send_x + 1, send_y);
    tui.wait_for("Send button submitted draft", |_| {
        fixture.sent_count("dock click payload") == 1
    });
    escape(&mut tui);

    // Keybar action clicks: click `? help` on the bottom keybar -> opens Help.
    let (help_x, help_y) = tui.wait_text("? help");
    tui.click(help_x + 1, help_y);
    tui.wait_text(HELP_MARKER);
    escape(&mut tui);
    gone(&mut tui, HELP_MARKER);

    // Click `space pause` on the bottom keybar -> pauses workflow (`paused ·`).
    let (pause_x, pause_y) = tui.wait_text("space pause");
    tui.click(pause_x + 1, pause_y);
    tui.wait_text("paused ·");

    quit(tui, &mut fixture);
}
