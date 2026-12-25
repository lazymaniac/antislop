//! Moving a task, review or consultant turn to its profile's fallback when the
//! provider refuses it. Every CLI is the PTY double, told by files next to it
//! how to fail.
mod common;
mod support;

use antislop::config::{Config, WorkKind};
use antislop::lean::daemon::{Client, ControlRequest, ConversationRequest, Request};
use antislop::lean::{Core, store::Task, tasks::Team};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

const QUOTA: &str = "⎿  You've hit your 5-hour limit · resets 4pm\n❯";
const LOGIN: &str = "⎿  Not logged in · Please run /login\n❯";
const OVERLOAD: &str = "⎿  API Error: Repeated 529 Overloaded errors. The API is at capacity — \
this is usually temporary. Try again in a moment. If it persists, check https://status.claude.com.\n❯";
const DIALOG: &str = include_str!("fixtures/approvals/claude/bash_live.txt");

/// Every fixture CLI: it answers each role well enough to finish its turn.
const AGENT: &str = r#"#!/usr/bin/env python3
import json, os, sys
prompt = sys.argv[-1]
me = os.path.basename(sys.argv[0])
PLAN = {"tasks": [{"id": "t1", "title": "Inspect", "goal": "Inspect the project",
    "acceptance_criteria": [{"id": "C1", "text": "The project was inspected"}],
    "depends_on": [], "change_kind": "none", "kind": "analysis",
    "reviewer": {"summary": "Check the inspection"}}]}
rejection = os.path.abspath(sys.argv[0]) + ".reject_once"
if "independent Task Reviewer" in prompt and os.path.exists(rejection):
    os.remove(rejection)
    answer = "```verdict\n" + json.dumps({"approved": False, "findings": [
        {"severity": "high", "issue": "No greeting", "where": "hello.txt:1"}]}) + "\n```"
elif any(role in prompt for role in ("independent plan reviewer", "independent delivery auditor",
                                   "independent Task Reviewer", "final independent auditor")):
    answer = "```verdict\n" + json.dumps({"approved": True, "findings": []}) + "\n```"
elif "worker on a team" in prompt:
    if os.path.exists(os.path.abspath(sys.argv[0]) + ".crash"):
        sys.exit("the CLI crashed")
    with open("hello.txt", "w") as out:
        out.write("from " + me + "\n")
    answer = "Created the file."
elif "You are the planner" in prompt or "You are the Planner" in prompt:
    answer = "Plan.\n```plan\n" + json.dumps(PLAN) + "\n```"
else:
    answer = "Done."
if me == "codex":
    print(json.dumps({"type": "thread.started", "thread_id": "orchestrator"}))
    print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": answer}}))
    print(json.dumps({"type": "turn.completed", "usage": {}}))
else:
    print(json.dumps({"event": "result", "result": {"conversation_id": "fixture",
        "status": "SUCCESS", "response": answer, "usage": {}}}))
"#;

struct Fixture {
    dir: common::TestDir,
    /// The configuration text, for a test that runs a daemon.
    toml: String,
}

impl Fixture {
    /// A project and one double per profile of `chain`; a profile's provider
    /// is its name up to the first `-`, and the first one falls back to the
    /// others in order.
    fn new(chain: &[&str]) -> (Self, Config) {
        let dir = common::tempdir();
        let mut fixture = Self {
            dir,
            toml: String::new(),
        };
        let project = fixture.project();
        std::fs::create_dir(&project).unwrap();
        common::initialize_git_project(&project);
        let codex = fixture.install("codex");
        let agy = fixture.install("agy");
        let mut text = common::fixture_config_toml(&codex, Some(&agy));
        for (index, name) in chain.iter().enumerate() {
            let binary = fixture.install(name);
            let provider = name.split('-').next().unwrap();
            text.push_str(&format!(
                "\n[profiles.{name}]\nprovider = \"{provider}\"\nbinary = {binary:?}\neffort = \"high\"\n"
            ));
            if index == 0 {
                text.push_str(&format!("fallback = {:?}\n", &chain[1..]));
            }
        }
        fixture.toml = text;
        let config = Config::from_toml(&fixture.toml).unwrap();
        (fixture, config)
    }

