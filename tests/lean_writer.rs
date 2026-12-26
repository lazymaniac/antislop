mod common;
mod support;
use antislop::{config::Config, lean::Core};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Orchestrator proposes one writing task; the worker writes hello.txt in its
/// cwd; the reviewer approves. Every call logs its cwd and arguments.
fn fake_clis(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let log = dir.join("calls.jsonl");
    let common = format!(
        r#"#!/usr/bin/env python3
import json, os, sys
prompt = sys.argv[-1]
with open({log:?}, "a") as f:
    f.write(json.dumps({{"bin": sys.argv[0].rsplit("/", 1)[-1], "cwd": os.getcwd(), "args": sys.argv[1:]}}) + "\n")
"#,
        log = log.to_string_lossy()
    );
    let codex = dir.join("codex");
    std::fs::write(
        &codex,
        common.clone()
            + r#"
plan = {"tasks": [{"id": "t1", "title": "Add greeting", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Create hello.txt",
    "change_kind": "code", "kind": "implementation", "open_decisions": ["Choose greeting format"], "reviewer": {"summary": "file content"}}]}
answer = "Plan.\n```plan\n" + json.dumps(plan) + "\n```" if "You are the planner" in prompt else "done"
print(json.dumps({"type": "thread.started", "thread_id": "orch"}))
print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": answer}}))
print(json.dumps({"type": "turn.completed", "usage": {}}))
"#,
    )
    .unwrap();
    let agy = dir.join("agy");
    std::fs::write(
        &agy,
        common
            + r#"
def cover(answer):
    import re
    ids = re.findall(r"^- ([A-Za-z0-9_.-]+): ", prompt, re.M)
    if "Provide `status`" not in prompt or not ids or "```verdict" not in answer:
        return answer
    head, body = answer.rsplit("```verdict", 1)
    data = json.loads(body.split("```")[0])
    data["coverage"] = {i: {"status": "ok", "note": "checked"} for i in ids}
    return head + "```verdict\n" + json.dumps(data) + "\n```"
REVIEW = ("independent plan reviewer", "Updated plan:", "Updated candidate revision:", "independent delivery auditor", "next plan:")
if any(marker in prompt for marker in REVIEW):
    session = "reviewer"
    answer = "```verdict\n{\"approved\": true, \"findings\": []}\n```"
elif "independent Code Reviewer" in prompt:
    session = "code-review"
    answer = "```verdict\n" + json.dumps({"approved": False, "findings": [
        {"severity": "medium", "issue": "greeting lacks a name", "where": "hello.txt:1"}]}) + "\n```"
elif "independent Task Reviewer" in prompt:
    session = "reviewer"
    answer = "```verdict\n" + json.dumps({"approved": "git diff" in prompt, "findings": []}) + "\n```"
elif any("Task id: " + g in prompt for g in ("code-quality", "review-testing", "security-performance-audit", "delivery")):
    session = "gate-worker"
    answer = "checks passed"
else:
    session = "worker"
    with open("hello.txt", "w") as f:
        f.write("from worker\n")
    answer = "wrote hello.txt"
answer = cover(answer)
print(json.dumps({"event": "init", "conversation_id": session}))
print(json.dumps({"event": "result", "result": {"conversation_id": session, "status": "SUCCESS", "response": answer, "usage": {}}}))
"#,
    )
    .unwrap();
    for script in [&codex, &agy] {
        support::install_task_protocol(script);
        support::install_task_options_protocol(script);
        std::fs::set_permissions(script, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        common::interactive(script);
    }
    (codex, agy)
}

/// Simulate a concurrent edit in the session integration worktree.
fn fake_clis_with_concurrent_edit(
    dir: &Path,
    _project: &Path,
) -> (std::path::PathBuf, std::path::PathBuf) {
    let (codex, agy) = fake_clis(dir);
    let script = std::fs::read_to_string(&agy).unwrap();
    let session_worktree = "session_worktree = next((os.linesep.join(block.splitlines()) for block in subprocess.check_output(['git', 'worktree', 'list', '--porcelain'], text=True).split(os.linesep * 2) if any(line.startswith('worktree ') and 'session-worktrees' in line for line in block.splitlines())), None)\nsession_dir = next((line.removeprefix('worktree ') for line in session_worktree.splitlines() if line.startswith('worktree ')), None) if session_worktree else None\n";
    let script = script.replace(
        "prompt = sys.argv[-1]",
        &format!("prompt = sys.argv[-1]\nimport subprocess\n{session_worktree}"),
    );
    let injection = format!(
        "session = \"worker\"\n    if not os.path.exists({marker:?}):\n        open({marker:?}, \"w\").close()\n        with open(os.path.join(session_dir, \"hello.txt\"), \"w\") as primary:\n            primary.write(\"user draft\\n\")",
        marker = dir.join("edited-once"),
    );
    let script = script.replace("elif \"independent Task Reviewer\" in prompt:", "elif \"independent Task Reviewer\" in prompt or \"Conflict-repair review:\" in prompt or \"account again\" in prompt:").replace("session = \"worker\"", &injection).replace(
        "answer = cover(answer)",
        "if \"Integration conflict repair.\" in prompt:\n    answer = \"```integration_question\\nuncommitted edits in hello.txt: keep the user draft or accept the worker greeting?\\n```\"\nanswer = cover(answer)",
    );
    std::fs::write(&agy, script).unwrap();
    (codex, agy)
}

fn config(codex: &Path, agy: &Path) -> Config {
    config_with(codex, agy, |text| text)
}

/// The same two fake CLIs, but the worker answers with the Python
/// expression `worker_answer` — used to probe the optional ```effect
/// block the worker may add to the very report it gives.
fn fake_clis_answered(dir: &Path, worker_answer: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let log = dir.join("calls.jsonl");
    let common = format!(
        r#"#!/usr/bin/env python3
import json, os, sys
prompt = sys.argv[-1]
with open({log:?}, "a") as f:
    f.write(json.dumps({{"bin": sys.argv[0].rsplit("/", 1)[-1], "cwd": os.getcwd(), "args": sys.argv[1:]}}) + "\n")
"#,
        log = log.to_string_lossy()
    );
    let codex = dir.join("codex");
    std::fs::write(
        &codex,
        common.clone()
            + r#"
plan = {"tasks": [{"id": "t1", "title": "Add greeting", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Create hello.txt",
    "change_kind": "code", "kind": "implementation", "open_decisions": ["Choose greeting format"], "reviewer": {"summary": "file content"}}]}
answer = "Plan.\n```plan\n" + json.dumps(plan) + "\n```" if "You are the planner" in prompt else "done"
print(json.dumps({"type": "thread.started", "thread_id": "orch"}))
print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": answer}}))
print(json.dumps({"type": "turn.completed", "usage": {}}))
"#,
    )
    .unwrap();
    let agy = dir.join("agy");
    std::fs::write(
        &agy,
        common
            + format!(
                r#"
def cover(answer):
    import re
    ids = re.findall(r"^- ([A-Za-z0-9_.-]+): ", prompt, re.M)
    if "Provide `status`" not in prompt or not ids or "```verdict" not in answer:
        return answer
    head, body = answer.rsplit("```verdict", 1)
    data = json.loads(body.split("```")[0])
    data["coverage"] = {{i: {{"status": "ok", "note": "checked"}} for i in ids}}
    return head + "```verdict\n" + json.dumps(data) + "\n```"
REVIEW = ("independent plan reviewer", "Updated plan:", "Updated candidate revision:", "independent delivery auditor", "next plan:")
if any(marker in prompt for marker in REVIEW):
    session = "reviewer"
    answer = "```verdict\n{{\"approved\": true, \"findings\": []}}\n```"
elif "independent Code Reviewer" in prompt:
    session = "code-review"
    answer = "```verdict\n" + json.dumps({{"approved": False, "findings": [
        {{"severity": "medium", "issue": "greeting lacks a name", "where": "hello.txt:1"}}]}}) + "\n```"
elif "independent Task Reviewer" in prompt:
    session = "reviewer"
    answer = "```verdict\n" + json.dumps({{"approved": "git diff" in prompt, "findings": []}}) + "\n```"
elif any("Task id: " + g in prompt for g in ("code-quality", "review-testing", "security-performance-audit", "delivery")):
    session = "gate-worker"
    answer = "checks passed"
else:
    session = "worker"
    with open("hello.txt", "w") as f:
        f.write("from worker\n")
    answer = {worker_answer}
answer = cover(answer)
print(json.dumps({{"event": "init", "conversation_id": session}}))
print(json.dumps({{"event": "result", "result": {{"conversation_id": session, "status": "SUCCESS", "response": answer, "usage": {{}}}}}}))
"#
            )
            .as_str(),
    )
    .unwrap();
    for script in [&codex, &agy] {
        support::install_task_protocol(script);
        support::install_task_options_protocol(script);
        std::fs::set_permissions(script, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        common::interactive(script);
    }
    (codex, agy)
}

/// Provider configuration for writer lifecycle fixtures. Rigor selects the pipeline.
fn config_with(codex: &Path, agy: &Path, change: impl Fn(String) -> String) -> Config {
    let text = common::fixture_config_toml(codex, Some(agy))
        .replace("local_commits = true", "local_commits = false");
    Config::from_toml(&change(text)).unwrap()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn project(dir: &Path) -> std::path::PathBuf {
    let project = dir.join("project");
    std::fs::create_dir(&project).unwrap();
    git(&project, &["init", "--quiet", "-b", "main"]);
    std::fs::write(project.join("README"), "readme\n").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "--quiet", "-m", "base"]);
    // A sibling directory no writer may be given.
    std::fs::create_dir_all(dir.join("shared")).unwrap();
    project.canonicalize().unwrap()
}

fn run_plan(core: &std::sync::Arc<Core>, project: &Path) -> String {
    run_plan_with_team(core, project, antislop::lean::tasks::Team::SmallChange)
}

/// Runs the plan and returns the session's checkout too. It and the task
/// branches stay in place after the session is finished.
fn run_plan_keeping_checkout(
    core: &std::sync::Arc<Core>,
    project: &Path,
) -> (String, std::path::PathBuf) {
    core.keep_finished_sessions();
    let conversation = run_plan(core, project);
    let session = support::session_worktree(core, project, &conversation);
    (conversation, session)
}

fn run_plan_with_team(
    core: &std::sync::Arc<Core>,
    project: &Path,
    team: antislop::lean::tasks::Team,
) -> String {
    let conversation = support::fixture_conversation_with_requirements(
        core,
        project,
        "Add a greeting by creating hello.txt.",
    )
    .unwrap();
    support::select_fixture_team(&project.join(".antislop"), &conversation.id, team);
    core.send(&conversation.id, "add a greeting").unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    let plan = loop {
        if let Some(task) = core.store.latest_plan(&conversation.id).unwrap().first()
            && task.status == "proposed"
            && core
                .store
                .plan_review_approved(&conversation.id, &task.plan_id)
                .unwrap()
        {
            break task.plan_id.clone();
        }
        if Instant::now() >= deadline {
            let events = core
                .store
                .events_since(&conversation.id, 0, 10_000)
                .unwrap();
            let tail: Vec<_> = events
                .iter()
                .rev()
                .take(12)
                .map(|event| format!("{} {}", event.kind, event.payload))
                .collect();
            let calls = project
                .parent()
                .map(|parent| parent.join("calls.jsonl"))
                .filter(|path| path.is_file())
                .and_then(|path| std::fs::read_to_string(path).ok())
                .unwrap_or_default();
            panic!(
                "reviewed plan was not proposed; latest events: {tail:#?}; fake CLI calls: {calls}"
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    core.resume_plan(&conversation.id, &plan).unwrap();
    wait_idle(core, &conversation.id);
    wait_idle(core, &conversation.id);
    conversation.id
}

fn original_tasks(core: &Core, conversation: &str) -> Vec<antislop::lean::store::Task> {
    core.store
        .latest_plan(conversation)
        .unwrap()
        .into_iter()
        .filter(|task| task.spec["kind"] != "options" && task.spec["quality_gate"] != true)
        .collect()
}

/// Retries work refused while the finished session removes its checkouts.
fn after_cleanup<T>(mut work: impl FnMut() -> antislop::Result<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        match work() {
            Err(error)
                if error.to_string().contains("finalizing its result")
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(20));
            }
            result => return result.unwrap(),
        }
    }
}

fn wait_idle(core: &Core, conversation: &str) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while !core.is_idle(conversation) {
        if Instant::now() >= deadline {
            let plan = core.store.latest_plan(conversation).unwrap_or_default();
            let state: Vec<_> = plan
                .iter()
                .map(|task| format!("{} {}", task.spec["id"], task.status))
                .collect();
            let events = core.store.events_since(conversation, 0, 4000).unwrap();
            let tail: Vec<_> = events
                .iter()
                .rev()
                .take(8)
                .map(|e| {
                    format!(
                        "{} {}",
                        e.kind,
                        e.payload.to_string().chars().take(200).collect::<String>()
                    )
                })
                .collect();
            panic!("conversation never went idle; tasks {state:?}; last events {tail:#?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

static FAILURE_DIAGNOSTIC_ID: AtomicU64 = AtomicU64::new(0);

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

// The harness sets ANTISLOP_TEST_RUNTIME_DIR to retain snapshots outside the
// checkout and ANTISLOP_TEST_COMMAND to record the exact invocation. Without
// the runtime variable, failed assertions still resume normally but are not persisted.
/// Persist the useful state of a failed writer assertion before its TempDir is
/// dropped, then resume the original panic even if collecting diagnostics fails.
fn with_failure_diagnostics<T>(
    core: &Core,
    conversation: &str,
    project: &Path,
    fixture: &Path,
    assertion: impl FnOnce() -> T,
) -> T {
    let runtime = std::env::var_os("ANTISLOP_TEST_RUNTIME_DIR").map(std::path::PathBuf::from);
    with_failure_diagnostics_at(
        core,
        conversation,
        project,
        fixture,
        runtime.as_deref(),
        assertion,
    )
}

fn with_failure_diagnostics_at<T>(
    core: &Core,
    conversation: &str,
    project: &Path,
    fixture: &Path,
    runtime: Option<&Path>,
    assertion: impl FnOnce() -> T,
) -> T {
    match catch_unwind(AssertUnwindSafe(assertion)) {
        Ok(value) => value,
        Err(original) => {
            if let Some(runtime) = runtime {
                let _ = write_failure_diagnostics(
                    core,
                    conversation,
                    project,
                    fixture,
                    runtime,
                    &original,
                );
            }
            resume_unwind(original)
        }
    }
}

fn write_failure_diagnostics(
    core: &Core,
    conversation: &str,
    project: &Path,
    fixture: &Path,
    runtime: &Path,
    original: &Box<dyn std::any::Any + Send>,
) -> std::io::Result<()> {
    let id = FAILURE_DIAGNOSTIC_ID.fetch_add(1, Ordering::Relaxed);
    let run = runtime.join(format!(
        "lean-writer-failure-{}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        id
    ));
    std::fs::create_dir_all(&run)?;

    let (tasks, task_read_error) = match core.store.latest_plan(conversation) {
        Ok(tasks) => (tasks, None),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };
    let task_statuses: Vec<_> = tasks
        .iter()
        .map(|task| {
            serde_json::json!({
                "id": task.spec["id"], "status": task.status, "round": task.round,
                "result_present": task.result.is_some(), "base_present": task.base.is_some(),
                "report": task.report.as_deref().map(|text| text.chars().take(500).collect::<String>()),
                "feedback": task.feedback,
            })
        })
        .collect();
    let (events, event_read_error) = match core.store.events_since(conversation, 0, 10_000) {
        Ok(events) => (events, None),
        Err(error) => (Vec::new(), Some(error.to_string())),
    };
    let chronology: Vec<_> = events
        .iter()
        .filter(|event| event.kind == "task" || event.kind.contains("scheduler"))
        .rev()
        .take(200)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .map(|event| {
            serde_json::json!({
                "seq": event.seq, "kind": event.kind, "payload": event.payload,
            })
        })
        .collect();
    let calls_path = fixture.join("calls.jsonl");
    let calls_log = std::fs::read_to_string(&calls_path);
    let calls_read_error = calls_log.as_ref().err().map(ToString::to_string);
    let checkouts: Vec<_> = calls_log
        .as_deref()
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|call| call["cwd"].as_str().map(str::to_owned))
        .filter(|cwd| cwd.contains("worktree"))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(|cwd| serde_json::json!({"path": cwd, "exists": Path::new(&cwd).exists()}))
        .collect();
    let panic_text = original
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| original.downcast_ref::<&str>().copied())
        .unwrap_or("non-string panic payload");
    let source_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/lean_writer.rs");
    let (source_file_sha256, source_file_read_error) = match std::fs::read(&source_path) {
        Ok(source) => (Some(sha256_hex(&source)), None),
        Err(error) => (None, Some(error.to_string())),
    };
    let source_diff = Command::new("git")
        .args(["-C"])
        .arg(env!("CARGO_MANIFEST_DIR"))
        .args(["diff", "--binary", "HEAD", "--", "tests/lean_writer.rs"])
        .output();
    let (source_diff_sha256, source_diff_error) = match source_diff {
        Ok(output) if output.status.success() => (Some(sha256_hex(&output.stdout)), None),
        Ok(output) => (
            None,
            Some(format!("git diff exited with {}", output.status)),
        ),
        Err(error) => (None, Some(error.to_string())),
    };
    let source_head = Command::new("git")
        .args(["-C"])
        .arg(env!("CARGO_MANIFEST_DIR"))
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
    let source_changes = Command::new("git")
        .args(["-C"])
        .arg(env!("CARGO_MANIFEST_DIR"))
        .args(["status", "--short", "--", "tests/lean_writer.rs"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
    let fixture_head = Command::new("git")
        .args(["-C"])
        .arg(project)
        .args(["rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
    let metadata = serde_json::json!({
        "command": std::env::var("ANTISLOP_TEST_COMMAND").ok(),
        "test_args": std::env::args().collect::<Vec<_>>(),
        "source_head": source_head,
        "source_changes": source_changes,
        "source_file": source_path,
        "source_file_sha256": source_file_sha256,
        "source_file_read_error": source_file_read_error,
        "source_diff_sha256": source_diff_sha256,
        "source_diff_error": source_diff_error,
        "fixture_head": fixture_head,
        "conversation": conversation,
        "failure": panic_text,
        "task_statuses": task_statuses,
        "task_read_error": task_read_error,
        "event_chronology": chronology,
        "event_read_error": event_read_error,
        "checkouts": checkouts,
        "calls_read_error": calls_read_error,
        "scheduler_idle": core.is_idle(conversation),
    });
    std::fs::write(
        run.join("diagnostics.json"),
        serde_json::to_vec_pretty(&metadata)?,
    )?;
    if let Ok(log) = std::fs::read(&calls_path) {
        std::fs::write(run.join("calls.jsonl"), log)?;
    }
    Ok(())
}

#[test]
fn required_gates_join_plans_that_write() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis(dir.path());
    let config = config_with(&codex, &agy, |text| text);
    let core = Core::open(&project.join(".antislop"), config).unwrap();
    let conversation = support::fixture_conversation(&core, &project).unwrap();
    core.send(&conversation.id, "add a greeting").unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    while core.store.latest_plan(&conversation.id).unwrap().is_empty() {
        assert!(
            Instant::now() < deadline,
            "generated graph was not persisted"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    core.cancel(&conversation.id);
    wait_idle(&core, &conversation.id);
    let plan = core.store.latest_plan(&conversation.id).unwrap();
    let kinds: Vec<String> = plan
        .iter()
        .map(|task| task.spec["kind"].as_str().unwrap().to_owned())
        .collect();
    for writer in plan
        .iter()
        .filter(|task| task.spec["change_kind"] == "code" && task.spec["quality_gate"] != true)
    {
        let dependencies = writer.spec["depends_on"].as_array().unwrap();
        assert!(plan.iter().any(|task| task.spec["kind"] == "options"
            && task.spec["change_kind"] == "none"
            && dependencies.contains(&task.spec["id"])));
    }
    for gate in plan.iter().filter(|task| task.spec["quality_gate"] == true) {
        assert!(
            plan.iter()
                .all(|task| task.spec["options_for"] != gate.spec["id"])
        );
        assert!(
            gate.spec["depends_on"]
                .as_array()
                .unwrap()
                .iter()
                .all(|id| {
                    plan.iter()
                        .all(|task| task.spec["id"] != *id || task.spec["kind"] != "options")
                })
        );
    }
    let plan: Vec<_> = plan
        .iter()
        .filter(|task| task.spec["kind"] != "options" && task.spec["kind"] != "delivery")
        .collect();
    let kinds: Vec<_> = kinds
        .iter()
        .filter(|kind| *kind != "options" && *kind != "delivery")
        .collect();
    assert_eq!(plan.len(), 4, "{kinds:?}");
    let writer = plan[0].spec["id"].clone();
    for gate in &plan[1..] {
        // The security and performance audit only reads.
        let audit = gate.spec["kind"].as_str() == Some("security_performance");
        assert_eq!(gate.spec["change_kind"] != "none", !audit);
        assert!(
            gate.spec["depends_on"]
                .as_array()
                .unwrap()
                .contains(&writer),
            "{:?}",
            gate.spec
        );
    }
    assert_eq!(
        kinds[1..],
        ["code_quality", "testing", "security_performance"]
    );
}

/// Smoke test of the whole default pipeline: a user message becomes a plan with
/// options and every required gate, and each task finishes approved. A session
/// that stalls on any gate fails here instead of in a live run.
#[test]
fn the_default_pipeline_finishes_every_task_of_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis(dir.path());
    // Read-only audits have no diff to inspect; this reviewer simply approves.
    let script = std::fs::read_to_string(&agy).unwrap();
    std::fs::write(&agy, script.replace("\"git diff\" in prompt", "True")).unwrap();
    let config = config_with(&codex, &agy, |text| text);
    let core = Core::open(&project.join(".antislop"), config).unwrap();
    let conversation = run_plan_with_team(&core, &project, antislop::lean::tasks::Team::Feature);

    let plan = core.store.latest_plan(&conversation).unwrap();
    assert!(plan.len() >= 5, "options and gates join the plan");
    let unfinished: Vec<_> = plan
        .iter()
        .filter(|task| task.status != "approved")
        .map(|task| {
            (
                task.spec["id"].clone(),
                task.status.clone(),
                task.report.clone(),
                task.feedback.clone(),
            )
        })
        .collect();
    with_failure_diagnostics(&core, &conversation, &project, dir.path(), || {
        assert!(
            unfinished.is_empty(),
            "tasks left unfinished: {unfinished:?}"
        );
    });
    assert!(core.is_idle(&conversation));
    common::wait_until("session result is durably finalized", || {
        core.store
            .events_since(&conversation, 0, 10_000)
            .unwrap()
            .iter()
            .any(|event| event.kind == "session_completed")
    });
    // Completion may already have released the linked checkout; the result
    // remains on the durable session branch.
    let branch = support::session_branch(&core, &conversation);
    assert_eq!(
        git(&project, &["show", &format!("{branch}:hello.txt")]),
        "from worker"
    );
}

#[test]
fn writer_failure_diagnostics_survive_fixture_cleanup_and_preserve_panics() {
    let runtime = std::env::var_os("ANTISLOP_TEST_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("antislop-lean-writer-test-evidence"));
    std::fs::create_dir_all(&runtime).unwrap();
    let run_prefix = format!("lean-writer-failure-{}-", std::process::id());
    let before: std::collections::BTreeSet<_> = std::fs::read_dir(&runtime)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    {
        let dir = tempfile::tempdir().unwrap();
        let project = project(dir.path());
        let (codex, agy) = fake_clis(dir.path());
        let started = dir.path().join("writer-started");
        let release = dir.path().join("release-writer");
        let agy_script = std::fs::read_to_string(&agy).unwrap();
        let worker_gate = format!(
            "session = \"worker\"\n    if \"Task id: t1\" in prompt:\n        import time\n        open({started:?}, \"w\").close()\n        deadline = time.monotonic() + 120\n        while not os.path.exists({release:?}):\n            if time.monotonic() > deadline:\n                raise RuntimeError(\"test did not release writer barrier\")\n            time.sleep(0.01)",
            started = started,
            release = release,
        );
        std::fs::write(
            &agy,
            agy_script
                .replace("\"git diff\" in prompt", "True")
                .replace("session = \"worker\"", &worker_gate),
        )
        .unwrap();
        let codex_script = std::fs::read_to_string(&codex).unwrap();
        let start = codex_script.find("plan = {\"tasks\": [").unwrap();
        let end = start + codex_script[start..].find("\nanswer = ").unwrap();
        let two_task_plan = r#"plan = {"tasks": [
    {"id": "t1", "title": "Add greeting", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Create hello.txt",
     "change_kind": "code", "kind": "implementation"},
    {"id": "t2", "title": "Check greeting", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Check the greeting",
     "change_kind": "none", "kind": "analysis", "depends_on": ["t1"]}] }"#;
        std::fs::write(
            &codex,
            format!(
                "{}{}{}",
                &codex_script[..start],
                two_task_plan,
                &codex_script[end..]
            ),
        )
        .unwrap();
        let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
        let conversation = support::fixture_conversation(&core, &project).unwrap();
        support::select_fixture_team(
            &project.join(".antislop"),
            &conversation.id,
            antislop::lean::tasks::Team::NoQualityGates,
        );
        core.send(&conversation.id, "add a greeting").unwrap();
        let deadline = Instant::now() + Duration::from_secs(120);
        let plan_id = loop {
            if let Some(task) = core.store.latest_plan(&conversation.id).unwrap().first()
                && task.status == "proposed"
                && core
                    .store
                    .plan_review_approved(&conversation.id, &task.plan_id)
                    .unwrap()
            {
                break task.plan_id.clone();
            }
            assert!(Instant::now() < deadline, "reviewed plan was not proposed");
            std::thread::sleep(Duration::from_millis(20));
        };
        core.resume_plan(&conversation.id, &plan_id).unwrap();
        while !started.exists() {
            assert!(
                Instant::now() < deadline,
                "writer did not reach its barrier"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let plan = core.store.plan(&plan_id).unwrap();
        let writer = plan.iter().find(|task| task.spec["id"] == "t1").unwrap();
        let dependent = plan.iter().find(|task| task.spec["id"] == "t2").unwrap();
        let checkout = std::fs::read_to_string(dir.path().join("calls.jsonl"))
            .unwrap()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .find(|call| call["args"].to_string().contains("Task id: t1"))
            .unwrap()["cwd"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(writer.status, "working");
        assert_eq!(dependent.status, "queued");
        assert!(writer.result.is_none());
        assert!(Path::new(&checkout).exists());
        let unfinished = catch_unwind(AssertUnwindSafe(|| {
            with_failure_diagnostics_at(
                &core,
                &conversation.id,
                &project,
                dir.path(),
                Some(&runtime),
                || {
                    assert!(
                        plan.iter().all(|task| task.status == "approved"),
                        "tasks left unfinished"
                    )
                },
            )
        }))
        .expect_err("unfinished tasks must retain their assertion failure");
        assert_eq!(
            unfinished.downcast_ref::<&str>().copied(),
            Some("tasks left unfinished")
        );

        let missing_result = catch_unwind(AssertUnwindSafe(|| {
            with_failure_diagnostics_at(
                &core,
                &conversation.id,
                &project,
                dir.path(),
                Some(&runtime),
                || {
                    core.task(&plan_id, "t1")
                        .unwrap()
                        .result
                        .unwrap_or_else(|| {
                            panic!("writer has no result commit: status={}", writer.status)
                        })
                },
            )
        }))
        .expect_err("missing result must retain its panic");
        assert!(
            missing_result
                .downcast_ref::<String>()
                .is_some_and(|text| text.starts_with("writer has no result commit: status="))
        );

        let unwritable = dir.path().join("not-a-directory");
        std::fs::write(&unwritable, "file").unwrap();
        let original = catch_unwind(AssertUnwindSafe(|| {
            with_failure_diagnostics_at(
                &core,
                &conversation.id,
                &project,
                dir.path(),
                Some(&unwritable),
                || panic!("original assertion marker"),
            )
        }))
        .expect_err("the original assertion must still panic when evidence cannot be written");
        assert_eq!(
            original.downcast_ref::<&str>().copied(),
            Some("original assertion marker")
        );
        std::fs::write(&release, "release").unwrap();
        wait_idle(&core, &conversation.id);
    }

    let runs: Vec<_> = std::fs::read_dir(&runtime)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with(&run_prefix) && !before.contains(&name)
        })
        .collect();
    assert_eq!(
        runs.len(),
        2,
        "expected both failure snapshots to survive cleanup"
    );
    let snapshots: Vec<Value> = runs
        .iter()
        .map(|entry| {
            let snapshot: Value = serde_json::from_slice(
                &std::fs::read(entry.path().join("diagnostics.json")).unwrap(),
            )
            .unwrap();
            assert!(entry.path().join("calls.jsonl").is_file());
            assert!(snapshot["source_head"].is_string());
            assert_eq!(snapshot["source_file_sha256"].as_str().unwrap().len(), 64);
            assert_eq!(snapshot["source_diff_sha256"].as_str().unwrap().len(), 64);
            assert!(!snapshot["task_statuses"].as_array().unwrap().is_empty());
            snapshot
        })
        .collect();
    let source_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/lean_writer.rs");
    let expected_source_hash = sha256_hex(&std::fs::read(&source_path).unwrap());
    let expected_source_diff = Command::new("git")
        .args(["-C"])
        .arg(env!("CARGO_MANIFEST_DIR"))
        .args(["diff", "--binary", "HEAD", "--", "tests/lean_writer.rs"])
        .output()
        .unwrap();
    assert!(expected_source_diff.status.success());
    let expected_diff_hash = sha256_hex(&expected_source_diff.stdout);
    for snapshot in &snapshots {
        assert_eq!(snapshot["source_file_sha256"], expected_source_hash);
        assert_eq!(snapshot["source_diff_sha256"], expected_diff_hash);
        assert_eq!(
            snapshot["source_file"],
            source_path.to_string_lossy().as_ref()
        );
    }
    assert!(snapshots.iter().any(|snapshot| {
        snapshot["failure"] == "tasks left unfinished"
            && snapshot["task_statuses"]
                .as_array()
                .unwrap()
                .iter()
                .any(|task| task["status"] == "working")
            && snapshot["task_statuses"]
                .as_array()
                .unwrap()
                .iter()
                .any(|task| task["status"] == "queued")
            && snapshot["checkouts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|checkout| checkout["exists"] == true)
            && snapshot["scheduler_idle"] == false
            && snapshot["event_chronology"]
                .as_array()
                .unwrap()
                .iter()
                .any(|event| {
                    event["payload"]["id"] == "t2" && event["payload"]["status"] == "queued"
                })
    }));
    assert!(snapshots.iter().any(|snapshot| {
        snapshot["failure"]
            .as_str()
            .is_some_and(|text| text.starts_with("writer has no result commit"))
            && snapshot["task_statuses"]
                .as_array()
                .unwrap()
                .iter()
                .any(|task| task["result_present"] == false && task["status"] == "working")
    }));
}

#[test]
fn writer_completion_updates_dependents_before_releasing_its_checkout() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis(dir.path());
    let started = dir.path().join("writer-started");
    let release = dir.path().join("release-writer");
    let script = std::fs::read_to_string(&agy).unwrap();
    let worker_gate = format!(
        "session = \"worker\"\n    if \"Task id: t1\" in prompt:\n        import time\n        open({started:?}, \"w\").close()\n        deadline = time.monotonic() + 120\n        while not os.path.exists({release:?}):\n            if time.monotonic() > deadline:\n                raise RuntimeError(\"test did not release writer barrier\")\n            time.sleep(0.01)",
        started = started,
        release = release,
    );
    std::fs::write(&agy, script.replace("session = \"worker\"", &worker_gate)).unwrap();
    let codex_script = std::fs::read_to_string(&codex).unwrap();
    let start = codex_script.find("plan = {\"tasks\": [").unwrap();
    let end = start + codex_script[start..].find("\nanswer = ").unwrap();
    let plan = r#"plan = {"tasks": [
    {"id": "t1", "title": "Add greeting", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Create hello.txt",
     "change_kind": "code", "kind": "implementation"},
    {"id": "t2", "title": "Check greeting", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Check the greeting",
     "change_kind": "none", "kind": "analysis", "depends_on": ["t1"]}] }"#;
    std::fs::write(
        &codex,
        format!("{}{}{}", &codex_script[..start], plan, &codex_script[end..]),
    )
    .unwrap();
    let config = config(&codex, &agy);

    let core = Core::open(&project.join(".antislop"), config).unwrap();
    let conversation = support::fixture_conversation(&core, &project).unwrap();
    support::select_fixture_team(
        &project.join(".antislop"),
        &conversation.id,
        antislop::lean::tasks::Team::NoQualityGates,
    );
    core.send(&conversation.id, "add a greeting").unwrap();

    let deadline = Instant::now() + Duration::from_secs(120);
    let plan_id = loop {
        if let Some(task) = core.store.latest_plan(&conversation.id).unwrap().first()
            && task.status == "proposed"
            && core
                .store
                .plan_review_approved(&conversation.id, &task.plan_id)
                .unwrap()
        {
            break task.plan_id.clone();
        }
        assert!(Instant::now() < deadline, "reviewed plan was not proposed");
        std::thread::sleep(Duration::from_millis(20));
    };
    core.resume_plan(&conversation.id, &plan_id).unwrap();
    while !started.exists() {
        assert!(
            Instant::now() < deadline,
            "writer did not reach its barrier"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    let held = core.store.plan(&plan_id).unwrap();
    let writer = held.iter().find(|task| task.spec["id"] == "t1").unwrap();
    let dependents: Vec<_> = held
        .iter()
        .filter(|task| {
            task.spec["integration_batch"] != true
                && task.spec["depends_on"]
                    .as_array()
                    .is_some_and(|ids| ids.iter().any(|id| id == "t1"))
        })
        .collect();
    let checkout = std::fs::read_to_string(dir.path().join("calls.jsonl"))
        .unwrap()
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|call| call["args"].to_string().contains("You are a worker"))
        .unwrap()["cwd"]
        .as_str()
        .unwrap()
        .to_owned();
    let held_trace = format!(
        "writer={} report={:?}; dependents={:?}; checkout={} exists={}",
        writer.status,
        writer.report,
        dependents
            .iter()
            .map(|task| (task.spec["id"].clone(), task.status.as_str()))
            .collect::<Vec<_>>(),
        checkout,
        Path::new(&checkout).exists(),
    );
    assert_eq!(writer.status, "working", "{held_trace}");
    assert!(
        !writer
            .report
            .as_deref()
            .is_some_and(|report| report.contains("wrote hello.txt")),
        "{held_trace}"
    );
    assert!(!dependents.is_empty(), "{held_trace}");
    assert_eq!(dependents.len(), 1, "{held_trace}");
    assert!(
        dependents.iter().all(|task| task.status == "queued"),
        "{held_trace}"
    );
    assert!(
        Path::new(&checkout).exists(),
        "writer checkout disappeared while the CLI held its barrier: {held_trace}"
    );

    eprintln!("controlled writer lifecycle: held {held_trace}");
    std::fs::write(&release, "release").unwrap();
    let handoff_deadline = Instant::now() + Duration::from_secs(120);
    let (writer_events, writer_approved_seq, dependent_working_seq) = loop {
        let events = core
            .store
            .events_since(&conversation.id, 0, 10_000)
            .unwrap();
        let writer_events: Vec<_> = events
            .iter()
            .filter(|event| event.kind == "task" && event.payload["id"] == "t1")
            .map(|event| (event.seq, event.payload["status"].clone()))
            .collect();
        let writer_approved_seq = writer_events
            .iter()
            .find_map(|(seq, status)| (status == "approved").then_some(*seq));
        let dependent_working_seq = events.iter().find_map(|event| {
            (event.kind == "task"
                && event.payload["id"] == "t2"
                && event.payload["status"] == "working")
                .then_some(event.seq)
        });
        if let (Some(approved_seq), Some(working_seq)) =
            (writer_approved_seq, dependent_working_seq)
        {
            break (writer_events, approved_seq, working_seq);
        }
        assert!(
            Instant::now() < handoff_deadline,
            "writer/dependency transition did not complete: {writer_events:?}; events={:?}",
            events
                .iter()
                .rev()
                .take(8)
                .map(|event| (&event.kind, &event.payload))
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    let released_deadline = Instant::now() + Duration::from_secs(120);
    while Path::new(&checkout).exists() && Instant::now() < released_deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let writer = core.task(&plan_id, "t1").unwrap();
    let dependent = core.task(&plan_id, "t2").unwrap();
    eprintln!(
        "controlled writer lifecycle: writer={} result={:?} writer_events={writer_events:?} approval_seq={writer_approved_seq} dependent={} working_seq={dependent_working_seq} checkout_exists={}",
        writer.status,
        writer.result,
        dependent.status,
        Path::new(&checkout).exists(),
    );
    assert_eq!(writer.status, "approved", "{writer_events:?}");
    assert!(writer.result.is_some(), "{writer_events:?}");
    assert!(
        writer_approved_seq < dependent_working_seq,
        "dependent activated before writer approval: approval seq={writer_approved_seq}, dependent working seq={dependent_working_seq}, writer events={writer_events:?}"
    );
    assert!(
        !Path::new(&checkout).exists(),
        "writer checkout remained after scheduler completion"
    );
    core.cancel(&conversation.id);
    wait_idle(&core, &conversation.id);
}

#[test]
fn an_approved_writer_lands_in_the_project_without_a_commit() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let base = git(&project, &["rev-parse", "HEAD"]);
    let (codex, agy) = fake_clis(dir.path());
    let script = std::fs::read_to_string(&agy)
        .unwrap()
        .replace(
            "session = \"worker\"",
            "session = \"worker\"\n    os.makedirs(\".antislop\", exist_ok=True)\n    with open(\".antislop/worker-cache\", \"w\") as cache:\n        cache.write(\"prepared environment\")",
        )
        .replace(
            "session = \"reviewer\"",
            "session = \"reviewer\"\n    if \"(id: t1)\" in prompt:\n        assert open(\".antislop/worker-cache\").read() == \"prepared environment\"",
        );
    std::fs::write(&agy, script).unwrap();
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let (conversation, session) = run_plan_keeping_checkout(&core, &project);

    let task = &original_tasks(&core, &conversation)[0];
    assert_eq!(task.status, "approved", "{:?}", task.report);
    assert_eq!(task.verdict.as_ref().unwrap()["approved"], true);
    assert!(task.report.as_deref().unwrap().contains("not committed"));
    // local_commits = false in the example configuration: applied, not committed.
    assert_eq!(git(&project, &["rev-parse", "HEAD"]), base);
    assert_eq!(git(&project, &["status", "--porcelain"]), "");
    assert_eq!(git(&session, &["status", "--porcelain"]), "?? hello.txt");
    assert_eq!(
        std::fs::read_to_string(session.join("hello.txt")).unwrap(),
        "from worker\n"
    );
    assert!(!git(&project, &["worktree", "list"]).contains("-review-g"));

    let calls: Vec<Value> = std::fs::read_to_string(dir.path().join("calls.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let reviewer = |call: &&Value| {
        let args = call["args"].to_string();
        args.contains("independent plan reviewer") || args.contains("independent delivery auditor")
    };
    // Plan review reads the original project; final audit reads the integrated result.
    let reviews: Vec<_> = calls.iter().filter(reviewer).collect();
    assert_eq!(reviews.len(), 2);
    for call in reviews {
        let expected = if call["args"]
            .to_string()
            .contains("independent delivery auditor")
        {
            &session
        } else {
            &project
        };
        assert_eq!(call["cwd"], expected.to_str().unwrap());
    }
    let agents: Vec<_> = calls
        .iter()
        .filter(|call| {
            let args = call["args"].to_string();
            call["bin"] == "agy"
                && !reviewer(call)
                && (args.contains("Task id: t1\\n") || args.contains("(id: t1)"))
        })
        .collect();
    assert_eq!(agents.len(), 2);
    let worktree = agents[0]["cwd"].as_str().unwrap();
    assert!(worktree.contains("/.antislop/worktrees/"), "{worktree}");
    assert_eq!(
        agents[1]["cwd"], agents[0]["cwd"],
        "reviewer uses the worker worktree"
    );
    let worker_args = agents[0]["args"].to_string();
    assert!(
        worker_args.contains("--disable-slash-commands")
            && !worker_args.contains("accept-edits")
            && !worker_args.contains("--dangerously-skip-permissions")
            && !worker_args.contains("--sandbox")
    );
    // A writer is never given a directory to write outside the project.
    let shared = dir.path().join("shared").canonicalize().unwrap();
    let shared = shared.to_str().unwrap();
    assert!(!worker_args.contains(shared), "{worker_args}");
    // Finished sessions are cleaned up every second; this one is kept.
    std::thread::sleep(Duration::from_millis(1500));
    assert!(session.exists(), "the kept checkout was removed");
}

#[test]
fn a_conflict_returns_to_the_writer_and_the_repair_is_reviewed_before_landing() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis_with_concurrent_edit(dir.path(), &project);
    let script = std::fs::read_to_string(&agy).unwrap().replace(
        "answer = \"```integration_question\\nuncommitted edits in hello.txt: keep the user draft or accept the worker greeting?\\n```\"",
        "with open(\"hello.txt\", \"w\") as repaired:\n        repaired.write(\"user draft\\nfrom worker\\n\")\n    answer = \"Preserved the user draft and added the worker greeting.\"",
    ).replace("elif \"independent Task Reviewer\" in prompt:", "elif \"independent Task Reviewer\" in prompt or \"Conflict-repair review:\" in prompt or \"account again\" in prompt:");
    let script = script.replace(
        "primary.write(\"user draft\\n\")",
        &format!("primary.write(\"user draft\\n\")\n        with open({:?}, \"w\") as unrelated:\n            unrelated.write(\"concurrent README\\n\")", project.join("README")),
    ).replace(
        "session = \"reviewer\"",
        "session = \"reviewer\"\n    if \"independent plan reviewer\" not in prompt and \"independent delivery auditor\" not in prompt:\n        assert open(os.path.join(session_dir, \"hello.txt\")).read() == \"user draft\\n\", \"unreviewed repair touched session tree\"",
    );
    std::fs::write(&agy, script).unwrap();
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let (conversation, session) = run_plan_keeping_checkout(&core, &project);
    let task = original_tasks(&core, &conversation)[0].clone();
    assert_eq!(task.status, "approved", "{:?}", task.report);
    assert_eq!(task.round, 2, "a fresh reviewer round checks the repair");
    assert_eq!(
        std::fs::read_to_string(session.join("hello.txt")).unwrap(),
        "user draft\nfrom worker\n"
    );
    assert!(!project.join("hello.txt").exists());
    assert_eq!(
        std::fs::read_to_string(project.join("README")).unwrap(),
        "concurrent README\n"
    );
    assert_eq!(
        core.diff(&conversation, &task.plan_id, "t1").unwrap()["files"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "stale unrelated worktree files are not part of the repaired delta"
    );
    let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
    assert!(calls.contains("Integration conflict repair."));
    assert!(calls.contains("Conflict-repair review"));
    assert!(calls.contains("end with `wait_for_answer`"));
    let logged: Vec<Value> = calls
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let repair = logged
        .iter()
        .filter_map(|call| call["args"].as_array()?.last()?.as_str())
        .find(|prompt| prompt.contains("Integration conflict repair."))
        .unwrap();
    for required in [
        "Round handoff",
        "Create hello.txt",
        "read_dependency_result",
        "C1: The task goal is verified",
        "hello.txt",
        "README",
        "Protected uncommitted paths in the primary working tree",
        "never edit the primary working tree",
    ] {
        assert!(
            repair.contains(required),
            "missing {required} from integration handoff: {repair}"
        );
    }
    let review = logged
        .iter()
        .filter_map(|call| call["args"].as_array()?.last()?.as_str())
        .find(|prompt| prompt.contains("Conflict-repair review"))
        .unwrap();
    assert!(review.contains("(round 2)"));
    assert!(review.contains("Obligations:"));
    assert!(review.contains("Preserved the user draft and added the worker greeting."));
}

#[test]
fn a_rejected_conflict_repair_stays_off_the_session_branch_until_reworked_and_approved() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis_with_concurrent_edit(dir.path(), &project);
    let planner = std::fs::read_to_string(&codex).unwrap().replace(
        r#"plan = {"tasks": [{"id": "t1", "title": "Add greeting", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Create hello.txt",
    "change_kind": "code", "kind": "implementation", "open_decisions": ["Choose greeting format"], "reviewer": {"summary": "file content"}}]}"#,
        r#"plan = {"tasks": [
    {"id": "t1", "title": "Add accepted file", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Create accepted.txt",
     "change_kind": "code", "kind": "implementation", "reviewer": {"summary": "file content"}},
    {"id": "t2", "title": "Add greeting", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Create hello.txt", "depends_on": ["t1"],
     "change_kind": "code", "kind": "implementation", "reviewer": {"summary": "file content"}}]}"#,
    );
    std::fs::write(&codex, planner).unwrap();

    let rejected_marker = dir.path().join("repair-was-rejected");
    let rework_marker = dir.path().join("writer-ran-after-rejection");
    let edit_marker = dir.path().join("edited-once");
    let mut script = std::fs::read_to_string(&agy).unwrap();
    script = script.replace(
        r#"answer = "```verdict\n" + json.dumps({"approved": "git diff" in prompt, "findings": []}) + "\n```"#,
        r#"answer = "```verdict\n" + json.dumps({"approved": "git diff" in prompt and "Conflict-repair review" not in prompt, "findings": [] if "Conflict-repair review" not in prompt else [{"severity": "medium", "issue": "Replace the rejected repair marker.", "where": "hello.txt:1"}]}) + "\n```"#,
    );
    script = script.replace(
        "if \"Integration conflict repair.\" in prompt:\n    answer = \"```integration_question\\nuncommitted edits in hello.txt: keep the user draft or accept the worker greeting?\\n```\"\n",
        "",
    );
    script = script.replace(
        &format!(
            "    if not os.path.exists({edit_marker:?}):\n        open({edit_marker:?}, \"w\").close()\n        with open(os.path.join(session_dir, \"hello.txt\"), \"w\") as primary:\n            primary.write(\"user draft\\n\")",
            edit_marker = edit_marker,
        ),
        &format!(
            "    if \"Create hello.txt\" in prompt and not os.path.exists({edit_marker:?}):\n        open({edit_marker:?}, \"w\").close()\n        with open(os.path.join(session_dir, \"hello.txt\"), \"w\") as primary:\n            primary.write(\"user draft\\n\")",
            edit_marker = edit_marker,
        ),
    );
    script = script.replace(
        "    with open(\"hello.txt\", \"w\") as f:\n        f.write(\"from worker\\n\")\n    answer = \"wrote hello.txt\"",
        &format!(
            "    if \"Create accepted.txt\" in prompt:\n        with open(\"accepted.txt\", \"w\") as f:\n            f.write(\"accepted before conflict\\n\")\n        answer = \"wrote accepted.txt\"\n    elif \"Integration conflict repair.\" in prompt:\n        with open(\"hello.txt\", \"w\") as f:\n            f.write(\"user draft\\nrejected repair marker\\n\")\n        open({rejected_marker:?}, \"w\").close()\n        answer = \"Resolved the conflict with a candidate patch.\"\n    else:\n        if os.path.exists({rejected_marker:?}):\n            with open(os.path.join(session_dir, \"hello.txt\")) as session_file:\n                assert session_file.read() == \"user draft\\n\", \"rejected repair leaked onto the session branch\"\n            open({rework_marker:?}, \"w\").close()\n        with open(\"hello.txt\", \"w\") as f:\n            f.write(\"user draft\\naccepted after rejection\\n\")\n        answer = \"Reworked the rejected repair.\"",
            rejected_marker = rejected_marker,
            rework_marker = rework_marker,
        ),
    );
    std::fs::write(&agy, script).unwrap();

    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let (conversation, session) = run_plan_keeping_checkout(&core, &project);
    let tasks = original_tasks(&core, &conversation);
    let accepted = tasks.iter().find(|task| task.spec["id"] == "t1").unwrap();
    let repaired = tasks.iter().find(|task| task.spec["id"] == "t2").unwrap();

    assert_eq!(accepted.status, "approved", "{:?}", accepted.report);
    assert_eq!(
        std::fs::read_to_string(session.join("accepted.txt")).unwrap(),
        "accepted before conflict\n"
    );
    assert_eq!(repaired.status, "approved", "{:?}", repaired.report);
    assert!(
        repaired.round >= 3,
        "rejection must cause another worker/reviewer cycle: {repaired:?}"
    );
    assert!(
        rejected_marker.is_file(),
        "repair work ran before its review"
    );
    assert!(
        rework_marker.is_file(),
        "writer was not rerun after rejection"
    );
    let hello = std::fs::read_to_string(session.join("hello.txt")).unwrap();
    assert_eq!(hello, "user draft\naccepted after rejection\n");
    assert!(!hello.contains("rejected repair marker"));
    assert!(!project.join("accepted.txt").exists());
    assert!(!project.join("hello.txt").exists());

    let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
    assert!(calls.contains("Replace the rejected repair marker."));
    let logged: Vec<Value> = calls
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let independent_review = logged
        .iter()
        .filter_map(|call| call["args"].as_array()?.last()?.as_str())
        .find(|prompt| prompt.contains("Conflict-repair review"))
        .unwrap();
    assert!(independent_review.contains("(round 2)"));
}

#[test]
fn a_writer_integrates_over_the_local_changes_it_started_with() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    std::fs::write(project.join("hello.txt"), "user draft\n").unwrap();
    let (codex, agy) = fake_clis(dir.path());
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let (conversation, session) = run_plan_keeping_checkout(&core, &project);

    let task = &original_tasks(&core, &conversation)[0];
    assert_eq!(task.status, "approved", "{:?}", task.report);
    assert_eq!(
        std::fs::read_to_string(session.join("hello.txt")).unwrap(),
        "from worker\n"
    );
    assert_eq!(
        std::fs::read_to_string(project.join("hello.txt")).unwrap(),
        "user draft\n"
    );
}

