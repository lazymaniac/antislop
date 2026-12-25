//! Direct DAG Flow Editor E2E cases (`UI-FL-001`..`UI-FL-003`).
//!
//! Every case drives the real Cargo-built `antislop chat` binary on a
//! controlling PTY against a live fixture daemon, verifying both visible
//! terminal frames and durable SQLite task/plan state.

use crate::support::{
    Fixture, Foreground, Keyboard, cases,
    helpers::{self, CTRL_S, ENTER, LEFT, PAGE_DOWN, PAGE_UP, RIGHT, TAB, UP},
    providers,
};
use antislop::lean::store::Store;
use serde_json::{Value, json};
use std::time::Duration;

const CTRL_E: &[u8] = b"\x05";
const CTRL_U: &[u8] = b"\x15";
const BACKTAB: &[u8] = b"\x1b[Z";

cases! {
    ui_fl_001_edit_all_fields_and_save_modes => (
        "UI-FL-001",
        "edit-all-fields-and-save-modes",
        fl_001_edit_all_fields_and_save_modes
    );
    ui_fl_002_add_split_hold_retire_dag => (
        "UI-FL-002",
        "add-split-hold-retire-dag",
        fl_002_add_split_hold_retire_dag
    );
    ui_fl_003_validation_guardrails_and_scroll => (
        "UI-FL-003",
        "validation-guardrails-and-scroll",
        fl_003_validation_guardrails_and_scroll
    );
    ui_fl_003_retire_last_task_blocked => (
        "UI-FL-003",
        "retire-last-task-blocked",
        fl_003_retire_last_task_blocked
    );
}

fn task_spec(id: &str, title: &str, goal: &str, depends_on: &[&str], criterion: &str) -> Value {
    json!({
        "id": id,
        "title": title,
        "goal": goal,
        "kind": "implementation",
        "change_kind": "none",
        "depends_on": depends_on,
        "acceptance_criteria": [{"id": "C1", "text": criterion}],
        "reviewer": {"summary": format!("Verify {title}")},
    })
}

/// Seed an accepted (paused) plan with editable tasks so both Immediate and AI
/// plan review flow revisions are valid without background workers racing.
fn seed_active_plan(store: &Store, conversation: &str, specs: &[Value]) -> String {
    let run = store
        .create_scope(conversation, "Flow fixture scope")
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
                "document": "# Active Flow Plan",
                "tasks": specs,
                "review": {"approved": true},
            }),
        )
        .unwrap();
    store.queue_plan(conversation, &plan).unwrap();
    for (task, spec) in tasks.iter().zip(specs) {
        store
            .append_event(
                conversation,
                None,
                Some(&plan),
                "task",
                &json!({
                    "id": spec["id"],
                    "task": task.id,
                    "status": "queued",
                    "round": 0,
                }),
            )
            .unwrap();
    }
    store.set_paused(conversation, true).unwrap();
    plan
}

fn select_task_card(tui: &mut Foreground, title: &str) {
    let (x, y) = tui.wait_text(title);
    tui.click(x, y);
    helpers::settle(tui);
}

fn replace_field(tui: &mut Foreground, text: &str) {
    tui.key(CTRL_E);
    tui.key(CTRL_U);
    if !text.is_empty() {
        tui.key(text.as_bytes());
    }
    helpers::settle(tui);
}

