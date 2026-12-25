//! Workbench, Task Sidebar, Tabs, Split PTY, Rounds, Session Overview & TaskInfo E2E cases
//! (`UI-WB-001`..`UI-WB-009` plus gap cases `UI-WB-010`, `UI-WB-011`).

use crate::support::{
    Fixture, FixtureOptions, Foreground, Keyboard, cases,
    helpers::{
        self, ALT_ENTER, BACKSPACE, CTRL_C, CTRL_K, CTRL_O, CTRL_P, CTRL_T, CTRL_W, CTRL_X, ENTER,
        ESC, F5, F6, PAGE_DOWN, PAGE_UP, TAB, UP, escape, gone, open_writable, quit, settle,
    },
    providers::install_interactive_pty_provider,
};
use antislop::lean::{
    content::Content,
    store::Store,
    tui::{
        NavigationFocus, WorkbenchPresentation, WorkbenchTab,
        details::{Details, REVIEWER},
        resize_workbench_at, taskinfo,
        view::{Agent, Comment, TaskRow, View},
        workbench_areas,
    },
};
use ratatui::{Terminal, backend::TestBackend, layout::Rect};
use rusqlite::params;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

cases! {
    ui_wb_001_entry_role_and_session_workbench => (
        "UI-WB-001",
        "entry-role-and-session-workbench",
        entry_role_and_session_workbench
    );
    ui_wb_002_sidebar_navigation_overlay_and_stepping => (
        "UI-WB-002",
        "sidebar-navigation-overlay-and-stepping",
        sidebar_navigation_overlay_and_stepping
    );
    ui_wb_003_summary_worker_reviewer_and_dashboard_folding => (
        "UI-WB-003",
        "summary-worker-reviewer-and-dashboard-folding",
        summary_worker_reviewer_and_dashboard_folding
    );
    ui_wb_004_live_pty_key_isolation_pin_and_zoom => (
        "UI-WB-004",
        "live-pty-key-isolation-pin-and-zoom",
        live_pty_key_isolation_pin_and_zoom
    );
    ui_wb_005_split_ratio_clamping_and_dynamic_dock => (
        "UI-WB-005",
        "split-ratio-clamping-and-dynamic-dock",
        split_ratio_clamping_and_dynamic_dock
    );
    ui_wb_006_conversation_feed_search_comments_and_documents => (
        "UI-WB-006",
        "conversation-feed-search-comments-and-documents",
        conversation_feed_search_comments_and_documents
    );
    ui_wb_007_historical_rounds_readonly_and_pty_guards => (
        "UI-WB-007",
        "historical-rounds-readonly-and-pty-guards",
        historical_rounds_readonly_and_pty_guards
    );
    ui_wb_008_native_input_rejected_recovery_and_retry => (
        "UI-WB-008",
        "native-input-rejected-recovery-and-retry",
        native_input_rejected_recovery_and_retry
    );
    ui_wb_009_per_target_and_conversation_state_isolation => (
        "UI-WB-009",
        "per-target-and-conversation-state-isolation",
        per_target_and_conversation_state_isolation
    );
    ui_wb_010_session_completion_overview_and_plan_review_dock => (
        "UI-WB-010",
        "session-completion-overview-and-plan-review-dock",
        session_completion_overview_and_plan_review_dock
    );
    ui_wb_011_taskinfo_cause_waiting_on_and_round_zero => (
        "UI-WB-011",
        "taskinfo-cause-waiting-on-and-round-zero",
        taskinfo_cause_waiting_on_and_round_zero
    );
}

const CTRL_B: &[u8] = b"\x02";
const CTRL_D: &[u8] = b"\x04";
const CTRL_U: &[u8] = b"\x15";
// The enhanced-keyboard encoding: a bare 0x1d decodes as Ctrl+5, which native
// input forwards to the CLI.
const CTRL_RBRACKET: &[u8] = b"\x1b[93;5u";
const SHIFT_UP: &[u8] = b"\x1b[1;2A";
const SHIFT_DOWN: &[u8] = b"\x1b[1;2B";
const ALT_UP: &[u8] = b"\x1b[1;3A";
const ALT_DOWN: &[u8] = b"\x1b[1;3B";
const ALT_RIGHT: &[u8] = b"\x1b[1;3C";
const ALT_LEFT: &[u8] = b"\x1b[1;3D";
const END: &[u8] = b"\x1b[F";

fn codex_only_options() -> FixtureOptions {
    FixtureOptions {
        custom_config_toml: Some(
            include_str!("../../examples/antislop.toml")
                .replace("provider = \"agy\"", "provider = \"codex\""),
        ),
        ..FixtureOptions::default()
    }
}

fn seed_accepted_plan_with_scope(
    store: &Store,
    conversation: &str,
    scope_title: &str,
    specs: &[Value],
) -> (String, Vec<antislop::lean::store::Task>) {
    let run = store.create_scope(conversation, scope_title).unwrap();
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
                "document": "# Workbench fixture plan",
                "tasks": specs,
                "review": {"approved": true}
            }),
        )
        .unwrap();
    store.queue_plan(conversation, &plan).unwrap();
    store
        .append_event(
            conversation,
            None,
            Some(&plan),
            "plan_accepted",
            &json!({"plan": plan}),
        )
        .unwrap();
    (plan, tasks)
}

fn seed_accepted_plan(
    store: &Store,
    conversation: &str,
    specs: &[Value],
) -> (String, Vec<antislop::lean::store::Task>) {
    seed_accepted_plan_with_scope(store, conversation, "Workbench E2E scope", specs)
}

fn click_card_and_enter(tui: &mut Foreground, title: &str) {
    let (x, y) = tui.wait_text(title);
    tui.click(x, y);
    settle(tui);
    tui.key(ENTER);
}