#[test]
fn resuming_preserves_an_unanswered_choice_after_conflicting_edits_are_removed() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis_with_concurrent_edit(dir.path(), &project);
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let (conversation, session) = run_plan_keeping_checkout(&core, &project);
    let task = original_tasks(&core, &conversation)[0].clone();
    assert_eq!(task.status, "waiting");
    let calls_before = std::fs::read_to_string(dir.path().join("calls.jsonl"))
        .unwrap()
        .lines()
        .filter(|line| line.contains("--disable-slash-commands"))
        .count();

    // Editing the session worktree does not answer the resolver's pending question.
    std::fs::remove_file(session.join("hello.txt")).unwrap();
    let error = core.resume_plan(&conversation, &task.plan_id).unwrap_err();
    assert!(error.to_string().contains("open questions"), "{error}");
    wait_idle(&core, &conversation);
    let waiting = core.store.task_by_id(&task.id).unwrap().unwrap();
    assert_eq!(waiting.status, "waiting");
    assert!(!session.join("hello.txt").exists());
    let calls_after = std::fs::read_to_string(dir.path().join("calls.jsonl"))
        .unwrap()
        .lines()
        .filter(|line| line.contains("--disable-slash-commands"))
        .count();
    assert_eq!(
        calls_after, calls_before,
        "unanswered work is not restarted"
    );
}

