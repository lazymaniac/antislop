//! Command Palette, Pickers, Multi-Project switching, Search surfaces and
//! dual-frontend observer control (UI-PK-001..006 and gap UI-PK-007).
//!
//! Every case drives the Cargo-built `antislop chat` on its controlling PTY
//! and asserts the concrete outcome the UI-E2E contract requires: filtered
//! command lists, per-session state isolation, deletion bound to the exact
//! session id, project badges across two live daemons, search jumps, and
//! the observer lease handoff.

use crate::support::helpers::{
    BACKSPACE, CTRL_R, ENTER, ESC, PAGE_UP, escape, leave_autofocused_composer, settle,
};
use crate::support::{Fixture, FixtureOptions, Keyboard, MultiProjectFixture, cases, providers};
use antislop::lean::daemon::{ConversationRequest, Request};
use antislop::lean::store::Store;
use serde_json::json;
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

const DELETE: &[u8] = b"\x1b[3~";

cases! {
    ui_pk_001_command_palette => ("UI-PK-001", "core_vs_extended", ui_pk_001);
    ui_pk_002_conversation_switcher => ("UI-PK-002", "per_session_isolation", ui_pk_002);
    ui_pk_003_session_deletion => ("UI-PK-003", "delete_and_active_protection", ui_pk_003);
    ui_pk_004_project_switcher => ("UI-PK-004", "badges_and_arbitrary_paths", ui_pk_004);
    ui_pk_005_search_surfaces => ("UI-PK-005", "history_canvas_recipient", ui_pk_005);
    ui_pk_006_observer_mode => ("UI-PK-006", "observer_badge_and_take_control", ui_pk_006);
    ui_pk_007_palette_extended_actions => ("UI-PK-007", "extended_workflow_actions", ui_pk_007);
}

