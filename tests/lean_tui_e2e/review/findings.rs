//! The Findings tab over a review the store already holds.

use super::{prepare_sources, restart, store, switch_to};
use crate::support::helpers::{ENTER, RIGHT, escape, gone, open_writable, quit, settle};
use crate::support::{Fixture, Foreground, Keyboard};
use antislop::config::CodeReviewUse;
use antislop::lean::code_review::{
    Check, Choices, FindingState, NewFinding, Origin, PartFile, Scope, Severity, Source,
};
use antislop::lean::code_size::Limits;
use antislop::lean::store::{NewCodeReview, NewReviewPart, PartDone, PartKind, ReviewState, Store};
use serde_json::json;

const REVIEW: &str = "seeded-review";

fn finding(check: &str, severity: Severity, path: &str, line: usize) -> NewFinding {
    NewFinding {
        check: check.into(),
        origin: Origin::Measured,
        severity,
        state: FindingState::Open,
        path: Some(path.into()),
        line: Some(line),
        end_line: Some(line),
        function: None,
        problem: "The function is too long.".into(),
        evidence: "31 lines".into(),
        suggestion: "Split it.".into(),
    }
}

fn check_of(id: &str, source: Source, text: &str) -> Check {
    Check {
        id: id.into(),
        source,
        text: text.into(),
        enabled: true,
        used: CodeReviewUse::All,
    }
}

fn part(kind: PartKind, check: &str) -> NewReviewPart {
    NewReviewPart {
        kind,
        files: vec![PartFile {
            path: "src/lib.rs".into(),
            first_line: 1,
            last_line: 3,
        }],
        checks: vec![check.into()],
        reviewer: None,
    }
}

/// A complete review with two findings; its second part is left for a finding
/// that arrives later.
fn seed_review(store: &Store, conversation: &str) {
    let review = NewCodeReview {
        id: REVIEW.into(),
        scope: Scope::Project,
        snapshot: "0".repeat(40),
        base: None,
        inventory: vec![
            check_of("size:function_lines", Source::Size, "short functions"),
            check_of("cmd:1", Source::Command, "cargo test"),
        ],
        limits: Limits::default(),
        choices: Choices::for_scope(&Scope::Project),
        parts: vec![
            part(PartKind::Size, "size:function_lines"),
            part(PartKind::Command, "cmd:1"),
        ],
        skipped: Vec::new(),
    };
    store.create_code_review(conversation, &review).unwrap();
    let done = PartDone {
        findings: vec![
            finding("size:function_lines", Severity::High, "src/lib.rs", 2),
            finding("size:function_lines", Severity::Medium, "src/new.rs", 1),
        ],
        ..Default::default()
    };
    store.finish_code_review_part(REVIEW, 0, &done).unwrap();
    let complete = ReviewState::Complete;
    store.set_code_review_state(REVIEW, complete, None).unwrap();
}

/// A session holding the review, and a second session to switch to.
fn reviewed() -> Fixture {
    Fixture::configured(
        |_, project| prepare_sources(project),
        |store, conversation| {
            store
                .add_message(conversation, "user", "reviewed-session goal")
                .unwrap();
            let project = store.conversation(conversation).unwrap().project;
            let other = store.create_conversation(&project).unwrap();
            store
                .add_message(&other.id, "user", "other-session goal")
                .unwrap();
            seed_review(store, conversation);
        },
    )
}

/// Opens the findings in a terminal started with `environment`.
fn findings(fixture: &mut Fixture, environment: &[&str]) -> Foreground {
    findings_sized(fixture, environment, (120, 40))
}

fn findings_sized(fixture: &mut Fixture, environment: &[&str], size: (u16, u16)) -> Foreground {
    let mut tui = main_screen(fixture, environment, size);
    tui.key(b":");
    tui.key(b"Code review: look");
    tui.wait_text("Code review: look for quality, security or both");
    settle(&mut tui);
    tui.key(ENTER);
    tui.wait_text("src/new.rs:1");
    tui
}

fn main_screen(
    fixture: &mut Fixture,
    environment: &[&str],
    (columns, rows): (u16, u16),
) -> Foreground {
    let mut tui = fixture.foreground_with(columns, rows, Keyboard::Degraded, |command| {
        for name in environment {
            command.env(name, "1");
        }
    });
    tui.assert_active();
    tui.wait_text("reviewed-session");
    tui.wait_text("NAV");
    tui
}

/// The numbers of the findings the store has as marked.
fn marked(fixture: &Fixture) -> Vec<i64> {
    let db = fixture.db();
    let sql = "SELECT number FROM code_review_findings WHERE marked=1 ORDER BY number";
    let mut statement = db.prepare(sql).unwrap();
    let numbers = statement.query_map([], |row| row.get(0)).unwrap();
    numbers.map(Result::unwrap).collect()
}