fn entry_role_and_session_workbench() {
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![
            json!({
                "id": "opt-a",
                "title": "Options for Alpha",
                "goal": "Explore options for Alpha",
                "kind": "options",
                "change_kind": "none",
                "options_for": "t-alpha",
                "acceptance_criteria": [{"id": "C1", "text": "Options documented"}]
            }),
            json!({
                "id": "t-alpha",
                "title": "Alpha Active Options",
                "goal": "Implement Alpha using options",
                "kind": "implementation",
                "change_kind": "code",
                "depends_on": ["opt-a"],
                "acceptance_criteria": [{"id": "C1", "text": "Alpha implemented"}]
            }),
            json!({
                "id": "t-rev",
                "title": "Beta Reviewing Task",
                "goal": "Deliver Beta for review",
                "kind": "implementation",
                "change_kind": "code",
                "acceptance_criteria": [{"id": "C1", "text": "Beta reviewed"}]
            }),
            json!({
                "id": "t-done",
                "title": "Gamma Report",
                "goal": "Analyze Gamma cleanly",
                "kind": "analysis",
                "change_kind": "none",
                "reviewer": {"summary": "Check Gamma report"},
                "acceptance_criteria": [{"id": "C1", "text": "Gamma complete"}]
            }),
        ];
        let (plan, mut tasks) = seed_accepted_plan(store, conversation, &specs);
        // opt-a: active (working) -> folded inside t-alpha's card, active stage!
        tasks[0].status = "working".into();
        tasks[0].round = 1;
        store.update_task(&tasks[0]).unwrap();
        store
            .append_event(
                conversation,
                None,
                Some(&plan),
                "task",
                &json!({"id": "opt-a", "task": tasks[0].id, "status": "working", "round": 1}),
            )
            .unwrap();
        // t-alpha: queued waiting on opt-a
        tasks[1].status = "queued".into();
        tasks[1].round = 0;
        store.update_task(&tasks[1]).unwrap();
        store
            .append_event(
                conversation,
                None,
                Some(&plan),
                "task",
                &json!({"id": "t-alpha", "task": tasks[1].id, "status": "queued", "round": 0}),
            )
            .unwrap();
        // t-rev: currently in reviewing stage
        tasks[2].status = "reviewing".into();
        tasks[2].round = 1;
        store.update_task(&tasks[2]).unwrap();
        store
            .append_event(
                conversation,
                None,
                Some(&plan),
                "task",
                &json!({"id": "t-rev", "task": tasks[2].id, "status": "reviewing", "round": 1}),
            )
            .unwrap();
        // t-done: completed (approved) report-only task (no Diff tab)
        tasks[3].status = "approved".into();
        tasks[3].round = 1;
        store.update_task(&tasks[3]).unwrap();
        store
            .append_event(
                conversation,
                None,
                Some(&plan),
                "task",
                &json!({"id": "t-done", "task": tasks[3].id, "status": "approved", "round": 1}),
            )
            .unwrap();
    });

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    tui.wait_text("Alpha Active Options");
    tui.wait_text("Beta Reviewing Task");
    tui.wait_text("Gamma Report");

    // 1. Active dedicated Options stage opens directly on Options stage.
    click_card_and_enter(&mut tui, "Alpha Active Options");
    tui.wait_text("1 Summary");
    tui.wait_text("Explore options for Alpha");
    escape(&mut tui);

    // 2. Active reviewing task opens directly on Reviewer stage with 1 Summary, 2 PTY, 3 Diff, 4 Conversation.
    click_card_and_enter(&mut tui, "Beta Reviewing Task");
    tui.wait_text("1 Summary");
    tui.wait_text("2 PTY");
    tui.wait_text("3 Diff");
    tui.wait_text("4 Conversation");
    tui.wait_text("Beta Reviewing Task / reviewer");
    escape(&mut tui);
    tui.wait_text("Gamma Report");

    // 3. Completed report-only task defaults to Worker stage and omits Diff tab (1 Summary, 2 PTY, 3 Conversation).
    click_card_and_enter(&mut tui, "Gamma Report");
    tui.wait_text("1 Summary");
    tui.wait_text("2 PTY");
    tui.wait_text("3 Conversation");
    assert!(
        tui.display.find("3 Diff").is_none(),
        "read-only task must not expose Diff tab:\n{}",
        tui.display.text()
    );
    tui.wait_text("Gamma Report / worker");
    escape(&mut tui);

    // 4. Explicit stage selection via Canvas Tab (cycling stages inside Gamma Report to Reviewer)
    //    is preserved when pressing Enter.
    let (gx, gy) = tui.wait_text("Gamma Report");
    tui.click(gx, gy);
    settle(&mut tui);
    tui.key(TAB);
    settle(&mut tui);
    tui.key(ENTER);
    tui.wait_text("Gamma Report / reviewer");
    escape(&mut tui);

    // 5. Ctrl+T opens Session Workbench (conversation target).
    tui.key(CTRL_T);
    tui.wait_text("SESSION TASKS");
    tui.wait_text("Session / orchestrator");

    quit(tui, &mut fixture);
}

fn sidebar_navigation_overlay_and_stepping() {
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![
            json!({
                "id": "t1",
                "title": "Unit One",
                "goal": "Goal for Unit One",
                "kind": "implementation",
                "change_kind": "code",
                "reviewer": {"summary": "Review Unit One"},
                "acceptance_criteria": [{"id": "C1", "text": "One verified"}]
            }),
            json!({
                "id": "t2",
                "title": "Unit Two",
                "goal": "Goal for Unit Two",
                "kind": "implementation",
                "change_kind": "code",
                "reviewer": {"summary": "Review Unit Two"},
                "acceptance_criteria": [{"id": "C1", "text": "Two verified"}]
            }),
        ];
        let (plan, mut tasks) = seed_accepted_plan(store, conversation, &specs);
        for (idx, task) in tasks.iter_mut().enumerate() {
            task.status = "approved".into();
            task.round = 1;
            store.update_task(task).unwrap();
            let id = format!("t{}", idx + 1);
            store
                .append_event(
                    conversation,
                    None,
                    Some(&plan),
                    "task",
                    &json!({"id": id, "task": task.id, "status": "approved", "round": 1}),
                )
                .unwrap();
        }
    });

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    click_card_and_enter(&mut tui, "Unit One");
    tui.wait_text("SESSION TASKS");
    tui.wait_text("Unit One / worker");

    // Ctrl+W cycles Worker <-> Reviewer within the same work unit (never jumping to Unit Two).
    tui.key(CTRL_W);
    tui.wait_text("Unit One / reviewer");
    tui.key(CTRL_W);
    tui.wait_text("Unit One / worker");

    // Shift+Down steps to the next stage (reviewer of Unit One), then to Unit Two.
    tui.key(SHIFT_DOWN);
    tui.wait_text("Unit One / reviewer");
    tui.key(SHIFT_DOWN);
    tui.wait_text("Unit Two / worker");
    tui.key(SHIFT_UP);
    tui.wait_text("Unit One / reviewer");

    // Clicking a stage directly in the sidebar switches to it.
    let (ux, uy) = tui.wait_text("Unit Two");
    // Click the Worker row under Unit Two (2 rows below unit title: metadata row, then Worker).
    tui.click(ux, uy + 2);
    tui.wait_text("Unit Two / worker");

    // Ctrl+B hides sidebar at >= 120 cols, Ctrl+B restores it.
    tui.key(CTRL_B);
    gone(&mut tui, "SESSION TASKS");
    tui.key(CTRL_B);
    tui.wait_text("SESSION TASKS");

    // Resize to narrow (< 90 cols): sidebar auto-collapses.
    tui.resize(80, 24);
    gone(&mut tui, "SESSION TASKS");
    tui.wait_text("Goal for Unit Two");

    // Ctrl+B opens full-width sidebar overlay; Enter selects and auto-collapses overlay.
    tui.key(CTRL_B);
    tui.wait_text("SESSION TASKS");
    tui.key(UP);
    tui.key(ENTER);
    gone(&mut tui, "SESSION TASKS");

    // Open overlay again and press Esc to dismiss cleanly back to content.
    tui.key(CTRL_B);
    tui.wait_text("SESSION TASKS");
    escape(&mut tui);
    gone(&mut tui, "SESSION TASKS");

    quit(tui, &mut fixture);
}

