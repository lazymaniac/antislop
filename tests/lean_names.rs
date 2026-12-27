#[path = "lean_names/checks.rs"]
mod checks;
#[path = "lean_names/combined.rs"]
mod combined;
mod common;
#[path = "lean_names/legacy_layout.rs"]
mod legacy_layout;
#[path = "lean_names/slow_start.rs"]
mod slow_start;
mod support;

use antislop::config::Config;
use antislop::lean::daemon::{Client, ControlRequest, Request};
use antislop::lean::store::Task;
use antislop::lean::tasks::Team;
use antislop::lean::tui::{App, InputBuffer, update_channel};
use antislop::lean::{Core, Startup, names, paths};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Terminal, backend::TestBackend};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

fn exclusive() -> MutexGuard<'static, ()> {
    static ENVIRONMENT: Mutex<()> = Mutex::new(());
    ENVIRONMENT.lock().unwrap_or_else(PoisonError::into_inner)
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn init_project(path: &Path) -> PathBuf {
    fs::create_dir_all(path).unwrap();
    git(path, &["init", "-q", "-b", "main"]);
    git(path, &["config", "user.name", "Test"]);
    git(path, &["config", "user.email", "test@example.com"]);
    fs::write(path.join("README.md"), "initial\n").unwrap();
    git(path, &["add", "."]);
    git(path, &["commit", "-q", "-m", "init"]);
    path.canonicalize().unwrap()
}

fn fake_clis(dir: &Path) -> (PathBuf, PathBuf) {
    let codex = dir.join("codex");
    fs::write(
        &codex,
        r#"#!/usr/bin/env python3
import json, sys
prompt = sys.argv[-1]
plan = {
    "tasks": [
        {
            "id": "t1",
            "title": "Shared compact label",
            "acceptance_criteria": [{"id": "C1", "text": "one.txt written"}],
            "goal": "Create one.txt",
            "change_kind": "code",
            "kind": "implementation",
            "reviewer": {"summary": "verify one.txt"},
        },
        {
            "id": "t2",
            "title": "Shared compact label",
            "acceptance_criteria": [{"id": "C1", "text": "two.txt written"}],
            "goal": "Create two.txt",
            "change_kind": "code",
            "kind": "implementation",
            "reviewer": {"summary": "verify two.txt"},
        },
    ]
}
answer = "Plan.\n```plan\n" + json.dumps(plan) + "\n```" if "You are the planner" in prompt else "done"
print(json.dumps({"type": "thread.started", "thread_id": "orch"}))
print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": answer}}))
print(json.dumps({"type": "turn.completed", "usage": {}}))
"#,
    )
    .unwrap();

    let agy = dir.join("agy");
    fs::write(
        &agy,
        r#"#!/usr/bin/env python3
import json, os, re, sys
prompt = sys.argv[-1]
def cover(answer):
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
    answer = '```verdict\n{"approved": true, "findings": []}\n```'
elif "independent Task Reviewer" in prompt:
    session = "task-reviewer"
    answer = '```verdict\n{"approved": false, "findings": [{"severity": "low", "issue": "hold open"}]}\n```'
else:
    session = "worker"
    filename = "one.txt" if "Task id: t1" in prompt else "two.txt"
    with open("__RUNS__", "a") as runs:
        runs.write(json.dumps({"file": filename, "cwd": os.getcwd(), "args": sys.argv[1:-1], "prompt": prompt}) + "\n")
    with open(filename, "w") as f:
        f.write("draft\n")
    _fixture_tool(
        "report_blocker",
        report="Hold checkout for inspection",
        resume_condition="User resumes",
        unblocked_work_remaining=False,
    )
    answer = "blocked for inspection"

answer = cover(answer)
print(json.dumps({"event": "init", "conversation_id": session}))
print(json.dumps({"event": "result", "result": {"conversation_id": session, "status": "SUCCESS", "response": answer, "usage": {}}}))
"#
        .replace("__RUNS__", dir.join("runs.jsonl").to_str().unwrap()),
    )
    .unwrap();

    for script in [&codex, &agy] {
        support::install_task_protocol(script);
        support::install_task_options_protocol(script);
        fs::set_permissions(script, PermissionsExt::from_mode(0o755)).unwrap();
        common::interactive(script);
    }
    (codex, agy)
}

