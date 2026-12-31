//! The Coverage tab, and stopping and continuing a review.

use super::{check, open, prepare_sources, slash_command};
use crate::common;
use crate::support::helpers::{CTRL_R, ENTER, QUIT, gone, quit};
use crate::support::{Fixture, FixtureOptions, Foreground, Keyboard};
use antislop::lean::store::Store;
use serde_json::json;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Short, so that the title column tells the two apart.
const SECOND: &str = "test -f src/lib.rs";

const CTRL_X: &[u8] = b"\x18";

/// A project whose first command holds the review until `release` exists in
/// `directory`, with a second command behind it.
fn held_project(
    directory: &Path,
    setup: impl FnOnce(&Path),
    seed: impl FnOnce(&Store, &str),
) -> Fixture {
    let held = common::held_command(directory);
    let config = format!(
        "{}\n[commands.1]\nrun = {held:?}\n[commands.2]\nrun = {SECOND:?}\n",
        include_str!("../../fixtures/one-profile.toml")
    );
    let options = FixtureOptions {
        custom_config_toml: Some(config),
        ..Default::default()
    };
    let setup = |_: &Path, project: &Path| {
        prepare_sources(project);
        setup(project);
    };
    Fixture::with_options(options, setup, seed)
}

/// Waits until the held command runs.
fn held_runs(tui: &mut Foreground, directory: &Path) {
    let started = directory.join("started");
    tui.wait_for("the held command", |_| started.exists());
}

/// Starts a review of the project and opens its coverage.
fn start_covered(tui: &mut Foreground, directory: &Path) {
    check(tui);
    tui.key(ENTER);
    tui.wait_text("1 Findings");
    held_runs(tui, directory);
    tui.key(b"2");
    tui.wait_text("Project commands");
}

/// Waits until the row of both commands says `state` and `note`.
fn both_commands(tui: &mut Foreground, state: &str, note: &str) {
    tui.wait_for("both command rows", |display| {
        let text = display.text();
        let row = |title: &str| {
            text.lines()
                .any(|line| line.contains(state) && line.contains(title) && line.contains(note))
        };
        row("echo $$") && row(SECOND)
    });
}

/// Ctrl+R runs the held command again; releasing it lets both finish.
fn continue_and_release(tui: &mut Foreground, directory: &Path) {
    fs::remove_file(directory.join("started")).unwrap();
    tui.key(CTRL_R);
    held_runs(tui, directory);
    tui.wait_text("running");
    fs::write(directory.join("release"), "release").unwrap();
    both_commands(tui, "passed", "");
}

pub fn ui_rv_040() {
    let held = common::tempdir();
    let mut fixture = held_project(held.path(), |_| {}, |_, _| {});
    let mut tui = open(&mut fixture);
    start_covered(&mut tui, held.path());
    tui.wait_text("ctrl+x stop");
    gone(&mut tui, "ctrl+r continue");
    tui.key(CTRL_X);
    tui.wait_text("stopped");
    both_commands(&mut tui, "not reached", "stopped by you");
    tui.wait_text("ctrl+r continue");
    continue_and_release(&mut tui, held.path());
    quit(tui, &mut fixture);
}

/// Another session with a proposed plan that the user paused.
fn seed_paused_plan(store: &Store, conversation: &str) {
    let project = store.conversation(conversation).unwrap().project;
    let other = store.create_conversation(&project).unwrap();
    let task = json!({
        "id": "t1", "title": "Other plan", "goal": "Stay as it is", "kind": "analysis",
        "change_kind": "none", "depends_on": [],
        "acceptance_criteria": [{"id": "C1", "text": "unchanged"}],
        "reviewer": {"summary": "Review it"},
    });
    store.add_plan(&other.id, &[task]).unwrap();
    store.set_paused(&other.id, true).unwrap();
}

/// The tasks of other sessions with their status, and whether each is paused.
fn other_plans(fixture: &Fixture) -> Vec<(String, bool)> {
    let db = fixture.db();
    let sql = "SELECT status, conversation_id IN (SELECT conversation_id FROM pauses)
               FROM tasks WHERE conversation_id<>?1";
    let mut statement = db.prepare(sql).unwrap();
    let rows = statement.query_map([&fixture.conversation], |row| {
        Ok((row.get(0)?, row.get(1)?))
    });
    rows.unwrap().map(Result::unwrap).collect()
}

/// An untracked file that no one may read.
fn add_unreadable(project: &Path) {
    let secret = project.join("src/secret.rs");
    fs::write(&secret, "pub fn secret() {}\n").unwrap();
    fs::set_permissions(&secret, fs::Permissions::from_mode(0o000)).unwrap();
}

fn unreadable_reason(fixture: &Fixture) -> String {
    let db = fixture.db();
    let sql = "SELECT reason FROM code_review_skipped WHERE unreadable=1";
    db.query_row(sql, [], |row| row.get(0)).unwrap()
}

/// Opens the review the session already holds, on its coverage.
fn reopen_covered(fixture: &mut Fixture) -> Foreground {
    let mut tui = fixture.foreground(120, 40, Keyboard::Degraded);
    tui.assert_active();
    tui.wait_text("TXT");
    slash_command(&mut tui);
    tui.wait_text("1 Findings");
    tui.key(b"2");
    tui.wait_text("Project commands");
    tui
}

pub fn ui_rv_041() {
    let held = common::tempdir();
    let mut fixture = held_project(held.path(), add_unreadable, seed_paused_plan);
    let before = other_plans(&fixture);
    assert_eq!(before.len(), 1);
    let mut tui = open(&mut fixture);
    start_covered(&mut tui, held.path());
    // Only the frontend: a stop of the daemon would be the user ending the
    // review, while a restart finds it running.
    tui.key(QUIT);
    tui.assert_restored();
    drop(tui);
    fixture.crash_daemon();
    let mut tui = reopen_covered(&mut fixture);
    tui.wait_text("interrupted");
    let reason: String = unreadable_reason(&fixture).chars().take(16).collect();
    tui.wait_for("the unreadable file with its reason", |display| {
        let text = display.text();
        let mut rows = text.lines();
        rows.any(|row| {
            row.contains("unreadable") && row.contains("secret.rs") && row.contains(&reason)
        })
    });
    tui.wait_text("ctrl+r continue");
    continue_and_release(&mut tui, held.path());
    assert_eq!(other_plans(&fixture), before);
    quit(tui, &mut fixture);
}

const HOME: &[u8] = b"\x1b[H";

const END: &[u8] = b"\x1b[F";

/// The daemon counts the files, narrows them by text and lists the checks of
/// the one that is opened.
pub fn ui_rv_042() {
    let held = common::tempdir();
    fs::write(held.path().join("release"), "release").unwrap();
    let mut fixture = held_project(held.path(), |_| {}, |_, _| {});
    let mut tui = open(&mut fixture);
    start_covered(&mut tui, held.path());
    tui.key(b"g");
    tui.wait_text("g by check");
    tui.wait_text("Whole project");
    tui.wait_text("src/lib.rs");
    tui.key(b"/");
    tui.key(b"new.rs");
    tui.key(ENTER);
    gone(&mut tui, "src/lib.rs");
    tui.key(HOME);
    tui.key(ENTER);
    tui.wait_text("H003");
    // The size checks are the last of the file.
    tui.key(END);
    tui.wait_for("a size result of the file", |display| {
        let text = display.text();
        let mut rows = text.lines();
        rows.any(|row| row.contains("passed") && row.contains("Function lines"))
    });
    quit(tui, &mut fixture);
}
