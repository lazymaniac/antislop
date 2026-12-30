//! Fixing marked findings while an agent of the review still works.

use super::{check, slash_code_review, slash_command, store};
use crate::common;
use crate::support::helpers::{DOWN, ENTER, escape, git, gone, quit};
use crate::support::{Fixture, FixtureOptions, Foreground, Keyboard};
use antislop::lean::store::ReviewState;
use serde_json::json;
use std::fs;
use std::path::{Path, PathBuf};

const AGENTS: &str = include_str!("../../lean_code_review/recheck/agents.py");
const LONG: &str = "fn long() {\n    one();\n    two();\n    three();\n}\n";
const SESSION: &str = "reviewed-session goal";

/// Three files that break the size rule each. The writer of the fix solves
/// `src/a.rs` alone, and the agent of a gate waits.
fn prepare(root: &Path, project: &Path) {
    common::install_probe_cli(&root.join("provider"), AGENTS);
    fs::create_dir_all(project.join("src")).unwrap();
    for path in ["src/a.rs", "src/b.rs", "src/c.rs"] {
        fs::write(project.join(path), LONG).unwrap();
    }
    git(project, &["add", "-A"]);
    let identity = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
    git(
        project,
        &[&identity[..], &["commit", "-qm", "sources"]].concat(),
    );
    let writes = json!({
        "src/a.rs": "fn long() {\n    one();\n}\n",
        "src/b.rs": format!("// moved\n{LONG}"),
    });
    fs::write(root.join("provider.fix"), writes.to_string()).unwrap();
    fs::write(root.join("provider.hold-gate"), "").unwrap();
}

fn long_functions() -> Fixture {
    let base = common::fixture_config_toml(Path::new("codex"), None);
    let options = FixtureOptions {
        custom_config_toml: Some(format!("{base}\n[code_size]\nmax_function_lines = 3\n")),
        ..Default::default()
    };
    Fixture::with_options(options, prepare, |store, conversation| {
        store.add_message(conversation, "user", SESSION).unwrap();
    })
}

/// Starts a review of the project and marks the findings of `src/a.rs` and
/// `src/b.rs`.
fn mark_two(fixture: &mut Fixture) -> Foreground {
    let mut tui = fixture.foreground(120, 40, Keyboard::Degraded);
    tui.assert_active();
    tui.wait_text(SESSION);
    tui.key(b"i");
    slash_code_review(&mut tui);
    check(&mut tui);
    tui.key(ENTER);
    tui.wait_text("src/c.rs:1");
    tui.key(b" ");
    tui.wait_text("marked 1");
    tui.key(DOWN);
    tui.key(b" ");
    tui.wait_text("marked 2");
    tui
}

/// Confirms the fix and approves its plan, which the same session shows.
fn fix_marked(tui: &mut Foreground) {
    tui.key(b"3");
    tui.wait_text("[ Create fix plan for 2 findings ]");
    tui.key(ENTER);
    tui.wait_text("~ waiting");
    tui.wait_text("the fix plan waits for you");
    tui.key(b"p");
    tui.wait_text("Fix the findings");
    tui.key(b"a");
}

fn review_state(fixture: &Fixture, review: &str) -> ReviewState {
    let found = store(fixture).code_review(review).unwrap();
    found.unwrap().state
}

/// The control file that holds the agent.
fn held(fixture: &Fixture) -> PathBuf {
    fixture.project.parent().unwrap().join("provider.hold-gate")
}

/// Opened again, the review screen shows what became of each.
fn outcomes(tui: &mut Foreground) {
    escape(tui);
    tui.key(b"i");
    slash_command(tui);
    tui.wait_text("3 Fix");
    tui.key(b"3");
    tui.wait_text("1 fixed, 1 still failing");
    tui.wait_text("x STILL FAILING  src/b.rs:");
    tui.wait_text("+ fixed          src/a.rs:1");
    tui.key(b"1");
    tui.wait_text("src/b.rs:1  failing");
    tui.wait_text("src/c.rs:1");
    gone(tui, "src/a.rs");
}

pub(super) fn ui_rv_060() {
    let mut fixture = long_functions();
    let mut tui = mark_two(&mut fixture);
    let review = fixture.conversation.clone();
    fix_marked(&mut tui);
    outcomes(&mut tui);
    assert!(held(&fixture).exists());
    assert_eq!(review_state(&fixture, &review), ReviewState::Running);
    quit(tui, &mut fixture);
}