fn test_config(codex: &Path, agy: &Path) -> Config {
    let text = common::fixture_config_toml(codex, Some(agy))
        .replace("local_commits = true", "local_commits = false");
    Config::from_toml(&text).unwrap()
}

fn assert_compact(name: &str, label: &str) {
    assert!(
        name.len() <= names::MAX,
        "{label} {name:?} exceeds {} bytes ({})",
        names::MAX,
        name.len()
    );
    assert!(
        names::is_compact(name),
        "{label} {name:?} is not compact (contains a full UUID or 64-hex digest)"
    );
}

fn is_writer(task: &Task) -> bool {
    task.spec["change_kind"] == "code" && task.spec["integration_batch"] != true
}

fn blocked_writers(state: &Path, project: &Path, config: Config) -> (Arc<Core>, String, String) {
    let core = Core::open(state, config).unwrap();
    let conversation = support::fixture_conversation(&core, project).unwrap().id;
    support::select_fixture_team(state, &conversation, Team::NoQualityGates);
    core.send(&conversation, "Build two tasks sharing a checkout label")
        .unwrap();

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let tasks = core.store.latest_plan(&conversation).unwrap();
        if let Some(first) = tasks.first()
            && first.status == "proposed"
            && tasks.iter().filter(|t| is_writer(t)).count() == 2
            && core
                .store
                .plan_review_approved(&conversation, &first.plan_id)
                .unwrap()
        {
            break;
        }
        if Instant::now() >= deadline {
            let events = core.store.events_since(&conversation, 0, 1000).unwrap();
            let tail: Vec<_> = events
                .iter()
                .rev()
                .take(15)
                .map(|e| format!("{} {}", e.kind, e.payload))
                .collect();
            panic!("timed out waiting for reviewed proposed plan; events: {tail:#?}");
        }
        thread::sleep(Duration::from_millis(25));
    }
    let plan_id = core.store.latest_plan(&conversation).unwrap()[0]
        .plan_id
        .clone();
    core.resume_plan(&conversation, &plan_id).unwrap();

    // Wait until both writer tasks have created their worktrees and branches and paused in coordinating.
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let tasks = core.store.plan(&plan_id).unwrap();
        let writers: Vec<_> = tasks.iter().filter(|t| is_writer(t)).collect();
        if writers.len() == 2 && writers.iter().all(|t| t.status == "coordinating") {
            break;
        }
        if Instant::now() >= deadline {
            let events = core.store.events_since(&conversation, 0, 1000).unwrap();
            let tail: Vec<_> = events
                .iter()
                .rev()
                .take(25)
                .map(|e| format!("{} {}", e.kind, e.payload))
                .collect();
            let statuses: Vec<_> = tasks
                .iter()
                .map(|t| format!("{} {} {:?}", t.spec["id"], t.status, t.checkout))
                .collect();
            panic!(
                "timed out waiting for both writer tasks coordinating; tasks: {statuses:#?}; events: {tail:#?}"
            );
        }
        thread::sleep(Duration::from_millis(25));
    }
    (core, conversation, plan_id)
}

fn reopen(state: &Path, config: &Config, startup: Startup) -> Arc<Core> {
    let mut reopened = None;
    common::wait_until("the state stayed locked", || {
        match Core::open_with(state, config.clone(), startup) {
            Ok(core) => reopened = Some(core),
            Err(error) => assert!(
                error.to_string().contains("another antislop process"),
                "{error}"
            ),
        }
        reopened.is_some()
    });
    reopened.unwrap()
}

