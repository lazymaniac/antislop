//! Moving a turn to its profile's fallback when the provider refuses it. Every CLI is the PTY double, told by files next to it
//! how to fail.
mod common;
mod support;

use antislop::config::{Config, Effort, WorkKind};
use antislop::lean::daemon::{Client, ControlRequest, ConversationRequest, Request};
use antislop::lean::{
    Core,
    store::{Task, now_ms},
    tasks::{AgentSet, OptionalAgent},
};
use common::{wait_until, wait_until_or};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::thread;
use std::time::Duration;

const QUOTA: &str = "⎿  You've hit your 5-hour limit · resets 4pm\n❯";
const LOGIN: &str = "⎿  Not logged in · Please run /login\n❯";
const OVERLOAD: &str = "⎿  API Error: Repeated 529 Overloaded errors. The API is at capacity — \
this is usually temporary. Try again in a moment. If it persists, check https://status.claude.com.\n❯";
const DIALOG: &str = include_str!("fixtures/approvals/claude/bash_live.txt");
const AGY_DIALOG: &str = include_str!("fixtures/approvals/agy/command.txt");
const BOXED_OVERLOADS: [(&str, &str); 2] = [
    (
        "claude-primary",
        include_str!("fixtures/provider_blocks/claude/unavailable-real-overloaded-screen.txt"),
    ),
    (
        "codex-primary",
        include_str!("fixtures/provider_blocks/codex/unavailable-real-503-screen.txt"),
    ),
];

/// What Agy, Gemini and OpenCode show once they stop retrying a failed
/// connection.
const UNREACHABLE_SCREENS: [(&str, &str); 3] = [
    (
        "agy-primary",
        include_str!("fixtures/provider_blocks/agy/unavailable-real-network-screen.txt"),
    ),
    (
        "gemini-primary",
        include_str!("fixtures/provider_blocks/gemini/unavailable-real-fetch-failed-screen.txt"),
    ),
    (
        "opencode-primary",
        include_str!("fixtures/provider_blocks/opencode/unavailable-real-connect-screen.txt"),
    ),
];

const EXPIRED_LOGIN: &str =
    include_str!("fixtures/provider_blocks/claude/login-real-expired-screen.txt");

const NETWORK_FAILURES: [&str; 3] = [
    include_str!("fixtures/provider_blocks/claude/unavailable-real-connection-refused-screen.txt"),
    include_str!("fixtures/provider_blocks/claude/unavailable-real-rate-limit-screen.txt"),
    include_str!("fixtures/provider_blocks/claude/unavailable-real-server-429-screen.txt"),
];

const GATEWAY_FAILURES: [&str; 7] = [
    include_str!("fixtures/provider_blocks/claude/unavailable-real-gateway-dropped-screen.txt"),
    include_str!("fixtures/provider_blocks/claude/unavailable-real-request-timed-out-screen.txt"),
    include_str!("fixtures/provider_blocks/claude/unavailable-real-no-data-arrived-screen.txt"),
    include_str!(
        "fixtures/provider_blocks/claude/unavailable-real-timed-out-default-limit-screen.txt"
    ),
    include_str!("fixtures/provider_blocks/claude/unavailable-real-bad-gateway-screen.txt"),
    include_str!("fixtures/provider_blocks/claude/unavailable-real-no-healthy-upstream-screen.txt"),
    include_str!("fixtures/provider_blocks/claude/unavailable-real-upstream-timeout-screen.txt"),
];

const OUT_OF_CREDITS: [&str; 2] = [
    include_str!("fixtures/provider_blocks/claude/quota-real-spend-limit-screen.txt"),
    include_str!("fixtures/provider_blocks/claude/quota-real-credit-balance-screen.txt"),
];

/// An error of the CLI's own that no rule recognises, and the prompt of the
/// input box it is shown above.
const UNRECOGNISED_ERRORS: [(&str, &str, &str); 2] = [
    (
        "claude-primary",
        "∷ API Error: 400 The gateway refused this request",
        "❯",
    ),
    (
        "codex-primary",
        "■ unexpected status 400 Bad Request: the gateway refused this request",
        "› Ask Codex to do anything",
    ),
];

/// Every fixture CLI: it answers each role well enough to finish its turn.
const AGENT: &str = r#"#!/usr/bin/env python3
import json, os, re, sys
prompt = sys.argv[-1]
me = os.path.basename(sys.argv[0])
# `.answer` holds the words of this answer; `.no_plan` has the planner end its
# turn with them alone.
said = os.path.abspath(sys.argv[0]) + ".answer"
words = open(said).read() if os.path.exists(said) else None
no_plan = os.path.exists(os.path.abspath(sys.argv[0]) + ".no_plan")
# A history too long for the prompt is read in full into `.told`.
offloaded = re.search(r"already handled[^\n]*read_turn_input with input=(input-\d+)", prompt)
if offloaded:
    told, page = "", {"complete": False, "cursor": None}
    while not page["complete"]:
        page = _fixture_tool("read_turn_input", input=offloaded[1], cursor=page["cursor"])
        told += page["text"]
    with open(os.path.abspath(sys.argv[0]) + ".told", "w") as out:
        out.write(told)
PLAN = {"tasks": [{"id": "t1", "title": "Inspect", "goal": "Inspect the project",
    "acceptance_criteria": [{"id": "C1", "text": "The project was inspected"}],
    "depends_on": [], "change_kind": "none", "kind": "analysis",
    "reviewer": {"summary": "Check the inspection"}}]}
rejection = os.path.abspath(sys.argv[0]) + ".reject_once"
crash = os.path.abspath(sys.argv[0]) + ".crash_once"
if os.path.exists(crash):
    os.remove(crash)
    sys.exit("the CLI crashed")
# `.reframe` makes the interview record a reframing, and leaves how the fresh
# session of the handoff is refused.
reframe = os.path.abspath(sys.argv[0]) + ".reframe"
if "Then call submit_reframing" in prompt and os.path.exists(reframe):
    with open(reframe) as left:
        refusal = json.load(left)
    with open(os.path.abspath(sys.argv[0]) + refusal["suffix"], "w") as out:
        out.write(refusal["text"])
    answer = "```reframing\n" + json.dumps({"expert_contrast": "none", "rawest_material": "the request",
        "methods_and_tools": "inspection", "independent_evidence": "none available",
        "reframed_request": "REWRITTEN: inspect the fixture"}) + "\n```"
elif "independent Task Reviewer" in prompt and os.path.exists(rejection):
    os.remove(rejection)
    answer = "```verdict\n" + json.dumps({"approved": False, "findings": [
        {"severity": "high", "issue": "No greeting", "where": "hello.txt:1"}]}) + "\n```"
elif any(role in prompt for role in ("independent plan reviewer", "independent delivery auditor",
                                   "independent Task Reviewer", "final independent auditor",
                                   "Re-verify the updated plan")):
    answer = "```verdict\n" + json.dumps({"approved": True, "findings": []}) + "\n```"
elif "worker on a team" in prompt:
    if os.path.exists(os.path.abspath(sys.argv[0]) + ".crash"):
        sys.exit("the CLI crashed")
    with open("hello.txt", "w") as out:
        out.write("from " + me + "\n")
    answer = "Created the file."
elif ("You are the planner" in prompt or "You are the Planner" in prompt) and not no_plan:
    answer = (words or "Plan.") + "\n```plan\n" + json.dumps(PLAN) + "\n```"
else:
    answer = words or "Done."
if me == "codex":
    print(json.dumps({"type": "thread.started", "thread_id": "orchestrator"}))
    print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": answer}}))
    print(json.dumps({"type": "turn.completed", "usage": {}}))
