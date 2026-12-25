//! Plan View, Plan Comments, Plan Revisions, Plan Rejection, and Plan History
//! E2E cases (`UI-PL-001`..`UI-PL-005`).
//!
//! Every case drives the real Cargo-built `antislop chat` binary on a
//! controlling PTY against a live fixture daemon, asserting both visible
//! terminal frames and durable SQLite state.

use crate::faults::{Phase, Relay, Selector};
use crate::support::{
    Fixture, Keyboard, cases,
    helpers::{
        self, CTRL_K, CTRL_L, CTRL_O, CTRL_P, DOWN, ENTER, F4, F7, PAGE_DOWN, PAGE_UP, TAB, UP,
    },
    providers,
};
use antislop::lean::{
    content::Content,
    store::{Comment, Store},
};
use serde_json::{Value, json};
use std::time::Duration;
use unicode_segmentation::UnicodeSegmentation;

const SHIFT_RIGHT: &[u8] = b"\x1b[1;2C";
const SHIFT_DOWN: &[u8] = b"\x1b[1;2B";
const CTRL_D: &[u8] = b"\x04";
const CTRL_U: &[u8] = b"\x15";
const HOME: &[u8] = b"\x1b[H";

cases! {
    ui_pl_001_responsive_layout_and_navigation => (
        "UI-PL-001",
        "responsive-layout-and-navigation",
        pl_001_responsive_layout_and_navigation
    );
    ui_pl_001_empty_tasks_full_width => (
        "UI-PL-001",
        "empty-tasks-full-width",
        pl_001_empty_tasks_full_width
    );
    ui_pl_002_comments_and_accept_guard => (
        "UI-PL-002",
        "comments-and-accept-guard",
        pl_002_comments_and_accept_guard
    );
    ui_pl_003_review_revision_and_accept => (
        "UI-PL-003",
        "review-revision-and-accept",
        pl_003_review_revision_and_accept
    );
    ui_pl_004_rejection_cancel_vs_submit => (
        "UI-PL-004",
        "rejection-cancel-vs-submit",
        pl_004_rejection_cancel_vs_submit
    );
    ui_pl_005_plan_history_readonly_and_stale_discard => (
        "UI-PL-005",
        "readonly-paging-and-stale-discard",
        pl_005_readonly_paging_and_stale_discard
    );
    ui_pl_005_plan_history_empty_and_fetch_error => (
        "UI-PL-005",
        "empty-and-fetch-error",
        pl_005_empty_and_fetch_error
    );
}

fn task_spec(id: &str, title: &str, goal: &str, depends_on: &[&str]) -> Value {
    json!({
        "id": id,
        "title": title,
        "goal": goal,
        "kind": "analysis",
        "change_kind": "none",
        "depends_on": depends_on,
        "acceptance_criteria": [{"id": "C1", "text": format!("Verify {title}")}],
        "reviewer": {"summary": format!("Review {title}")},
    })
}

