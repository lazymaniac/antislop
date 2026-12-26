//! The code review screen (UI-RV), driven through a real terminal session.
//!
//! Several tasks add cases to this file in parallel and the harness does not
//! notice one id used for two cases, so each task has its own range:
//!
//! | ids     | cases            |
//! |---------|------------------|
//! | 001-019 | scope step       |
//! | 020-039 | findings         |
//! | 040-059 | coverage         |
//! | 060-079 | fixes            |
//! | 080-089 | summary          |
//! | 090-099 | first-open offer |

use crate::support::helpers::{
    ENTER, ESC, RIGHT, TAB, escape, git, gone, leave_autofocused_composer, quit, settle,
};
use crate::support::{Fixture, Foreground, Keyboard, cases};
use std::path::Path;
use std::time::Duration;

/// Longer than the pause the screen takes for a held key.
const RELEASED: Duration = Duration::from_millis(2300);

cases! {
    ui_rv_001_slash_command => ("UI-RV-001", "slash_command", ui_rv_001);
    ui_rv_002_actions_menu => ("UI-RV-002", "actions_menu", ui_rv_002);
    ui_rv_003_two_enters => ("UI-RV-003", "check_then_start", ui_rv_003);
    ui_rv_004_held_enter => ("UI-RV-004", "held_enter_does_not_start", ui_rv_004);
    ui_rv_005_unmatched_path => ("UI-RV-005", "reason_and_no_turn", ui_rv_005);
    ui_rv_006_keys_are_text => ("UI-RV-006", "keys_are_text_and_escape_keeps_it", ui_rv_006);
    ui_rv_007_new_session => ("UI-RV-007", "second_review_in_a_new_session", ui_rv_007);
    ui_rv_008_small_terminal => ("UI-RV-008", "small_terminal", ui_rv_008);
    ui_rv_009_keys_over_it => ("UI-RV-009", "help_actions_and_sessions_over_it", ui_rv_009);
    ui_rv_010_without_git => ("UI-RV-010", "second_review_without_git", ui_rv_010);
}

/// Commits the sources and the config, then changes one file and adds one.
fn prepare_sources(project: &Path) {
    std::fs::create_dir_all(project.join("src")).unwrap();
    let lib = project.join("src/lib.rs");
    std::fs::write(&lib, "pub fn answer() -> u8 {\n    42\n}\n").unwrap();
    git(project, &["add", "-A"]);
    let identity = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
    git(
        project,
        &[&identity[..], &["commit", "-qm", "sources"]].concat(),
    );
    std::fs::write(&lib, "pub fn answer() -> u8 {\n    43\n}\n").unwrap();
    std::fs::write(project.join("src/new.rs"), "pub fn new() {}\n").unwrap();
}

fn project() -> Fixture {
    Fixture::configured(|_, project| prepare_sources(project), |_, _| {})
}

fn reviews(fixture: &Fixture) -> i64 {
    let db = fixture.db();
    let count = db.query_row("SELECT COUNT(*) FROM code_reviews", [], |row| row.get(0));
    count.unwrap()
}

fn turns(fixture: &Fixture) -> i64 {
    let db = fixture.db();
    let count = db.query_row("SELECT COUNT(*) FROM turns", [], |row| row.get(0));
    count.unwrap()
}

fn open(fixture: &mut Fixture) -> Foreground {
    let mut tui = fixture.foreground(120, 40, Keyboard::Degraded);
    tui.assert_active();
    tui.wait_text("TXT");
    slash_code_review(&mut tui);
    tui.wait_text("marked 0");
    tui
}

/// Typed into the composer, which keeps the focus behind the screen.
fn slash_code_review(tui: &mut Foreground) {
    tui.key(b"/code-review");
    tui.wait_text("/code-review");
    tui.key(ENTER);
    tui.wait_text("Code review / scope");
}

/// The first Enter; waits for what the daemon found.
fn check(tui: &mut Foreground) {
    tui.key(ENTER);
    tui.wait_text("[ Start review ]");
    tui.pump_for(RELEASED);
}

fn ui_rv_001() {
    let mut fixture = project();
    let mut tui = open(&mut fixture);
    for label in [
        "< Whole project >",
        "[ Check scope ]",
        "Enter check, again starts",
    ] {
        tui.wait_text(label);
    }
    escape(&mut tui);
    gone(&mut tui, "Code review / scope");
    quit(tui, &mut fixture);
}

fn ui_rv_002() {
    let mut fixture = project();
    let mut tui = fixture.foreground(120, 40, Keyboard::Degraded);
    tui.assert_active();
    leave_autofocused_composer(&mut tui);
    tui.key(b":");
    tui.wait_text("Actions");
    tui.key(b"Code review: choose");
    tui.wait_text("Code review: choose the scope and start");
    settle(&mut tui);
    tui.key(ENTER);
    tui.wait_text("Code review / scope");
    tui.wait_text("< Whole project >");
    quit(tui, &mut fixture);
}

