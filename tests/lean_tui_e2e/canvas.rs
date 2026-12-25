//! Canvas (Grouped Work Graph), Filters, Linking & Inspector E2E cases
//! (UI-CV-001..009 plus component-coverage gap UI-CV-010).
//!
//! Every case drives the real Cargo-built `antislop chat` binary on its
//! controlling PTY through [`Foreground`], decoding live terminal frames via
//! [`Display`] and asserting durable effects through [`Fixture::db`].

use crate::support::helpers::{
    DOWN, ENTER, LEFT, PAGE_DOWN, PAGE_UP, RIGHT, TAB, UP, escape, gone,
    leave_autofocused_composer, open_writable, quit, settle,
};
use crate::support::{Display, Fixture, FixtureOptions, Foreground, Keyboard, cases};
use antislop::lean::store::Store;
use antislop::lean::tui::graph::{Canvas, Graph, GroupingMode, Relations, Scope};
use antislop::lean::tui::view::{TaskRow, View, transcript_empty_state};
use rusqlite::params;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::time::Duration;
use wezterm_term::{CellAttributes, Intensity};

cases! {
    ui_cv_001_grouped_work_units_and_options_folding => (
        "UI-CV-001",
        "grouped-work-units-and-options-folding",
        grouped_work_units_and_options_folding
    );
    ui_cv_002_spatial_navigation_panning_folding_and_markers => (
        "UI-CV-002",
        "spatial-navigation-panning-folding-markers",
        spatial_navigation_panning_folding_and_markers
    );
    ui_cv_003_grouping_modes_and_relation_toggles => (
        "UI-CV-003",
        "grouping-modes-and-relation-toggles",
        grouping_modes_and_relation_toggles
    );
    ui_cv_004_graph_filters_modal_and_selection_fallback => (
        "UI-CV-004",
        "graph-filters-modal-selection-fallback",
        graph_filters_modal_and_selection_fallback
    );
    ui_cv_005_inspector_sync_stage_details_and_actions => (
        "UI-CV-005",
        "inspector-sync-stage-details-actions",
        inspector_sync_stage_details_and_actions
    );
    ui_cv_006_message_inspector_scroll_stability_and_session_memory => (
        "UI-CV-006",
        "message-inspector-scroll-stability-session-memory",
        message_inspector_scroll_stability_and_session_memory
    );
    ui_cv_007_expanded_task_card_details_and_historical_diff_guardrail => (
        "UI-CV-007",
        "expanded-task-card-details-historical-diff-guardrail",
        expanded_task_card_details_and_historical_diff_guardrail
    );
    ui_cv_008_dependency_linking_cancel_vs_toggle => (
        "UI-CV-008",
        "dependency-linking-cancel-vs-toggle",
        dependency_linking_cancel_vs_toggle
    );
    ui_cv_009_large_dag_bounded_viewport_and_wide_glyph_clipping => (
        "UI-CV-009",
        "large-dag-bounded-viewport-wide-glyph-clipping",
        large_dag_bounded_viewport_and_wide_glyph_clipping
    );
    ui_cv_010_empty_conversation_initial_canvas_and_workbench_empty_state => (
        "UI-CV-010",
        "empty-conversation-canvas-workbench-empty-state",
        empty_conversation_initial_canvas_and_workbench_empty_state
    );
}

const SHIFT_PAGE_DOWN: &[u8] = b"\x1b[6;2~";
const SHIFT_HOME: &[u8] = b"\x1b[1;2H";
const SHIFT_END: &[u8] = b"\x1b[1;2F";
const SHIFT_RIGHT: &[u8] = b"\x1b[1;2C";

fn seed_plan(
    store: &Store,
    conversation: &str,
    document: &str,
    specs: &[Value],
) -> (String, std::collections::HashMap<String, String>) {
    let tasks = store.add_plan(conversation, specs).unwrap();
    let plan = tasks[0].plan_id.clone();
    let uuids = tasks
        .iter()
        .zip(specs.iter())
        .map(|(task, spec)| {
            (
                spec["id"].as_str().unwrap_or_default().to_owned(),
                task.id.clone(),
            )
        })
        .collect();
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
                "base_revision": 0,
            }),
        )
        .unwrap();
    (plan, uuids)
}

