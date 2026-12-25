//! Task Recovery, Unblock Actions & Integration Consent E2E cases
//! (`UI-RC-001`..`UI-RC-006`).
//!
//! Every case drives the real Cargo-built `antislop chat` binary on a live PTY
//! against an isolated daemon, SQLite store, and Git project.

use crate::support::{
    Fixture, FixtureOptions, Foreground, Keyboard, cases,
    helpers::{
        ALT_ENTER, CTRL_K, DOWN, ENTER, F5, PAGE_DOWN, PAGE_UP, TAB, UP, escape, gone,
        open_writable, quit, settle,
    },
    providers,
};
use antislop::lean::{
    content::Content,
    daemon::{ConversationRequest, Request},
    git,
    store::{Store, TurnStatus},
};
use rusqlite::params;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

cases! {
    ui_rc_001_context_sensitive_choices => ("UI-RC-001", "context-sensitive-choices", context_sensitive_choices);
    ui_rc_002_hint_editor_cancel_and_submit => ("UI-RC-002", "hint-editor-cancel-and-submit", hint_editor_cancel_and_submit);
    ui_rc_003_manual_snapshot_review_and_cascade => ("UI-RC-003", "manual-snapshot-review-and-cascade", manual_snapshot_review_and_cascade);
    ui_rc_004_two_step_integration_consent => ("UI-RC-004", "two-step-integration-consent", two_step_integration_consent);
    ui_rc_005_stale_freshness_token_rejection => ("UI-RC-005", "stale-freshness-token-rejection", stale_freshness_token_rejection);
    force_stop_space_resumes_automatic_final_audit => ("UI-RC-006", "force-stop-space-resumes-automatic-final-audit", run_force_stop_space_resumes_automatic_final_audit);
}

const EXAMPLE_CONFIG: &str = include_str!("../../examples/antislop.toml");
const UNBLOCK_TITLE: &str = "Task actions";
const EDITOR_HINT: &str = "Enter send · Alt+Enter newline · Esc cancel";
const CONSENT_STEP1: &str = "Recovery integration consent";
const CONSENT_STEP2: &str = "Confirm recovery integration";

fn codex_only_config() -> FixtureOptions {
    FixtureOptions {
        git: true,
        custom_config_toml: Some(
            EXAMPLE_CONFIG.replace("provider = \"agy\"", "provider = \"codex\""),
        ),
    }
}

fn git_cmd(project: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(project)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn commit_project_config(project: &Path) {
    git_cmd(project, &["add", "antislop.toml"]);
    git_cmd(
        project,
        &[
            "-c",
            "user.name=Antislop Test",
            "-c",
            "user.email=antislop-test@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "commit fixture config",
        ],
    );
}

fn select_agent(tui: &mut Foreground, query: &str) {
    tui.key(b"/");
    tui.wait_text("find agent");
    tui.key(query.as_bytes());
    settle(tui);
    tui.key(ENTER);
    gone(tui, "find agent");
    settle(tui);
}

fn wait_until(tui: &mut Foreground, label: &str, mut predicate: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !predicate() {
        tui.pump_for(Duration::from_millis(50));
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {label}\n{}",
            tui.display.text()
        );
    }
}

fn task_json(fixture: &Fixture, plan: &str, id: &str) -> Value {
    fixture
        .client()
        .call(&Request::Conversation(ConversationRequest::Task {
            conversation: Some(fixture.conversation.clone()),
            plan: plan.to_owned(),
            id: id.to_owned(),
        }))
        .unwrap()
}

fn seed_accepted_plan(store: &Store, conversation: &str, specs: &[Value]) -> String {
    store
        .interview_summary(conversation, "Recovery E2E requirements.", 0)
        .unwrap();
    store.finish_interview(conversation).unwrap();
    let event = store
        .events_since(conversation, 0, 10_000)
        .unwrap()
        .into_iter()
        .rev()
        .find(|event| event.kind == "scope_confirmation_requested")
        .expect("scope confirmation requested");
    let question_id = event.payload["question"]["id"]
        .as_str()
        .expect("scope question id");
    store
        .add_message(
            conversation,
            "user",
            &format!("Interview answer ({question_id})\nAnswer: Confirm scope"),
        )
        .unwrap();
    assert!(
        store.workflow(conversation).unwrap().planning(),
        "seeded conversation must exit interviewing"
    );
    let scope = store
        .create_scope(conversation, "Recovery E2E scope")
        .unwrap();
    let tasks = store.add_plan(conversation, specs).unwrap();
    let plan = tasks[0].plan_id.clone();
    store
        .bind_plan_scope(conversation, &plan, &scope.id)
        .unwrap();
    store
        .append_event(
            conversation,
            None,
            Some(&plan),
            "plan_proposed",
            &json!({"plan": plan, "document": "# Recovery E2E Plan", "tasks": specs}),
        )
        .unwrap();
    store
        .append_event(
            conversation,
            None,
            Some(&plan),
            "plan_review",
            &json!({"plan": plan, "approved": true, "findings": []}),
        )
        .unwrap();
    store
        .append_event(
            conversation,
            None,
            Some(&plan),
            "plan_accepted",
            &json!({"plan": plan}),
        )
        .unwrap();
    plan
}

fn set_composer_draft(tui: &mut Foreground, draft: &str) {
    tui.key(CTRL_K);
    tui.wait_text("Enter");
    tui.key(draft.as_bytes());
    tui.wait_text(draft);
    escape(tui);
}

fn assert_composer_draft_preserved(tui: &mut Foreground, draft: &str) {
    tui.key(CTRL_K);
    tui.wait_text(draft);
    escape(tui);
}