#[test]
fn the_user_reads_a_change_comments_a_line_and_asks_for_a_review() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis(dir.path());
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let conversation = run_plan(&core, &project);
    let task = original_tasks(&core, &conversation).remove(0);
    let plan = task.plan_id.clone();

    let diff = core.diff(&conversation, &plan, "t1").unwrap();
    let file = &diff["files"][0];
    assert_eq!(
        (
            &file["path"],
            &file["status"],
            &file["added"],
            &file["removed"]
        ),
        (
            &Value::from("hello.txt"),
            &Value::from("added"),
            &Value::from(1),
            &Value::from(0)
        )
    );
    assert_eq!(file["lines"][1]["text"], "from worker");
    assert_eq!(file["lines"][1]["new"], 1);
    assert_eq!(diff["head"], task.result.clone().unwrap().as_str());

    after_cleanup(|| core.comment(&conversation, "diff:t1:hello.txt:1", "add a name"));
    wait_idle(&core, &conversation);
    let before = core.task(&plan, "t1").unwrap();
    // Publish catalog B before the independent request: the request
    // captures B (custom and edited ids, removed defaults gone), while
    // the task's A-pinned verdict and pin stay untouched.
    {
        let mut parsed = Config::from_toml(&format!(
            "{}\n[[review_risks.implementation]]\nid = \"R9001\"\nproblem = \"Independent custom problem\"\ndetect = \"Independent custom detection\"\n[[review_risks.implementation]]\nid = \"R022\"\nproblem = \"Edited independent problem\"\ndetect = \"Edited independent detection\"\n",
            include_str!("../examples/antislop.toml")
        ))
        .unwrap();
        let current = core.config_snapshot();
        parsed.providers = current.providers.clone();
        parsed.profiles = current.profiles.clone();
        parsed.routing = current.routing.clone();
        parsed.orchestrator = current.orchestrator.clone();
        core.replace_config(parsed);
    }
    after_cleanup(|| core.review_change(&conversation, &plan, "t1"));
    assert!(
        core.review_change(&conversation, &plan, "t1").is_err(),
        "one review at a time"
    );
    wait_idle(&core, &conversation);

    let events: Vec<_> = core
        .store
        .events_since(&conversation, 0, 10_000)
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "code_review")
        .collect();
    let completed = events.last().unwrap().seq;
    let reviews: Vec<Value> = events.into_iter().map(|event| event.payload).collect();
    assert_eq!(reviews.len(), 2);
    assert_eq!(reviews[1]["approved"], false);
    assert_eq!(
        reviews[1]["findings"][0]["issue"], "greeting lacks a name",
        "{}",
        reviews[1]
    );
    let calls: Vec<Value> = std::fs::read_to_string(dir.path().join("calls.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let review = calls
        .iter()
        .find(|call| {
            call["args"]
                .to_string()
                .contains("independent Code Reviewer")
        })
        .unwrap();
    let prompt = review["args"].to_string();
    assert!(prompt.contains("add a name") && prompt.contains("line 1 of hello.txt"));
    // The request captured catalog B, and the completion event references
    // that exact ordered list; the prompt carried the same ids.
    let retained = core
        .store
        .session_content(&conversation, completed, "selected_risks", 0)
        .unwrap();
    assert!(retained.done);
    let selected: Vec<Value> = serde_json::from_str(&retained.text).unwrap();
    assert_eq!(reviews[1]["selected_risks"]["count"], selected.len());
    assert_eq!(selected.len(), 2);
    assert_eq!(selected[0]["id"], "R9001");
    assert_eq!(selected[1]["id"], "R022");
    assert!(prompt.contains("Independent custom problem"));
    assert!(prompt.contains("Edited independent problem"));
    assert!(!prompt.contains("- R023:"));
    for entry in &selected {
        let id = entry["id"].as_str().unwrap();
        assert!(
            prompt.contains(&format!("- {id}: ")),
            "prompt missing selected risk {id}"
        );
    }
    let task = core.task(&plan, "t1").unwrap();
    with_failure_diagnostics(&core, &conversation, &project, dir.path(), || {
        assert!(prompt.contains(&format!(
            "git diff {} {}",
            task.base.unwrap(),
            task.result.clone().unwrap_or_else(|| {
                panic!(
                    "writer has no result commit: status={}, report={:?}, feedback={:?}",
                    task.status, task.report, task.feedback
                )
            })
        )));
    });
    assert_eq!(
        review["cwd"],
        project.to_str().unwrap(),
        "the worktree is gone"
    );
    // The review never changes the task's pin, verdict or source.
    let after = core.task(&plan, "t1").unwrap();
    assert_eq!(after.verdict, before.verdict);
    let pinned_ids: Vec<String> = after
        .obligations
        .as_ref()
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["id"].as_str().unwrap().to_owned())
        .collect();
    assert!(!pinned_ids.contains(&"R9001".to_owned()), "{pinned_ids:?}");
    assert!(pinned_ids.contains(&"R026".to_owned()), "{pinned_ids:?}");
    assert_eq!(after.status, before.status);
    assert_eq!(after.base, before.base);
    assert_eq!(after.result, before.result);
    let orchestrator = calls.iter().rfind(|call| call["bin"] == "codex").unwrap();
    assert!(
        orchestrator["args"]
            .to_string()
            .contains("[code review of task t1 \\\"Add greeting\\\", requested by the user]"),
        "{}",
        orchestrator["args"]
    );
    assert!(
        core.diff(&conversation, &plan, "t9").is_err(),
        "unknown task"
    );
}