    fn install(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        common::install_probe_cli(&path, AGENT);
        path
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().canonicalize().unwrap().join(name)
    }

    fn project(&self) -> PathBuf {
        self.path("project")
    }

    fn state(&self) -> PathBuf {
        self.path("state")
    }

    fn beside(&self, name: &str, suffix: &str) -> PathBuf {
        self.path(&format!("{name}{suffix}"))
    }

    fn leave(&self, name: &str, suffix: &str, text: &str) {
        std::fs::write(self.beside(name, suffix), text).unwrap();
    }

    fn take(&self, name: &str, suffix: &str) {
        std::fs::remove_file(self.beside(name, suffix)).unwrap();
    }

    fn records(&self, name: &str, suffix: &str) -> Vec<Value> {
        std::fs::read_to_string(self.beside(name, suffix))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn launches(&self, name: &str) -> usize {
        self.records(name, ".launches").len()
    }

    fn prompts(&self, name: &str) -> Vec<String> {
        self.records(name, ".prompts")
            .iter()
            .map(|record| record["prompt"].as_str().unwrap().to_owned())
            .collect()
    }

    fn open(&self, config: Config) -> Arc<Core> {
        Core::open(&self.state(), config).unwrap()
    }

    fn database(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.state().join("core.db")).unwrap()
    }

    fn count(&self, sql: &str) -> i64 {
        self.database()
            .query_row(sql, [], |row| row.get(0))
            .unwrap()
    }