fn seed_proposed_plan(
    store: &Store,
    conversation: &str,
    document: &str,
    specs: &[Value],
) -> String {
    let run = store
        .create_scope(conversation, "Plan fixture scope")
        .unwrap();
    let tasks = store.add_plan(conversation, specs).unwrap();
    let plan = tasks[0].plan_id.clone();
    store.bind_plan_scope(conversation, &plan, &run.id).unwrap();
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

fn plan_statuses(fixture: &Fixture, plan_id: &str) -> Vec<String> {
    let db = fixture.db();
    let mut stmt = db
        .prepare("SELECT status FROM tasks WHERE plan_id = ?1 ORDER BY rowid")
        .unwrap();
    stmt.query_map([plan_id], |row| row.get::<_, String>(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn all_comments(fixture: &Fixture) -> Vec<(i64, String, String, String)> {
    let db = fixture.db();
    let content = Content::new(&fixture.state.join("core.db"));
    let mut stmt = db
        .prepare(
            "SELECT id, target, text, status FROM comments WHERE conversation_id = ?1 ORDER BY id",
        )
        .unwrap();
    stmt.query_map([&fixture.conversation], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            content.sql_text(row, 2)?,
            row.get::<_, String>(3)?,
        ))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn latest_plan_id(fixture: &Fixture) -> Option<String> {
    let db = fixture.db();
    db.query_row(
        "SELECT plan_id FROM tasks WHERE conversation_id = ?1 ORDER BY rowid DESC LIMIT 1",
        [&fixture.conversation],
        |row| row.get::<_, String>(0),
    )
    .ok()
}

// ---------------------------------------------------------------------------
// UI-PL-001: Responsive Plan View Layout & Navigation
// ---------------------------------------------------------------------------

fn pl_001_responsive_layout_and_navigation() {
    let doc = (1..=35)
        .map(|i| format!("Plan prose line {i:02} describing architecture details."))
        .collect::<Vec<_>>()
        .join("\n");
    let full_doc = format!("# Architecture Plan\n\n{doc}\n\nFINAL-PROSE-SENTINEL");

    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![
            task_spec("t1", "Foundation", "Build foundation layer", &[]),
            task_spec("t2", "Storage", "Build storage layer", &["t1"]),
            task_spec("t3", "API", "Build API layer", &["t2"]),
            task_spec("t4", "Metrics", "Build metrics layer", &["t1"]),
            task_spec(
                "t5",
                "Integration",
                "Integrate storage and metrics",
                &["t2", "t4"],
            ),
            task_spec("t6", "Verification", "Run end-to-end checks", &["t5"]),
        ];
        seed_proposed_plan(store, conversation, &full_doc, &specs);
    });

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    tui.wait_text("Architecture Plan");
    tui.assert_active();

    // Verify closing and reopening Plan View via Ctrl+L.
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "Architecture Plan");
    tui.key(CTRL_L);
    tui.wait_text("Architecture Plan");

    // 1. At 160x50 (width >= 100): side-by-side layout.
    let (desc_x, desc_y) = tui.wait_text("Description (v)");
    let (tasks_x, tasks_y) = tui.wait_text("Tasks (v)");
    assert_eq!(
        desc_y, tasks_y,
        "at 160x50 Description and Tasks must be side-by-side on the same row"
    );
    assert!(
        tasks_x > desc_x,
        "Tasks pane ({tasks_x}) must render to the right of Description ({desc_x})"
    );

    // Verify document navigation: G / End reaches bottom sentinel, g / Home returns to top.
    tui.key(b"G");
    tui.wait_text("FINAL-PROSE-SENTINEL");
    tui.key(b"g");
    tui.wait_text("Architecture Plan");
    tui.key(PAGE_DOWN);
    helpers::settle(&mut tui);
    tui.key(PAGE_UP);
    tui.wait_text("Architecture Plan");
    tui.key(CTRL_D);
    helpers::settle(&mut tui);
    tui.key(CTRL_U);
    helpers::settle(&mut tui);

    // 2. Press `v` to focus Tasks graph, navigate tasks, jump dependencies/dependents, pan, scroll drawer.
    tui.key(b"v");
    helpers::settle(&mut tui);
    tui.wait_text("t1: Foundation");
    // Jump right to dependent (t2 depends on t1).
    tui.key(helpers::RIGHT);
    tui.wait_text("t2: Storage");
    // Jump left back to dependency (t1).
    tui.key(helpers::LEFT);
    tui.wait_text("t1: Foundation");
    // Down/Up selection.
    tui.key(DOWN);
    tui.wait_text("t2: Storage");
    tui.key(UP);
    tui.wait_text("t1: Foundation");
    // Pan graph & scroll task detail drawer without panic.
    tui.key(SHIFT_RIGHT);
    tui.key(SHIFT_DOWN);
    tui.key(CTRL_D);
    tui.key(CTRL_U);
    helpers::settle(&mut tui);

    // Return focus to Description pane.
    tui.key(b"v");
    helpers::settle(&mut tui);

    // 3. Cycle bottom action buttons (Tab) and open Regime picker via header badge click & `t`.
    tui.key(TAB);
    helpers::settle(&mut tui);
    let (reg_x, reg_y) = tui.wait_text("regime:");
    tui.click(reg_x, reg_y);
    tui.wait_text("code-review");
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "code-review");
    // Also verify hotkey `t` opens Rigor picker.
    tui.key(b"t");
    tui.wait_text("code-review");
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "code-review");

    // 4. Responsive breakpoints:
    // 80x24: width >= 60 && height < 30 => STILL side-by-side!
    tui.resize(80, 24);
    let (desc_x, desc_y) = tui.wait_text("Description (v)");
    let (tasks_x, tasks_y) = tui.wait_text("Tasks (v)");
    assert_eq!(
        desc_y, tasks_y,
        "at 80x24 (width>=60 && height<30) Plan View must stay side-by-side"
    );
    assert!(tasks_x > desc_x);

    // 80x44: width < 100 && chunks[1].height >= 30 => STACKED vertically!
    tui.resize(80, 44);
    tui.wait_for("stacked layout at 80x44", |display| {
        match (display.find("Description (v)"), display.find("Tasks (v)")) {
            (Some((_, dy)), Some((_, ty))) => ty > dy,
            _ => false,
        }
    });

    // 50x14: width < 60 and stacked content height < 10 => FOCUSED PANE ONLY!
    tui.resize(50, 14);
    tui.wait_for("focused-only Description pane at 50x14", |display| {
        display.find("Description (v)").is_some() && display.find("Tasks (v)").is_none()
    });
    // Press `v` to switch to Tasks pane only.
    tui.key(b"v");
    tui.wait_for("focused-only Tasks pane at 50x14", |display| {
        display.find("Tasks (v)").is_some() && display.find("Description (v)").is_none()
    });

    // Minimum viewport 12x5: renders cleanly without crashing, then recovers.
    tui.resize(12, 5);
    helpers::settle(&mut tui);
    tui.resize(120, 30);
    tui.wait_text("Description (v)");

    helpers::quit(tui, &mut fixture);
}