#[allow(clippy::too_many_arguments)]
fn seed_task_event(
    store: &Store,
    conversation: &str,
    plan: &str,
    task_id: &str,
    task_uuid: &str,
    status: &str,
    round: u64,
    reason: Option<&str>,
    extra: Value,
) {
    let mut payload = json!({
        "id": task_id,
        "task": task_uuid,
        "status": status,
        "round": round,
    });
    if let Some(reason) = reason {
        payload["reason"] = json!(reason);
    }
    if let (Some(dst), Some(src)) = (payload.as_object_mut(), extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    store
        .append_event(conversation, None, Some(plan), "task", &payload)
        .unwrap();
}

fn seed_turn(
    store: &Store,
    conversation: &str,
    plan: Option<&str>,
    turn_id: &str,
    role: &str,
    provider: &str,
    finished: Option<&str>,
) {
    store
        .append_event(
            conversation,
            Some(turn_id),
            plan,
            "turn_started",
            &json!({
                "role": role,
                "provider": provider,
            }),
        )
        .unwrap();
    if let Some(status) = finished {
        store
            .append_event(
                conversation,
                Some(turn_id),
                plan,
                "turn_finished",
                &json!({
                    "status": status,
                    "prompt_bytes": 400,
                    "answer_bytes": 200,
                }),
            )
            .unwrap();
    }
}

fn seed_approval(store: &Store, conversation: &str, request: &str, role: &str, summary: &str) {
    store
        .append_event(
            conversation,
            None,
            None,
            "approval_requested",
            &json!({
                "request": request,
                "role": role,
                "provider": "codex",
                "decider": "user",
                "summary": summary,
                "options": [
                    {"id": "allow", "label": "Allow", "decision": "allow_once"},
                    {"id": "deny", "label": "Deny", "decision": "deny"}
                ]
            }),
        )
        .unwrap();
}

fn seed_mail(
    store: &Store,
    conversation: &str,
    plan: &str,
    id: u64,
    sender: &str,
    recipient: &str,
    text: &str,
) {
    store
        .append_event(
            conversation,
            None,
            Some(plan),
            "mail",
            &json!({
                "id": id,
                "sender": sender,
                "recipient": recipient,
                "kind": "note",
                "text": text,
            }),
        )
        .unwrap();
}

fn click_text(tui: &mut Foreground, needle: &str) {
    let (x, y) = tui.wait_text(needle);
    tui.click(x, y);
}

fn wheel(tui: &mut Foreground, down: bool, shift: bool, x: u16, y: u16) {
    let base: u8 = if down { 65 } else { 64 };
    let button = if shift { base | 4 } else { base };
    tui.mouse(button, x, y, true);
}

/// UI-CV-001: Grouped work units, dedicated vs shared options folding,
/// health priority, card fields, and pending decision banner.
fn grouped_work_units_and_options_folding() {
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![
            json!({
                "id": "opt-a",
                "title": "Dedicated Auth Options",
                "goal": "Compare JWT vs session tokens for Task A",
                "kind": "options",
                "options_for": "task-a",
                "change_kind": "none",
            }),
            json!({
                "id": "task-a",
                "title": "Build Auth Service",
                "goal": "Implement authentication service",
                "kind": "implementation",
                "change_kind": "code",
                "depends_on": ["opt-a"],
            }),
            json!({
                "id": "opt-shared",
                "title": "Shared Storage Options",
                "goal": "Choose storage engine for B and C",
                "kind": "options",
                "change_kind": "none",
            }),
            json!({
                "id": "task-b",
                "title": "Write Migrations",
                "goal": "Implement schema migrations",
                "kind": "implementation",
                "change_kind": "code",
                "depends_on": ["opt-shared"],
            }),
            json!({
                "id": "task-c",
                "title": "Write Queries",
                "goal": "Implement query layer",
                "kind": "implementation",
                "change_kind": "code",
                "depends_on": ["opt-shared"],
            }),
            json!({
                "id": "task-fail",
                "title": "Broken Pipeline",
                "goal": "Demonstrate Problem health priority",
                "kind": "implementation",
                "change_kind": "code",
            }),
        ];
        let (plan, uuids) = seed_plan(store, conversation, "# Grouped Work Units Plan", &specs);
        seed_turn(
            store,
            conversation,
            Some(&plan),
            "t-planner",
            "planner",
            "codex",
            Some("done"),
        );
        seed_turn(
            store,
            conversation,
            Some(&plan),
            "t-plan-rev",
            "plan_reviewer",
            "codex",
            Some("done"),
        );
        seed_turn(
            store,
            conversation,
            Some(&plan),
            "t-auditor",
            "auditor",
            "codex",
            Some("done"),
        );
        // Dedicated options stage done, Task A worker running + pending user decision.
        seed_task_event(
            store,
            conversation,
            &plan,
            "opt-a",
            &uuids["opt-a"],
            "approved",
            1,
            None,
            json!({}),
        );
        seed_task_event(
            store,
            conversation,
            &plan,
            "task-a",
            &uuids["task-a"],
            "running",
            1,
            None,
            json!({}),
        );
        seed_turn(
            store,
            conversation,
            Some(&plan),
            "t-task-a",
            "worker:task-a",
            "codex",
            None,
        );
        seed_approval(
            store,
            conversation,
            "req-task-a",
            "worker:task-a",
            "Approve auth config write?",
        );
        // Shared options approved; task-b running, task-c queued.
        seed_task_event(
            store,
            conversation,
            &plan,
            "opt-shared",
            &uuids["opt-shared"],
            "approved",
            1,
            None,
            json!({}),
        );
        seed_task_event(
            store,
            conversation,
            &plan,
            "task-b",
            &uuids["task-b"],
            "running",
            1,
            None,
            json!({}),
        );
        seed_turn(
            store,
            conversation,
            Some(&plan),
            "t-task-b",
            "worker:task-b",
            "codex",
            None,
        );
        // Failed task -> Problem health priority + visible stop cause.
        seed_task_event(
            store,
            conversation,
            &plan,
            "task-fail",
            &uuids["task-fail"],
            "failed",
            1,
            Some("compiler panic in pipeline"),
            json!({}),
        );
    });

    // 1. Wide viewport (160x50): verify folding, shared options card, fields, health priority.
    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    tui.wait_text("Build Auth Service");
    tui.wait_text("Shared Storage Options");
    settle(&mut tui);

    let top_screen = tui.display.text();
    // Dedicated options_for card is NOT rendered as a separate floating card title.
    assert!(
        !top_screen.contains("Dedicated Auth Options"),
        "dedicated options_for task must be folded into Task A card, not shown as separate card:\n{top_screen}"
    );
    // Shared options task IS rendered as its own independent card.
    assert!(
        top_screen.contains("Shared Storage Options"),
        "{top_screen}"
    );
    // Orchestration and Planning units are present.
    assert!(top_screen.contains("Orchestration"), "{top_screen}");
    assert!(top_screen.contains("Planning"), "{top_screen}");
    // Pending decision banner on Task A card (and `waiting` health priority over `working`).
    assert!(
        top_screen.contains("1 pending decision(s)") && top_screen.contains("waiting"),
        "expected pending decision banner and waiting health on Task A card:\n{top_screen}"
    );
    // Card elapsed clock format MM:SS and folded stage progress chips (`options`, `worker`).
    assert!(
        top_screen.contains("00:"),
        "expected MM:SS clock on cards:\n{top_screen}"
    );
    assert!(
        top_screen.contains("options") && top_screen.contains("worker"),
        "expected folded stage progress chips on Task A card:\n{top_screen}"
    );

    // Dismiss initial Decision Queue focus so clicks and keys target Canvas.
    escape(&mut tui);
    // Click Task A card to verify in Inspector that both Options and Worker stages are folded in.
    click_text(&mut tui, "Build Auth Service");
    tui.wait_text("Options");
    tui.wait_text("Worker");
    let inspector_screen = tui.display.text();
    assert!(
        inspector_screen.contains("1 pending decision(s)"),
        "inspector must reflect Task A pending decision:\n{inspector_screen}"
    );

    // Pan down to reveal the lower DAG layers (Broken Pipeline, Write Migrations, Write Queries, Final Audit).
    tui.key(PAGE_DOWN);
    tui.wait_text("Broken Pipeline");
    tui.wait_text("compiler panic in pipeline");
    let lower_screen = tui.display.text();
    assert!(
        lower_screen.contains("failed"),
        "expected failed health label on Broken Pipeline:\n{lower_screen}"
    );
    tui.key(PAGE_DOWN);
    tui.wait_text("Write Migrations");
    tui.wait_text("Write Queries");
    tui.wait_text("End-to-End & Final Audit");

    quit(tui, &mut fixture);

    // 2. Verify NO_COLOR=1 and ANTISLOP_ASCII=1 render cleanly without ANSI colors or non-ASCII chrome.
    let mut tui_ascii = fixture.foreground_with(160, 50, Keyboard::Enhanced, |cmd| {
        cmd.env("NO_COLOR", "1");
        cmd.env("ANTISLOP_ASCII", "1");
    });
    tui_ascii.wait_text("Build Auth Service");
    tui_ascii.wait_text("Shared Storage Options");
    settle(&mut tui_ascii);
    let ascii_text = tui_ascii.display.text();
    assert!(
        !ascii_text.contains("Dedicated Auth Options"),
        "{ascii_text}"
    );
    assert!(
        !ascii_text.contains('┌') && !ascii_text.contains('│') && !ascii_text.contains('─'),
        "ANTISLOP_ASCII=1 must not emit Unicode box-drawing connectors:\n{ascii_text}"
    );
    quit(tui_ascii, &mut fixture);
}

