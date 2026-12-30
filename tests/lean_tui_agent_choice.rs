//! The agents the user chooses when confirming a scope decide which tasks the
//! real daemon runs.
mod common;
mod support;

use antislop::{
    config::Config,
    lean::{
        Core,
        daemon::{Client, ControlRequest, HistoryRequest, Request},
        tasks::{AgentSet, OptionalAgent},
        tui::{App, Command, Focus, InputBuffer, Update, UpdateReceiver},
    },
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    process::{Command as ProcessCommand, Stdio},
};

const REQUEST: &str = "Implement a contained behavior change.";

/// The daemon of a project whose scope waits for the user.
struct Fixture {
    _root: common::TestDir,
    child: common::ChildGuard,
    client: Client,
    conversation: String,
}

impl Fixture {
    fn new() -> Self {
        let root = common::tempdir();
        let project = project(root.path());
        let config = configuration(root.path());
        let state = project.join(".antislop");
        let conversation = unconfirmed_scope(&project, &state, &config);
        common::assert_test_socket(&state, Path::new("."));
        let child = ProcessCommand::new(env!("CARGO_BIN_EXE_antislop"))
            .arg("__core")
            .args([&project, &config, &state])
            .env("ANTISLOP_CONFIG_DIR", root.path().join("registry"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let fixture = Self {
            _root: root,
            child: common::ChildGuard::new(child),
            client: Client::at(&state),
            conversation,
        };
        let identity = Request::Control(ControlRequest::Identity);
        common::wait_until("the daemon answers", || {
            fixture.client.call(&identity).is_ok()
        });
        fixture
    }

    fn reply(&self, after: u64) -> Value {
        let request = Request::History(HistoryRequest::Events {
            conversation: self.conversation.clone(),
            after,
            wait_ms: 0,
        });
        self.client.call(&request).unwrap()
    }

    fn events(&self) -> Vec<Value> {
        let mut events: Vec<Value> = Vec::new();
        loop {
            let after = events
                .last()
                .map_or(0, |event| event["seq"].as_u64().unwrap());
            let page = self.reply(after)["events"].as_array().unwrap().clone();
            if page.is_empty() {
                return events;
            }
            events.extend(page);
        }
    }

    /// The payloads of the events of `kind`, oldest first.
    fn payloads(&self, kind: &str) -> Vec<Value> {
        let events = self.events().into_iter();
        let events = events.filter(|event| event["kind"] == kind);
        events.map(|event| event["payload"].clone()).collect()
    }

    /// The last plan that nobody has to change, once there is one.
    fn plan(&self, automatic: bool) -> Option<Value> {
        let mut plans = self.payloads("plan_proposed").into_iter().rev();
        plans.find(|plan| match automatic {
            true => plan["automatic"] == true,
            false => plan["automatic"] != true && plan["review"]["approved"] == true,
        })
    }

    fn idle(&self) -> bool {
        self.reply(u64::MAX)["idle"] == true
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        common::stop_daemon(&self.client);
        self.child.stop();
    }
}

fn project(root: &Path) -> PathBuf {
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    common::initialize_git_project(&project);
    std::fs::write(project.join("required-format.txt"), "A\n").unwrap();
    for args in [&["add", "."][..], &["commit", "-qm", "required format"]] {
        let git = ProcessCommand::new("git")
            .current_dir(&project)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .output()
            .unwrap();
        assert!(git.status.success(), "{git:?}");
    }
    common::runtime_environment(&project);
    project.canonicalize().unwrap()
}

/// Agents whose planner proposes one writer with a decision to make.
fn configuration(root: &Path) -> PathBuf {
    let agents = root.join("providers");
    std::fs::create_dir_all(&agents).unwrap();
    let plan = json!({"tasks": [{
        "id": "w", "title": "Change the behavior", "goal": REQUEST,
        "acceptance_criteria": [{"id": "C1", "text": "The behavior is changed"}],
        "kind": "implementation", "change_kind": "code",
        "open_decisions": ["Choose the output format"],
        "reviewer": {"summary": "Verify the result against its acceptance criterion."}
    }]});
    let settings = json!({
        "plan": plan,
        "report": "A: direct; B: indexed. Criteria: correctness and complexity. B adds needless state. Selected evidence: direct preserves the existing contract.\nSelected: A",
        "implementation": "A",
        "claim": "The requested result is present.",
    });
    std::fs::write(agents.join("settings.json"), settings.to_string()).unwrap();
    let (codex, agy) = (agents.join("codex"), agents.join("agy"));
    for agent in [&codex, &agy] {
        common::install_probe_cli(agent, include_str!("common/options_cli.py"));
    }
    let config = root.join("antislop.toml");
    let text = common::fixture_config_toml(&codex, Some(&agy))
        .replace("local_commits = true", "local_commits = false");
    std::fs::write(&config, text).unwrap();
    config
}

/// A session that asks the user to confirm its scope.
fn unconfirmed_scope(project: &Path, state: &Path, config: &Path) -> String {
    let core = Core::open(state, Config::load(config).unwrap()).unwrap();
    let conversation = core.start(project).unwrap().id;
    core.store
        .interview_summary(&conversation, REQUEST, 0)
        .unwrap();
    core.store.finish_interview(&conversation).unwrap();
    conversation
}

fn replayed(fixture: &Fixture) -> (App, UpdateReceiver) {
    let (mut app, updates) = App::test_app_with_client(fixture.client.clone());
    app.conversation = fixture.conversation.clone();
    app.set_focus(Focus::Chat);
    let update = Update::Events {
        conversation: app.conversation_key(&fixture.conversation),
        generation: app.generation,
        events: fixture.events(),
        idle: fixture.idle(),
        observer: false,
    };
    app.apply_update(update);
    (app, updates)
}

fn press(app: &mut App, keys: &str) {
    for key in keys.chars() {
        let code = match key {
            '\n' => KeyCode::Enter,
            key => KeyCode::Char(key),
        };
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }
}

/// Sends what `keys` or `act` started and waits for the daemon to take it.
fn sent(app: &mut App, updates: &UpdateReceiver) {
    common::wait_until("the daemon takes the message", || {
        while let Ok(update) = updates.try_recv() {
            app.apply_update(update);
        }
        !app.sending
    });
}

/// Confirms the scope, presses `keys` in the choice of agents and accepts the
/// plan. Returns the finished plan and its tasks by id.
fn run_with(fixture: &Fixture, keys: &str) -> (String, Vec<String>) {
    let (mut app, updates) = replayed(fixture);
    press(&mut app, "\n");
    assert!(app.agent_choice.is_some(), "the scope asks for its agents");
    assert!(fixture.payloads("scope_confirmed").is_empty());
    press(&mut app, keys);
    press(&mut app, "\n");
    sent(&mut app, &updates);
    common::wait_until("the plan is reviewed", || {
        fixture.plan(false).is_some() && fixture.idle()
    });

    let (mut app, _updates) = replayed(fixture);
    app.run_workflow(Command::AcceptPlan);
    let proposed = fixture.plan(false).unwrap();
    let plan = proposed["plan"].as_str().unwrap().to_owned();
    let tasks = proposed["tasks"].as_array().unwrap().iter();
    let mut tasks: Vec<_> = tasks
        .map(|task| task["id"].as_str().unwrap().to_owned())
        .collect();
    tasks.sort();
    finished(fixture, tasks.len());
    (plan, tasks)
}

fn finished(fixture: &Fixture, tasks: usize) {
    common::wait_until("every task is approved", || {
        let approved = fixture.payloads("task").into_iter();
        let approved = approved.filter(|task| task["status"] == "approved");
        approved.count() >= tasks && fixture.idle()
    });
}

fn audits(fixture: &Fixture, plan: &str) -> usize {
    let events = fixture.events().into_iter();
    let audits = events.filter(|event| event["kind"] == "audit" && event["plan_id"] == plan);
    audits.count()
}

#[test]
fn the_usual_agents_compare_options_and_check_the_change() {
    let fixture = Fixture::new();
    let (plan, tasks) = run_with(&fixture, "");
    let chosen = fixture.payloads("agents_chosen");
    assert_eq!(chosen, [json!({"agents": AgentSet::default()})]);
    let gates = [
        "code-quality",
        "review-testing",
        "security-performance-audit",
    ];
    assert_eq!(tasks, [&gates[..], &["w", "w-options"]].concat());
    assert_eq!(audits(&fixture, &plan), 1);
}

#[test]
fn a_shorter_choice_leaves_the_other_agents_out() {
    let fixture = Fixture::new();
    let (plan, tasks) = run_with(&fixture, "0jjj j j jj ");
    let chosen = fixture.payloads("agents_chosen");
    assert_eq!(chosen, [json!({"agents": support::contained_change()})]);
    assert!(support::contained_change().has(OptionalAgent::StaticChecks));
    assert_eq!(tasks, ["code-quality", "review-testing", "w", "w-options"]);
    assert_eq!(audits(&fixture, &plan), 1);
}

#[test]
fn without_agents_only_the_writer_runs_as_a_direct_request_does() {
    let fixture = Fixture::new();
    let (plan, tasks) = run_with(&fixture, "0");
    assert_eq!(tasks, ["w"]);
    assert_eq!(audits(&fixture, &plan), 0);

    let (mut app, updates) = replayed(&fixture);
    assert_eq!(app.view.agents_label(), "agents 0/8");
    app.input = InputBuffer::with_text("/direct Make a direct, contained change.");
    app.submit();
    sent(&mut app, &updates);
    common::wait_until("the direct plan starts", || fixture.plan(true).is_some());
    let direct = fixture.plan(true).unwrap();
    assert_eq!(direct["tasks"].as_array().unwrap().len(), 1);
    finished(&fixture, 2);
}