fn pl_001_empty_tasks_full_width() {
    let mut fixture = Fixture::new(|store, conversation| {
        store
            .add_message(conversation, "user", "empty-plan-ready")
            .unwrap();
        store
            .append_event(
                conversation,
                None,
                Some("empty-plan-1"),
                "plan_proposed",
                &json!({
                    "plan": "empty-plan-1",
                    "document": "# Prose Only Plan\n\nThis plan intentionally has zero tasks.",
                    "tasks": [],
                }),
            )
            .unwrap();
    });

    let mut tui = fixture.foreground(120, 30, Keyboard::Enhanced);
    tui.wait_text("empty-plan-ready");
    tui.assert_active();

    helpers::press_until(
        &mut tui,
        CTRL_L,
        "Prose Only Plan",
        "there is no plan to view",
    );
    tui.wait_text("This plan intentionally has zero tasks.");
    assert!(
        tui.display.find("Tasks (v)").is_none(),
        "empty-task plan must hide Tasks pane"
    );

    helpers::quit(tui, &mut fixture);
}

// ---------------------------------------------------------------------------
// UI-PL-002: Plan Comments, Grapheme Quote Truncation & Accept Guard
// ---------------------------------------------------------------------------

fn pl_002_comments_and_accept_guard() {
    let long_grapheme_line = format!(
        "LONG-LINE-START {} {}",
        "👩‍💻e\u{301}x".repeat(70),
        "TAIL-BEYOND-200"
    );
    assert!(long_grapheme_line.graphemes(true).count() > 210);
    let doc = format!("# Commentable Plan\n{long_grapheme_line}\nThird line of plan.");

    let mut plan_id = String::new();
    let mut other_conv_goal = String::new();
    let mut fixture = Fixture::new(|store, conversation| {
        store
            .add_message(conversation, "user", "Primary conversation marker")
            .unwrap();
        let specs = vec![task_spec("t1", "Alpha Task", "Do alpha work", &[])];
        plan_id = seed_proposed_plan(store, conversation, &doc, &specs);
        // Seed an already-open plan comment so we can test `r` (resolve) and `o` (reopen).
        store
            .add_comment(
                conversation,
                &Comment {
                    id: 0,
                    plan_id: Some(plan_id.clone()),
                    target: format!("plan:{plan_id}"),
                    label: "Whole plan".into(),
                    text: "Seeded open plan critique".into(),
                    status: "open".into(),
                    message: 0,
                },
                |id| format!("Comment #{id}: Seeded open plan critique"),
            )
            .unwrap();
        // Create a second conversation in the same project for Ctrl+O draft persistence verification.
        let project = store.conversation(conversation).unwrap().project;
        let other = store.create_conversation(&project).unwrap();
        other_conv_goal = "Secondary conversation marker".to_owned();
        store
            .add_message(&other.id, "user", &other_conv_goal)
            .unwrap();
    });

    {
        let conn = helpers::open_writable(&fixture.state.join("core.db"));
        conn.execute(
            "UPDATE session_workflow SET phase = 'planning', summary = 'Plan fixture scope' WHERE conversation_id = ?1",
            [&fixture.conversation],
        )
        .unwrap();
    }

    let mut tui = fixture.foreground(140, 36, Keyboard::Enhanced);
    tui.wait_text("Commentable Plan");
    tui.assert_active();
    tui.wait_text("1 unresolved comment(s)");

    // Move down to line 2 (`LONG-LINE-START ...`) and press `c` to open line comment editor.
    tui.key(DOWN);
    helpers::settle(&mut tui);
    tui.key(b"c");
    tui.wait_text("Enter send");
    tui.paste("line draft 👩‍💻 survives switch");
    tui.wait_text("line draft 👩‍💻 survives switch");

    // Press Esc to save draft without sending.
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "Enter send");

    // Close Plan View, switch to second conversation via Ctrl+O, then switch back!
    helpers::escape(&mut tui);
    tui.key(CTRL_O);
    tui.wait_text(&other_conv_goal);
    tui.paste("Secondary conversation");
    tui.key(ENTER);
    helpers::gone(&mut tui, "Alpha Task");
    tui.wait_text("Secondary conversation marker");

    // Switch back to the original conversation.
    tui.key(CTRL_O);
    // The picker titles a session by its branch, which slugs the scope.
    tui.wait_text("plan fixture scope");
    tui.paste("plan fixture scope");
    tui.key(ENTER);
    tui.wait_text("Commentable Plan");

    // Move to line 2, press `c`, and verify the draft was preserved!
    tui.key(DOWN);
    helpers::settle(&mut tui);
    tui.key(b"c");
    tui.wait_text("line draft 👩‍💻 survives switch");

    // Submit the line comment with Enter.
    tui.key(ENTER);
    tui.wait_text("1 draft comment(s)");

    // Verify durable comment in SQLite has quoted line cleanly truncated to <= 200 graphemes.
    crate::common::wait_until("line comment stored in sqlite", || {
        all_comments(&fixture)
            .iter()
            .any(|(_, target, _, _)| target.contains(":line:"))
    });
    let comments = all_comments(&fixture);
    let (_, _, line_text, line_status) = comments
        .iter()
        .find(|(_, target, _, _)| target.contains(":line:"))
        .expect("line comment persisted");
    assert_eq!(line_status, "draft");
    let first_line = line_text.lines().next().unwrap();
    assert!(
        first_line.starts_with("> LONG-LINE-START"),
        "expected quoted line prefix, got: {first_line}"
    );
    let quoted = first_line.strip_prefix("> ").unwrap();
    assert!(
        quoted.graphemes(true).count() <= 200,
        "quoted line exceeded 200 graphemes: {}",
        quoted.graphemes(true).count()
    );
    assert!(
        !quoted.contains("TAIL-BEYOND-200"),
        "tail past 200 graphemes must be truncated"
    );

    // Attempt `a` (Accept Plan) while draft + open comments exist -> MUST be blocked!
    tui.key(b"a");
    tui.pump_for(Duration::from_millis(500));
    assert!(
        tui.display.find("Commentable Plan").is_some(),
        "Plan View must remain open when Accept is blocked by open/draft comments"
    );
    assert_eq!(
        plan_statuses(&fixture, &plan_id),
        vec!["proposed"],
        "plan must stay proposed while open/draft comments exist"
    );

    // Add a whole-plan comment via `C`.
    tui.key(b"C");
    tui.wait_text("Enter send");
    tui.paste("Whole plan critique");
    tui.key(ENTER);
    tui.wait_text("2 draft comment(s)");

    // Still blocked on `a`.
    tui.key(b"a");
    tui.pump_for(Duration::from_millis(400));
    assert_eq!(plan_statuses(&fixture, &plan_id), vec!["proposed"]);

    // Delete both draft comments via `D` first: the whole-plan draft (cursor 0), then the line draft (cursor 1).
    tui.key(HOME);
    helpers::settle(&mut tui);
    tui.key(b"D");
    tui.wait_text("1 draft comment(s)");
    tui.key(DOWN);
    helpers::settle(&mut tui);
    tui.key(b"D");
    helpers::gone(&mut tui, "draft comment(s)");

    // Test `r` (resolve) and `o` (reopen) on the remaining seeded open whole-plan comment at cursor 0.
    tui.key(HOME);
    helpers::settle(&mut tui);
    tui.key(b"r");
    helpers::gone(&mut tui, "1 unresolved comment(s)");
    crate::common::wait_until("seeded open comment resolved", || {
        all_comments(&fixture)
            .iter()
            .any(|(_, _, text, status)| text == "Seeded open plan critique" && status == "resolved")
    });
    tui.key(b"o");
    tui.wait_text("1 unresolved comment(s)");
    crate::common::wait_until("seeded open comment reopened", || {
        all_comments(&fixture)
            .iter()
            .any(|(_, _, text, status)| text == "Seeded open plan critique" && status == "open")
    });
    tui.key(b"r");
    tui.wait_text("review before execution");
    crate::common::wait_until("seeded open comment resolved again", || {
        all_comments(&fixture)
            .iter()
            .any(|(_, _, text, status)| text == "Seeded open plan critique" && status == "resolved")
    });

    // Now that all open/draft comments are resolved/deleted, `a` MUST accept the plan!
    tui.key(b"a");
    helpers::gone(&mut tui, "Commentable Plan");
    crate::common::wait_until("plan accepted after clearing comments", || {
        plan_statuses(&fixture, &plan_id)
            .iter()
            .all(|status| status != "proposed")
    });

    helpers::quit(tui, &mut fixture);
}