    /// (status, error) of the turns whose role starts with `role`, in order.
    fn turns(&self, role: &str) -> Vec<(String, String)> {
        let database = self.database();
        let mut statement = database
            .prepare(
                "SELECT status, COALESCE(error,'') FROM turns WHERE role LIKE ?1 ORDER BY rowid",
            )
            .unwrap();
        statement
            .query_map([format!("{role}%")], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    /// The successful results recorded by turns of `role`.
    fn results(&self, role: &str) -> i64 {
        self.count(&format!(
            "SELECT COUNT(*) FROM agent_results r JOIN turns t ON t.id=r.turn_id WHERE t.role LIKE '{role}%'"
        ))
    }
}

fn conversation(fixture: &Fixture, core: &Core) -> String {
    let conversation = core.start(&fixture.project()).unwrap().id;
    support::select_fixture_team(&fixture.state(), &conversation, Team::NoQualityGates);
    conversation
}

/// Runs one implementation task, without planning.
fn execute(core: &Arc<Core>, conversation: &str) {
    core.direct_execute(conversation, "Create hello.txt")
        .unwrap();
}

fn task(core: &Core, conversation: &str) -> Task {
    core.store.latest_plan(conversation).unwrap().remove(0)
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Waits for the task to end and the conversation to go quiet.
fn settle(core: &Core, conversation: &str) -> Task {
    wait_for("the task never ended", || {
        core.is_idle(conversation)
            && ["approved", "waiting", "failed", "cancelled", "needs_user"]
                .contains(&task(core, conversation).status.as_str())
    });
    task(core, conversation)
}

fn events(core: &Core, conversation: &str, kind: &str) -> Vec<Value> {
    core.store
        .events_since(conversation, 0, 100_000)
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == kind)
        .map(|event| event.payload)
        .collect()
}

fn switches(core: &Core, conversation: &str) -> Vec<Value> {
    events(core, conversation, "agent_switched")
}

fn route_worker(config: &mut Config, profile: &str) {
    config
        .routing
        .get_mut(&WorkKind::Implementation)
        .unwrap()
        .executor = profile.into();
}

/// One worker turn whose primary is refused as `prepare` sets it up, finishing
/// on the fallback.
fn finishes_on_fallback(prepare: impl FnOnce(&Fixture), cause: &str) -> Fixture {
    let (fixture, mut config) = Fixture::new(&["claude-primary", "agy-backup"]);
    route_worker(&mut config, "claude-primary");
    prepare(&fixture);
    let core = fixture.open(config);
    let conversation = conversation(&fixture, &core);
    execute(&core, &conversation);

    let task = settle(&core, &conversation);
    assert_eq!(task.status, "approved", "{:?}", fixture.turns("worker"));
    let switches = switches(&core, &conversation);
    assert_eq!(switches.len(), 1, "{switches:?}");
    assert_eq!(switches[0]["cause"], cause, "{switches:?}");
    assert_eq!(switches[0]["from_profile"], "claude-primary");
    assert_eq!(switches[0]["to_profile"], "agy-backup");
    assert_eq!(fixture.launches("agy-backup"), 1);
    assert_eq!(fixture.results("worker"), 1);
    assert!(fixture.records("claude-primary", ".reminders").is_empty());
    let queued: Vec<Value> = events(&core, &conversation, "turn_queued")
        .into_iter()
        .filter(|event| event["role"].as_str().unwrap().starts_with("worker"))
        .map(|event| event["profile"].clone())
        .collect();
    assert_eq!(queued, [json!("claude-primary"), json!("agy-backup")]);
    fixture
}

#[test]
fn a_worker_out_of_quota_finishes_on_the_fallback() {
    finishes_on_fallback(
        |fixture| fixture.leave("claude-primary", ".after_prompt", QUOTA),
        "quota",
    );
}

#[test]
fn a_worker_that_is_logged_out_finishes_on_the_fallback() {
    finishes_on_fallback(
        |fixture| fixture.leave("claude-primary", ".after_prompt", LOGIN),
        "login",
    );
}

#[test]
fn a_worker_whose_provider_stays_overloaded_finishes_on_the_fallback() {
    let fixture = finishes_on_fallback(
        |fixture| fixture.leave("claude-primary", ".after_prompt", OVERLOAD),
        "unavailable",
    );
    assert_eq!(fixture.prompts("claude-primary").len(), 1);
}

#[test]
fn a_worker_that_fails_at_startup_is_restarted_once_and_then_switched() {
    let fixture = finishes_on_fallback(
        |fixture| fixture.leave("claude-primary", ".exit_at_startup", "5"),
        "start_failed",
    );
    let exits = std::fs::read_to_string(fixture.beside("claude-primary", ".startup_exits"));
    assert_eq!(exits.unwrap().lines().count(), 2);
}

#[test]
fn a_worker_whose_cli_is_missing_finishes_on_the_fallback() {
    let (fixture, mut config) = Fixture::new(&["claude-primary", "agy-backup"]);
    route_worker(&mut config, "claude-primary");
    let core = fixture.open(config);
    let conversation = conversation(&fixture, &core);
    // The plan starts while the CLI is there, and the worker waits for the
    // session to continue.
    core.pause(&conversation, true).unwrap();
    execute(&core, &conversation);
    std::fs::remove_file(fixture.path("claude-primary")).unwrap();
    core.pause(&conversation, false).unwrap();

    let task = settle(&core, &conversation);
    assert_eq!(task.status, "approved", "{:?}", fixture.turns("worker"));
    let switches = switches(&core, &conversation);
    assert_eq!(switches.len(), 1, "{switches:?}");
    assert_eq!(switches[0]["cause"], "cli_missing");
    assert_eq!(switches[0]["launched"], false);
    assert_eq!(fixture.launches("agy-backup"), 1);
}

/// A limit in the middle of the work: the fallback gets the worktree as it is,
/// after the blocked CLI is gone.
fn cut_off_mid_turn(single_agent: bool) {
    let (fixture, mut config) = Fixture::new(&["claude-primary", "agy-backup"]);
    route_worker(&mut config, "claude-primary");
    config.policy.single_agent = single_agent;
    fixture.leave(
        "claude-primary",
        ".edit_then_limit",
        &json!({"file": "edited.txt", "text": "half done\n", "screen": QUOTA}).to_string(),
    );
    let watched = fixture.beside("claude-primary", ".launches");
    fixture.leave("agy-backup", ".watch", watched.to_str().unwrap());
    let core = fixture.open(config);
    let conversation = conversation(&fixture, &core);
    execute(&core, &conversation);

    assert_eq!(settle(&core, &conversation).status, "approved");
    assert_eq!(switches(&core, &conversation).len(), 1);
    assert_eq!(fixture.results("worker"), 1);
    assert_eq!(fixture.launches("claude-primary"), 1);
    let backup = fixture.records("agy-backup", ".launches");
    assert_eq!(backup[0]["watched_alive"], json!([]), "{backup:?}");
    assert_eq!(backup[0]["resume"], Value::Null);
    // The one commit of the task holds what both CLIs wrote.
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .arg("-C")
            .arg(fixture.project())
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let commit = git(&["log", "--all", "--format=%H", "--", "edited.txt"]);
    let commit = commit.trim();
    assert_eq!(
        git(&["show", &format!("{commit}:edited.txt")]),
        "half done\n"
    );
    assert_eq!(
        git(&["show", &format!("{commit}:hello.txt")]),
        "from agy-backup\n"
    );
}

#[test]
fn an_uncommitted_edit_of_a_cut_off_worker_is_in_the_fallback_result() {
    cut_off_mid_turn(false);
}

#[test]
fn under_single_agent_the_blocked_cli_is_gone_before_the_fallback_starts() {
    cut_off_mid_turn(true);
}

#[test]
fn a_result_recorded_before_a_limit_launches_nothing_else() {
    let (fixture, mut config) = Fixture::new(&["claude-primary", "agy-backup"]);
    route_worker(&mut config, "claude-primary");
    config.policy.single_agent = true;
    fixture.leave("claude-primary", ".result_then_limit", QUOTA);
    let core = fixture.open(config);
    let conversation = conversation(&fixture, &core);
    execute(&core, &conversation);

    let task = settle(&core, &conversation);
    assert_eq!(task.status, "approved", "{:?}", fixture.turns("worker"));
    assert!(switches(&core, &conversation).is_empty());
    assert_eq!(fixture.launches("agy-backup"), 0);
    assert_eq!(fixture.results("worker"), 1);
}

/// A worker turn that ends, or goes on, without its profile being refused.
fn never_switches(prepare: impl FnOnce(&Fixture), drive: impl FnOnce(&Fixture, &Arc<Core>, &str)) {
    let (fixture, mut config) = Fixture::new(&["claude-primary", "agy-backup"]);
    route_worker(&mut config, "claude-primary");
    prepare(&fixture);
    let core = fixture.open(config);
    let conversation = conversation(&fixture, &core);
    execute(&core, &conversation);
    drive(&fixture, &core, &conversation);

    assert!(switches(&core, &conversation).is_empty());
    assert_eq!(fixture.launches("agy-backup"), 0);
}

fn approved(_: &Fixture, core: &Arc<Core>, conversation: &str) {
    assert_eq!(settle(core, conversation).status, "approved");
}

#[test]
fn a_failed_turn_keeps_its_profile() {
    never_switches(
        |fixture| fixture.leave("claude-primary", ".crash", ""),
        |fixture, core, conversation| {
            assert_ne!(settle(core, conversation).status, "approved");
            assert_eq!(fixture.turns("worker")[0].0, "failed");
        },
    );
}

#[test]
fn a_rejected_result_keeps_the_profile() {
    never_switches(
        |fixture| fixture.leave("agy", ".reject_once", ""),
        |fixture, core, conversation| {
            approved(fixture, core, conversation);
            assert_eq!(task(core, conversation).round, 2);
        },
    );
}

#[test]
fn prose_about_a_limit_keeps_the_profile() {
    never_switches(
        |fixture| {
            // The CLI idles at its ready prompt under the prose, the turn still
            // open, as it would under a limit.
            fixture.leave("claude-primary", ".wait_for_reminder", "");
            fixture.leave("claude-primary", ".readiness_work_signal", "✻ Working");
            fixture.leave(
                "claude-primary",
                ".final_output",
                "⏺ The code handles the case where you've hit your 5-hour limit · resets 4pm.\n",
            );
        },
        |fixture, core, conversation| {
            approved(fixture, core, conversation);
            assert_eq!(fixture.records("claude-primary", ".reminders").len(), 1);
        },
    );
}

#[test]
fn a_replayed_limit_keeps_the_profile() {
    never_switches(
        |fixture| {
            fixture.leave(
                "claude-primary",
                ".history",
                "  ⎿  You've hit your 5-hour limit · resets 1:10pm (Europe/Warsaw)\n",
            )
        },
        approved,
    );
}

#[test]
fn an_approval_dialog_and_a_cancel_keep_the_profile() {
    never_switches(
        |fixture| fixture.leave("claude-primary", ".dialog.turn", DIALOG),
        |_, core, conversation| {
            wait_for("no approval was requested", || {
                !events(core, conversation, "approval_requested").is_empty()
            });
            core.cancel(conversation);
            wait_for("the cancel never settled", || core.is_idle(conversation));
        },
    );
}

fn wait_until_holding(fixture: &Fixture, name: &str) {
    wait_for("the worker never started working", || {
        fixture.beside(name, ".holding").exists()
    });
}

#[test]
fn a_cancelled_turn_keeps_its_profile() {
    never_switches(
        |fixture| fixture.leave("claude-primary", ".hold", ""),
        |fixture, core, conversation| {
            wait_until_holding(fixture, "claude-primary");
            core.cancel(conversation);
            wait_for("the cancel never settled", || core.is_idle(conversation));
        },
    );
}

#[test]
fn a_limit_reached_while_the_daemon_stops_keeps_the_profile() {
    never_switches(
        |fixture| {
            fixture.leave("claude-primary", ".hold", "");
            fixture.leave("claude-primary", ".after_hold", QUOTA);
        },
        |fixture, core, conversation| {
            wait_until_holding(fixture, "claude-primary");
            std::fs::write(fixture.state().join("stopped"), "").unwrap();
            fixture.take("claude-primary", ".hold");
            wait_for("the turn never ended", || {
                fixture.turns("worker")[0].0 != "running" && core.is_idle(conversation)
            });
            let error = &fixture.turns("worker")[0].1;
            assert!(error.contains("[provider_limit]"), "{error}");
        },
    );
}

#[test]
fn a_pause_keeps_the_successor_waiting() {
    let (fixture, mut config) = Fixture::new(&["claude-primary", "agy-backup"]);
    route_worker(&mut config, "claude-primary");
    fixture.leave("claude-primary", ".hold", "");
    fixture.leave("claude-primary", ".after_hold", QUOTA);
    let core = fixture.open(config);
    let conversation = conversation(&fixture, &core);
    execute(&core, &conversation);
    wait_until_holding(&fixture, "claude-primary");
    core.pause(&conversation, true).unwrap();
    assert!(switches(&core, &conversation).is_empty());
    fixture.take("claude-primary", ".hold");
    // The blocked CLI is ended at once; its successor waits for the session.
    let pid = fixture.records("claude-primary", ".launches")[0]["pid"]
        .as_i64()
        .unwrap() as libc::pid_t;
    // SAFETY: signal 0 only asks whether the process exists.
    wait_for("the blocked CLI kept running", || unsafe {
        libc::kill(pid, 0) != 0
    });
    assert!(switches(&core, &conversation).is_empty());
    assert_eq!(fixture.launches("agy-backup"), 0);

    core.pause(&conversation, false).unwrap();
    assert_eq!(settle(&core, &conversation).status, "approved");
    assert_eq!(switches(&core, &conversation).len(), 1);
}

/// A limit message as long as the screen shows whole.
fn long_codex_limit(plan: &str) -> String {
    let words = format!("{plan} ").repeat(116 / (plan.len() + 1));
    let middle = format!("  {words}\n").repeat(4);
    format!("■ You've hit your usage limit. Upgrade to\n{middle}  try again later.\n›")
}

#[test]
fn every_profile_blocked_stops_the_turn_once_with_every_reason() {
    let chain = [
        "codex-first",
        "codex-second",
        "codex-third",
        "codex-fourth",
        "claude-last",
    ];
    let (fixture, mut config) = Fixture::new(&chain);
    route_worker(&mut config, "codex-first");
    for (name, plan) in chain.iter().zip(["alpha", "bravo", "gamma", "delta"]) {
        fixture.leave(name, ".after_prompt", &long_codex_limit(plan));
    }
    fixture.leave("claude-last", ".after_prompt", OVERLOAD);
    let core = fixture.open(config);
    let conversation = conversation(&fixture, &core);
    execute(&core, &conversation);

    let task = settle(&core, &conversation);
    assert_eq!(task.status, "waiting", "{:?}", fixture.turns("worker"));
    for name in chain {
        assert_eq!(
            fixture.launches(name),
            1,
            "{name}: {:?}",
            fixture.turns("worker")
        );
        assert_eq!(fixture.prompts(name).len(), 1, "{name}");
        assert!(fixture.records(name, ".reminders").is_empty(), "{name}");
    }
    assert_eq!(switches(&core, &conversation).len(), 4);
    let turns = fixture.turns("worker");
    assert_eq!(turns.len(), 5, "{turns:?}");
    let error = &turns[4].1;
    assert!(error.starts_with("[all_profiles_blocked]"), "{error}");
    assert!(error.len() > 2000, "{}", error.len());
    for reason in [
        "codex-first (quota)",
        "codex-second (quota)",
        "codex-third (quota)",
        "claude-last (unavailable)",
        "alpha",
        "bravo",
        "gamma",
        "codex-fourth (quota)",
        "delta",
        "529 Overloaded",
    ] {
        assert!(error.contains(reason), "{reason}: {error}");
    }
    let feedback = serde_json::to_string(&(&task.report, &task.feedback)).unwrap();
    assert!(feedback.contains("529 Overloaded"), "{feedback}");
    assert!(feedback.contains("codex-first (quota)"), "{feedback}");

    // The user retries once a provider is back.
    fixture.take("codex-second", ".after_prompt");
    core.resume_plan(&conversation, &task.plan_id).unwrap();
    assert_eq!(settle(&core, &conversation).status, "approved");
    assert_eq!(fixture.results("worker"), 1);
}

#[test]
fn waiting_mail_and_comments_reach_the_fallback_once() {
    let (fixture, mut config) = Fixture::new(&["claude-primary", "agy-backup"]);
    route_worker(&mut config, "claude-primary");
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    let core = fixture.open(config);
    let conversation = conversation(&fixture, &core);
    core.pause(&conversation, true).unwrap();
    execute(&core, &conversation);
    core.submit_addressed(&conversation, "Greet in French.", Some("direct-1"))
        .unwrap();
    // A comment on the task's diff goes to its worker.
    core.comment(
        &conversation,
        "diff:direct-1:hello.txt:1",
        "Sign it with a smile.",
    )
    .unwrap();
    core.pause(&conversation, false).unwrap();

    assert_eq!(settle(&core, &conversation).status, "approved");
    for name in ["claude-primary", "agy-backup"] {
        let prompts = fixture.prompts(name);
        for text in ["Greet in French.", "Sign it with a smile."] {
            assert_eq!(
                prompts[0].matches(text).count(),
                1,
                "{name}: {}",
                prompts[0]
            );
        }
    }
    let delivered = fixture.count(
        "SELECT COUNT(*) FROM mail m JOIN turns t ON t.id=m.delivered_turn
         WHERE m.recipient LIKE 'worker:%' AND t.provider='agy' AND t.status='done'",
    );
    assert_eq!(delivered, 2);
    let announced = events(&core, &conversation, "mail_delivered");
    assert_eq!(announced.len(), 1, "{announced:?}");
    assert_eq!(announced[0]["ids"], json!([1, 2]));
}

#[test]
fn a_task_reviewer_switches_to_its_fallback() {
    let (fixture, mut config) = Fixture::new(&["claude-primary", "agy-backup"]);
    config
        .routing
        .get_mut(&WorkKind::Implementation)
        .unwrap()
        .reviewer = "claude-primary".into();
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    let core = fixture.open(config);
    let conversation = conversation(&fixture, &core);
    execute(&core, &conversation);

    assert_eq!(settle(&core, &conversation).status, "approved");
    let switches = switches(&core, &conversation);
    assert_eq!(switches.len(), 1, "{switches:?}");
    assert!(
        switches[0]["role"]
            .as_str()
            .unwrap()
            .starts_with("reviewer"),
        "{switches:?}"
    );
    assert_eq!(fixture.results("reviewer"), 1);
}

#[test]
fn a_consultant_and_the_plan_reviewer_switch_to_their_fallback() {
    let (fixture, mut config) = Fixture::new(&["claude-primary", "agy-backup"]);
    for kind in [WorkKind::Analysis, WorkKind::Architecture] {
        config.routing.get_mut(&kind).unwrap().executor = "claude-primary".into();
    }
    config
        .routing
        .get_mut(&WorkKind::Orchestration)
        .unwrap()
        .reviewer = "claude-primary".into();
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    let core = fixture.open(config);
    let conversation = support::fixture_conversation(&core, &fixture.project())
        .unwrap()
        .id;
    support::select_fixture_team(&fixture.state(), &conversation, Team::NoQualityGates);
    core.send(&conversation, "inspect the project").unwrap();

    wait_for("the plan was never proposed", || {
        core.is_idle(&conversation) && !events(&core, &conversation, "plan_proposed").is_empty()
    });
    let proposed = events(&core, &conversation, "plan_proposed");
    assert_eq!(proposed[0]["review"]["approved"], true, "{proposed:?}");
    let roles: Vec<String> = switches(&core, &conversation)
        .iter()
        .map(|event| event["role"].as_str().unwrap().to_owned())
        .collect();
    assert!(
        roles.iter().any(|role| role == "plan-reviewer"),
        "{roles:?}"
    );
    assert!(
        roles.iter().any(|role| role.starts_with("planning-")),
        "{roles:?}"
    );
    assert_eq!(fixture.launches("claude-primary"), roles.len());
}

/// The session ids a double was launched with or gave itself.
fn session_ids(fixture: &Fixture, name: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for launch in fixture.records(name, ".launches") {
        ids.push(format!("session-{}", launch["pid"]));
        let args: Vec<&str> = launch["argv"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for pair in args.windows(2) {
            if ["--resume", "--session-id", "--conversation"].contains(&pair[0]) {
                ids.push(pair[1].to_owned());
            }
        }
    }
    ids
}

#[test]
fn a_restarted_daemon_resumes_without_a_foreign_session() {
    let (fixture, _) = Fixture::new(&["claude-primary", "agy-backup"]);
    let routed = "[routing.implementation]\nexecutor = ";
    let toml = fixture.toml.replace(
        &format!("{routed}\"agent\""),
        &format!("{routed}\"claude-primary\""),
    );
    assert_ne!(toml, fixture.toml);
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    fixture.leave("agy-backup", ".hold", "");
    let dir = fixture.path("");
    let _daemon = common::DaemonStateGuard(fixture.state());
    std::fs::write(dir.join("antislop.toml"), toml).unwrap();
    common::runtime_environment(&fixture.project());
    common::assert_test_socket(Path::new("../state"), &fixture.project());
    let _frontend = Command::new(env!("CARGO_BIN_EXE_antislop"))
        .current_dir(fixture.project())
        .arg("chat")
        .arg("--config")
        .arg(dir.join("antislop.toml"))
        .args(["--state", "../state", "/direct Create hello.txt"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(common::ChildGuard::new)
        .unwrap();
    wait_until_holding(&fixture, "agy-backup");
    let client = Client::at(&fixture.state());
    let control = |request| client.call(&Request::Control(request));
    let daemon = control(ControlRequest::Identity).unwrap()["pid"]
        .as_i64()
        .unwrap() as libc::pid_t;
    // SAFETY: kills the test's own daemon, as a crash would.
    unsafe { libc::kill(daemon, libc::SIGKILL) };
    fixture.take("agy-backup", ".hold");

    // The frontend restarts the daemon, which holds the interrupted work.
    wait_for("the daemon never came back", || {
        control(ControlRequest::Identity)
            .is_ok_and(|identity| identity["pid"].as_i64() != Some(i64::from(daemon)))
    });
    let conversation = control(ControlRequest::Conversations).unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_for("the work was not held", || {
        client
            .call(&Request::Conversation(ConversationRequest::Pause {
                conversation: conversation.clone(),
                paused: false,
            }))
            .is_ok()
    });
    wait_for("the task never ended", || {
        fixture.count("SELECT COUNT(*) FROM tasks WHERE status='approved'") == 1
    });

    assert_eq!(fixture.results("worker"), 1);
    let primary = session_ids(&fixture, "claude-primary");
    let backup = session_ids(&fixture, "agy-backup");
    assert_eq!(fixture.launches("claude-primary"), 2);
    assert_eq!(fixture.launches("agy-backup"), 2);
    assert!(
        primary.iter().all(|id| !backup.contains(id)),
        "{primary:?} {backup:?}"
    );
}