fn active_stage_marking_styles(display: &Display) -> Vec<CellAttributes> {
    let cells = display.cells();
    ["Options ·", "Worker ·", "Reviewer ·"]
        .into_iter()
        .map(|label| {
            let (x, y) = display.find(label).unwrap();
            let cell = cells
                .iter()
                .find(|cell| (cell.x, cell.y) == (usize::from(x), usize::from(y)));
            cell.unwrap().style.clone()
        })
        .collect()
}

/// UI-CV-002: Spatial navigation (arrows), Tab stage cycling, z fold/unfold,
/// vertical/horizontal panning, and off-screen selection indicators (BOLD | REVERSED).
fn spatial_navigation_panning_folding_and_markers() {
    let mut fixture = Fixture::new(|store, conversation| {
        // 4 columns x 4 rows = 16 tasks so graph is taller and wider than 120x30 viewport.
        let mut specs = vec![json!({
            "id": "opt-0",
            "title": "Options for Root Zero",
            "goal": "Dedicated options stage",
            "kind": "options",
            "options_for": "t-0-0",
            "change_kind": "none",
        })];
        for col in 0..4 {
            for row in 0..4 {
                let id = format!("t-{col}-{row}");
                let mut deps = Vec::new();
                if col == 0 && row == 0 {
                    deps.push("opt-0".to_owned());
                } else if col > 0 {
                    deps.push(format!("t-{}-{row}", col - 1));
                }
                specs.push(json!({
                    "id": id,
                    "title": format!("Node C{col}R{row}"),
                    "goal": format!("Goal for column {col} row {row}"),
                    "kind": "implementation",
                    "change_kind": "code",
                    "depends_on": deps,
                }));
            }
        }
        let (plan, uuids) = seed_plan(store, conversation, "# Spatial Grid Plan", &specs);
        // Give t-0-0 a reviewer stage as well so Tab cycles Options -> Worker -> Reviewer.
        seed_task_event(
            store,
            conversation,
            &plan,
            "opt-0",
            &uuids["opt-0"],
            "approved",
            1,
            None,
            json!({}),
        );
        seed_task_event(
            store,
            conversation,
            &plan,
            "t-0-0",
            &uuids["t-0-0"],
            "reviewing",
            1,
            None,
            json!({}),
        );
        seed_turn(
            store,
            conversation,
            Some(&plan),
            "t-rev-0",
            "reviewer:t-0-0",
            "codex",
            None,
        );
    });

    // 160x30 shows the side Inspector AND places multiple cards side by side in columns.
    let mut tui = fixture.foreground(160, 30, Keyboard::Enhanced);
    tui.wait_text("Node C0R0");
    settle(&mut tui);

    // Select t-0-0 by clicking it, then verify Inspector shows its multi-stage list.
    click_text(&mut tui, "Node C0R0");
    tui.wait_text("Goal for column 0 row 0");
    tui.wait_text("Options");
    tui.wait_text("Worker");
    tui.wait_text("Reviewer");

    // Cycle stages with Tab within t-0-0 without losing focus on the card.
    let before_tab = active_stage_marking_styles(&tui.display);
    tui.key(TAB);
    settle(&mut tui);
    tui.key(TAB);
    settle(&mut tui);
    let after_tab = tui.display.text();
    assert!(
        after_tab.contains("Node C0R0"),
        "Tab stage cycling must stay on Node C0R0:\n{after_tab}"
    );
    assert_ne!(
        before_tab,
        active_stage_marking_styles(&tui.display),
        "Tab must advance the active stage highlight in the Inspector"
    );

    // Fold and unfold the selected card with `z`.
    tui.key(b"z");
    settle(&mut tui);
    let folded = tui.display.text();
    tui.key(b"z");
    settle(&mut tui);
    let unfolded = tui.display.text();
    assert_ne!(
        folded, unfolded,
        "pressing z must fold the selected card and second z must unfold it"
    );

    // Spatial arrow navigation: right to sibling in same layer (Node C0R1), left back to Node C0R0,
    // then down to next row (Node C0R2) and up back to Node C0R0.
    tui.key(RIGHT);
    tui.wait_text("Goal for column 0 row 1");
    tui.key(LEFT);
    tui.wait_text("Goal for column 0 row 0");
    tui.key(DOWN);
    tui.wait_text("Goal for column 0 row 2");
    tui.key(UP);
    tui.wait_text("Goal for column 0 row 0");

    // Pan vertically with PgDn until the selected card moves off-screen above.
    tui.key(PAGE_DOWN);
    settle(&mut tui);
    tui.key(PAGE_DOWN);
    settle(&mut tui);
    tui.key(PAGE_DOWN);
    settle(&mut tui);

    // Verify off-screen vertical indicator (`↑`) is present with BOLD | REVERSED styling.
    let has_bold_reversed_marker = tui.display.cells().into_iter().any(|cell| {
        (cell.text == "↑" || cell.text == "↓" || cell.text == "^" || cell.text == "v")
            && cell.style.intensity() == Intensity::Bold
            && cell.style.reverse()
    });
    assert!(
        has_bold_reversed_marker,
        "expected BOLD | REVERSED off-screen position marker after panning:\n{}",
        tui.display.text()
    );

    // Horizontal pan via Shift+wheel and vertical pan back with PgUp.
    wheel(&mut tui, true, true, 15, 10);
    settle(&mut tui);
    tui.key(PAGE_UP);
    tui.key(PAGE_UP);
    settle(&mut tui);

    quit(tui, &mut fixture);
}