/// One proposed plan task so the Canvas, Flow editor and Diff surfaces have
/// a real work unit to act on.
fn seed_plan(store: &Store, conversation: &str, id: &str, title: &str) {
    let spec = json!({
        "id": id, "title": title,
        "goal": "Verify the palette and picker surfaces", "kind": "analysis",
        "change_kind": "none",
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
            &json!({"plan": plan, "document": "# Palette plan witness", "tasks": [spec]}),
        )
        .unwrap();
}

/// Captures the fixture project directory so a seeded sibling conversation
/// can belong to the same canonical project the switcher lists.
fn project_capture() -> Rc<RefCell<Option<std::path::PathBuf>>> {
    Rc::new(RefCell::new(None))
}

fn remember_project(captured: &Rc<RefCell<Option<std::path::PathBuf>>>, project: &Path) {
    *captured.borrow_mut() = Some(project.to_path_buf());
}

fn ui_pk_001() {
    let mut fixture = Fixture::new(|_, _| {});
    let mut fg = fixture.foreground(160, 50, Keyboard::Degraded);
    leave_autofocused_composer(&mut fg);
    fg.assert_active();

    // Focus composer with `i` and type an unsent draft to verify Esc keeps it.
    fg.key(b"i");
    fg.key(b"unsent draft text");
    fg.wait_text("unsent draft text");

    // `:` with an empty query lists the concise core actions only: the
    // extended workflow and flow-editor commands are hidden.
    escape(&mut fg);
    fg.key(b":");
    fg.wait_text("Approvals: you decide what agents may do");
    fg.wait_text("Take control");
    assert!(
        fg.display.find("Flow editor").is_none(),
        "empty query must not expose extended commands"
    );
    assert!(
        fg.display.find("Rigor:").is_none(),
        "empty query must not expose extended commands"
    );

    // A query expands the search across extended commands (substring match).
    fg.key(b"flow");
    fg.wait_text("> flow");
    fg.wait_text("Flow editor: edit selected task contract");
    assert!(
        fg.display.find("Approvals: you decide").is_none(),
        "a query must filter out non-matching core actions"
    );

    // Multi-word substring filtering matches every word and resets the list.
    for _ in 0..4 {
        fg.key(BACKSPACE);
    }
    fg.key(b"rigor feat");
    fg.wait_text("> rigor feat");
    fg.wait_text("Rigor: feature");
    assert!(
        fg.display.find("Rigor: refactoring").is_none(),
        "multi-word query must exclude non-matching rigor levels"
    );

    // Backspace is grapheme-safe: clearing the query keeps matching live.
    for _ in 0..10 {
        fg.key(BACKSPACE);
    }
    fg.key(b"plan");
    fg.wait_text("> plan");
    fg.wait_text("Plan: accept proposed plan");

    // `?` is part of the query, not a help key; Backspace removes it.
    fg.key(b"?");
    fg.wait_text("> plan?");
    assert!(
        fg.display.find("help · Esc closes").is_none(),
        "a picker query must not open Help"
    );
    fg.key(BACKSPACE);
    fg.wait_text("> plan");

    // Esc closes the Palette and preserves the unsent composer draft.
    escape(&mut fg);
    fg.key(b"i");
    fg.wait_text("unsent draft text");
}

fn ui_pk_002() {
    // Session A carries a long transcript with a tail anchor; session B
    // carries its own pending decision. `n` then adds session C.
    let captured = project_capture();
    let sink = captured.clone();
    let mut fixture = Fixture::with_options(
        FixtureOptions::default(),
        move |_, project| remember_project(&sink, project),
        move |store, conversation| {
            store
                .add_message(conversation, "user", "ACTIVE-session-A goal")
                .unwrap();
            for index in 0..60 {
                store
                    .add_message(conversation, "user", &format!("filler-{index:02} pad line"))
                    .unwrap();
            }
            store
                .add_message(conversation, "user", "A-tail-anchor latest message")
                .unwrap();
            let project = captured.borrow().clone().unwrap().canonicalize().unwrap();
            let conversation_b = store
                .create_conversation(&project.to_string_lossy())
                .unwrap();
            store
                .add_message(&conversation_b.id, "user", "isolation-target-B goal")
                .unwrap();
            store
                .append_event(
                    &conversation_b.id,
                    None,
                    None,
                    "user_decision_requested",
                    &json!({
                        "id": "isolation-decision",
                        "context": "Per-session decision queue fixture.",
                        "question": "Isolation decision question?",
                        "options": [{"label": "Allow"}, {"label": "Reject"}]
                    }),
                )
                .unwrap();
        },
    );

    let mut fg = fixture.foreground(160, 50, Keyboard::Degraded);
    fg.assert_active();

    // Session A keeps a composer draft; Esc only moves focus off the
    // composer, never discarding the draft.
    fg.key(b"i");
    fg.key(b"draft-A");
    fg.wait_text("draft-A");
    escape(&mut fg);

    // Switch into session B through the Conversation Switcher: its decision
    // queue head arrives, and A's draft does not leak in.
    fg.key(b"o");
    fg.wait_text("switch conversation");
    fg.key(b"isolation-target-B");
    fg.wait_text("isolation-target-B");
    fg.key(ENTER);
    fg.wait_text("Isolation decision question?");
    settle(&mut fg);
    assert!(
        fg.display.find("draft-A").is_none(),
        "A's draft must not follow into B"
    );

    // Back to session A: the composer draft returns and B's decision queue
    // does not follow.
    fg.key(b"o");
    fg.wait_text("switch conversation");
    fg.key(b"ACTIVE-session-A");
    fg.wait_text("ACTIVE-session-A");
    fg.key(ENTER);
    fg.key(b"i");
    fg.wait_text("draft-A");
    assert!(
        fg.display.find("Isolation decision question?").is_none(),
        "B's decision queue must not follow into A"
    );

    // `n` creates session C directly; it opens with a clean composer.
    escape(&mut fg);
    fg.key(b"n");
    // The daemon creates the session; until it opens, keys still go to A.
    fg.wait_for("session C opens clean", |display| {
        display.find("New session").is_some() && display.find("draft-A").is_none()
    });
    settle(&mut fg);
    fg.key(b"i");
    fg.key(b"draft-C");
    fg.wait_text("draft-C");

    // C's draft survives a trip through A, proving per-session composer
    // isolation in both directions.
    escape(&mut fg);
    fg.key(b"o");
    fg.wait_text("switch conversation");
    fg.key(b"ACTIVE-session-A");
    fg.wait_text("ACTIVE-session-A");
    fg.key(ENTER);
    fg.key(b"i");
    fg.wait_text("draft-A");
    escape(&mut fg);
    fg.key(b"o");
    fg.wait_text("switch conversation");
    fg.key(b"New session");
    fg.wait_text("New session");
    fg.key(ENTER);
    fg.key(b"i");
    fg.wait_text("draft-C");

    // Scroll isolation: open A's Conversation workbench, scroll away from
    // the tail anchor, visit C, and return — the scroll position is kept.
    escape(&mut fg);
    fg.key(b"o");
    fg.wait_text("switch conversation");
    fg.key(b"ACTIVE-session-A");
    fg.wait_text("ACTIVE-session-A");
    fg.key(ENTER);
    fg.key(b"i");
    fg.wait_text("draft-A");
    escape(&mut fg);
    fg.key(b"w");
    fg.wait_text("Conversation");
    fg.key(PAGE_UP);
    fg.key(PAGE_UP);
    fg.key(PAGE_UP);
    fg.wait_for("A tail scrolled away", |display| {
        display.find("A-tail-anchor latest message").is_none()
    });
    fg.key(b"o");
    fg.wait_text("switch conversation");
    fg.key(b"New session");
    fg.wait_text("New session");
    fg.key(ENTER);
    fg.key(b"i");
    fg.wait_text("draft-C");
    escape(&mut fg);
    fg.key(b"o");
    fg.wait_text("switch conversation");
    fg.key(b"ACTIVE-session-A");
    fg.wait_text("ACTIVE-session-A");
    fg.key(ENTER);
    fg.wait_text("Conversation");
    settle(&mut fg);
    assert!(
        fg.display.find("A-tail-anchor latest message").is_none(),
        "A's scroll position must be preserved per session"
    );

    // Search-query isolation: filter A's workbench records with a marker
    // query, visit C, and return — the query is restored per session.
    fg.key(b"/");
    fg.key(b"zzq-search-marker");
    fg.key(ENTER);
    fg.wait_text("Filter: zzq-search-marker");
    fg.key(b"o");
    fg.wait_text("switch conversation");
    fg.key(b"New session");
    fg.wait_text("New session");
    fg.key(ENTER);
    fg.wait_for("C has no workbench filter", |display| {
        display.find("zzq-search-marker").is_none()
    });
    escape(&mut fg);
    fg.key(b"o");
    fg.wait_text("switch conversation");
    fg.key(b"ACTIVE-session-A");
    fg.wait_text("ACTIVE-session-A");
    fg.key(ENTER);
    fg.wait_text("Filter: zzq-search-marker");
}

fn ui_pk_003() {
    // A deletable session B with a known id and goal marker.
    let deleted_id: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let capture = deleted_id.clone();
    let project_dir = project_capture();
    let sink = project_dir.clone();
    let mut fixture = Fixture::with_options(
        FixtureOptions::default(),
        move |_, project| remember_project(&sink, project),
        move |store, conversation| {
            store
                .add_message(conversation, "user", "ACTIVE-session-A delete guard")
                .unwrap();
            let project = project_dir
                .borrow()
                .clone()
                .unwrap()
                .canonicalize()
                .unwrap();
            let conversation_b = store
                .create_conversation(&project.to_string_lossy())
                .unwrap();
            store
                .add_message(&conversation_b.id, "user", "delete-target-session-B goal")
                .unwrap();
            *capture.borrow_mut() = Some(conversation_b.id);
        },
    );

    let mut fg = fixture.foreground(160, 50, Keyboard::Degraded);
    fg.assert_active();
    let target_id = deleted_id.borrow().clone().expect("seeded id");

    // Open the Conversation Switcher and filter to the active session: its
    // title is marked (current). Deleting it is blocked with a clear notice.
    fg.key(b"o");
    fg.wait_text("switch conversation");
    fg.key(b"ACTIVE-session-A");
    fg.wait_text("(current)");
    fg.key(DELETE);
    fg.wait_text("y confirm");
    fg.key(b"y");
    settle(&mut fg);
    assert!(
        fg.display.find("y confirm").is_none(),
        "the blocked confirmation must clear"
    );
    assert!(
        fg.display.find("switch conversation").is_some(),
        "the blocked deletion must keep the switcher open"
    );
    // The active session survives the blocked deletion.
    let db = fixture.db();
    let active_exists: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM conversations WHERE id=?1",
            [fixture.conversation.as_str()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(active_exists, 1, "the active session must not be deleted");

    // Filter to session B: Del opens the confirmation bound to that exact row.
    for _ in 0..17 {
        fg.key(BACKSPACE);
    }
    fg.key(b"delete-target");
    fg.wait_text("delete-target-session-B goal");
    fg.key(DELETE);
    fg.wait_text("y confirm");

    // n cancels the confirmation without deleting.
    fg.key(b"n");
    fg.wait_for("confirmation cancelled", |display| {
        display.find("y confirm").is_none()
    });
    assert!(
        fg.display.find("delete-target-session-B goal").is_some(),
        "cancelling must not delete the session"
    );

    // Del then y confirms the deletion of that exact row: the switcher drops
    // it and the daemon removes precisely that session id.
    fg.key(DELETE);
    fg.wait_text("y confirm");
    fg.key(b"y");
    fg.wait_for("deleted session leaves the list", |display| {
        display.find("delete-target-session-B goal").is_none()
    });
    let db = fixture.db();
    let remaining: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM conversations WHERE id=?1",
            [&target_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 0, "the confirmed session must be deleted");
    // The other session is untouched.
    let active_remaining: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM conversations WHERE id=?1",
            [fixture.conversation.as_str()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(active_remaining, 1, "the active session must survive");
}

fn ui_pk_004() {
    // Project 1 keeps a proposed plan so its conversation waits for the user;
    // project 0 gets a live orchestrator turn so its conversation is working.
    let mut mp = MultiProjectFixture::with_seeds(
        |_, _| {},
        |store, conversation| {
            seed_plan(store, conversation, "mp-badge-task", "Badge fixture task");
        },
    );
    let root = mp.project_dir(0).parent().unwrap().to_path_buf();
    providers::install_interactive_pty_provider(&root);
    mp.client(0)
        .call(&Request::Conversation(ConversationRequest::Send {
            conversation: mp.conversation(0).to_string(),
            operation_id: None,
            text: "keep the fixture orchestrator busy".into(),
            to: None,
            images: vec![],
        }))
        .unwrap();

    let mut fg = mp.foreground(0, 160, 50, Keyboard::Degraded);
    fg.assert_active();

    // A project draft, isolated from the other project's composer.
    fg.key(b"i");
    fg.key(b"p0-draft");
    fg.wait_text("p0-draft");

    // The Project Switcher lists the live project and remembers p1 unopened.
    escape(&mut fg);
    fg.key(b"O");
    fg.wait_text("projects · Enter open · type a path");
    fg.wait_text("(not open)");

    // Switch to the second live daemon by typing its path.
    fg.key(b"/p1");
    fg.key(ENTER);
    fg.wait_text("antislop  p1");
    fg.wait_for("p1 composer is clean", |display| {
        display.find("p0-draft").is_none()
    });
    // Its proposed plan opens by itself once the session has loaded.
    fg.wait_text("Tasks (b)");
    escape(&mut fg);
    fg.key(b"i");
    fg.wait_text("enter send");
    fg.key(b"p1-draft");
    fg.wait_text("p1-draft");

    // Reopen the switcher: p1 is current with an attention badge (its
    // proposed conversation) and p0 shows the working badge for its live
    // orchestrator turn.
    escape(&mut fg);
    fg.key(b"O");
    fg.wait_text("projects · Enter open · type a path");
    fg.wait_text("(current)");
    fg.wait_text("!1");
    fg.wait_text("●1");

    // Switching back restores project 0 and its own draft.
    fg.key(b"/p0");
    fg.key(ENTER);
    fg.wait_text("antislop  p0");
    settle(&mut fg);
    fg.key(b"i");
    fg.wait_text("p0-draft");

    // Opening the arbitrary unopened directory works: it becomes the current
    // project with its own conversation.
    let unopened = mp.unopened_dir().to_string_lossy().to_string();
    escape(&mut fg);
    fg.key(b"O");
    fg.key(unopened.as_bytes());
    fg.wait_text("Open /");
    fg.key(ENTER);
    fg.wait_text("antislop  unopened");
    settle(&mut fg);
    leave_autofocused_composer(&mut fg);
    fg.key(b"O");
    fg.wait_text("projects · Enter open · type a path");
    fg.key(b"/unopened");
    fg.wait_text("(current)");
    escape(&mut fg);

    // An invalid path surfaces the raw error without crashing. The workbench
    // footer renders the notice verbatim.
    fg.key(b"w");
    fg.wait_text("Conversation");
    fg.key(b"O");
    fg.key(b"/nonexistent/antislop/invalid/path");
    fg.wait_text("Open /nonexistent");
    fg.key(ENTER);
    fg.wait_text("No such file or directory");
    escape(&mut fg);

    mp.stop();
}

fn ui_pk_005() {
    let mut fixture = Fixture::new(|store, conversation| {
        for index in 0..10 {
            store
                .add_message(conversation, "user", &format!("filler-{index:02} pad line"))
                .unwrap();
        }
        // Outside the graph inspector's nine recent messages, inside the
        // workbench Conversation viewport that the jump opens.
        store
            .add_message(conversation, "user", "needle-alpha history entry")
            .unwrap();
        for index in 10..60 {
            store
                .add_message(conversation, "user", &format!("filler-{index:02} pad line"))
                .unwrap();
        }
        seed_plan(store, conversation, "pk-search-task", "Search target task");
    });

    let mut fg = fixture.foreground(160, 50, Keyboard::Degraded);
    fg.assert_active();

    // The needle is not on screen before the search.
    fg.wait_for("needle initially off-screen", |display| {
        display.find("needle-alpha history entry").is_none()
    });

    // 1. `F` history search: the picker lists the matching entry (which
    // was not on screen), and Enter opens the Session Workbench Conversation
    // transcript at the searched history.
    fg.key(b"F");
    fg.wait_text("search conversation");
    fg.key(b"needle-alpha");
    fg.wait_text("needle-alpha history entry");
    fg.key(ENTER);
    fg.wait_for("history picker closed", |display| {
        display.find("search conversation").is_none()
    });
    fg.wait_text("3 Conversation");
    fg.wait_text("sent ·");

    // 2. Canvas "/" agent finder selects and reveals the chosen stage.
    escape(&mut fg);
    fg.wait_text("Search target task");
    fg.key(b"/");
    fg.wait_text("find agent");
    fg.key(b"search");
    fg.key(ENTER);
    fg.wait_for("agent picker closed", |display| {
        display.find("find agent").is_none()
    });
    // The selection is real: the Flow editor edits the selected stage.
    fg.key(b"e");
    fg.wait_text("Flow Editor");
    fg.wait_text("pk-search-task");
    fg.key(ESC);
    settle(&mut fg);

    // 3. Ctrl+R recipient picker sets the recipient without clearing the draft.
    fg.key(b"i");
    fg.key(b"keep my draft");
    fg.wait_text("keep my draft");
    fg.key(CTRL_R);
    fg.wait_text("message recipient");
    fg.key(b"all");
    fg.key(ENTER);
    fg.wait_text("@all keep my draft");
}

fn ui_pk_006() {
    let mut fixture = Fixture::new(|_, _| {});
    let mut fg1 = fixture.foreground(160, 50, Keyboard::Degraded);
    leave_autofocused_composer(&mut fg1);
    fg1.assert_active();

    // Client 1 claims the conversation lease with a Change (the approval mode;
    // pause is refused while there is nothing to pause) and keeps an unsent
    // draft behind it.
    fg1.key(b":");
    fg1.key(b"Approvals: you decide");
    fg1.key(ENTER);
    settle(&mut fg1);
    fg1.key(b"i");
    fg1.key(b"fg1-draft");
    fg1.wait_text("fg1-draft");
    escape(&mut fg1);

    // Client 2 attaches as observer and shows the observer header badge.
    let mut fg2 = fixture.foreground(160, 50, Keyboard::Degraded);
    leave_autofocused_composer(&mut fg2);
    fg2.assert_active();
    fg2.wait_text("observer ·");

    // A write attempt from the observer is rejected with the raw observer
    // error and does not mutate state.
    fg2.key(b"i");
    fg2.key(b"observer-attempt");
    fg2.key(ENTER);
    fg2.wait_text("observer: another frontend controls this conversation");
    assert_eq!(
        fixture.sent_count("observer-attempt"),
        0,
        "the rejected observer write must not create a message"
    );

    // Take control transfers the lease: the observer badge clears on client 2.
    escape(&mut fg2);
    fg2.key(b":");
    fg2.key(b"Take control");
    fg2.key(ENTER);
    fg2.wait_for("observer badge cleared", |display| {
        display.find("observer ·").is_none()
    });

    // Client 1 cleanly degrades to observer without losing its draft.
    fg1.wait_text("observer ·");
    fg1.key(b"i");
    fg1.wait_text("fg1-draft");
}

fn ui_pk_007() {
    let mut fixture = Fixture::new(|store, conversation| {
        seed_plan(
            store,
            conversation,
            "ui-pk-007-task",
            "UI-PK-007 palette task",
        );
    });
    let mut fg = fixture.foreground(160, 50, Keyboard::Degraded);
    fg.assert_active();

    // The proposed plan opens by itself once the session has loaded, over
    // whatever is open by then.
    fg.wait_text("Palette plan witness");
    escape(&mut fg);

    // Select the seeded task on the Canvas so the task-scoped actions have
    // a target.
    fg.key(b"/");
    fg.wait_text("find agent");
    fg.key(b"pk-007");
    fg.key(ENTER);
    fg.wait_for("agent picker closed", |display| {
        display.find("find agent").is_none()
    });

    // The Command Palette executes the extended Pause action: the session
    // enters the paused state.
    fg.key(b":");
    fg.key(b"Pause");
    fg.key(ENTER);
    fg.wait_text("paused");

    // ...and the extended Continue action returns it to running.
    fg.key(b":");
    fg.key(b"Continue");
    fg.key(ENTER);
    fg.wait_for("execution resumed", |display| {
        display.find("paused").is_none()
    });

    // The Configuration action opens the editor.
    fg.key(b"C");
    fg.wait_text("Configuration (project)");
    escape(&mut fg);

    // The Filter action opens the graph filter menu.
    fg.key(b"f");
    fg.wait_text("Graph filters");
    escape(&mut fg);

    // The Comment action opens the comment editor for the selection.
    fg.key(b"c");
    fg.wait_text("Enter send · Alt+Enter newline · Esc cancel");
    escape(&mut fg);

    // The Plan action opens the current plan document.
    fg.key(b"p");
    fg.wait_text("Palette plan witness");
    escape(&mut fg);

    // The Plans action opens the plan history browser.
    fg.key(b"h");
    fg.wait_text("Plan history");
    escape(&mut fg);

    // The Diff action opens the selected task's diff: the daemon's raw
    // reason for the missing change is surfaced verbatim.
    fg.key(b"v");
    fg.wait_text("Error loading changes: task ui-pk-007-task has no change");
    escape(&mut fg);
    settle(&mut fg);

    // The Command Palette executes the extended Steer action: the selected
    // task's agent surface opens for steering.
    fg.key(b":");
    fg.key(b"Steer");
    fg.key(ENTER);
    fg.wait_text("UI-PK-007 palette task");
    escape(&mut fg);
    settle(&mut fg);
}
