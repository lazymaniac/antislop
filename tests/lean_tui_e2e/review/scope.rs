//! The scope step: what is reviewed, checked with one Enter and started with another.

use super::{RELEASED, check, open, prepare_sources, project, reviews, slash_code_review, turns};
use crate::support::helpers::{
    DOWN, ENTER, ESC, RIGHT, TAB, escape, gone, leave_autofocused_composer, quit, settle,
};
use crate::support::{Fixture, Foreground, Keyboard};
use std::fs;
use std::time::Duration;

pub fn ui_rv_001() {
    let mut fixture = project();
    let mut tui = open(&mut fixture);
    for label in [
        "Every file of the project.",
        "Check scope",
        "Enter check, again starts",
    ] {
        tui.wait_text(label);
    }
    escape(&mut tui);
    gone(&mut tui, "Code review / scope");
    quit(tui, &mut fixture);
}

pub fn ui_rv_002() {
    let mut fixture = project();
    let mut tui = fixture.foreground(120, 40, Keyboard::Degraded);
    tui.assert_active();
    leave_autofocused_composer(&mut tui);
    tui.key(b":");
    tui.wait_text("Actions");
    tui.key(b"Code review: look");
    tui.wait_text("Code review: look for quality, security or both");
    settle(&mut tui);
    tui.key(ENTER);
    tui.wait_text("Code review / scope");
    tui.wait_text("Every file of the project.");
    quit(tui, &mut fixture);
}

pub fn ui_rv_003() {
    let mut fixture = project();
    let mut tui = open(&mut fixture);
    check(&mut tui);
    tui.wait_text("3 files");
    tui.wait_text("1 uncommitted   1 new");
    tui.wait_text("src/new.rs");
    tui.wait_text("Checks that will run");
    assert_eq!(reviews(&fixture), 0, "the check alone started a review");
    tui.key(ENTER);
    tui.wait_text("1 Findings");
    tui.wait_text("Code review / project   ");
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

pub fn ui_rv_004() {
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
    tui.wait_text("Start review");
    assert_eq!((reviews(&fixture), turns(&fixture)), (0, 0));
    quit(tui, &mut fixture);
}

pub fn ui_rv_005() {
    let mut fixture = project();
    let mut tui = open(&mut fixture);
    tui.key(RIGHT);
    tui.wait_text("One file, or everything in a directory.");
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

pub fn ui_rv_006() {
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
    tui.wait_text("One file, or everything in a directory.");
    quit(tui, &mut fixture);
}

pub fn ui_rv_007() {
    let mut fixture = project();
    let mut tui = open(&mut fixture);
    check(&mut tui);
    tui.key(ENTER);
    tui.wait_text("1 Findings");
    tui.wait_text("finished");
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

pub fn ui_rv_008() {
    let mut fixture = project();
    let mut tui = open(&mut fixture);
    tui.resize(12, 5);
    tui.wait_text("marked 0");
    tui.resize(80, 24);
    tui.wait_text("Code review / scope");
    tui.wait_text("Check scope");
    tui.key(ESC);
    settle(&mut tui);
    quit(tui, &mut fixture);
}

pub fn ui_rv_009() {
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

pub fn ui_rv_010() {
    let mut fixture = Fixture::configured(
        |_, project| {
            prepare_sources(project);
            fs::remove_dir_all(project.join(".git")).unwrap();
        },
        |_, _| {},
    );
    let mut tui = open(&mut fixture);
    check(&mut tui);
    tui.wait_text("3 files");
    gone(&mut tui, "1 new");
    tui.key(ENTER);
    tui.wait_text("finished");
    tui.key(b"n");
    tui.wait_text("Code review / scope");
    check(&mut tui);
    tui.key(ENTER);
    tui.wait_text("This new session checks the scope itself");
    tui.wait_text("Start review");
    assert_eq!(reviews(&fixture), 1, "it started before a new Enter");
    tui.pump_for(RELEASED);
    tui.key(ENTER);
    tui.wait_text("1 Findings");
    tui.wait_text("finished");
    assert_eq!(reviews(&fixture), 2);
    quit(tui, &mut fixture);
}

pub fn ui_rv_011() {
    let mut fixture = project();
    let mut tui = fixture.foreground(120, 40, Keyboard::Degraded);
    tui.assert_active();
    leave_autofocused_composer(&mut tui);
    tui.wait_text("R Review");
    tui.key(b"R");
    tui.wait_text("Code review / scope");
    tui.key(RIGHT);
    tui.wait_text("One file, or everything in a directory.");
    tui.key(DOWN);
    tui.wait_text("src/");
    tui.wait_text("2 files");
    tui.key(b"new");
    tui.wait_text("1 of 1");
    tui.key(ENTER);
    gone(&mut tui, "1 of 1");
    tui.wait_text("src/new.rs");
    check(&mut tui);
    tui.wait_text("1 file ");
    tui.key(ENTER);
    tui.wait_text("1 Findings");
    let db = fixture.db();
    let scope: String = db
        .query_row("SELECT scope FROM code_reviews", [], |row| row.get(0))
        .unwrap();
    assert!(scope.contains("src/new.rs"), "{scope}");
    drop(db);
    quit(tui, &mut fixture);
}