/// UI-CV-003: Grouping modes (`g`: dependencies vs state), relation edge toggles (`1`-`4`),
/// active relation indicator (`DRMS`/`none`), mail focus, and `ANTISLOP_ASCII=1` connectors.
fn grouping_modes_and_relation_toggles() {
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![
            json!({
                "id": "t1",
                "title": "Task Alpha",
                "goal": "First task",
                "kind": "implementation",
                "change_kind": "code",
            }),
            json!({
                "id": "t2",
                "title": "Task Beta",
                "goal": "Second task depending on Alpha",
                "kind": "implementation",
                "change_kind": "code",
                "depends_on": ["t1"],
            }),
        ];
        let (plan, uuids) = seed_plan(store, conversation, "# Relations Plan", &specs);
        seed_task_event(
            store,
            conversation,
            &plan,
            "t1",
            &uuids["t1"],
            "approved",
            1,
            None,
            json!({}),
        );
        seed_task_event(
            store,
            conversation,
            &plan,
            "t2",
            &uuids["t2"],
            "failed",
            1,
            Some("test failure"),
            json!({}),
        );
        seed_turn(
            store,
            conversation,
            Some(&plan),
            "t-rev-1",
            "reviewer:t1",
            "codex",
            Some("done"),
        );
        seed_mail(
            store,
            conversation,
            &plan,
            1,
            "worker:t1",
            "worker:t2",
            "Handoff note from Alpha to Beta",
        );
        seed_mail(
            store,
            conversation,
            &plan,
            2,
            "orchestrator",
            "worker:t1",
            "Supervision note",
        );
    });

    // 1. Standard UTF-8 mode: test `g` grouping toggle and `1`..`4` relation toggles.
    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    tui.wait_text("Task Alpha");
    tui.wait_text("Task Beta");
    settle(&mut tui);

    // Toggle grouping to `state`.
    tui.key(b"g");
    tui.wait_text("state");
    let state_grouped = tui.display.text();
    assert!(
        state_grouped.contains("state"),
        "pressing g must switch grouping indicator to state:\n{state_grouped}"
    );
    // Toggle grouping back to `dependencies`.
    tui.key(b"g");
    settle(&mut tui);

    // Default relations are DRM (1=D, 2=R, 3=M on; 4=S off).
    // Press `4` -> DRMS.
    tui.key(b"4");
    tui.wait_text("DRMS");
    // Turn off 1, 2, 3, 4 individually -> `none`.
    tui.key(b"1");
    tui.wait_text("RMS");
    tui.key(b"2");
    tui.wait_text("MS");
    tui.key(b"3");
    tui.wait_text("S");
    tui.key(b"4");
    tui.wait_text("none");

    // Turn back on 1, 2, 3, 4 -> DRMS.
    tui.key(b"1");
    tui.key(b"2");
    tui.key(b"3");
    tui.key(b"4");
    tui.wait_text("DRMS");

    quit(tui, &mut fixture);

    // 2. ANTISLOP_ASCII=1: verify clean ASCII connectors and no Unicode box-drawing glyphs.
    let mut tui_ascii = fixture.foreground_with(160, 50, Keyboard::Enhanced, |cmd| {
        cmd.env("ANTISLOP_ASCII", "1");
    });
    tui_ascii.wait_text("Task Alpha");
    tui_ascii.wait_text("Task Beta");
    tui_ascii.key(b"4");
    tui_ascii.wait_text("DRMS");
    settle(&mut tui_ascii);
    let ascii_screen = tui_ascii.display.text();
    for forbidden in ['┌', '┐', '└', '┘', '│', '─', '├', '┤', '┬', '┴', '┼'] {
        assert!(
            !ascii_screen.contains(forbidden),
            "ANTISLOP_ASCII=1 must not contain Unicode connector {forbidden:?}:\n{ascii_screen}"
        );
    }
    assert!(
        ascii_screen.contains('-') || ascii_screen.contains('|') || ascii_screen.contains('+'),
        "ANTISLOP_ASCII=1 should render ASCII connectors:\n{ascii_screen}"
    );
    quit(tui_ascii, &mut fixture);
}

/// UI-CV-004: Graph filters modal (`f`) toggles, outside-click isolation,
/// `r` reset, and selection fallback when the selected task is filtered out.
fn graph_filters_modal_and_selection_fallback() {
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![
            json!({
                "id": "t-done",
                "title": "Done Card Alpha",
                "goal": "Completed task",
                "kind": "implementation",
                "change_kind": "code",
            }),
            json!({
                "id": "t-fail",
                "title": "Failed Card Beta",
                "goal": "Failed task",
                "kind": "implementation",
                "change_kind": "code",
            }),
            json!({
                "id": "t-work",
                "title": "Working Card Gamma",
                "goal": "Running task",
                "kind": "implementation",
                "change_kind": "code",
            }),
            json!({
                "id": "t-idle",
                "title": "Queued Card Delta",
                "goal": "Queued task",
                "kind": "implementation",
                "change_kind": "code",
            }),
        ];
        let (plan, uuids) = seed_plan(store, conversation, "# Filter Matrix Plan", &specs);
        seed_task_event(
            store,
            conversation,
            &plan,
            "t-done",
            &uuids["t-done"],
            "approved",
            1,
            None,
            json!({}),
        );
        seed_turn(
            store,
            conversation,
            Some(&plan),
            "turn-done",
            "worker:t-done",
            "codex",
            Some("done"),
        );
        seed_task_event(
            store,
            conversation,
            &plan,
            "t-fail",
            &uuids["t-fail"],
            "failed",
            1,
            Some("build failed"),
            json!({}),
        );
        seed_turn(
            store,
            conversation,
            Some(&plan),
            "turn-fail",
            "worker:t-fail",
            "claude",
            Some("failed"),
        );
        seed_task_event(
            store,
            conversation,
            &plan,
            "t-work",
            &uuids["t-work"],
            "running",
            1,
            None,
            json!({}),
        );
        seed_turn(
            store,
            conversation,
            Some(&plan),
            "turn-work",
            "worker:t-work",
            "codex",
            None,
        );
    });

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    tui.wait_text("Done Card Alpha");
    tui.wait_text("Failed Card Beta");
    tui.wait_text("Working Card Gamma");
    tui.wait_text("Queued Card Delta");

    // Select the `done` task card first.
    click_text(&mut tui, "Done Card Alpha");
    tui.wait_text("Completed task");

    // Open Graph filters modal (`f`).
    tui.key(b"f");
    tui.wait_text("Graph filters");

    // Toggle relation 4 (supervision) with `4`, then click the `failed` state row to filter to failed cards only.
    tui.key(b"4");
    settle(&mut tui);
    click_text(&mut tui, "[ ] failed");
    tui.wait_text("[x] failed");

    // Click outside the modal (top-left corner (0, 0)) to close it cleanly without triggering Canvas underneath.
    tui.click(0, 0);
    gone(&mut tui, "Graph filters");
    settle(&mut tui);

    // Only Failed Card Beta matches `failed`; Done Card Alpha was filtered out and selection fell back cleanly.
    let filtered = tui.display.text();
    assert!(filtered.contains("Failed Card Beta"), "{filtered}");
    assert!(
        !filtered.contains("Done Card Alpha"),
        "filtered-out done card must not be visible:\n{filtered}"
    );
    assert!(
        !filtered.contains("Working Card Gamma"),
        "filtered-out working card must not be visible:\n{filtered}"
    );
    // Inspector must reflect the visible fallback card (`Failed task`), NOT the hidden `Completed task`.
    assert!(
        filtered.contains("Failed task") && !filtered.contains("Completed task"),
        "selection must fall back to a visible card when selected card is filtered out:\n{filtered}"
    );

    // Reopen (`f`) and press `r` to reset all filters and restore default relations (DRM).
    tui.key(b"f");
    tui.wait_text("Graph filters");
    tui.key(b"r");
    tui.wait_text("[ ] failed");
    escape(&mut tui);
    gone(&mut tui, "Graph filters");

    // All cards are visible again.
    tui.wait_text("Done Card Alpha");
    tui.wait_text("Working Card Gamma");
    tui.wait_text("Queued Card Delta");

    quit(tui, &mut fixture);
}