#[test]
fn an_applied_change_gives_its_card_the_effect_and_the_full_coverage() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis(dir.path());
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let conversation = run_plan(&core, &project);
    let task = core
        .store
        .latest_plan(&conversation)
        .unwrap()
        .into_iter()
        .find(|task| task.spec["id"] == "t1")
        .unwrap();

    let (feedback, from_event) = card(&core, &conversation, "t1");
    assert_eq!(
        from_event, feedback,
        "the card is announced, not only stored"
    );
    assert_eq!(feedback["round"], task.round);
    assert_eq!(feedback["integration"]["outcome"], "applied");
    assert_eq!(feedback["integration"]["source"], "run");
    assert_eq!(
        feedback["integration"]["files"],
        serde_json::json!(["hello.txt"])
    );
    assert!(
        feedback["integration"]["detail"]
            .as_str()
            .unwrap()
            .contains("not committed")
    );
    // The effect names the change, bounded, never the full report.
    assert_eq!(feedback["effect"], "wrote hello.txt");
    // Coverage accounts for the reviewer's real obligations: its one risk,
    // the common checks and the kind's checklist — all answered ok.
    let spec: antislop::lean::tasks::TaskContract =
        serde_json::from_value(task.spec.clone()).unwrap();
    let obligations = antislop::lean::tasks::obligations_for(
        &spec,
        antislop::lean::risks::default_for_task(&spec),
    );
    assert_eq!(feedback["coverage"]["total"], obligations.len());
    assert_eq!(
        feedback["coverage"]["ok"].as_u64().unwrap()
            + feedback["coverage"]["issue"].as_u64().unwrap()
            + feedback["coverage"]["blocked"].as_u64().unwrap()
            + feedback["coverage"]["na"].as_u64().unwrap()
            + feedback["coverage"]["missing"].as_u64().unwrap(),
        obligations.len() as u64
    );
    assert_eq!(feedback["coverage"]["missing"], 0);
    assert_eq!(feedback["coverage"]["unknown"], serde_json::json!([]));
}

