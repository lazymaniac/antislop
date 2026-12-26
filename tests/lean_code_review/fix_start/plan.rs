//! The plan of a fix session, drafted by a fixture CLI.

use super::{fix, in_files};
use crate::common;
use crate::freshness::{marked, preview};
use crate::project::{Project, run};
use antislop::config::Config;
use antislop::lean::Core;
use antislop::lean::daemon::{Client, Request};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;

/// The five-file project after its review, reopened with agents that answer.
fn with_planner(cli: &Path) -> Project {
    let project = super::five();
    marked(&project, in_files(&["src/a.rs", "src/b.rs"]));
    let core = &project.core;
    common::wait_until("the core is let go", || Arc::strong_count(core) == 1);
    let Project {
        directory,
        root,
        config,
        core,
        conversation,
    } = project;
    drop(core);
    let text = common::fixture_config_toml(cli, None);
    fs::write(directory.path().join("antislop.toml"), &text).unwrap();
    let mut planned = Config::from_toml(&text).unwrap();
    planned.verification = config.verification;
    let core = Core::open(&directory.path().join("state"), planned.clone()).unwrap();
    Project {
        directory,
        root,
        config: planned,
        core,
        conversation,
    }
}

fn proposed(project: &Project, session: &str) -> bool {
    let events = project.core.store.events_since(session, 0, 500).unwrap();
    events.iter().any(|event| event.kind == "plan_proposed")
}

/// A fix of two findings whose planner has proposed its plan.
struct Planned {
    /// Holds the fixture CLI and what it wrote.
    directory: common::TestDir,
    project: Project,
    session: String,
    /// The number of the second finding.
    second: u32,
    /// The project's worktrees before the fix started.
    worktrees: String,
}

fn planned() -> Planned {
    let directory = common::tempdir();
    let cli = directory.path().join("codex");
    common::install_probe_cli(&cli, include_str!("planner.py"));
    let project = with_planner(&cli);
    let shown = preview(&project);
    let second = shown.findings[1].number;
    let worktrees = run(&project.root, &["worktree", "list"]);
    let session = fix(&project, &shown.token).unwrap();
    common::wait_until("the plan is proposed", || {
        proposed(&project, &session) && project.core.is_idle(&session)
    });
    Planned {
        directory,
        project,
        session,
        second,
        worktrees,
    }
}

/// What a daemon on the project answers to `request`.
fn served(project: Project, request: Value) -> antislop::Result<Value> {
    let state = project.directory.path().join("state");
    common::wait_until("the core is let go", || {
        Arc::strong_count(&project.core) == 1
    });
    drop(project.core);
    common::runtime_environment(&project.root);
    let daemon = Command::new(env!("CARGO_BIN_EXE_antislop"))
        .arg("__core")
        .arg(&project.root)
        .arg(project.directory.path().join("antislop.toml"))
        .arg(&state)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn();
    let _daemon = common::ChildGuard::new(daemon.unwrap());
    let client = Client::at(&state);
    let identity: Request = serde_json::from_value(json!({"op": "identity"})).unwrap();
    common::wait_until("the daemon answers", || client.call(&identity).is_ok());
    client.call(&serde_json::from_value(request).unwrap())
}

#[test]
fn a_plan_that_does_not_fit_the_findings_is_refused_until_it_does() {
    let Planned {
        directory,
        project,
        session,
        second,
        worktrees,
    } = planned();

    let refused = fs::read_to_string(directory.path().join("codex.rejections")).unwrap();
    let lines: Vec<&str> = refused.lines().collect();
    assert_eq!(lines.len(), 3, "{refused}");
    let missing = format!("F{second} is not the id");
    assert!(lines[0].contains(&missing), "{refused}");
    assert!(lines[1].contains("names F99"), "{refused}");
    assert!(lines[2].contains("code task `extra`"), "{refused}");
    let plan = project.core.store.latest_plan(&session).unwrap();
    assert!(plan.len() >= 2);
    assert!(plan.iter().all(|task| task.status == "proposed"));
    let after = run(&project.root, &["worktree", "list"]);
    assert_eq!(after, worktrees, "no writer has a worktree");
    let asked = fs::read_to_string(directory.path().join("codex.prompts")).unwrap();
    assert!(asked.contains("This session fixes code review findings"));
}

#[test]
fn a_removal_that_leaves_out_a_finding_is_refused() {
    let Planned {
        directory: _directory,
        project,
        session,
        second,
        ..
    } = planned();
    let plan = project.core.store.latest_plan(&session).unwrap();
    let revision = json!({"plan": plan[0].plan_id, "base_revision": 0,
        "reason": "Drop one", "tasks": [], "retire": ["second"]});

    let request = json!({"op": "revise_plan", "conversation": session,
        "revision": revision, "request_ai_review": false});
    let refused = served(project, request).unwrap_err().to_string();

    let missing = format!("F{second} is not the id");
    assert!(refused.contains(&missing), "{refused}");
}