// ---------------------------------------------------------------------------
// UI-PL-003: Submitting Plan Review (`R`) -> Revised Plan -> Accept (`a`)
// ---------------------------------------------------------------------------

fn pl_003_review_revision_and_accept() {
    let workflow_script = r##"
import re
REVIEW = ("independent plan reviewer", "Updated plan:", "Updated candidate revision:", "independent delivery auditor", "next plan:")
revised_plan = {
    "team": "small-change",
    "tasks": [
        {
            "id": "t1",
            "title": "Revised Storage Design",
            "summary": "Updated after user plan review comment.",
            "goal": "Implement revised storage layer with indexing",
            "kind": "analysis",
            "change_kind": "none",
            "acceptance_criteria": [{"id": "C1", "text": "Indexing strategy documented"}],
            "reviewer": {"summary": "Verify revised storage design"},
        }
    ]
}
if any(marker in prompt for marker in REVIEW):
    answer = '```verdict\n{"approved": true, "findings": []}\n```'
elif "independent Task Reviewer" in prompt:
    ids = re.findall(r"^- ([A-Za-z0-9_.-]+): ", prompt, re.M)
    cov = {i: {"status": "ok", "note": "verified"} for i in ids}
    answer = 'ok\n```verdict\n' + json.dumps({"approved": True, "findings": [], "coverage": cov}) + '\n```'
elif "Address the comments supplied for this turn" in prompt:
    ids = re.findall(r"user comment #(\d+) on", prompt)
    addressed = [{"id": int(i), "how": "Added indexing details to plan"} for i in ids]
    answer = (
        "# Revised Storage Plan\n\nAddressed user feedback.\n"
        + "```comments\n" + json.dumps({"addressed": addressed}) + "\n```\n"
        + "```plan\n" + json.dumps(revised_plan) + "\n```"
    )
else:
    answer = "Completed task report for revised storage design."
if "exec" in sys.argv:
    print(json.dumps({"type": "thread.started", "thread_id": "wf-thread"}))
    print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": answer}}))
    print(json.dumps({"type": "turn.completed", "usage": {}}))
else:
    print(json.dumps({"event": "init", "conversation_id": "wf-agy"}))
    print(json.dumps({"event": "result", "result": {"conversation_id": "wf-agy", "status": "SUCCESS", "response": answer, "usage": {}}}))
"##;

    let mut initial_plan = String::new();
    let codex_only = include_str!("../../examples/antislop.toml")
        .replace("provider = \"agy\"", "provider = \"codex\"");
    let mut fixture = Fixture::with_options(
        crate::support::FixtureOptions {
            git: true,
            custom_config_toml: Some(codex_only),
        },
        |root, _| {
            providers::install_workflow_provider(root, workflow_script);
        },
        |store, conversation| {
            let specs = vec![task_spec(
                "t1",
                "Initial Storage Draft",
                "Draft storage layer",
                &[],
            )];
            initial_plan = seed_proposed_plan(
                store,
                conversation,
                "# Initial Plan\n\nNeeds indexing details.",
                &specs,
            );
        },
    );

    {
        let conn = helpers::open_writable(&fixture.state.join("core.db"));
        conn.execute(
            "UPDATE session_workflow SET phase = 'planning', summary = 'Plan fixture scope' WHERE conversation_id = ?1",
            [&fixture.conversation],
        )
        .unwrap();
    }
    fixture
        .client()
        .call(&antislop::lean::daemon::Request::Conversation(
            antislop::lean::daemon::ConversationRequest::SelectTeam {
                conversation: fixture.conversation.clone(),
                team: "small-change".into(),
                reason: "E2E fixture rigor".into(),
            },
        ))
        .unwrap();

    let mut tui = fixture.foreground(140, 36, Keyboard::Enhanced);
    tui.wait_text("Initial Plan");
    tui.assert_active();

    // Add a draft comment in Plan View and press `R` to submit review.
    tui.key(b"C");
    tui.wait_text("Enter send");
    tui.paste("Please add indexing details");
    tui.key(ENTER);
    tui.wait_text("1 draft comment(s)");

    // Submit review with `R`.
    tui.key(b"R");

    // Wait for the revised plan to arrive visibly and durably.
    tui.wait_text("Revised Storage Design");
    crate::common::wait_until("revised plan persisted in sqlite", || {
        latest_plan_id(&fixture).is_some_and(|id| id != initial_plan)
    });
    let revised_plan_id = latest_plan_id(&fixture).unwrap();
    assert_ne!(revised_plan_id, initial_plan);
    tui.wait_text("review before execution");

    // Accept the revised plan with `a` and verify execution starts cleanly.
    tui.key(b"a");
    helpers::gone(&mut tui, "review before execution");
    crate::common::wait_until("revised plan accepted and executing/approved", || {
        let statuses = plan_statuses(&fixture, &revised_plan_id);
        !statuses.is_empty() && statuses.iter().all(|s| s != "proposed")
    });

    helpers::quit(tui, &mut fixture);
}

