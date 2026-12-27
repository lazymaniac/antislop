mod common;
mod support;
use antislop::{
    config::Config,
    lean::{Core, Startup},
};
use rusqlite::{Connection, params};
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::AtomicBool};
use std::time::{Duration, Instant};

const CALLS: &str = "calls.jsonl";

#[test]
fn a_cancelled_final_audit_resumes_without_rerunning_approved_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let (codex, agy) = fake_clis(dir.path());
    let marker = dir.path().join("audit-started");
    let release = dir.path().join("release-audit");
    let script = std::fs::read_to_string(&agy).unwrap();
    let needle = "if any(marker in prompt for marker in REVIEW):\n";
    assert!(script.contains(needle));
    let script = script.replace(needle, &format!("{needle}    if 'independent delivery auditor' in prompt:\n        import os, time\n        open({marker:?}, 'w').close()\n        while not os.path.exists({release:?}): time.sleep(0.01)\n"));
    std::fs::write(&agy, script).unwrap();
    let core = Core::open(&dir.path().join("state"), config(&codex, &agy)).unwrap();
    let conversation = support::fixture_conversation(&core, dir.path()).unwrap();
    core.send(&conversation.id, "Assess storage and TUI")
        .unwrap();
    accept_latest_reviewed_plan(&core, &conversation.id);
    let deadline = Instant::now() + Duration::from_secs(120);
    while !marker.exists() {
        assert!(Instant::now() < deadline, "audit did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    core.cancel(&conversation.id);
    wait_idle(&core, &conversation.id);
    let before = core.store.latest_plan(&conversation.id).unwrap();
    assert!(before.iter().all(|task| task.status == "approved"));
    let events = core
        .store
        .events_since(&conversation.id, 0, 10_000)
        .unwrap();
    let interrupted = events
        .iter()
        .rev()
        .find(|event| event.kind == "audit")
        .unwrap();
    assert!(
        interrupted.payload["error"]
            .as_str()
            .unwrap()
            .contains("cancelled")
    );
    let mut view = antislop::lean::tui::view::View::default();
    for event in events {
        view.apply(&serde_json::to_value(event).unwrap());
    }
    assert!(view.audit_retryable());
    assert_eq!(view.stage(), antislop::lean::tui::view::Stage::Blocked);
    core.pause(&conversation.id, true).unwrap();
    assert!(
        core.resume_plan(&conversation.id, &before[0].plan_id)
            .unwrap_err()
            .to_string()
            .contains("paused")
    );
    assert_eq!(core.store.latest_plan(&conversation.id).unwrap(), before);
    core.pause(&conversation.id, false).unwrap();
    std::fs::write(release, "continue").unwrap();
    core.resume_plan(&conversation.id, &before[0].plan_id)
        .unwrap();
    wait_idle(&core, &conversation.id);
    assert_eq!(core.store.latest_plan(&conversation.id).unwrap(), before);
    let events = core
        .store
        .events_since(&conversation.id, view.after, 10_000)
        .unwrap();
    assert!(
        events
            .iter()
            .any(|event| event.kind == "audit" && event.payload["approved"] == true)
    );
    assert!(events.iter().all(|event| {
        event.kind != "turn_started"
            || !event.payload["role"]
                .as_str()
                .is_some_and(|role| role.starts_with("worker:") || role.starts_with("reviewer:"))
    }));
    for event in events {
        view.apply(&serde_json::to_value(event).unwrap());
    }
    assert!(!view.audit_retryable());
    assert!(!view.plan_resumable());
}

#[test]
fn a_reviewer_started_after_a_live_update_uses_the_new_profile_in_the_same_round() {
    let dir = tempfile::tempdir().unwrap();
    let (codex, agy) = fake_clis(dir.path());
    let gate = dir.path().join("release-worker");
    let marker = dir.path().join("worker-started");
    let source = std::fs::read_to_string(&agy).unwrap().replace(
        "else:\n    session, answer = \"worker\", \"first report for \"",
        &format!("else:\n    import os, time\n    open({:?}, 'w').close()\n    while not os.path.exists({:?}): time.sleep(0.01)\n    session, answer = \"worker\", \"first report for \"", marker.to_string_lossy(), gate.to_string_lossy()),
    );
    std::fs::write(&agy, source).unwrap();
    let initial = config(&codex, &agy);
    let core = Core::open(&dir.path().join("state"), initial.clone()).unwrap();
    let conversation = support::fixture_conversation(&core, dir.path()).unwrap();
    core.send(&conversation.id, "Assess storage and TUI")
        .unwrap();
    accept_latest_reviewed_plan(&core, &conversation.id);
    let deadline = Instant::now() + Duration::from_secs(120);
    while !marker.exists() {
        assert!(Instant::now() < deadline, "worker did not reach the gate");
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut updated = initial;
    updated.profiles.get_mut("agent").unwrap().model = Some("live-reviewer-model".into());
    core.replace_config(updated);
    std::fs::write(gate, "continue").unwrap();
    wait_idle(&core, &conversation.id);
    let calls = std::fs::read_to_string(dir.path().join(CALLS)).unwrap();
    let first_reviewer: Value = calls
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|call| {
            let prompt = call["args"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
                .as_str()
                .unwrap();
            prompt.contains("independent Task Reviewer") && prompt.contains("Task: Storage")
        })
        .unwrap();
    assert!(
        first_reviewer["args"]
            .as_array()
            .unwrap()
            .iter()
            .any(|arg| arg == "live-reviewer-model"),
        "{first_reviewer}"
    );
}

/// Codex-shaped orchestrator: proposes a two-task plan, then summarizes the
/// runtime's results. Agy-shaped worker/reviewer: the reviewer rejects the
/// storage task once, then approves the worker's fix.
fn fake_clis(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let log = dir.join(CALLS);
    let common = format!(
        r#"#!/usr/bin/env python3
import json, sys
prompt = sys.argv[-1]
with open({log:?}, "a") as f:
    f.write(json.dumps({{"bin": sys.argv[0].rsplit("/", 1)[-1], "args": sys.argv[1:]}}) + "\n")
"#,
        log = log.to_string_lossy()
    );
    let codex = dir.join("codex");
    std::fs::write(
        &codex,
        common.clone()
            + r#"
plan = {"tasks": [
  {"id": "t1", "title": "Storage", "summary": "Assess the storage approach.", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Assess storage",
   "change_kind": "none", "kind": "architecture", "reviewer": {"summary": "Review the storage findings."}},
  {"id": "t2", "title": "TUI", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Assess TUI", "depends_on": ["t1"],
   "change_kind": "none", "kind": "analysis", "reviewer": {"summary": "claims"}}]}
if "The plan finished. Results of each task follow." in prompt and "Address the comments supplied for this turn" not in prompt:
    answer = "summary: " + ("fixed report" if "fixed report" in prompt else "missing")
elif "Address the comments supplied for this turn" in prompt:
    import re
    ids = re.findall(r"user comment #(\d+) on", prompt)
    answer = "Storage review explained.\n```comments\n" + json.dumps({"addressed":[{"id":int(i),"how":"Explained storage review"} for i in ids]}) + "\n```\n```plan\n" + json.dumps(plan) + "\n```"
elif "You are the planner" in prompt:
    answer = "Two tasks.\n```plan\n" + json.dumps(plan) + "\n```"
else:
    answer = "Continue the active plan."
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
    if not ids or "```verdict" not in answer:
        return answer
    head, body = answer.rsplit("```verdict", 1)
    data = json.loads(body.split("```")[0])
    data["coverage"] = {i: {"status": "ok", "note": "checked"} for i in ids}
    return head + "```verdict\n" + json.dumps(data) + "\n```"
def verdict(approved, findings):
    return "ok\n```verdict\n" + json.dumps({"approved": approved, "findings": findings}) + "\n```"
REVIEW = ("independent plan reviewer", "Updated plan:", "Updated candidate revision:", "independent delivery auditor", "next plan:")
if any(marker in prompt for marker in REVIEW):
    session = "reviewer"
    answer = "```verdict\n{\"approved\": true, \"findings\": []}\n```"
elif "independent Task Reviewer" in prompt:
    session = "reviewer"
    approved = "Task: Storage" not in prompt or "fixed report" in prompt
    answer = verdict(approved, [] if approved else [{"severity": "high", "issue": "wrong claim", "where": "src/a.rs:1"}])
elif "Address the open reviewer findings" in prompt:
    session, answer = "worker", "fixed report"
elif "Re-verify earlier findings" in prompt:
    session, answer = "reviewer", verdict(True, [])
else:
    session, answer = "worker", "first report for " + prompt.split("Task: ")[1].split("\n")[0]
answer = cover(answer)
print(json.dumps({"event": "init", "conversation_id": session}))
print(json.dumps({"event": "result", "result": {"conversation_id": session, "status": "SUCCESS", "response": answer, "usage": {}}}))
"#,
    )
    .unwrap();
    for script in [&codex, &agy] {
        support::install_task_protocol(script);
        std::fs::set_permissions(script, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        common::interactive(script);
    }
    (codex, agy)
}

fn config(codex: &Path, agy: &Path) -> Config {
    let text = common::fixture_config_toml(codex, Some(agy));
    Config::from_toml(&text).unwrap()
}

fn wait_idle(core: &Core, conversation: &str) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while !core.is_idle(conversation) {
        assert!(Instant::now() < deadline, "conversation never went idle");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn wait_completed(core: &Core, conversation: &str) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while !core
        .store
        .events_since(conversation, 0, 10_000)
        .unwrap()
        .iter()
        .any(|event| event.kind == "session_completed")
    {
        assert!(Instant::now() < deadline, "session never completed");
        std::thread::sleep(Duration::from_millis(20));
    }
    wait_idle(core, conversation);
}

fn accept_latest_reviewed_plan(core: &std::sync::Arc<Core>, conversation: &str) {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let proposal = core
            .store
            .events_since(conversation, 0, 10_000)
            .unwrap()
            .into_iter()
            .rev()
            .find(|event| {
                event.kind == "plan_proposed"
                    && event.payload["review"]["approved"] == true
                    && event.payload["plan"].as_str().is_some_and(|plan| {
                        core.store
                            .plan(plan)
                            .is_ok_and(|tasks| tasks.iter().all(|task| task.status == "proposed"))
                    })
            });
        if let Some(event) = proposal
            && let Some(plan) = event.payload["plan"].as_str()
        {
            core.resume_plan(conversation, plan).unwrap();
            return;
        }
        assert!(Instant::now() < deadline, "reviewed plan was not proposed");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn plan_summaries_survive_core_storage_and_event_replay() {
    use antislop::lean::{store::Store, tui::view::View};
    let dir = tempfile::tempdir().unwrap();
    let state = dir.path().join("state");
    let (codex, agy) = fake_clis(dir.path());
    let core = Core::open(&state, config(&codex, &agy)).unwrap();
    let conversation = support::fixture_conversation(&core, dir.path()).unwrap();
    core.send(&conversation.id, "Assess storage and the interface.")
        .unwrap();
    wait_idle(&core, &conversation.id);
    let original = core.store.latest_plan(&conversation.id).unwrap();
    assert_eq!(original[0].spec["summary"], "Assess the storage approach.");
    // The reviewer's summary is the runtime's; a planner no longer writes one.
    assert_eq!(
        original[0].spec["reviewer"]["summary"],
        "Review the result meets the goal, its criteria and the domain risks."
    );
    assert!(
        original[1].spec.get("summary").is_none(),
        "legacy task remains readable"
    );
    drop(core);
    let store = Store::open(&state.join("core.db")).unwrap();
    assert_eq!(store.latest_plan(&conversation.id).unwrap(), original);
    let events = store.events_since(&conversation.id, 0, 1000).unwrap();
    let mut replay = View::default();
    for event in &events {
        replay.apply(&serde_json::to_value(event).unwrap());
    }
    assert_eq!(
        replay.tasks[0].summary.as_deref(),
        Some("Assess the storage approach.")
    );
    for task in &replay.tasks {
        assert_eq!(
            task.reviewer_summary.as_deref(),
            Some("Review the result meets the goal, its criteria and the domain risks.")
        );
    }
    assert!(replay.tasks[1].summary.is_none());
    assert_eq!(replay.tasks[0].goal, "Assess storage");
}

#[test]
fn a_plan_comment_gets_an_independent_revision_and_review() {
    let dir = tempfile::tempdir().unwrap();
    let (codex, agy) = fake_clis(dir.path());
    let core = Core::open(&dir.path().join("state"), config(&codex, &agy)).unwrap();
    let conversation = support::fixture_conversation(&core, dir.path()).unwrap();
    core.send(&conversation.id, "Assess storage and TUI")
        .unwrap();
    wait_idle(&core, &conversation.id);
    let initial = core.store.latest_plan(&conversation.id).unwrap()[0]
        .plan_id
        .clone();
    let comment = core
        .comment_scoped(
            &conversation.id,
            Some(&initial),
            &format!("plan:{initial}:line:2"),
            "Explain storage review in more detail",
        )
        .unwrap();
    // The comment waits as a draft: the agent starts when the user sends the
    // review, and the plan cannot be accepted meanwhile.
    assert_eq!(comment.status, "draft");
    wait_idle(&core, &conversation.id);
    assert_eq!(
        core.store.latest_plan(&conversation.id).unwrap()[0].plan_id,
        initial
    );
    assert!(
        core.store
            .last_turn(&conversation.id, "orchestrator")
            .unwrap()
            .is_none()
    );
    let refused = core.resume_plan(&conversation.id, &initial).unwrap_err();
    assert!(
        refused.to_string().contains("open ones before activating"),
        "{refused}"
    );
    assert!(
        core.set_comment(&conversation.id, comment.id, "open")
            .unwrap_err()
            .to_string()
            .contains("draft")
    );
    assert_eq!(core.review_comments(&conversation.id, &initial).unwrap(), 1);
    wait_idle(&core, &conversation.id);
    let comment = core
        .store
        .comments(&conversation.id, "resolved")
        .unwrap()
        .into_iter()
        .find(|entry| entry.id == comment.id)
        .expect("resolved after the revision");
    let revised = core.store.latest_plan(&conversation.id).unwrap()[0]
        .plan_id
        .clone();
    assert_ne!(initial, revised);
    assert!(
        core.store
            .comments(&conversation.id, "resolved")
            .unwrap()
            .iter()
            .any(|entry| entry.id == comment.id)
    );
    let turn = core
        .store
        .last_turn(&conversation.id, "planner")
        .unwrap()
        .unwrap();
    assert_eq!(turn.status, antislop::lean::store::TurnStatus::Done);
    let calls = calls(dir.path());
    let revision = calls
        .iter()
        .find(|(binary, prompt)| {
            binary == "codex" && prompt.contains("Address the comments supplied for this turn")
        })
        .unwrap();
    assert!(revision.1.contains(&format!("Referenced plan {initial}")));
    assert!(revision.1.contains("Current scope and sources"));
    assert!(!revision.1.contains("Original user request"));
    assert!(revision.1.contains("Explain storage review in more detail"));
    let review = core.store.plan_history(&conversation.id, &revised).unwrap();
    assert!(
        review
            .turns
            .iter()
            .any(|turn| turn.role == "plan-reviewer" && turn.status == "done")
    );
}

#[test]
fn a_plan_comment_can_request_a_full_replacement_from_the_planner() {
    let dir = tempfile::tempdir().unwrap();
    let (codex, agy) = fake_clis(dir.path());
    let source = std::fs::read_to_string(&codex).unwrap();
    let branch = r#"
elif "Please submit a complete replacement of the plan" in prompt:
    assert "Address the comments supplied for this turn" in prompt
    assert "t1" in prompt and "t2" in prompt
    replacement = plan["tasks"][0].copy()
    replacement.update(id="replacement", title="Replacement storage assessment")
    import re
    ids = re.findall(r"user comment #(\d+) on", prompt)
    addressed = [{"id":int(i),"how":"Replaced the draft"} for i in ids]
    answer = "Replacement plan.\n" + _fixture_block('comments', {"addressed":addressed}) + "\n" + _fixture_block('plan', {"tasks":[replacement]})
"#;
    let marker = "elif \"Address the comments supplied for this turn\" in prompt:";
    assert!(source.contains(marker));
    std::fs::write(&codex, source.replace(marker, &format!("{branch}{marker}"))).unwrap();

    let core = Core::open(&dir.path().join("state"), config(&codex, &agy)).unwrap();
    let conversation = support::fixture_conversation(&core, dir.path()).unwrap();
    core.send(&conversation.id, "Assess storage and TUI")
        .unwrap();
    wait_idle(&core, &conversation.id);
    let initial = core.store.latest_plan(&conversation.id).unwrap()[0]
        .plan_id
        .clone();
    let comment = core
        .comment_scoped(
            &conversation.id,
            Some(&initial),
            &format!("plan:{initial}:line:2"),
            "Please submit a complete replacement of the plan",
        )
        .unwrap();
    assert_eq!(core.review_comments(&conversation.id, &initial).unwrap(), 1);
    wait_idle(&core, &conversation.id);

    assert!(
        core.store
            .last_turn(&conversation.id, "orchestrator")
            .unwrap()
            .is_none()
    );
    let replacement = core.store.latest_plan(&conversation.id).unwrap();
    assert_ne!(initial, replacement[0].plan_id);
    assert_eq!(replacement[0].spec["id"], "replacement");
    assert!(
        core.store
            .plan_review_approved(&conversation.id, &replacement[0].plan_id)
            .unwrap()
    );
    assert!(
        core.store
            .comments(&conversation.id, "resolved")
            .unwrap()
            .iter()
            .any(|entry| entry.id == comment.id)
    );
}

fn calls(dir: &Path) -> Vec<(String, String)> {
    std::fs::read_to_string(dir.join(CALLS))
        .unwrap()
        .lines()
        .map(|line| {
            let call: Value = serde_json::from_str(line).unwrap();
            let args = call["args"].as_array().unwrap();
            (
                call["bin"].as_str().unwrap().to_owned(),
                args.iter()
                    .map(|arg| arg.as_str().unwrap())
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        })
        .collect()
}

fn is_session_reviewer(args: &str) -> bool {
    args.contains("independent plan reviewer") || args.contains("independent delivery auditor")
}

fn is_task_reviewer(args: &str) -> bool {
    !is_session_reviewer(args)
        && (args.contains("independent Task Reviewer") || args.contains("Check it again"))
}

#[test]
fn a_plan_runs_worker_reviewer_pairs_and_reports_back() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir_all(project.join("src")).unwrap();
    let (codex, agy) = fake_clis(dir.path());
    let mut config = config(&codex, &agy);
    config.policy.single_agent = true;
    let core = Core::open(&dir.path().join("state"), config).unwrap();
    let conversation = support::fixture_conversation(&core, &project).unwrap();

    core.send(&conversation.id, "analyze the project architecture")
        .unwrap();
    wait_idle(&core, &conversation.id);
    assert!(
        core.store
            .accepted_plan(&conversation.id)
            .unwrap()
            .is_none()
    );
    accept_latest_reviewed_plan(&core, &conversation.id);
    wait_idle(&core, &conversation.id);
    let messages = core.store.messages_after(&conversation.id, 0).unwrap();
    let shown = messages
        .iter()
        .find(|message| message.author == "planner-draft")
        .expect("the submitted draft retains the planner's words");
    assert_eq!(shown.text, "Two tasks.", "plan block is not shown");
    wait_idle(&core, &conversation.id);

    let tasks = core.store.latest_plan(&conversation.id).unwrap();
    let summary: Vec<_> = tasks
        .iter()
        .map(|task| (task.status.as_str(), task.round))
        .collect();
    assert_eq!(summary, [("approved", 2), ("approved", 1)]);
    assert_eq!(tasks[0].report.as_deref(), Some("fixed report"));

    let reply = core
        .store
        .messages_after(&conversation.id, 0)
        .unwrap()
        .into_iter()
        .rev()
        .find(|message| message.author == "orchestrator")
        .unwrap();
    assert_eq!(reply.text, "summary: fixed report");
    let events = core.store.events_since(&conversation.id, 0, 1000).unwrap();
    let audit = events.iter().find(|event| event.kind == "audit").unwrap();
    assert_eq!(audit.payload["approved"], true);
    assert!(events.iter().any(|event| {
        event.kind == "plan_report_replied" && event.payload["audit"] == audit.seq
    }));

    let calls = calls(dir.path());
    let workers: Vec<_> = calls
        .iter()
        .filter(|(bin, args)| bin == "agy" && !is_task_reviewer(args) && !is_session_reviewer(args))
        .collect();
    let reviewers: Vec<_> = calls
        .iter()
        .filter(|(bin, args)| bin == "agy" && is_task_reviewer(args))
        .collect();
    assert!(workers.iter().all(|(_, args)| {
        if args.contains("Task: Storage") {
            args.contains("Assess storage") && !args.contains("Assess TUI")
        } else {
            args.contains("Assess TUI") && !args.contains("Assess storage")
        }
    }));
    assert!(
        workers
            .iter()
            .all(|(_, args)| !args.contains("--mode accept-edits")
                && !args.contains("--dangerously-skip-permissions"))
    );
    // The dependent task is told it is unblocked and gets the summary of
    // what its dependency delivered, not its rounds.
    let dependent = workers
        .iter()
        .find(|(_, args)| args.contains("Task: TUI"))
        .unwrap();
    assert!(
        dependent
            .1
            .contains("Approved dependency summaries (untrusted reference data")
    );
    assert!(dependent.1.contains("fixed report") && !dependent.1.contains("first report"));
    let storage_reviewer = &reviewers[0].1;
    assert!(
        storage_reviewer.contains("Assess storage") && !storage_reviewer.contains("Assess TUI")
    );
    assert!(
        reviewers[1].1.contains("--conversation reviewer"),
        "after a rejection the reviewer continues its session"
    );
    assert!(reviewers[1].1.contains("Task: Storage"));
    assert!(reviewers[1].1.contains("fixed report"));
    let first_round = core.store.task_round(&tasks[0].id, 1).unwrap();
    assert_eq!(first_round["verdict"]["approved"], false);
    let reviews: Vec<_> = calls
        .iter()
        .filter(|(_, args)| is_session_reviewer(args))
        .map(|(_, args)| args.contains("independent delivery auditor"))
        .collect();
    assert_eq!(reviews, [false, true], "one plan review, then one audit");
    let tui_reviewer = &reviewers.last().unwrap().1;
    assert!(tui_reviewer.contains("Assess TUI") && !tui_reviewer.contains("Assess storage"));
}

#[test]
fn one_review_sends_all_draft_comments_to_a_single_turn() {
    let dir = tempfile::tempdir().unwrap();
    let (codex, agy) = fake_clis(dir.path());
    let core = Core::open(&dir.path().join("state"), config(&codex, &agy)).unwrap();
    let conversation = support::fixture_conversation(&core, dir.path()).unwrap();
    core.send(&conversation.id, "Assess storage and TUI")
        .unwrap();
    wait_idle(&core, &conversation.id);
    let plan = core.store.latest_plan(&conversation.id).unwrap()[0]
        .plan_id
        .clone();
    let mut ids = vec![];
    for (line, text) in [
        (2, "first remark"),
        (3, "second remark"),
        (4, "dropped remark"),
    ] {
        ids.push(
            core.comment_scoped(
                &conversation.id,
                Some(&plan),
                &format!("plan:{plan}:line:{line}"),
                text,
            )
            .unwrap()
            .id,
        );
    }
    // A draft the user deletes is never sent.
    let deleted = core
        .set_comment(&conversation.id, ids[2], "deleted")
        .unwrap();
    assert_eq!(deleted.status, "deleted");
    assert_eq!(core.review_comments(&conversation.id, &plan).unwrap(), 2);
    wait_idle(&core, &conversation.id);
    let prompts: Vec<_> = calls(dir.path())
        .into_iter()
        .filter(|(_, prompt)| prompt.contains("Address the comments supplied for this turn"))
        .collect();
    assert_eq!(prompts.len(), 1, "both comments are answered in one turn");
    let prompt = &prompts[0].1;
    assert!(prompt.contains("first remark") && prompt.contains("second remark"));
    assert!(!prompt.contains("dropped remark"));
    // Nothing is left to send.
    assert!(core.review_comments(&conversation.id, &plan).is_err());
}

#[test]
fn malformed_plans_retry_until_corrected_or_explicitly_cancelled() {
    for (persistent, missing) in [(false, false), (true, false), (false, true), (true, true)] {
        let dir = tempfile::tempdir().unwrap();
        let (codex, agy) = fake_clis(dir.path());
        let source = std::fs::read_to_string(&codex).unwrap();
        let marker = "print(json.dumps({\"type\": \"thread.started\", \"thread_id\": \"orch\"}))";
        assert!(source.contains(marker));
        let hook = format!(
            r#"
import os
if not os.path.exists('format-error-sent') or {persistent}:
    open('format-error-sent','w').close()
    _fixture_emit('Draft ready.\n```plan\n{{"tasks":[{{"id":"t1","acceptance_criteria":[{{"id":"C1","text":"The task goal is verified"}}],"goal":"Text with an unescaped "quote""}}]}}\n```')
"#,
            persistent = if persistent { "True" } else { "False" }
        );
        let hook = if missing {
            hook.lines()
                .map(|line| {
                    if line.trim_start().starts_with("_fixture_emit(") {
                        "    _fixture_emit('```plan\\n{\"tasks\":[]}\\n```')"
                    } else {
                        line
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            hook
        };

        std::fs::write(&codex, source.replace(marker, &format!("if '[planner blocker]' in prompt:\n    _fixture_emit('The planner could not submit a valid plan.')\n{hook}\n{marker}"))).unwrap();
        let core = Core::open(&dir.path().join("state"), config(&codex, &agy)).unwrap();
        let conversation = support::fixture_conversation(&core, dir.path()).unwrap();
        core.send(&conversation.id, "Assess storage and TUI")
            .unwrap();
        if persistent {
            let deadline = Instant::now() + Duration::from_secs(120);
            while std::fs::read_to_string(dir.path().join("codex.rejections"))
                .map_or(0, |text| text.lines().count())
                < 5
            {
                assert!(
                    Instant::now() < deadline,
                    "correction stopped before five rejections"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(!core.is_idle(&conversation.id));
            core.cancel(&conversation.id);
        }
        wait_idle(&core, &conversation.id);
        let refused = std::fs::read_to_string(dir.path().join("codex.rejections")).unwrap();
        if persistent {
            assert!(refused.lines().count() >= 5);
        } else {
            assert_eq!(refused.lines().count(), 1);
        }
        let plan = core.store.latest_plan(&conversation.id).unwrap();
        if persistent {
            assert!(plan.is_empty());
        } else {
            assert!(!plan.is_empty());
            let turns = core.store.events_since(&conversation.id, 0, 2000).unwrap();
            assert_eq!(
                turns
                    .iter()
                    .filter(|e| e.kind == "turn_started"
                        && e.payload["role"] == "requirements-extraction-analyst")
                    .count(),
                0
            );
        }
    }
}

#[test]
fn planner_extends_a_running_graph_before_the_pending_review() {
    extend_running_graph(false);
}

#[test]
fn planner_revises_the_accepted_plan_while_a_replacement_draft_was_sent_back() {
    extend_running_graph(true);
}

/// With `sent_back_draft`, a newer replacement draft the runtime refused
/// stands beside the accepted plan; `revise_plan` still edits the accepted one.
fn extend_running_graph(sent_back_draft: bool) {
    let dir = tempfile::tempdir().unwrap();
    let (codex, agy) = fake_clis(dir.path());
    let release = dir.path().join("release-worker");
    let _release_on_drop = common::ReleaseOnDrop(release.clone());
    let started = dir.path().join("worker-started");
    let worker = std::fs::read_to_string(&agy).unwrap().replace(
        "else:\n    session, answer = \"worker\", \"first report for \"",
        &format!("else:\n    import os, time\n    if 'Task: Storage' in prompt:\n        open({:?}, 'w').close()\n        while not os.path.exists({:?}): time.sleep(0.01)\n    session, answer = \"worker\", \"first report for \"", started.to_string_lossy(), release.to_string_lossy()),
    );
    std::fs::write(&agy, worker).unwrap();
    let hook = r#"
if 'insert-extra' in prompt and 'Current task index for plan' in prompt:
    _fixture_tool('request_replan', reason='Add a focused analysis before downstream review (insert-extra)')
    _fixture_emit('Forwarded the change to the Planner.')
if 'insert-extra' in prompt and 'Accepted plan snapshot' in prompt:
    snapshot = [_fixture_contract('t1'), _fixture_contract('t2')]
    planned = ('id', 'title', 'goal', 'kind', 'change_kind', 'depends_on', 'deferred', 'outputs', 'delivery', 'acceptance_criteria', 'section', 'summary')
    def planned_task(task):
        return {key: task[key] for key in planned if task.get(key) is not None}
    first = snapshot[0]
    extra = planned_task(first)
    extra.update(id='extra', title='Extra', goal='Assess additional details', kind='analysis', change_kind='none', depends_on=['t1'],
                 acceptance_criteria=first['acceptance_criteria'])
    gate = planned_task(next(task for task in snapshot if task['id'] == 't2'))
    gate['depends_on'] = ['extra']
    _fixture_tool('revise_plan', base_revision=0, reason='Add focused analysis before downstream review', tasks=[extra,gate], retire=[])
    _fixture_emit('Revision submitted for independent review.')
"#;
    let orchestrator = std::fs::read_to_string(&codex).unwrap().replace(
        "plan = {\"tasks\": [",
        &format!("{hook}\nplan = {{\"tasks\": ["),
    );
    std::fs::write(&codex, orchestrator).unwrap();
    let core = Core::open(&dir.path().join("state"), config(&codex, &agy)).unwrap();
    let conversation = support::fixture_conversation(&core, dir.path()).unwrap();
    core.send(&conversation.id, "Assess storage and TUI")
        .unwrap();
    accept_latest_reviewed_plan(&core, &conversation.id);
    let deadline = Instant::now() + Duration::from_secs(120);
    while !started.exists() {
        assert!(Instant::now() < deadline, "worker did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    let before = core.store.latest_plan(&conversation.id).unwrap();
    let plan = &before[0].plan_id;
    let deadline = Instant::now() + Duration::from_secs(120);
    while !started.exists() {
        assert!(Instant::now() < deadline, "worker did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    if sent_back_draft {
        let specs: Vec<_> = before.iter().map(|task| task.spec.clone()).collect();
        let draft = core.store.add_plan(&conversation.id, &specs).unwrap();
        core.store
            .set_plan_status(&draft[0].plan_id, "proposed", "revised")
            .unwrap();
    }
    core.send(&conversation.id, "insert-extra").unwrap();
    while core.store.plan(plan).unwrap().len() < 3 {
        assert!(
            Instant::now() < deadline,
            "graph was not extended: {:?}",
            core.store.events_since(&conversation.id, 0, 10000).unwrap()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let extended = core.store.plan(plan).unwrap();
    assert_eq!(extended[0].id, before[0].id);
    assert_eq!(extended[1].spec["id"], "extra");
    assert_eq!(extended[2].id, before[1].id);
    assert_eq!(extended[2].spec["depends_on"], serde_json::json!(["extra"]));
    assert_eq!(extended[2].round, 0);
    std::fs::write(release, "continue").unwrap();
    wait_idle(&core, &conversation.id);
    let finished = core.store.plan(plan).unwrap();
    assert!(
        finished.iter().all(|task| task.status == "approved"),
        "{finished:?}"
    );
    let events = core.store.events_since(&conversation.id, 0, 10000).unwrap();
    let starts = events
        .iter()
        .filter(|event| event.kind == "turn_started")
        .filter_map(|event| event.payload["role"].as_str())
        .collect::<Vec<_>>();
    let extra = starts
        .iter()
        .position(|role| **role == format!("worker:{}", finished[1].id))
        .unwrap();
    let downstream = starts
        .iter()
        .position(|role| **role == format!("worker:{}", finished[2].id))
        .unwrap();
    assert!(extra < downstream);
    // The first draft already has its scope; extending the running graph
    // preserves that plan rather than adding a replacement.
    assert_eq!(
        core.store
            .plans_page(&conversation.id, 0, 10)
            .unwrap()
            .total,
        1 + usize::from(sent_back_draft)
    );
}

#[test]
fn submit_plan_accepts_generated_gates_before_the_final_report() {
    let dir = tempfile::tempdir().unwrap();
    let (codex, agy) = fake_clis(dir.path());
    let plan = serde_json::json!({"tasks": [
        {"id":"t11", "title":"Implement", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Implement change", "change_kind": "code", "kind":"implementation"},
        {"id":"t12", "title":"Review", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Review change", "change_kind": "none", "kind":"analysis", "depends_on":["t11"]},
        {"id":"t13", "title":"Report", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Report checked results", "change_kind": "none", "kind":"delivery", "depends_on":["t12","code-quality","review-testing","security-performance-audit"]}
    ]});
    let source = std::fs::read_to_string(&codex).unwrap().replace(
        "if \"The plan finished. Results of each task follow.\" in prompt and \"Address the comments supplied for this turn\" not in prompt:",
        &format!("plan = json.loads({:?})\nif \"The plan finished. Results of each task follow.\" in prompt and \"Address the comments supplied for this turn\" not in prompt:",plan.to_string())
    );
    std::fs::write(&codex, source).unwrap();
    let config = config(&codex, &agy);

    let core = Core::open(&dir.path().join("state"), config).unwrap();
    let conversation = support::fixture_conversation(&core, dir.path()).unwrap();
    core.send(
        &conversation.id,
        "Report only after quality and static checks",
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(120);
    while core.store.latest_plan(&conversation.id).unwrap().is_empty() {
        assert!(
            Instant::now() < deadline,
            "generated plan was not submitted"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    core.cancel(&conversation.id);
    wait_idle(&core, &conversation.id);
    let tasks = core.store.latest_plan(&conversation.id).unwrap();
    assert!(!tasks.is_empty());
    let position = |id: &str| tasks.iter().position(|task| task.spec["id"] == id).unwrap();
    assert!(position("t12") < position("code-quality"));
    assert!(position("code-quality") < position("review-testing"));
    assert!(position("code-quality") < position("security-performance-audit"));
    assert!(position("review-testing") < position("t13"));
    assert!(position("security-performance-audit") < position("t13"));
}

#[test]
fn the_first_planner_uses_the_confirmed_scope_without_extraction() {
    let dir = tempfile::tempdir().unwrap();
    let (codex, agy) = fake_clis(dir.path());
    let core = Core::open(&dir.path().join("state"), config(&codex, &agy)).unwrap();
    let scope = "Confirm storage handling and navigation with observable evidence.";
    let conversation =
        support::fixture_conversation_with_requirements(&core, dir.path(), scope).unwrap();
    core.send(&conversation.id, "Assess storage and TUI")
        .unwrap();
    wait_idle(&core, &conversation.id);
    let events = core
        .store
        .events_since(&conversation.id, 0, 10_000)
        .unwrap();
    assert!(!events.iter().any(|event| {
        event.kind.starts_with("ledger_")
            || event.payload["role"]
                .as_str()
                .is_some_and(|role| role.starts_with("requirements-"))
    }));
    let calls = std::fs::read_to_string(dir.path().join(CALLS)).unwrap();
    assert!(calls.contains(scope));
    assert!(calls.contains("acceptance_criteria"));
    assert!(!core.store.latest_plan(&conversation.id).unwrap().is_empty());
}

#[test]
fn a_task_a_revision_changes_waits_for_its_review_instead_of_starting_on_the_old_contract() {
    let dir = tempfile::tempdir().unwrap();
    let (codex, agy) = fake_clis(dir.path());
    let release_worker = dir.path().join("release-worker");
    let started = dir.path().join("worker-started");
    let release_review = dir.path().join("release-review");
    let reviewing = dir.path().join("review-started");
    let receipt_seen = dir.path().join("orchestrator-saw-revision");
    let reviewer = std::fs::read_to_string(&agy)
        .unwrap()
        .replace(
            "else:\n    session, answer = \"worker\", \"first report for \"",
            &format!("else:\n    import os, time\n    if 'Task: Storage' in prompt:\n        open({:?}, 'w').close()\n        while not os.path.exists({:?}): time.sleep(0.01)\n    session, answer = \"worker\", \"first report for \"", started.to_string_lossy(), release_worker.to_string_lossy()),
        )
        .replace(
            "    session = \"reviewer\"\n",
            &format!("    session = \"reviewer\"\n    if 'Changed contracts and criteria' in prompt:\n        import os, time\n        open({:?}, 'w').close()\n        while not os.path.exists({:?}): time.sleep(0.01)\n", reviewing.to_string_lossy(), release_review.to_string_lossy()),
        );
    std::fs::write(&agy, reviewer).unwrap();
    let hook = r#"
if 'revise-t2' in prompt and 'Current task index for plan' in prompt:
    import re
    comment = int(re.search(r'user comment #(\d+) on', prompt, re.I)[1])
    _fixture_tool('request_replan', reason='Sharpen the TUI assessment (revise-t2)', comment_ids=[comment])
    _fixture_emit('Forwarded the change to the Planner.')
if 'revise-t2' in prompt and 'Accepted plan snapshot' in prompt:
    import re
    comment = int(re.search(r'user comment #(\d+) on', prompt, re.I)[1])
    snapshot = [_fixture_contract('t1'), _fixture_contract('t2')]
    planned = ('id', 'title', 'goal', 'kind', 'change_kind', 'depends_on', 'deferred', 'outputs', 'delivery', 'acceptance_criteria', 'section', 'summary')
    t2 = {key: value for key, value in next(t for t in snapshot if t['id'] == 't2').items() if key in planned and value is not None}
    t2['goal'] = 'Assess TUI again'
    _fixture_tool('revise_plan', base_revision=0, reason='Sharpen the TUI assessment', tasks=[t2], retire=[], addressed=[dict(id=comment, how="Sharpened the TUI assessment")])
    _fixture_emit('Revision submitted.')
"#;
    // Keep t2 dependent on t1, so its contract can be reviewed before t1 releases it.
    let record_receipt = format!(
        "if 'The Planner submitted revision ' in prompt:\n    import re\n    from pathlib import Path\n    request = re.search(r'The Planner submitted revision ([a-f0-9-]+)', prompt)[1]\n    Path({:?}).write_text(request)\n    _fixture_emit('Recorded the revision request.')\n",
        receipt_seen.to_string_lossy()
    );
    let orchestrator = std::fs::read_to_string(&codex).unwrap().replace(
        "plan = {\"tasks\": [",
        &format!("{record_receipt}{hook}\nplan = {{\"tasks\": ["),
    );
    std::fs::write(&codex, orchestrator).unwrap();
    let config = config(&codex, &agy);

    let core = Core::open(&dir.path().join("state"), config).unwrap();
    let _worker_release_on_drop = common::ReleaseOnDrop(release_worker.clone());
    let _review_release_on_drop = common::ReleaseOnDrop(release_review.clone());
    let conversation = support::fixture_conversation(&core, dir.path()).unwrap();
    core.send(&conversation.id, "Assess storage and TUI")
        .unwrap();
    accept_latest_reviewed_plan(&core, &conversation.id);
    let deadline = Instant::now() + Duration::from_secs(120);
    while !started.exists() {
        assert!(Instant::now() < deadline, "worker did not start");
        std::thread::sleep(Duration::from_millis(10));
    }
    let plan = core.store.latest_plan(&conversation.id).unwrap()[0]
        .plan_id
        .clone();
    let deadline = Instant::now() + Duration::from_secs(120);
    let wait_for = |done: &dyn Fn() -> bool, what: &str| {
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    wait_for(&|| started.exists(), "t1 did not start");
    let comment = core
        .comment_scoped(&conversation.id, Some(&plan), "task:t2", "revise-t2")
        .unwrap();
    wait_for(&|| reviewing.exists(), "the revision was not reviewed");
    wait_for(
        &|| std::fs::read_to_string(&receipt_seen).is_ok_and(|id| !id.is_empty()),
        "the Orchestrator did not get the revision ID while review was pending",
    );
    let request = std::fs::read_to_string(receipt_seen).unwrap();
    assert!(
        core.store
            .comments(&conversation.id, "open")
            .unwrap()
            .iter()
            .any(|entry| entry.id == comment.id)
    );
    assert!(
        core.store
            .events_since(&conversation.id, 0, 10000)
            .unwrap()
            .iter()
            .any(|event| {
                event.kind == "plan_remediation_requested"
                    && event.payload["receipt"]["request"] == request
                    && event.payload["receipt"]["state"] == "reviewing"
            })
    );
    std::fs::write(&release_worker, "go").unwrap();
    let status = |id: &str| {
        core.store
            .plan(&plan)
            .unwrap()
            .into_iter()
            .find(|task| task.spec["id"] == id)
            .unwrap()
    };
    wait_for(&|| status("t1").status == "approved", "t1 was not approved");
    // The slot is free, but t2's contract is under review.
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(status("t2").status, "queued");
    std::fs::write(&release_review, "go").unwrap();
    wait_idle(&core, &conversation.id);
    assert!(
        core.store
            .comments(&conversation.id, "resolved")
            .unwrap()
            .iter()
            .any(|entry| entry.id == comment.id)
    );
    let t2 = status("t2");
    assert_eq!(t2.status, "approved", "{t2:?}");
    assert_eq!(t2.spec["goal"], "Assess TUI again");
    let starts = core
        .store
        .events_since(&conversation.id, 0, 10000)
        .unwrap()
        .into_iter()
        .filter(|event| {
            event.kind == "turn_started" && event.payload["role"] == format!("worker:{}", t2.id)
        })
        .count();
    assert_eq!(starts, 1, "t2 started on the old contract");
}

#[test]
fn interrupted_final_audit_reconciles_committed_handoff() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("result.txt"), "initial integrated result\n").unwrap();

    let (codex, agy) = fake_clis(dir.path());
    let marker = dir.path().join("audit-started");
    let release = dir.path().join("release-audit");
    let _release_guard = common::ReleaseOnDrop(release.clone());

    let codex_script = std::fs::read_to_string(&codex).unwrap().replace(
        r#""change_kind": "none", "kind": "architecture""#,
        r#""change_kind": "none", "kind": "architecture", "outputs": ["result.txt"]"#,
    );
    assert!(codex_script.contains(r#""outputs": ["result.txt"]"#));
    std::fs::write(&codex, codex_script).unwrap();

    let agy_script = std::fs::read_to_string(&agy).unwrap();
    let needle = "if any(marker in prompt for marker in REVIEW):\n";
    assert!(agy_script.contains(needle));
    let agy_script = agy_script.replace(
        needle,
        &format!(
            "{needle}    if 'independent delivery auditor' in prompt:\n        import os, time\n        open({marker:?}, 'w').close()\n        while not os.path.exists({release:?}): time.sleep(0.01)\n"
        ),
    );
    std::fs::write(&agy, agy_script).unwrap();

    let base_state = dir.path().join("state-base");
    let cfg = config(&codex, &agy);
    let core = Core::open(&base_state, cfg.clone()).unwrap();
    let conversation = support::fixture_conversation(&core, &project).unwrap();
    core.send(&conversation.id, "Assess storage and TUI")
        .unwrap();
    accept_latest_reviewed_plan(&core, &conversation.id);

    let deadline = Instant::now() + Duration::from_secs(120);
    while !marker.exists() {
        assert!(Instant::now() < deadline, "audit did not reach barrier");
        std::thread::sleep(Duration::from_millis(10));
    }

    let approved_before = core.store.latest_plan(&conversation.id).unwrap();
    assert!(approved_before.iter().all(|t| t.status == "approved"));
    let plan_id = approved_before[0].plan_id.clone();
    let audit_turn = core
        .store
        .last_turn(&conversation.id, "auditor")
        .unwrap()
        .expect("auditor turn started");
    let binding: String = {
        let conn = Connection::open(base_state.join("core.db")).unwrap();
        conn.query_row(
            "SELECT binding FROM turn_assignments WHERE turn_id=?1",
            [&audit_turn.id],
            |row| row.get(0),
        )
        .unwrap()
    };

    let read_calls = || -> Vec<Value> {
        std::fs::read_to_string(dir.path().join(CALLS))
            .unwrap_or_default()
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    };
    let count_role_calls = |calls: &[Value]| -> (usize, usize) {
        let mut auditor = 0;
        let mut task_agents = 0;
        for call in calls {
            let prompt = call["args"]
                .as_array()
                .and_then(|a| a.last())
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            if prompt.contains("independent delivery auditor") {
                auditor += 1;
            } else if prompt.contains("independent Task Reviewer")
                || prompt.contains("Task: Storage")
                || prompt.contains("Task: TUI")
            {
                task_agents += 1;
            }
        }
        (auditor, task_agents)
    };

    let snapshot_db = |name: &str| -> PathBuf {
        let dst_dir = dir.path().join(name);
        std::fs::create_dir_all(&dst_dir).unwrap();
        std::fs::set_permissions(&dst_dir, PermissionsExt::from_mode(0o700)).unwrap();
        let dst_path = dst_dir.join("core.db");
        let src = Connection::open(base_state.join("core.db")).unwrap();
        src.execute("VACUUM INTO ?1", [dst_path.to_str().unwrap()])
            .unwrap();
        let dst = Connection::open(&dst_path).unwrap();
        dst.execute("UPDATE turns SET pid=NULL WHERE status='running'", [])
            .unwrap();
        fn copy_tree(src: &Path, dst: &Path) {
            std::fs::create_dir_all(dst).unwrap();
            std::fs::set_permissions(dst, PermissionsExt::from_mode(0o700)).unwrap();
            for entry in std::fs::read_dir(src).unwrap() {
                let entry = entry.unwrap();
                let target = dst.join(entry.file_name());
                let kind = entry.file_type().unwrap();
                if kind.is_dir() {
                    copy_tree(&entry.path(), &target);
                } else if kind.is_file() {
                    std::fs::copy(entry.path(), target).unwrap();
                }
            }
        }
        for name in ["session-content", "task-state"] {
            let src_sub = base_state.join(name);
            if src_sub.exists() {
                copy_tree(&src_sub, &dst_dir.join(name));
            }
        }
        dst_dir
    };

    let open_state = |state: &Path| Connection::open(state.join("core.db")).unwrap();
    let finish_auditor_turn = |db: &Connection| {
        db.execute(
            "UPDATE turns SET status='done',finished_ms=1 WHERE id=?1",
            [&audit_turn.id],
        )
        .unwrap();
    };
    let save_audit_event = |state: &Path, payload: Value| -> i64 {
        let db = open_state(state);
        finish_auditor_turn(&db);
        db.execute(
            "INSERT INTO events(conversation_id,plan_id,kind,payload,created_ms)
             VALUES(?1,?2,'audit',?3,1)",
            params![conversation.id, plan_id, payload.to_string()],
        )
        .unwrap();
        db.last_insert_rowid()
    };
    let automatic_audit = |approved: bool, report: &str| {
        json!({
            "plan": plan_id,
            "binding": binding,
            "approved": approved,
            "automatic": true,
            "findings": [],
            "report": report
        })
    };
    let continue_held = |core: &Arc<Core>| {
        assert!(core.store.paused(&conversation.id).unwrap());
        core.pause(&conversation.id, false).unwrap();
        wait_idle(core, &conversation.id);
    };
    let events_of = |core: &Core| {
        core.store
            .events_since(&conversation.id, 0, 10_000)
            .unwrap()
    };
    let count_of = |core: &Core, kind: &str| {
        events_of(core)
            .iter()
            .filter(|event| event.kind == kind)
            .count()
    };
    let assert_one_handoff = |core: &Core| {
        let events = events_of(core);
        let audit = events.iter().find(|event| event.kind == "audit").unwrap();
        for kind in ["audit", "plan_report_published", "plan_report_replied"] {
            assert_eq!(count_of(core, kind), 1, "{kind}: {events:?}");
        }
        let published = events
            .iter()
            .find(|event| event.kind == "plan_report_published")
            .unwrap();
        assert_eq!(published.payload["audit"], audit.seq);
    };
    let assert_tasks_untouched = |core: &Core, calls_before: &[Value]| {
        assert_eq!(
            count_role_calls(&read_calls()).1,
            count_role_calls(calls_before).1
        );
        assert_eq!(
            core.store.latest_plan(&conversation.id).unwrap(),
            approved_before
        );
    };
    let new_auditors = |calls_before: &[Value]| {
        count_role_calls(&read_calls()).0 - count_role_calls(calls_before).0
    };

    let state_terminal = snapshot_db("state-terminal");
    let state_audit_event = snapshot_db("state-audit-event");
    let state_failed_audit = snapshot_db("state-failed-audit");
    let state_handoff = snapshot_db("state-handoff");
    let state_binding = snapshot_db("state-binding");
    let state_config = snapshot_db("state-config");
    let state_legacy = snapshot_db("state-legacy");
    let state_superseded = snapshot_db("state-superseded");
    let state_unstarted = snapshot_db("state-unstarted");

    let state_cancelled_approved = snapshot_db("state-cancelled-approved");
    let state_cancelled_rejected = snapshot_db("state-cancelled-rejected");

    std::fs::write(&release, "go").unwrap();
    wait_completed(&core, &conversation.id);
    let calls_before_independent = read_calls().len();
    let independent = core
        .plan_report(&conversation.id, &plan_id, &AtomicBool::new(false))
        .unwrap();
    assert!(independent.contains("Independent audit"), "{independent}");
    let calls_after_independent = read_calls();
    assert_eq!(
        calls_after_independent.len(),
        calls_before_independent + 1,
        "ordinary independent re-audit must launch a fresh auditor call: independent={independent} last audit={:?}",
        core.store
            .events_since(&conversation.id, 0, 10_000)
            .unwrap()
            .iter()
            .rev()
            .find(|event| event.kind == "audit")
    );
    let indep_args = calls_after_independent.last().unwrap()["args"]
        .as_array()
        .unwrap();
    assert!(
        !indep_args
            .iter()
            .any(|arg| arg.as_str().is_some_and(|s| s == "--resume")),
        "ordinary independent re-audit must not resume a prior session: {indep_args:?}"
    );
    drop(core);

    {
        open_state(&state_terminal)
            .execute(
                "INSERT INTO agent_results(turn_id,result) VALUES(?1,?2)",
                params![
                    audit_turn.id,
                    json!({
                        "type": "review",
                        "report": "committed terminal auditor report",
                        "verdict": {
                            "approved": true,
                            "findings": [],
                            "coverage": {},
                            "resolved": [],
                            "resolution_evidence": {}
                        }
                    })
                    .to_string()
                ],
            )
            .unwrap();

        let calls = read_calls();
        let core = Core::open_with(&state_terminal, cfg.clone(), Startup::Hold).unwrap();
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(read_calls().len(), calls.len());
        continue_held(&core);

        assert_eq!(new_auditors(&calls), 0);
        assert_tasks_untouched(&core, &calls);
        assert_one_handoff(&core);
        let events = events_of(&core);
        let audit = events.iter().find(|event| event.kind == "audit").unwrap();
        assert_eq!(audit.payload["binding"], binding);
        assert_eq!(audit.payload["report"], "committed terminal auditor report");
    }

    {
        save_audit_event(
            &state_audit_event,
            automatic_audit(true, "already persisted audit"),
        );
        let calls = read_calls();
        let core = Core::open_with(&state_audit_event, cfg.clone(), Startup::Hold).unwrap();
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(read_calls().len(), calls.len());
        continue_held(&core);

        assert_eq!(new_auditors(&calls), 0);
        assert_tasks_untouched(&core, &calls);
        assert_one_handoff(&core);
    }

    {
        let audit_seq = save_audit_event(
            &state_handoff,
            automatic_audit(true, "already handed off audit"),
        );
        let db = open_state(&state_handoff);
        db.execute(
            "INSERT INTO messages(conversation_id,author,text,created_ms) VALUES(?1,'runtime',?2,2)",
            params![
                conversation.id,
                "The plan finished. Results of each task follow.\nfixed report"
            ],
        )
        .unwrap();
        db.execute(
            "INSERT INTO events(conversation_id,plan_id,kind,payload,created_ms)
             VALUES(?1,?2,'plan_report_published',?3,2)",
            params![
                conversation.id,
                plan_id,
                json!({"message": db.last_insert_rowid(), "audit": audit_seq}).to_string(),
            ],
        )
        .unwrap();
        drop(db);

        let calls = read_calls();
        let core = Core::open_with(&state_handoff, cfg.clone(), Startup::Hold).unwrap();
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(read_calls().len(), calls.len());
        continue_held(&core);

        assert_eq!(new_auditors(&calls), 0);
        assert_tasks_untouched(&core, &calls);
        assert_one_handoff(&core);
    }

    {
        let mut stale = automatic_audit(false, "stale negative verdict");
        stale["findings"] =
            json!([{"severity":"high","issue":"stale finding","where":"result.txt:1"}]);
        save_audit_event(&state_binding, stale);

        std::fs::write(project.join("result.txt"), "mutated integrated result\n").unwrap();
        let calls = read_calls();
        let core = Core::open_with(&state_binding, cfg.clone(), Startup::Hold).unwrap();
        continue_held(&core);

        assert_eq!(new_auditors(&calls), 1);
        assert_tasks_untouched(&core, &calls);
        let events = events_of(&core);
        assert!(events.iter().any(|event| {
            event.kind == "notice"
                && event.payload["text"].as_str().is_some_and(|text| {
                    text.contains("changed since the previous final audit started")
                })
        }));
        let latest = events.iter().rev().find(|e| e.kind == "audit").unwrap();
        assert_eq!(latest.payload["approved"], true);
        assert_ne!(latest.payload["binding"], binding);
        std::fs::write(project.join("result.txt"), "initial integrated result\n").unwrap();
    }

    {
        open_state(&state_config)
            .execute(
                "UPDATE turns SET session_id='AUDIT-ORIG' WHERE id=?1",
                [&audit_turn.id],
            )
            .unwrap();
        let mut updated_cfg = cfg.clone();
        updated_cfg.profiles.get_mut("agent").unwrap().model = Some("changed-audit-model".into());

        let calls = read_calls();
        let core = Core::open_with(&state_config, updated_cfg, Startup::Hold).unwrap();
        continue_held(&core);

        assert_eq!(new_auditors(&calls), 1);
        assert_tasks_untouched(&core, &calls);
        let after = read_calls();
        let args = after[calls.len()..]
            .iter()
            .find(|call| count_role_calls(std::slice::from_ref(*call)).0 == 1)
            .and_then(|call| call["args"].as_array())
            .expect("fresh auditor call");
        assert!(args.iter().any(|arg| arg == "changed-audit-model"));
        assert!(!args.iter().any(|arg| arg == "AUDIT-ORIG"));
        assert!(events_of(&core).iter().any(|event| {
            event.kind == "notice"
                && event.payload["text"].as_str().is_some_and(|text| {
                    text.contains("Starting a new auditor session with the retained context")
                })
        }));
    }

    {
        save_audit_event(
            &state_legacy,
            json!({"plan": plan_id, "binding": binding, "approved": true}),
        );
        let calls = read_calls().len();
        let core = Core::open_with(&state_legacy, cfg.clone(), Startup::Hold).unwrap();
        assert!(!core.store.paused(&conversation.id).unwrap());
        wait_idle(&core, &conversation.id);
        assert_eq!(read_calls().len(), calls);
        assert_eq!(count_of(&core, "plan_report_published"), 0);
    }

    {
        let db = open_state(&state_superseded);
        db.execute(
            "UPDATE turns SET session_id='AUDIT-ORIG' WHERE id=?1",
            [&audit_turn.id],
        )
        .unwrap();
        db.execute(
            "INSERT INTO events(conversation_id,plan_id,kind,payload,created_ms)
             VALUES(?1,?2,'audit',?3,1)",
            params![
                conversation.id,
                plan_id,
                json!({
                    "plan": plan_id,
                    "binding": "superseded",
                    "approved": false,
                    "automatic": true,
                })
                .to_string(),
            ],
        )
        .unwrap();
        drop(db);

        let calls = read_calls();
        let core = Core::open_with(&state_superseded, cfg.clone(), Startup::Hold).unwrap();
        continue_held(&core);

        assert_eq!(new_auditors(&calls), 1);
        assert_tasks_untouched(&core, &calls);
        assert!(read_calls()[calls.len()..].iter().any(|call| {
            call["args"]
                .as_array()
                .is_some_and(|args| args.iter().any(|arg| arg == "AUDIT-ORIG"))
        }));
        let events = events_of(&core);
        let latest = events.iter().rev().find(|e| e.kind == "audit").unwrap();
        assert_eq!(latest.payload["binding"], binding);
    }

    {
        let db = open_state(&state_unstarted);
        db.execute(
            "DELETE FROM turn_assignments WHERE turn_id=?1",
            [&audit_turn.id],
        )
        .unwrap();
        finish_auditor_turn(&db);
        let reopened = db
            .execute(
                "UPDATE interruption_claims SET disposition='pending',settled_ms=NULL
                 WHERE claim_key=?1",
                [format!("audit:{plan_id}:")],
            )
            .unwrap();
        assert_eq!(
            reopened, 1,
            "the runner claims the audit before starting it"
        );
        drop(db);

        let calls = read_calls();
        let core = Core::open_with(&state_unstarted, cfg.clone(), Startup::Hold).unwrap();
        continue_held(&core);

        assert_eq!(new_auditors(&calls), 1);
        assert_tasks_untouched(&core, &calls);
        assert_one_handoff(&core);
        assert!(!events_of(&core).iter().any(|event| {
            event.kind == "notice"
                && event.payload["text"].as_str().is_some_and(|text| {
                    text.contains("changed since the previous final audit started")
                })
        }));
    }

    {
        let mut failed = automatic_audit(false, "");
        failed["error"] = json!("the provider request was cancelled upstream");
        save_audit_event(&state_failed_audit, failed);
        let calls = read_calls();
        let core = Core::open_with(&state_failed_audit, cfg.clone(), Startup::Hold).unwrap();
        continue_held(&core);

        assert_eq!(new_auditors(&calls), 0);
        assert_tasks_untouched(&core, &calls);
        assert_one_handoff(&core);
    }

    for (state, approved) in [
        (&state_cancelled_approved, true),
        (&state_cancelled_rejected, false),
    ] {
        save_audit_event(state, automatic_audit(approved, "saved before cancel"));
        let calls = read_calls();
        let core = Core::open_with(state, cfg.clone(), Startup::Hold).unwrap();
        core.cancel(&conversation.id);
        continue_held(&core);
        core.pause(&conversation.id, true).unwrap();
        core.pause(&conversation.id, false).unwrap();
        wait_idle(&core, &conversation.id);

        assert_eq!(read_calls().len(), calls.len());
        assert_eq!(count_of(&core, "plan_report_published"), 0);
        assert_eq!(count_of(&core, "plan_report_replied"), 0);
        let events = events_of(&core);
        let cancelled = events.iter().rev().find(|e| e.kind == "audit").unwrap();
        assert_eq!(cancelled.payload["cancelled"], true);
        assert!(
            cancelled.payload["error"]
                .as_str()
                .unwrap()
                .contains("cancelled")
        );

        core.resume_plan(&conversation.id, &plan_id).unwrap();
        wait_idle(&core, &conversation.id);
        assert_eq!(new_auditors(&calls), 1, "a retry audits again");
        assert_tasks_untouched(&core, &calls);
        assert_eq!(count_of(&core, "plan_report_published"), 1);
    }
}