/// `UI-RC-001`: Context-sensitive recovery choice sets tailored to task role
/// and status (orchestrator, auditor, active writer/reviewer, stopped
/// report-only failed, stopped code-delivery needs_user/failed, and
/// interrupted/blocked waiting/cancelled), plus keyboard/mouse interaction.
fn context_sensitive_choices() {
    let plan_id = Rc::new(RefCell::new(String::new()));
    let plan_seed = plan_id.clone();
    let mut fixture = Fixture::new(move |store, conversation| {
        let specs = vec![
            json!({
                "id": "t-working",
                "title": "Active writer task",
                "goal": "Implement active feature",
                "kind": "implementation",
                "change_kind": "code",
            }),
            json!({
                "id": "t-review",
                "title": "Active reviewer task",
                "goal": "Review active feature",
                "kind": "implementation",
                "change_kind": "code",
            }),
            json!({
                "id": "t-report",
                "title": "Failed report task",
                "goal": "Produce analysis report",
                "kind": "analysis",
                "change_kind": "none",
            }),
            json!({
                "id": "t-code",
                "title": "Stopped code task",
                "goal": "Deliver code changes",
                "kind": "implementation",
                "change_kind": "code",
            }),
            json!({
                "id": "t-interrupted",
                "title": "Interrupted blocked task",
                "goal": "Resume interrupted work",
                "kind": "implementation",
                "change_kind": "code",
            }),
        ];
        let plan = seed_accepted_plan(store, conversation, &specs);
        *plan_seed.borrow_mut() = plan.clone();

        for (id, status, reason) in [
            ("t-working", "working", "writing code"),
            ("t-review", "reviewing", "reviewing diff"),
            ("t-report", "failed", "report analysis crashed"),
            ("t-code", "needs_user", "manual integration needed"),
            ("t-interrupted", "cancelled", "interrupted by user"),
        ] {
            store
                .append_event(
                    conversation,
                    None,
                    Some(&plan),
                    "task",
                    &json!({"id": id, "status": status, "reason": reason}),
                )
                .unwrap();
        }
    });

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    tui.assert_active();
    tui.wait_text("Stopped code task");
    settle(&mut tui);

    // 1. Orchestrator: RestartAgent only, no text prompt.
    select_agent(&mut tui, "orchestrator");
    tui.key(b"u");
    tui.wait_text(UNBLOCK_TITLE);
    settle(&mut tui);
    let screen = tui.display.text();
    assert!(
        screen.contains("Restart the orchestrator in a fresh session"),
        "orchestrator choice missing:\n{screen}"
    );
    assert!(
        !screen.contains("Retry with a hint"),
        "orchestrator must not offer task retry:\n{screen}"
    );
    assert!(
        !screen.contains("Review integration readiness"),
        "orchestrator must not offer integration:\n{screen}"
    );
    // Dismiss with q.
    tui.key(b"q");
    gone(&mut tui, UNBLOCK_TITLE);

    // 2. Active writer task (working): RestartAgent only (with optional text prompt).
    select_agent(&mut tui, "t-working worker");
    tui.key(b"u");
    tui.wait_text("Task actions t-working");
    settle(&mut tui);
    let screen = tui.display.text();
    assert!(
        screen.contains("Restart the agent in a fresh session"),
        "working task must offer RestartAgent:\n{screen}"
    );
    assert!(
        !screen.contains("Retry with a hint"),
        "working task must not offer RetryWithGuidance:\n{screen}"
    );
    assert!(
        !screen.contains("Review integration readiness"),
        "working task must not offer IntegrateWithConsent:\n{screen}"
    );
    // Pressing '1' opens the hint editor because active task RestartAgent asks_text=true.
    tui.key(b"1");
    tui.wait_text(EDITOR_HINT);
    escape(&mut tui);
    gone(&mut tui, EDITOR_HINT);

    // 3. Active reviewer role (reviewing): RestartAgent only.
    select_agent(&mut tui, "t-review reviewer");
    tui.key(b"u");
    tui.wait_text("Task actions t-review");
    settle(&mut tui);
    let screen = tui.display.text();
    assert!(
        screen.contains("Restart the agent in a fresh session"),
        "reviewing task must offer RestartAgent:\n{screen}"
    );
    assert!(
        !screen.contains("Retry with a hint"),
        "reviewing task must not offer RetryWithGuidance:\n{screen}"
    );
    escape(&mut tui);
    gone(&mut tui, UNBLOCK_TITLE);

    // 4. Stopped report-only task (failed, change_kind=none): RetryWithGuidance + RestartAgent.
    select_agent(&mut tui, "t-report worker");
    tui.key(b"u");
    tui.wait_text("Task actions t-report");
    settle(&mut tui);
    let screen = tui.display.text();
    assert!(
        screen.contains("1. Retry with a hint for the worker"),
        "report-only failed task must offer RetryWithGuidance:\n{screen}"
    );
    assert!(
        screen.contains("2. Restart the agent in a fresh session"),
        "report-only failed task must offer RestartAgent as #2:\n{screen}"
    );
    assert!(
        !screen.contains("Review integration readiness"),
        "report-only task must not offer IntegrateWithConsent:\n{screen}"
    );
    assert!(
        !screen.contains("Preserve its change"),
        "report-only task must not offer KeepOnBranch:\n{screen}"
    );
    assert!(
        !screen.contains("I fixed it myself"),
        "report-only task must not offer ReviewManualSnapshot:\n{screen}"
    );
    // Navigate with j/k/Tab/Down/Up and dismiss with Esc.
    tui.key(b"j");
    tui.key(b"k");
    tui.key(TAB);
    tui.key(UP);
    tui.key(DOWN);
    escape(&mut tui);
    gone(&mut tui, UNBLOCK_TITLE);

    // 5. Interrupted/blocked code task (cancelled): RetryWithGuidance + RestartAgent (no written recovery choices).
    select_agent(&mut tui, "t-interrupted worker");
    tui.key(b"u");
    tui.wait_text("Task actions t-interrupted");
    settle(&mut tui);
    let screen = tui.display.text();
    assert!(
        screen.contains("1. Retry with a hint for the worker"),
        "interrupted task must offer RetryWithGuidance:\n{screen}"
    );
    assert!(
        screen.contains("2. Restart the agent in a fresh session"),
        "interrupted task must offer RestartAgent:\n{screen}"
    );
    assert!(
        !screen.contains("Review integration readiness"),
        "cancelled task must not offer written recovery choices:\n{screen}"
    );
    escape(&mut tui);
    gone(&mut tui, UNBLOCK_TITLE);

    // 6. Stopped code-delivery task (needs_user): full 5-choice set.
    select_agent(&mut tui, "t-code worker");
    tui.key(F5);
    tui.wait_text("Task actions t-code");
    settle(&mut tui);
    let screen = tui.display.text();
    assert!(
        screen.contains("1. Retry with a hint for the worker"),
        "code task missing RetryWithGuidance:\n{screen}"
    );
    assert!(
        screen.contains("2. Review integration readiness and choose files"),
        "code task missing IntegrateWithConsent:\n{screen}"
    );
    assert!(
        screen.contains("3. Preserve its change while integration is pending"),
        "code task missing KeepOnBranch:\n{screen}"
    );
    assert!(
        screen.contains("4. I fixed it myself: review my working tree"),
        "code task missing ReviewManualSnapshot:\n{screen}"
    );
    assert!(
        screen.contains("5. Restart the agent in a fresh session"),
        "code task missing RestartAgent:\n{screen}"
    );
    // Click choice #5 (RestartAgent) with the mouse to verify click routing opens the hint editor.
    let (cx, cy) = tui.wait_text("5. Restart the agent in a fresh session");
    tui.click(cx + 2, cy);
    tui.wait_text(EDITOR_HINT);
    escape(&mut tui);
    gone(&mut tui, EDITOR_HINT);

    // Verify compact geometry (80x24 and 40x12) renders the modal cleanly.
    tui.resize(80, 24);
    settle(&mut tui);
    tui.key(b"u");
    tui.wait_text("Task actions t-code");
    escape(&mut tui);
    gone(&mut tui, UNBLOCK_TITLE);

    tui.resize(40, 12);
    settle(&mut tui);
    tui.key(b"u");
    tui.wait_text("Task actions");
    escape(&mut tui);
    gone(&mut tui, UNBLOCK_TITLE);

    tui.resize(160, 50);
    settle(&mut tui);

    // 7. Retryable Final Audit (auditor): approve all tasks and inject an audit failure event,
    // then open unblock via F5.
    let plan = plan_id.borrow().clone();
    let db = open_writable(&fixture.state.join("core.db"));
    for id in [
        "t-working",
        "t-review",
        "t-report",
        "t-code",
        "t-interrupted",
    ] {
        db.execute(
            "INSERT INTO events(conversation_id,plan_id,kind,payload,created_ms) \
             VALUES(?1,?2,'task',?3,CAST(strftime('%s','now') AS INTEGER)*1000)",
            params![
                fixture.conversation,
                plan,
                json!({"id": id, "status": "approved"}).to_string(),
            ],
        )
        .unwrap();
    }
    db.execute(
        "INSERT INTO events(conversation_id,plan_id,kind,payload,created_ms) \
         VALUES(?1,?2,'audit',?3,CAST(strftime('%s','now') AS INTEGER)*1000)",
        params![
            fixture.conversation,
            plan,
            json!({"plan": plan, "error": "audit CLI interrupted: connection reset"}).to_string(),
        ],
    )
    .unwrap();
    drop(db);
    // Wait for the frontend event poller to project all tasks approved + audit failure, then press F5.
    tui.wait_for("audit failure projected", |display| {
        !display.text().contains("manual integration needed")
    });
    tui.pump_for(Duration::from_millis(300));
    tui.key(F5);
    tui.wait_text("Task actions auditor");
    settle(&mut tui);
    let screen = tui.display.text();
    assert!(
        screen.contains("Retry the final audit; keep approved task results"),
        "auditor unblock choice missing:\n{screen}"
    );
    assert!(
        screen.contains("audit CLI interrupted: connection reset"),
        "auditor raw error missing:\n{screen}"
    );
    escape(&mut tui);
    gone(&mut tui, UNBLOCK_TITLE);

    quit(tui, &mut fixture);
}