else:
    result = {"conversation_id": "fixture", "status": "SUCCESS", "response": answer, "usage": {}}
    # `.no_session`: the CLI names no session to resume.
    if os.path.exists(os.path.abspath(sys.argv[0]) + ".no_session"):
        del result["conversation_id"]
    print(json.dumps({"event": "result", "result": result}))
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
        fs::create_dir(&project).unwrap();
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

    /// Staged and renamed, so a running double that waits for the file never
    /// reads it half written.
    fn leave(&self, name: &str, suffix: &str, text: &str) {
        let staged = self.beside(name, ".staged");
        fs::write(&staged, text).unwrap();
        fs::rename(staged, self.beside(name, suffix)).unwrap();
    }

    fn take(&self, name: &str, suffix: &str) {
        fs::remove_file(self.beside(name, suffix)).unwrap();
    }

    fn records(&self, name: &str, suffix: &str) -> Vec<Value> {
        fs::read_to_string(self.beside(name, suffix))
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
    support::choose_fixture_agents(&fixture.state(), &conversation, AgentSet::NONE);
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

/// Waits for the task to end and the conversation to go quiet.
fn settle(core: &Core, conversation: &str) -> Task {
    wait_until("the task never ended", || {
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

fn task_states(core: &Core, conversations: &[String]) -> String {
    let state = |conversation: &String| {
        let tasks = core.store.latest_plan(conversation).unwrap();
        let states: Vec<String> = tasks
            .iter()
            .map(|task| {
                format!(
                    "status={} report={:?} feedback={:?}",
                    task.status, task.report, task.feedback
                )
            })
            .collect();
        format!("\n{conversation}: {states:?}")
    };
    conversations.iter().map(state).collect()
}

fn switches(core: &Core, conversation: &str) -> Vec<Value> {
    events(core, conversation, "agent_switched")
}

fn route_worker(config: &mut Config, profile: &str) {
    config
        .routing
        .get_mut(&WorkKind::Implementation)
        .unwrap()
        .executor = Some(profile.into());
}

/// Moves `core`'s block clock past everything it remembers.
fn pass_remembered_blocks(core: &Core) {
    core.set_block_clock(|| now_ms() + 2 * 24 * 60 * 60 * 1000);
}

/// One worker turn whose primary is refused as `prepare` sets it up, finishing
/// on the fallback.
fn finishes_on_fallback(prepare: impl FnOnce(&Fixture), cause: &str) -> Fixture {
    finishes_on_fallback_from("claude-primary", prepare, cause)
}

fn finishes_on_fallback_from(
    primary: &str,
    prepare: impl FnOnce(&Fixture),
    cause: &str,
) -> Fixture {
    let (fixture, mut config) = Fixture::new(&[primary, "agy-backup"]);
    route_worker(&mut config, primary);
    prepare(&fixture);
    let core = fixture.open(config);
    let conversation = conversation(&fixture, &core);
    execute(&core, &conversation);

    let task = settle(&core, &conversation);
    assert_eq!(task.status, "approved", "{:?}", fixture.turns("worker"));
    let switches = switches(&core, &conversation);
    assert_eq!(switches.len(), 1, "{switches:?}");
    assert_eq!(switches[0]["cause"], cause, "{switches:?}");
    assert_eq!(switches[0]["from_profile"], primary);
    assert_eq!(switches[0]["to_profile"], "agy-backup");
    assert_eq!(fixture.launches("agy-backup"), 1);
    assert_eq!(fixture.results("worker"), 1);
    assert!(fixture.records(primary, ".reminders").is_empty());
    let queued: Vec<Value> = events(&core, &conversation, "turn_queued")
        .into_iter()
        .filter(|event| event["role"].as_str().unwrap().starts_with("worker"))
        .map(|event| event["profile"].clone())
        .collect();
    assert_eq!(queued, [json!(primary), json!("agy-backup")]);
    fixture
}

/// One worker turn whose primary shows `screen` after its only prompt, finishing
/// on the fallback.
fn moves_to_the_fallback(primary: &str, screen: &str, cause: &str) {
    let fixture = finishes_on_fallback_from(
        primary,
        |fixture| fixture.leave(primary, ".after_prompt", screen),
        cause,
    );
    assert_eq!(fixture.prompts(primary).len(), 1, "{primary}: {screen}");
}

#[test]
fn a_worker_out_of_quota_finishes_on_the_fallback() {
    moves_to_the_fallback("claude-primary", QUOTA, "quota");
}

#[test]
fn a_worker_that_is_logged_out_finishes_on_the_fallback() {
    moves_to_the_fallback("claude-primary", LOGIN, "login");
}

#[test]
fn a_worker_whose_provider_stays_overloaded_finishes_on_the_fallback() {
    moves_to_the_fallback("claude-primary", OVERLOAD, "unavailable");
}

#[test]
fn an_overload_shown_above_an_input_box_moves_the_worker_to_the_fallback() {
    for (primary, screen) in BOXED_OVERLOADS {
        moves_to_the_fallback(primary, screen, "unavailable");
    }
}

#[test]
fn a_worker_whose_provider_cannot_be_reached_finishes_on_the_fallback() {
    for (primary, screen) in UNREACHABLE_SCREENS {
        moves_to_the_fallback(primary, screen, "unavailable");
    }
}

#[test]
fn a_codex_worker_that_loses_the_connection_finishes_on_the_fallback() {
    let screen =
        include_str!("fixtures/provider_blocks/codex/unavailable-real-stream-closed-screen.txt");
    moves_to_the_fallback("codex-primary", screen, "unavailable");
}

#[test]
fn a_refused_connection_or_a_429_moves_the_worker_to_the_fallback() {
    for screen in NETWORK_FAILURES {
        moves_to_the_fallback("claude-primary", screen, "unavailable");
    }
}

#[test]
fn a_failure_behind_a_gateway_moves_the_worker_to_the_fallback() {
    for screen in GATEWAY_FAILURES {
        moves_to_the_fallback("claude-primary", screen, "unavailable");
    }
}

#[test]
fn an_expired_login_moves_the_worker_to_the_fallback() {
    moves_to_the_fallback("claude-primary", EXPIRED_LOGIN, "login");
}

#[test]
fn a_spend_limit_or_an_empty_credit_balance_moves_the_worker_to_the_fallback() {
    for screen in OUT_OF_CREDITS {
        moves_to_the_fallback("claude-primary", screen, "quota");
    }
}

fn keeps_running(fixture: &Fixture, core: &Core, conversation: &str, primary: &str) {
    wait_until("the worker never got its prompt", || {
        !fixture.prompts(primary).is_empty()
    });
    thread::sleep(Duration::from_secs(2));
    let screen = fs::read_to_string(fixture.beside(primary, ".after_prompt")).unwrap();
    assert_eq!(task(core, conversation).status, "working", "{screen}");
    assert!(switches(core, conversation).is_empty(), "{screen}");
    assert_eq!(fixture.turns("worker")[0].0, "running", "{screen}");
    cancel(core, conversation);
}

fn cancel(core: &Core, conversation: &str) {
    core.cancel(conversation);
    wait_until("the cancel never settled", || core.is_idle(conversation));
}

/// A worker without a fallback is shown `screen` and keeps running.
fn keeps_running_alone(screen: &str) {
    let (fixture, mut config) = Fixture::new(&["claude-primary"]);
    route_worker(&mut config, "claude-primary");
    fixture.leave("claude-primary", ".after_prompt", screen);
    let core = fixture.open(config);
    let conversation = conversation(&fixture, &core);
    execute(&core, &conversation);
    keeps_running(&fixture, &core, &conversation, "claude-primary");
}

#[test]
fn a_network_failure_leaves_a_single_profile_running() {
    NETWORK_FAILURES.into_iter().for_each(keeps_running_alone);
}

#[test]
fn a_spend_limit_or_an_empty_credit_balance_leaves_a_single_profile_running() {
    OUT_OF_CREDITS.into_iter().for_each(keeps_running_alone);
}

#[test]
fn a_failure_behind_a_gateway_leaves_a_single_profile_running() {
    GATEWAY_FAILURES.into_iter().for_each(keeps_running_alone);
}

#[test]
fn an_expired_login_leaves_a_single_profile_running() {
    keeps_running_alone(EXPIRED_LOGIN);
}

#[test]
fn an_overload_from_before_the_prompt_keeps_the_profile() {
    for (primary, screen) in BOXED_OVERLOADS {
        let (fixture, mut config) = Fixture::new(&[primary, "agy-backup"]);
        route_worker(&mut config, primary);
        let (history, input_box) = screen.split_at(screen.find('─').unwrap());
        fixture.leave(primary, ".history", history);
        fixture.leave(primary, ".after_prompt", input_box);
        let core = fixture.open(config);
        let conversation = conversation(&fixture, &core);
        execute(&core, &conversation);
        keeps_running(&fixture, &core, &conversation, primary);
        assert_eq!(fixture.launches("agy-backup"), 0, "{primary}");
    }
}

#[test]
fn a_worker_that_fails_at_startup_is_restarted_once_and_then_switched() {
    let fixture = finishes_on_fallback(
        |fixture| fixture.leave("claude-primary", ".exit_at_startup", "5"),
        "start_failed",
    );
    let exits = fs::read_to_string(fixture.beside("claude-primary", ".startup_exits"));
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
    fs::remove_file(fixture.path("claude-primary")).unwrap();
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

    let task = settle(&core, &conversation);
    assert_eq!(task.status, "approved");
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
    let commit = task.result.unwrap();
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

    // The turn succeeded, and the limit it then hit is still remembered. The
    // runtime looks for one only for a moment, which a busy machine can miss.
    let mut turns = 0;
    while fixture.count("SELECT COUNT(*) FROM provider_blocks") == 0 {
        assert!(turns < 5, "no limit after a result was remembered");
        turns += 1;
        assert!(work(&fixture, &core, "approved").is_empty());
        assert_eq!(fixture.launches("agy-backup"), 0);
        assert_eq!(fixture.results("worker"), turns);
    }
    fixture.take("claude-primary", ".result_then_limit");
    assert_eq!(
        steps(&work(&fixture, &core, "approved")),
        [step("claude-primary", "agy-backup", "quota", false)]
    );
    assert_eq!(fixture.launches("claude-primary") as i64, turns);
}

#[test]
fn a_success_keeps_a_block_learned_after_it_started() {
    let (fixture, _, core, clock) = worker_chain(&["claude-primary", "agy-backup"]);
    fixture.leave("claude-primary", ".hold", "");
    let first = conversation(&fixture, &core);
    execute(&core, &first);
    wait_until_holding(&fixture, "claude-primary");
    // A turn running beside it is refused meanwhile.
    clock.fetch_add(1, Ordering::SeqCst);
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    work(&fixture, &core, "approved");
    fixture.take("claude-primary", ".after_prompt");
    fixture.take("claude-primary", ".hold");
    assert_eq!(settle(&core, &first).status, "approved");

    assert_eq!(
        steps(&work(&fixture, &core, "approved")),
        [step("claude-primary", "agy-backup", "quota", false)]
    );
}

#[test]
fn a_block_that_cannot_be_saved_fails_the_turn_with_both_reasons() {
    let (fixture, _, core, _) = worker_chain(&["claude-primary", "agy-backup"]);
    fixture
        .database()
        .execute_batch(
            "CREATE TRIGGER refuse_blocks BEFORE INSERT ON provider_blocks
             BEGIN SELECT RAISE(ABORT,'no room for the block'); END",
        )
        .unwrap();
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    assert!(work(&fixture, &core, "waiting").is_empty());
    let (status, error) = fixture.turns("worker").remove(0);
    assert_eq!(status, "failed");
    assert!(error.contains("5-hour limit"), "{error}");
    assert!(error.contains("no room for the block"), "{error}");
    assert!(
        error.find("no room for the block") < error.find("5-hour limit"),
        "{error}"
    );
    assert_eq!(fixture.launches("agy-backup"), 0);
}

#[test]
fn a_block_that_cannot_be_cleared_keeps_the_finished_answer() {
    let (fixture, _, core, clock) = worker_chain(&["claude-primary", "agy-backup"]);
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    work(&fixture, &core, "approved");
    fixture.take("claude-primary", ".after_prompt");
    clock.fetch_add(2 * 24 * 60 * 60 * 1000, Ordering::SeqCst);
    fixture
        .database()
        .execute_batch(
            "CREATE TRIGGER keep_blocks BEFORE DELETE ON provider_blocks
             BEGIN SELECT RAISE(ABORT,'the block is stuck'); END",
        )
        .unwrap();

    let conversation = conversation(&fixture, &core);
    execute(&core, &conversation);
    let task = settle(&core, &conversation);

    assert_eq!(task.status, "approved", "{:?}", fixture.turns("worker"));
    assert!(switches(&core, &conversation).is_empty());
    assert_eq!(fixture.turns("worker").last().unwrap().0, "done");
    assert_eq!(fixture.results("worker"), 2);
    let notices = events(&core, &conversation, "notice");
    assert_eq!(notices.len(), 1, "{notices:?}");
    let text = notices[0]["text"].as_str().unwrap();
    assert!(text.contains("claude-primary"), "{text}");
    assert!(text.contains("the block is stuck"), "{text}");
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

#[test]
fn a_worker_shown_an_unrecognised_error_fails_with_it_and_keeps_its_profile() {
    let rule = "─".repeat(40);
    for (primary, error, prompt) in UNRECOGNISED_ERRORS {
        let (fixture, mut config) = Fixture::new(&[primary, "agy-backup"]);
        route_worker(&mut config, primary);
        let screen = format!("{error}\n\n{rule}\n{prompt}\n{rule}\n");
        fixture.leave(primary, ".after_prompt", &screen);
        let core = fixture.open(config);
        let conversation = conversation(&fixture, &core);
        execute(&core, &conversation);

        settle(&core, &conversation);
        let (status, failure) = fixture.turns("worker").remove(0);
        assert_eq!(status, "failed", "{failure}");
        assert!(failure.contains(error), "{failure}");
        assert!(!failure.contains("[provider_"), "{failure}");
        assert!(switches(&core, &conversation).is_empty(), "{primary}");
        let blocks = fixture.count("SELECT COUNT(*) FROM provider_blocks");
        assert_eq!(blocks, 0, "{primary}");
        assert_eq!(fixture.launches(primary), 1);
        assert_eq!(fixture.launches("agy-backup"), 0, "{primary}");
    }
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
            wait_until("no approval was requested", || {
                !events(core, conversation, "approval_requested").is_empty()
            });
            cancel(core, conversation);
        },
    );
}

fn wait_until_holding(fixture: &Fixture, name: &str) {
    wait_until("the worker never started working", || {
        fixture.beside(name, ".holding").exists()
    });
}

#[test]
fn a_cancelled_turn_keeps_its_profile() {
    never_switches(
        |fixture| fixture.leave("claude-primary", ".hold", ""),
        |fixture, core, conversation| {
            wait_until_holding(fixture, "claude-primary");
            cancel(core, conversation);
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
            fs::write(fixture.state().join("stopped"), "").unwrap();
            fixture.take("claude-primary", ".hold");
            wait_until("the turn never ended", || {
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
    wait_until("the blocked CLI kept running", || unsafe {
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
        .reviewer = Some("claude-primary".into());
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
        config.routing.get_mut(&kind).unwrap().executor = Some("claude-primary".into());
    }
    config
        .routing
        .get_mut(&WorkKind::Orchestration)
        .unwrap()
        .reviewer = Some("claude-primary".into());
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    let core = fixture.open(config);
    let conversation = support::fixture_conversation(&core, &fixture.project())
        .unwrap()
        .id;
    support::choose_fixture_agents(
        &fixture.state(),
        &conversation,
        AgentSet::from_iter([OptionalAgent::Architecture]),
    );
    core.send(&conversation, "inspect the project").unwrap();

    wait_until("the plan was never proposed", || {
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
    let launched = switches(&core, &conversation)
        .iter()
        .filter(|event| event["launched"] == true)
        .count();
    assert_eq!(fixture.launches("claude-primary"), launched);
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

/// The turns that passed over `profile` for a remembered block.
fn skips_of(fixture: &Fixture, profile: &str) -> i64 {
    fixture.count(&format!(
        "SELECT COUNT(*) FROM events WHERE kind='agent_switched'
         AND json_extract(payload,'$.from_profile')='{profile}'
         AND json_extract(payload,'$.launched')=0"
    ))
}

/// Sends `message` to a daemon running `toml`, which `chat` starts with the
/// environment `environment` leaves it. The frontend and daemon stop when the
/// result is dropped.
fn start_daemon(
    fixture: &Fixture,
    toml: String,
    message: &str,
    environment: impl FnOnce(&mut Command),
) -> (common::ChildGuard, common::DaemonStateGuard) {
    fs::write(fixture.path("antislop.toml"), toml).unwrap();
    let daemon_guard = common::DaemonStateGuard(fixture.state());
    common::runtime_environment(&fixture.project());
    common::assert_test_socket(Path::new("../state"), &fixture.project());
    let mut chat = Command::new(env!("CARGO_BIN_EXE_antislop"));
    environment(&mut chat);
    let frontend = chat
        .current_dir(fixture.project())
        .arg("chat")
        .arg("--config")
        .arg(fixture.path("antislop.toml"))
        .args(["--state", "../state", message])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(common::ChildGuard::new)
        .unwrap();
    (frontend, daemon_guard)
}

/// Sends `message` to a daemon running `toml`, kills the daemon while
/// `backup` holds the turn claude-primary was refused, and lets the restarted
/// one go on. The frontend and daemon stop when the result is dropped.
fn restart_during_the_fallback(
    fixture: &Fixture,
    backup: &str,
    toml: String,
    message: &str,
) -> (common::ChildGuard, common::DaemonStateGuard) {
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    fixture.leave(backup, ".hold", "");
    let daemon = start_daemon(fixture, toml, message, |_| {});
    kill_the_daemon_while_holding(fixture, backup);
    daemon
}

/// Kills the daemon once `backup` holds its turn, and lets the restarted one go
/// on.
fn kill_the_daemon_while_holding(fixture: &Fixture, backup: &str) {
    wait_until_holding(fixture, backup);
    let client = Client::at(&fixture.state());
    let control = |request| client.call(&Request::Control(request));
    let crashed = control(ControlRequest::Identity).unwrap()["pid"]
        .as_i64()
        .unwrap() as libc::pid_t;
    // SAFETY: kills the test's own daemon, as a crash would.
    unsafe { libc::kill(crashed, libc::SIGKILL) };
    fixture.take(backup, ".hold");

    // The frontend restarts the daemon, which holds the interrupted work.
    wait_until("the daemon never came back", || {
        control(ControlRequest::Identity)
            .is_ok_and(|identity| identity["pid"].as_i64() != Some(i64::from(crashed)))
    });
    let conversation = control(ControlRequest::Conversations).unwrap()[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    wait_until("the work was not held", || {
        client
            .call(&Request::Conversation(ConversationRequest::Pause {
                conversation: conversation.clone(),
                paused: false,
            }))
            .is_ok()
    });
}

/// `toml` with claude-primary in place of the profile each setting names.
fn routed_to_primary(toml: &str, settings: &[(&str, &str)]) -> String {
    routed(toml, "claude-primary", settings)
}

/// `toml` with `to` in place of the profile each setting names.
fn routed(toml: &str, to: &str, settings: &[(&str, &str)]) -> String {
    settings
        .iter()
        .fold(toml.to_owned(), |toml, (setting, profile)| {
            let routed = toml.replace(
                &format!("{setting} = \"{profile}\""),
                &format!("{setting} = \"{to}\""),
            );
            assert_ne!(routed, toml, "{setting}");
            routed
        })
}

const ORCHESTRATION: [(&str, &str); 2] = [
    ("[orchestrator]\nprofile", "orchestrator"),
    ("[routing.orchestration]\nexecutor", "orchestrator"),
];
const IMPLEMENTATION: (&str, &str) = ("[routing.implementation]\nexecutor", "agent");

#[test]
fn a_restarted_daemon_resumes_without_a_foreign_session() {
    let (fixture, _) = Fixture::new(&["claude-primary", "agy-backup"]);
    let toml = routed_to_primary(&fixture.toml, &[IMPLEMENTATION]);
    let _daemon =
        restart_during_the_fallback(&fixture, "agy-backup", toml, "/direct Create hello.txt");
    wait_until("the task never ended", || {
        fixture.count("SELECT COUNT(*) FROM tasks WHERE status='approved'") == 1
    });

    assert_eq!(fixture.results("worker"), 1);
    let primary = session_ids(&fixture, "claude-primary");
    let backup = session_ids(&fixture, "agy-backup");
    assert_eq!(fixture.launches("claude-primary"), 1);
    assert_eq!(skips_of(&fixture, "claude-primary"), 1);
    assert_eq!(fixture.launches("agy-backup"), 2);
    // The round continues; the interrupted CLI had not named its session.
    assert_eq!(resumed(&fixture, "agy-backup"), [Value::Null, Value::Null]);
    assert_eq!(fixture.count("SELECT MAX(round) FROM tasks"), 1);
    assert!(
        primary.iter().all(|id| !backup.contains(id)),
        "{primary:?} {backup:?}"
    );
}

#[test]
fn a_main_cli_missing_from_the_start_leaves_the_work_to_the_fallback() {
    let (fixture, _) = Fixture::new(&["claude-primary", "agy-backup"]);
    let toml = routed_to_primary(&fixture.toml, &ORCHESTRATION);
    let toml = routed_to_primary(&toml, &[IMPLEMENTATION]);
    fs::remove_file(fixture.path("claude-primary")).unwrap();
    let _daemon = start_daemon(&fixture, toml, "message-one", |_| {});
    let client = Client::at(&fixture.state());
    wait_until("the orchestrator never answered", || {
        client
            .call(&Request::Control(ControlRequest::Identity))
            .is_ok()
            && fixture.count("SELECT COUNT(*) FROM messages WHERE author='orchestrator'") == 1
    });
    let identity = client
        .call(&Request::Control(ControlRequest::Identity))
        .unwrap();
    assert_eq!(identity["launch_error"], Value::Null, "{identity}");

    send(&fixture, "/direct Create hello.txt").unwrap();
    wait_until("the task never ended", || {
        fixture.count("SELECT COUNT(*) FROM tasks WHERE status='approved'") == 1
    });

    let switches = recorded_switches(&fixture);
    for role in ["orchestrator", "worker"] {
        assert!(
            switches
                .iter()
                .any(|switch| switch["role"].as_str().unwrap().starts_with(role)),
            "{role}: {switches:?}"
        );
    }
    for switch in &switches {
        assert_eq!(switch["cause"], "cli_missing", "{switch}");
        assert_eq!(switch["launched"], false, "{switch}");
        assert_eq!(switch["to_profile"], "agy-backup", "{switch}");
    }
    assert!(fixture.results("orchestrator") >= 1);
    assert_eq!(fixture.results("worker"), 1);

    refused_by_doctor(&fixture, "claude-primary", "not an executable file", |_| {});
}

/// Sends `text` to the conversation a daemon has open.
fn send(fixture: &Fixture, text: &str) -> antislop::Result<Value> {
    let client = Client::at(&fixture.state());
    let conversations = client.call(&Request::Control(ControlRequest::Conversations))?;
    client.call(&Request::Conversation(ConversationRequest::Send {
        conversation: conversations[0]["id"].as_str().unwrap().to_owned(),
        operation_id: None,
        text: text.into(),
        to: None,
        images: vec![],
    }))
}

/// Every agent_switched event a daemon recorded, in order.
fn recorded_switches(fixture: &Fixture) -> Vec<Value> {
    let database = fixture.database();
    let mut statement = database
        .prepare("SELECT payload FROM events WHERE kind='agent_switched' ORDER BY seq")
        .unwrap();
    statement
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .map(|payload| serde_json::from_str(&payload.unwrap()).unwrap())
        .collect()
}

/// Whether `antislop doctor` passes, and its report.
fn run_doctor(fixture: &Fixture, environment: impl FnOnce(&mut Command)) -> (bool, String) {
    let mut doctor = Command::new(env!("CARGO_BIN_EXE_antislop"));
    environment(&mut doctor);
    let doctor = doctor
        .current_dir(fixture.project())
        .arg("doctor")
        .arg("--config")
        .arg(fixture.path("antislop.toml"))
        .args(["--state", "../state"])
        .output()
        .unwrap();
    let report = String::from_utf8_lossy(&doctor.stdout).into_owned();
    (doctor.status.success(), report)
}

/// `antislop doctor` fails, and says `problem` about `profile`.
fn refused_by_doctor(
    fixture: &Fixture,
    profile: &str,
    problem: &str,
    environment: impl FnOnce(&mut Command),
) {
    let (passed, report) = run_doctor(fixture, environment);
    assert!(!passed, "{report}");
    assert!(
        report
            .lines()
            .any(|line| line.contains(&format!("✗ {profile}")) && line.contains(problem)),
        "{report}"
    );
}

/// The environment of a process for which no CLI setup was run: a home of its
/// own without Agy's bridge, and Gemini settings that are not antislop's.
fn without_setup(fixture: &Fixture, gemini: bool) -> impl Fn(&mut Command) {
    let home = fixture.path("home");
    fs::create_dir_all(&home).unwrap();
    let settings = fixture.path("gemini-settings.json");
    fs::write(&settings, "{}").unwrap();
    move |command| {
        command
            .env("HOME", &home)
            .env_remove("ANTISLOP_SKIP_AGY_BRIDGE_CHECK");
        if gemini {
            command
                .env("GEMINI_CLI_SYSTEM_SETTINGS_PATH", &settings)
                .env_remove("ANTISLOP_SKIP_GEMINI_SETTINGS_CHECK");
        }
    }
}

/// The fixture's configuration with `worker` as the only worker and every other
/// role on codex, so that no other route needs a setup.
fn worker_only(fixture: &Fixture, worker: &str) -> String {
    let agent = "[profiles.agent]\nprovider = \"agy\"";
    let toml = fixture
        .toml
        .replace(agent, "[profiles.agent]\nprovider = \"codex\"");
    assert_ne!(toml, fixture.toml);
    routed(&toml, worker, &[IMPLEMENTATION])
}

/// Runs one task through a daemon and waits until it has ended in `status`.
fn daemon_work(
    fixture: &Fixture,
    toml: String,
    status: &str,
    environment: impl FnOnce(&mut Command),
) -> (common::ChildGuard, common::DaemonStateGuard) {
    let daemon = start_daemon(fixture, toml, "/direct Create hello.txt", environment);
    wait_for_daemon(fixture);
    wait_for_tasks(fixture, status, 1);
    daemon
}

/// Until it answers, the daemon may not have made its database.
fn wait_for_daemon(fixture: &Fixture) {
    let client = Client::at(&fixture.state());
    wait_until("the daemon never answered", || {
        client
            .call(&Request::Control(ControlRequest::Identity))
            .is_ok()
    });
}

fn wait_for_tasks(fixture: &Fixture, status: &str, count: i64) {
    wait_until("the task never ended", || {
        fixture.count(&format!(
            "SELECT COUNT(*) FROM tasks WHERE status='{status}'"
        )) == count
            && fixture.count("SELECT COUNT(*) FROM turns WHERE status='running'") == 0
    });
}

#[test]
fn an_agy_without_its_bridge_leaves_the_work_to_the_fallback_until_it_is_registered() {
    let (fixture, _) = Fixture::new(&["agy-primary", "codex-backup"]);
    let unset = without_setup(&fixture, false);
    let _daemon = daemon_work(
        &fixture,
        worker_only(&fixture, "agy-primary"),
        "approved",
        &unset,
    );

    let switches = recorded_switches(&fixture);
    assert_eq!(
        steps(&switches),
        [step("agy-primary", "codex-backup", "start_failed", false)]
    );
    let reason = switches[0]["reason"].as_str().unwrap();
    assert!(reason.contains("antislop setup agy"), "{reason}");
    assert_eq!(fixture.results("worker"), 1);
    assert_eq!(fixture.launches("agy-primary"), 0);
    assert_eq!(fixture.count("SELECT COUNT(*) FROM provider_blocks"), 0);
    refused_by_doctor(&fixture, "agy-primary", "antislop setup agy", &unset);

    // The user registers the bridge; the running daemon sees it on the next turn.
    let config = fixture.path("home").join(".gemini/config");
    fs::create_dir_all(&config).unwrap();
    fs::write(
        config.join("mcp_config.json"),
        r#"{"mcpServers":{"antislop":{}}}"#,
    )
    .unwrap();
    // Refused while the first plan is still being closed.
    wait_until("the second task was never taken", || {
        send(&fixture, "/direct Create hello.txt again").is_ok()
    });
    wait_for_tasks(&fixture, "approved", 2);

    assert_eq!(recorded_switches(&fixture).len(), 1);
    assert_eq!(fixture.launches("agy-primary"), 1);
    assert_eq!(fixture.results("worker"), 2);
}

#[test]
fn an_agy_without_its_bridge_in_the_middle_of_a_chain_is_passed() {
    let chain = ["claude-primary", "agy-second", "codex-last"];
    let (fixture, _) = Fixture::new(&chain);
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    let _daemon = daemon_work(
        &fixture,
        worker_only(&fixture, "claude-primary"),
        "approved",
        without_setup(&fixture, false),
    );

    assert_eq!(
        steps(&recorded_switches(&fixture)),
        [
            step("claude-primary", "agy-second", "quota", true),
            step("agy-second", "codex-last", "start_failed", false),
        ]
    );
    assert_eq!(fixture.launches("agy-second"), 0);
    assert_eq!(fixture.launches("codex-last"), 1);
    assert_eq!(fixture.results("worker"), 1);
}

#[test]
fn an_agy_without_its_bridge_at_the_end_of_a_chain_stops_the_turn_with_every_reason() {
    let (fixture, _) = Fixture::new(&["claude-primary", "agy-last"]);
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    let _daemon = daemon_work(
        &fixture,
        worker_only(&fixture, "claude-primary"),
        "waiting",
        without_setup(&fixture, false),
    );

    let turns = fixture.turns("worker");
    assert_eq!(turns.len(), 2, "{turns:?}");
    let error = &turns[1].1;
    assert!(error.starts_with("[all_profiles_blocked]"), "{error}");
    for reason in [
        "claude-primary (quota)",
        "5-hour limit",
        "agy-last (start_failed)",
        "antislop setup agy",
    ] {
        assert!(error.contains(reason), "{reason}: {error}");
    }
    assert_eq!(fixture.launches("agy-last"), 0);
    // Only the provider's refusal is remembered.
    assert_eq!(fixture.count("SELECT COUNT(*) FROM provider_blocks"), 1);
}

#[test]
fn a_gemini_without_its_settings_leaves_the_work_to_the_fallback() {
    let (fixture, _) = Fixture::new(&["gemini-primary", "codex-backup"]);
    let unset = without_setup(&fixture, true);
    let toml = worker_only(&fixture, "gemini-primary");
    let _daemon = daemon_work(&fixture, toml, "approved", &unset);

    let switches = recorded_switches(&fixture);
    assert_eq!(
        steps(&switches),
        [step(
            "gemini-primary",
            "codex-backup",
            "start_failed",
            false
        )]
    );
    let reason = switches[0]["reason"].as_str().unwrap();
    assert!(reason.contains("antislop setup gemini"), "{reason}");
    assert_eq!(fixture.launches("gemini-primary"), 0);
    assert_eq!(fixture.results("worker"), 1);
    assert_eq!(fixture.count("SELECT COUNT(*) FROM provider_blocks"), 0);

    // Neither the launch check nor doctor asks for Gemini's setup.
    let identity = Client::at(&fixture.state())
        .call(&Request::Control(ControlRequest::Identity))
        .unwrap();
    assert_eq!(identity["launch_error"], Value::Null, "{identity}");
    let (_, report) = run_doctor(&fixture, &unset);
    assert!(report.contains("✓ gemini-primary"), "{report}");
}

/// A chain of one gets no fallback handling.
fn alone(fixture: &Fixture, worker: &str) -> String {
    let toml = worker_only(fixture, worker);
    let single = toml.replace("fallback = []\n", "");
    assert_ne!(single, toml);
    single
}

#[test]
fn a_lone_agy_without_its_bridge_is_refused_at_plan_start() {
    let (fixture, _) = Fixture::new(&["agy-primary"]);
    let _daemon = start_daemon(
        &fixture,
        alone(&fixture, "agy-primary"),
        "message-one",
        without_setup(&fixture, false),
    );
    wait_for_daemon(&fixture);
    wait_until("the orchestrator never answered", || {
        fixture.count("SELECT COUNT(*) FROM messages WHERE author='orchestrator'") == 1
    });

    let refused = send(&fixture, "/direct Create hello.txt")
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains(
            "profile `agy-primary`: agy cannot reach antislop yet: run `antislop setup agy` once"
        ),
        "{refused}"
    );
    assert_eq!(fixture.turns("worker"), []);
    assert_eq!(fixture.launches("agy-primary"), 0);
}

#[test]
fn a_lone_gemini_without_its_settings_fails_its_turn_as_before() {
    let (fixture, _) = Fixture::new(&["gemini-primary"]);
    let _daemon = daemon_work(
        &fixture,
        alone(&fixture, "gemini-primary"),
        "failed",
        without_setup(&fixture, true),
    );

    let (status, error) = fixture.turns("worker").remove(0);
    assert_eq!(status, "failed");
    assert!(
        error.contains("gemini cannot reach antislop yet: run `sudo antislop setup gemini` once"),
        "{error}"
    );
    assert!(recorded_switches(&fixture).is_empty());
    assert_eq!(fixture.launches("gemini-primary"), 0);
}

/// The first profile of `chain`, which falls back to the others, runs the
/// orchestrator.
fn orchestrated_by(chain: &[&str]) -> (Fixture, Config) {
    let (fixture, mut config) = Fixture::new(chain);
    config.orchestrator.profile = chain[0].into();
    let orchestration = config.routing.get_mut(&WorkKind::Orchestration).unwrap();
    orchestration.executor = Some(chain[0].into());
    (fixture, config)
}

fn orchestrated_by_primary(backup: &str) -> (Fixture, Config) {
    orchestrated_by(&["claude-primary", backup])
}

/// The orchestrator's answers in the conversation.
fn answers(core: &Core, conversation: &str) -> usize {
    core.store
        .messages_by(conversation, "orchestrator", 0)
        .unwrap()
        .len()
}

fn wait_for_answers(core: &Core, conversation: &str, count: usize) {
    wait_until("the orchestrator never answered", || {
        core.is_idle(conversation) && answers(core, conversation) == count
    });
}

/// The session each launch of a double resumed, `null` for a fresh one.
fn resumed(fixture: &Fixture, name: &str) -> Vec<Value> {
    fixture
        .records(name, ".launches")
        .iter()
        .map(|launch| launch["resume"].clone())
        .collect()
}

/// How often the first message, the second and so on is in `prompt`.
fn occurrences(prompt: &str) -> [usize; 3] {
    ["message-one", "message-two", "message-three"].map(|text| prompt.matches(text).count())
}

const HANDLED: &str = "Earlier messages, already handled (context only; do not answer them again)";
const WORDS: [&str; 4] = [
    "message-one",
    "message-two",
    "message-three",
    "message-four",
];

/// The history block of `prompt`, and everything outside it.
fn history(prompt: &str) -> (&str, String) {
    assert_eq!(prompt.matches(HANDLED).count(), 1, "{prompt}");
    let (before, from) = prompt.split_once(HANDLED).unwrap();
    let (_, body) = from
        .split_once("BEGIN ANTISLOP_REFERENCE_DATA\n")
        .expect(prompt);
    let (block, after) = body
        .split_once("\nEND ANTISLOP_REFERENCE_DATA")
        .expect(prompt);
    (block, format!("{before}{after}"))
}

/// Sends message `number` and waits for `name` to answer it in words of its own.
fn exchange(fixture: &Fixture, core: &Arc<Core>, conversation: &str, name: &str, number: usize) {
    fixture.leave(name, ".answer", &format!("MY-ANSWER-{number}"));
    core.send(conversation, WORDS[number - 1]).unwrap();
    wait_for_answers(core, conversation, number);
}

/// The history block of the first `count` messages and their answers.
fn exchanges(count: usize) -> String {
    let exchange = |index: usize| {
        let number = index + 1;
        format!(
            "[user]\n{}\n\n[orchestrator]\nMY-ANSWER-{number}",
            WORDS[index]
        )
    };
    (0..count).map(exchange).collect::<Vec<_>>().join("\n\n")
}

/// `prompt` tells the first `count` exchanges in its history block and asks
/// only the next message.
fn tells_the_exchanges(prompt: &str, count: usize) {
    let (block, rest) = history(prompt);
    assert_eq!(block, exchanges(count), "{prompt}");
    for (index, word) in WORDS.iter().enumerate() {
        let asked = usize::from(index == count);
        assert_eq!(rest.matches(word).count(), asked, "{word}: {prompt}");
    }
    assert!(!rest.contains("MY-ANSWER"), "{prompt}");
}

/// A new session without a switch before it: `prompt` holds the first `count`
/// exchanges as the conversation's history, and asks the next message.
fn retains_the_exchanges(prompt: &str, count: usize) {
    assert!(!prompt.contains(HANDLED), "{prompt}");
    let (history, asked) = prompt
        .split_once("\nEND ANTISLOP_REFERENCE_DATA")
        .expect(prompt);
    assert!(
        history.contains("Retained conversation history"),
        "{prompt}"
    );
    for (index, word) in WORDS.iter().enumerate() {
        let answer = format!("MY-ANSWER-{}", index + 1);
        let retained = usize::from(index < count);
        assert_eq!(history.matches(word).count(), retained, "{word}: {prompt}");
        assert_eq!(history.matches(&answer).count(), retained, "{prompt}");
        let next = usize::from(index == count);
        assert_eq!(asked.matches(word).count(), next, "{word}: {prompt}");
    }
}

#[test]
fn a_fallback_and_the_returning_main_agent_are_told_the_earlier_answers() {
    let (fixture, config) = orchestrated_by_primary("agy-backup");
    let core = fixture.open(config);
    let conversation = core.start(&fixture.project()).unwrap().id;
    exchange(&fixture, &core, &conversation, "claude-primary", 1);
    exchange(&fixture, &core, &conversation, "claude-primary", 2);
    // The resumed session has its history already.
    let resumed_prompt = &fixture.prompts("claude-primary")[1];
    assert!(!resumed_prompt.contains(HANDLED), "{resumed_prompt}");

    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    exchange(&fixture, &core, &conversation, "agy-backup", 3);
    tells_the_exchanges(&fixture.prompts("agy-backup")[0], 2);

    fixture.take("claude-primary", ".after_prompt");
    pass_remembered_blocks(&core);
    exchange(&fixture, &core, &conversation, "claude-primary", 4);
    assert_eq!(
        resumed(&fixture, "claude-primary").last(),
        Some(&Value::Null)
    );
    tells_the_exchanges(fixture.prompts("claude-primary").last().unwrap(), 3);
}

/// The history block of a fallback that takes over after one exchange.
fn told_after_one_exchange(asked: &str, answer: &str, next: &str) -> String {
    let (fixture, config) = orchestrated_by_primary("agy-backup");
    let core = fixture.open(config);
    let conversation = core.start(&fixture.project()).unwrap().id;
    fixture.leave("claude-primary", ".answer", answer);
    core.send(&conversation, asked).unwrap();
    wait_for_answers(&core, &conversation, 1);
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    core.send(&conversation, next).unwrap();
    wait_for_answers(&core, &conversation, 2);
    let prompt = fixture.prompts("agy-backup").remove(0);
    history(&prompt).0.to_owned()
}

#[test]
fn words_repeated_elsewhere_in_the_prompt_leave_the_history_whole() {
    let long = format!("Read this:\nyes\n{}", "and more\n".repeat(1500));
    for (asked, answer, next) in [
        ("continue", "MY-ANSWER-1", "continue"),
        (
            "Fix the parser",
            "MY-ANSWER-1",
            "Fix the parser\nand add tests",
        ),
        ("message-one", "yes", "You answered:\nyes\nWhy?"),
        // Long enough to be an indexed input.
        ("message-one", "yes", long.as_str()),
    ] {
        assert_eq!(
            told_after_one_exchange(asked, answer, next),
            format!("[user]\n{asked}\n\n[orchestrator]\n{answer}"),
        );
    }
}

#[test]
fn a_restart_during_a_fallback_turn_keeps_the_earlier_answers() {
    let (fixture, _) = Fixture::new(&["claude-primary", "agy-backup"]);
    let toml = routed_to_primary(&fixture.toml, &ORCHESTRATION);
    fixture.leave("claude-primary", ".answer", "MY-ANSWER-1");
    let _first = start_daemon(&fixture, toml.clone(), WORDS[0], |_| {});
    wait_for_daemon(&fixture);
    let answered = |count: i64| {
        wait_until("the question was never answered", || {
            fixture.count("SELECT COUNT(*) FROM messages WHERE author='orchestrator'") == count
                && fixture.count("SELECT COUNT(*) FROM turns WHERE status='running'") == 0
        });
    };
    answered(1);
    let _daemon = restart_during_the_fallback(&fixture, "agy-backup", toml, WORDS[1]);
    answered(2);

    let prompts = fixture.prompts("agy-backup");
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    for prompt in &prompts {
        tells_the_exchanges(prompt, 1);
    }
}

#[test]
fn a_completed_reframing_bounds_the_earlier_answers() {
    let (fixture, config) = orchestrated_by_primary("agy-backup");
    let core = fixture.open(config);
    let conversation = core.start(&fixture.project()).unwrap().id;
    exchange(&fixture, &core, &conversation, "claude-primary", 1);
    let refusal = json!({"suffix": ".after_prompt", "text": QUOTA});
    fixture.leave("claude-primary", ".reframe", &refusal.to_string());
    exchange(&fixture, &core, &conversation, "agy-backup", 2);
    // A pending handoff continues from its record alone.
    let pending = &fixture.prompts("agy-backup")[0];
    assert!(!pending.contains(HANDLED), "{pending}");

    fixture.take("claude-primary", ".after_prompt");
    fixture.take("claude-primary", ".reframe");
    pass_remembered_blocks(&core);
    exchange(&fixture, &core, &conversation, "claude-primary", 3);
    let prompt = fixture.prompts("claude-primary").pop().unwrap();
    let (block, rest) = history(&prompt);
    assert_eq!(block, "[orchestrator]\nMY-ANSWER-2", "{prompt}");
    assert!(!rest.contains("MY-ANSWER"), "{prompt}");
}

#[test]
fn a_long_history_is_offloaded_and_read_in_full() {
    let (fixture, config) = orchestrated_by_primary("agy-backup");
    let core = fixture.open(config);
    let conversation = core.start(&fixture.project()).unwrap().id;
    let long = vec!["MY-ANSWER-1 é long line"; 800].join("\n");
    fixture.leave("claude-primary", ".answer", &long);
    core.send(&conversation, WORDS[0]).unwrap();
    wait_for_answers(&core, &conversation, 1);
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    exchange(&fixture, &core, &conversation, "agy-backup", 2);

    let prompt = &fixture.prompts("agy-backup")[0];
    assert!(prompt.contains(&format!("{HANDLED} (")), "{prompt}");
    assert!(!prompt.contains("MY-ANSWER-1"), "{prompt}");
    let told = fs::read_to_string(fixture.beside("agy-backup", ".told")).unwrap();
    assert_eq!(
        told,
        format!("[user]\nmessage-one\n\n[orchestrator]\n{long}")
    );
}

#[test]
fn an_unused_fallback_adds_no_history_of_its_own() {
    let (fixture, config) = orchestrated_by_primary("agy-backup");
    let core = fixture.open(config.clone());
    let conversation = core.start(&fixture.project()).unwrap().id;
    exchange(&fixture, &core, &conversation, "claude-primary", 1);
    // An edited profile starts a fresh session.
    let mut edited = config;
    edited.profiles.get_mut("claude-primary").unwrap().effort = Effort::Low;
    core.replace_config(edited);
    exchange(&fixture, &core, &conversation, "claude-primary", 2);

    assert_eq!(
        resumed(&fixture, "claude-primary"),
        [Value::Null, Value::Null]
    );
    retains_the_exchanges(&fixture.prompts("claude-primary")[1], 1);
    assert!(switches(&core, &conversation).is_empty());
}

#[test]
fn an_orchestrator_turn_finishes_on_the_fallback_with_one_answer() {
    let (fixture, config) = orchestrated_by_primary("agy-backup");
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    let core = fixture.open(config);
    let conversation = core.start(&fixture.project()).unwrap().id;
    core.send(&conversation, "Hello there.").unwrap();

    wait_for_answers(&core, &conversation, 1);
    let switches = switches(&core, &conversation);
    assert_eq!(switches.len(), 1, "{switches:?}");
    assert_eq!(switches[0]["role"], "orchestrator");
    assert_eq!(switches[0]["to_profile"], "agy-backup");
    assert_eq!(fixture.launches("claude-primary"), 1);
    assert_eq!(fixture.launches("agy-backup"), 1);
    assert_eq!(fixture.results("orchestrator"), 1);
}

#[test]
fn a_planner_turn_finishes_on_the_fallback_with_one_plan() {
    let (fixture, mut config) = Fixture::new(&["claude-primary", "agy-backup"]);
    config
        .routing
        .get_mut(&WorkKind::Planning)
        .unwrap()
        .executor = Some("claude-primary".into());
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    let core = fixture.open(config);
    let conversation = support::fixture_conversation(&core, &fixture.project())
        .unwrap()
        .id;
    support::choose_fixture_agents(&fixture.state(), &conversation, AgentSet::NONE);
    core.send(&conversation, "inspect the project").unwrap();

    wait_until("the plan was never proposed", || {
        core.is_idle(&conversation) && !events(&core, &conversation, "plan_proposed").is_empty()
    });
    let switches = switches(&core, &conversation);
    assert_eq!(switches.len(), 1, "{switches:?}");
    assert_eq!(switches[0]["role"], "planner");
    assert_eq!(events(&core, &conversation, "plan_proposed").len(), 1);
    assert_eq!(fixture.results("planner"), 1);
    assert_eq!(fixture.launches("agy-backup"), 1);
}

#[test]
fn the_fallback_and_then_the_main_agent_get_every_message_they_have_not_seen() {
    let (fixture, config) = orchestrated_by_primary("agy-backup");
    let core = fixture.open(config);
    let conversation = core.start(&fixture.project()).unwrap().id;
    // A failed turn leaves its message unanswered, seen by the primary alone.
    fixture.leave("claude-primary", ".crash_once", "");
    core.send(&conversation, "message-one").unwrap();
    wait_until("the first turn never failed", || {
        core.is_idle(&conversation)
            && fixture
                .turns("orchestrator")
                .iter()
                .any(|turn| turn.0 == "failed")
    });
    assert!(switches(&core, &conversation).is_empty());

    fixture.leave("claude-primary", ".hold", "");
    fixture.leave("claude-primary", ".after_hold", QUOTA);
    fixture.leave("agy-backup", ".hold", "");
    core.send(&conversation, "message-two").unwrap();
    wait_until_holding(&fixture, "claude-primary");
    fixture.take("claude-primary", ".hold");
    wait_until_holding(&fixture, "agy-backup");
    pass_remembered_blocks(&core);
    core.send(&conversation, "message-three").unwrap();
    fixture.take("claude-primary", ".after_hold");
    fixture.take("agy-backup", ".hold");
    wait_for_answers(&core, &conversation, 2);

    let primary = fixture.prompts("claude-primary");
    assert_eq!(primary.len(), 3, "{primary:?}");
    // The resumed session is not given what it already saw.
    assert_eq!(occurrences(&primary[1]), [0, 1, 0], "{}", primary[1]);
    let backup = fixture.prompts("agy-backup");
    assert_eq!(backup.len(), 1, "{backup:?}");
    assert_eq!(occurrences(&backup[0]), [1, 1, 0], "{}", backup[0]);
    // The main agent returns in a fresh session, with what the fallback
    // handled.
    let launches = resumed(&fixture, "claude-primary");
    assert!(launches[1].is_string(), "{launches:?}");
    assert_eq!(launches[2], Value::Null, "{launches:?}");
    assert_eq!(occurrences(&primary[2]), [1, 1, 1], "{}", primary[2]);
}

#[test]
fn a_restart_during_a_fallback_orchestrator_turn_still_answers_the_question() {
    let (fixture, _) = Fixture::new(&["claude-primary", "agy-backup"]);
    let toml = routed_to_primary(&fixture.toml, &ORCHESTRATION);
    let _daemon = restart_during_the_fallback(&fixture, "agy-backup", toml, "message-one");
    wait_until("the question was never answered", || {
        fixture.count("SELECT COUNT(*) FROM messages WHERE author='orchestrator'") == 1
    });

    assert_eq!(fixture.results("orchestrator"), 1);
    assert_eq!(resumed(&fixture, "claude-primary"), [Value::Null]);
    assert_eq!(skips_of(&fixture, "claude-primary"), 1);
    assert_eq!(resumed(&fixture, "agy-backup"), [Value::Null, Value::Null]);
    let primary = session_ids(&fixture, "claude-primary");
    let backup = session_ids(&fixture, "agy-backup");
    assert!(
        primary.iter().all(|id| !backup.contains(id)),
        "{primary:?} {backup:?}"
    );
    let prompt = &fixture.prompts("agy-backup")[1];
    assert_eq!(occurrences(prompt), [1, 0, 0], "{prompt}");
}

/// An interview turn records a reframing, and the primary is refused in the
/// fresh session of the handoff as `suffix` and `text` set it up.
fn a_handoff_survives_a_block(
    suffix: &str,
    text: &str,
    cause: &str,
) -> (Fixture, Arc<Core>, String) {
    let (fixture, config) = orchestrated_by_primary("agy-backup");
    fixture.leave(
        "claude-primary",
        ".reframe",
        &json!({"suffix": suffix, "text": text}).to_string(),
    );
    let core = fixture.open(config);
    let conversation = core.start(&fixture.project()).unwrap().id;
    core.send(&conversation, "Inspect the project").unwrap();

    wait_until("the handoff never completed", || {
        core.is_idle(&conversation)
            && !events(&core, &conversation, "interview_reframing").is_empty()
            && core
                .store
                .pending_interview_reframings(&conversation)
                .unwrap()
                .is_empty()
    });
    let switches = switches(&core, &conversation);
    assert_eq!(switches.len(), 1, "{:?}", fixture.turns("orchestrator"));
    assert_eq!(switches[0]["cause"], cause, "{switches:?}");
    assert_eq!(answers(&core, &conversation), 1);
    let backup = fixture.prompts("agy-backup");
    assert_eq!(backup.len(), 1, "{backup:?}");
    assert!(backup[0].contains("REWRITTEN"), "{}", backup[0]);
    assert_eq!(resumed(&fixture, "agy-backup"), [Value::Null]);
    let completed_by_the_fallback = fixture.count(
        "SELECT COUNT(*) FROM interview_reframings r JOIN turns t ON t.id=r.completed_turn
         WHERE r.state='completed' AND t.provider='agy'",
    );
    assert_eq!(completed_by_the_fallback, 1);
    (fixture, core, conversation)
}

#[test]
fn an_interview_handoff_survives_a_block_before_its_session_claim() {
    let (fixture, ..) = a_handoff_survives_a_block(".exit_at_startup", "1", "start_failed");
    // The handoff is not restarted on the same profile.
    let exits = fs::read_to_string(fixture.beside("claude-primary", ".startup_exits"));
    assert_eq!(exits.unwrap().lines().count(), 1);
    assert_eq!(fixture.prompts("claude-primary").len(), 1);
}

#[test]
fn an_interview_handoff_survives_a_block_after_its_session_claim() {
    let (fixture, core, conversation) = a_handoff_survives_a_block(".after_prompt", QUOTA, "quota");
    assert_eq!(fixture.prompts("claude-primary").len(), 2);

    // The main agent returns after the handoff was completed, and the
    // interview goes on from the reframed request.
    fixture.take("claude-primary", ".after_prompt");
    fixture.take("claude-primary", ".reframe");
    pass_remembered_blocks(&core);
    core.send(&conversation, "message-two").unwrap();
    wait_for_answers(&core, &conversation, 2);
    assert_eq!(resumed(&fixture, "claude-primary")[2], Value::Null);
    let prompt = &fixture.prompts("claude-primary")[2];
    for recorded in ["REWRITTEN", "independent_evidence:\nnone available"] {
        assert!(prompt.contains(recorded), "{recorded}: {prompt}");
    }
    // What led to the reframing is provenance, not an earlier message.
    let (_, original) = prompt
        .split_once("Original user input (provenance)")
        .expect(prompt);
    assert!(original.contains("Inspect the project"), "{prompt}");
    assert_eq!(prompt.matches("Inspect the project").count(), 1, "{prompt}");
    // Only what was recorded after the boundary: the fallback's answer.
    let (block, _) = history(prompt);
    assert_eq!(block, "[orchestrator]\nDone.", "{prompt}");
}

#[test]
fn an_orchestrator_with_every_profile_blocked_reports_once_and_answers_later() {
    let (fixture, config) = orchestrated_by_primary("codex-backup");
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    fixture.leave("codex-backup", ".after_prompt", &long_codex_limit("alpha"));
    let core = fixture.open(config);
    let conversation = core.start(&fixture.project()).unwrap().id;
    core.send(&conversation, "message-one").unwrap();
    wait_until("the turn never ended", || {
        core.is_idle(&conversation) && fixture.turns("orchestrator").len() == 2
    });
    // Nothing starts the refused turn again by itself.
    thread::sleep(Duration::from_secs(2));
    assert!(core.is_idle(&conversation));
    assert_eq!(fixture.turns("orchestrator").len(), 2);
    assert_eq!(fixture.launches("claude-primary"), 1);
    assert_eq!(fixture.launches("codex-backup"), 1);
    assert_eq!(answers(&core, &conversation), 0);
    let failures: Vec<String> = events(&core, &conversation, "turn_finished")
        .into_iter()
        .filter(|event| event["status"] == "failed" && event["switched_to"].is_null())
        .map(|event| event["error"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(failures.len(), 1, "{failures:?}");
    for reason in [
        "[all_profiles_blocked]",
        "claude-primary (quota)",
        "5-hour limit",
        "codex-backup (quota)",
        "alpha",
    ] {
        assert!(failures[0].contains(reason), "{reason}: {}", failures[0]);
    }

    fixture.take("claude-primary", ".after_prompt");
    core.send(&conversation, "message-two").unwrap();
    wait_for_answers(&core, &conversation, 1);
    assert_eq!(
        resumed(&fixture, "claude-primary"),
        [Value::Null, Value::Null]
    );
    let prompt = &fixture.prompts("claude-primary")[1];
    assert_eq!(occurrences(prompt), [1, 1, 0], "{prompt}");
}

/// Sends `message` and waits for the planner to have answered `count` times.
fn planned(core: &Arc<Core>, conversation: &str, message: &str, count: usize) {
    core.send(conversation, message).unwrap();
    wait_for_planner(core, conversation, count);
}

fn wait_for_planner(core: &Core, conversation: &str, count: usize) {
    let authored = |author| {
        core.store
            .messages_by(conversation, author, 0)
            .unwrap()
            .len()
    };
    wait_until("the planner never answered", || {
        core.is_idle(conversation) && authored("planner") + authored("planner-draft") == count
    });
}

/// Every one of `told` is in `prompt` once, in its history block, and every
/// one of `elsewhere` once outside it.
fn holds_each_once(prompt: &str, told: &[&str], elsewhere: &[&str]) {
    let (block, rest) = history(prompt);
    for (texts, part) in [(told, block), (elsewhere, rest.as_str())] {
        for text in texts {
            assert_eq!(prompt.matches(text).count(), 1, "{text}: {prompt}");
            assert!(part.contains(text), "{text}: {prompt}");
        }
    }
}

/// What the planner and the user said before claude-primary is refused.
const PLANNED_BEFORE: [&str; 4] = ["MY-DRAFT-1", "message-two", "MY-WORDS-2", "MY-BLOCKER"];

/// claude-primary, which falls back to agy-backup, drafts a plan, answers in
/// words and then meets a blocker.
fn planned_by_primary() -> (Fixture, Arc<Core>, String) {
    let (fixture, mut config) = Fixture::new(&["claude-primary", "agy-backup"]);
    let planning = config.routing.get_mut(&WorkKind::Planning).unwrap();
    planning.executor = Some("claude-primary".into());
    let core = fixture.open(config);
    let conversation = support::fixture_conversation(&core, &fixture.project())
        .unwrap()
        .id;
    support::choose_fixture_agents(&fixture.state(), &conversation, AgentSet::NONE);
    fixture.leave("claude-primary", ".answer", "MY-DRAFT-1");
    planned(&core, &conversation, "message-one", 1);
    fixture.leave("claude-primary", ".answer", "MY-WORDS-2");
    fixture.leave("claude-primary", ".no_plan", "");
    planned(&core, &conversation, "message-two", 2);
    // As the runtime records a failed planning preparation.
    core.store
        .add_message(&conversation, "planner-blocker", "MY-BLOCKER")
        .unwrap();
    (fixture, core, conversation)
}

/// The plan's scope section holds the first request already, so the history
/// block of a later planner does not.
fn the_fallback_planner_is_told(fixture: &Fixture, core: &Arc<Core>, conversation: &str) {
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    fixture.leave("agy-backup", ".answer", "MY-DRAFT-3");
    planned(core, conversation, "message-three", 3);
    let prompt = &fixture.prompts("agy-backup")[0];
    holds_each_once(prompt, &PLANNED_BEFORE, &["message-one", "message-three"]);
}

fn the_returning_planner_is_told(fixture: &Fixture, core: &Arc<Core>, conversation: &str) {
    fixture.take("claude-primary", ".after_prompt");
    fixture.take("claude-primary", ".no_plan");
    pass_remembered_blocks(core);
    fixture.leave("claude-primary", ".answer", "MY-DRAFT-4");
    planned(core, conversation, "message-four", 4);
    assert_eq!(
        resumed(fixture, "claude-primary").last(),
        Some(&Value::Null)
    );
    let prompt = fixture.prompts("claude-primary").pop().unwrap();
    let told = [&PLANNED_BEFORE[..], &["message-three", "MY-DRAFT-3"]].concat();
    holds_each_once(&prompt, &told, &["message-one", "message-four"]);
}

/// A comment on the plan has its turn hold the reviewed draft itself.
fn a_commented_draft_is_not_told_again(fixture: &Fixture, core: &Arc<Core>, conversation: &str) {
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    fixture.leave("agy-backup", ".answer", "MY-DRAFT-5");
    core.comment(conversation, "plan", "message-five").unwrap();
    let plan = core.store.latest_plan(conversation).unwrap().remove(0);
    core.review_comments(conversation, &plan.plan_id).unwrap();
    wait_for_planner(core, conversation, 5);
    let prompt = fixture.prompts("agy-backup").pop().unwrap();
    assert!(prompt.contains("Referenced plan"), "{prompt}");
    assert!(!prompt.contains("MY-DRAFT-4"), "{prompt}");
    let later = ["message-three", "MY-DRAFT-3", "message-four"];
    let told = [&PLANNED_BEFORE[..], &later].concat();
    holds_each_once(&prompt, &told, &["message-one", "message-five"]);
}

#[test]
fn a_planner_fallback_and_the_returning_planner_are_told_drafts_and_blockers() {
    let (fixture, core, conversation) = planned_by_primary();
    the_fallback_planner_is_told(&fixture, &core, &conversation);
    the_returning_planner_is_told(&fixture, &core, &conversation);
    a_commented_draft_is_not_told_again(&fixture, &core, &conversation);
}

#[test]
fn a_returning_plan_reviewer_starts_afresh_with_what_its_fallback_answered() {
    let (fixture, core, conversation) = reviewed_by_primary(AgentSet::NONE);
    let proposed = |count: usize| {
        wait_until("the plan was never proposed", || {
            core.is_idle(&conversation)
                && events(&core, &conversation, "plan_proposed").len() == count
        });
    };
    core.send(&conversation, "message-one").unwrap();
    proposed(1);
    assert_eq!(switches(&core, &conversation).len(), 1);

    fixture.take("claude-primary", ".after_prompt");
    pass_remembered_blocks(&core);
    core.send(&conversation, "message-two").unwrap();
    proposed(2);

    assert_eq!(
        resumed(&fixture, "claude-primary"),
        [Value::Null, Value::Null]
    );
    // A fresh session is told every message, not only those after the
    // fallback's answer.
    let prompt = &fixture.prompts("claude-primary")[1];
    let (_, told) = prompt.split_once("New messages:").expect(prompt);
    assert_eq!(occurrences(told), [1, 1, 0], "{prompt}");
}

/// A clock for `core`'s block memory that moves only when the test moves it.
fn stopped_clock(core: &Core) -> Arc<AtomicI64> {
    let clock = Arc::new(AtomicI64::new(now_ms()));
    let read = clock.clone();
    core.set_block_clock(move || read.load(Ordering::SeqCst));
    clock
}

/// A core whose worker is `chain`'s first profile, falling back to the others.
fn worker_chain(chain: &[&str]) -> (Fixture, Config, Arc<Core>, Arc<AtomicI64>) {
    let (fixture, mut config) = Fixture::new(chain);
    route_worker(&mut config, chain[0]);
    let core = fixture.open(config.clone());
    let clock = stopped_clock(&core);
    (fixture, config, core, clock)
}

/// Runs one more task, in its own conversation, and returns its switches.
fn work(fixture: &Fixture, core: &Arc<Core>, status: &str) -> Vec<Value> {
    let conversation = conversation(fixture, core);
    execute(core, &conversation);
    let task = settle(core, &conversation);
    assert_eq!(task.status, status, "{:?}", fixture.turns("worker"));
    switches(core, &conversation)
}

/// (from, to, cause, launched) of each switch.
fn steps(switches: &[Value]) -> Vec<(String, String, String, bool)> {
    let text = |event: &Value, field: &str| event[field].as_str().unwrap().to_owned();
    switches
        .iter()
        .map(|event| {
            (
                text(event, "from_profile"),
                text(event, "to_profile"),
                text(event, "cause"),
                event["launched"].as_bool().unwrap(),
            )
        })
        .collect()
}

fn step(from: &str, to: &str, cause: &str, launched: bool) -> (String, String, String, bool) {
    (from.into(), to.into(), cause.into(), launched)
}

fn queue_behind_a_held_worker(fixture: &Fixture, core: &Arc<Core>) -> Vec<String> {
    let conversations: Vec<String> = (0..3).map(|_| conversation(fixture, core)).collect();
    for conversation in &conversations {
        execute(core, conversation);
    }
    // One worker runs; the others queue for the only execution slot.
    wait_until_holding(fixture, "claude-primary");
    wait_until_or(
        || fixture.turns("worker").len() == 3,
        || {
            format!(
                "the other workers never queued; worker turns: {:?}; tasks: {}",
                fixture.turns("worker"),
                task_states(core, &conversations)
            )
        },
    );
    conversations
}

fn launches_of_the_switches(core: &Core, conversations: &[String]) -> Vec<bool> {
    let mut launched = Vec::new();
    for conversation in conversations {
        let status = settle(core, conversation).status;
        assert_eq!(status, "approved", "{}", task_states(core, conversations));
        let switches = switches(core, conversation);
        assert_eq!(switches.len(), 1, "{switches:?}");
        assert_eq!(switches[0]["cause"], "quota", "{switches:?}");
        let reason = switches[0]["reason"].as_str().unwrap();
        assert!(reason.contains("5-hour limit"), "{reason}");
        launched.push(switches[0]["launched"].as_bool().unwrap());
    }
    launched.sort();
    launched
}

#[test]
fn parallel_turns_do_not_launch_a_profile_known_to_be_blocked() {
    let (fixture, mut config) = Fixture::new(&["claude-primary", "agy-backup"]);
    route_worker(&mut config, "claude-primary");
    config.policy.single_agent = true;
    fixture.leave("claude-primary", ".hold", "");
    fixture.leave("claude-primary", ".after_hold", QUOTA);
    let core = fixture.open(config);
    let clock = stopped_clock(&core);
    let conversations = queue_behind_a_held_worker(&fixture, &core);
    fixture.take("claude-primary", ".hold");

    let launched = launches_of_the_switches(&core, &conversations);
    assert_eq!(launched, [false, false, true]);
    assert_eq!(fixture.launches("claude-primary"), 1);
    assert_eq!(fixture.launches("agy-backup"), 3);
    assert_eq!(fixture.results("worker"), 3);

    fixture.take("claude-primary", ".after_hold");
    assert_eq!(
        steps(&work(&fixture, &core, "approved")),
        [step("claude-primary", "agy-backup", "quota", false)]
    );
    clock.fetch_add(2 * 24 * 60 * 60 * 1000, Ordering::SeqCst);
    assert!(work(&fixture, &core, "approved").is_empty());
    assert_eq!(fixture.launches("claude-primary"), 2);
}

/// A block that announced no reset time, left by `suffix`, is passed over for
/// five minutes and no longer.
fn remembered_for_five_minutes(suffix: &str, text: &str, cause: &str) {
    let (fixture, _, core, clock) = worker_chain(&["claude-primary", "agy-backup"]);
    fixture.leave("claude-primary", suffix, text);
    let blocked_at = clock.load(Ordering::SeqCst);
    let first = work(&fixture, &core, "approved");
    assert_eq!(first[0]["cause"], cause, "{first:?}");
    fixture.take("claude-primary", suffix);

    clock.store(blocked_at + 5 * 60 * 1000 - 1, Ordering::SeqCst);
    let skipped = work(&fixture, &core, "approved");
    assert_eq!(
        steps(&skipped),
        [step("claude-primary", "agy-backup", cause, false)]
    );
    assert_eq!(skipped[0]["reason"], first[0]["reason"]);
    assert_eq!(skipped[0]["resets_at_ms"], Value::Null);
    let launched = fixture.launches("claude-primary");

    // Passing the profile over did not make the block last longer.
    clock.store(blocked_at + 5 * 60 * 1000, Ordering::SeqCst);
    assert!(work(&fixture, &core, "approved").is_empty());
    assert_eq!(fixture.launches("claude-primary"), launched + 1);
}

#[test]
fn a_block_without_a_reset_time_is_remembered_for_five_minutes() {
    remembered_for_five_minutes(".after_prompt", LOGIN, "login");
}

#[test]
fn a_cli_that_exited_at_startup_is_remembered_for_five_minutes() {
    remembered_for_five_minutes(".exit_at_startup", "2", "start_failed");
}

#[test]
fn a_clock_time_in_a_servers_text_does_not_lengthen_the_block() {
    let rejected = "∷ API Error: Request rejected (429) · quota resets 11:59am · see docs\n❯";
    remembered_for_five_minutes(".after_prompt", rejected, "unavailable");
}

#[test]
fn a_quoted_time_above_other_output_does_not_lengthen_the_block() {
    let quoted = "  ⎿  You've hit your weekly limit · resets 11:59pm\n     and more\n";
    remembered_for_five_minutes(".after_prompt", quoted, "quota");
}

#[test]
fn a_block_is_remembered_until_its_announced_reset() {
    let (fixture, _, core, clock) = worker_chain(&["codex-primary", "agy-backup"]);
    let limit = "■ You've hit your usage limit. Try again at 4:00 PM.\n›";
    fixture.leave("codex-primary", ".after_prompt", limit);
    let first = work(&fixture, &core, "approved");
    fixture.take("codex-primary", ".after_prompt");
    let resets_at = first[0]["resets_at_ms"].as_i64().unwrap();

    clock.store(resets_at - 1, Ordering::SeqCst);
    let skipped = work(&fixture, &core, "approved");
    assert_eq!(
        steps(&skipped),
        [step("codex-primary", "agy-backup", "quota", false)]
    );
    assert_eq!(skipped[0]["resets_at_ms"], resets_at);
    clock.store(resets_at, Ordering::SeqCst);
    assert!(work(&fixture, &core, "approved").is_empty());
    assert_eq!(fixture.launches("codex-primary"), 2);
}

#[test]
fn every_remembered_profile_is_tried_once_and_a_success_forgets_its_block() {
    let (fixture, _, core, clock) = worker_chain(&["claude-primary", "claude-backup"]);
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    fixture.leave("claude-backup", ".after_prompt", LOGIN);
    let causes = || -> String {
        let sql = "SELECT group_concat(cause, ' ' ORDER BY cause) FROM provider_blocks";
        fixture
            .database()
            .query_row(sql, [], |row| row.get(0))
            .unwrap()
    };
    let tried = [step("claude-primary", "claude-backup", "quota", true)];
    assert_eq!(steps(&work(&fixture, &core, "waiting")), tried);
    // The block of the last profile is remembered too.
    assert_eq!(causes(), "login quota");

    // The memory does not refuse a user who may have signed in since.
    assert_eq!(steps(&work(&fixture, &core, "waiting")), tried);
    assert_eq!(fixture.launches("claude-primary"), 2);
    assert_eq!(fixture.turns("worker").len(), 4);

    fixture.take("claude-primary", ".after_prompt");
    clock.fetch_add(1, Ordering::SeqCst);
    assert!(work(&fixture, &core, "approved").is_empty());
    assert_eq!(causes(), "login");
    assert!(work(&fixture, &core, "approved").is_empty());
    assert_eq!(fixture.launches("claude-primary"), 4);
    assert_eq!(fixture.launches("claude-backup"), 2);
}

#[test]
fn a_profile_passed_over_is_still_tried_when_the_others_are_refused() {
    let chain = ["claude-primary", "codex-second", "claude-third"];
    let (fixture, _, core, _) = worker_chain(&chain);
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    fixture.leave("codex-second", ".after_prompt", &long_codex_limit("alpha"));
    work(&fixture, &core, "approved");
    fixture.take("claude-primary", ".after_prompt");
    fixture.leave("claude-third", ".after_prompt", LOGIN);

    assert_eq!(
        steps(&work(&fixture, &core, "approved")),
        [
            step("claude-primary", "codex-second", "quota", false),
            step("codex-second", "claude-third", "quota", false),
            step("claude-third", "claude-primary", "login", true),
        ]
    );
    assert_eq!(fixture.launches("claude-primary"), 2);
    assert_eq!(fixture.launches("codex-second"), 1);
    assert_eq!(fixture.results("worker"), 2);
}

#[test]
fn an_edited_profile_is_not_blocked_and_a_chain_of_one_ignores_the_memory() {
    let (fixture, config, core, _) = worker_chain(&["claude-primary", "agy-backup"]);
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    work(&fixture, &core, "approved");
    fixture.take("claude-primary", ".after_prompt");

    let mut alone = config.clone();
    alone
        .profiles
        .get_mut("claude-primary")
        .unwrap()
        .fallback
        .clear();
    let mut edited = config.clone();
    edited.profiles.get_mut("claude-primary").unwrap().effort = Effort::Low;

    core.replace_config(edited);
    assert!(work(&fixture, &core, "approved").is_empty());
    assert_eq!(fixture.launches("claude-primary"), 2);

    // Unedited, the profile is still remembered as blocked.
    core.replace_config(config);
    assert_eq!(work(&fixture, &core, "approved").len(), 1);
    assert_eq!(fixture.launches("claude-primary"), 2);

    core.replace_config(alone);
    assert!(work(&fixture, &core, "approved").is_empty());
    assert_eq!(fixture.launches("claude-primary"), 3);
}

const SWITCH_NOTE: &str = "The previous agent on this turn was cut off by its provider.";

/// The session every Agy double reports as its own.
const AGY_SESSION: &str = "fixture";

/// `prompt` is the ordinary one of a resumed session.
fn is_resumed_prompt(prompt: &str) {
    assert!(!prompt.contains(SWITCH_NOTE), "{prompt}");
    assert!(!prompt.contains(HANDLED), "{prompt}");
}

#[test]
fn a_remembered_block_keeps_the_fallback_orchestrator_session() {
    let (fixture, config) = orchestrated_by_primary("agy-backup");
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    let core = fixture.open(config);
    let conversation = core.start(&fixture.project()).unwrap().id;
    for number in 1..=3 {
        exchange(&fixture, &core, &conversation, "agy-backup", number);
        if number == 1 {
            fixture.take("claude-primary", ".after_prompt");
        }
    }

    assert_eq!(fixture.launches("claude-primary"), 1);
    assert_eq!(skips_of(&fixture, "claude-primary"), 2);
    // The CLI that gave the first answer is still the one asked.
    assert_eq!(fixture.launches("agy-backup"), 1);
    let prompts = fixture.prompts("agy-backup");
    for (number, expected) in [(1, [0, 1, 0]), (2, [0, 0, 1])] {
        is_resumed_prompt(&prompts[number]);
        assert_eq!(
            occurrences(&prompts[number]),
            expected,
            "{}",
            prompts[number]
        );
    }
}

#[test]
fn a_remembered_block_keeps_the_fallback_planner_session() {
    let (fixture, mut config) = Fixture::new(&["claude-primary", "agy-backup"]);
    let planning = config.routing.get_mut(&WorkKind::Planning).unwrap();
    planning.executor = Some("claude-primary".into());
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    let core = fixture.open(config);
    let conversation = support::fixture_conversation(&core, &fixture.project())
        .unwrap()
        .id;
    support::choose_fixture_agents(&fixture.state(), &conversation, AgentSet::NONE);
    planned(&core, &conversation, "message-one", 1);
    fixture.take("claude-primary", ".after_prompt");
    fixture.leave("agy-backup", ".no_plan", "");
    planned(&core, &conversation, "message-two", 2);
    planned(&core, &conversation, "message-three", 3);

    assert_eq!(fixture.launches("claude-primary"), 1);
    assert_eq!(skips_of(&fixture, "claude-primary"), 2);
    assert_eq!(fixture.launches("agy-backup"), 1);
    let prompts = fixture.prompts("agy-backup");
    for (number, expected) in [(1, [0, 1, 0]), (2, [0, 0, 1])] {
        is_resumed_prompt(&prompts[number]);
        // Every planner prompt holds the first request in the plan's scope.
        let (_, asked) = prompts[number]
            .split_once("END ANTISLOP_REFERENCE_DATA")
            .unwrap();
        assert_eq!(occurrences(asked), expected, "{}", prompts[number]);
    }
}

/// claude-primary, which falls back to agy-backup, reviews plans and audits.
fn reviewed_by_primary(agents: AgentSet) -> (Fixture, Arc<Core>, String) {
    let (fixture, mut config) = Fixture::new(&["claude-primary", "agy-backup"]);
    let orchestration = config.routing.get_mut(&WorkKind::Orchestration).unwrap();
    orchestration.reviewer = Some("claude-primary".into());
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    let core = fixture.open(config);
    let conversation = support::fixture_conversation(&core, &fixture.project())
        .unwrap()
        .id;
    support::choose_fixture_agents(&fixture.state(), &conversation, agents);
    (fixture, core, conversation)
}

fn proposed(core: &Arc<Core>, conversation: &str, message: &str, count: usize) {
    core.send(conversation, message).unwrap();
    wait_until("the plan was never proposed", || {
        core.is_idle(conversation) && events(core, conversation, "plan_proposed").len() == count
    });
}

#[test]
fn a_remembered_block_keeps_the_plan_reviewer_session_and_not_the_auditors() {
    let (fixture, core, conversation) =
        reviewed_by_primary(AgentSet::from_iter([OptionalAgent::FinalAudit]));
    proposed(&core, &conversation, "message-one", 1);
    fixture.take("claude-primary", ".after_prompt");
    proposed(&core, &conversation, "message-two", 2);
    assert_eq!(
        resumed(&fixture, "agy-backup"),
        [Value::Null, json!(AGY_SESSION)]
    );
    is_resumed_prompt(&fixture.prompts("agy-backup")[1]);

    let plan = core.store.latest_plan(&conversation).unwrap().remove(0);
    core.resume_plan(&conversation, &plan.plan_id).unwrap();
    wait_until("the plan was never audited", || {
        core.is_idle(&conversation) && !events(&core, &conversation, "audit").is_empty()
    });

    assert_eq!(fixture.launches("claude-primary"), 1);
    assert_eq!(resumed(&fixture, "agy-backup")[2..], [Value::Null]);
    assert_eq!(skips_of(&fixture, "claude-primary"), 2);
}

/// A core whose worker is claude-primary, falling back to agy-backup, and whose
/// project check fails the first time it runs.
fn checked_worker() -> (Fixture, Arc<Core>) {
    let (fixture, _) = Fixture::new(&["claude-primary", "agy-backup"]);
    let marker = fixture.path("checked");
    let check = format!("test -e {marker:?} || {{ touch {marker:?}; false; }}");
    let text = format!("{}\n[verification]\ncommands = [{check:?}]\n", fixture.toml);
    let mut config = Config::from_toml(&text).unwrap();
    route_worker(&mut config, "claude-primary");
    let core = fixture.open(config);
    (fixture, core)
}

#[test]
fn a_worker_resumes_its_fallback_in_the_same_round_and_not_in_the_next() {
    let (fixture, core) = checked_worker();
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    fixture.leave("agy", ".reject_once", "");
    let conversation = conversation(&fixture, &core);
    execute(&core, &conversation);

    let task = settle(&core, &conversation);
    assert_eq!(task.status, "approved", "{:?}", fixture.turns("worker"));
    assert_eq!(task.round, 2);
    assert_eq!(fixture.launches("claude-primary"), 1);
    // The failed check goes to the same session; the rejection starts round 2.
    assert_eq!(
        resumed(&fixture, "agy-backup"),
        [Value::Null, json!(AGY_SESSION), Value::Null]
    );
    is_resumed_prompt(&fixture.prompts("agy-backup")[1]);
}

/// A daemon restart while claude-backup holds a turn of a conversation that is
/// past its interview, with claude-primary's block still remembered. A Claude
/// CLI names its session at launch, so the killed turn has one to resume.
fn restart_while_planning(setting: (&str, &str)) {
    let (fixture, config) = Fixture::new(&["claude-primary", "claude-backup"]);
    let toml = routed_to_primary(&fixture.toml, &[setting]);
    let core = fixture.open(config);
    let conversation = support::fixture_conversation(&core, &fixture.project())
        .unwrap()
        .id;
    support::choose_fixture_agents(&fixture.state(), &conversation, AgentSet::NONE);
    drop(core);
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    fixture.leave("claude-backup", ".hold", "");
    let user_messages = || fixture.count("SELECT COUNT(*) FROM messages WHERE author='user'");
    let before = user_messages();
    let _daemon = start_daemon(&fixture, toml, "message-one", |_| {});
    wait_until("the message never arrived", || user_messages() > before);
    support::continue_held_session(&Client::at(&fixture.state()), &conversation);
    kill_the_daemon_while_holding(&fixture, "claude-backup");
    wait_until("the plan was never proposed", || {
        fixture.count("SELECT COUNT(*) FROM events WHERE kind='plan_proposed'") == 1
    });

    assert_eq!(skips_of(&fixture, "claude-primary"), 0);
    assert_eq!(resumed(&fixture, "claude-primary"), [Value::Null]);
    let session = &session_ids(&fixture, "claude-backup")[1];
    assert_eq!(
        resumed(&fixture, "claude-backup"),
        [Value::Null, json!(session)]
    );
}

#[test]
fn a_restart_during_a_fallback_planner_turn_resumes_its_session() {
    restart_while_planning(("[routing.planning]\nexecutor", "orchestrator"));
}

#[test]
fn a_restart_during_a_fallback_plan_review_resumes_its_session() {
    let reviewer = "[routing.orchestration]\nexecutor = \"orchestrator\"\nreviewer";
    restart_while_planning((reviewer, "agent"));
}

/// claude-primary and claude-second, both ahead of agy-backup, so that two
/// profiles are passed over.
#[test]
fn a_chain_with_two_passed_over_profiles_resumes_the_one_that_runs() {
    let chain = ["claude-primary", "claude-second", "agy-backup"];
    let (fixture, config) = orchestrated_by(&chain);
    for name in &chain[..2] {
        fixture.leave(name, ".after_prompt", QUOTA);
    }
    let core = fixture.open(config);
    let conversation = core.start(&fixture.project()).unwrap().id;
    for number in 1..=3 {
        exchange(&fixture, &core, &conversation, "agy-backup", number);
    }

    assert_eq!(fixture.launches("claude-primary"), 1);
    assert_eq!(fixture.launches("claude-second"), 1);
    assert_eq!(fixture.launches("agy-backup"), 1);
    for prompt in &fixture.prompts("agy-backup")[1..] {
        is_resumed_prompt(prompt);
    }
}

#[test]
fn a_missing_executable_leaves_the_running_profile_its_session() {
    let (fixture, config) = orchestrated_by_primary("claude-backup");
    fs::remove_file(fixture.path("claude-primary")).unwrap();
    let core = fixture.open(config);
    let conversation = core.start(&fixture.project()).unwrap().id;
    for number in 1..=3 {
        // The second turn looks for the executable again.
        if number == 2 {
            pass_remembered_blocks(&core);
        }
        exchange(&fixture, &core, &conversation, "claude-backup", number);
    }

    assert_eq!(skips_of(&fixture, "claude-primary"), 3);
    assert_eq!(fixture.launches("claude-backup"), 1);
    for prompt in &fixture.prompts("claude-backup")[1..] {
        is_resumed_prompt(prompt);
    }
}

/// A missing setup is not remembered, so every turn finds it again, ahead of or
/// behind a remembered block.
#[test]
fn a_missing_setup_leaves_the_running_profile_its_session() {
    // The chain, whether Gemini's setup is the missing one, and whether the
    // running profile's CLI names no session.
    let chains: [(&[&str], bool, bool); 4] = [
        (&["agy-primary", "claude-backup"], false, false),
        (&["gemini-primary", "claude-backup"], true, false),
        (
            &["claude-primary", "gemini-second", "claude-backup"],
            true,
            false,
        ),
        (&["gemini-primary", "codex-backup"], true, true),
    ];
    for (chain, gemini, nameless) in chains {
        let (primary, without) = (chain[0], chain[chain.len() - 2]);
        let running = chain[chain.len() - 1];
        let (fixture, _) = Fixture::new(chain);
        if nameless {
            fixture.leave(running, ".no_session", "");
        }
        let toml = routed(&fixture.toml, primary, &ORCHESTRATION);
        if primary != without {
            fs::remove_file(fixture.path(primary)).unwrap();
        }
        let environment = without_setup(&fixture, gemini);
        let _daemon = start_daemon(&fixture, toml, WORDS[0], environment);
        wait_for_daemon(&fixture);
        let answered = |count: i64| {
            wait_until("the question was never answered", || {
                fixture.count("SELECT COUNT(*) FROM messages WHERE author='orchestrator'") == count
                    && fixture.count("SELECT COUNT(*) FROM turns WHERE status='running'") == 0
            });
        };
        answered(1);
        for (count, word) in [(2, WORDS[1]), (3, WORDS[2])] {
            send(&fixture, word).unwrap();
            answered(count);
        }

        assert_eq!(skips_of(&fixture, without), 3, "{without}");
        assert_eq!(fixture.launches(running), 1, "{without}");
        for prompt in &fixture.prompts(running)[1..] {
            is_resumed_prompt(prompt);
        }
    }
}

/// A fallback CLI that names no session is kept as at a normal turn start.
#[test]
fn a_remembered_block_keeps_a_fallback_cli_that_names_no_session() {
    let (fixture, config) = orchestrated_by_primary("agy-backup");
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    fixture.leave("agy-backup", ".no_session", "");
    let core = fixture.open(config);
    let conversation = core.start(&fixture.project()).unwrap().id;
    for number in 1..=3 {
        exchange(&fixture, &core, &conversation, "agy-backup", number);
    }

    assert_eq!(fixture.launches("agy-backup"), 1);
    let prompts = fixture.prompts("agy-backup");
    for (number, expected) in [(1, [0, 1, 0]), (2, [0, 0, 1])] {
        is_resumed_prompt(&prompts[number]);
        assert_eq!(
            occurrences(&prompts[number]),
            expected,
            "{}",
            prompts[number]
        );
    }
}

/// A profile that is passed over without being remembered gets no switch note
/// into the kept CLI either.
#[test]
fn a_missing_executable_leaves_a_cli_that_names_no_session_running() {
    let (fixture, config) = orchestrated_by_primary("agy-backup");
    fs::remove_file(fixture.path("claude-primary")).unwrap();
    fixture.leave("agy-backup", ".no_session", "");
    let core = fixture.open(config);
    let clock = stopped_clock(&core);
    let conversation = core.start(&fixture.project()).unwrap().id;
    for number in 1..=3 {
        // Past the remembered block, so the executable is looked for again.
        clock.fetch_add(2 * 24 * 60 * 60 * 1000, Ordering::SeqCst);
        exchange(&fixture, &core, &conversation, "agy-backup", number);
    }

    assert_eq!(skips_of(&fixture, "claude-primary"), 3);
    assert_eq!(fixture.launches("agy-backup"), 1);
    for prompt in &fixture.prompts("agy-backup")[1..] {
        is_resumed_prompt(prompt);
    }
}

/// The third exchange, whose turn finds the kept CLI running. That CLI exits
/// when its approval dialog is answered, and only a turn waiting to type its
/// prompt asks for the answer. The message is sent once the dialog is drawn,
/// or a prompt typed before it would be read as that answer.
fn exchange_that_ends_the_cli(fixture: &Fixture, core: &Arc<Core>, conversation: &str, name: &str) {
    fixture.leave(name, ".dialog.exit", AGY_DIALOG);
    fixture.leave(name, ".answer", "MY-ANSWER-3");
    wait_until("the exit dialog was never shown", || {
        fixture.beside(name, ".shown").exists()
    });
    core.send(conversation, WORDS[2]).unwrap();
    wait_until("no approval was requested", || {
        !events(core, conversation, "approval_requested").is_empty()
    });
    let request = events(core, conversation, "approval_requested").remove(0);
    core.answer_approval(conversation, request["request"].as_str().unwrap(), "1")
        .unwrap();
    wait_for_answers(core, conversation, 3);
}

/// The kept CLI ends while the next turn waits for it to settle, so the one
/// that replaces it has had no prompt.
#[test]
fn a_kept_cli_that_ends_before_its_prompt_is_replaced_by_one_told_everything() {
    for blocked in [true, false] {
        let chain = ["agy-primary", "agy-backup"];
        let (fixture, config) = orchestrated_by(&chain);
        let running = chain[usize::from(blocked)];
        if blocked {
            let quota = include_str!("fixtures/provider_blocks/agy/quota-documented-limit.txt");
            fixture.leave("agy-primary", ".after_prompt", quota);
        }
        fixture.leave(running, ".no_session", "");
        let core = fixture.open(config);
        let conversation = core.start(&fixture.project()).unwrap().id;
        exchange(&fixture, &core, &conversation, running, 1);
        fixture.leave(running, ".die_after_answer", "");
        exchange(&fixture, &core, &conversation, running, 2);
        exchange_that_ends_the_cli(&fixture, &core, &conversation, running);

        assert_eq!(fixture.launches(running), 2);
        let prompts = fixture.prompts(running);
        if blocked {
            tells_the_exchanges(&prompts[2], 2);
        } else {
            retains_the_exchanges(&prompts[2], 2);
        }
    }
}

/// The idle CLI of the main profile names no session either.
#[test]
fn an_idle_main_cli_that_names_no_session_ends_before_the_fallback_starts() {
    let (fixture, mut config) = orchestrated_by(&["agy-primary", "agy-backup"]);
    route_worker(&mut config, "agy-primary");
    for name in ["agy-primary", "agy-backup"] {
        fixture.leave(name, ".no_session", "");
    }
    let core = fixture.open(config);
    let conversation = core.start(&fixture.project()).unwrap().id;
    exchange(&fixture, &core, &conversation, "agy-primary", 1);
    let watched = fixture.beside("agy-primary", ".launches");
    fixture.leave("agy-backup", ".watch", watched.to_str().unwrap());
    let quota = include_str!("fixtures/provider_blocks/agy/quota-documented-limit.txt");
    fixture.leave("agy-primary", ".after_prompt", quota);
    work(&fixture, &core, "approved");
    let launched = fixture.launches("agy-backup");
    exchange(&fixture, &core, &conversation, "agy-backup", 2);

    let backup = fixture.records("agy-backup", ".launches");
    assert_eq!(backup.len(), launched + 1, "{backup:?}");
    assert_eq!(backup[launched]["watched_alive"], json!([]), "{backup:?}");
}

/// The fallback answers, the main profile returns, and a worker then learns that
/// it is blocked again. The other profile is of the same provider.
#[test]
fn an_idle_main_cli_ends_and_its_session_reaches_no_other_profile() {
    let (fixture, mut config) = orchestrated_by_primary("claude-backup");
    route_worker(&mut config, "claude-primary");
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    let core = fixture.open(config);
    let conversation = core.start(&fixture.project()).unwrap().id;
    exchange(&fixture, &core, &conversation, "claude-backup", 1);
    fixture.take("claude-primary", ".after_prompt");
    pass_remembered_blocks(&core);
    exchange(&fixture, &core, &conversation, "claude-primary", 2);
    // The main profile returns in a fresh session.
    assert_eq!(
        resumed(&fixture, "claude-primary"),
        [Value::Null, Value::Null]
    );
    let watched = fixture.beside("claude-primary", ".launches");
    fixture.leave("claude-backup", ".watch", watched.to_str().unwrap());
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    work(&fixture, &core, "approved");
    let launched = fixture.launches("claude-backup");
    exchange(&fixture, &core, &conversation, "claude-backup", 3);

    let backup = fixture.records("claude-backup", ".launches");
    assert_eq!(backup.len(), launched + 1, "{backup:?}");
    assert_eq!(backup[launched]["watched_alive"], json!([]), "{backup:?}");
    // Neither its own session, which the main profile ran since, nor another's.
    assert_eq!(backup[launched]["resume"], Value::Null);
}

#[test]
fn changed_settings_of_the_fallback_start_it_afresh() {
    let (fixture, config) = orchestrated_by_primary("agy-backup");
    fixture.leave("claude-primary", ".after_prompt", QUOTA);
    let core = fixture.open(config.clone());
    let conversation = core.start(&fixture.project()).unwrap().id;
    exchange(&fixture, &core, &conversation, "agy-backup", 1);
    let mut changed = config;
    changed.profiles.get_mut("agy-backup").unwrap().effort = Effort::Low;
    core.replace_config(changed);
    exchange(&fixture, &core, &conversation, "agy-backup", 2);

    assert_eq!(skips_of(&fixture, "claude-primary"), 1);
    assert_eq!(resumed(&fixture, "agy-backup"), [Value::Null, Value::Null]);
}

#[path = "lean_fallback/before_prompt.rs"]
mod before_prompt;