#[test]
fn reopening_keeps_every_compact_name() {
    let _exclusive = exclusive();
    let dir = tempfile::tempdir().unwrap();
    let state_root = dir.path().join("state-root");
    fs::create_dir_all(&state_root).unwrap();
    let state_root = state_root.canonicalize().unwrap();
    let long_basename =
        "very-long-project-directory-basename-that-exceeds-sixty-four-bytes-1234567890";
    assert!(long_basename.len() > names::MAX);
    let project = init_project(&dir.path().join(long_basename));
    let (codex, agy) = fake_clis(dir.path());
    let config = test_config(&codex, &agy);

    // SAFETY: every test of this binary holds `exclusive`.
    unsafe {
        env::set_var("ANTISLOP_STATE_ROOT", &state_root);
    }

    let state = paths::open_project_state(&project).unwrap().path;
    let project_dir_name = state
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap()
        .to_owned();
    assert_compact(&project_dir_name, "project state directory");

    let (core, _, plan_id) = blocked_writers(&state, &project, config.clone());

    let before_tasks: Vec<_> = core
        .store
        .plan(&plan_id)
        .unwrap()
        .into_iter()
        .filter(is_writer)
        .collect();
    assert_eq!(before_tasks.len(), 2);

    let mut worktree_names = Vec::new();
    let mut branch_suffixes = Vec::new();
    let all_branches: BTreeSet<String> = git(&project, &["branch", "--format=%(refname:short)"])
        .lines()
        .map(str::to_owned)
        .collect();

    for task in &before_tasks {
        assert!(
            Uuid::parse_str(&task.id).is_ok(),
            "task id should be a UUID: {}",
            task.id
        );
        assert_eq!(task.spec["checkout_name"], "shared-compact-label");
        assert_compact(&task.checkout, "task checkout");

        let worktree = state.join("worktrees").join(&task.checkout);
        assert!(
            worktree.is_dir(),
            "worktree directory should exist at {}",
            worktree.display()
        );
        let dir_name = worktree.file_name().unwrap().to_str().unwrap().to_owned();
        assert_compact(&dir_name, "worktree directory");
        worktree_names.push(dir_name);

        let branch = support::task_branch(task);
        assert!(
            all_branches.contains(&branch),
            "expected branch {branch} in {all_branches:?}"
        );
        let suffix = branch.strip_prefix("antislop/").unwrap().to_owned();
        assert_compact(&suffix, "task branch");
        branch_suffixes.push(suffix);
    }

    assert_eq!(
        worktree_names.iter().collect::<BTreeSet<_>>().len(),
        2,
        "worktree directories must be distinct: {worktree_names:?}"
    );
    assert_eq!(
        branch_suffixes.iter().collect::<BTreeSet<_>>().len(),
        2,
        "task branches must be distinct: {branch_suffixes:?}"
    );

    let state_names = |directory: &str| -> BTreeSet<String> {
        fs::read_dir(state.join(directory))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    };
    let task_state = state_names("task-state");
    let plan_bases = state_names("plan-bases");
    for task in &before_tasks {
        assert!(task_state.contains(&task.checkout), "{task_state:?}");
    }
    assert!(!plan_bases.is_empty());
    for name in task_state.iter().chain(&plan_bases) {
        assert_compact(name, "state entry");
    }

    let before_checkouts: Vec<(String, String)> = before_tasks
        .iter()
        .map(|t| (t.id.clone(), t.checkout.clone()))
        .collect();

    drop(core);

    // Reopen the project state and daemon core.
    let reopened_state = paths::open_project_state(&project).unwrap().path;
    assert_eq!(reopened_state, state);

    let reopened = reopen(&reopened_state, &config, Startup::Hold);
    let after_tasks: Vec<_> = reopened
        .store
        .plan(&plan_id)
        .unwrap()
        .into_iter()
        .filter(is_writer)
        .collect();
    let after_checkouts: Vec<(String, String)> = after_tasks
        .iter()
        .map(|t| (t.id.clone(), t.checkout.clone()))
        .collect();
    assert_eq!(after_checkouts, before_checkouts);
    assert_eq!(state_names("task-state"), task_state);
    assert_eq!(state_names("plan-bases"), plan_bases);

    let after_branches: BTreeSet<String> = git(&project, &["branch", "--format=%(refname:short)"])
        .lines()
        .map(str::to_owned)
        .collect();
    for task in &after_tasks {
        assert!(
            reopened_state
                .join("worktrees")
                .join(&task.checkout)
                .is_dir()
        );
        assert!(after_branches.contains(&support::task_branch(task)));
    }
}

