//! Changes of the plan from the menu of a task (`UI-FL-001`..`UI-FL-003`).
//!
//! Every case drives the real Cargo-built `antislop chat` binary on a
//! controlling PTY against a live fixture daemon, verifying both visible
//! terminal frames and durable SQLite task/plan state.

use crate::support::{
    Fixture, Foreground, Keyboard, cases,
    helpers::{self, ENTER},
};
use antislop::lean::content::Content;
use antislop::lean::store::Store;
use serde_json::{Value, json};
use std::time::Duration;

cases! {
    ui_fl_001_describe_a_change_of_a_task => (
        "UI-FL-001",
        "describe-a-change-of-a-task",
        fl_001_describe_a_change_of_a_task
    );
    ui_fl_002_hold_and_retire_without_the_planner => (
        "UI-FL-002",
        "hold-and-retire-without-the-planner",
        fl_002_hold_and_retire_without_the_planner
    );
    ui_fl_003_finished_work_is_locked => (
        "UI-FL-003",
        "finished-work-is-locked",
        fl_003_finished_work_is_locked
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
        "kind": "analysis",
        "change_kind": "none",
        "depends_on": depends_on,
        "acceptance_criteria": [{"id": "C1", "text": criterion}],
        "reviewer": {"summary": format!("Verify {title}")},
    })
}

/// Seed an accepted (paused) plan with editable tasks so both Immediate and AI
/// plan review flow revisions are valid without background workers racing.
fn seed_active_plan(store: &Store, conversation: &str, specs: &[Value]) -> String {
    let (plan, tasks) = crate::support::helpers::seed_reviewed_plan(
        store,
        conversation,
        "Flow fixture scope",
        "# Active Flow Plan",
        specs,
    );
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

/// Where a change was asked for, and in what words.
fn asked(fixture: &Fixture) -> Vec<(String, String, String)> {
    let db = fixture.db();
    let content = Content::new(&fixture.state.join("core.db"));
    let mut rows = db
        .prepare("SELECT target, label, text FROM comments ORDER BY id")
        .unwrap();
    rows.query_map([], |row| {
        Ok((row.get(0)?, row.get(1)?, content.sql_text(row, 2)?))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

// ---------------------------------------------------------------------------
// UI-FL-001: The window shows the task and takes one text for the planner
// ---------------------------------------------------------------------------

fn fl_001_describe_a_change_of_a_task() {
    let mut plan_id = String::new();
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![
            task_spec("t1", "Alpha Step", "Alpha goal", &[], "Alpha criterion"),
            task_spec("t2", "Beta Step", "Beta goal", &["t1"], "Beta criterion"),
        ];
        plan_id = seed_active_plan(store, conversation, &specs);
    });
    helpers::open_writable(&fixture.state.join("core.db"))
        .execute("UPDATE session_workflow SET phase='implementation'", [])
        .unwrap();
    let before = load_tasks(&fixture, &plan_id);
    let mut tui = fixture.foreground(140, 36, Keyboard::Enhanced);
    tui.wait_text("Alpha Step");
    tui.assert_active();

    // The window says which task it changes.
    select_task_card(&mut tui, "Beta Step");
    tui.key(b"mS");
    tui.wait_text("Split task t2");
    for fact in [
        "t2  Beta Step",
        "Beta goal",
        "Waits for  t1",
        "C1: Beta criterion",
    ] {
        tui.wait_text(fact);
    }

    // Without a text nothing is sent, and Esc keeps what was written.
    tui.key(ENTER);
    tui.wait_text("write first what should change");
    tui.paste("First the reader, then the writer");
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "Split task t2");
    assert!(asked(&fixture).is_empty());
    tui.key(b"mS");
    tui.wait_text("First the reader, then the writer");

    // The planner gets the text, and the plan waits for what it makes of it.
    tui.key(ENTER);
    helpers::gone(&mut tui, "Split task t2");
    crate::common::wait_until("the change is stored", || asked(&fixture).len() == 1);
    let (target, label, text) = asked(&fixture).remove(0);
    assert_eq!(target, format!("plan:{plan_id}:task:t2"));
    assert!(label.contains("\"Beta Step\""), "{label}");
    assert!(
        label.contains("requested change: split this task"),
        "{label}"
    );
    assert_eq!(text, "First the reader, then the writer");
    assert_eq!(load_tasks(&fixture, &plan_id), before);

    // In a small terminal the task and the text still show.
    tui.resize(40, 12);
    helpers::settle(&mut tui);
    tui.key(b"me");
    tui.wait_text("Edit task t2");
    tui.paste("Small");
    tui.wait_text("Beta Step");
    tui.wait_text("Small");
    helpers::escape(&mut tui);
    helpers::quit(tui, &mut fixture);
}

// ---------------------------------------------------------------------------
// UI-FL-002: Hold (`m`, `H`) and retire (`m`, `D`) need no planner
// ---------------------------------------------------------------------------

fn fl_002_hold_and_retire_without_the_planner() {
    let mut plan_id = String::new();
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![
            task_spec("t1", "Task Alpha", "Alpha goal", &[], "Alpha criterion"),
            task_spec("t2", "Task Beta", "Beta goal", &["t1"], "Beta criterion"),
            task_spec("t3", "Task Gamma", "Gamma goal", &["t2"], "Gamma criterion"),
        ];
        plan_id = seed_active_plan(store, conversation, &specs);
    });
    let mut tui = fixture.foreground(160, 44, Keyboard::Enhanced);
    tui.wait_text("Task Beta");
    tui.assert_active();

    // Hold opens no window; the badge and the notice say what it did.
    select_task_card(&mut tui, "Task Beta");
    tui.key(b"mH");
    tui.wait_text("Task t2 is held");
    tui.wait_text("⏸ HELD");
    crate::common::wait_until("t2 deferred=true in sqlite", || {
        find_task(&fixture, &plan_id, "t2").is_some_and(|(_, spec)| spec["deferred"] == json!(true))
    });

    // The palette releases it.
    tui.key(b":");
    tui.wait_text("Actions");
    tui.key(b"hold");
    tui.key(ENTER);
    // The palette covers the badge while it is open, so the stored value comes
    // first; reading the terminal meanwhile lets the frontend keep drawing.
    tui.wait_for("t2 deferred=false in sqlite", |_| {
        find_task(&fixture, &plan_id, "t2")
            .is_some_and(|(_, spec)| !spec["deferred"].as_bool().unwrap_or(false))
    });
    helpers::gone(&mut tui, "⏸ HELD");

    // Without a text the task leaves the plan at once, and what needed it
    // gets what it needed.
    select_task_card(&mut tui, "Task Beta");
    tui.key(b"mD");
    tui.wait_text("Retire task t2");
    tui.wait_text("Needed by  t3");
    tui.wait_text("Enter retire it now");
    tui.key(ENTER);
    helpers::gone(&mut tui, "Retire task t2");
    helpers::gone(&mut tui, "Task Beta");
    crate::common::wait_until("t2 retired and t3 joined to t1 in sqlite", || {
        find_task(&fixture, &plan_id, "t2")
            .is_some_and(|(status, _)| status == "superseded" || status == "cancelled")
            && find_task(&fixture, &plan_id, "t3")
                .is_some_and(|(_, spec)| spec["depends_on"] == json!(["t1"]))
    });
    assert!(asked(&fixture).is_empty() && !fixture.provider_started());
    helpers::quit(tui, &mut fixture);
}