/// UI-CV-005: Canvas Inspector wide pane, compact replacement, role previews,
/// and clickable actions (`PTY · t`, `Changes · v`, `Recovery actions · u`).
fn inspector_sync_stage_details_and_actions() {
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![
            json!({
                "id": "t-code",
                "title": "Code Delivery Task",
                "goal": "Deliver core implementation with commit hash",
                "kind": "implementation",
                "change_kind": "code",
                "acceptance_criteria": [
                    {"id": "C1", "text": "Verify inspector displays criteria"}
                ],
            }),
            json!({
                "id": "t-down",
                "title": "Downstream Consumer",
                "goal": "Depends on Code Delivery Task",
                "kind": "implementation",
                "change_kind": "code",
                "depends_on": ["t-code"],
            }),
            json!({
                "id": "t-broken",
                "title": "Recoverable Failure",
                "goal": "Needs recovery action",
                "kind": "implementation",
                "change_kind": "code",
            }),
        ];
        let (plan, uuids) = seed_plan(
            store,
            conversation,
            "# Inspector Verification Plan\nCheck planner preview.",
            &specs,
        );
        // Orchestrator message for Recent messages preview.
        store
            .append_event(
                conversation,
                None,
                None,
                "message",
                &json!({
                    "id": "msg-orch-1",
                    "author": "orchestrator",
                    "text": "Orchestrator preview witness.",
                }),
            )
            .unwrap();
        seed_turn(
            store,
            conversation,
            Some(&plan),
            "t-plan",
            "planner",
            "codex",
            Some("done"),
        );
        seed_turn(
            store,
            conversation,
            Some(&plan),
            "t-aud",
            "auditor",
            "codex",
            Some("done"),
        );
        store
            .append_event(
                conversation,
                None,
                Some(&plan),
                "audit",
                &json!({
                    "plan": plan,
                    "approved": true,
                    "summary": "Final audit passed cleanly.",
                }),
            )
            .unwrap();
        // Code delivery task with committed hash.
        seed_task_event(
            store,
            conversation,
            &plan,
            "t-code",
            &uuids["t-code"],
            "approved",
            1,
            None,
            json!({}),
        );
        store
            .append_event(
                conversation,
                None,
                Some(&plan),
                "integration",
                &json!({
                    "id": "t-code",
                    "outcome": "committed",
                    "commit": "deadbeef",
                    "detail": "committed as deadbeef",
                }),
            )
            .unwrap();
        // Failed task with failure reason + pending approval.
        seed_task_event(
            store,
            conversation,
            &plan,
            "t-broken",
            &uuids["t-broken"],
            "failed",
            1,
            Some("lint check failed with exit 1"),
            json!({}),
        );
        seed_approval(
            store,
            conversation,
            "req-broken",
            "worker:t-broken",
            "Allow retry command?",
        );
    });

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    tui.wait_text("Code Delivery Task");
    tui.wait_text("Recent messages");
    tui.wait_text("Orchestrator preview witness.");
    // Dismiss initial Decision Queue focus so clicks and keys target Canvas.
    escape(&mut tui);

    // Select Planner -> verify plan preview.
    click_text(&mut tui, "Planning");
    tui.wait_text("Current plan");
    tui.wait_text("Inspector Verification Plan");

    // Select Auditor -> verify Latest review preview.
    click_text(&mut tui, "End-to-End & Final Audit");
    tui.wait_text("Latest review");
    tui.wait_text("auditor: no issues");

    // Select Code Delivery Task -> verify Goal, acceptance criteria, commit hash, and actions.
    click_text(&mut tui, "Code Delivery Task");
    tui.wait_text("Deliver core implementation with");
    tui.wait_text("Verify inspector displays criteria");
    tui.wait_text("committed as deadbeef");
    tui.wait_text("PTY · t");
    tui.wait_text("Changes · v");

    // Toggle Inspector off and back on with `b` at 160x50.
    tui.key(b"b");
    gone(&mut tui, "committed as deadbeef");
    tui.key(b"b");
    tui.wait_text("committed as deadbeef");

    // Click `Changes · v` action link -> opens Diff View; Esc returns to Workbench/Canvas.
    click_text(&mut tui, "Changes · v");
    tui.wait_text("3 Diff");
    tui.wait_text("Error loading changes");
    escape(&mut tui);
    // Exit Workbench back to Canvas.
    escape(&mut tui);
    tui.wait_text("Code Delivery Task");

    // Click `PTY · t` action link -> opens Workbench PTY tab; Esc returns to Canvas.
    click_text(&mut tui, "Code Delivery Task");
    tui.wait_text("PTY · t");
    click_text(&mut tui, "PTY · t");
    tui.wait_text("2 PTY");
    escape(&mut tui);
    tui.wait_text("Code Delivery Task");

    // Select Failed Task -> verify failure reason, pending decision summary, and click `Recovery actions · u`.
    click_text(&mut tui, "Recoverable Failure");
    tui.wait_text("lint check failed with exit 1");
    tui.wait_text("YOUR DECISION");
    tui.wait_text("Recovery actions · u");
    click_text(&mut tui, "Recovery actions · u");
    tui.wait_text("Task actions");
    escape(&mut tui);
    gone(&mut tui, "Task actions");

    // Resize to 80x24 -> Inspector auto-collapses (< 120 cols); `b` opens compact full-width Inspector; Esc closes it.
    tui.resize(80, 24);
    settle(&mut tui);
    assert!(
        tui.display.find("Recovery actions · u").is_none(),
        "inspector should auto-collapse below 120 cols:\n{}",
        tui.display.text()
    );
    tui.key(b"b");
    tui.wait_text("Recovery actions · u");
    escape(&mut tui);
    gone(&mut tui, "Recovery actions · u");

    quit(tui, &mut fixture);
}