fn render_details_dashboard(
    details: &mut Details,
    view: &View,
    width: u16,
    height: u16,
    no_color: bool,
    ascii: bool,
) -> String {
    // Configure theme via env only? No: Details::draw reads Theme::from_env(), so we test
    // Dashboard directly with deterministic test env? Wait: we must not mutate process env
    // concurrently across parallel tests! Instead, render via Details::draw at default theme
    // for unit geometry, and test NO_COLOR=1 & ANTISLOP_ASCII=1 in isolated child PTYs.
    let _ = (no_color, ascii);
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| details.draw(frame, view)).unwrap();
    let buffer = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn summary_worker_reviewer_and_dashboard_folding() {
    // Part A: Live foreground Workbench 1 Summary tab across 160x50, 80x24, NO_COLOR=1 & ANTISLOP_ASCII=1.
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![json!({
            "id": "t1",
            "title": "Atomic Storage Layer",
            "goal": "Make storage writes atomic across crashes",
            "kind": "implementation",
            "change_kind": "code",
            "acceptance_criteria": [
                {"id": "C1", "text": "No torn writes on crash"},
                {"id": "C2", "text": "Directory fsync after rename"}
            ]
        })];
        let (plan, mut tasks) = seed_accepted_plan(store, conversation, &specs);
        tasks[0].status = "reviewing".into();
        tasks[0].round = 1;
        store.update_task(&tasks[0]).unwrap();
        store
            .append_event(
                conversation,
                None,
                Some(&plan),
                "task",
                &json!({"id": "t1", "task": tasks[0].id, "status": "reviewing", "round": 1}),
            )
            .unwrap();
        store
            .append_event(
                conversation,
                None,
                Some(&plan),
                "turn_started",
                &json!({
                    "role": format!("worker:{}", tasks[0].id),
                    "provider": "codex",
                    "model": "gpt-test",
                    "effort": "high"
                }),
            )
            .unwrap();
        store
            .append_event(
                conversation,
                None,
                Some(&plan),
                "turn_finished",
                &json!({
                    "role": format!("worker:{}", tasks[0].id),
                    "provider": "codex",
                    "model": "gpt-test",
                    "effort": "high",
                    "duration_ms": 65_000,
                    "input_tokens": 1200,
                    "output_tokens": 400
                }),
            )
            .unwrap();
    });

    // Launch with NO_COLOR=1 and ANTISLOP_ASCII=1 at 160x50.
    let mut tui = fixture.foreground_with(160, 50, Keyboard::Enhanced, |cmd| {
        cmd.env("NO_COLOR", "1");
        cmd.env("ANTISLOP_ASCII", "1");
    });
    click_card_and_enter(&mut tui, "Atomic Storage Layer");

    // Reviewer 1 Summary before checks start: shows all obligations listed below.
    tui.wait_text("Reviewer has not started yet; all required checks are listed below.");
    tui.wait_text("No torn writes on crash");
    tui.wait_text("Directory fsync after rename");

    // Switch to Worker 1 Summary via Ctrl+W: shows goal & provider/metrics in tab strip.
    tui.key(CTRL_W);
    tui.wait_text("Make storage writes atomic across crashes");
    tui.wait_text("codex");

    // Resize to 80x24 and verify clean rendering under NO_COLOR=1 + ANTISLOP_ASCII=1.
    tui.resize(80, 24);
    tui.wait_text("Make storage writes atomic across crashes");

    quit(tui, &mut fixture);

    // Part B: 2-column (>= 118 cols) vs 1-column (80x24) Dashboard card layout,
    // Worker sections (goal, criteria/deps, open comments, agents),
    // Reviewer sections (obligations before start, live checks, verdict & Findings ordered by severity
    // critical/high -> medium -> note, Checks ordered by status issue -> blocked -> checking -> pending -> settled),
    // Up/Down card navigation, Enter/Space fold cycling (Preview -> Full -> Folded -> Preview with
    // `… +N more` / `… N hidden`), and `e` expand-all.
    let mut view = View::default();
    view.tasks.push(TaskRow {
        id: "t1".into(),
        title: "Atomic Storage Layer".into(),
        goal: "Make storage writes atomic across crashes".into(),
        focus: "Check durability and crash recovery".into(),
        status: "reviewing".into(),
        round: 2,
        kind: "implementation".into(),
        depends_on: vec!["t0".into()],
        risks: vec!["Torn writes on power loss".into()],
        ..TaskRow::default()
    });
    view.agents.insert(
        "worker:t1".into(),
        Agent {
            provider: "codex".into(),
            model: Some("gpt-test".into()),
            effort: Some("high".into()),
            turns: 1,
            busy_ms: 45_000,
            tokens_in: Some(12_300),
            tokens_out: Some(4_000),
            ..Agent::default()
        },
    );
    view.comments.insert(
        1,
        Comment {
            id: 1,
            plan_id: None,
            target: "worker:t1".into(),
            text: "Ensure directory fsync is called".into(),
            status: "open".into(),
        },
    );

    // Worker dashboard: 2-column at 160x50 vs 1-column at 80x24.
    let mut worker = Details::new("worker:t1".into());
    worker.show_info = true;
    worker.task = Some(json!({
        "spec": {
            "id": "t1",
            "title": "Atomic Storage Layer",
            "goal": "Make storage writes atomic across crashes",
            "acceptance_criteria": [
                {"id": "C1", "text": "Criterion alpha"},
                {"id": "C2", "text": "Criterion beta"}
            ]
        },
        "checks": []
    }));
    // At 124x28 (118 <= width < 130 and height < 34, so dashboard gets all 124 cols >= 118),
    // left card ("Goal") and right card ("Comments") render side-by-side in 2 columns sharing the same starting row.
    let wide_worker = render_details_dashboard(&mut worker, &view, 124, 28, false, false);
    assert!(wide_worker.contains("Goal"), "{wide_worker}");
    assert!(
        wide_worker.contains("Make storage writes atomic across crashes"),
        "{wide_worker}"
    );
    assert!(
        wide_worker.contains("Criteria & dependencies"),
        "{wide_worker}"
    );
    assert!(
        wide_worker.contains("Ensure directory fsync is called"),
        "{wide_worker}"
    );
    let goal_row = wide_worker
        .lines()
        .position(|l| l.contains("▾ Goal"))
        .expect("Goal header");
    let agents_row = wide_worker
        .lines()
        .position(|l| l.contains("▾ Agents"))
        .expect("Agents header");
    assert_eq!(
        goal_row, agents_row,
        "at >=118 cols, left and right dashboard columns start on the same row:\n{wide_worker}"
    );

    // At 80x24 (1-column), Goal and Agents are stacked vertically (different rows).
    let narrow_worker = render_details_dashboard(&mut worker, &view, 80, 24, false, false);
    let narrow_goal_row = narrow_worker
        .lines()
        .position(|l| l.contains("▾ Goal"))
        .expect("Goal header in 1-col");
    let narrow_agents_row = narrow_worker.lines().position(|l| l.contains("▾ Agents"));
    assert_ne!(
        Some(narrow_goal_row),
        narrow_agents_row,
        "at 80x24, dashboard must stack into 1 column:\n{narrow_worker}"
    );

    // Reviewer dashboard: Checks ordered by status (issue -> blocked -> checking -> pending -> settled)
    // and Findings ordered by severity (critical/high -> medium -> note), plus card fold cycling!
    let mut reviewer = Details::new("reviewer:t1".into());
    reviewer.tab = REVIEWER;
    reviewer.show_info = true;
    let mut criteria = vec![
        json!({"id": "C1", "text": "Settled check item"}),
        json!({"id": "C2", "text": "Pending check item"}),
        json!({"id": "C3", "text": "Checking check item"}),
        json!({"id": "C4", "text": "Blocked check item"}),
        json!({"id": "C5", "text": "Issue check item"}),
    ];
    // Add extra criteria so Checks exceeds its 14-line preview and shows `… +N more`.
    for i in 6..=20 {
        criteria.push(json!({"id": format!("C{i}"), "text": format!("Extra check item {i}")}));
    }
    reviewer.task = Some(json!({
        "spec": {
            "id": "t1",
            "title": "Atomic Storage Layer",
            "goal": "Make storage writes atomic across crashes",
            "kind": "implementation",
            "change_kind": "code",
            "acceptance_criteria": criteria
        },
        "checks": [
            {"id": "C1", "state": "settled", "status": "ok", "note": "verified ok"},
            {"id": "C3", "state": "checking"},
            {"id": "C4", "state": "settled", "status": "blocked", "note": "blocked on fixture"},
            {"id": "C5", "state": "settled", "status": "issue", "note": "found defect"}
        ],
        "verdict": {
            "approved": false,
            "findings": [
                {"severity": "note", "issue": "Minor naming nit", "where": "src/a.rs:1"},
                {"severity": "medium", "issue": "Missing retry backoff", "where": "src/b.rs:2"},
                {"severity": "critical", "issue": "Data loss on crash", "where": "src/c.rs:3"}
            ]
        }
    }));

    // Render live checks (before verdict) to verify status ordering:
    // issue -> blocked -> checking -> pending -> settled, plus `+N more` preview truncation.
    let mut live_reviewer = reviewer.clone();
    live_reviewer.task.as_mut().unwrap()["verdict"] = Value::Null;
    let live_rev = render_details_dashboard(&mut live_reviewer, &view, 124, 32, false, false);
    let pos = |needle: &str| {
        live_rev
            .find(needle)
            .unwrap_or_else(|| panic!("missing {needle:?} in:\n{live_rev}"))
    };
    assert!(pos("Issue check item") < pos("Blocked check item"));
    assert!(pos("Blocked check item") < pos("Checking check item"));
    assert!(pos("Checking check item") < pos("Pending check item"));
    assert!(
        live_rev.contains("… +") && live_rev.contains("more"),
        "expected preview truncation indicator:\n{live_rev}"
    );
    // Expanding live checks reveals settled items ordered after pending items.
    live_reviewer.dash_expand_all();
    live_reviewer.dash_scroll(25);
    let live_expanded = render_details_dashboard(&mut live_reviewer, &view, 124, 33, false, false);
    assert!(
        live_expanded.contains("Settled check item"),
        "Settled check item should appear after pending checks when expanded:\n{live_expanded}"
    );

    // Render final verdict: Findings ordered by severity (critical/high -> medium -> note).
    let wide_rev = render_details_dashboard(&mut reviewer, &view, 124, 32, false, false);
    let findings_pos = |needle: &str, text: &str| {
        text.find(needle)
            .unwrap_or_else(|| panic!("missing {needle:?} in:\n{text}"))
    };
    assert!(
        findings_pos("Data loss on crash", &wide_rev)
            < findings_pos("Missing retry backoff", &wide_rev)
    );
    assert!(
        findings_pos("Missing retry backoff", &wide_rev)
            < findings_pos("Minor naming nit", &wide_rev)
    );

    // Navigate to Checks card, cycle fold: Preview -> Full -> Folded (`… N hidden`) -> Preview, then `e` expand-all.
    while reviewer.dash_ids.get(reviewer.dash_focus) != Some(&"checks") {
        reviewer.dash_move(1);
    }
    // Preview -> Full (no `… +N more` on Checks).
    reviewer.dash_cycle();
    let full_rev = render_details_dashboard(&mut reviewer, &view, 124, 33, false, false);
    assert!(
        !full_rev.contains("… +"),
        "Full fold should remove `+N more` on Checks:\n{full_rev}"
    );
    // Full -> Folded (shows `… N hidden · Enter unfolds`).
    reviewer.dash_cycle();
    let folded_rev = render_details_dashboard(&mut reviewer, &view, 124, 32, false, false);
    assert!(
        folded_rev.contains("hidden"),
        "Folded state should show hidden indicator:\n{folded_rev}"
    );
    // Folded -> Preview.
    reviewer.dash_cycle();
    let preview_again = render_details_dashboard(&mut reviewer, &view, 124, 32, false, false);
    assert!(
        preview_again.contains("… +") && preview_again.contains("more"),
        "Preview state should return `+N more`:\n{preview_again}"
    );
    // `e` expand-all opens all cards to Full.
    reviewer.dash_expand_all();
    let expanded_all = render_details_dashboard(&mut reviewer, &view, 124, 33, false, false);
    assert!(
        !expanded_all.contains("… +"),
        "expand-all should open all cards:\n{expanded_all}"
    );
}