fn make_legacy(state: &Path, project: &Path, task: &Task) {
    let (compact, legacy) = (&task.checkout, &task.id);
    let checkout = |name: &str| state.join("worktrees").join(name);
    git(
        project,
        &[
            "worktree",
            "move",
            checkout(compact).to_str().unwrap(),
            checkout(legacy).to_str().unwrap(),
        ],
    );
    git(
        project,
        &[
            "branch",
            "-m",
            &support::task_branch(task),
            &format!("antislop/{legacy}"),
        ],
    );
    let runtime = |name: &str| state.join("task-state").join(name);
    fs::rename(runtime(compact), runtime(legacy)).unwrap();
    let db = rusqlite::Connection::open(state.join("core.db")).unwrap();
    let cwd = checkout(compact);
    let cwd = cwd.to_str().unwrap();
    let recorded = db
        .execute(
            "UPDATE turns SET session_id='earlier-session',status='running',finished_ms=NULL,pid=NULL
             WHERE id IN (SELECT turn_id FROM run_contexts WHERE cwd=?1)",
            [cwd],
        )
        .unwrap();
    assert_eq!(recorded, 1, "one run of the writer");
    // A run that was cut off has recorded no result, and an older version did
    // not store what a run was assigned.
    for table in ["agent_results", "turn_assignments"] {
        let removed = db
            .execute(
                &format!(
                    "DELETE FROM {table}
                     WHERE turn_id IN (SELECT turn_id FROM run_contexts WHERE cwd=?1)"
                ),
                [cwd],
            )
            .unwrap();
        assert_eq!(removed, 1, "{table}");
    }
    db.execute(
        "UPDATE run_contexts SET provider_session_id='earlier-session' WHERE cwd=?1",
        [cwd],
    )
    .unwrap();
    db.execute("UPDATE tasks SET status='working' WHERE id=?1", [&task.id])
        .unwrap();
    db.execute(
        "UPDATE runtime_names SET target=name,name=?2 WHERE namespace='checkout' AND name=?1",
        [compact, legacy],
    )
    .unwrap();
    for directory in ["worktrees", "task-state"] {
        let path = |name: &str| {
            let path = state.join(directory).join(name);
            path.to_str().unwrap().to_owned()
        };
        db.execute(
            "UPDATE run_contexts SET cwd=replace(cwd,?1,?2),add_dirs=replace(add_dirs,?1,?2)",
            [path(compact), path(legacy)],
        )
        .unwrap();
    }
}

#[test]
fn an_interrupted_writer_continues_after_migration() {
    let _exclusive = exclusive();
    let dir = common::tempdir();
    let root = dir.path().canonicalize().unwrap();
    let project = init_project(&root.join("project"));
    let state = root.join("state");
    let (codex, agy) = fake_clis(&root);
    let config = test_config(&codex, &agy);
    let (core, conversation, plan_id) = blocked_writers(&state, &project, config.clone());
    let task = core
        .store
        .plan(&plan_id)
        .unwrap()
        .into_iter()
        .find(|task| task.spec["goal"] == "Create one.txt")
        .unwrap();
    drop(core);
    let runs = || -> Vec<Value> {
        fs::read_to_string(root.join("runs.jsonl"))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .filter(|run: &Value| run["file"] == "one.txt")
            .collect()
    };
    let earlier = runs().len();
    make_legacy(&state, &project, &task);

    let core = reopen(&state, &config, Startup::Resume);
    let migrated = core.store.task_by_id(&task.id).unwrap().unwrap();
    assert_eq!(migrated.checkout, task.checkout);

    common::wait_until("the writer never continued", || runs().len() > earlier);
    let continued = runs().remove(earlier);
    let checkout = state.join("worktrees").join(&task.checkout);
    assert_eq!(continued["cwd"], checkout.to_str().unwrap());
    assert!(
        !continued["args"]
            .as_array()
            .unwrap()
            .iter()
            .any(|arg| arg == "--conversation"),
        "{}",
        continued["args"]
    );
    let prompt = continued["prompt"].as_str().unwrap();
    assert!(prompt.contains("Round handoff"), "{prompt}");
    assert!(checkout.join("one.txt").is_file());
    common::wait_until("the writer never paused again", || {
        let task = core.store.task_by_id(&task.id).unwrap().unwrap();
        task.status == "coordinating" && core.is_idle(&conversation)
    });
}