#[test]
fn a_worker_stated_effect_takes_the_card_and_no_extra_model_call_is_spent() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis_answered(
        dir.path(),
        r#"json.dumps({'type':'completed','summary':'Added a greeting — hello.txt','report':'wrote hello.txt'})"#,
    );
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let conversation = run_plan(&core, &project);
    let (feedback, from_event) = card(&core, &conversation, "t1");
    // The worker's own bounded line is the card's effect, not the diffstat.
    assert_eq!(feedback["effect"], "Added a greeting — hello.txt");
    // The block is dropped from the stored report, never copied into the
    // task event whole: the announced feedback is the same bounded string.
    let task = core
        .store
        .latest_plan(&conversation)
        .unwrap()
        .into_iter()
        .find(|task| task.spec["id"] == "t1")
        .unwrap();
    let report = task.report.as_deref().unwrap();
    assert!(report.contains("wrote hello.txt"), "{report}");
    assert!(!report.contains("```effect"), "block removed: {report}");
    assert_eq!(from_event["effect"], feedback["effect"]);
    // Same run, one worker turn: the round ran on a single worker call.
    let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
    let worker_turns = calls
        .lines()
        .filter(|line| {
            line.contains("\"bin\": \"agy\"")
                && line.contains("You are a worker")
                && line.contains("Task id: t1\\n")
        })
        .count();
    assert_eq!(worker_turns, 1, "no extra model call: {calls}");
}