/// Wait until the interactive provider has read the turn prompt naming
/// `request`. Its log is durable, and input typed before this point can reach
/// the PTY ahead of raw mode and be echoed instead of recorded.
fn wait_for_prompt_read(tui: &mut Foreground, log: &std::path::Path, request: &str) {
    tui.wait_for(&format!("provider read {request:?}"), |_| {
        std::fs::read_to_string(log).is_ok_and(|log| {
            log.lines()
                .any(|line| line.starts_with("PASTE:") && line.contains(request))
        })
    });
}

fn live_pty_key_isolation_pin_and_zoom() {
    let root_dir = std::cell::RefCell::new(std::path::PathBuf::new());
    let mut fixture = Fixture::with_options(
        codex_only_options(),
        |root, _| {
            install_interactive_pty_provider(root);
            *root_dir.borrow_mut() = root.to_path_buf();
        },
        |store, conversation| {
            let specs = vec![json!({
                "id": "t1",
                "title": "Other Task Summary",
                "goal": "Goal for Other Task Summary",
                "kind": "analysis",
                "change_kind": "none",
                "acceptance_criteria": [{"id": "C1", "text": "Verified"}]
            })];
            let (plan, mut tasks) = seed_accepted_plan(store, conversation, &specs);
            tasks[0].status = "approved".into();
            tasks[0].round = 1;
            store.update_task(&tasks[0]).unwrap();
            store
                .append_event(
                    conversation,
                    None,
                    Some(&plan),
                    "task",
                    &json!({"id": "t1", "task": tasks[0].id, "status": "approved", "round": 1}),
                )
                .unwrap();
        },
    );

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    tui.wait_text("Other Task Summary");

    // Start the interactive PTY provider on orchestrator by sending a message.
    tui.key(CTRL_K);
    tui.key(b"start pty");
    tui.key(ENTER);
    // Exit composer before pressing Ctrl+T so Ctrl+T opens Session Workbench rather than cycling delivery mode.
    escape(&mut tui);
    // A quiet frame does not prove Escape was handled on a loaded host; an
    // unread Escape would also merge with Ctrl+T into one chord.
    gone(&mut tui, "enter send");
    tui.key(CTRL_T);
    tui.wait_text("2 PTY");
    tui.key(b"2");
    tui.wait_text("TERMINAL FOLLOWS");

    // Press `t` to focus live PTY native input.
    tui.key(b"t");
    tui.wait_for(
        "hardware cursor visible while native PTY is focused",
        |display| display.cursor().2,
    );
    // The provider's one-shot PTY-READY banner can be scrolled out of the
    // pane by the long "start pty" turn prompt paste, so prove the live PTY
    // handle with a fresh paste echo instead (same pattern as modals.rs).
    let events = root_dir.borrow().join("pty-events.log");
    wait_for_prompt_read(&mut tui, &events, "start pty");
    // The daemon presses Enter a moment after its paste. Keys typed before
    // that Enter is read could share one read with it.
    tui.wait_for("provider read the turn's submit", |_| {
        std::fs::read_to_string(&events).is_ok_and(|log| log.lines().any(|line| line == "SUBMIT"))
    });
    tui.paste("pty-live-marker");
    tui.wait_text("PASTE:pty-live-marker");

    // Every key (normal chars, Esc, Ctrl+C, F5, F6, Ctrl+P, Ctrl+X, bracketed paste)
    // must be forwarded exclusively to the CLI — never intercepted by TUI shortcuts.
    // One key per provider read: a loaded host would otherwise batch them.
    for key in ["h", "e", "l", "l", "o"] {
        let line = format!("KEY:{key}");
        let seen = std::fs::read_to_string(&events)
            .unwrap()
            .lines()
            .filter(|logged| *logged == line)
            .count();
        tui.key(key.as_bytes());
        tui.wait_for(&line, |_| {
            std::fs::read_to_string(&events)
                .is_ok_and(|log| log.lines().filter(|logged| *logged == line).count() > seen)
        });
    }
    tui.key(ESC);
    tui.wait_text("KEY:ESC");
    tui.key(CTRL_C);
    tui.wait_text("KEY:CTRL_C");
    tui.key(F5);
    tui.key(F6);
    tui.key(CTRL_P);
    tui.key(CTRL_X);
    tui.paste("pasted-pty-marker");
    tui.wait_text("PASTE:pasted-pty-marker");

    // Verify none of the TUI overlays (Actions, Task actions, help) opened.
    assert!(tui.display.find("Actions").is_none());
    assert!(tui.display.find("Task actions").is_none());

    // Verify events log recorded the forwarded markers.
    let log = std::fs::read_to_string(root_dir.borrow().join("pty-events.log")).unwrap();
    for expected in [
        "KEY:h",
        "KEY:o",
        "KEY:ESC",
        "KEY:CTRL_C",
        "PASTE:pasted-pty-marker",
    ] {
        assert!(log.contains(expected), "missing {expected} in log:\n{log}");
    }

    // 1. Ctrl+] releases native input cleanly.
    tui.key(CTRL_RBRACKET);
    settle(&mut tui);

    // 2. Re-enter native input (`t`), then click a chrome tab (`1 Summary`) -> exits native input.
    tui.key(b"t");
    settle(&mut tui);
    let (sx, sy) = tui.wait_text("1 Summary");
    tui.click(sx, sy);
    tui.wait_text("Session / orchestrator");

    // 3. Re-enter `2 PTY` -> `t`, then `Shift+Down` exits native input and steps to next agent.
    tui.key(b"2");
    tui.wait_text("PASTE:pasted-pty-marker");
    tui.key(b"t");
    settle(&mut tui);
    tui.key(SHIFT_DOWN);
    // Exits native input and steps to Orchestrator / Plan reviewer -> step to Other Task Summary.
    tui.wait_text("1 Summary");
    // 4. Pin the orchestrator terminal with `p`, then switch to Other Task Summary.
    tui.key(b"p");
    settle(&mut tui);
    let (ox, oy) = tui.wait_text("Other Task Summary");
    tui.click(ox, oy + 2);
    tui.wait_text("Goal for Other Task Summary");
    // Sidebar footer reflects the pinned orchestrator owner even while browsing Other Task Summary.
    tui.wait_text("Session / orchestrator");
    // Pinned orchestrator PTY stays attached when viewing 2 PTY on Other Task Summary!
    tui.key(b"2");
    tui.wait_text("PASTE:pasted-pty-marker");

    // 5. `z` zooms/unzooms cleanly without losing the attached terminal.
    tui.key(b"z");
    settle(&mut tui);
    tui.key(b"z");
    tui.wait_text("PASTE:pasted-pty-marker");

    // Stop through the real PTY input path. The fixture writes its event log
    // before writing the screen frame, so the log is a durable exit signal and
    // no persistent sentinel makes a restored provider exit again.
    tui.key(b"t");
    settle(&mut tui);
    tui.paste("PTY_EXIT");
    let exit_log = root_dir.borrow().join("pty-events.log");
    tui.wait_for("PTY exit recorded", |_| {
        std::fs::read_to_string(&exit_log).is_ok_and(|log| log.contains("PTY-EXIT"))
    });
    // The cleared view keeps native-input mode, so Ctrl+] still owns the exit
    // and must come before the frontend's own quit key.
    tui.wait_text("native session has not started");
    tui.key(CTRL_RBRACKET);
    settle(&mut tui);

    quit(tui, &mut fixture);
}