// ---------------------------------------------------------------------------
// UI-FL-003: What cannot be changed
// ---------------------------------------------------------------------------

fn fl_003_finished_work_is_locked() {
    let mut plan_id = String::new();
    let mut fixture = Fixture::new(|store, conversation| {
        let specs = vec![
            task_spec(
                "t-done",
                "Approved Anchor",
                "Already done",
                &[],
                "Anchor done",
            ),
            task_spec("t-edit", "Editable Task", "Goal", &[], "Editable criterion"),
        ];
        plan_id = seed_active_plan(store, conversation, &specs);
        let mut tasks = store.plan(&plan_id).unwrap();
        tasks[0].status = "approved".into();
        tasks[0].round = 1;
        tasks[0].report = Some("Done".into());
        store.update_task(&tasks[0]).unwrap();
        let approved = json!({
            "id": "t-done", "task": tasks[0].id, "status": "approved", "round": 1,
        });
        store
            .append_event(conversation, None, Some(&plan_id), "task", &approved)
            .unwrap();
    });
    let before = load_tasks(&fixture, &plan_id);
    let mut tui = fixture.foreground(140, 36, Keyboard::Enhanced);
    tui.wait_text("Editable Task");
    tui.assert_active();

    // The menu shows the changes, but none of them does anything.
    select_task_card(&mut tui, "Approved Anchor");
    tui.key(b"m");
    tui.wait_text("FINISHED, LOCKED");
    for key in [b"e", b"A", b"S", b"l", b"H", b"D"] {
        tui.key(key);
        tui.wait_text("t-done is finished, so it is locked");
        tui.wait_text("FINISHED, LOCKED");
    }
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "FINISHED, LOCKED");
    // The palette does not go around it.
    helpers::run_action(&mut tui, "hold");
    tui.wait_text("t-done is finished, so it is locked");

    // The task beside it can be changed.
    select_task_card(&mut tui, "Editable Task");
    tui.key(b"me");
    tui.wait_text("Edit task t-edit");
    helpers::escape(&mut tui);
    tui.pump_for(Duration::from_millis(300));
    assert_eq!(load_tasks(&fixture, &plan_id), before);
    assert!(asked(&fixture).is_empty());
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
    tui.key(b"mD");
    tui.wait_text("Retire task t-only");
    tui.key(ENTER);
    tui.wait_text("at least one task");
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "Retire task t-only");

    assert_eq!(
        find_task(&fixture, &plan_id, "t-only").unwrap().0,
        "queued",
        "retiring the last remaining task must be blocked"
    );

    helpers::quit(tui, &mut fixture);
}