fn ui_rv_003() {
    let mut fixture = project();
    let mut tui = open(&mut fixture);
    check(&mut tui);
    tui.wait_text("3 files,");
    tui.wait_text(": 1 uncommitted, 1 new.");
    tui.wait_text("src/new.rs");
    tui.wait_text("Checks that will run");
    assert_eq!(reviews(&fixture), 0, "the check alone started a review");
    tui.key(ENTER);
    tui.wait_text("1 Findings");
    tui.wait_text("Code review / project ·");
    assert_eq!(reviews(&fixture), 1);
    quit(tui, &mut fixture);
}

/// Repeats Enter as a held key does until the screen says to release it, which
/// takes a repeat that arrives after the check has answered.
fn hold_enter(tui: &mut Foreground) {
    let mut refused = false;
    for _ in 0..1000 {
        tui.key(ENTER);
        tui.pump_for(Duration::from_millis(30));
        tui.wait_for("the next frame", |display| {
            refused = display.find("Release Enter for two seconds").is_some();
            true
        });
        if refused {
            return;
        }
    }
    panic!("no repeat reached the checked scope");
}

fn ui_rv_004() {
    let mut fixture = project();
    let mut tui = open(&mut fixture);
    // The first repeat comes after the longest delay, then a fast stream.
    tui.key(ENTER);
    tui.pump_for(Duration::from_millis(1800));
    hold_enter(&mut tui);
    for _ in 0..30 {
        tui.key(ENTER);
        tui.pump_for(Duration::from_millis(30));
    }
    settle(&mut tui);
    tui.wait_text("[ Start review ]");
    assert_eq!((reviews(&fixture), turns(&fixture)), (0, 0));
    quit(tui, &mut fixture);
}

fn ui_rv_005() {
    let mut fixture = project();
    let mut tui = open(&mut fixture);
    tui.key(RIGHT);
    tui.wait_text("< Path >");
    tui.key(TAB);
    tui.key(b"no/such/dir");
    tui.wait_text("no/such/dir");
    tui.key(ENTER);
    tui.wait_text("No agent was started.");
    tui.wait_text("no file");
    tui.pump_for(RELEASED);
    tui.key(ENTER);
    tui.wait_text("No agent was started.");
    assert_eq!((reviews(&fixture), turns(&fixture)), (0, 0));
    quit(tui, &mut fixture);
}

fn ui_rv_006() {
    let mut fixture = project();
    let mut tui = open(&mut fixture);
    tui.key(b"q 123hspzt");
    tui.key(RIGHT);
    tui.key(TAB);
    tui.key(b"q 123hspzt");
    tui.wait_text("q 123hspzt");
    tui.wait_text("Code review / scope");
    escape(&mut tui);
    gone(&mut tui, "Code review / scope");
    gone(&mut tui, "paused");
    slash_code_review(&mut tui);
    tui.wait_text("q 123hspzt");
    tui.wait_text("< Path >");
    quit(tui, &mut fixture);
}

fn ui_rv_007() {
    let mut fixture = project();
    let mut tui = open(&mut fixture);
    check(&mut tui);
    tui.key(ENTER);
    tui.wait_text("1 Findings");
    tui.wait_text("complete");
    tui.key(b"n");
    tui.wait_text("Code review / scope");
    check(&mut tui);
    tui.key(ENTER);
    tui.wait_text("Started in a new session.");
    tui.wait_text("1 Findings");
    let db = fixture.db();
    let sessions: i64 = db
        .query_row(
            "SELECT COUNT(DISTINCT conversation_id) FROM code_reviews",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(sessions, 2);
    drop(db);
    quit(tui, &mut fixture);
}

fn ui_rv_008() {
    let mut fixture = project();
    let mut tui = open(&mut fixture);
    tui.resize(12, 5);
    tui.wait_text("marked 0");
    tui.resize(80, 24);
    tui.wait_text("Code review / scope");
    tui.wait_text("[ Check scope ]");
    tui.key(ESC);
    settle(&mut tui);
    quit(tui, &mut fixture);
}

fn ui_rv_009() {
    let mut fixture = project();
    let mut tui = open(&mut fixture);
    for (key, shown) in [
        (b"?", "Code review screen"),
        (b":", "Actions"),
        (b"o", "switch conversation"),
    ] {
        tui.key(key);
        tui.wait_text(shown);
        escape(&mut tui);
        gone(&mut tui, shown);
        tui.wait_text("Code review / scope");
    }
    quit(tui, &mut fixture);
}

fn ui_rv_010() {
    let mut fixture = Fixture::configured(
        |_, project| {
            prepare_sources(project);
            std::fs::remove_dir_all(project.join(".git")).unwrap();
        },
        |_, _| {},
    );
    let mut tui = open(&mut fixture);
    check(&mut tui);
    tui.wait_text("3 files,");
    gone(&mut tui, " new.");
    tui.key(ENTER);
    tui.wait_text("complete");
    tui.key(b"n");
    tui.wait_text("Code review / scope");
    check(&mut tui);
    tui.key(ENTER);
    tui.wait_text("This new session checks the scope itself");
    tui.wait_text("[ Start review ]");
    assert_eq!(reviews(&fixture), 1, "it started before a new Enter");
    tui.pump_for(RELEASED);
    tui.key(ENTER);
    tui.wait_text("1 Findings");
    tui.wait_text("complete");
    assert_eq!(reviews(&fixture), 2);
    quit(tui, &mut fixture);
}