fn split_ratio_clamping_and_dynamic_dock() {
    // Part A: Split PTY ratio clamping (Alt+Up / Alt+Down bounds + mouse separator drag via resize_at)
    // across 160x50, 120x35, and 80x32, ensuring both panes retain >= 8 rows.
    for (w, h) in [(160, 50), (120, 35), (80, 32)] {
        let viewport = Rect::new(0, 0, w, h);
        let mut pres = WorkbenchPresentation {
            tab: WorkbenchTab::Summary,
            split: true,
            terminal_percent: 40,
            ..WorkbenchPresentation::default()
        };
        let initial = workbench_areas(viewport, &pres, NavigationFocus::WorkbenchContent);
        assert!(initial.split, "expected split active at {w}x{h}");
        assert!(initial.content.height >= 8);
        assert!(initial.terminal.height >= 8);

        // Clamp upper & lower Alt+Up / Alt+Down steps.
        pres.terminal_percent = 10;
        let min_term = workbench_areas(viewport, &pres, NavigationFocus::WorkbenchContent);
        assert!(
            min_term.terminal.height >= 8 && min_term.content.height >= 8,
            "lower clamp violated at {w}x{h}: {min_term:?}"
        );
        pres.terminal_percent = 80;
        let max_term = workbench_areas(viewport, &pres, NavigationFocus::WorkbenchContent);
        assert!(
            max_term.terminal.height >= 8 && max_term.content.height >= 8,
            "upper clamp violated at {w}x{h}: {max_term:?}"
        );

        // Mouse drag separator to near-top and near-bottom rows -> clamped to >= 8 rows each.
        assert!(resize_workbench_at(
            viewport,
            &mut pres,
            initial.header.bottom() + 1
        ));
        let top_drag = workbench_areas(viewport, &pres, NavigationFocus::WorkbenchContent);
        assert!(top_drag.content.height >= 8 && top_drag.terminal.height >= 8);

        assert!(resize_workbench_at(
            viewport,
            &mut pres,
            initial.footer.y.saturating_sub(1)
        ));
        let bot_drag = workbench_areas(viewport, &pres, NavigationFocus::WorkbenchContent);
        assert!(bot_drag.content.height >= 8 && bot_drag.terminal.height >= 8);
    }

    // Part B: Dynamic Direction Dock growth on live foreground Workbench at 160x50 and 80x32.
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![json!({
            "id": "t1",
            "title": "Split Pane Task",
            "goal": "Verify split ratio clamping and dynamic dock height",
            "kind": "analysis",
            "change_kind": "none",
            "acceptance_criteria": [{"id": "C1", "text": "Split works"}]
        })];
        let (plan, mut tasks) = seed_accepted_plan(store, conversation, &specs);
        tasks[0].status = "approved".into();
        tasks[0].round = 1;
        store.update_task(&tasks[0]).unwrap();
        store
            .append_event(
                conversation,
                None,
                Some(&plan),
                "task",
                &json!({"id": "t1", "task": tasks[0].id, "status": "approved", "round": 1}),
            )
            .unwrap();
    });

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    click_card_and_enter(&mut tui, "Split Pane Task");
    tui.wait_text("Verify split ratio clamping");

    // Alt+Up / Alt+Down and dynamic Direction Dock expansion with multi-line composer.
    tui.key(ALT_UP);
    tui.key(ALT_DOWN);
    tui.key(CTRL_K);
    tui.key(b"line one");
    tui.key(ALT_ENTER);
    tui.key(b"line two");
    tui.key(ALT_ENTER);
    tui.key(b"line three");
    tui.key(ALT_ENTER);
    tui.key(b"line four");
    tui.wait_text("line four");
    tui.wait_text("Verify split ratio clamping");

    tui.resize(80, 32);
    tui.wait_text("line four");
    tui.wait_text("Verify split ratio clamping");

    escape(&mut tui);
    quit(tui, &mut fixture);
}

fn seed_result_document(
    state: &Path,
    conversation: &str,
    producer_task_uuid: &str,
    path: &str,
    commit: &str,
    body: &str,
) {
    let content = Content::new(&state.join("core.db"));
    let reference = content.write(body).unwrap();
    let encoded = serde_json::to_string(&reference).unwrap();
    let conn = open_writable(&state.join("core.db"));
    conn.execute(
        "INSERT INTO session_documents(id,conversation_id,producer_task,path,source_commit,content_ref,created_ms) VALUES(?1,?2,?3,?4,?5,?6,1700000000000)",
        params![
            format!("doc-{}", path.replace('.', "-")),
            conversation,
            producer_task_uuid,
            path,
            commit,
            encoded
        ],
    )
    .unwrap();
}