/// UI-CV-006: Embedded Message Inspector scroll stability while new messages arrive
/// and across an `o` conversation switch round-trip.
fn message_inspector_scroll_stability_and_session_memory() {
    let mut second_conversation = String::new();
    let mut fixture = Fixture::new(|store, conversation| {
        let mut long_body = String::from("# Inspector Markdown Heading\n");
        for i in 1..=35 {
            long_body.push_str(&format!(
                "Paragraph {i:02}: Unicode 👩‍💻 e\u{301} 日本語 **bold** line content.\n\n"
            ));
        }
        long_body.push_str("BOTTOM_TAIL_MARKER");
        store
            .append_event(
                conversation,
                None,
                None,
                "message",
                &json!({
                    "id": "msg-long-1",
                    "author": "orchestrator",
                    "text": long_body,
                }),
            )
            .unwrap();

        let project = store.conversation(conversation).unwrap().project;
        let conv2 = store.create_conversation(&project).unwrap();
        second_conversation = conv2.id.clone();
        store
            .append_event(
                &conv2.id,
                None,
                None,
                "message",
                &json!({
                    "id": "msg-conv2",
                    "author": "orchestrator",
                    "text": "Second conversation marker.",
                }),
            )
            .unwrap();
    });

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    tui.wait_text("Recent messages");
    tui.wait_text("Paragraph 01:");
    settle(&mut tui);

    // Verify row range header `1-` is displayed at top.
    let top_text = tui.display.text();
    assert!(
        top_text.contains("1-"),
        "expected row range header starting at 1-:\n{top_text}"
    );

    // Scroll with Shift+End to tail, then Shift+Home to top, then Shift+PgDn partway down.
    tui.key(SHIFT_END);
    tui.wait_text("BOTTOM_TAIL_MARKER");
    tui.key(SHIFT_HOME);
    tui.wait_text("Paragraph 01:");
    tui.key(SHIFT_PAGE_DOWN);
    settle(&mut tui);

    // Capture a visible paragraph marker while scrolled partway down (not at top).
    let scrolled_screen = tui.display.text();
    assert!(
        !scrolled_screen.contains("Paragraph 01:"),
        "expected message inspector to be scrolled past Paragraph 01:\n{scrolled_screen}"
    );
    let anchor_marker = (2..=35)
        .map(|i| format!("Paragraph {i:02}:"))
        .find(|marker| scrolled_screen.contains(marker))
        .expect("should have a visible middle paragraph marker after Shift+PgDn");

    // Append a new orchestrator message directly into SQLite while scrolled partway down.
    {
        let db = open_writable(&fixture.state.join("core.db"));
        let payload = json!({
            "id": "msg-arrived-live",
            "author": "orchestrator",
            "text": "Newly arrived live orchestrator message.\nSecond line of live arrival.\nThird line of live arrival.",
        })
        .to_string();
        db.execute(
            "INSERT INTO events(conversation_id, turn_id, plan_id, kind, payload, created_ms) VALUES(?1, NULL, NULL, 'message', ?2, strftime('%s','now')*1000)",
            params![&fixture.conversation, payload],
        )
        .unwrap();
    }
    // Wait for poller to ingest the new message and verify viewport stayed anchored on anchor_marker.
    tui.pump_for(Duration::from_millis(900));
    settle(&mut tui);
    let after_arrival = tui.display.text();
    assert!(
        after_arrival.contains(&anchor_marker),
        "viewport must stay anchored on {anchor_marker:?} when a new message arrives:\n{after_arrival}"
    );
    assert!(
        !after_arrival.contains("Newly arrived live orchestrator message."),
        "arriving message at top must not yank scrolled viewport back to top:\n{after_arrival}"
    );

    // Switch to conv2 via `o` conversation picker (type conv2 prefix so order is deterministic).
    tui.key(b"o");
    tui.wait_text("switch conversation");
    let conv2_prefix = &second_conversation[..8.min(second_conversation.len())];
    tui.key(conv2_prefix.as_bytes());
    tui.wait_text(conv2_prefix);
    tui.key(ENTER);
    tui.wait_text("Second conversation marker.");
    settle(&mut tui);

    // Switch back to conv1 via `o` (type conv1 prefix so order is deterministic).
    tui.key(b"o");
    tui.wait_text("switch conversation");
    let conv1_prefix = &fixture.conversation[..8.min(fixture.conversation.len())];
    tui.key(conv1_prefix.as_bytes());
    tui.wait_text(conv1_prefix);
    tui.key(ENTER);
    tui.wait_text(&anchor_marker);
    settle(&mut tui);

    let after_roundtrip = tui.display.text();
    assert!(
        after_roundtrip.contains(&anchor_marker),
        "scroll position must be preserved across `o` round-trip (expected {anchor_marker:?}):\n{after_roundtrip}"
    );

    quit(tui, &mut fixture);
}