struct Renaming {
    _daemon_stopped_before_removal: common::DaemonStateGuard,
    _directory: common::TestDir,
    project: PathBuf,
    projects: PathBuf,
    config_path: PathBuf,
    config: Config,
}

impl Renaming {
    fn new(project_name: &str) -> Self {
        let directory = common::tempdir();
        let root = directory.path().canonicalize().unwrap();
        let state_root = root.join("s");
        // SAFETY: every test of this binary holds `exclusive`.
        unsafe {
            env::set_var("ANTISLOP_STATE_ROOT", &state_root);
        }
        let project = init_project(&root.join(project_name));
        let (codex, agy) = fake_clis(&root);
        let config = test_config(&codex, &agy);
        let config_path = root.join("antislop.toml");
        let text = common::fixture_config_toml(&codex, Some(&agy))
            .replace("local_commits = true", "local_commits = false");
        fs::write(&config_path, text).unwrap();
        let projects = state_root.join("projects");
        fs::create_dir_all(&projects).unwrap();
        Self {
            _daemon_stopped_before_removal: common::DaemonStateGuard(projects.join("project")),
            _directory: directory,
            project,
            projects,
            config_path,
            config,
        }
    }

    fn former_state(&self, name: &str) -> PathBuf {
        let identity = paths::project_identity(&self.project).unwrap();
        let state = self.projects.join(name);
        fs::create_dir(&state).unwrap();
        fs::set_permissions(&state, PermissionsExt::from_mode(0o700)).unwrap();
        if name != identity {
            fs::write(state.join(".project-id"), identity).unwrap();
        }
        state
    }

    fn legacy_state(&self) -> PathBuf {
        self.former_state(&paths::project_identity(&self.project).unwrap())
    }

    fn connect(&self, state: &Path) -> Client {
        Client::connect(
            &self.project,
            &self.config_path,
            state,
            Path::new(env!("CARGO_BIN_EXE_antislop")),
        )
        .unwrap()
    }

    fn cli(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_antislop"))
            .current_dir(&self.project)
            .args(args)
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }

    fn databases(&self) -> Vec<PathBuf> {
        fs::read_dir(&self.projects)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.join("core.db").exists())
            .collect()
    }
}

fn released(state: &Path) {
    let lock = fs::OpenOptions::new()
        .write(true)
        .open(state.join("core.lock"))
        .unwrap();
    common::wait_until("the state stayed locked", || {
        common::daemon_lock_released_file(&lock).is_ok()
    });
}

fn daemon_pid(client: &Client) -> i64 {
    client
        .call(&Request::Control(ControlRequest::Identity))
        .unwrap()["pid"]
        .as_i64()
        .unwrap()
}