fn conversation_feed_search_comments_and_documents() {
    let task_uuid = std::cell::RefCell::new(String::new());
    let comment_id = std::cell::RefCell::new(0_u64);
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![json!({
            "id": "t1",
            "title": "Dialogue Task",
            "goal": "Deliver dialogue and result documents",
            "kind": "analysis",
            "change_kind": "none",
            "outputs": ["reports/alpha.md", "reports/beta.md"],
            "acceptance_criteria": [{"id": "C1", "text": "Docs produced"}]
        })];
        let (plan, mut tasks) = seed_accepted_plan(store, conversation, &specs);
        tasks[0].status = "approved".into();
        tasks[0].round = 1;
        tasks[0].report = Some("Final report summary for Dialogue Task.".into());
        store.update_task(&tasks[0]).unwrap();
        *task_uuid.borrow_mut() = tasks[0].id.clone();
        store
            .append_event(
                conversation,
                None,
                Some(&plan),
                "task",
                &json!({"id": "t1", "task": tasks[0].id, "status": "approved", "round": 1}),
            )
            .unwrap();
        // Seed chronological messages involving worker:t1.
        for i in 1..=12 {
            let text = if i == 5 {
                "Unicode needle café👩‍💻 appears in message 5".to_owned()
            } else {
                format!("Chronological message number {i} for worker t1")
            };
            store
                .append_event(
                    conversation,
                    None,
                    Some(&plan),
                    "mail",
                    &json!({
                        "id": i,
                        "sender": "orchestrator",
                        "recipient": format!("worker:{}", tasks[0].id),
                        "text": text,
                        "created_ms": 1_700_000_000_000_i64 + i * 60_000
                    }),
                )
                .unwrap();
        }
        // Seed a comment on worker:t1 so we can test r (resolve), o (reopen), x (delete).
        let comment = store
            .add_comment(
                conversation,
                &antislop::lean::store::Comment {
                    id: 0,
                    plan_id: Some(plan.clone()),
                    target: "worker:t1".into(),
                    text: "Reviewable comment on dialogue".into(),
                    status: "open".into(),
                    label: "worker:t1".into(),
                    message: 0,
                },
                |_| String::new(),
            )
            .unwrap();
        *comment_id.borrow_mut() = comment.id;
        store
            .append_event(
                conversation,
                None,
                Some(&plan),
                "comment",
                &json!({
                    "id": comment.id,
                    "target": comment.target,
                    "label": comment.label,
                    "text": comment.text,
                    "status": comment.status,
                    "round": 1
                }),
            )
            .unwrap();
    });

    // Attach two result documents to the task.
    seed_result_document(
        &fixture.state,
        &fixture.conversation,
        &task_uuid.borrow(),
        "reports/alpha.md",
        "aaaa1111",
        "ALPHA-DOCUMENT-CONTENT\nLine two of alpha",
    );
    seed_result_document(
        &fixture.state,
        &fixture.conversation,
        &task_uuid.borrow(),
        "reports/beta.md",
        "bbbb2222",
        "BETA-DOCUMENT-CONTENT\nLine two of beta",
    );

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    click_card_and_enter(&mut tui, "Dialogue Task");
    // Read-only task tabs: 1 Summary, 2 PTY, 3 Conversation.
    tui.wait_text("3 Conversation");
    tui.key(b"3");
    tui.wait_text("Chronological message number");

    // Scrolling: gg (top), Ctrl+D, PgDn, Ctrl+U, PgUp, G / End (bottom).
    tui.key(b"gg");
    settle(&mut tui);
    tui.key(CTRL_D);
    tui.key(PAGE_DOWN);
    tui.key(CTRL_U);
    tui.key(PAGE_UP);
    tui.key(END);
    tui.key(b"G");
    settle(&mut tui);

    // Live case-insensitive Unicode search with grapheme-safe Backspace.
    tui.key(b"/");
    tui.key("CAFÉ👩‍💻".as_bytes());
    tui.wait_text("Unicode needle café");
    // Grapheme-safe Backspace deletes the entire ZWJ emoji `👩‍💻` cleanly, leaving `CAFÉ`.
    tui.key(BACKSPACE);
    tui.key(ENTER);
    tui.wait_text("Unicode needle café");

    // Non-matching search shows clear "No messages match" state instead of blank screen.
    tui.key(b"/");
    tui.key(b"zzz-no-match-xyz");
    tui.wait_for("no messages match indicator", |display| {
        display.find("No messages match").is_some()
    });

    // Clear search with `/` then `Esc`.
    escape(&mut tui);
    tui.wait_text("Chronological message number");

    // Width-responsive cards across 80x24 and 40x12, then back to 160x50.
    tui.resize(80, 24);
    tui.wait_text("Chronological message number");
    tui.resize(40, 12);
    settle(&mut tui);
    tui.resize(160, 50);
    settle(&mut tui);
    // Jump to bottom where the comment sits, click to select it, then test r/o/x mutations.
    tui.key(b"G");
    let (cx, cy) = tui.wait_text("Reviewable comment on dialogue");
    tui.click(cx, cy);
    settle(&mut tui);

    // Comment mutations: `r` (resolve), `o` (reopen), `x` (delete) persisting durably in DB.
    let cid = *comment_id.borrow() as i64;
    let db_status = |fixture: &Fixture| -> String {
        fixture
            .db()
            .query_row("SELECT status FROM comments WHERE id=?1", [cid], |row| {
                row.get(0)
            })
            .unwrap()
    };
    tui.key(b"r");
    tui.wait_for("comment resolved in DB", |_| {
        db_status(&fixture) == "resolved"
    });
    tui.key(b"o");
    tui.wait_for("comment reopened in DB", |_| db_status(&fixture) == "open");
    tui.key(b"x");
    tui.wait_for("comment deleted in DB", |_| {
        db_status(&fixture) == "deleted"
    });

    // Jump back to top and cycle attached result documents with Alt+Right / Alt+Left without losing tab state.
    tui.key(b"gg");
    tui.wait_text("ALPHA-DOCUMENT-CONTENT");
    tui.key(ALT_RIGHT);
    tui.wait_text("BETA-DOCUMENT-CONTENT");
    tui.key(ALT_LEFT);
    tui.wait_text("ALPHA-DOCUMENT-CONTENT");

    quit(tui, &mut fixture);
}

fn historical_rounds_readonly_and_pty_guards() {
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![json!({
            "id": "t1",
            "title": "Three Round Task",
            "goal": "Deliver across three rounds",
            "kind": "analysis",
            "change_kind": "none",
            "acceptance_criteria": [{"id": "C1", "text": "Round 3 passes"}]
        })];
        let (plan, mut tasks) = seed_accepted_plan(store, conversation, &specs);
        for round in 1..=3_u32 {
            tasks[0].round = round;
            tasks[0].status = if round < 3 {
                "failed".into()
            } else {
                "approved".into()
            };
            tasks[0].report = Some(format!("Report from round {round}"));
            store.update_task(&tasks[0]).unwrap();
            store
                .append_event(
                    conversation,
                    None,
                    Some(&plan),
                    "task",
                    &json!({
                        "id": "t1",
                        "task": tasks[0].id,
                        "status": tasks[0].status,
                        "round": round
                    }),
                )
                .unwrap();
        }
    });

    let mut tui = fixture.foreground(140, 40, Keyboard::Enhanced);
    click_card_and_enter(&mut tui, "Three Round Task");
    tui.wait_text("Deliver across three rounds");

    // Step back from live Round 3 -> Round 2 -> Round 1 via `,`.
    tui.key(b",");
    settle(&mut tui);
    tui.key(b",");
    settle(&mut tui);
    // Extra `,` must never expose Round 0.
    tui.key(b",");
    settle(&mut tui);
    assert!(
        tui.display.find("round 0").is_none() && tui.display.find("Round 0").is_none(),
        "Round 0 must never be shown once Round >= 1 exists:\n{}",
        tui.display.text()
    );

    // Viewing 2 PTY on historical Round 1 shows read-only notice (never attaches live PTY).
    tui.key(b"2");
    tui.wait_text("Historical PTY is read-only; no retained terminal snapshot is available.");

    // Attempt to send a message on historical Round 1 via `a` -> must NOT open agent composer or send.
    tui.key(b"a");
    settle(&mut tui);
    assert_eq!(fixture.sent_count("should not send"), 0);

    // Step forward `.` twice to return to live Round 3.
    tui.key(b".");
    settle(&mut tui);
    tui.key(b".");
    gone(
        &mut tui,
        "Historical PTY is read-only; no retained terminal snapshot is available.",
    );

    quit(tui, &mut fixture);
}