#[test]
fn an_empty_effect_block_stays_in_the_report_and_the_diffstat_fills_in() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) =
        fake_clis_answered(dir.path(), "\"wrote hello.txt\\n\\n```effect\\n\\n```\"");
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let conversation = run_plan(&core, &project);
    let (feedback, _) = card(&core, &conversation, "t1");
    assert_eq!(
        feedback["effect"], "wrote hello.txt",
        "the runtime derives the effect when the block says nothing"
    );
    let task = core
        .store
        .latest_plan(&conversation)
        .unwrap()
        .into_iter()
        .find(|task| task.spec["id"] == "t1")
        .unwrap();
    let report = task.report.as_deref().unwrap();
    assert!(
        report.contains("```effect"),
        "the damaged block is kept, not swallowed: {report}"
    );
}

#[test]
fn a_committed_change_names_its_commit_on_the_card() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis(dir.path());
    let core = Core::open(
        &project.join(".antislop"),
        config_with(&codex, &agy, |text| {
            text.replace("local_commits = false", "local_commits = true")
        }),
    )
    .unwrap();
    let (conversation, session) = run_plan_keeping_checkout(&core, &project);

    let (feedback, _) = card(&core, &conversation, "t1");
    let head = git(&session, &["rev-parse", "HEAD"]);
    assert_eq!(feedback["integration"]["outcome"], "committed");
    assert_eq!(feedback["integration"]["commit"], head);
    let commit_message = git(&session, &["log", "-1", "--format=%B"]);
    assert_eq!(feedback["integration"]["commit_message"], commit_message);
    let events = core.store.events_since(&conversation, 0, 10_000).unwrap();
    let integration = events
        .iter()
        .find(|event| event.kind == "integration" && event.payload["id"] == "t1")
        .unwrap();
    assert_eq!(integration.payload["commit_message"], commit_message);
    let mut view = antislop::lean::tui::view::View::default();
    for event in events {
        view.apply(&serde_json::to_value(event).unwrap());
    }
    assert!(view.cards.iter().any(|card| matches!(card,
        antislop::lean::tui::TranscriptCard::System {title,text,..}
        if title == "Completed: Add greeting" && text.contains(&commit_message) && !text.contains(&head))));
    assert_eq!(
        feedback["integration"]["files"],
        serde_json::json!(["hello.txt"])
    );
    assert_eq!(git(&project, &["status", "--porcelain"]), "");
}

/// The worker's first result fails the project check; `retry` is what it does
/// when the failure comes back.
fn run_with_project_check(
    retry: &str,
) -> (
    tempfile::TempDir,
    antislop::lean::store::Task,
    usize,
    Vec<String>,
) {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis(dir.path());
    let prompts = dir.path().join("prompts.jsonl");
    let script = std::fs::read_to_string(&agy)
        .unwrap()
        .replace(
            "    with open(\"hello.txt\", \"w\") as f:\n        f.write(\"from worker\\n\")\n",
            &format!(
                "    if \"project checks on your committed result\" in prompt:\n        {retry}\n    else:\n        open(\"hello.txt\", \"w\").write(\"broken\\n\")\n"
            ),
        )
        .replace(
            "answer = cover(answer)",
            &format!(
                "open({prompts:?}, \"a\").write(json.dumps([session, prompt]) + \"\\n\")\nanswer = cover(answer)"
            ),
        );
    std::fs::write(&agy, script).unwrap();
    let runs = dir.path().join("check-runs");
    let command = format!("echo run >> {}; ! grep -q broken hello.txt", runs.display());
    let core = Core::open(
        &project.join(".antislop"),
        config_with(&codex, &agy, |text| {
            format!("{text}\n[verification]\ncommands = [{command:?}]\n")
        }),
    )
    .unwrap();
    let conversation = run_plan(&core, &project);
    let task = original_tasks(&core, &conversation).remove(0);
    let prompts = std::fs::read_to_string(&prompts)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<(String, String)>(line).unwrap())
        .filter(|(_, prompt)| prompt.contains("Create hello.txt") && prompt.contains("t1"))
        .map(|(session, prompt)| format!("{session}\n{prompt}"))
        .filter(|prompt| !prompt.starts_with("gate-worker"))
        .collect();
    let runs = std::fs::read_to_string(runs).unwrap().lines().count();
    drop(core);
    (dir, task, runs, prompts)
}

#[test]
fn a_failed_project_check_returns_to_the_worker_in_the_same_round_before_review() {
    let (_dir, task, runs, prompts) =
        run_with_project_check("open(\"hello.txt\", \"w\").write(\"from worker\\n\")");
    assert_eq!(task.status, "approved", "{:?}", task.report);
    assert_eq!(task.round, 1, "a failed check is not a review round");
    let workers: Vec<_> = prompts
        .iter()
        .filter(|p| p.starts_with("worker\n"))
        .collect();
    assert_eq!(workers.len(), 2, "{prompts:#?}");
    assert!(workers[0].contains("the runtime commits your result and runs these project checks"));
    assert!(workers[1].contains("No reviewer has seen it yet."));
    let reviews: Vec<_> = prompts
        .iter()
        .filter(|p| p.contains("independent Task Reviewer"))
        .collect();
    assert!(!reviews.is_empty());
    assert!(
        reviews.iter().all(
            |p| p.contains("Runtime verification of the reviewed tree") && p.contains("exit 0")
        ),
        "{reviews:#?}"
    );
    // Broken result, its baseline and the repaired result; unchanged gate
    // results reuse the last one.
    assert_eq!(runs, 3);
}

#[test]
fn a_worker_that_disputes_a_failed_check_leaves_the_decision_to_the_reviewer() {
    let (_dir, task, _runs, prompts) = run_with_project_check("pass");
    assert_eq!(task.round, 1);
    let workers = prompts.iter().filter(|p| p.starts_with("worker\n")).count();
    assert_eq!(workers, 2, "an unchanged tree never loops: {prompts:#?}");
    assert!(
        prompts
            .iter()
            .any(|p| p.contains("independent Task Reviewer") && p.contains("exit 1. Log:")),
        "{prompts:#?}"
    );
}

#[test]
fn a_writer_that_changes_nothing_reports_no_changes() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis(dir.path());
    // The worker no longer writes: its round commits nothing on top of base.
    let script = std::fs::read_to_string(&agy).unwrap().replace(
        "with open(\"hello.txt\", \"w\")",
        "with open(os.devnull, \"w\")",
    );
    std::fs::write(&agy, script).unwrap();
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let conversation = run_plan(&core, &project);

    let (feedback, _) = card(&core, &conversation, "t1");
    assert_eq!(feedback["integration"]["outcome"], "no_changes");
    assert_eq!(feedback["effect"], "wrote hello.txt");
    assert_eq!(feedback["integration"]["detail"], "no file changes");
    assert!(!feedback.as_object().unwrap().contains_key("files"));
}

#[test]
fn protected_user_edits_leave_their_file_and_the_reason_on_the_card() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis_with_concurrent_edit(dir.path(), &project);
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let (conversation, session) = run_plan_keeping_checkout(&core, &project);

    let task = &original_tasks(&core, &conversation)[0];
    assert_eq!(task.status, "waiting");
    let (feedback, _) = card(&core, &conversation, "t1");
    assert_eq!(feedback["round"], task.round);
    assert_eq!(feedback["integration"]["outcome"], "user_edits");
    assert_eq!(
        feedback["integration"]["files"],
        serde_json::json!(["hello.txt"])
    );
    assert_eq!(
        feedback["integration"]["branch"],
        support::task_branch(task)
    );
    assert!(
        feedback["integration"]["detail"]
            .as_str()
            .unwrap()
            .contains("uncommitted edits in hello.txt"),
        "the raw reason reaches the card"
    );
    assert!(feedback["effect"].as_str().unwrap().contains("hello.txt"));
    assert_eq!(
        std::fs::read_to_string(session.join("hello.txt")).unwrap(),
        "user draft\n"
    );
    assert!(!project.join("hello.txt").exists());
}

#[test]
fn repair_rounds_reuse_one_task_branch_and_keep_earlier_changes_visible() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis(dir.path());
    let first_review = dir.path().join("first-task-review");
    let mut script = std::fs::read_to_string(&agy).unwrap();
    script = script.replace(
        "elif \"independent Task Reviewer\" in prompt:\n    session = \"reviewer\"\n    answer = \"```verdict\\n\" + json.dumps({\"approved\": \"git diff\" in prompt, \"findings\": []}) + \"\\n```\"",
        &format!(
            "elif \"independent Task Reviewer\" in prompt:\n    session = \"reviewer\"\n    first = not os.path.exists({first_review:?})\n    open({first_review:?}, \"a\").close()\n    answer = \"```verdict\\n\" + json.dumps({{\"approved\": not first, \"findings\": [{{\"severity\": \"medium\", \"issue\": \"preserve the first round\", \"where\": \"first-round.txt\"}}] if first else []}}) + \"\\n```\""
        ),
    );
    script = script.replace(
        "with open(\"hello.txt\", \"w\") as f:\n        f.write(\"from worker\\n\")\n    answer = \"wrote hello.txt\"",
        "if os.path.exists(\"first-round.txt\"):\n        assert open(\"first-round.txt\").read() == \"kept from round one\\n\", \"earlier round change missing\"\n        with open(\"second-round.txt\", \"w\") as f:\n            f.write(\"written in round two\\n\")\n    else:\n        with open(\"first-round.txt\", \"w\") as f:\n            f.write(\"kept from round one\\n\")\n    with open(\"hello.txt\", \"w\") as f:\n        f.write(\"from worker\\n\")\n    answer = \"wrote round files\"",
    );
    std::fs::write(&agy, script).unwrap();
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let (conversation, _) = run_plan_keeping_checkout(&core, &project);
    let task = original_tasks(&core, &conversation)[0].clone();

    assert_eq!(task.status, "approved", "{:?}", task.report);
    assert_eq!(task.round, 2, "review finding caused a worker repair round");
    let branch = support::task_branch(&task);
    assert_eq!(
        git(&project, &["branch", "--list", &branch])
            .lines()
            .count(),
        1
    );
    assert_eq!(
        git(&project, &["show", &format!("{branch}:first-round.txt")]),
        "kept from round one"
    );
    assert_eq!(
        git(&project, &["show", &format!("{branch}:second-round.txt")]),
        "written in round two"
    );

    let calls: Vec<Value> = std::fs::read_to_string(dir.path().join("calls.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let worker_cwds: Vec<_> = calls
        .iter()
        .filter(|call| {
            let args = call["args"].to_string();
            args.contains("You are a worker") && args.contains("Task id: t1\\n")
        })
        .map(|call| call["cwd"].as_str().unwrap())
        .collect();
    let review_cwds: Vec<_> = calls
        .iter()
        .filter(|call| {
            let args = call["args"].to_string();
            (args.contains("(id: t1)")
                && args.contains("You are the independent Task Reviewer in "))
                || args.contains("Review the updated result for this task.")
        })
        .map(|call| call["cwd"].as_str().unwrap())
        .collect();
    assert_eq!(worker_cwds.len(), 2, "both worker rounds ran");
    assert!(worker_cwds.iter().all(|cwd| *cwd == worker_cwds[0]));
    assert_eq!(review_cwds.len(), 2, "each round is reviewed");
    assert_eq!(
        worker_cwds[0], review_cwds[0],
        "reviewer checks the task checkout"
    );
    assert!(review_cwds.iter().all(|cwd| *cwd == worker_cwds[0]));
}

#[test]
fn a_long_function_goes_back_to_the_writer_in_the_same_turn() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis(dir.path());
    let refused = dir.path().join("refused");
    let writes = "    session = \"worker\"\n";
    let script = std::fs::read_to_string(&agy).unwrap();
    assert!(script.contains(writes));
    let long_until_told = format!(
        "{writes}    told = \"over a size limit\" in prompt\n    if told:\n        open({refused:?}, \"w\").write(prompt)\n    with open(\"steps.py\", \"w\") as f:\n        f.write(\"def steps():\\n\" + \"    step()\\n\" * (5 if told else 40))\n"
    );
    std::fs::write(&agy, script.replace(writes, &long_until_told)).unwrap();
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let conversation =
        run_plan_with_team(&core, &project, antislop::lean::tasks::Team::NoQualityGates);
    let task = original_tasks(&core, &conversation)[0].clone();

    assert_eq!((task.status.as_str(), task.round), ("approved", 1));
    let refusal = std::fs::read_to_string(refused).unwrap();
    assert!(
        refusal.contains("`steps.py:steps:function_lines` (line 1): 41 lines of code, at most 29"),
        "{refusal}"
    );
    let reviewed = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
    let reviewed = reviewed.lines().any(|call| {
        let call: Value = serde_json::from_str(call).unwrap();
        let prompt = call["args"].to_string();
        prompt.contains("independent Task Reviewer")
            && prompt.contains("Size measured by the runtime")
    });
    assert!(reviewed, "the reviewer reads the measurement");
}