fn query(state: &Path, sql: &str) -> Vec<String> {
    let db = rusqlite::Connection::open(state.join("core.db")).unwrap();
    let mut statement = db.prepare(sql).unwrap();
    statement
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

fn durable_rows(state: &Path) -> Vec<String> {
    [
        "SELECT id||' '||project FROM conversations ORDER BY id",
        "SELECT id||' '||plan_id||' '||spec FROM tasks ORDER BY id",
        "SELECT seq||' '||author||' '||text FROM messages ORDER BY seq",
    ]
    .iter()
    .flat_map(|sql| query(state, sql))
    .collect()
}

fn repository_work(project: &Path, state: &Path) -> Vec<String> {
    let mut work = vec![git(
        project,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            "refs/heads",
        ],
    )];
    let mut checkouts: Vec<_> = fs::read_dir(state.join("worktrees"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    checkouts.sort();
    for checkout in checkouts {
        work.push(format!(
            "{:?}: {}",
            checkout.file_name().unwrap(),
            git(&checkout, &["status", "--porcelain"])
        ));
        work.push(git(&checkout, &["diff", "--cached"]));
    }
    work
}

fn dirty(checkout: &Path) {
    fs::write(checkout.join("staged"), "staged\n").unwrap();
    git(checkout, &["add", "staged"]);
    fs::write(checkout.join("README.md"), "unstaged\n").unwrap();
    fs::write(checkout.join("untracked"), "untracked\n").unwrap();
}

#[test]
fn legacy_state_migrates_with_work_intact() {
    let _exclusive = exclusive();
    let fixture = Renaming::new("project");
    let legacy = fixture.legacy_state();
    let (core, _, _) = blocked_writers(&legacy, &fixture.project, fixture.config.clone());
    drop(core);
    released(&legacy);
    for entry in fs::read_dir(legacy.join("worktrees")).unwrap() {
        dirty(&entry.unwrap().path());
    }
    let log = legacy.join("activation-logs/a");
    fs::create_dir_all(log.parent().unwrap()).unwrap();
    fs::write(&log, "log").unwrap();
    rusqlite::Connection::open(legacy.join("core.db"))
        .unwrap()
        .execute(
            "INSERT INTO runtime_activations(id,executable,build,project,config,launch_path,
             state,signature,generation,config_revision,log,created_ms)
             VALUES('a','a','a','a','a','a','applied','a',0,'a',?1,0)",
            [log.to_str().unwrap()],
        )
        .unwrap();
    let rows = durable_rows(&legacy);
    let work = repository_work(&fixture.project, &legacy);
    assert!(work.len() > 1, "the writers left worktrees");

    let opened = paths::open_project_state(&fixture.project).unwrap();

    let state = opened.path;
    assert_eq!(opened.notice, None);
    assert_eq!(state, fixture.projects.join("project"));
    assert!(!legacy.exists());
    let client = fixture.connect(&state);
    daemon_pid(&client);
    assert_eq!(client.state_dir(), state);
    let migrated = |state: &Path| {
        let now = durable_rows(state);
        for row in &rows {
            assert!(now.contains(row), "{row} is gone from {now:#?}");
        }
        assert_eq!(repository_work(&fixture.project, state), work);
        assert!(!state.join(".renamed-from").exists());
        assert_eq!(
            query(state, "SELECT log FROM runtime_activations"),
            [state.join("activation-logs/a").to_str().unwrap()]
        );
        let former = legacy.to_str().unwrap();
        for stored in [
            "SELECT cwd||add_dirs FROM run_contexts",
            "SELECT log FROM runtime_activations",
            "SELECT current FROM runtime_moves",
        ] {
            let paths = query(state, stored);
            assert!(!paths.is_empty(), "{stored}");
            assert!(paths.iter().all(|path| !path.contains(former)), "{paths:?}");
        }
        assert!(query(state, "SELECT current FROM runtime_moves WHERE done=0").is_empty());
        assert_eq!(
            git(&fixture.project, &["worktree", "list", "--porcelain"]).find(former),
            None
        );
    };
    migrated(&state);
    let stopped = fixture.cli(&["stop", "--force"]);
    assert!(
        String::from_utf8_lossy(&stopped.stdout).contains("daemon stopped"),
        "{stopped:?}"
    );

    let rows_after = durable_rows(&state);
    let moves = query(
        &state,
        "SELECT former||' '||current||' '||done FROM runtime_moves ORDER BY former",
    );
    let again = paths::open_project_state(&fixture.project).unwrap();
    assert_eq!(
        (again.path.as_path(), again.notice),
        (state.as_path(), None)
    );
    let client = fixture.connect(&state);
    daemon_pid(&client);
    migrated(&state);
    assert_eq!(durable_rows(&state), rows_after);
    assert_eq!(
        query(
            &state,
            "SELECT former||' '||current||' '||done FROM runtime_moves ORDER BY former"
        ),
        moves
    );
    assert_eq!(fixture.databases(), [state]);
}

#[test]
fn over_bound_state_is_renamed_keeping_its_database_and_work() {
    let _exclusive = exclusive();
    let long = "very-long-project-directory-basename-that-exceeds-the-bound";
    for name in [long, "0190f3a0-1c2b-4d5e-8f90-123456789abc"] {
        let fixture = Renaming::new(name);
        let former = fixture.former_state(name);
        let core = Core::open(&former, fixture.config.clone()).unwrap();
        let conversation = core.start(&fixture.project).unwrap().id;
        drop(core);
        released(&former);
        let checkout = former.join("worktrees/work");
        git(
            &fixture.project,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "work",
                checkout.to_str().unwrap(),
            ],
        );
        dirty(&checkout);
        let work = repository_work(&fixture.project, &former);

        let opened = paths::open_project_state(&fixture.project).unwrap();

        let state = opened.path;
        assert_eq!(opened.notice, None);
        assert_compact(
            state.file_name().unwrap().to_str().unwrap(),
            "renamed state",
        );
        assert!(!former.exists());
        let core = reopen(&state, &fixture.config, Startup::Hold);
        assert_eq!(
            core.store.conversation(&conversation).unwrap().id,
            conversation
        );
        assert_eq!(repository_work(&fixture.project, &state), work);
        drop(core);
        assert_eq!(fixture.databases(), [state]);
    }
}