// ---------------------------------------------------------------------------
// UI-PL-004: Plan Rejection (`x` / `F7`) Cancel vs Submit
// ---------------------------------------------------------------------------

fn pl_004_rejection_cancel_vs_submit() {
    let mut plan_id = String::new();
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![task_spec("t1", "Rejectable Task", "Will be rejected", &[])];
        plan_id = seed_proposed_plan(
            store,
            conversation,
            "# Rejectable Plan\n\nProposed content.",
            &specs,
        );
    });

    let mut tui = fixture.foreground(140, 36, Keyboard::Enhanced);
    tui.wait_text("Rejectable Plan");
    tui.assert_active();

    // Close the auto-opened Plan View so we can test F7 globally from Canvas.
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "Rejectable Plan");

    // 1. Press F7 globally -> opens rejection reason editor.
    tui.key(F7);
    tui.wait_text("reject plan");
    tui.paste("Do not use this approach");
    tui.wait_text("Do not use this approach");

    // Press Esc -> cancels rejection, plan remains untouched (`proposed`).
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "reject plan");
    tui.pump_for(Duration::from_millis(400));
    assert_eq!(
        plan_statuses(&fixture, &plan_id),
        vec!["proposed"],
        "cancelling F7 rejection editor must leave proposed plan untouched"
    );

    // 2. Open Plan View (`Ctrl+L`), press `x` -> opens rejection reason editor with preserved draft.
    tui.key(CTRL_L);
    tui.wait_text("Rejectable Plan");
    tui.key(b"x");
    tui.wait_text("reject plan");
    tui.wait_text("Do not use this approach");

    // Submit rejection with Enter.
    tui.key(ENTER);
    helpers::gone(&mut tui, "Rejectable Plan");

    // Verify rejection persisted in SQLite with the user's reason (`cancelled` status).
    crate::common::wait_until("plan rejected in sqlite", || {
        plan_statuses(&fixture, &plan_id) == vec!["cancelled"]
    });
    // The daemon records the reason right after the status.
    crate::common::wait_until(
        "plan_rejected event must record the user's rejection reason",
        || {
            fixture
                .db()
                .query_row(
                    "SELECT COUNT(*) > 0 FROM events WHERE conversation_id = ?1 AND kind = 'plan_rejected' AND payload LIKE '%Do not use this approach%'",
                    [&fixture.conversation],
                    |row| row.get(0),
                )
                .unwrap()
        },
    );

    helpers::quit(tui, &mut fixture);
}