/// `UI-RC-002`: Recovery hint editor cancel (preserves state and composer draft)
/// vs submit (executes recovery action and records hint durably) for both
/// `RetryWithGuidance` and `RestartAgent`.
fn hint_editor_cancel_and_submit() {
    let plan_id = Rc::new(RefCell::new(String::new()));
    let plan_seed = plan_id.clone();
    let root_ref = Rc::new(RefCell::new(PathBuf::new()));
    let root_setup = root_ref.clone();
    let root_seed = root_ref.clone();

    let mut fixture = Fixture::with_options(
        codex_only_config(),
        move |root, project| {
            *root_setup.borrow_mut() = root.to_path_buf();
            commit_project_config(project);
            providers::install_workflow_provider(
                root,
                r#"
import os
here = os.path.dirname(os.path.abspath(__file__))
if "independent Task Reviewer" in prompt or "independent plan reviewer" in prompt or "independent delivery auditor" in prompt:
    answer = "```verdict\n" + json.dumps({"approved": True, "findings": []}) + "\n```"
elif "Task: Hint recovery task" in prompt:
    marker = os.path.join(here, "worker-attempts.log")
    with open(marker, "a") as f:
        f.write("attempt\n")
    attempts = len(open(marker).read().splitlines())
    if attempts == 1:
        print("raw worker failure after retry guidance", file=sys.stderr)
        sys.exit(17)
    answer = json.dumps({
        "type": "completed",
        "summary": "Completed after fresh restart context.",
        "report": "Report produced after restart with fresh context.",
        "commit_message": "docs: hint recovery report",
    })
else:
    answer = "Orchestrator acknowledged recovery."
print(json.dumps({"type": "thread.started", "thread_id": "hint-session"}))
print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": answer}}))
print(json.dumps({"type": "turn.completed", "usage": {}}))
"#,
            );
        },
        move |store, conversation| {
            let specs = vec![json!({
                "id": "t-hint",
                "title": "Hint recovery task",
                "goal": "Produce a report after receiving recovery hints",
                "kind": "analysis",
                "change_kind": "none",
                "acceptance_criteria": [{"id": "C1", "text": "Report completed cleanly"}],
            })];
            let plan = seed_accepted_plan(store, conversation, &specs);
            *plan_seed.borrow_mut() = plan.clone();

            let db = open_writable(&root_seed.borrow().join("s/core.db"));
            db.execute(
                "INSERT INTO plan_activations(plan_id,conversation_id) VALUES(?1,?2)",
                params![plan, conversation],
            )
            .unwrap();
            db.execute(
                "UPDATE session_workflow SET phase='implementation' WHERE conversation_id=?1",
                params![conversation],
            )
            .unwrap();
            db.execute(
                "UPDATE tasks SET status='failed', round=1, feedback=?1 WHERE conversation_id=?2",
                params![
                    json!({"round": 1, "current_reason": "initial raw worker failure"}).to_string(),
                    conversation,
                ],
            )
            .unwrap();
            store
                .append_event(
                    conversation,
                    None,
                    Some(&plan),
                    "task",
                    &json!({"id": "t-hint", "status": "failed", "round": 1, "reason": "initial raw worker failure"}),
                )
                .unwrap();
        },
    );

    let plan = plan_id.borrow().clone();
    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    tui.assert_active();
    tui.wait_text("Hint recovery task");
    settle(&mut tui);

    // Keep an unsent main composer draft across cancel and submit flows.
    let main_draft = "preserve main composer draft";
    set_composer_draft(&mut tui, main_draft);

    // 1. RetryWithGuidance: open hint editor, type multi-line hint, cancel with Esc.
    select_agent(&mut tui, "t-hint worker");
    tui.key(b"u");
    tui.wait_text("Task actions t-hint");
    tui.key(b"1"); // RetryWithGuidance
    tui.wait_text(EDITOR_HINT);
    tui.key(b"line one hint");
    tui.key(ALT_ENTER);
    tui.key(b"line two hint");
    tui.wait_text("line two hint");
    escape(&mut tui);
    gone(&mut tui, EDITOR_HINT);

    // Cancel must NOT trigger recovery, task remains failed at round 1, and composer draft stays intact.
    tui.pump_for(Duration::from_millis(400));
    let after_cancel = task_json(&fixture, &plan, "t-hint");
    assert_eq!(after_cancel["status"], "failed");
    assert_eq!(after_cancel["round"], 1);
    assert!(
        !root_ref.borrow().join("worker-attempts.log").exists(),
        "cancelling hint editor must not launch worker"
    );
    assert_composer_draft_preserved(&mut tui, main_draft);

    // 2. RetryWithGuidance: reopen, verify multi-line hint draft and submit with Enter.
    tui.key(b"u");
    tui.wait_text("Task actions t-hint");
    tui.key(b"1");
    tui.wait_text(EDITOR_HINT);
    tui.wait_text("line one hint");
    tui.key(ENTER);
    gone(&mut tui, EDITOR_HINT);

    // Verify recovery executed, hint was recorded durably in mail & task_recovery events,
    // and worker ran attempt 1 (which fails naturally at round 2).
    wait_until(
        &mut tui,
        "retry with guidance recorded and executed",
        || {
            let t = task_json(&fixture, &plan, "t-hint");
            t["status"] == "failed" && t["round"].as_u64().unwrap_or(0) >= 2
        },
    );
    let db = fixture.db();
    let content = Content::new(&fixture.state.join("core.db"));
    let retry_mail: usize = db
        .prepare("SELECT text FROM mail WHERE conversation_id=?1 AND kind='guidance'")
        .unwrap()
        .query_map(params![fixture.conversation], |row| {
            content.sql_text(row, 0)
        })
        .unwrap()
        .map(Result::unwrap)
        .filter(|text| text.contains("line one hint") && text.contains("line two hint"))
        .count();
    assert_eq!(
        retry_mail, 1,
        "multi-line retry guidance must be recorded durably in mail"
    );
    let retry_events: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM events WHERE conversation_id=?1 AND kind='task_recovery' AND payload LIKE '%retry_with_guidance%' AND payload LIKE '%line one hint%'",
            params![fixture.conversation],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        retry_events, 1,
        "retry_with_guidance recovery event must record the hint"
    );
    drop(db);
    assert_composer_draft_preserved(&mut tui, main_draft);

    // 3. RestartAgent: open hint editor, type context, cancel with Esc, verify no new attempt.
    tui.key(b"u");
    tui.wait_text("Task actions t-hint");
    tui.wait_text("2. Restart the agent in a fresh session");
    tui.key(b"2"); // RestartAgent
    tui.wait_text(EDITOR_HINT);
    tui.key(b"fresh restart context");
    tui.wait_text("fresh restart context");
    escape(&mut tui);
    gone(&mut tui, EDITOR_HINT);
    tui.pump_for(Duration::from_millis(400));
    assert_eq!(task_json(&fixture, &plan, "t-hint")["status"], "failed");
    assert_composer_draft_preserved(&mut tui, main_draft);

    // 4. RestartAgent: reopen and submit with Enter; verify durable recording and completion.
    tui.key(b"u");
    tui.wait_text("Task actions t-hint");
    tui.key(b"2");
    tui.wait_text(EDITOR_HINT);
    tui.wait_text("fresh restart context");
    tui.key(ENTER);
    gone(&mut tui, EDITOR_HINT);

    wait_until(
        &mut tui,
        "restart agent succeeds and task is approved",
        || task_json(&fixture, &plan, "t-hint")["status"] == "approved",
    );
    let db = fixture.db();
    let content = Content::new(&fixture.state.join("core.db"));
    let restart_mail: usize = db
        .prepare("SELECT text FROM mail WHERE conversation_id=?1 AND kind='guidance'")
        .unwrap()
        .query_map(params![fixture.conversation], |row| {
            content.sql_text(row, 0)
        })
        .unwrap()
        .map(Result::unwrap)
        .filter(|text| text.contains("fresh restart context"))
        .count();
    assert_eq!(
        restart_mail, 1,
        "restart context hint must be recorded durably in mail"
    );
    let restart_events: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM events WHERE conversation_id=?1 AND kind='task_recovery' AND payload LIKE '%restart_agent%'",
            params![fixture.conversation],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        restart_events, 1,
        "restart_agent recovery event must be recorded"
    );
    drop(db);
    assert_composer_draft_preserved(&mut tui, main_draft);

    quit(tui, &mut fixture);
}