#[test]
fn a_hygiene_issue_returns_the_change_to_the_writer_and_stays_on_the_card() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis(dir.path());
    let first_review = dir.path().join("first-task-review");
    let script = std::fs::read_to_string(&agy).unwrap();
    let covered = "return head + \"```verdict\\n\" + json.dumps(data) + \"\\n```\"";
    assert!(script.contains(covered));
    let script = script.replace(
        covered,
        &format!(
            "if \"H005\" in ids and not os.path.exists({first_review:?}):\n        open({first_review:?}, \"a\").close()\n        data[\"coverage\"][\"H005\"] = {{\"status\": \"issue\", \"note\": \"hello.txt:1 ends with a trailing space\"}}\n        data[\"approved\"] = False\n    {covered}"
        ),
    );
    std::fs::write(&agy, script).unwrap();
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let conversation =
        run_plan_with_team(&core, &project, antislop::lean::tasks::Team::NoQualityGates);
    let task = original_tasks(&core, &conversation)[0].clone();

    assert_eq!(task.status, "approved", "{:?}", task.report);
    assert_eq!(task.round, 2, "the H005 issue caused a repair round");
    let status = |round: u32, id: &str| {
        core.store
            .checks(&task.id, round)
            .unwrap()
            .into_iter()
            .find(|check| check["id"] == id)
            .unwrap_or_else(|| panic!("no {id} check in round {round}"))["status"]
            .clone()
    };
    assert_eq!(status(1, "H005"), "issue");
    let first = core.store.task_round(&task.id, 1).unwrap();
    let findings = first["verdict"]["findings"].to_string();
    assert!(
        findings.contains("H005") && findings.contains("hello.txt:1 ends with a trailing space"),
        "the writer's repair findings name H005: {first}"
    );
    for id in antislop::lean::tasks::HYGIENE_OBLIGATION_IDS {
        assert_eq!(status(2, id), "ok", "{id}");
    }
    let spec: antislop::lean::tasks::TaskContract =
        serde_json::from_value(task.spec.clone()).unwrap();
    let feedback = task.feedback.expect("the task ended with card feedback");
    assert_eq!(
        feedback["coverage"]["total"],
        antislop::lean::tasks::obligations_for(
            &spec,
            antislop::lean::risks::default_for_task(&spec)
        )
        .len()
            + antislop::lean::tasks::HYGIENE_OBLIGATION_IDS.len()
    );
    assert_eq!(feedback["coverage"]["missing"], 0);
    assert_eq!(feedback["coverage"]["unknown"], serde_json::json!([]));
}

#[test]
fn separate_writer_tasks_keep_separate_branches_and_checkouts() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis(dir.path());
    let planner = std::fs::read_to_string(&codex).unwrap().replace(
        r#"{"tasks": [{"id": "t1", "title": "Add greeting", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Create hello.txt",
    "change_kind": "code", "kind": "implementation", "open_decisions": ["Choose greeting format"], "reviewer": {"summary": "file content"}}]}"#,
        r#"{"tasks": [
    {"id": "t1", "title": "First file", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Create hello.txt", "change_kind": "code", "kind": "implementation", "reviewer": {"summary": "file content"}},
    {"id": "t2", "title": "Second file", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Create hello.txt", "change_kind": "code", "kind": "implementation", "reviewer": {"summary": "file content"}}]}"#,
    );
    assert_ne!(planner, std::fs::read_to_string(&codex).unwrap());
    std::fs::write(&codex, planner).unwrap();
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let (conversation, _) = run_plan_keeping_checkout(&core, &project);
    let tasks = original_tasks(&core, &conversation);
    assert_eq!(tasks.len(), 2);
    assert!(tasks.iter().all(|task| task.status == "approved"));

    let calls: Vec<Value> = std::fs::read_to_string(dir.path().join("calls.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let worker_cwds: Vec<_> = calls
        .iter()
        .filter(|call| {
            let args = call["args"].to_string();
            args.contains("You are a worker")
                && (args.contains("Task id: t1\\n") || args.contains("Task id: t2\\n"))
        })
        .map(|call| call["cwd"].as_str().unwrap())
        .collect();
    assert_eq!(worker_cwds.len(), 2);
    assert_ne!(
        worker_cwds[0], worker_cwds[1],
        "tasks use isolated checkouts"
    );
    for task in &tasks {
        let branch = support::task_branch(task);
        assert_eq!(
            git(&project, &["branch", "--list", &branch])
                .lines()
                .count(),
            1
        );
        assert_eq!(
            git(&project, &["show", &format!("{branch}:hello.txt")]),
            "from worker"
        );
    }
}

#[test]
fn resuming_preserves_an_unanswered_choice_after_the_user_commits() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis_with_concurrent_edit(dir.path(), &project);
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let (conversation, session) = run_plan_keeping_checkout(&core, &project);
    let task = original_tasks(&core, &conversation)[0].clone();
    assert_eq!(task.status, "waiting");

    // The user commits their own version of the line the change also writes:
    // the approved change no longer applies cleanly.
    std::fs::write(session.join("hello.txt"), "another user version\n").unwrap();
    git(&session, &["add", "hello.txt"]);
    git(&session, &["commit", "--quiet", "-m", "user version"]);
    let error = core.resume_plan(&conversation, &task.plan_id).unwrap_err();
    assert!(error.to_string().contains("open questions"), "{error}");
    wait_idle(&core, &conversation);

    let task = &core
        .store
        .plan(&task.plan_id)
        .unwrap()
        .into_iter()
        .find(|row| row.id == task.id)
        .unwrap();
    assert_eq!(task.status, "waiting", "{:?}", task.report);
    let (feedback, _) = card(&core, &conversation, "t1");
    assert_eq!(feedback["integration"]["outcome"], "user_edits");
    assert_eq!(
        feedback["integration"]["files"],
        serde_json::json!(["hello.txt"])
    );
    assert!(
        feedback["integration"]["detail"]
            .as_str()
            .unwrap()
            .contains("keep the user draft or accept the worker greeting?"),
        "the resolver asks the user which behavior to accept"
    );
    assert_eq!(
        std::fs::read_to_string(session.join("hello.txt")).unwrap(),
        "another user version\n",
        "the user's committed content is not overwritten by a conflict"
    );
}

#[test]
fn a_read_only_card_says_not_applicable_and_counts_only_real_obligations() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = read_only_clis(dir.path());
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let conversation = run_plan(&core, &project);

    let task = core
        .store
        .latest_plan(&conversation)
        .unwrap()
        .into_iter()
        .find(|task| task.spec["id"] == "t1")
        .unwrap();
    assert_eq!(task.status, "approved", "{:?}", task.report);
    let (feedback, _) = card(&core, &conversation, "t1");
    assert_eq!(feedback["integration"]["outcome"], "not_applicable");
    assert_eq!(feedback["integration"]["source"], "run");
    // The read-only effect is the report's opening line, not the report.
    assert_eq!(feedback["effect"], "README read; 3 notes filed");
    let spec: antislop::lean::tasks::TaskContract =
        serde_json::from_value(task.spec.clone()).unwrap();
    let obligations = antislop::lean::tasks::obligations_for(
        &spec,
        antislop::lean::risks::default_for_task(&spec),
    );
    assert_eq!(feedback["coverage"]["total"], obligations.len());
    // The invented id is counted nowhere; a domain risk that does not apply
    // to a read-only report is marked n/a and still approves.
    assert_eq!(feedback["coverage"]["unknown"], serde_json::json!([]));
    assert_eq!(feedback["coverage"]["unknown_more"], 0);
    assert_eq!(feedback["effect_cut"], serde_json::json!(false));
    assert_eq!(feedback["coverage"]["na"], 1);
    assert_eq!(feedback["coverage"]["issue"], 0);
    assert_eq!(feedback["coverage"]["blocked"], 0);
    assert_eq!(feedback["coverage"]["missing"], 0);
}

#[test]
fn a_retry_invalidates_the_earlier_rounds_card_result() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis_with_concurrent_edit(dir.path(), &project);
    // A new round starts a fresh reviewer session. Coverage follow-ups within
    // that round also need reviewer answers from the stub.
    let script = std::fs::read_to_string(&agy).unwrap().replace(
        "elif \"independent Task Reviewer\" in prompt:",
        "elif (\"independent Task Reviewer\" in prompt or \"Conflict-repair review:\" in prompt or \"account again\" in prompt or \"does not account for\" in prompt):",
    );
    let retry_marker = dir.path().join("worker-ran-before-recovery");
    let script = script.replace(
        "session = \"worker\"",
        &format!(
            "session = \"worker\"\n    if os.path.exists({retry_marker:?}):\n        assert open(\"hello.txt\").read() == \"from worker\\n\", \"recovery lost the earlier task branch commit\"\n    else:\n        open({retry_marker:?}, \"w\").close()"
        ),
    );
    std::fs::write(&agy, script).unwrap();
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let (conversation, session) = run_plan_keeping_checkout(&core, &project);
    let task = original_tasks(&core, &conversation)[0].clone();
    assert_eq!(task.status, "waiting");
    let branch = support::task_branch(&task);
    assert_eq!(
        git(&project, &["show", &format!("{branch}:hello.txt")]),
        "from worker"
    );
    let (blocked, _) = card(&core, &conversation, "t1");
    assert_eq!(blocked["integration"]["outcome"], "user_edits");

    // The user resolves the block; a retry with guidance starts a new round.
    std::fs::remove_file(session.join("hello.txt")).unwrap();
    core.recover_task(antislop::lean::TaskRecoveryRequest {
        conversation: conversation.clone(),
        plan: task.plan_id.clone(),
        task: "t1".into(),
        action: antislop::lean::RecoveryAction::RetryWithGuidance,
        consent_files: None,
        freshness_token: core
            .task_freshness_token(&conversation, &task.plan_id, &task.id)
            .unwrap(),
        message: Some("first ask the user".into()),
    })
    .unwrap();
    wait_idle(&core, &conversation);

    let task = core.task(&task.plan_id, "t1").unwrap();
    assert_eq!(task.status, "approved", "{:?}", task.report);
    assert!(task.round >= 2, "the retry ran a later round");
    assert_eq!(
        git(&project, &["branch", "--list", &branch])
            .lines()
            .count(),
        1,
        "recovery continued the same task branch"
    );
    let events: Vec<Value> = core
        .store
        .events_since(&conversation, 0, 10_000)
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "task" && event.payload["id"] == "t1")
        .map(|event| event.payload)
        .collect();
    // The retry's own announcements carry no earlier round's card data.
    let queued = events
        .iter()
        .rfind(|event| event["status"] == "queued")
        .expect("the retry queued the task");
    assert_eq!(queued["feedback"], serde_json::Value::Null);
    for event in events.iter().filter(|e| e["round"].as_u64() >= Some(2)) {
        if event["status"] != "approved" {
            assert_ne!(
                event["feedback"]["integration"]["outcome"], "user_edits",
                "{event}"
            );
        }
    }
    let (feedback, _) = card(&core, &conversation, "t1");
    assert_eq!(feedback["round"], task.round);
    assert_eq!(feedback["integration"]["outcome"], "applied");
}