fn load_tasks(fixture: &Fixture, plan_id: &str) -> Vec<(String, String, Value)> {
    let db = fixture.db();
    let mut stmt = db
        .prepare("SELECT status, spec FROM tasks WHERE plan_id = ?1 ORDER BY rowid")
        .unwrap();
    stmt.query_map([plan_id], |row| {
        let status: String = row.get(0)?;
        let spec_raw: String = row.get(1)?;
        let spec: Value = serde_json::from_str(&spec_raw).unwrap();
        let id = spec["id"].as_str().unwrap_or_default().to_owned();
        Ok((id, status, spec))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn find_task(fixture: &Fixture, plan_id: &str, task_id: &str) -> Option<(String, Value)> {
    load_tasks(fixture, plan_id)
        .into_iter()
        .find(|(id, _, _)| id == task_id)
        .map(|(_, status, spec)| (status, spec))
}

fn revision_job_count(fixture: &Fixture, plan_id: &str) -> i64 {
    let db = fixture.db();
    db.query_row(
        "SELECT COUNT(*) FROM plan_revision_jobs WHERE plan_id = ?1",
        [plan_id],
        |row| row.get(0),
    )
    .unwrap()
}

// ---------------------------------------------------------------------------
// UI-FL-001: All 9 Flow Editor Fields + Immediate vs AI Plan Review
// ---------------------------------------------------------------------------

fn fl_001_edit_all_fields_and_save_modes() {
    let review_provider = r#"
answer = '```verdict\n{"approved": true, "findings": []}\n```'
if "exec" in sys.argv:
    print(json.dumps({"type": "thread.started", "thread_id": "fl-rev"}))
    print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": answer}}))
    print(json.dumps({"type": "turn.completed", "usage": {}}))
else:
    print(json.dumps({"event": "init", "conversation_id": "fl-rev-agy"}))
    print(json.dumps({"event": "result", "result": {"conversation_id": "fl-rev-agy", "status": "SUCCESS", "response": answer, "usage": {}}}))
"#;

    let mut plan_id = String::new();
    let codex_only = include_str!("../../examples/antislop.toml")
        .replace("provider = \"agy\"", "provider = \"codex\"");
    let mut fixture = Fixture::with_options(
        crate::support::FixtureOptions {
            git: true,
            custom_config_toml: Some(codex_only),
        },
        |root, _| {
            providers::install_workflow_provider(root, review_provider);
        },
        |store, conversation| {
            let specs = vec![
                task_spec(
                    "t1",
                    "Alpha Step",
                    "Initial alpha goal",
                    &[],
                    "Alpha initial criterion",
                ),
                task_spec(
                    "t2",
                    "Beta Step",
                    "Initial beta goal",
                    &[],
                    "Beta initial criterion",
                ),
            ];
            plan_id = seed_active_plan(store, conversation, &specs);
        },
    );

    let mut tui = fixture.foreground(140, 36, Keyboard::Enhanced);
    tui.wait_text("Alpha Step");
    tui.assert_active();

    // Select t2 and open Flow Editor (`e`).
    select_task_card(&mut tui, "Beta Step");
    tui.key(b"e");
    tui.wait_text("Flow Editor");
    tui.wait_text("edit task t2");

    // Navigate and edit all 9 fields:
    // 0: Title
    replace_field(&mut tui, "Beta Renamed");
    tui.wait_text("Beta Renamed");

    // 1: Goal
    tui.key(TAB);
    replace_field(&mut tui, "Updated beta goal");

    // 2: Kind (`implementation` -> Right -> `code_quality` -> Space -> `testing` -> Left -> `code_quality`)
    tui.key(TAB);
    tui.key(RIGHT);
    tui.wait_text("code_quality");
    tui.key(b" ");
    tui.wait_text("testing");
    tui.key(LEFT);
    tui.wait_text("code_quality");
    tui.key(RIGHT);
    tui.wait_text("testing");

    // 3: Delivery (`none` -> Right -> `code` -> Right -> `artifact`)
    tui.key(TAB);
    tui.key(RIGHT);
    tui.wait_text("code (isolated git worktree)");
    tui.key(RIGHT);
    tui.wait_text("artifact (declared output files)");

    // 4: Dependencies (`t1`)
    tui.key(TAB);
    replace_field(&mut tui, "t1");

    // 5: Output paths (`docs/beta.md`)
    tui.key(TAB);
    replace_field(&mut tui, "docs/beta.md");

    // 6: Acceptance Criteria (`C1: Updated beta criterion`)
    tui.key(TAB);
    replace_field(&mut tui, "C1: Updated beta criterion");

    // 7: Status (`Active` -> Space -> `Paused (held / deferred)`)
    tui.key(TAB);
    tui.key(b" ");
    tui.wait_text("Paused (held / deferred)");

    // 8: Save mode (verify default is Immediate, test BackTab & Tab round-trip)
    tui.key(TAB);
    tui.wait_text("Apply immediately without replanning");
    tui.key(BACKTAB);
    tui.key(TAB);

    // Submit with Ctrl+S in Immediate mode.
    tui.key(CTRL_S);
    helpers::gone(&mut tui, "edit task t2");
    tui.wait_text("Beta Renamed");

    // Verify durable SQLite state and that Immediate mode did NOT invoke LLM provider.
    crate::common::wait_until("t2 immediate edit persisted in sqlite", || {
        find_task(&fixture, &plan_id, "t2").is_some_and(|(_, spec)| spec["title"] == "Beta Renamed")
    });
    let (_, spec) = find_task(&fixture, &plan_id, "t2").unwrap();
    assert_eq!(spec["title"], "Beta Renamed");
    assert_eq!(spec["goal"], "Updated beta goal");
    assert_eq!(spec["kind"], "testing");
    assert_eq!(spec["change_kind"], "artifact");
    assert_eq!(spec["depends_on"], json!(["t1"]));
    assert_eq!(spec["outputs"], json!(["docs/beta.md"]));
    assert_eq!(spec["deferred"], json!(true));
    assert_eq!(
        spec["acceptance_criteria"][0]["text"],
        "Updated beta criterion"
    );
    assert!(
        !fixture.provider_started(),
        "Immediate save mode must not invoke LLM replanning/review"
    );

    // Reopen `e`, mutate Title, then cancel with Esc -> must NOT mutate plan!
    select_task_card(&mut tui, "Beta Renamed");
    tui.key(b"e");
    tui.wait_text("edit task t2");
    replace_field(&mut tui, "Should Not Save");
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "edit task t2");
    tui.pump_for(Duration::from_millis(300));
    assert_eq!(
        find_task(&fixture, &plan_id, "t2").unwrap().1["title"],
        "Beta Renamed",
        "Esc must close Flow Editor without mutating the plan"
    );

    // Reopen `e`, update Title, switch Save mode (field 8) to `AI plan review`, and submit (`Enter`).
    tui.key(b"e");
    tui.wait_text("edit task t2");
    replace_field(&mut tui, "Beta AI Reviewed");
    // Jump directly to Save mode (field 8) via UP (wraps from 0 -> 8).
    tui.key(UP);
    tui.key(b" ");
    tui.wait_text("AI plan review");
    tui.key(ENTER);
    helpers::gone(&mut tui, "edit task t2");

    // Verify AI plan review path invoked the provider and applied the reviewed revision.
    crate::common::wait_until("AI plan review invoked provider", || {
        fixture.provider_started()
    });
    crate::common::wait_until("AI-reviewed t2 edit applied in sqlite", || {
        find_task(&fixture, &plan_id, "t2")
            .is_some_and(|(_, spec)| spec["title"] == "Beta AI Reviewed")
    });
    assert!(
        revision_job_count(&fixture, &plan_id) >= 2,
        "expected revision records for both Immediate and AI plan review saves"
    );

    helpers::quit(tui, &mut fixture);
}

// ---------------------------------------------------------------------------
// UI-FL-002: Add Dependent (`A`), Split (`S`), HoldTask (`⏸ HELD`), Retire (`D`)
// ---------------------------------------------------------------------------

fn fl_002_add_split_hold_retire_dag() {
    let mut plan_id = String::new();
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![
            task_spec(
                "t1",
                "Task Alpha",
                "Alpha goal",
                &[],
                "Alpha inherited criterion",
            ),
            task_spec("t2", "Task Beta", "Beta goal", &["t1"], "Beta criterion"),
        ];
        plan_id = seed_active_plan(store, conversation, &specs);
    });

    let mut tui = fixture.foreground(160, 44, Keyboard::Enhanced);
    tui.wait_text("Task Alpha");
    tui.wait_text("Task Beta");
    tui.assert_active();

    // 1. Add Dependent (`A`) on Task Alpha.
    select_task_card(&mut tui, "Task Alpha");
    tui.key(b"A");
    tui.wait_text("add task after t1");
    // Verify auto-suggested unique Task ID (`t3`) and inherited criterion.
    tui.wait_text("t3");
    tui.wait_text("Alpha inherited criterion");
    // Cursor starts on Title (field 1): type Title and submit.
    tui.key(b"Task Gamma");
    tui.key(ENTER);
    helpers::gone(&mut tui, "add task after t1");
    tui.wait_text("Task Gamma");

    crate::common::wait_until("t3 dependent persisted in sqlite", || {
        find_task(&fixture, &plan_id, "t3").is_some()
    });
    let (_, t3_spec) = find_task(&fixture, &plan_id, "t3").unwrap();
    assert_eq!(t3_spec["title"], "Task Gamma");
    assert_eq!(t3_spec["depends_on"], json!(["t1"]));

    // 2. Split (`S`) Task Beta into Step A -> Step B.
    select_task_card(&mut tui, "Task Beta");
    tui.key(b"S");
    tui.wait_text("split task t2 into two steps");
    // Field 0: Step A title
    replace_field(&mut tui, "Beta Part One");
    // Field 1: Step A goal
    tui.key(TAB);
    replace_field(&mut tui, "First half of beta");
    // Field 2: Step B title
    tui.key(TAB);
    replace_field(&mut tui, "Beta Part Two");
    // Field 3: Step B goal
    tui.key(TAB);
    replace_field(&mut tui, "Second half of beta");
    tui.key(ENTER);
    helpers::gone(&mut tui, "split task t2 into two steps");

    tui.wait_text("Beta Part One");
    crate::common::wait_until("split tasks t2_a and t2_b persisted in sqlite", || {
        find_task(&fixture, &plan_id, "t2_a").is_some()
            && find_task(&fixture, &plan_id, "t2_b").is_some()
    });
    let (t2_status, _) = find_task(&fixture, &plan_id, "t2").unwrap();
    assert_eq!(
        t2_status, "superseded",
        "original split task must be superseded"
    );
    let (_, part_a) = find_task(&fixture, &plan_id, "t2_a").unwrap();
    let (_, part_b) = find_task(&fixture, &plan_id, "t2_b").unwrap();
    assert_eq!(part_a["depends_on"], json!(["t1"]));
    assert_eq!(part_b["depends_on"], json!(["t2_a"]));

    // 3. HoldTask via Command Palette on `Beta Part One` -> `⏸ HELD` badge, no modal!
    select_task_card(&mut tui, "Beta Part One");
    tui.key(b":");
    tui.wait_text("Actions");
    tui.key(b"hold");
    tui.key(ENTER);
    tui.wait_text("⏸ HELD");
    assert!(
        tui.display.find("Flow Editor").is_none(),
        "HoldTask must toggle deferred directly without opening a modal"
    );
    crate::common::wait_until("t2_a deferred=true in sqlite", || {
        find_task(&fixture, &plan_id, "t2_a")
            .is_some_and(|(_, spec)| spec["deferred"] == json!(true))
    });

    // Toggle HoldTask again -> resumes (clears `⏸ HELD` badge and deferred=false).
    tui.key(b":");
    tui.wait_text("Actions");
    tui.key(b"hold");
    tui.key(ENTER);
    // The palette covers the badge while it is open, so the stored value comes
    // first; reading the terminal meanwhile lets the frontend keep drawing.
    tui.wait_for("t2_a deferred=false in sqlite", |_| {
        find_task(&fixture, &plan_id, "t2_a")
            .is_some_and(|(_, spec)| !spec["deferred"].as_bool().unwrap_or(false))
    });
    helpers::gone(&mut tui, "⏸ HELD");

    // 4. Retire (`D`) middle task `t2_a` -> confirm -> `t2_b` rewires to `t1`!
    select_task_card(&mut tui, "Beta Part One");
    tui.key(b"D");
    tui.wait_text("retire task t2_a");
    tui.key(ENTER);
    helpers::gone(&mut tui, "retire task t2_a");
    helpers::gone(&mut tui, "Beta Part One");

    crate::common::wait_until("t2_a retired and t2_b rewired to t1 in sqlite", || {
        find_task(&fixture, &plan_id, "t2_a")
            .is_some_and(|(status, _)| status == "superseded" || status == "cancelled")
            && find_task(&fixture, &plan_id, "t2_b")
                .is_some_and(|(_, spec)| spec["depends_on"] == json!(["t1"]))
    });

    helpers::quit(tui, &mut fixture);
}