/// `UI-RC-003`: `ReviewManualSnapshot` recovery flow (using
/// `install_workflow_provider`) and downstream dependent task unblocking
/// cascade.
fn manual_snapshot_review_and_cascade() {
    let plan_id = Rc::new(RefCell::new(String::new()));
    let plan_seed = plan_id.clone();
    let root_ref = Rc::new(RefCell::new(PathBuf::new()));
    let root_setup = root_ref.clone();
    let root_seed = root_ref.clone();

    let mut fixture = Fixture::with_options(
        codex_only_config(),
        move |root, project| {
            *root_setup.borrow_mut() = root.to_path_buf();
            commit_project_config(project);
            providers::install_workflow_provider(
                root,
                r#"
if "independent Task Reviewer" in prompt or "independent plan reviewer" in prompt or "independent delivery auditor" in prompt:
    answer = "```verdict\n" + json.dumps({"approved": True, "findings": []}) + "\n```"
elif "Task: Downstream dependent task" in prompt:
    with open("dependent-output.txt", "w") as f:
        f.write("dependent task completed after manual fix\n")
    answer = json.dumps({
        "type": "completed",
        "summary": "Dependent task delivered dependent-output.txt.",
        "report": "Created dependent-output.txt after manual predecessor was integrated.",
        "commit_message": "feat: add dependent output",
    })
else:
    answer = "Orchestrator acknowledged manual recovery cascade."
print(json.dumps({"type": "thread.started", "thread_id": "manual-cascade"}))
print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": answer}}))
print(json.dumps({"type": "turn.completed", "usage": {}}))
"#,
            );
        },
        move |store, conversation| {
            let specs = vec![
                json!({
                    "id": "t-manual",
                    "title": "Manual fix predecessor",
                    "goal": "Apply manual fix in working tree",
                    "kind": "implementation",
                    "change_kind": "code",
                    "depends_on": [],
                    "acceptance_criteria": [{"id": "C1", "text": "manual-fix.txt is present and reviewed"}],
                }),
                json!({
                    "id": "t-dependent",
                    "title": "Downstream dependent task",
                    "goal": "Run automatically once t-manual is approved",
                    "kind": "implementation",
                    "change_kind": "code",
                    "depends_on": ["t-manual"],
                    "acceptance_criteria": [{"id": "C1", "text": "dependent-output.txt is delivered"}],
                }),
            ];
            let plan = seed_accepted_plan(store, conversation, &specs);
            *plan_seed.borrow_mut() = plan.clone();

            let db = open_writable(&root_seed.borrow().join("s/core.db"));
            db.execute(
                "INSERT INTO plan_activations(plan_id,conversation_id) VALUES(?1,?2)",
                params![plan, conversation],
            )
            .unwrap();
            db.execute(
                "UPDATE session_workflow SET phase='implementation' WHERE conversation_id=?1",
                params![conversation],
            )
            .unwrap();
            drop(db);
            // Set exact statuses by spec task id.
            let tasks = store.plan(&plan).unwrap();
            for mut task in tasks {
                let spec_id = task.spec["id"].as_str().unwrap().to_owned();
                if spec_id == "t-manual" {
                    task.status = "failed".into();
                    task.round = 1;
                    task.feedback =
                        Some(json!({"current_reason": "worker stopped; manual fix needed"}));
                } else {
                    task.status = "skipped".into();
                    task.round = 0;
                    task.feedback =
                        Some(json!({"current_reason": "blocked by failed dependency t-manual"}));
                }
                store.update_task(&task).unwrap();
            }
            store
                .append_event(
                    conversation,
                    None,
                    Some(&plan),
                    "task",
                    &json!({"id": "t-manual", "status": "failed", "round": 1, "reason": "worker stopped; manual fix needed"}),
                )
                .unwrap();
            store
                .append_event(
                    conversation,
                    None,
                    Some(&plan),
                    "task",
                    &json!({"id": "t-dependent", "status": "skipped", "round": 0, "reason": "blocked by failed dependency t-manual"}),
                )
                .unwrap();
        },
    );

    let plan = plan_id.borrow().clone();
    let original_head = git_cmd(&fixture.project, &["rev-parse", "HEAD"]);

    // User manually fixes the issue in the working tree.
    std::fs::write(
        fixture.project.join("manual-fix.txt"),
        "user manual fix verified by reviewer\n",
    )
    .unwrap();

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    tui.assert_active();
    tui.wait_text("Manual fix predecessor");
    settle(&mut tui);

    // 1. Select t-manual, open Unblock (u), choose ReviewManualSnapshot (#4).
    select_agent(&mut tui, "t-manual worker");
    tui.key(b"u");
    tui.wait_text("Task actions t-manual");
    tui.wait_text("4. I fixed it myself: review my working tree");
    tui.key(b"4");
    gone(&mut tui, UNBLOCK_TITLE);

    // 2. Wait for independent reviewer to approve the manual working-tree snapshot
    // and for the TUI to project the needs_user state before opening Unblock.
    wait_until(&mut tui, "manual snapshot reviewed and approved", || {
        let t = task_json(&fixture, &plan, "t-manual");
        t["status"] == "needs_user" && t["verdict"]["approved"] == true
    });
    tui.wait_text("choose files to integrate");
    settle(&mut tui);
    assert_eq!(
        git_cmd(&fixture.project, &["rev-parse", "HEAD"]),
        original_head,
        "ReviewManualSnapshot alone must not commit user files"
    );

    // 3. Open Unblock -> IntegrateWithConsent (#2), select manual-fix.txt, confirm integration.
    tui.key(b"u");
    tui.wait_text("Task actions t-manual");
    tui.wait_text("2. Review integration readiness");
    tui.key(b"2");
    tui.wait_text(CONSENT_STEP1);
    tui.wait_text("manual-fix.txt");
    tui.key(b" ");
    tui.key(ENTER);
    tui.wait_text(CONSENT_STEP2);
    tui.key(ENTER);
    gone(&mut tui, CONSENT_STEP2);

    // 4. Verify t-manual is approved and downstream t-dependent automatically unblocks and completes!
    wait_until(
        &mut tui,
        "t-manual approved and t-dependent cascaded to approved",
        || {
            let manual = task_json(&fixture, &plan, "t-manual");
            let dependent = task_json(&fixture, &plan, "t-dependent");
            manual["status"] == "approved" && dependent["status"] == "approved"
        },
    );
    assert_eq!(
        git_cmd(&fixture.project, &["show", "HEAD:manual-fix.txt"]),
        "user manual fix verified by reviewer"
    );

    quit(tui, &mut fixture);
}