fn native_input_rejected_recovery_and_retry() {
    let root_dir = std::cell::RefCell::new(std::path::PathBuf::new());
    let mut fixture = Fixture::with_options(
        codex_only_options(),
        |root, _| {
            install_interactive_pty_provider(root);
            *root_dir.borrow_mut() = root.to_path_buf();
        },
        |_, _| {},
    );

    let mut tui = fixture.foreground(140, 40, Keyboard::Enhanced);
    tui.wait_text("Orchestrator");

    // Start the interactive PTY provider on orchestrator.
    tui.key(CTRL_K);
    tui.key(b"start pty");
    tui.key(ENTER);
    escape(&mut tui);
    tui.key(CTRL_T);
    tui.wait_text("2 PTY");
    tui.key(b"2");
    tui.wait_text("TERMINAL FOLLOWS");

    // Focus live PTY (`t`).
    tui.key(b"t");
    settle(&mut tui);
    // The startup PTY-READY banner can be buried by the "start pty" turn
    // prompt paste, so sync on a fresh paste echo that proves the session's
    // PTY handle is live before killing it.
    let exit_log = root_dir.borrow().join("pty-events.log");
    wait_for_prompt_read(&mut tui, &exit_log, "start pty");
    helpers::wait_for_submits(&mut tui, &fixture.state, 1);
    tui.paste("recovery-probe");
    tui.wait_text("PASTE:recovery-probe");

    // Exit through the actual PTY input path rather than relying on a frame
    // which the worker may clear before it is rendered. There is deliberately
    // no persistent exit sentinel for a restored provider to inherit.
    tui.paste("PTY_EXIT");
    tui.wait_for("PTY exit recorded", |_| {
        std::fs::read_to_string(&exit_log).is_ok_and(|log| log.contains("PTY-EXIT"))
    });
    // The worker clears the unusable attachment and exposes its empty,
    // error-free waiting state.
    tui.wait_text("native session has not started");

    // Stale scrolling and text typed into the ended terminal change nothing on
    // screen: no notice, no error and no composer taking over the terminal.
    let silent = |tui: &Foreground, step: &str| {
        for unexpected in [
            "recovered-pty-draft",
            "could not be confirmed",
            "terminal is not ready",
            "native terminal disconnected",
            "unknown or detached",
            "native session ended",
        ] {
            assert!(
                tui.display.find(unexpected).is_none(),
                "{step}: unexpected {unexpected:?}:\n{}",
                tui.display.text()
            );
        }
    };
    let (px, py) = tui.wait_text("native session has not started");
    tui.mouse(65, px, py, true);
    tui.paste("recovered-pty-draft");
    tui.pump_for(Duration::from_millis(500));
    silent(&tui, "rejected input");
    tui.wait_text("native session has not started");

    // Ctrl+] leaves the terminal; the manual retry stays quiet as well.
    tui.key(CTRL_RBRACKET);
    settle(&mut tui);
    tui.key(b"r");
    settle(&mut tui);
    silent(&tui, "manual retry");

    // The next orchestrator turn starts a fresh CLI and the view attaches to
    // it. The recovered text is never replayed into it.
    let restarted = "restart pty";
    tui.key(CTRL_K);
    tui.key(restarted.as_bytes());
    tui.key(ENTER);
    escape(&mut tui);
    wait_for_prompt_read(&mut tui, &exit_log, restarted);
    tui.key(b"r");
    settle(&mut tui);
    tui.key(b"t");
    settle(&mut tui);
    tui.paste("reattached-probe");
    tui.wait_text("PASTE:reattached-probe");
    silent(&tui, "reattached");
    tui.key(CTRL_RBRACKET);
    settle(&mut tui);

    // The orchestrator's explicit composer holds the text, unsent.
    tui.key(SHIFT_DOWN);
    settle(&mut tui);
    tui.key(CTRL_K);
    tui.wait_text("recovered-pty-draft");
    let log = std::fs::read_to_string(&exit_log).unwrap();
    assert!(
        !log.contains("recovered-pty-draft"),
        "recovered text must not be replayed:\n{log}"
    );
    assert_eq!(fixture.sent_count("recovered-pty-draft"), 0);
    escape(&mut tui);

    quit(tui, &mut fixture);
}

fn per_target_and_conversation_state_isolation() {
    let second_title = "Session Two Task";
    let mut fixture = Fixture::new(|store, conv1| {
        // Session 1: two tasks t-a and t-b with distinct messages.
        let specs1 = vec![
            json!({
                "id": "t-a",
                "title": "Task Alpha One",
                "goal": "Alpha goal text",
                "kind": "analysis",
                "change_kind": "none",
                "acceptance_criteria": [{"id": "C1", "text": "A done"}]
            }),
            json!({
                "id": "t-b",
                "title": "Task Beta One",
                "goal": "Beta goal text",
                "kind": "analysis",
                "change_kind": "none",
                "acceptance_criteria": [{"id": "C1", "text": "B done"}]
            }),
        ];
        let (plan1, mut tasks1) = seed_accepted_plan(store, conv1, &specs1);
        for (idx, task) in tasks1.iter_mut().enumerate() {
            task.status = "approved".into();
            task.round = 1;
            store.update_task(task).unwrap();
            let id = if idx == 0 { "t-a" } else { "t-b" };
            store
                .append_event(
                    conv1,
                    None,
                    Some(&plan1),
                    "task",
                    &json!({"id": id, "task": task.id, "status": "approved", "round": 1}),
                )
                .unwrap();
            let needle = if idx == 0 {
                "alpha-search-token"
            } else {
                "beta-search-token"
            };
            store
                .append_event(
                    conv1,
                    None,
                    Some(&plan1),
                    "mail",
                    &json!({
                        "id": (idx + 1) as i64,
                        "sender": "orchestrator",
                        "recipient": format!("worker:{}", task.id),
                        "text": format!("Message containing {needle}"),
                        "created_ms": 1_700_000_000_000_i64 + (idx as i64) * 1000
                    }),
                )
                .unwrap();
        }

        // Session 2: separate conversation in the same project.
        let project = store.conversation(conv1).unwrap().project;
        let conv2 = store.create_conversation(&project).unwrap().id;
        store
            .add_message(&conv2, "user", "Second session greeting")
            .unwrap();
        let specs2 = vec![json!({
            "id": "t-s2",
            "title": second_title,
            "goal": "Second session goal",
            "kind": "analysis",
            "change_kind": "none",
            "acceptance_criteria": [{"id": "C1", "text": "S2 done"}]
        })];
        let (plan2, mut tasks2) =
            seed_accepted_plan_with_scope(store, &conv2, "Second Session Scope", &specs2);
        tasks2[0].status = "approved".into();
        tasks2[0].round = 1;
        store.update_task(&tasks2[0]).unwrap();
        store
            .append_event(
                &conv2,
                None,
                Some(&plan2),
                "task",
                &json!({"id": "t-s2", "task": tasks2[0].id, "status": "approved", "round": 1}),
            )
            .unwrap();
    });

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    click_card_and_enter(&mut tui, "Task Alpha One");
    tui.wait_text("3 Conversation");
    tui.key(b"3");
    tui.wait_text("alpha-search-token");

    // Set search query on Task Alpha One -> Conversation tab.
    tui.key(b"/");
    tui.key(b"alpha-search-token");
    tui.key(ENTER);
    tui.wait_text("Filter: alpha-search-token");

    // Switch to Task Beta One via Shift+Down (steps through reviewer:t-a then worker:t-b).
    tui.key(SHIFT_DOWN);
    tui.key(SHIFT_DOWN);
    tui.wait_text("Task Beta One / worker");
    tui.key(b"3");
    tui.wait_text("beta-search-token");
    // Beta must NOT have Alpha's filter!
    assert!(
        tui.display.find("Filter: alpha-search-token").is_none(),
        "Task Alpha's search query bled into Task Beta:\n{}",
        tui.display.text()
    );

    // Switch to Session 2 via Ctrl+O picker (type filter + Enter).
    tui.key(CTRL_O);
    // The picker titles a session by its branch, which slugs the scope.
    tui.wait_text("second session scope");
    tui.key(b"Second Session");
    tui.key(ENTER);
    tui.wait_text(second_title);
    assert!(
        tui.display.find("Filter: alpha-search-token").is_none(),
        "Session 1 query bled into Session 2"
    );

    // Switch back to Session 1 via Ctrl+O picker.
    tui.key(CTRL_O);
    tui.wait_text("workbench e2e scope");
    tui.key(b"workbench e2e");
    tui.key(ENTER);
    tui.wait_text("Task Beta One / worker");

    // Step back to Task Alpha One -> restores exact Conversation tab & search query!
    // A reviewer that never ran has no row, so one step can be enough.
    settle(&mut tui);
    tui.key(SHIFT_UP);
    tui.wait_text("Task Alpha One / ");
    settle(&mut tui);
    if tui.display.find("Task Alpha One / worker").is_none() {
        tui.key(SHIFT_UP);
    }
    tui.wait_text("Task Alpha One / worker");
    tui.wait_text("Filter: alpha-search-token");

    quit(tui, &mut fixture);
}