// ---------------------------------------------------------------------------
// UI-PL-005: Plan History Browser (Read-Only, Stale Discard, Empty & Error)
// ---------------------------------------------------------------------------

fn pl_005_readonly_paging_and_stale_discard() {
    let mut fixture = Fixture::new(|store, conversation| {
        // Seed 3 historical plans: oldest (p1), middle (p2 with 2 tasks + report), newest (p3 without report/verdict/revs).
        let p1_specs = vec![task_spec("old-1", "Oldest Plan Task", "Oldest goal", &[])];
        let p1 = store.add_plan(conversation, &p1_specs).unwrap();
        store
            .set_plan_status(&p1[0].plan_id, "proposed", "rejected")
            .unwrap();

        let p2_specs = vec![
            task_spec("mid-1", "Middle First Task", "Middle first goal", &[]),
            task_spec(
                "mid-2",
                "Middle Second Task",
                "Middle second goal",
                &["mid-1"],
            ),
        ];
        let mut p2 = store.add_plan(conversation, &p2_specs).unwrap();
        store
            .set_plan_status(&p2[0].plan_id, "proposed", "approved")
            .unwrap();
        // Attach retained report to mid-2 so selecting it updates the report view.
        p2[1].status = "approved".into();
        p2[1].round = 1;
        p2[1].report = Some("Retained report for mid-2 task.".into());
        p2[1].verdict = Some(json!({"approved": true, "findings": []}));
        p2[1].base = Some("base-sha-mid2".into());
        p2[1].result = Some("result-sha-mid2".into());
        store.update_task(&p2[1]).unwrap();

        let p3_specs = vec![task_spec("new-1", "Newest Plan Task", "Newest goal", &[])];
        let p3 = store.add_plan(conversation, &p3_specs).unwrap();
        store
            .append_event(
                conversation,
                None,
                Some(&p3[0].plan_id),
                "plan_proposed",
                &json!({
                    "plan": p3[0].plan_id,
                    "document": "# Live Plan Doc",
                    "tasks": p3_specs,
                }),
            )
            .unwrap();
    });

    let mut relay = Relay::install(&fixture.state);
    let mut tui = fixture.foreground(140, 36, Keyboard::Enhanced);
    tui.wait_text("Live Plan Doc");
    tui.assert_active();

    // Close the auto-opened Plan View to return to Canvas.
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "Live Plan Doc");

    // Put an unsent draft in the live composer to verify complete isolation.
    tui.key(CTRL_K);
    tui.wait_text("ctrl r recipient");
    tui.paste("live draft 👩‍💻");
    tui.wait_text("live draft 👩‍💻");
    helpers::escape(&mut tui);

    // 1. Open Plan History via F4.
    tui.key(F4);
    tui.wait_text("Plan History");
    tui.wait_text("plan 1 of 3");
    tui.wait_text("Original plan document: not retained.");
    tui.wait_text("No report was retained.");
    tui.wait_text("No verdict was retained.");
    tui.key(b"\x1b[F");
    tui.wait_text("No base revision");
    tui.wait_text("No result revision");
    tui.key(HOME);
    assert!(
        tui.display.find("c comment").is_none(),
        "Plan History must not advertise editing shortcuts"
    );

    // Strictly read-only: editing/commenting keys and paste must be ignored.
    for key in [b"c".as_slice(), b"a", b"x", b"e", b"D"] {
        tui.key(key);
    }
    tui.paste("must not leak into draft");
    helpers::settle(&mut tui);
    assert!(
        tui.display.find("Plan History").is_some(),
        "read-only keys must not close or open editors over Plan History"
    );
    assert!(tui.display.find("Flow Editor").is_none());
    assert!(tui.display.find("Enter send").is_none());

    // 2. Page older (`[`) to plan 2 of 3; focus graph (`v`), select mid-2, verify report updates.
    tui.key(b"[");
    tui.wait_text("plan 2 of 3");
    tui.wait_text("Middle First Task");
    tui.key(b"v");
    helpers::settle(&mut tui);
    tui.key(DOWN);
    tui.wait_text("Retained report for mid-2 task.");
    tui.key(SHIFT_RIGHT);
    helpers::settle(&mut tui);

    // Page older (`[`) to plan 3 of 3, then newer (`]`) back to plan 1 of 3.
    tui.key(b"[");
    tui.wait_text("plan 3 of 3");
    tui.wait_text("Oldest Plan Task");
    tui.key(b"]");
    tui.wait_text("plan 2 of 3");
    tui.key(b"]");
    tui.wait_text("plan 1 of 3");

    // 3. Stale async page reply discard:
    // Hold the next `plans` request (offset 1), close Plan History, reopen via `h` (offset 0 loads),
    // then release the held offset-1 reply and verify offset 0 stays displayed!
    let mark = relay.mark();
    relay.hold_next(Selector {
        op: Some("plans".into()),
        client: None,
    });
    tui.key(b"[");
    relay.wait_from(mark, "plans offset=1 held", |obs| {
        obs.phase == Phase::Held && obs.op == "plans"
    });
    tui.wait_text("loading");

    // Close Plan History (`Esc`) and reopen via `h` (loads offset 0 immediately).
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "Plan History");
    tui.key(b"h");
    tui.wait_text("Plan History");
    tui.wait_text("plan 1 of 3");
    tui.wait_text("Newest Plan Task");

    // Release the stale offset=1 reply and verify it is discarded cleanly.
    let release_mark = relay.mark();
    relay.release();
    relay.wait_from(release_mark, "stale plans reply released", |obs| {
        obs.phase == Phase::Released && obs.op == "plans"
    });
    tui.pump_for(Duration::from_millis(500));
    assert!(
        tui.display.find("plan 1 of 3").is_some(),
        "stale offset=1 reply must be discarded while viewing offset=0:\n{}",
        tui.display.text()
    );
    assert!(tui.display.find("Middle First Task").is_none());

    // Close with `q`, verify opening via Command Palette (`Plans`), then close and verify live draft intact.
    tui.key(b"q");
    helpers::gone(&mut tui, "Plan History");
    tui.key(CTRL_P);
    tui.wait_text("Actions");
    tui.key(b"Plans");
    tui.key(ENTER);
    tui.wait_text("Plan History");
    tui.wait_text("plan 1 of 3");
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "Plan History");

    // Reopen composer and verify live draft was completely untouched.
    tui.key(CTRL_K);
    tui.wait_text("live draft 👩‍💻");
    assert!(
        tui.display.find("must not leak").is_none(),
        "pasted text inside Plan History must never reach live composer draft"
    );

    tui.key(helpers::QUIT);
    tui.assert_restored();
    drop(tui);
    relay.stop();
    fixture.stop();
}

fn pl_005_empty_and_fetch_error() {
    let mut fixture = Fixture::new(|_, _| {});
    let mut relay = Relay::install(&fixture.state);
    let mut tui = fixture.foreground(100, 26, Keyboard::Enhanced);
    tui.wait_text("ctrl k");
    tui.assert_active();

    // 1. Empty history state.
    tui.key(F4);
    tui.wait_text("Plan History");
    tui.wait_text("No plan records are retained for this conversation.");

    // Compact geometries (40x12 and 12x5) render cleanly.
    tui.resize(40, 12);
    tui.wait_text("No plan records");
    tui.resize(12, 5);
    helpers::settle(&mut tui);
    tui.resize(100, 26);
    tui.wait_text("No plan records are retained for this conversation.");
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "Plan History");

    // 2. Simulated daemon fetch error via Relay::refuse_next.
    relay.refuse_next(
        Selector {
            op: Some("plans".into()),
            client: None,
        },
        "synthetic plan history store outage",
    );
    tui.key(F4);
    tui.wait_text("Plan history request failed");
    tui.wait_text("synthetic plan history store outage");

    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "Plan History");
    tui.key(helpers::QUIT);
    tui.assert_restored();
    drop(tui);
    relay.stop();
    fixture.stop();
}