#[test]
fn keeping_the_branch_by_recovery_reports_the_branch_on_the_card() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis_with_concurrent_edit(dir.path(), &project);
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let (conversation, session) = run_plan_keeping_checkout(&core, &project);
    let task = original_tasks(&core, &conversation)[0].clone();
    let branch = support::task_branch(&task);

    core.recover_task(antislop::lean::TaskRecoveryRequest {
        conversation: conversation.clone(),
        plan: task.plan_id.clone(),
        task: "t1".into(),
        action: antislop::lean::RecoveryAction::KeepOnBranch,
        consent_files: None,
        freshness_token: core
            .task_freshness_token(&conversation, &task.plan_id, &task.id)
            .unwrap(),
        message: None,
    })
    .unwrap();
    let (feedback, _) = card(&core, &conversation, "t1");
    assert_eq!(feedback["integration"]["outcome"], "left_on_branch");
    assert_eq!(feedback["integration"]["source"], "recovery");
    assert_eq!(feedback["integration"]["branch"], branch);
    // The worker's repair stays on its task branch; the session edit remains separate.
    assert_eq!(
        git(&project, &["show", &format!("{branch}:hello.txt")]),
        "from worker"
    );
    assert_eq!(
        std::fs::read_to_string(session.join("hello.txt")).unwrap(),
        "user draft\n"
    );
    assert!(!project.join("hello.txt").exists());
}

#[test]
fn cancelling_a_dependency_cannot_discard_the_dependent_task() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis_with_concurrent_edit(dir.path(), &project);
    // The plan now has a second task waiting on the first.
    let script = std::fs::read_to_string(&codex).unwrap().replace(
        r#""reviewer": {"summary": "file content"}}]}"#,
        r#""reviewer": {"summary": "file content"}}, {"id": "t2", "title": "Extend greeting",
           "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Extend the greeting",
           "change_kind": "code", "kind": "implementation", "reviewer": {"summary": "file content"},
           "depends_on": ["t1"]}]}"#,
    );
    std::fs::write(&codex, script).unwrap();
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let conversation = run_plan(&core, &project);
    let task = original_tasks(&core, &conversation)[0].clone();
    assert_eq!(task.status, "waiting");
    // t2 waited on t1, never ran, and the scheduler skipped it once t1 blocked.
    assert_eq!(core.task(&task.plan_id, "t2").unwrap().status, "queued");

    let response = core
        .recover_task(antislop::lean::TaskRecoveryRequest {
            conversation: conversation.clone(),
            plan: task.plan_id.clone(),
            task: "t1".into(),
            action: antislop::lean::RecoveryAction::CancelTask,
            consent_files: None,
            freshness_token: core
                .task_freshness_token(&conversation, &task.plan_id, &task.id)
                .unwrap(),
            message: None,
        })
        .unwrap();
    assert_eq!(response.status, "cancelled");
    assert_eq!(core.task(&task.plan_id, "t1").unwrap().status, "cancelled");
    assert_eq!(core.task(&task.plan_id, "t2").unwrap().status, "queued");
}

/// A worker effect longer than the card's byte budget is cut on whole
/// grapheme clusters — a ZWJ family survives intact — and the card gets
/// the runtime's explicit `effect_cut` flag at the moment of the cut,
/// not something a viewer has to read off the text's last character.
#[test]
fn a_cut_stated_effect_is_marked_by_metadata_not_only_by_the_mark() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis_answered(
        dir.path(),
        r#"json.dumps({'type':'completed','summary':'\U0001F468\u200D\U0001F469\u200D\U0001F467\u200D\U0001F466 '*12,'report':'Full local result'})"#,
    );
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let conversation = run_plan(&core, &project);
    let (feedback, from_event) = card(&core, &conversation, "t1");
    let effect = feedback["effect"].as_str().expect("an effect");
    // Bytes are the budget: the whole is at most EFFECT_LIMIT, never a
    // split cluster: every ZWJ belongs to a complete family.
    assert!(
        effect.len() <= antislop::lean::tasks::EFFECT_LIMIT,
        "{}",
        effect.len()
    );
    let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
    assert!(
        effect.ends_with('…'),
        "a cut effect ends with the mark: {effect}"
    );
    let families = effect.matches(family).count();
    assert!(families >= 1, "{effect:?}");
    assert_eq!(
        effect.matches('\u{200D}').count(),
        families * 3,
        "no lone joiners: a cluster was never split"
    );
    // The cut is metadata the runtime stamped when it cut, carried whole
    // into the announced event.
    assert_eq!(feedback["effect_cut"], serde_json::json!(true));
    assert_eq!(from_event, feedback);
    let task = core
        .store
        .latest_plan(&conversation)
        .unwrap()
        .into_iter()
        .find(|task| task.spec["id"] == "t1")
        .unwrap();
    let report = task.report.as_deref().unwrap();
    assert!(!report.contains("```effect"), "block removed: {report}");
    assert!(report.contains("Full local result"), "{report}");
}

/// Honest card text that merely ends in an ellipsis was not cut: the
/// metadata says so even though the old "recognise a cut by its trailing
/// mark" reading would have been wrong.
#[test]
fn an_honest_ellipsis_is_not_reported_as_a_cut() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis_answered(
        dir.path(),
        r#"json.dumps({'type':'completed','summary':'done…','report':'wrote hello.txt'})"#,
    );
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let conversation = run_plan(&core, &project);
    let (feedback, from_event) = card(&core, &conversation, "t1");
    assert_eq!(feedback["effect"], "done…");
    assert_eq!(feedback["effect_cut"], serde_json::json!(false));
    assert_eq!(from_event, feedback);
}

#[test]
fn integration_repair_delivers_options_and_refuses_a_silent_variant_switch() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis_with_concurrent_edit(dir.path(), &project);
    // Without the binding and dependency data the simulated repair silently
    // chooses an unrelated alternative. With them it reports the conflict as
    // an explicit question instead of silently changing the selected variant.
    let script = std::fs::read_to_string(&agy).unwrap().replace(
        "answer = \"```integration_question\\nuncommitted edits in hello.txt: keep the user draft or accept the worker greeting?\\n```\"",
        r#"if "selected_approach" in prompt and "Never silently switch variants" in prompt:
        answer = "```integration_question\nSilent variant switch rejected: the alternative conflicts with the selected direct fixture change. Which variant should be used?\n```"
    else:
        with open("hello.txt", "w") as repaired:
            repaired.write("unjustified alternative variant\n")
        answer = "Repaired.""#,
    );
    std::fs::write(&agy, script).unwrap();
    let core = Core::open(&project.join(".antislop"), config(&codex, &agy)).unwrap();
    let (conversation, session) = run_plan_keeping_checkout(&core, &project);
    let task = original_tasks(&core, &conversation)[0].clone();
    assert_eq!(task.status, "waiting", "{:?}", task.report);
    assert!(
        task.report
            .as_deref()
            .unwrap()
            .contains("Silent variant switch rejected")
    );
    assert_eq!(
        std::fs::read_to_string(session.join("hello.txt")).unwrap(),
        "user draft\n"
    );
    let calls = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
    let repair: Value = calls
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|call| {
            call["args"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .as_str()
                .unwrap()
                .contains("Integration conflict repair.")
        })
        .unwrap();
    let prompt = repair["args"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .as_str()
        .unwrap();
    assert!(prompt.contains("selected_approach"));
    assert!(prompt.contains("Implement the approved selected_approach"));
    assert!(prompt.contains("Never silently switch variants"));
    assert!(prompt.contains("options can be re-evaluated"));
}

fn card(core: &Core, conversation: &str, spec_id: &str) -> (Value, Value) {
    let task = core
        .store
        .latest_plan(conversation)
        .unwrap()
        .into_iter()
        .find(|task| task.spec["id"] == spec_id)
        .unwrap();
    let last = core
        .store
        .events_since(conversation, 0, 10_000)
        .unwrap()
        .into_iter()
        .rfind(|event| event.kind == "task" && event.payload["id"] == spec_id)
        .expect("no task event");
    (
        task.feedback.expect("the task ended with card feedback"),
        last.payload["feedback"].clone(),
    )
}

fn read_only_clis(dir: &std::path::Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let (codex, agy) = fake_clis(dir);
    let plan = serde_json::json!({"tasks": [
        {"id": "t1", "title": "Audit greetings", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Report on README",
         "change_kind": "none", "kind": "analysis"}
    ]});
    let script = std::fs::read_to_string(&codex).unwrap();
    let start = script.find("plan = ").unwrap();
    let end = script[start..].find("\nanswer = ").unwrap() + start;
    std::fs::write(
        &codex,
        format!(
            "{}plan = json.loads({:?}){}",
            &script[..start],
            plan.to_string(),
            &script[end..]
        ),
    )
    .unwrap();
    let script = std::fs::read_to_string(&agy)
        .unwrap()
        .replace(
            r#"data["coverage"] = {i: {"status": "ok", "note": "checked"} for i in ids}"#,
            r#"data["coverage"] = {i: {"status": "ok", "note": "checked"} for i in ids}
    data["coverage"]["X9"] = {"status": "ok", "note": "invented"}
    data["coverage"][next(i for i in ids if i.startswith("R"))] = {"status": "n/a", "note": "no build here"}"#,
        )
        .replace(
            "answer = \"wrote hello.txt\"",
            "answer = \"README read; 3 notes filed\"",
        )
        .replace("\"approved\": \"git diff\" in prompt", "\"approved\": True");
    std::fs::write(&agy, script).unwrap();
    (codex, agy)
}

#[test]
fn writers_without_path_scopes_run_concurrently_in_separate_worktrees() {
    let dir = tempfile::tempdir().unwrap();
    let project = project(dir.path());
    let (codex, agy) = fake_clis(dir.path());
    let script = std::fs::read_to_string(&codex).unwrap();
    let start = script.find("plan = {\"tasks\":").unwrap();
    let end = start + script[start..].find("\nanswer = ").unwrap();
    let plan = r#"plan = {"tasks": [{"id": id, "title": "Add greeting " + id,
        "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Create hello-" + id + ".txt", "change_kind": "code", "kind": "implementation"}
        for id in ["first", "second"]]}"#;
    std::fs::write(
        &codex,
        format!("{}{}{}", &script[..start], plan, &script[end..]),
    )
    .unwrap();
    let barrier = format!(
        r#"session = "worker"
    import re, time
    task_id = re.search(r"^Task id: (\S+)", prompt, re.M).group(1)
    marker_dir = {marker_dir:?}
    open(os.path.join(marker_dir, "started-" + task_id), "w").close()
    deadline = time.monotonic() + 120
    while not all(os.path.exists(os.path.join(marker_dir, "started-" + name)) for name in ["first", "second"]):
        if time.monotonic() > deadline:
            raise RuntimeError("independent writer did not start concurrently")
        time.sleep(0.02)"#,
        marker_dir = dir.path(),
    );
    let script = std::fs::read_to_string(&agy)
        .unwrap()
        .replace("session = \"worker\"", &barrier)
        .replace(
            "open(\"hello.txt\", \"w\")",
            "open(\"hello-\" + task_id + \".txt\", \"w\")",
        );
    std::fs::write(&agy, script).unwrap();
    let config = config(&codex, &agy);

    let core = Core::open(&project.join(".antislop"), config).unwrap();
    let (conversation, session) = run_plan_keeping_checkout(&core, &project);
    let tasks = original_tasks(&core, &conversation);
    assert_eq!(tasks.len(), 2);
    for task in &tasks {
        assert_eq!(task.status, "approved", "{:?}", task.report);
        assert!(task.spec.get("scope").is_none());
    }
    for name in ["first", "second"] {
        assert_eq!(
            std::fs::read_to_string(session.join(format!("hello-{name}.txt"))).unwrap(),
            "from worker\n"
        );
    }
    let calls: Vec<Value> = std::fs::read_to_string(dir.path().join("calls.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let workers: Vec<_> = calls
        .iter()
        .filter(|call| {
            let args = call["args"].to_string();
            args.contains("You are a worker")
                && (args.contains("Task id: first\\n") || args.contains("Task id: second\\n"))
        })
        .collect();
    assert_eq!(workers.len(), 2);
    assert_ne!(workers[0]["cwd"], workers[1]["cwd"]);
    assert!(
        workers
            .iter()
            .all(|call| call["cwd"] != project.to_str().unwrap())
    );
}