pub fn ui_rv_020() {
    let mut fixture = reviewed();
    let mut tui = findings(&mut fixture, &[]);
    tui.key(b" ");
    tui.wait_text("marked 1");
    tui.wait_for("the stored mark", |_| marked(&fixture) == [1]);
    switch_to(&mut tui, "other-session");
    gone(&mut tui, "Code review / project");
    switch_to(&mut tui, "reviewed-session");
    tui.wait_text("Code review / project");
    tui.wait_text("marked 1");
    tui.wait_text("[x] high");
    quit(tui, &mut fixture);
    restart(&mut fixture);
    let mut tui = findings(&mut fixture, &[]);
    tui.wait_text("marked 1");
    tui.wait_text("[x] high");
    quit(tui, &mut fixture);
}

/// A critical finding of the other check, announced as the runner does.
fn add_critical_finding(fixture: &Fixture) {
    let store = store(fixture);
    let done = PartDone {
        findings: vec![finding("cmd:1", Severity::Critical, "src/a.rs", 1)],
        ..Default::default()
    };
    store.finish_code_review_part(REVIEW, 1, &done).unwrap();
    let conversation = &fixture.conversation;
    store
        .append_event(conversation, None, None, "code_review_progress", &json!({}))
        .unwrap();
}

pub fn ui_rv_021() {
    let mut fixture = reviewed();
    let mut tui = findings(&mut fixture, &[]);
    let (_, before) = tui.wait_text("src/lib.rs:2");
    add_critical_finding(&fixture);
    let (_, above) = tui.wait_text("src/a.rs:1");
    assert!(
        above < before + 2,
        "the new finding is not above the cursor"
    );
    tui.key(b" ");
    tui.wait_text("marked 1");
    tui.wait_for("the stored mark", |_| !marked(&fixture).is_empty());
    assert_eq!(marked(&fixture), [1], "another finding was marked");
    quit(tui, &mut fixture);
}

pub fn ui_rv_022() {
    let mut fixture = reviewed();
    let mut tui = findings(&mut fixture, &[]);
    // Written past the daemon, so that the screen still offers the mark.
    let taken = "UPDATE code_review_findings SET outcome='waiting' WHERE number=1";
    let database = open_writable(&fixture.state.join("core.db"));
    assert_eq!(database.execute(taken, []).unwrap(), 1);
    tui.key(b" ");
    tui.wait_text("may not be marked");
    tui.wait_text("marked 0");
    gone(&mut tui, "[x]");
    assert!(marked(&fixture).is_empty());
    quit(tui, &mut fixture);
}

pub fn ui_rv_023() {
    let mut fixture = reviewed();
    let mut tui = findings(&mut fixture, &["NO_COLOR", "ANTISLOP_ASCII"]);
    tui.resize(12, 5);
    tui.wait_text("marked 0");
    tui.key(b" ");
    tui.wait_text("marked 1");
    tui.wait_text("[x]H");
    tui.key(ENTER);
    tui.wait_text("[x] high");
    escape(&mut tui);
    tui.wait_text("[x]H");
    tui.resize(80, 24);
    tui.key(ENTER);
    tui.wait_text("Suggested fix");
    tui.wait_text("Split it.");
    tui.key(RIGHT);
    tui.wait_text("src/new.rs:1");
    escape(&mut tui);
    tui.wait_text("1 Findings");
    quit(tui, &mut fixture);
}

/// Widening shows the detail pane, whose texts no key asked for.
pub fn ui_rv_024() {
    let mut fixture = reviewed();
    let mut tui = findings_sized(&mut fixture, &[], (80, 24));
    gone(&mut tui, "Split it.");
    tui.resize(120, 40);
    tui.wait_text("Split it.");
    quit(tui, &mut fixture);
}

/// Taps where the terminal shows `label`.
fn tap(tui: &mut Foreground, label: &str) {
    let (x, y) = tui.wait_text(label);
    settle(tui);
    tui.click(x, y);
}

/// A phone has no arrows, Space or Esc at hand.
pub fn ui_rv_025() {
    let mut fixture = reviewed();
    let mut tui = main_screen(&mut fixture, &[], (48, 34));
    tap(&mut tui, "R Review");
    tap(&mut tui, "src/new.rs:1");
    tui.wait_for("the cursor on the second finding", |display| {
        display.find("▸   [ ] medium").is_some()
    });
    assert!(marked(&fixture).is_empty());
    tap(&mut tui, "src/new.rs:1");
    tui.wait_text("Suggested fix");
    tap(&mut tui, "esc back");
    gone(&mut tui, "Suggested fix");
    tap(&mut tui, "[ ] medium");
    tui.wait_text("marked 1");
    tui.wait_for("the stored mark", |_| marked(&fixture) == [2]);
    tap(&mut tui, "[x] medium");
    tui.wait_for("the mark taken back", |_| marked(&fixture).is_empty());
    quit(tui, &mut fixture);
}