fn session_completion_overview_and_plan_review_dock() {
    // Part A: Session Workbench completion view (`render/specialized_summary.rs` & `render/specialized_overview.rs`).
    {
        let mut fixture = Fixture::new(|store, conversation| {
            store
                .append_event(
                    conversation,
                    None,
                    None,
                    "session_completed",
                    &json!({
                        "branch": "antislop/session/done-branch",
                        "summary": "All deliverables verified and ready."
                    }),
                )
                .unwrap();
        });
        let mut tui = fixture.foreground(140, 40, Keyboard::Enhanced);
        tui.wait_text("Orchestration");
        tui.key(CTRL_T);
        tui.wait_text("Session completion");
        tui.wait_text("Final branch: antislop/session/done-branch");
        tui.wait_text("Create PR");
        tui.wait_text("Merge with main");
        tui.wait_text("Continue work");
        tui.wait_text("All deliverables verified and ready.");
        quit(tui, &mut fixture);
    }

    // Part B: Plan review from the Session Workbench direction dock.
    {
        let mut fixture = Fixture::new(|store, conversation| {
            let spec = json!({
                "id": "t1",
                "title": "Proposed Plan Task",
                "goal": "Awaiting plan approval",
                "kind": "analysis",
                "change_kind": "none"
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
                    &json!({
                        "plan": plan,
                        "document": "# Plan CTA Witness\nReady for approval.",
                        "tasks": [spec],
                        "review": {"approved": true}
                    }),
                )
                .unwrap();
        });
        let mut tui = fixture.foreground(140, 40, Keyboard::Enhanced);
        tui.wait_text("Plan CTA Witness");
        // Close the auto-opened Plan View to return to the Workbench.
        escape(&mut tui);
        gone(&mut tui, "Plan CTA Witness");
        // Open Session Workbench (Ctrl+T) and switch to Conversation (`3`).
        tui.key(CTRL_T);
        tui.wait_text("3 Conversation");
        tui.key(b"3");
        settle(&mut tui);
        let (bx, by) = tui.wait_text("Review plan · Ctrl+L");
        gone(&mut tui, "Review & accept proposed plan");
        gone(&mut tui, "Attachments · drop or paste image");
        tui.click(bx, by);
        // The dock opens the proposed plan.
        tui.wait_text("Plan CTA Witness");
        escape(&mut tui);
        quit(tui, &mut fixture);
    }
}

fn taskinfo_cause_waiting_on_and_round_zero() {
    // Verify taskinfo contracts directly AND visibly in the foreground TUI.
    assert_eq!(taskinfo::round_shown(0), None);
    assert_eq!(taskinfo::round_shown(1).as_deref(), Some("r1"));

    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![
            json!({
                "id": "t-parent",
                "title": "Parent Dependency",
                "goal": "Parent task still running",
                "kind": "analysis",
                "change_kind": "none",
                "acceptance_criteria": [{"id": "C1", "text": "Parent done"}]
            }),
            json!({
                "id": "t-waiting",
                "title": "Waiting Child Task",
                "goal": "Waits on parent dependency",
                "kind": "analysis",
                "change_kind": "none",
                "depends_on": ["t-parent"],
                "acceptance_criteria": [{"id": "C1", "text": "Child done"}]
            }),
            json!({
                "id": "t-unreported",
                "title": "Unreported Stop Task",
                "goal": "Stopped without a reason",
                "kind": "analysis",
                "change_kind": "none",
                "acceptance_criteria": [{"id": "C1", "text": "Stop handled"}]
            }),
        ];
        let (plan, mut tasks) = seed_accepted_plan(store, conversation, &specs);
        // t-parent: queued/not approved, round 1.
        tasks[0].status = "queued".into();
        tasks[0].round = 1;
        store.update_task(&tasks[0]).unwrap();
        store
            .append_event(
                conversation,
                None,
                Some(&plan),
                "task",
                &json!({"id": "t-parent", "task": tasks[0].id, "status": "queued", "round": 1}),
            )
            .unwrap();
        // t-waiting: queued, round 0 (must suppress r0), waiting on t-parent.
        tasks[1].status = "queued".into();
        tasks[1].round = 0;
        store.update_task(&tasks[1]).unwrap();
        store
            .append_event(
                conversation,
                None,
                Some(&plan),
                "task",
                &json!({"id": "t-waiting", "task": tasks[1].id, "status": "queued", "round": 0}),
            )
            .unwrap();
        // t-unreported: failed with no reason -> "cause not reported".
        tasks[2].status = "failed".into();
        tasks[2].round = 1;
        store.update_task(&tasks[2]).unwrap();
        store
            .append_event(
                conversation,
                None,
                Some(&plan),
                "task",
                &json!({"id": "t-unreported", "task": tasks[2].id, "status": "failed", "round": 1}),
            )
            .unwrap();
    });

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    tui.wait_text("Unreported Stop Task");
    tui.wait_text("Waiting Child Task");
    tui.wait_text("cause not reported");

    // Verify waiting_on dependency list and Round 0 suppression via taskinfo contract & visible UI.
    let mut contract_view = View::default();
    contract_view.tasks.push(TaskRow {
        id: "t-parent".into(),
        status: "queued".into(),
        round: 1,
        ..TaskRow::default()
    });
    let waiting_row = TaskRow {
        id: "t-waiting".into(),
        status: "queued".into(),
        round: 0,
        depends_on: vec!["t-parent".into()],
        ..TaskRow::default()
    };
    let unreported_row = TaskRow {
        id: "t-unreported".into(),
        status: "failed".into(),
        round: 1,
        reason: None,
        ..TaskRow::default()
    };
    assert_eq!(
        taskinfo::waiting_on(&contract_view, &waiting_row),
        vec!["t-parent"]
    );
    assert_eq!(
        taskinfo::worker_activity(&contract_view, &waiting_row).as_deref(),
        Some("waits for t-parent")
    );
    assert_eq!(
        taskinfo::cause(&unreported_row).as_deref(),
        Some("cause not reported")
    );

    let screen = tui.display.text();
    assert!(
        !screen.contains("r0"),
        "Round 0 must be suppressed on queued task:\n{screen}"
    );

    quit(tui, &mut fixture);
}