// ---------------------------------------------------------------------------
// UI-FL-003: Flow Editor Validation Guardrails & PgUp/PgDn Error Scrolling
// ---------------------------------------------------------------------------

fn fl_003_validation_guardrails_and_scroll() {
    let mut plan_id = String::new();
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![
            task_spec(
                "t-approved-long-identifier-for-scroll",
                "Approved Anchor",
                "Already done",
                &[],
                "Anchor done",
            ),
            task_spec(
                "t-edit",
                "Editable Task",
                "Original goal",
                &[],
                "Editable criterion",
            ),
        ];
        plan_id = seed_active_plan(store, conversation, &specs);
        // Mark the first task as `approved` in SQLite and emit `task_approved` so the TUI reflects it.
        let mut tasks = store.plan(&plan_id).unwrap();
        let approved_uuid = tasks[0].id.clone();
        tasks[0].status = "approved".into();
        tasks[0].round = 1;
        tasks[0].report = Some("Done".into());
        store.update_task(&tasks[0]).unwrap();
        store
            .append_event(
                conversation,
                None,
                Some(&plan_id),
                "task",
                &json!({
                    "id": "t-approved-long-identifier-for-scroll",
                    "task": approved_uuid,
                    "status": "approved",
                    "round": 1,
                }),
            )
            .unwrap();
    });

    let mut tui = fixture.foreground(140, 36, Keyboard::Enhanced);
    tui.wait_text("Approved Anchor");
    tui.wait_text("Editable Task");
    tui.assert_active();

    // Select `Editable Task` and open Flow Editor (`e`).
    select_task_card(&mut tui, "Editable Task");
    tui.key(b"e");
    tui.wait_text("edit task t-edit");

    // Edit Goal first so we can verify every validation error preserves edited fields.
    tui.key(TAB);
    replace_field(&mut tui, "Preserved Goal Text");
    tui.key(BACKTAB);

    // (a) Empty Title.
    replace_field(&mut tui, "");
    tui.key(ENTER);
    tui.wait_text("Task title must not be empty.");
    tui.wait_text("Preserved Goal Text");
    // Restore Title.
    replace_field(&mut tui, "Preserved Title Text");

    // (c) Self-dependency (field 4: Dependencies).
    for _ in 0..4 {
        tui.key(TAB);
    }
    replace_field(&mut tui, "t-edit");
    tui.key(ENTER);
    tui.wait_text("A task cannot depend on itself.");
    tui.wait_text("Preserved Title Text");
    tui.wait_text("Preserved Goal Text");
    // Clear Dependencies.
    replace_field(&mut tui, "");

    // (d) Artifact delivery with empty output paths (field 3: Delivery).
    tui.key(BACKTAB);
    tui.key(RIGHT); // code
    tui.key(RIGHT); // artifact
    tui.wait_text("artifact (declared output files)");
    tui.key(ENTER);
    tui.wait_text("Artifact delivery needs at least one output path.");
    tui.wait_text("Preserved Title Text");
    // Reset Delivery back to `none`.
    tui.key(RIGHT);
    tui.wait_text("none (report only)");

    // (e) Bad acceptance criterion format (field 6: Criteria).
    for _ in 0..3 {
        tui.key(TAB);
    }
    replace_field(&mut tui, "missing colon criterion");
    tui.key(ENTER);
    tui.wait_text("Use C1: description for each criterion");
    tui.wait_text("Preserved Title Text");

    // Close Edit modal without saving.
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "edit task t-edit");

    // (b) Duplicate Task ID on Add (`A`) + PgUp/PgDn error scrolling at compact 40x12!
    tui.resize(40, 12);
    helpers::settle(&mut tui);
    tui.key(b"A");
    tui.wait_text("Flow Editor");
    // Field 1 (Title): type a marker to verify preservation.
    tui.key(b"Dup Title");
    // Field 0 (ID): enter the existing long approved Task ID.
    tui.key(BACKTAB);
    replace_field(&mut tui, "t-approved-long-identifier-for-scroll");
    tui.key(ENTER);
    tui.wait_text("Err PgUp/Dn");
    // First lines of wrapped error show the duplicate Task ID; PgDn scrolls to the tail.
    tui.wait_text("Task ID");
    tui.key(PAGE_DOWN);
    tui.key(PAGE_DOWN);
    tui.wait_text("already exists");
    // PgUp scrolls back to the start of the error.
    tui.key(PAGE_UP);
    tui.key(PAGE_UP);
    tui.wait_text("Task ID");
    // Verify Title field is preserved.
    tui.key(TAB);
    tui.wait_text("Dup Title");
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "Flow Editor");

    // Restore wide viewport and test approved task mutation guards (Hold, Split, Retire).
    tui.resize(140, 36);
    tui.wait_text("Approved Anchor");
    select_task_card(&mut tui, "Approved Anchor");

    // Hold on approved task -> rejected with notice.
    tui.key(b":");
    tui.wait_text("Actions");
    tui.key(b"hold");
    tui.key(ENTER);
    tui.wait_text("The task is already approved.");

    // Split on approved task -> rejected with error.
    tui.key(b"S");
    tui.wait_text("split task");
    tui.key(ENTER);
    tui.wait_text("Approved tasks cannot be split");
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "split task");

    // Retire on approved task -> rejected with error.
    tui.key(b"D");
    tui.wait_text("retire task");
    tui.key(ENTER);
    tui.wait_text("An approved task cannot be retired.");
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "retire task");

    // Verify approved task was never mutated in SQLite.
    let (status, spec) =
        find_task(&fixture, &plan_id, "t-approved-long-identifier-for-scroll").unwrap();
    assert_eq!(status, "approved");
    assert_ne!(spec["deferred"], json!(true));

    helpers::quit(tui, &mut fixture);
}

fn fl_003_retire_last_task_blocked() {
    let mut plan_id = String::new();
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![task_spec(
            "t-only",
            "Sole Task",
            "Only task in plan",
            &[],
            "Sole criterion",
        )];
        plan_id = seed_active_plan(store, conversation, &specs);
    });

    let mut tui = fixture.foreground(120, 30, Keyboard::Enhanced);
    tui.wait_text("Sole Task");
    tui.assert_active();

    select_task_card(&mut tui, "Sole Task");
    tui.key(b"D");
    tui.wait_text("retire task t-only");
    tui.key(ENTER);
    tui.wait_text("A plan must contain at least one task.");
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "retire task t-only");

    assert_eq!(
        find_task(&fixture, &plan_id, "t-only").unwrap().0,
        "queued",
        "retiring the last remaining task must be blocked"
    );

    helpers::quit(tui, &mut fixture);
}