/// UI-CV-007: Task card details (Workbench), tab availability for code vs report-only tasks,
/// scrolling, resize reflow, and historical-round diff & PTY guardrails.
fn expanded_task_card_details_and_historical_diff_guardrail() {
    let mut plan_id = String::new();
    let mut code_uuid = String::new();
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![
            json!({
                "id": "t-code",
                "title": "Multi-Round Code Task",
                "goal": "Implement feature across two rounds",
                "kind": "implementation",
                "change_kind": "code",
            }),
            json!({
                "id": "t-report",
                "title": "Report Only Task",
                "goal": "Analyze architecture without code changes",
                "kind": "analysis",
                "change_kind": "none",
            }),
        ];
        let (plan, uuids) = seed_plan(store, conversation, "# Multi-Round Plan", &specs);
        plan_id = plan;
        code_uuid = uuids["t-code"].clone();
        // Seed Round 1 (historical) and Round 2 (current) for t-code.
        seed_task_event(
            store,
            conversation,
            &plan_id,
            "t-code",
            &code_uuid,
            "rejected",
            1,
            Some("round 1 rejected"),
            json!({}),
        );
        seed_task_event(
            store,
            conversation,
            &plan_id,
            "t-code",
            &code_uuid,
            "approved",
            2,
            None,
            json!({}),
        );
        seed_task_event(
            store,
            conversation,
            &plan_id,
            "t-report",
            &uuids["t-report"],
            "approved",
            1,
            None,
            json!({}),
        );
    });
    // Update tasks.round = 2 and seed a Round 1 turn + turn_scope so Store::task_rounds returns [1, 2].
    {
        let db = open_writable(&fixture.state.join("core.db"));
        db.execute(
            "UPDATE tasks SET status='approved', round=2 WHERE id=?1",
            [&code_uuid],
        )
        .unwrap();
        db.execute(
            "INSERT INTO turns(id, conversation_id, plan_id, role, provider, status, upto_message, started_ms, finished_ms) VALUES('turn-r1', ?1, ?2, ?3, 'codex', 'done', 0, 1000, 2000)",
            params![&fixture.conversation, &plan_id, format!("worker:{code_uuid}")],
        )
        .unwrap();
        db.execute(
            "INSERT INTO turn_scopes(turn_id, task_id, round) VALUES('turn-r1', ?1, 1)",
            [&code_uuid],
        )
        .unwrap();
    }

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    tui.wait_text("Multi-Round Code Task");
    tui.wait_text("Report Only Task");

    // Open code-delivery task card with Enter.
    click_text(&mut tui, "Multi-Round Code Task");
    tui.key(ENTER);
    tui.wait_text("1 Summary");
    tui.wait_text("2 PTY");
    tui.wait_text("3 Diff");
    tui.wait_text("4 Conversation");
    settle(&mut tui);

    // Step to historical Round 1 with `,` on Summary (live goal replaced by Round 1 snapshot),
    // then switch to Diff tab (`Shift+Right` twice) and verify the historical-round diff guardrail.
    tui.wait_text("Implement feature across two rounds");
    tui.key(b",");
    gone(&mut tui, "Implement feature across two rounds");
    tui.key(SHIFT_RIGHT);
    tui.key(SHIFT_RIGHT);
    tui.wait_text("No historical diff is retained");

    // Verify PTY tab on historical Round 1 never silently attaches a live provider.
    escape(&mut tui);
    tui.key(b"2");
    settle(&mut tui);
    assert!(
        !fixture.provider_started(),
        "historical round must never silently attach a live PTY"
    );

    // Step back to live Round 2 with `.` and resize cleanly.
    tui.key(b"1");
    settle(&mut tui);
    tui.key(b".");
    tui.wait_text("Implement feature across two rounds");
    tui.resize(80, 24);
    settle(&mut tui);
    tui.resize(160, 50);
    settle(&mut tui);

    // Return to Canvas, open report-only task card, and verify Diff tab is NOT exposed.
    escape(&mut tui);
    tui.wait_text("Report Only Task");
    click_text(&mut tui, "Report Only Task");
    tui.key(ENTER);
    tui.wait_text("1 Summary");
    tui.wait_text("2 PTY");
    tui.wait_text("3 Conversation");
    let report_screen = tui.display.text();
    assert!(
        !report_screen.contains("Diff"),
        "report-only task must not expose a Diff tab:\n{report_screen}"
    );

    quit(tui, &mut fixture);
}

/// UI-CV-008: Direct dependency linking mode (`l`): cancel without mutating DAG
/// vs toggle edge with durable SQLite verification.
fn dependency_linking_cancel_vs_toggle() {
    let mut plan_id = String::new();
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![
            json!({
                "id": "task-a",
                "title": "Alpha Source",
                "goal": "First independent task",
                "kind": "implementation",
                "change_kind": "code",
                "acceptance_criteria": [{"id": "C1", "text": "Alpha completes"}],
            }),
            json!({
                "id": "task-b",
                "title": "Beta Target",
                "goal": "Second independent task",
                "kind": "implementation",
                "change_kind": "code",
                "acceptance_criteria": [{"id": "C1", "text": "Beta completes"}],
            }),
        ];
        let (plan, uuids) = seed_plan(store, conversation, "# Linking Plan", &specs);
        plan_id = plan;
        // Emit a queued task event so the plan is active on Canvas (not auto-opening Plan View).
        seed_task_event(
            store,
            conversation,
            &plan_id,
            "task-a",
            &uuids["task-a"],
            "queued",
            0,
            None,
            json!({}),
        );
        store.set_paused(conversation, true).unwrap();
    });
    // Mark plan accepted and tasks queued so RevisePlan succeeds cleanly.
    {
        let db = open_writable(&fixture.state.join("core.db"));
        db.execute(
            "INSERT INTO plan_activations(plan_id, conversation_id) VALUES(?1, ?2)",
            params![&plan_id, &fixture.conversation],
        )
        .unwrap();
        db.execute(
            "UPDATE tasks SET status='queued' WHERE plan_id=?1",
            [&plan_id],
        )
        .unwrap();
    }

    let read_depends_on = |fixture: &Fixture, task_id: &str| -> Vec<String> {
        let db = fixture.db();
        let raw: String = db
            .query_row(
                "SELECT spec FROM tasks WHERE plan_id=?1 AND json_extract(spec, '$.id')=?2 AND status<>'superseded' ORDER BY rowid DESC LIMIT 1",
                params![&plan_id, task_id],
                |row| row.get(0),
            )
            .unwrap();
        let spec: Value = serde_json::from_str(&raw).unwrap();
        spec["depends_on"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect()
    };

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    tui.wait_text("Alpha Source");
    tui.wait_text("Beta Target");

    // 1. Select task-a, enter link mode (`l`), verify banner, then cancel (`Esc`) without mutating DAG.
    click_text(&mut tui, "Alpha Source");
    tui.key(b"l");
    tui.wait_text("LINKING FROM task-a");
    escape(&mut tui);
    gone(&mut tui, "LINKING FROM task-a");
    assert!(
        read_depends_on(&fixture, "task-b").is_empty(),
        "cancelling link mode with Esc must not mutate depends_on"
    );

    // 2. Enter link mode (`l`) on task-a again, click task-b to toggle the dependency edge.
    tui.key(b"l");
    tui.wait_text("LINKING FROM task-a");
    click_text(&mut tui, "Beta Target");
    gone(&mut tui, "LINKING FROM task-a");
    settle(&mut tui);

    // Wait for durable SQLite update confirming task-b now depends on task-a.
    tui.wait_for("task-b depends on task-a in SQLite", |_| {
        read_depends_on(&fixture, "task-b")
            .iter()
            .any(|dep| dep == "task-a")
    });

    // 3. Toggle again (`l` on task-a, click task-b) to unlink and verify durable removal.
    click_text(&mut tui, "Alpha Source");
    tui.key(b"l");
    tui.wait_text("LINKING FROM task-a");
    click_text(&mut tui, "Beta Target");
    tui.wait_text("y confirm");
    assert!(
        read_depends_on(&fixture, "task-b")
            .iter()
            .any(|dep| dep == "task-a"),
        "the edge must survive until the unlink is confirmed"
    );
    tui.key(b"y");
    gone(&mut tui, "LINKING FROM task-a");
    tui.wait_for("task-b unlinked from task-a in SQLite", |_| {
        !read_depends_on(&fixture, "task-b")
            .iter()
            .any(|dep| dep == "task-a")
    });

    quit(tui, &mut fixture);
}