/// `UI-RC-004`: Two-step integration consent modal:
/// - `0` selected files blocked from proceeding (`Enter` and `c`)
/// - Step 2 `Esc` and `n` return to Step 1 preserving selected files
/// - control-character filenames safely quoted/rendered (`"ctrl\tname.txt"`)
/// - partial integration lands only consented files and records remaining changes
/// - untracked `require_all` constraint enforced (`Space` and `a` cannot deselect)
fn two_step_integration_consent() {
    // Part A: Tracked code-delivery manual snapshot with 3 files (including spaces & tab control char).
    let plan_id = Rc::new(RefCell::new(String::new()));
    let plan_seed = plan_id.clone();
    let root_ref = Rc::new(RefCell::new(PathBuf::new()));
    let root_setup = root_ref.clone();
    let root_seed = root_ref.clone();
    let commits = Rc::new(RefCell::new((String::new(), String::new())));
    let commits_setup = commits.clone();
    let commits_seed = commits.clone();

    let mut fixture = Fixture::configured(
        move |owned, project| {
            *root_setup.borrow_mut() = owned.to_path_buf();
            commit_project_config(project);
            let base = git_cmd(project, &["rev-parse", "HEAD"]);
            std::fs::write(project.join("alpha.txt"), "alpha content\n").unwrap();
            std::fs::write(project.join("beta space.txt"), "beta content\n").unwrap();
            std::fs::write(project.join("ctrl\tname.txt"), "ctrl content\n").unwrap();
            let snapshot = git::snapshot(project, git::CommitPurpose::WorkspaceSnapshot).unwrap();
            *commits_setup.borrow_mut() = (base, snapshot);
        },
        move |store, conversation| {
            let specs = vec![json!({
                "id": "t-consent",
                "title": "Consent modal task",
                "goal": "Test two-step integration consent",
                "kind": "implementation",
                "change_kind": "code",
                "acceptance_criteria": [{"id": "C1", "text": "Selected files integrate cleanly"}],
            })];
            let plan = seed_accepted_plan(store, conversation, &specs);
            *plan_seed.borrow_mut() = plan.clone();

            let (base, result) = commits_seed.borrow().clone();
            let db = open_writable(&root_seed.borrow().join("s/core.db"));
            db.execute(
                "UPDATE tasks SET status='needs_user', round=1, base=?1, result=?2, verdict=?3, feedback=?4 \
                 WHERE conversation_id=?5",
                params![
                    base,
                    result,
                    json!({"approved": true, "result": result, "round": 1}).to_string(),
                    json!({"round": 1, "manual_snapshot": {"result": result, "round": 1}}).to_string(),
                    conversation,
                ],
            )
            .unwrap();
            store
                .append_event(
                    conversation,
                    None,
                    Some(&plan),
                    "task",
                    &json!({"id": "t-consent", "status": "needs_user", "round": 1, "reason": "ready for integration consent"}),
                )
                .unwrap();
        },
    );

    let plan = plan_id.borrow().clone();
    let (base, snapshot) = commits.borrow().clone();
    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    tui.assert_active();
    tui.wait_text("Consent modal task");
    settle(&mut tui);

    select_agent(&mut tui, "t-consent worker");
    tui.key(b"u");
    tui.wait_text("Task actions t-consent");
    tui.key(b"2"); // IntegrateWithConsent
    tui.wait_text(CONSENT_STEP1);
    settle(&mut tui);

    // Verify target, base/snapshot refs, and safely quoted control-character filename.
    let screen = tui.display.text();
    assert!(
        screen.contains("project working tree"),
        "missing target in consent modal:\n{screen}"
    );
    assert!(
        screen.contains(&base) && screen.contains(&snapshot),
        "missing base/snapshot refs in consent modal:\n{screen}"
    );
    assert!(
        screen.contains(r#"[ ] "alpha.txt""#),
        "missing quoted alpha.txt:\n{screen}"
    );
    assert!(
        screen.contains(r#"[ ] "beta space.txt""#),
        "missing quoted beta space.txt:\n{screen}"
    );
    assert!(
        screen.contains(r#"[ ] "ctrl\tname.txt""#),
        "control-character filename must be safely quoted as \\t:\n{screen}"
    );

    // 0 selected files blocked from proceeding via both Enter and 'c'.
    tui.key(ENTER);
    tui.pump_for(Duration::from_millis(250));
    assert!(
        tui.display.find(CONSENT_STEP2).is_none(),
        "Enter with 0 files selected must not advance to Step 2"
    );
    tui.key(b"c");
    tui.pump_for(Duration::from_millis(250));
    assert!(
        tui.display.find(CONSENT_STEP2).is_none(),
        "'c' with 0 files selected must not advance to Step 2"
    );

    // Test toggle all ('a') on then off, and PgUp/PgDn navigation.
    tui.key(b"a");
    tui.wait_text(r#"[x] "alpha.txt""#);
    tui.wait_text(r#"[x] "ctrl\tname.txt""#);
    tui.key(b"a");
    tui.wait_text(r#"[ ] "alpha.txt""#);
    tui.key(PAGE_DOWN);
    tui.key(PAGE_UP);

    // Select 2 of 3 files: alpha.txt (index 0) and ctrl\tname.txt (index 2).
    tui.key(b" ");
    tui.wait_text(r#"[x] "alpha.txt""#);
    tui.key(DOWN);
    tui.key(DOWN);
    tui.key(b" ");
    tui.wait_text(r#"[x] "ctrl\tname.txt""#);

    // Advance to Step 2 with Enter.
    tui.key(ENTER);
    tui.wait_text(CONSENT_STEP2);
    let step2 = tui.display.text();
    assert!(step2.contains(r#""alpha.txt""#), "{step2}");
    assert!(step2.contains(r#""ctrl\tname.txt""#), "{step2}");
    assert!(
        !step2.contains(r#""beta space.txt""#),
        "unselected file must not appear in Step 2:\n{step2}"
    );

    // Step 2 Esc returns to Step 1 preserving the 2 selected files.
    escape(&mut tui);
    tui.wait_text(CONSENT_STEP1);
    let back_esc = tui.display.text();
    assert!(back_esc.contains(r#"[x] "alpha.txt""#), "{back_esc}");
    assert!(back_esc.contains(r#"[ ] "beta space.txt""#), "{back_esc}");
    assert!(back_esc.contains(r#"[x] "ctrl\tname.txt""#), "{back_esc}");

    // Advance to Step 2 with 'c', then press 'n' to return to Step 1 preserving selection.
    tui.key(b"c");
    tui.wait_text(CONSENT_STEP2);
    tui.key(b"n");
    tui.wait_text(CONSENT_STEP1);
    let back_n = tui.display.text();
    assert!(back_n.contains(r#"[x] "alpha.txt""#), "{back_n}");
    assert!(back_n.contains(r#"[ ] "beta space.txt""#), "{back_n}");
    assert!(back_n.contains(r#"[x] "ctrl\tname.txt""#), "{back_n}");

    // Advance to Step 2 again and confirm with 'y'.
    tui.key(ENTER);
    tui.wait_text(CONSENT_STEP2);
    tui.key(b"y");
    gone(&mut tui, CONSENT_STEP2);

    // Verify partial integration landed ONLY the 2 selected files and kept beta space.txt uncommitted.
    wait_until(&mut tui, "partial consent integration recorded", || {
        task_json(&fixture, &plan, "t-consent")["feedback"]["manual_snapshot"]["integrated_files"]
            .as_array()
            .is_some_and(|files| files.len() == 2)
    });
    let partial = task_json(&fixture, &plan, "t-consent");
    assert_eq!(partial["status"], "needs_user");
    assert_eq!(
        git_cmd(&fixture.project, &["show", "HEAD:alpha.txt"]),
        "alpha content"
    );
    assert_eq!(
        git_cmd(&fixture.project, &["show", "HEAD:ctrl\tname.txt"]),
        "ctrl content"
    );
    let status = git_cmd(&fixture.project, &["status", "--short"]);
    assert!(
        status.contains("beta space.txt"),
        "unselected file must remain uncommitted: {status}"
    );

    quit(tui, &mut fixture);

    // Part B: Untracked artifact delivery enforces `require_all`.
    let root_u = Rc::new(RefCell::new(PathBuf::new()));
    let root_u_setup = root_u.clone();
    let root_u_seed = root_u.clone();
    let commits_u = Rc::new(RefCell::new((String::new(), String::new())));
    let commits_u_setup = commits_u.clone();
    let commits_u_seed = commits_u.clone();

    let mut untracked_fixture = Fixture::configured(
        move |owned, project| {
            *root_u_setup.borrow_mut() = owned.to_path_buf();
            commit_project_config(project);
            let base = git_cmd(project, &["rev-parse", "HEAD"]);
            std::fs::write(project.join("out-a.md"), "artifact a\n").unwrap();
            std::fs::write(project.join("out-b.md"), "artifact b\n").unwrap();
            let snapshot = git::snapshot(project, git::CommitPurpose::WorkspaceSnapshot).unwrap();
            *commits_u_setup.borrow_mut() = (base, snapshot);
        },
        move |store, conversation| {
            let specs = vec![json!({
                "id": "t-untracked",
                "title": "Untracked artifact task",
                "goal": "Deliver untracked artifacts",
                "kind": "writing",
                "change_kind": "artifact",
                "delivery": "untracked",
                "outputs": ["out-a.md", "out-b.md"],
                "acceptance_criteria": [{"id": "C1", "text": "Untracked outputs require full consent"}],
            })];
            let plan = seed_accepted_plan(store, conversation, &specs);
            let (base, result) = commits_u_seed.borrow().clone();
            let db = open_writable(&root_u_seed.borrow().join("s/core.db"));
            db.execute(
                "UPDATE tasks SET status='needs_user', round=1, base=?1, result=?2, verdict=?3 \
                 WHERE conversation_id=?4",
                params![
                    base,
                    result,
                    json!({"approved": true, "result": result, "round": 1}).to_string(),
                    conversation,
                ],
            )
            .unwrap();
            store
                .append_event(
                    conversation,
                    None,
                    Some(&plan),
                    "task",
                    &json!({"id": "t-untracked", "status": "needs_user", "round": 1, "reason": "untracked delivery consent required"}),
                )
                .unwrap();
        },
    );

    let mut tui_u = untracked_fixture.foreground(160, 50, Keyboard::Enhanced);
    tui_u.assert_active();
    tui_u.wait_text("Untracked artifact task");
    settle(&mut tui_u);

    select_agent(&mut tui_u, "t-untracked worker");
    tui_u.key(b"u");
    tui_u.wait_text("Task actions t-untracked");
    tui_u.key(b"2"); // IntegrateWithConsent
    tui_u.wait_text(CONSENT_STEP1);
    settle(&mut tui_u);

    let u_screen = tui_u.display.text();
    assert!(
        u_screen.contains("All declared output files require consent for artifact delivery."),
        "require_all notice missing:\n{u_screen}"
    );
    assert!(u_screen.contains(r#"[x] "out-a.md""#), "{u_screen}");
    assert!(u_screen.contains(r#"[x] "out-b.md""#), "{u_screen}");

    // Pressing Space or 'a' must NOT deselect any file when require_all is active.
    tui_u.key(b" ");
    tui_u.key(b"a");
    tui_u.key(DOWN);
    tui_u.key(b" ");
    tui_u.pump_for(Duration::from_millis(250));
    let u_after = tui_u.display.text();
    assert!(
        u_after.contains(r#"[x] "out-a.md""#) && u_after.contains(r#"[x] "out-b.md""#),
        "require_all must prevent deselecting individual files:\n{u_after}"
    );

    tui_u.key(b"q");
    gone(&mut tui_u, CONSENT_STEP1);
    quit(tui_u, &mut untracked_fixture);
}

/// `UI-RC-005`: Stale freshness token rejection surfaces the raw daemon error
/// visibly without mutating the task state or discarding user drafts.
fn stale_freshness_token_rejection() {
    let plan_id = Rc::new(RefCell::new(String::new()));
    let plan_seed = plan_id.clone();
    let root_ref = Rc::new(RefCell::new(PathBuf::new()));
    let root_setup = root_ref.clone();
    let root_seed = root_ref.clone();
    let commits = Rc::new(RefCell::new((String::new(), String::new())));
    let commits_setup = commits.clone();
    let commits_seed = commits.clone();

    let mut fixture = Fixture::configured(
        move |owned, project| {
            *root_setup.borrow_mut() = owned.to_path_buf();
            commit_project_config(project);
            let base = git_cmd(project, &["rev-parse", "HEAD"]);
            std::fs::write(project.join("stale-test.txt"), "reviewed content\n").unwrap();
            let snapshot = git::snapshot(project, git::CommitPurpose::WorkspaceSnapshot).unwrap();
            *commits_setup.borrow_mut() = (base, snapshot);
        },
        move |store, conversation| {
            let specs = vec![json!({
                "id": "t-stale",
                "title": "Stale token task",
                "goal": "Reject stale freshness token safely",
                "kind": "implementation",
                "change_kind": "code",
                "acceptance_criteria": [{"id": "C1", "text": "Stale token is rejected cleanly"}],
            })];
            let plan = seed_accepted_plan(store, conversation, &specs);
            *plan_seed.borrow_mut() = plan.clone();

            let (base, result) = commits_seed.borrow().clone();
            let db = open_writable(&root_seed.borrow().join("s/core.db"));
            db.execute(
                "UPDATE tasks SET status='needs_user', round=1, base=?1, result=?2, verdict=?3, feedback=?4 \
                 WHERE conversation_id=?5",
                params![
                    base,
                    result,
                    json!({"approved": true, "result": result, "round": 1}).to_string(),
                    json!({"round": 1, "manual_snapshot": {"result": result, "round": 1}}).to_string(),
                    conversation,
                ],
            )
            .unwrap();
            store
                .append_event(
                    conversation,
                    None,
                    Some(&plan),
                    "task",
                    &json!({"id": "t-stale", "status": "needs_user", "round": 1, "reason": "awaiting integration"}),
                )
                .unwrap();
        },
    );

    let plan = plan_id.borrow().clone();
    let original_head = git_cmd(&fixture.project, &["rev-parse", "HEAD"]);

    let mut tui = fixture.foreground(160, 50, Keyboard::Enhanced);
    tui.assert_active();
    tui.wait_text("Stale token task");
    settle(&mut tui);

    // Keep an unsent composer draft before triggering the stale consent submission.
    let draft = "keep draft across stale token rejection";
    set_composer_draft(&mut tui, draft);

    // Open consent modal so the TUI caches the current freshness_token.
    select_agent(&mut tui, "t-stale worker");
    tui.key(b"u");
    tui.wait_text("Task actions t-stale");
    tui.key(b"2"); // IntegrateWithConsent
    tui.wait_text(CONSENT_STEP1);
    tui.wait_text("stale-test.txt");

    // Mutate the working tree concurrently while the modal is open, invalidating the freshness token.
    std::fs::write(
        fixture.project.join("concurrent-edit.txt"),
        "changed while modal was open\n",
    )
    .unwrap();

    // Select stale-test.txt, advance to Step 2, and confirm with Enter.
    tui.key(b" ");
    tui.key(ENTER);
    tui.wait_text(CONSENT_STEP2);
    tui.key(ENTER);
    gone(&mut tui, CONSENT_STEP2);

    // The daemon must reject the stale freshness token and the TUI must surface the raw error visibly.
    tui.wait_for("stale freshness error surfaced in TUI", |display| {
        let lower = display.text().to_lowercase();
        lower.contains("fresh") || lower.contains("stale")
    });

    // Task state and Git HEAD must remain completely unmutated.
    let after = task_json(&fixture, &plan, "t-stale");
    assert_eq!(after["status"], "needs_user");
    assert!(
        after["feedback"]["manual_snapshot"]["integrated_files"].is_null(),
        "stale rejection must not record integrated files: {after}"
    );
    assert_eq!(
        git_cmd(&fixture.project, &["rev-parse", "HEAD"]),
        original_head,
        "stale rejection must not mutate HEAD"
    );

    // User's unsent composer draft must still be 100% intact.
    assert_composer_draft_preserved(&mut tui, draft);

    quit(tui, &mut fixture);
}

type TaskSnapshot = (String, String, i64, Option<String>, Option<String>);

/// `UI-RC-006`: Force-stop during automatic final audit holds on restart with
/// zero launches until Space; Space launches one AUDITOR reusing the original
/// compatible native session ID and binding/scope without rerunning approved
/// tasks; interrupting the successor again preserves held recovery.
fn run_force_stop_space_resumes_automatic_final_audit() {
    let plan_id = Rc::new(RefCell::new(String::new()));
    let plan_seed = plan_id.clone();
    let root_ref = Rc::new(RefCell::new(PathBuf::new()));
    let root_setup = root_ref.clone();
    let root_seed = root_ref.clone();

    let mut fixture = Fixture::with_options(
        codex_only_config(),
        move |root, project| {
            *root_setup.borrow_mut() = root.to_path_buf();
            commit_project_config(project);
            let launches = root.join("audit-launches.jsonl");
            let hold = root.join("audit-hold");
            let entered = root.join("audit-entered");
            providers::install_workflow_provider(
                root,
                &format!(
                    r#"
import os, re, time
launches = {launches:?}
hold = {hold:?}
entered = {entered:?}
argv = sys.argv[1:]
resume_id = argv[-2] if "resume" in argv else None
if "independent delivery auditor" in prompt:
    role = "auditor"
    tid = resume_id or "AUDIT-E2E-1"
elif "independent Task Reviewer" in prompt:
    role = "reviewer"
    tid = resume_id or "REV-E2E-1"
elif "Task: Audit E2E task" in prompt:
    role = "worker"
    tid = resume_id or "WORK-E2E-1"
else:
    role = "orchestrator"
    tid = resume_id or "ORCH-E2E-1"
with open(launches, "a") as fh:
    fh.write(json.dumps({{"role": role, "resume": resume_id, "tid": tid, "argv": argv}}) + "\n")
    fh.flush()
print(json.dumps({{"type": "thread.started", "thread_id": tid}}), flush=True)
if role == "auditor":
    import urllib.request
    body = {{"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {{
        "name": "read_plan_context", "_meta": {{"threadId": tid}},
        "arguments": {{"turn": os.environ["FIXTURE_TURN"]}}}}}}
    urllib.request.urlopen(urllib.request.Request(
        os.environ["ANTISLOP_MCP_URL"], json.dumps(body).encode(),
        {{"Authorization": "Bearer " + os.environ["ANTISLOP_MCP_TOKEN"],
         "Content-Type": "application/json"}}), timeout=30).read()
    if os.path.exists(hold):
        open(entered, "w").write("entered\n")
        while os.path.exists(hold):
            time.sleep(0.01)
    answer = "Audit complete.\n```verdict\n" + json.dumps({{"approved": True, "findings": []}}) + "\n```"
elif role == "reviewer":
    listed = prompt.split("Obligations:", 1)[-1].split("The catalog risks", 1)[0]
    coverage = {{key: {{"status": "ok", "note": "verified"}} for key in re.findall(r"^- (\w+): ", listed, re.M)}}
    answer = "```verdict\n" + json.dumps({{"approved": True, "findings": [], "coverage": coverage}}) + "\n```"
elif role == "worker":
    answer = json.dumps({{
        "type": "completed",
        "summary": "Audit E2E task completed.",
        "report": "Audit E2E report body.",
        "commit_message": "docs: audit e2e report",
    }})
else:
    answer = "Final audit report delivered."
print(json.dumps({{"type": "item.completed", "item": {{"type": "agent_message", "text": answer}}}}), flush=True)
print(json.dumps({{"type": "turn.completed", "usage": {{}}}}), flush=True)
"#,
                    launches = launches.to_string_lossy(),
                    hold = hold.to_string_lossy(),
                    entered = entered.to_string_lossy(),
                ),
            );
        },
        move |store, conversation| {
            let specs = vec![json!({
                "id": "t-audit",
                "title": "Audit E2E task",
                "goal": "Produce an analysis report for final audit recovery",
                "kind": "analysis",
                "change_kind": "none",
                "acceptance_criteria": [{"id": "C1", "text": "Report completed cleanly"}],
            })];
            let plan = seed_accepted_plan(store, conversation, &specs);
            *plan_seed.borrow_mut() = plan.clone();
            let db = open_writable(&root_seed.borrow().join("s/core.db"));
            db.execute(
                "UPDATE events SET payload=json_set(payload,'$.review',json('{\"approved\":true,\"findings\":[]}')) WHERE conversation_id=?1 AND plan_id=?2 AND kind='plan_proposed'",
                params![conversation, plan],
            )
            .unwrap();
            db.execute(
                "UPDATE session_workflow SET phase='planning' WHERE conversation_id=?1",
                params![conversation],
            )
            .unwrap();
            let asked = store
                .messages_after(conversation, 0)
                .unwrap()
                .last()
                .unwrap()
                .seq;
            let planned = store
                .start_turn(conversation, "planner", "codex", asked, Some(&plan))
                .unwrap();
            store
                .finish_turn(&planned.id, TurnStatus::Done, None)
                .unwrap();
        },
    );

    let root = root_ref.borrow().clone();
    let launches_file = root.join("audit-launches.jsonl");
    let hold_file = root.join("audit-hold");
    let entered_file = root.join("audit-entered");
    let plan = plan_id.borrow().clone();

    let read_launches = || -> Vec<Value> {
        std::fs::read_to_string(&launches_file)
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    };
    let role_count = |launches: &[Value], role: &str| -> usize {
        launches
            .iter()
            .filter(|entry| entry["role"] == role)
            .count()
    };
    let is_paused = |fixture: &Fixture| -> bool {
        fixture
            .db()
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pauses WHERE conversation_id=?1)",
                [&fixture.conversation],
                |row| row.get::<_, i64>(0),
            )
            .unwrap()
            != 0
    };
    let task_snapshots = |fixture: &Fixture| -> Vec<TaskSnapshot> {
        let db = fixture.db();
        let mut stmt = db
            .prepare(
                "SELECT id, status, round, report, verdict FROM tasks WHERE plan_id=?1 ORDER BY position",
            )
            .unwrap();
        stmt.query_map([&plan], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    };

    std::fs::write(&hold_file, "hold-1").unwrap();
    fixture
        .client()
        .call(&Request::Conversation(ConversationRequest::Resume {
            conversation: fixture.conversation.clone(),
            operation_id: None,
            plan: plan.clone(),
            revision_token: None,
        }))
        .unwrap();

    crate::common::wait_until(
        "all tasks approved and automatic auditor active with native ID",
        || {
            if !entered_file.exists() {
                return false;
            }
            let db = fixture.db();
            let all_approved: bool = db
                .query_row(
                    "SELECT NOT EXISTS(SELECT 1 FROM tasks WHERE plan_id=?1 AND status<>'approved')",
                    [&plan],
                    |row| row.get(0),
                )
                .unwrap();
            let active_auditor: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM turns WHERE conversation_id=?1 AND role='auditor' AND status='running' AND session_id='AUDIT-E2E-1')",
                    [&fixture.conversation],
                    |row| row.get(0),
                )
                .unwrap();
            all_approved && active_auditor
        },
    );

    let snapshots_before = task_snapshots(&fixture);
    let launches_before = read_launches();
    let workers_before = role_count(&launches_before, "worker");
    let reviewers_before = role_count(&launches_before, "reviewer");
    let auditors_before = role_count(&launches_before, "auditor");
    assert_eq!(auditors_before, 1);
    let original_binding: String = fixture
        .db()
        .query_row(
            "SELECT binding FROM turn_assignments WHERE owner_kind='audit' AND owner_id=?1 ORDER BY rowid DESC LIMIT 1",
            [&plan],
            |row| row.get(0),
        )
        .unwrap();

    fixture.restart_daemon();
    let _ = std::fs::remove_file(fixture.state.join("stopped"));
    let _ = std::fs::remove_file(&entered_file);

    let mut tui = fixture.foreground(140, 45, Keyboard::Enhanced);
    tui.wait_text("ctrl k");
    tui.pump_for(Duration::from_millis(800));
    assert!(
        is_paused(&fixture),
        "conversation must be held after restart"
    );
    assert_eq!(
        read_launches().len(),
        launches_before.len(),
        "no new CLI launch may happen before Space"
    );

    tui.key(b" ");
    crate::common::wait_until("Space did not launch successor auditor", || {
        entered_file.exists()
            && fixture
                .db()
                .query_row(
                    "SELECT count(*) FROM turns WHERE conversation_id=?1 AND role='auditor' AND status='running'",
                    [&fixture.conversation],
                    |row| row.get::<_, i64>(0),
                )
                .unwrap()
                == 1
    });

    let launches_after_first_space = read_launches();
    assert_eq!(
        launches_after_first_space.len(),
        launches_before.len() + 1,
        "Space must launch exactly one AUDITOR"
    );
    let resumed = launches_after_first_space.last().unwrap();
    assert_eq!(resumed["role"], "auditor");
    assert_eq!(
        resumed["resume"], "AUDIT-E2E-1",
        "successor AUDITOR must resume original compatible native ID: {resumed}"
    );
    assert_eq!(
        role_count(&launches_after_first_space, "worker"),
        workers_before
    );
    assert_eq!(
        role_count(&launches_after_first_space, "reviewer"),
        reviewers_before
    );
    assert_eq!(task_snapshots(&fixture), snapshots_before);
    let successor_binding: String = fixture
        .db()
        .query_row(
            "SELECT binding FROM turn_assignments WHERE owner_kind='audit' AND owner_id=?1 ORDER BY rowid DESC LIMIT 1",
            [&plan],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(successor_binding, original_binding);

    drop(tui);
    fixture.restart_daemon();
    let _ = std::fs::remove_file(fixture.state.join("stopped"));
    let _ = std::fs::remove_file(&hold_file);
    let _ = std::fs::remove_file(&entered_file);

    let launches_before_second_space = read_launches().len();
    let mut tui = fixture.foreground(140, 45, Keyboard::Enhanced);
    tui.wait_text("ctrl k");
    tui.pump_for(Duration::from_millis(800));
    assert!(
        is_paused(&fixture),
        "conversation must remain held after interrupting successor"
    );
    assert_eq!(
        read_launches().len(),
        launches_before_second_space,
        "no new CLI launch may happen before second Space"
    );

    tui.key(b" ");
    crate::common::wait_until(
        "second Space did not complete automatic final audit",
        || {
            let db = fixture.db();
            let audit_done: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id=?1 AND plan_id=?2 AND kind='audit' AND json_extract(payload,'$.approved')=1)",
                params![fixture.conversation, plan],
                |row| row.get(0),
            )
            .unwrap();
            let replied: bool = db
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id=?1 AND plan_id=?2 AND kind='plan_report_replied')",
                params![fixture.conversation, plan],
                |row| row.get(0),
            )
            .unwrap();
            let completed: bool = db
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id=?1 AND kind='session_completed')",
                    [&fixture.conversation],
                    |row| row.get(0),
                )
                .unwrap();
            audit_done && replied && completed
        },
    );

    let launches_final = read_launches();
    let third_auditor = launches_final
        .iter()
        .rev()
        .find(|entry| entry["role"] == "auditor")
        .expect("third auditor launch");
    assert_eq!(
        third_auditor["resume"], "AUDIT-E2E-1",
        "repeated recovery must keep reusing AUDIT-E2E-1: {third_auditor}"
    );
    assert_eq!(role_count(&launches_final, "worker"), workers_before);
    assert_eq!(role_count(&launches_final, "reviewer"), reviewers_before);
    assert_eq!(task_snapshots(&fixture), snapshots_before);
    let audit_events: i64 = fixture
        .db()
        .query_row(
            "SELECT count(*) FROM events WHERE conversation_id=?1 AND plan_id=?2 AND kind='audit'",
            params![fixture.conversation, plan],
            |row| row.get(0),
        )
        .unwrap();
    let published_events: i64 = fixture
        .db()
        .query_row(
            "SELECT count(*) FROM events WHERE conversation_id=?1 AND plan_id=?2 AND kind='plan_report_published'",
            params![fixture.conversation, plan],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audit_events, 1, "must persist exactly one audit event");
    assert_eq!(
        published_events, 1,
        "must publish exactly one plan report handoff"
    );

    quit(tui, &mut fixture);
}
