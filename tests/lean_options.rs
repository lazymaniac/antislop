mod common;
mod support;

use antislop::{
    config::Config,
    lean::{
        Core, RecoveryAction, Startup, TaskRecoveryRequest,
        store::{AgentMessage, Mail, Task, Turn},
        tasks::{self, TaskContract},
    },
};
use rusqlite::{Connection, params};
use serde_json::{Map, Value, json};
use std::{
    collections::HashSet,
    fmt::Display,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use uuid::Uuid;

fn writer(id: &str) -> Value {
    json!({"id":id,"title":id,"acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Implement selected format","change_kind": "code", "kind":"implementation","open_decisions":["Choose output format"],"reviewer":{"summary": "selected format"}})
}

fn run(
    plan: Value,
    team: tasks::Team,
    report: &str,
    implementation: &str,
    claim: &str,
) -> (Vec<antislop::lean::store::Task>, Vec<Value>, Vec<Value>) {
    run_with_requirement(plan, team, report, implementation, claim, "A")
}

fn run_with_requirement(
    plan: Value,
    team: tasks::Team,
    report: &str,
    implementation: &str,
    claim: &str,
    required_format: &str,
) -> (Vec<antislop::lean::store::Task>, Vec<Value>, Vec<Value>) {
    run_scenario(
        plan,
        team,
        report,
        implementation,
        claim,
        required_format,
        "",
    )
}

fn run_scenario(
    plan: Value,
    team: tasks::Team,
    report: &str,
    implementation: &str,
    claim: &str,
    required_format: &str,
    scenario: &str,
) -> (Vec<antislop::lean::store::Task>, Vec<Value>, Vec<Value>) {
    run_scenario_with_team(
        plan,
        team,
        report,
        implementation,
        claim,
        required_format,
        scenario,
    )
}

fn run_scenario_with_team(
    plan: Value,
    team: tasks::Team,
    report: &str,
    implementation: &str,
    claim: &str,
    required_format: &str,
    scenario: &str,
) -> (Vec<antislop::lean::store::Task>, Vec<Value>, Vec<Value>) {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    std::fs::write(project.join("required-format.txt"), required_format).unwrap();
    for args in [
        vec!["init", "--quiet", "-b", "main"],
        vec!["add", "required-format.txt"],
        vec![
            "-c",
            "user.name=fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "initial",
        ],
    ] {
        let out = Command::new("git")
            .arg("-C")
            .arg(&project)
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    common::runtime_environment(&project);
    let authored_ids: HashSet<String> = plan["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|task| task["id"].as_str().map(str::to_owned))
        .collect();
    std::fs::write(
        dir.path().join("settings.json"),
        json!({"plan":plan,"report":report,"implementation":implementation,"claim":claim,"scenario":scenario})
            .to_string(),
    )
    .unwrap();
    let codex = dir.path().join("codex");
    let agy = dir.path().join("agy");
    for path in [&codex, &agy] {
        common::install_probe_cli(path, include_str!("common/options_cli.py"));
    }
    let config = common::fixture_config_toml(&codex, Some(&agy))
        .replace("local_commits = true", "local_commits = false");
    let core = Core::open(
        &project.join(".antislop"),
        Config::from_toml(&config).unwrap(),
    )
    .unwrap();
    let conversation = support::fixture_conversation(&core, &project).unwrap();
    {
        // Integration tests exercise the Core scheduler directly, so seed the
        // same persisted user choice that the daemon's select_team action writes.
        Connection::open(project.join(".antislop/core.db"))
            .unwrap()
            .execute(
                "INSERT INTO teams(conversation_id,team,reason,version,updated_ms,user_selected,origin) VALUES(?1,?2,?3,?4,0,1,'user')",
                params![conversation.id, team.name(), "Selected in integration fixture", tasks::TEAM_VERSION],
            )
            .unwrap();
    }
    let mut accepted_plans = HashSet::new();
    let mut idle = || {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            for plan in core
                .store
                .events_since(&conversation.id, 0, 10_000)
                .unwrap()
                .into_iter()
                .filter(|event| {
                    event.kind == "plan_proposed" && event.payload["review"]["approved"] == true
                })
                .filter_map(|event| event.payload["plan"].as_str().map(str::to_owned))
            {
                if accepted_plans.insert(plan.clone()) {
                    core.resume_plan(&conversation.id, &plan).unwrap();
                }
            }
            if core.is_idle(&conversation.id) {
                break;
            }
            if implementation == "B" && scenario.is_empty() {
                // This oracle always rejects B. Verify repeated independent
                // rejection, then exercise explicit cancellation instead of
                // waiting for a removed runtime round limit.
                let rejected = std::fs::read_to_string(dir.path().join("calls.jsonl"))
                    .unwrap_or_default()
                    .lines()
                    .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                    .filter(|call| call["reviewed"] == "w" && call["approved"] == false)
                    .count();
                if rejected >= 2 {
                    core.cancel(&conversation.id);
                }
            }
            assert!(Instant::now() < deadline, "runtime timeout");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    core.send(&conversation.id, "Implement selected format")
        .unwrap();
    if !scenario.starts_with("mail-") {
        idle();
    }
    if scenario.starts_with("mail-") {
        let deadline = Instant::now() + Duration::from_secs(120);
        while !dir.path().join("mail-ready").exists() {
            assert!(
                Instant::now() < deadline,
                "worker never reached mail barrier"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        let plan = core.store.latest_plan(&conversation.id).unwrap();
        let task = core.task(&plan[0].plan_id, "w").unwrap();
        let role = format!("worker:{}", task.id);
        core.store
            .add_mail(
                &conversation.id,
                &role,
                &Mail {
                    id: 0,
                    sender: "user".into(),
                    recipient: "w".into(),
                    kind: "message".into(),
                    text: "MAIL-CYCLE-SENTINEL".into(),
                    created_ms: 0,
                    delivered_turn: None,
                    delivered_ms: None,
                    state: "queued".into(),
                },
            )
            .unwrap();
        std::fs::write(dir.path().join("mail-release"), "go").unwrap();
    }
    idle();
    let plan = core.store.latest_plan(&conversation.id).unwrap();
    assert!(
        !plan.is_empty(),
        "planning produced no tasks: {:?}",
        core.store.events_since(&conversation.id, 0, 100).unwrap()
    );
    if scenario.starts_with("resume-") {
        let stopped = core.task(&plan[0].plan_id, "w").unwrap();
        assert_eq!(stopped.status, "waiting", "{stopped:?}");
        core.resume_plan(&conversation.id, &stopped.plan_id)
            .unwrap();
        idle();
    }
    let tasks = core.store.latest_plan(&conversation.id).unwrap();
    let branch = support::session_branch(&core, &conversation.id);
    let integration_worktree = support::session_worktree_if_present(&project, &branch);

    for task in tasks.iter().filter(|task| {
        authored_ids.contains(task.spec["id"].as_str().unwrap_or_default())
            && task.spec["change_kind"]
                .as_str()
                .is_some_and(|kind| kind != "none")
    }) {
        let relative = format!("result-{}.txt", task.spec["id"].as_str().unwrap());
        let file = integration_worktree
            .as_ref()
            .map(|path| path.join(&relative));
        let delivered = match file.as_ref().map(std::fs::read_to_string).transpose() {
            Ok(Some(text)) => Some(text),
            Ok(None) => None,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => panic!("could not inspect integrated {relative}: {error}"),
        }
        .or_else(|| {
            let output = Command::new("git")
                .arg("-C")
                .arg(&project)
                .args(["show", &format!("{branch}:{relative}")])
                .output()
                .unwrap();
            output
                .status
                .success()
                .then(|| String::from_utf8(output.stdout).unwrap())
        });
        if task.status == "approved" {
            let expected = if implementation == "selected" {
                "A"
            } else {
                implementation
            };
            assert_eq!(
                delivered.unwrap_or_else(|| {
                    panic!(
                        "missing integrated authored output {} for {task:?}",
                        relative
                    )
                }),
                expected
            );
        } else {
            assert!(delivered.is_none(), "rejected implementation must not land");
        }
    }
    let calls = std::fs::read_to_string(dir.path().join("calls.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let events = core
        .store
        .events_since(&conversation.id, 0, 10000)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == "task")
        .map(|e| e.payload)
        .collect();
    (tasks, calls, events)
}

const REPORT: &str = "A: direct; B: index. Criteria: correctness, complexity. B adds needless state. Selected evidence: direct covers required format.\nSelected: A";

#[test]
fn orchestrator_plan_is_completed_before_each_writer_runs() {
    for team in [tasks::Team::SmallChange, tasks::Team::Refactoring] {
        let (stored, calls, events) =
            run(json!({"tasks":[writer("w")]}), team, REPORT, "selected", "");
        let specs: Vec<TaskContract> = stored
            .iter()
            .map(|t| serde_json::from_value(t.spec.clone()).unwrap())
            .collect();
        assert_eq!(tasks::with_options(specs.clone()), specs);
        let input: Vec<TaskContract> = vec![serde_json::from_value(writer("w")).unwrap()];
        let normalize = |input| tasks::with_options(tasks::with_team_gates(input, team));
        assert_eq!(normalize(input.clone()), normalize(input));
        assert!(
            specs
                .iter()
                .filter(|t| t.change_kind.has_delivery())
                .count()
                > 1
        );
        for spec in specs.iter().filter(|t| t.change_kind.has_delivery()) {
            let writer_row = stored.iter().find(|t| t.spec["id"] == spec.id).unwrap();
            if spec.quality_gate {
                assert!(
                    specs
                        .iter()
                        .all(|option| option.options_for.as_deref() != Some(&spec.id))
                );
            } else {
                let option = specs
                    .iter()
                    .find(|option| option.options_for.as_deref() == Some(&spec.id))
                    .unwrap();
                assert!(spec.depends_on.contains(&option.id));
                assert!(!option.change_kind.has_delivery());
                let option_row = stored
                    .iter()
                    .find(|task| task.spec["id"] == option.id)
                    .unwrap();
                let done = events
                    .iter()
                    .position(|event| {
                        event["task"] == option_row.id && event["status"] == "approved"
                    })
                    .expect("options must be approved");
                let choice = &events[done]["feedback"]["selection"];
                assert!(
                    choice["approach"]
                        .as_str()
                        .is_some_and(|text| !text.is_empty())
                );
                assert_eq!(
                    choice["rationale"],
                    "The focused approach satisfies this local contract"
                );
                let mut view = antislop::lean::tui::view::View::default();
                view.apply(
                    &json!({"seq":1,"kind":"plan_proposed","payload":{"plan":"fixture",
                    "tasks":stored.iter().map(|task| task.spec.clone()).collect::<Vec<_>>()}}),
                );
                view.apply(&json!({"seq":2,"kind":"task","payload":events[done]}));
                assert!(view.cards.iter().any(|card| matches!(card,
                    antislop::lean::tui::TranscriptCard::System { title,text,.. }
                    if title.starts_with("Selected approach:") && text == choice["user_summary"].as_str().unwrap()
                        && !text.contains("The focused approach satisfies this local contract"))));
                let start = events
                    .iter()
                    .position(|event| {
                        event["task"] == writer_row.id && event["status"] == "working"
                    })
                    .unwrap();
                assert!(done < start);
            }
            assert_eq!(
                writer_row.status, "approved",
                "{}: {:?}",
                spec.id, writer_row.report
            );
            // The generated gates are absent from the planner input. Check their
            // own file bytes and reviewer observations, not just prompt wording.
            let written = calls.iter().find(|c| c["written"] == spec.id).unwrap();
            assert_eq!(written["actual"], "A");
            let reviewed = calls.iter().find(|c| c["reviewed"] == spec.id).unwrap();
            assert_eq!(reviewed["files"][format!("result-{}.txt", spec.id)], "A");
            assert_eq!(reviewed["approved"], true);
            let worker = calls
                .iter()
                .find(|c| c["worker"] == true && c["task"] == spec.id)
                .unwrap()["prompt"]
                .as_str()
                .unwrap();
            if spec.quality_gate {
                assert!(!worker.contains("selected_approach"));
            } else {
                assert_selected_input(worker);
            }
            let reviewer = calls
                .iter()
                .find(|c| c["worker"] == false && c["task"] == spec.id)
                .unwrap()["prompt"]
                .as_str()
                .unwrap();
            if spec.quality_gate {
                assert!(!reviewer.contains("selected_approach"));
            } else {
                assert_selected_input(reviewer);
            }
        }
        let prompt = calls.iter().find(|c| c["task"] == "w-options").unwrap()["prompt"]
            .as_str()
            .unwrap();
        for text in [
            "Explain if only one variant is feasible",
            "exclude variants that violate requirements",
            "End with select",
        ] {
            assert!(prompt.contains(text), "{text}");
        }
    }
}

#[test]
fn options_worker_review_and_repair_rounds_share_one_checkout_in_role_order() {
    let (stored, calls, _) = run_scenario(
        json!({"tasks":[writer("w")]}),
        tasks::Team::SmallChange,
        REPORT,
        "A",
        "",
        "A",
        "shared-worktree-repair",
    );
    let options = stored
        .iter()
        .find(|task| task.spec["kind"] == "options")
        .unwrap();
    let writer_task = stored.iter().find(|task| task.spec["id"] == "w").unwrap();
    assert_eq!(options.status, "approved");
    assert_eq!(writer_task.status, "approved");

    let role_calls: Vec<_> = calls
        .iter()
        .filter(|call| {
            (call["worker"].as_bool() == Some(true)
                && (call["task"] == "w" || call["task"] == "w-options"))
                || call["reviewed"]
                    .as_str()
                    .is_some_and(|task| task == "w" || task == "w-options")
        })
        .collect();
    let worker_calls: Vec<_> = role_calls
        .iter()
        .enumerate()
        .filter(|(_, call)| call["worker"] == true)
        .collect();
    assert_eq!(worker_calls.len(), 3);
    assert_eq!(worker_calls[0].1["task"], "w-options");
    assert_eq!(worker_calls[1].1["task"], "w");
    assert_eq!(worker_calls[2].1["task"], "w");
    let option_review = role_calls
        .iter()
        .position(|call| call["reviewed"] == options.spec["id"])
        .unwrap();
    let writer_reviews: Vec<_> = role_calls
        .iter()
        .enumerate()
        .filter(|(_, call)| call["reviewed"] == "w")
        .collect();
    assert!(!writer_reviews.is_empty());
    assert!(worker_calls[0].0 < option_review);
    assert!(option_review < worker_calls[1].0);
    assert!(writer_reviews[0].0 > worker_calls[1].0);
    assert!(writer_reviews[0].0 < worker_calls[2].0);
    assert!(writer_reviews[1].0 > worker_calls[2].0);
    assert!(writer_reviews[0].1["approved"] == false);
    assert!(writer_reviews.last().unwrap().1["approved"] == true);

    let checkout = role_calls[0]["cwd"].as_str().unwrap();
    assert!(checkout.contains("worktrees"));
    assert!(
        role_calls.iter().all(|call| call["cwd"] == checkout),
        "role cwd values: {:?}",
        role_calls
            .iter()
            .map(|call| (
                call.get("worker"),
                call.get("task"),
                call.get("reviewed"),
                call.get("cwd")
            ))
            .collect::<Vec<_>>()
    );
    assert_eq!(writer_reviews[0].1["files"]["result-w.txt"], "B");
    assert_eq!(
        writer_reviews.last().unwrap().1["files"]["result-w.txt"],
        "A"
    );
}

#[test]
fn shared_analysis_never_substitutes_for_dedicated_options() {
    let mut w = writer("w");
    w["depends_on"] = json!(["shared"]);
    let mut x = writer("x");
    x["depends_on"] = json!(["shared", "w"]);
    let (stored, calls, _) = run(
        json!({"tasks":[{"id":"shared","title":"shared","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Compare formats","change_kind": "none", "kind":"options","reviewer":{"summary": "selection"}},w,x]}),
        tasks::Team::SmallChange,
        REPORT,
        "A",
        "",
    );
    assert_eq!(stored.len(), 7);
    for id in ["w", "x"] {
        let local = stored.iter().find(|t| t.spec["options_for"] == id).unwrap();
        let target = stored.iter().find(|t| t.spec["id"] == id).unwrap();
        assert!(
            target.spec["depends_on"]
                .as_array()
                .unwrap()
                .contains(&local.spec["id"])
        );
        let prompt = calls
            .iter()
            .find(|c| c["worker"] == true && c["task"] == id)
            .unwrap()["prompt"]
            .as_str()
            .unwrap();
        assert_selected_input(prompt);
        assert!(!prompt.contains(REPORT));
    }
}

#[test]
fn only_reviewer_verdict_can_approve_worker_claims_and_departures() {
    let departure = r#"Departure: {"variant":"B","justification":"A violates the format required by the repository contract","evidence":"required-format.txt"}"#;
    for (claim, required_format, approved) in [
        (departure, "B", false),
        // Same claim, different actual evidence: the reviewer must reject it.
        (departure, "A", false),
        (
            r#"Departure: {"variant":"B","justification":"","evidence":"required-format.txt"}"#,
            "B",
            false,
        ),
        (
            r#"Departure: {"variant":"B","justification":"A cannot satisfy the contract","evidence":"missing.txt"}"#,
            "B",
            false,
        ),
        ("I prefer B", "A", false),
        ("", "A", false),
    ] {
        let (stored, calls, events) = run_with_requirement(
            json!({"tasks":[writer("w")]}),
            tasks::Team::SmallChange,
            REPORT,
            "B",
            claim,
            required_format,
        );
        let task = stored.iter().find(|t| t.spec["id"] == "w").unwrap();
        assert_eq!(task.status == "approved", approved, "{task:?}");
        assert_eq!(
            calls.iter().find(|c| c["written"] == "w").unwrap()["actual"],
            "B"
        );
        let checks: Vec<_> = calls.iter().filter(|c| c["reviewed"] == "w").collect();
        assert!(!checks.is_empty());
        for check in checks {
            assert_eq!(check["files"]["result-w.txt"], "B");
            assert_eq!(check["required"], required_format);
            assert_eq!(check["approved"], approved);
        }

        let worker = calls
            .iter()
            .find(|c| c["worker"] == true && c["task"] == "w")
            .unwrap()["prompt"]
            .as_str()
            .unwrap();
        for text in [
            "ask the orchestrator with ask",
            "so options can be re-evaluated",
            "Never silently switch variants",
        ] {
            assert!(worker.contains(text), "{text}");
        }
        let reviewer = calls
            .iter()
            .find(|c| c["worker"] == false && c["task"] == "w")
            .unwrap()["prompt"]
            .as_str()
            .unwrap();
        assert!(reviewer.contains(claim));
        for text in [
            "independently compare actual files and recorded checks",
            "reviewed options",
            "the worker's declaration is not proof",
            "APPROVED. I complied",
        ] {
            assert!(reviewer.contains(text), "{text}");
        }
        if !approved {
            assert!(
                !events
                    .iter()
                    .any(|e| e["task"] == task.id && e["status"] == "approved")
            );
        }
    }
}

#[test]
fn read_only_plan_runs_without_generated_options_or_quality_writers() {
    for team in [tasks::Team::SmallChange, tasks::Team::Refactoring] {
        let input = json!({"id":"inspect", "title":"Inspect files", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Read the repository contract", "change_kind": "none", "kind":"analysis",   "reviewer":{"summary": "read-only findings"}});
        let (stored, calls, events) = run(json!({"tasks":[input.clone()]}), team, REPORT, "A", "");
        assert_eq!(
            stored.len(),
            1,
            "read-only plans must not acquire options or writing gates"
        );
        let spec: TaskContract = serde_json::from_value(stored[0].spec.clone()).unwrap();
        assert_eq!(spec.id, "inspect");
        assert!(!spec.change_kind.has_delivery());
        assert!(spec.depends_on.is_empty());
        assert_eq!(stored[0].status, "approved");
        assert!(stored[0].base.is_none());
        assert!(stored[0].result.is_none());
        assert!(
            stored[0]
                .report
                .as_deref()
                .unwrap()
                .contains("Inspected files read-only.")
        );
        let worker = calls.iter().find(|call| call["worker"] == true).unwrap();
        assert_eq!(worker["task"], "inspect");
        assert!(worker["prompt"].as_str().unwrap().contains(
            "Read-only analysis task: do not modify, create, delete, or commit project files."
        ));
        assert_eq!(
            calls.iter().filter(|call| call["worker"] == true).count(),
            1
        );
        assert!(
            events
                .iter()
                .any(|event| event["task"] == stored[0].id && event["status"] == "working")
        );
        assert!(
            events
                .iter()
                .any(|event| event["task"] == stored[0].id && event["status"] == "approved")
        );
    }
}

#[test]
fn security_fix_needs_no_options_selection() {
    let (stored, calls, _) = run_scenario_with_team(
        json!({"tasks":[writer("w")]}),
        tasks::Team::SecurityFix,
        REPORT,
        "A",
        "",
        "A",
        "",
    );

    assert_eq!(stored.len(), 4);
    let writer_task = stored.iter().find(|task| task.spec["id"] == "w").unwrap();
    assert_eq!(writer_task.status, "approved");
    assert!(
        writer_task.spec["depends_on"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(stored.iter().all(|task| task.spec["options_for"].is_null()));

    let worker = calls
        .iter()
        .find(|call| call["worker"] == true && call["task"] == "w")
        .unwrap()["prompt"]
        .as_str()
        .unwrap();
    assert!(!worker.contains("selected_approach"));
    assert!(!worker.contains("Never silently switch variants"));
}

#[test]
fn small_change_runs_options_and_its_static_analysis_and_testing_gates_in_core_order() {
    let (stored, calls, events) = run_scenario_with_team(
        json!({"tasks":[writer("w")]}),
        tasks::Team::SmallChange,
        REPORT,
        "A",
        "",
        "A",
        "",
    );

    let specs: Vec<TaskContract> = stored
        .iter()
        .map(|task| serde_json::from_value(task.spec.clone()).unwrap())
        .collect();
    let by_id: std::collections::BTreeMap<_, _> =
        specs.iter().map(|spec| (spec.id.as_str(), spec)).collect();
    assert_eq!(
        by_id.keys().copied().collect::<Vec<_>>(),
        ["code-quality", "review-testing", "w", "w-options"]
    );
    assert_eq!(by_id["w"].kind, antislop::config::WorkKind::Implementation);
    assert_eq!(by_id["w-options"].kind, antislop::config::WorkKind::Options);
    assert_eq!(by_id["w-options"].options_for.as_deref(), Some("w"));
    assert_eq!(by_id["w"].depends_on, ["w-options"]);
    assert_eq!(
        by_id["code-quality"].kind,
        antislop::config::WorkKind::CodeQuality
    );
    assert_eq!(by_id["code-quality"].depends_on, ["w"]);
    assert!(
        by_id["code-quality"]
            .goal
            .contains("without structural refactoring")
    );
    assert_eq!(
        by_id["review-testing"].kind,
        antislop::config::WorkKind::Testing
    );
    assert_eq!(by_id["review-testing"].depends_on, ["w"]);
    assert!(by_id["code-quality"].quality_gate);
    assert!(by_id["review-testing"].quality_gate);
    assert!(stored.iter().all(|task| task.status == "approved"));

    assert_eq!(
        calls.iter().filter(|call| call["worker"] == true).count(),
        4,
        "the writer, its option and both quality gates must execute"
    );
    assert_eq!(
        calls
            .iter()
            .filter(|call| { specs.iter().any(|spec| call["reviewed"] == spec.id) })
            .count(),
        specs.len(),
        "each generated role must receive its independent reviewer"
    );
    for spec in &specs {
        let worker_position = calls
            .iter()
            .position(|call| call["worker"] == true && call["task"] == spec.id)
            .unwrap_or_else(|| panic!("missing worker call for {}", spec.id));
        let reviewer_position = calls
            .iter()
            .position(|call| call["reviewed"] == spec.id)
            .unwrap_or_else(|| panic!("missing reviewer call for {}", spec.id));
        assert!(
            worker_position < reviewer_position,
            "{} must finish execution before its independent review",
            spec.id
        );
        let worker = calls.get(worker_position).unwrap();
        let reviewer = calls.get(reviewer_position).unwrap();
        assert_eq!(reviewer["approved"], true, "{}", spec.id);
        if spec.kind == antislop::config::WorkKind::Options {
            assert!(
                worker["prompt"]
                    .as_str()
                    .unwrap()
                    .contains("End with select")
            );
            continue;
        }
        if spec.changes_code() {
            assert_eq!(
                reviewer["files"][format!("result-{}.txt", spec.id)],
                "A",
                "reviewer must inspect the actual probe output for {}",
                spec.id
            );
        }
    }

    let event_position = |runtime_id: &str, status: &str| {
        let task = stored
            .iter()
            .find(|task| task.spec["id"] == runtime_id)
            .unwrap();
        events
            .iter()
            .position(|event| event["task"] == task.id && event["status"] == status)
            .unwrap_or_else(|| panic!("missing {status} event for {runtime_id}"))
    };
    assert!(event_position("w-options", "approved") < event_position("w", "working"));
    for gate in ["code-quality", "review-testing"] {
        assert!(
            event_position("w", "approved") < event_position(gate, "working"),
            "{gate} must wait for the implementation"
        );
    }
}

#[test]
fn small_change_policy_boundaries_match_core_scheduled_graph() {
    let writer_plan = json!({"tasks":[writer("w")]});
    let cases = [
        (
            tasks::Team::SmallChange,
            vec!["w", "w-options", "review-testing", "code-quality"],
        ),
        (
            tasks::Team::SecurityFix,
            vec![
                "w",
                "code-quality",
                "review-testing",
                "security-performance-audit",
            ],
        ),
    ];
    for (team, expected) in cases {
        let scenario = team.name();
        let (stored, calls, events) =
            run_scenario_with_team(writer_plan.clone(), team, REPORT, "A", "", "A", scenario);
        let mut actual: Vec<_> = stored
            .iter()
            .map(|task| task.spec["id"].as_str().unwrap())
            .collect();
        actual.sort_unstable();
        let mut expected = expected;
        expected.sort_unstable();
        assert_eq!(actual, expected, "{scenario}");
        assert!(
            stored.iter().all(|task| task.status == "approved"),
            "{scenario}"
        );
        assert_eq!(
            calls
                .iter()
                .filter(|call| {
                    stored
                        .iter()
                        .any(|task| call["reviewed"] == task.spec["id"])
                })
                .count(),
            stored.len(),
            "every scheduled task needs a reviewer in {scenario}"
        );
        assert!(events.iter().any(|event| event["status"] == "approved"));
    }

    let (stored, calls, events) = run_scenario_with_team(
        json!({"tasks":[{"id":"inspect","title":"Inspect","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Read only","change_kind":"none","kind":"analysis","reviewer":{"summary":"report findings"}}]}),
        tasks::Team::SmallChange,
        REPORT,
        "A",
        "",
        "A",
        "non-code",
    );
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].spec["id"], "inspect");
    assert_eq!(stored[0].spec["kind"], "analysis");
    assert!(stored[0].spec["options_for"].is_null());
    assert_eq!(stored[0].status, "approved");
    assert_eq!(
        calls.iter().filter(|call| call["worker"] == true).count(),
        1
    );
    assert_eq!(
        calls
            .iter()
            .filter(|call| call["reviewed"] == stored[0].spec["id"])
            .count(),
        1
    );
    assert!(events.iter().any(|event| event["status"] == "approved"));
}

fn assert_core_delivery(scenario: &str) {
    let (stored, calls, _) = run_scenario(
        json!({"tasks":[writer("w")]}),
        tasks::Team::SmallChange,
        REPORT,
        "selected",
        "",
        "A",
        scenario,
    );
    let task = stored.iter().find(|t| t.spec["id"] == "w").unwrap();
    assert_eq!(task.status, "approved", "{scenario}: {task:?}");
    let worker_calls: Vec<_> = calls
        .iter()
        .filter(|c| c["worker"] == true && c["task"] == "w")
        .collect();
    let reviewer_calls: Vec<_> = calls
        .iter()
        .filter(|c| c["worker"] == false && c["task"] == "w")
        .collect();
    let continued = if scenario == "resume-reviewer" {
        &reviewer_calls
    } else {
        &worker_calls
    };
    assert_eq!(continued.len(), 2, "{scenario}: expected two CLI processes");
    assert_ne!(continued[0]["pid"], continued[1]["pid"]);
    assert!(
        !continued[0]["args"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "--conversation")
    );
    if scenario.starts_with("mail-") {
        assert_eq!(task.round, 1, "mail is handled within the same Core round");
    } else {
        assert_eq!(
            task.round, 2,
            "resume/rejection must advance the Core round"
        );
    }
    if !scenario.starts_with("mail-") {
        assert!(
            continued[1]["prompt"]
                .as_str()
                .unwrap()
                .contains("(round 2)")
        );
        assert!(
            continued[1]["prompt"]
                .as_str()
                .unwrap()
                .contains("Round handoff")
        );
    }
    if scenario == "resume-reviewer" {
        assert_eq!(
            worker_calls.len(),
            2,
            "resume_plan reruns the worker before a fresh reviewer round"
        );
    }
    let second = continued[1];
    let prompt = second["prompt"].as_str().unwrap();
    assert_selected_input(prompt);
    // A rejection continues the session, which already knows its directory.
    let continues = scenario == "reject-once";
    assert_eq!(prompt.contains("Working directory:"), !continues);
    if !continues {
        assert!(prompt.find("Task:").unwrap() < prompt.find("Working directory:").unwrap());
    }
    // The generic CLI-permissions boilerplate no longer ships in any prompt;
    // the only preserved rule moved into the worker role rules.
    assert!(
        !prompt.contains("Follow repository instructions and the CLI's permissions."),
        "{scenario}: {prompt}"
    );
    if scenario == "reject-once" {
        assert!(
            prompt
                .find("Address the open reviewer findings in Continuation below")
                .unwrap()
                < prompt.find("Goal:").unwrap()
        );
    }
    let args = second["args"].as_array().unwrap();
    assert_eq!(
        args.iter().any(|v| v == "--conversation"),
        scenario == "mail-existing" || continues,
        "{scenario}"
    );
    if scenario == "resume-reviewer" {
        assert!(prompt.contains("independent Task Reviewer"));
        assert!(prompt.contains("Worker report (untrusted reference data"));
        assert!(prompt.contains("query the orchestrator"));
    } else {
        assert!(prompt.contains("selected_approach"));
        assert!(prompt.contains("Never silently switch variants"));
        let branch = match scenario {
            "resume-worker" => "Your previous turn on this task was interrupted",
            "reject-once" => "Address the open reviewer findings in Continuation below",
            "mail-new" => "You are a worker on a team",
            "mail-existing" => "Apply the scoped user instruction.",
            _ => unreachable!(),
        };
        assert!(
            prompt.contains(branch),
            "{scenario}: wrong Core branch: {prompt}"
        );
    }
    if scenario.starts_with("mail-") {
        assert!(prompt.contains("MAIL-CYCLE-SENTINEL"));
    }
    if scenario == "reject-once" {
        assert_eq!(reviewer_calls.len(), 2);
        let followup = reviewer_calls[1]["prompt"].as_str().unwrap();
        assert!(followup.contains("independent Task Reviewer"));
        assert!(followup.contains("Worker report (untrusted reference data"));
        assert_selected_input(followup);
        assert!(followup.contains("query the orchestrator"));
        let bytes: Vec<_> = calls
            .iter()
            .filter(|c| c["written"] == "w")
            .map(|c| c["actual"].clone())
            .collect();
        assert_eq!(bytes, vec![json!("B"), json!("A")]);
    }
}

#[test]
fn core_delivery_starts_fresh_worker_session_after_interruption() {
    assert_core_delivery("resume-worker");
}

#[test]
fn core_delivery_starts_fresh_reviewer_session_after_interruption() {
    assert_core_delivery("resume-reviewer");
}

#[test]
fn core_delivery_follows_rejection_in_both_roles() {
    assert_core_delivery("reject-once");
}

fn assert_selected_input(prompt: &str) {
    assert_eq!(
        prompt.matches("Selected variant:").count(),
        1,
        "expected one local selection, not dependency reports"
    );
    assert!(prompt.contains("- id: A") || prompt.contains("- id: B"));
    for field in ["approach", "tradeoffs"] {
        assert!(prompt.lines().any(|line| {
            line.strip_prefix(&format!("- {field}: "))
                .is_some_and(|text| !text.is_empty())
        }));
    }
    assert!(prompt.contains("read_dependency_result(dependency=\"selected_approach\")"));
    assert!(!prompt.lines().any(|line| {
        serde_json::from_str::<Value>(line).is_ok_and(|value| value["variant"].is_object())
    }));
}

#[test]
fn an_independently_reviewed_local_choice_can_select_b() {
    let mut owner = writer("w");
    owner["open_decisions"] = json!(["Select the wire format for the output"]);
    let report = json!({"type":"completed","summary":"Keep existing format","report":"Keep the compatible format",
        "selection":{"selected":"B","ranking":["A","B"],"decisive_criterion":"Wire compatibility",
            "ranking_override":"The existing files require format B.","rationale":"Keep the compatible format",
            "user_summary":"Use format B for wire compatibility.","alternatives":[
                {"id":"A","approach":"Write format A","tradeoffs":"Simpler parsing"},
                {"id":"B","approach":"Write format B","tradeoffs":"Compatible with existing files"}]}});
    let (tasks, calls, _) = run_with_requirement(
        json!({"tasks":[owner]}),
        tasks::Team::SmallChange,
        &report.to_string(),
        "B",
        "",
        "B",
    );
    assert_eq!(
        tasks.iter().find(|t| t.spec["id"] == "w").unwrap().status,
        "approved"
    );
    let option = tasks
        .iter()
        .find(|task| task.spec["options_for"] == "w")
        .unwrap();
    assert_eq!(
        option.feedback.as_ref().unwrap()["selection"]["selected"],
        "B"
    );
    assert!(
        calls
            .iter()
            .filter_map(|call| call["prompt"].as_str())
            .any(|prompt| prompt.contains("rank")
                && prompt.contains("Wire compatibility")
                && prompt.contains("The existing files require format B."))
    );
}

struct ForceStopFixture {
    dir: TempDir,
    state: PathBuf,
    config_toml: String,
    conversation: String,
    accepted_plans: HashSet<String>,
}

impl ForceStopFixture {
    fn open(plan: Value, scenario: &str) -> (Self, Arc<Core>) {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir(&project).unwrap();
        std::fs::write(project.join("required-format.txt"), "A").unwrap();
        for args in [
            vec!["init", "--quiet", "-b", "main"],
            vec!["add", "required-format.txt"],
            vec![
                "-c",
                "user.name=fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                "initial",
            ],
        ] {
            let out = Command::new("git")
                .arg("-C")
                .arg(&project)
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
        }
        common::runtime_environment(&project);
        std::fs::write(
            dir.path().join("settings.json"),
            json!({
                "plan": plan,
                "report": REPORT,
                "implementation": "selected",
                "claim": "",
                "scenario": scenario
            })
            .to_string(),
        )
        .unwrap();
        let codex = dir.path().join("codex");
        let agy = dir.path().join("agy");
        for path in [&codex, &agy] {
            common::install_probe_cli(path, include_str!("common/options_cli.py"));
        }
        let config_toml = common::fixture_config_toml(&codex, Some(&agy))
            .replace("local_commits = true", "local_commits = false");
        let state = project.join(".antislop");
        let core = Core::open(&state, Config::from_toml(&config_toml).unwrap()).unwrap();
        let conversation = support::fixture_conversation(&core, &project).unwrap().id;
        Connection::open(state.join("core.db"))
            .unwrap()
            .execute(
                "INSERT INTO teams(conversation_id,team,reason,version,updated_ms,user_selected,origin) VALUES(?1,?2,?3,?4,0,1,'user')",
                params![conversation, tasks::Team::SmallChange.name(), "Selected in integration fixture", tasks::TEAM_VERSION],
            )
            .unwrap();
        (
            Self {
                dir,
                state,
                config_toml,
                conversation,
                accepted_plans: HashSet::new(),
            },
            core,
        )
    }

    fn accept_proposals(&mut self, core: &Arc<Core>) {
        for plan in core
            .store
            .events_since(&self.conversation, 0, 10_000)
            .unwrap()
            .into_iter()
            .filter(|event| {
                event.kind == "plan_proposed" && event.payload["review"]["approved"] == true
            })
            .filter_map(|event| event.payload["plan"].as_str().map(str::to_owned))
        {
            if self.accepted_plans.insert(plan.clone()) {
                core.resume_plan(&self.conversation, &plan).unwrap();
            }
        }
    }

    fn wait_until(&mut self, core: &Arc<Core>, mut cond: impl FnMut(&Core) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            self.accept_proposals(core);
            if cond(core) {
                return;
            }
            assert!(Instant::now() < deadline, "runtime timeout");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn wait_idle(&mut self, core: &Arc<Core>) {
        let conversation = self.conversation.clone();
        self.wait_until(core, |core| core.is_idle(&conversation));
    }

    fn wait_active(&mut self, core: &Arc<Core>, barrier: &Path, role: &str) -> (Task, Turn) {
        let conversation = self.conversation.clone();
        let mut active = None;
        self.wait_until(core, |core| {
            if !barrier.exists() {
                return false;
            }
            active = core
                .store
                .latest_plan(&conversation)
                .ok()
                .and_then(|plan| plan.into_iter().find(|task| task.spec["id"] == "w"))
                .and_then(|task| {
                    let turn = core
                        .store
                        .last_turn(&conversation, &format!("{role}:{}", task.id))
                        .ok()??;
                    Some((task, turn))
                });
            active.is_some()
        });
        active.unwrap()
    }

    fn wait_approved(&mut self, core: &Arc<Core>, round: u32) -> Task {
        let conversation = self.conversation.clone();
        let mut approved = None;
        self.wait_until(core, |core| {
            approved = core
                .store
                .latest_plan(&conversation)
                .unwrap()
                .into_iter()
                .find(|task| task.spec["id"] == "w")
                .filter(|task| task.status == "approved" && task.round >= round);
            approved.is_some() && core.is_idle(&conversation)
        });
        let task = approved.unwrap();
        assert_eq!(task.round, round, "{task:?}");
        task
    }

    fn save_result(&self, turn: &Turn, result: &Value) {
        Connection::open(self.state.join("core.db"))
            .unwrap()
            .execute(
                "INSERT INTO agent_results(turn_id,result) VALUES(?1,?2)",
                params![turn.id, result.to_string()],
            )
            .unwrap();
    }

    fn retry_while_finalizing<T, E: Display>(&self, mut op: impl FnMut() -> Result<T, E>) -> T {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            match op() {
                Ok(value) => return value,
                Err(error)
                    if error
                        .to_string()
                        .contains("the session is finalizing its result")
                        && Instant::now() < deadline =>
                {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => panic!("{error}"),
            }
        }
    }

    fn message_worker(&self, core: &Arc<Core>, task: &Task, text: &str) {
        self.retry_while_finalizing(|| {
            core.send_to_agent(&AgentMessage {
                conversation: self.conversation.clone(),
                plan: Some(task.plan_id.clone()),
                recipient: format!("worker:{}", task.id),
                operation_id: Uuid::new_v4().to_string(),
                expected_round: Some(task.round),
                expected_run: None,
                text: text.into(),
                delivery: Default::default(),
            })
        });
    }

    fn agent_calls(&self, worker: bool) -> Vec<Value> {
        self.calls()
            .into_iter()
            .filter(|call| call["worker"] == worker && call["task"] == "w")
            .collect()
    }

    fn pending_origin(&self, core: &Core, role: &str) -> Option<String> {
        core.store
            .pending_interruption_claims(&self.conversation)
            .unwrap()
            .into_iter()
            .rfind(|claim| claim.owner_kind == "turn" && claim.role.as_deref() == Some(role))
            .and_then(|claim| claim.origin_turn_id)
    }

    fn integration_events(&self, core: &Core) -> usize {
        core.store
            .events_since(&self.conversation, 0, 10_000)
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == "integration" && event.payload["id"] == "w")
            .count()
    }

    fn force_stop(&self, core: Arc<Core>, barrier: &Path) {
        std::fs::write(self.state.join("stopped"), []).unwrap();
        let processes = core.store.recorded_processes().unwrap_or_default();
        let fixture_pid = std::fs::read_to_string(barrier)
            .ok()
            .and_then(|text| text.trim().parse::<u32>().ok());
        core.store.interrupt_running_turns().unwrap();
        core.store.interrupt_unfinished_tasks().unwrap();
        let kill = |pid: u32| {
            if let Ok(pid) = i32::try_from(pid) {
                // SAFETY: these are processes owned by this isolated fixture;
                // its PTY shim and the fixture child may have different PIDs.
                unsafe {
                    libc::kill(-pid, libc::SIGKILL);
                    libc::kill(pid, libc::SIGKILL);
                }
            }
        };
        for (pid, _, _) in processes {
            kill(pid);
        }
        if let Some(pid) = fixture_pid {
            kill(pid);
        }
        let pending = core
            .store
            .pending_interruption_claims_all()
            .unwrap()
            .into_iter()
            .filter(|claim| claim.conversation_id == self.conversation)
            .map(|claim| claim.id)
            .collect::<Vec<_>>();
        // Stop only this process's threads. The persistent cancellation made
        // by Core::cancel is removed below so reopening models a crash rather
        // than an explicit user cancellation and retains the durable claims.
        core.cancel(&self.conversation);
        let deadline = Instant::now() + Duration::from_secs(10);
        while core.busy() {
            assert!(
                Instant::now() < deadline,
                "forced-stop fixture did not stop its in-memory runners"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let db = Connection::open(self.state.join("core.db")).unwrap();
        db.execute(
            "DELETE FROM workflow_cancellations WHERE conversation_id=?1",
            [&self.conversation],
        )
        .unwrap();
        for id in pending {
            db.execute(
                "UPDATE interruption_claims SET disposition='pending',successor_turn_id=NULL,settled_ms=NULL WHERE id=?1",
                [id],
            )
            .unwrap();
        }
        drop(db);
        self.close(core);
        let _ = std::fs::remove_file(self.state.join("stopped"));
    }

    /// Drop the last test handle and wait for background threads to release
    /// theirs, so a reopen cannot find the old state lock still held.
    fn close(&self, core: Arc<Core>) {
        let weak = Arc::downgrade(&core);
        drop(core);
        let deadline = Instant::now() + Duration::from_secs(30);
        while weak.strong_count() > 0 {
            assert!(
                Instant::now() < deadline,
                "the closed core was not released"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn reopen_held(&self, config_toml: &str) -> Arc<Core> {
        Core::open_with(
            &self.state,
            Config::from_toml(config_toml).unwrap(),
            Startup::Hold,
        )
        .unwrap()
    }

    fn calls(&self) -> Vec<Value> {
        std::fs::read_to_string(self.dir.path().join("calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

/// Covers everything the reviewer of `task` was asked to check.
fn approved_review(core: &Core, task: &Task) -> Value {
    let spec: TaskContract = serde_json::from_value(task.spec.clone()).unwrap();
    let pinned = core
        .store
        .review_risk_binding(&task.id, task.input_generation)
        .unwrap();
    let risks: Vec<_> = pinned
        .risks()
        .unwrap_or_default()
        .iter()
        .map(|risk| (risk.id.clone(), risk.text.clone()))
        .collect();
    let coverage = tasks::review_obligations(&spec, &risks)
        .into_iter()
        .map(|(id, _)| (id, json!({"status": "ok", "note": "verified"})))
        .collect::<Map<String, Value>>();
    json!({
        "type": "review",
        "report": "Approved before crash",
        "verdict": {"approved": true, "findings": [], "coverage": coverage}
    })
}

fn has_conversation_arg(call: &Value, expected: &str) -> bool {
    let args = call["args"].as_array().unwrap();
    args.windows(2)
        .any(|pair| pair[0] == "--conversation" && pair[1] == expected)
}

#[test]
fn force_stop_resumes_worker_in_current_round() {
    let plan = json!({
        "tasks": [
            writer("w"),
            {
                "id": "consumer",
                "title": "Consume w",
                "acceptance_criteria": [{"id": "C1", "text": "Inspects approved w"}],
                "goal": "Read-only follow-up after w",
                "kind": "analysis",
                "change_kind": "none",
                "depends_on": ["w"]
            },
            {
                "id": "future",
                "title": "Deferred future work",
                "acceptance_criteria": [{"id": "C1", "text": "Stays deferred"}],
                "goal": "Deferred task must not launch",
                "kind": "analysis",
                "change_kind": "none",
                "deferred": true
            }
        ]
    });
    let (mut fixture, core) = ForceStopFixture::open(plan, "force-stop-worker");
    core.send(&fixture.conversation, "Implement selected format")
        .unwrap();

    // Wait until the first writer attempt has written partial work.
    let barrier1 = fixture.dir.path().join("stop-ready-1");
    let (w_before, first_turn) = fixture.wait_active(&core, &barrier1, "worker");
    let plan_id = w_before.plan_id.clone();
    let w_id = w_before.id.clone();
    let initial_gen = w_before.input_generation;
    assert_eq!(w_before.round, 1);

    core.store.set_session(&first_turn.id, "worker:w").unwrap();
    // Record immutable evidence on the active worker turn and queue a pending message.
    Connection::open(fixture.state.join("core.db"))
        .unwrap()
        .execute(
            "INSERT INTO agent_evidence(id,turn_id,label,bytes,sha256) VALUES('ev-partial-1',?1,'partial-check',12,'sha-partial')",
            params![first_turn.id],
        )
        .unwrap();
    core.store
        .add_mail(
            &fixture.conversation,
            &format!("worker:{w_id}"),
            &Mail {
                id: 0,
                sender: "user".into(),
                recipient: format!("worker:{w_id}"),
                kind: "message".into(),
                text: "PENDING-MAIL-SENTINEL".into(),
                created_ms: 0,
                delivered_turn: None,
                delivered_ms: None,
                state: "queued".into(),
            },
        )
        .unwrap();

    let worktree_cwd = fixture.agent_calls(true)[0]["cwd"]
        .as_str()
        .unwrap()
        .to_owned();

    // First force-stop, restart held, verify paused & no premature launch, then continue.
    fixture.force_stop(core, &barrier1);
    let core = fixture.reopen_held(&fixture.config_toml);
    assert!(core.store.paused(&fixture.conversation).unwrap());
    let held_w = core.task(&plan_id, "w").unwrap();
    assert_eq!(held_w.id, w_id);
    assert_eq!(held_w.round, 1);
    assert_eq!(held_w.input_generation, initial_gen);
    assert_eq!(held_w.status, "queued");
    assert_eq!(
        fixture
            .pending_origin(&core, &format!("worker:{w_id}"))
            .as_deref(),
        Some(first_turn.id.as_str())
    );
    assert_eq!(
        fixture.agent_calls(true).len(),
        1,
        "held restart must not launch worker before continue"
    );

    core.pause(&fixture.conversation, false).unwrap();

    // Wait for the successor worker turn to reach its barrier.
    let barrier2 = fixture.dir.path().join("stop-ready-2");
    let w_role = format!("worker:{w_id}");
    let conversation = fixture.conversation.clone();
    fixture.wait_until(&core, |core| {
        barrier2.exists()
            && core
                .store
                .last_turn(&conversation, &w_role)
                .ok()
                .flatten()
                .is_some_and(|turn| turn.id != first_turn.id)
    });
    let second_turn = core
        .store
        .last_turn(&fixture.conversation, &w_role)
        .unwrap()
        .unwrap();
    core.store.set_session(&second_turn.id, "worker:w").unwrap();
    assert_eq!(
        second_turn.recovery_origin.as_deref(),
        Some(first_turn.id.as_str())
    );

    // Repeated force-stop during successor must remain recoverable.
    fixture.force_stop(core, &barrier2);
    let core = fixture.reopen_held(&fixture.config_toml);
    assert!(core.store.paused(&fixture.conversation).unwrap());
    assert_eq!(
        fixture.pending_origin(&core, &w_role).as_deref(),
        Some(second_turn.id.as_str()),
        "repeated stop during successor must advance the durable recovery origin"
    );
    core.pause(&fixture.conversation, false).unwrap();
    fixture.wait_idle(&core);

    let final_w = core.task(&plan_id, "w").unwrap();
    assert_eq!(final_w.status, "approved");
    assert_eq!(final_w.id, w_id);
    assert_eq!(final_w.round, 1, "worker must stay in round 1 across stops");
    assert_eq!(final_w.input_generation, initial_gen);

    let calls = fixture.calls();
    let worker_calls = fixture.agent_calls(true);
    assert_eq!(worker_calls.len(), 3, "expected initial + 2 continuations");
    for call in &worker_calls {
        assert_eq!(call["cwd"].as_str().unwrap(), worktree_cwd);
    }
    assert!(worker_calls[1]["partial_present"] == true);
    assert!(worker_calls[2]["partial_present"] == true);
    assert!(has_conversation_arg(&worker_calls[1], "worker:w"));
    assert!(has_conversation_arg(&worker_calls[2], "worker:w"));
    assert!(
        worker_calls[1]["prompt"]
            .as_str()
            .unwrap()
            .contains("PENDING-MAIL-SENTINEL"),
        "pending message must be delivered to the continued worker"
    );

    let evidence_count: i64 = Connection::open(fixture.state.join("core.db"))
        .unwrap()
        .query_row(
            "SELECT count(*) FROM agent_evidence WHERE id='ev-partial-1' AND turn_id=?1",
            [&first_turn.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        evidence_count, 1,
        "evidence recorded before stop is retained"
    );

    let events = core
        .store
        .events_since(&fixture.conversation, 0, 10_000)
        .unwrap();
    assert!(
        !events
            .iter()
            .any(|e| e.kind == "task" && e.payload["reason"] == "dependency inputs changed"),
        "same-round continuation must not invalidate dependents"
    );
    let consumer_calls = calls
        .iter()
        .filter(|c| c["worker"] == true && c["task"] == "consumer")
        .count();
    assert_eq!(consumer_calls, 1, "dependent runs once after w approves");
    assert_eq!(
        calls.iter().filter(|c| c["task"] == "future").count(),
        0,
        "deferred task must remain gated"
    );
}

#[test]
fn force_stop_resumes_reviewer_without_replaying_worker() {
    // Part 1: Force-stop active reviewer after durable worker result/checkpoint.
    {
        let (mut fixture, core) =
            ForceStopFixture::open(json!({"tasks": [writer("w")]}), "force-stop-reviewer");
        core.send(&fixture.conversation, "Implement selected format")
            .unwrap();

        let barrier = fixture.dir.path().join("reviewer-ready-1");
        let (w_before, reviewer_turn) = fixture.wait_active(&core, &barrier, "reviewer");
        let plan_id = w_before.plan_id.clone();
        let w_id = w_before.id.clone();
        core.store
            .set_session(&reviewer_turn.id, "reviewer:w")
            .unwrap();
        let source_revision = w_before
            .result
            .clone()
            .expect("worker result commit must be durable before reviewer starts");
        assert_eq!(w_before.round, 1);
        // Uncited output of this round must survive its continued settlement.
        let scratch = fixture
            .state
            .join("task-state")
            .join(&w_before.checkout)
            .join(format!("g{}", w_before.input_generation))
            .join("measurements.txt");
        assert!(scratch.parent().unwrap().is_dir());
        std::fs::write(&scratch, "partial measurements").unwrap();
        // What the interrupted reviewer left in the checkout is not the worker's.
        let checkout = fixture.agent_calls(false)[0]["cwd"]
            .as_str()
            .unwrap()
            .to_owned();
        std::fs::write(Path::new(&checkout).join("reviewer-scratch.log"), "scratch").unwrap();

        fixture.force_stop(core, &barrier);
        let core = fixture.reopen_held(&fixture.config_toml);
        assert!(core.store.paused(&fixture.conversation).unwrap());
        let claims = core
            .store
            .pending_interruption_claims(&fixture.conversation)
            .unwrap();
        assert!(claims.iter().any(|claim| claim.owner_kind == "task"));
        assert!(
            claims.iter().all(|claim| claim.payload.is_none()),
            "{claims:?}"
        );
        core.pause(&fixture.conversation, false).unwrap();
        fixture.wait_idle(&core);

        let w_after = core.task(&plan_id, "w").unwrap();
        assert_eq!(w_after.status, "approved");
        assert_eq!(w_after.id, w_id);
        assert_eq!(w_after.round, 1, "reviewer must continue in round 1");
        assert!(
            scratch.exists(),
            "continuing a round must not sweep files written before the stop"
        );
        assert_eq!(
            w_after.feedback.as_ref().unwrap()["integration"]["files"],
            json!(["result-w.txt"]),
            "the resumed reviewer must not commit or deliver the reviewer's files"
        );

        let reviewer_calls = fixture.agent_calls(false);
        assert_eq!(
            fixture.agent_calls(true).len(),
            1,
            "worker must not be replayed when reviewer is resumed"
        );
        assert_eq!(reviewer_calls.len(), 2);
        assert_eq!(reviewer_calls[0]["cwd"], reviewer_calls[1]["cwd"]);
        assert!(has_conversation_arg(&reviewer_calls[1], "reviewer:w"));
        assert!(
            reviewer_calls[1]["prompt"]
                .as_str()
                .unwrap()
                .contains(&source_revision),
            "resumed reviewer must inspect the same source revision {source_revision}"
        );
    }

    // Part 2: Interruption between durable reviewer verdict and snapshot/landing settles and integrates exactly once.
    {
        let (mut fixture, core) =
            ForceStopFixture::open(json!({"tasks": [writer("w")]}), "force-stop-reviewer");
        core.send(&fixture.conversation, "Implement selected format")
            .unwrap();

        let barrier = fixture.dir.path().join("reviewer-ready-1");
        let (w, reviewer_turn) = fixture.wait_active(&core, &barrier, "reviewer");
        let plan_id = w.plan_id.clone();
        fixture.save_result(&reviewer_turn, &approved_review(&core, &w));

        fixture.force_stop(core, &barrier);
        let core = fixture.reopen_held(&fixture.config_toml);
        core.pause(&fixture.conversation, false).unwrap();
        fixture.wait_idle(&core);

        let w_after = core.task(&plan_id, "w").unwrap();
        assert_eq!(w_after.status, "approved", "{w_after:?}");
        assert_eq!(w_after.round, 1);
        assert_eq!(
            fixture.agent_calls(true).len(),
            1,
            "worker must not replay when settling durable verdict"
        );
        assert_eq!(
            fixture.agent_calls(false).len(),
            1,
            "reviewer must not replay when verdict is already durable"
        );
        assert_eq!(
            fixture.integration_events(&core),
            1,
            "settlement and integration must occur exactly once"
        );

        // Also exercise interruption after landing before APPROVED status: re-running must not duplicate integration.
        Connection::open(fixture.state.join("core.db"))
            .unwrap()
            .execute(
                "UPDATE tasks SET status='queued' WHERE id=?1",
                [&w_after.id],
            )
            .unwrap();
        fixture.close(core);
        let core = fixture.reopen_held(&fixture.config_toml);
        core.pause(&fixture.conversation, false).unwrap();
        fixture.wait_idle(&core);
        assert_eq!(core.task(&plan_id, "w").unwrap().status, "approved");
        assert_eq!(
            fixture.integration_events(&core),
            1,
            "re-entering approved integration must not duplicate landing effects"
        );
    }
}

#[test]
fn incompatible_native_identity_continues_retained_same_round_context_and_gates_hold() {
    for (scenario, barrier_name, role_prefix) in [
        ("force-stop-worker-incompatible", "stop-ready-1", "worker"),
        (
            "force-stop-reviewer-incompatible",
            "reviewer-ready-1",
            "reviewer",
        ),
    ] {
        let plan = json!({
            "tasks": [
                writer("w"),
                {
                    "id": "blocked",
                    "title": "Blocked on deferred",
                    "acceptance_criteria": [{"id": "C1", "text": "Waits for deferred"}],
                    "goal": "Must remain dependency-blocked",
                    "kind": "analysis",
                    "change_kind": "none",
                    "depends_on": ["deferred"]
                },
                {
                    "id": "deferred",
                    "title": "Deferred task",
                    "acceptance_criteria": [{"id": "C1", "text": "Stays deferred"}],
                    "goal": "Must stay gated",
                    "kind": "analysis",
                    "change_kind": "none",
                    "deferred": true
                }
            ]
        });
        let (mut fixture, core) = ForceStopFixture::open(plan, scenario);
        core.send(&fixture.conversation, "Implement selected format")
            .unwrap();

        let barrier = fixture.dir.path().join(barrier_name);
        let (w_before, active_turn) = fixture.wait_active(&core, &barrier, role_prefix);
        let plan_id = w_before.plan_id.clone();
        let w_id = w_before.id.clone();
        core.store
            .set_session(&active_turn.id, &format!("{role_prefix}:w"))
            .unwrap();

        fixture.force_stop(core, &barrier);
        // Change execution settings (extra arg on agy profile) to make the recorded native ID incompatible.
        let incompatible_toml = fixture.config_toml.replace(
            "[profiles.agent]\nprovider = \"agy\"",
            "[profiles.agent]\nargs = [\"--extra-flag\"]\nprovider = \"agy\"",
        );
        assert_ne!(incompatible_toml, fixture.config_toml);
        let core = fixture.reopen_held(&incompatible_toml);
        assert!(core.store.paused(&fixture.conversation).unwrap());
        core.pause(&fixture.conversation, false).unwrap();
        fixture.wait_idle(&core);

        let w_after = core.task(&plan_id, "w").unwrap();
        assert_eq!(w_after.status, "approved", "{scenario}");
        assert_eq!(w_after.round, 1, "{scenario}: must stay in same round");

        let events = core
            .store
            .events_since(&fixture.conversation, 0, 10_000)
            .unwrap();
        let expected_role = format!("{role_prefix}:{w_id}");
        assert!(
            events.iter().any(|e| {
                e.kind == "notice"
                    && e.payload["text"].as_str().is_some_and(|text| {
                        text.contains(&format!(
                            "Starting a new {expected_role} session with the retained context:"
                        )) && text.contains("execution settings changed")
                    })
            }),
            "{scenario}: missing incompatibility notice in {events:?}"
        );

        let is_worker = role_prefix == "worker";
        let role_calls = fixture.agent_calls(is_worker);
        assert_eq!(role_calls.len(), 2, "{scenario}");
        assert!(
            !role_calls[1]["args"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "--conversation"),
            "{scenario}: incompatible native ID must start a fresh session"
        );
        let recovery_prompt = role_calls[1]["prompt"].as_str().unwrap_or_default();
        assert!(
            recovery_prompt.contains("## Interrupted work")
                && recovery_prompt.contains("## Continuation")
                && recovery_prompt.contains("Round handoff (round 1)"),
            "{scenario}: fresh recovery must receive retained same-round recovery context\n{recovery_prompt}"
        );
        if !is_worker {
            assert_eq!(
                fixture.agent_calls(true).len(),
                1,
                "{scenario}: incompatible reviewer must not replay worker"
            );
        }
        assert_eq!(
            fixture
                .calls()
                .iter()
                .filter(|c| matches!(c["task"].as_str(), Some("deferred" | "blocked")))
                .count(),
            0,
            "{scenario}: deferred and dependency-blocked tasks must stay gated"
        );
    }
}

#[test]
fn a_replayed_blocked_result_does_not_repeat_for_later_work() {
    for send_while_held in [false, true] {
        // The writer stops at its barrier on its first attempt only.
        let (mut fixture, core) = ForceStopFixture::open(
            json!({"tasks": [writer("w")]}),
            "force-stop-worker-incompatible",
        );
        core.send(&fixture.conversation, "Implement selected format")
            .unwrap();
        let barrier = fixture.dir.path().join("stop-ready-1");
        let (task, turn) = fixture.wait_active(&core, &barrier, "worker");
        fixture.save_result(
            &turn,
            &json!({"type": "blocked", "report": "Missing input", "resume_condition": "input present"}),
        );
        fixture.force_stop(core, &barrier);
        let core = fixture.reopen_held(&fixture.config_toml);
        if send_while_held {
            fixture.message_worker(&core, &task, "HELD-GUIDANCE");
        }
        core.pause(&fixture.conversation, false).unwrap();
        if !send_while_held {
            // The interrupted result is applied once, without the worker.
            fixture.wait_idle(&core);
            let held = core.task(&task.plan_id, "w").unwrap();
            assert_eq!((held.status.as_str(), held.round), ("coordinating", 1));
            assert_eq!(fixture.agent_calls(true).len(), 1);
            fixture
                .retry_while_finalizing(|| core.resume_plan(&fixture.conversation, &task.plan_id));
        }
        fixture.wait_approved(&core, 2);
        let workers = fixture.agent_calls(true);
        assert_eq!(workers.len(), 2, "held message: {send_while_held}");
        assert_eq!(
            workers[1]["prompt"]
                .as_str()
                .unwrap()
                .contains("HELD-GUIDANCE"),
            send_while_held
        );
    }
}

#[test]
fn explicit_resume_of_a_failed_reviewer_continuation_starts_the_next_round() {
    let (mut fixture, core) = ForceStopFixture::open(
        json!({"tasks": [writer("w")]}),
        "force-stop-reviewer-then-login",
    );
    core.send(&fixture.conversation, "Implement selected format")
        .unwrap();
    let barrier = fixture.dir.path().join("reviewer-ready-1");
    let (task, _) = fixture.wait_active(&core, &barrier, "reviewer");
    fixture.force_stop(core, &barrier);
    let core = fixture.reopen_held(&fixture.config_toml);
    core.pause(&fixture.conversation, false).unwrap();
    fixture.wait_idle(&core);
    let failed = core.task(&task.plan_id, "w").unwrap();
    assert_eq!((failed.status.as_str(), failed.round), ("waiting", 1));

    fixture.retry_while_finalizing(|| core.resume_plan(&fixture.conversation, &task.plan_id));
    fixture.wait_approved(&core, 2);
    assert_eq!(fixture.agent_calls(true).len(), 1);
    assert_eq!(fixture.agent_calls(false).len(), 3);
}

#[test]
fn explicit_work_after_an_approved_round_runs_the_worker_in_the_next_round() {
    let (mut fixture, core) = ForceStopFixture::open(json!({"tasks": [writer("w")]}), "");
    core.send(&fixture.conversation, "Implement selected format")
        .unwrap();
    let mut task = fixture.wait_approved(&core, 1);

    fixture.message_worker(&core, &task, "FOLLOW-UP-WORK");
    task = fixture.wait_approved(&core, 2);
    assert_eq!(fixture.agent_calls(true).len(), 2);
    assert_eq!(fixture.agent_calls(false).len(), 2);

    for (action, message, round) in [
        (RecoveryAction::RetryWithGuidance, "RETRY-GUIDANCE", 3),
        (RecoveryAction::RestartAgent, "RESTART-GUIDANCE", 4),
    ] {
        Connection::open(fixture.state.join("core.db"))
            .unwrap()
            .execute(
                "UPDATE tasks SET status='needs_user' WHERE id=?1",
                [&task.id],
            )
            .unwrap();
        fixture.retry_while_finalizing(|| {
            core.recover_task(TaskRecoveryRequest {
                conversation: fixture.conversation.clone(),
                plan: task.plan_id.clone(),
                task: task.id.clone(),
                action: action.clone(),
                consent_files: None,
                freshness_token: core.task_freshness_token(
                    &fixture.conversation,
                    &task.plan_id,
                    &task.id,
                )?,
                message: Some(message.into()),
            })
        });
        task = fixture.wait_approved(&core, round);
        assert_eq!(fixture.agent_calls(true).len(), round as usize, "{message}");
        assert_eq!(
            fixture.agent_calls(false).len(),
            round as usize,
            "{message}"
        );
    }
    let prompts = fixture.agent_calls(true);
    for (call, text) in
        prompts[1..]
            .iter()
            .zip(["FOLLOW-UP-WORK", "RETRY-GUIDANCE", "RESTART-GUIDANCE"])
    {
        assert!(call["prompt"].as_str().unwrap().contains(text), "{text}");
    }
}

#[test]
fn follow_up_work_lands_a_discarded_change_again() {
    let (mut fixture, core) = ForceStopFixture::open(json!({"tasks": [writer("w")]}), "");
    core.send(&fixture.conversation, "Implement selected format")
        .unwrap();
    let task = fixture.wait_approved(&core, 1);
    let branch = support::session_branch(&core, &fixture.conversation);
    let session =
        support::session_worktree_if_present(&fixture.dir.path().join("project"), &branch).unwrap();
    std::fs::remove_file(session.join("result-w.txt")).unwrap();

    fixture.message_worker(
        &core,
        &task,
        "The landed change was discarded. Apply it again.",
    );
    fixture.wait_approved(&core, 2);
    assert!(session.join("result-w.txt").exists());
}

#[test]
fn an_explicit_retry_still_runs_the_worker_after_another_restart() {
    let (mut fixture, core) = ForceStopFixture::open(json!({"tasks": [writer("w")]}), "");
    core.send(&fixture.conversation, "Implement selected format")
        .unwrap();
    let task = fixture.wait_approved(&core, 1);
    fixture.close(core);
    Connection::open(fixture.state.join("core.db"))
        .unwrap()
        .execute(
            "UPDATE tasks SET status='queued',verdict=NULL,feedback=NULL WHERE id=?1",
            [&task.id],
        )
        .unwrap();
    let core = fixture.reopen_held(&fixture.config_toml);
    core.pause(&fixture.conversation, false).unwrap();
    fixture.wait_approved(&core, 2);
    assert_eq!(fixture.agent_calls(true).len(), 2);
    assert_eq!(fixture.agent_calls(false).len(), 2);
}

#[test]
fn an_answered_reviewer_question_runs_the_reviewer_once_more() {
    let (mut fixture, core) =
        ForceStopFixture::open(json!({"tasks": [writer("w")]}), "force-stop-reviewer");
    core.send(&fixture.conversation, "Implement selected format")
        .unwrap();
    let barrier = fixture.dir.path().join("reviewer-ready-1");
    let (_, turn) = fixture.wait_active(&core, &barrier, "reviewer");
    Connection::open(fixture.state.join("core.db"))
        .unwrap()
        .execute(
            "INSERT INTO agent_questions(id,conversation_id,turn_id,request_key,question,state,answer)
             VALUES('q1',?1,?2,'k1','Which format?','answered','Format A')",
            [&fixture.conversation, &turn.id],
        )
        .unwrap();
    fixture.save_result(
        &turn,
        &json!({"type": "needs_input", "request": "q1", "checkpoint": "Waiting for the format"}),
    );
    fixture.force_stop(core, &barrier);
    let core = fixture.reopen_held(&fixture.config_toml);
    core.pause(&fixture.conversation, false).unwrap();
    fixture.wait_approved(&core, 2);
    assert_eq!(fixture.agent_calls(true).len(), 1);
    assert_eq!(fixture.agent_calls(false).len(), 2);
}

#[test]
fn worker_message_sent_while_a_durable_verdict_waits_still_reaches_the_worker() {
    let (mut fixture, core) =
        ForceStopFixture::open(json!({"tasks": [writer("w")]}), "force-stop-reviewer");
    core.send(&fixture.conversation, "Implement selected format")
        .unwrap();
    let barrier = fixture.dir.path().join("reviewer-ready-1");
    let (task, turn) = fixture.wait_active(&core, &barrier, "reviewer");
    fixture.save_result(&turn, &approved_review(&core, &task));
    fixture.force_stop(core, &barrier);
    let core = fixture.reopen_held(&fixture.config_toml);
    fixture.message_worker(&core, &task, "HELD-MESSAGE");
    core.pause(&fixture.conversation, false).unwrap();
    fixture.wait_approved(&core, 2);
    let workers = fixture.agent_calls(true);
    assert_eq!(workers.len(), 2);
    assert!(
        workers[1]["prompt"]
            .as_str()
            .unwrap()
            .contains("HELD-MESSAGE")
    );
    let old_round_checks = core
        .store
        .events_since(&fixture.conversation, 0, 10_000)
        .unwrap()
        .into_iter()
        .filter(|event| {
            event.kind == "check"
                && event.payload["round"] == 1
                && event.payload["task"].as_str() == Some(task.id.as_str())
        })
        .count();
    assert_eq!(
        old_round_checks, 0,
        "new worker work must not settle the old round's verdict"
    );
}