#[test]
fn a_running_daemon_defers_the_project_rename() {
    let _exclusive = exclusive();
    let fixture = Renaming::new("project");
    let legacy = fixture.legacy_state();
    let _daemon = common::DaemonStateGuard(legacy.clone());
    let client = fixture.connect(&legacy);
    let pid = daemon_pid(&client);
    let compact = fixture.projects.join("project");

    let opened = paths::open_project_state(&fixture.project).unwrap();

    assert_eq!(opened.path, legacy);
    let notice = opened.notice.unwrap();
    assert!(notice.contains(&format!("pid {pid}")), "{notice}");
    assert!(notice.contains("reopening antislop"), "{notice}");
    let chat = fixture.cli(&[
        "chat",
        "--config",
        fixture.config_path.to_str().unwrap(),
        "hi",
    ]);
    let shown = String::from_utf8_lossy(&chat.stderr);
    assert!(shown.contains(&notice), "{shown}");
    assert!(!compact.exists());
    assert_eq!(daemon_pid(&client), pid);

    assert!(Client::stop(&legacy, true).unwrap());
    let opened = paths::open_project_state(&fixture.project).unwrap();
    assert_eq!(
        (opened.path.as_path(), opened.notice),
        (compact.as_path(), None)
    );
    assert!(!legacy.exists());
}

#[test]
fn a_stale_client_cannot_recreate_the_old_state() {
    let _exclusive = exclusive();
    let fixture = Renaming::new("project");
    let legacy = fixture.legacy_state();
    let _daemon = common::DaemonStateGuard(legacy.clone());
    let client = fixture.connect(&legacy);
    let (updates, received) = update_channel(256);
    let mut app = App::test_app_with_client_and_updates(client.clone(), updates);
    app.conversation = client
        .call(&Request::Control(ControlRequest::StartIn {
            project: fixture.project.to_string_lossy().into_owned(),
        }))
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(Client::stop(&legacy, true).unwrap());
    let state = paths::open_project_state(&fixture.project).unwrap().path;
    assert!(!legacy.exists());
    let moved = |error: String| assert!(error.contains("state moved; reopen"), "{error}");
    let identity = Request::Control(ControlRequest::Identity);

    for started in [false, true] {
        let daemon = started.then(|| fixture.connect(&state));
        moved(client.call(&identity).unwrap_err().to_string());
        let stale = fixture.cli(&[
            "__core",
            fixture.project.to_str().unwrap(),
            fixture.config_path.to_str().unwrap(),
            legacy.to_str().unwrap(),
        ]);
        assert!(!stale.status.success());
        moved(String::from_utf8_lossy(&stale.stderr).into_owned());
        let connect = Client::connect(
            &fixture.project,
            &fixture.config_path,
            &legacy,
            Path::new(env!("CARGO_BIN_EXE_antislop")),
        );
        moved(connect.err().unwrap().to_string());
        if let Some(daemon) = daemon {
            daemon_pid(&daemon);
        }
    }

    app.input = InputBuffer::with_text("unsent words");
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let mut terminal = Terminal::new(TestBackend::new(200, 40)).unwrap();
    common::wait_until("the send never failed", || {
        if let Ok(update) = received.recv_timeout(Duration::from_millis(20)) {
            app.apply_update(update);
        }
        app.input.text == "unsent words"
            && app
                .notice
                .as_ref()
                .is_some_and(|notice| notice.contains("state moved"))
    });
    terminal.draw(|frame| app.draw(frame)).unwrap();
    assert!(!legacy.exists(), "nothing recreated the former directory");
    assert_eq!(fixture.databases(), [state]);
}