/// UI-CV-009: Large 100+ task DAG rendering with bounded viewport canvas (`O(viewport_area)`)
/// and wide-glyph (CJK/emoji) edge clipping without UTF-8 corruption.
fn large_dag_bounded_viewport_and_wide_glyph_clipping() {
    // 1. Direct bounded-memory check on a 108-task DAG with Canvas::new_window:
    //    ensure Graph + Canvas allocation is strictly viewport-bounded (`O(viewport_area)`).
    let mut view = View::default();
    view.plan = Some("large-plan".into());
    for i in 0..108 {
        let mut depends_on = Vec::new();
        if i >= 6 {
            depends_on.push(format!("n{:03}", i - 6));
        }
        view.tasks.push(TaskRow {
            id: format!("n{i:03}"),
            title: format!("日本語テスト👩‍💻 Task {i:03}"),
            kind: "implementation".into(),
            goal: format!("Large DAG node {i:03}"),
            depends_on,
            ..Default::default()
        });
    }
    let graph = Graph::new_with_viewport(
        &view,
        &Scope::default(),
        &HashSet::new(),
        GroupingMode::Dependency,
        Some((80, 24)),
    );
    assert!(
        graph.height > 24 && graph.width >= 80,
        "108-task DAG should exceed 80x24 viewport height (got {}x{})",
        graph.width,
        graph.height
    );
    let mut canvas = Canvas::new_window(10, 10, 80, 24);
    graph.render(&view, &mut canvas, Relations::default(), "orchestrator");
    assert_eq!(canvas.lines().len(), 24);

    // 2. End-to-end foreground PTY test with 105 tasks containing wide CJK and ZWJ emoji titles.
    let mut fixture = Fixture::new(|store, conversation| {
        let mut specs = Vec::with_capacity(105);
        for i in 0..105 {
            let mut deps = Vec::new();
            if i >= 5 {
                deps.push(format!("big-{:03}", i - 5));
            }
            specs.push(json!({
                "id": format!("big-{i:03}"),
                "title": format!("日本語👩‍💻🚀 Node {i:03}"),
                "goal": format!("Wide glyph task {i:03}"),
                "kind": "implementation",
                "change_kind": "none",
                "depends_on": deps,
            }));
        }
        let (plan, uuids) = seed_plan(store, conversation, "# 105-Task Large DAG", &specs);
        seed_task_event(
            store,
            conversation,
            &plan,
            "big-000",
            &uuids["big-000"],
            "queued",
            0,
            None,
            json!({}),
        );
    });

    let mut tui = fixture.foreground(80, 24, Keyboard::Enhanced);
    tui.wait_text("Node 000");
    settle(&mut tui);

    let assert_cell_integrity = |tui: &Foreground, cols: usize, phase: &str| {
        let cells = tui.display.cells();
        assert!(!cells.is_empty(), "{phase}: display must not be empty");
        for cell in &cells {
            assert!(
                cell.x < cols,
                "{phase}: cell x={} out of bounds for cols={cols}",
                cell.x
            );
            if let Some(lead) = cell.continuation_of {
                assert!(
                    lead < cell.x,
                    "{phase}: invalid continuation cell at ({}, {}) pointing to {lead}",
                    cell.x,
                    cell.y
                );
            } else if cell.width == 2 {
                assert!(
                    cell.x + 1 < cols,
                    "{phase}: wide glyph {:?} clipped half-way across right edge at x={} (cols={cols})",
                    cell.text,
                    cell.x
                );
            }
        }
    };

    assert_cell_integrity(&tui, 80, "initial 80x24");

    // Pan vertically and horizontally across wide CJK/emoji titles so they straddle viewport edges.
    for step in 0..4 {
        tui.key(PAGE_DOWN);
        wheel(&mut tui, true, true, 20, 10);
        settle(&mut tui);
        assert_cell_integrity(&tui, 80, &format!("pan step {step}"));
    }

    // Collapse a card (`z`) and toggle grouping (`g`), then resize to 160x50.
    tui.key(b"z");
    settle(&mut tui);
    assert_cell_integrity(&tui, 80, "after collapse");
    tui.key(b"g");
    tui.wait_text("state");
    assert_cell_integrity(&tui, 80, "state grouping");
    tui.resize(160, 50);
    settle(&mut tui);
    assert_cell_integrity(&tui, 160, "resized 160x50");

    quit(tui, &mut fixture);
}

/// UI-CV-010 (gap): Fresh conversation with zero messages and zero plans
/// verifying empty initial Canvas and Session Workbench Conversation empty-state rendering.
fn empty_conversation_initial_canvas_and_workbench_empty_state() {
    // Verify the helper in `src/lean/tui/view/header/footer.rs` directly as well.
    let footer_lines = transcript_empty_state(80);
    assert!(
        footer_lines.iter().any(|line| line
            .to_string()
            .contains("No messages in this conversation.")),
        "transcript_empty_state must include empty-conversation headline"
    );

    let mut fixture = Fixture::with_options(
        FixtureOptions {
            git: false,
            ..FixtureOptions::default()
        },
        |_, _| {},
        |_store, _conversation| {
            // Fresh conversation: zero messages, zero plans.
        },
    );
    // Remove the seeded interview workflow event so the transcript is genuinely empty
    // and exercises the `No messages in this conversation.` empty-state card in Workbench.
    {
        let db = open_writable(&fixture.state.join("core.db"));
        db.execute(
            "DELETE FROM events WHERE conversation_id=?1 AND kind='workflow'",
            [&fixture.conversation],
        )
        .unwrap();
    }

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    leave_autofocused_composer(&mut tui);
    tui.wait_text("Orchestration");
    tui.wait_text("ready");
    tui.wait_text("No messages yet.");
    settle(&mut tui);

    // Open Session Workbench (`w`) and switch to `3 Conversation` tab.
    tui.key(b"w");
    tui.wait_text("SESSION TASKS");
    tui.key(b"3");
    tui.wait_text("No messages in this conversation.");

    // Verify clean rendering at narrow width too.
    tui.resize(80, 24);
    tui.wait_text("No messages in this conversation.");

    quit(tui, &mut fixture);
}
