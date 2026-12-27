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

use crate::common;
use crate::support::helpers::{
    DOWN, ENTER, ESC, RIGHT, TAB, UP, escape, git, gone, leave_autofocused_composer, open_writable,
    quit, settle,
};
use crate::support::{Fixture, FixtureOptions, Foreground, Keyboard, cases};
use antislop::lean::code_review::{
    Check, FindingState, NewFinding, Origin, Outcome, PartFile, Scope, Severity, Source,
};
use antislop::lean::code_size::Limits;
use antislop::lean::daemon::{ConversationRequest, Request};
use antislop::lean::store::{NewCodeReview, NewReviewPart, PartDone, PartKind, ReviewState, Store};
use serde_json::json;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

#[path = "review/fix.rs"]
mod fix;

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
    ui_rv_020_marks_stay => ("UI-RV-020", "marks_after_restart_and_session_switch", ui_rv_020);
    ui_rv_021_arriving_finding => ("UI-RV-021", "finding_arrives_above_cursor", ui_rv_021);
    ui_rv_022_refused_mark => ("UI-RV-022", "refused_mark_is_undone", ui_rv_022);
    ui_rv_023_small_ascii => ("UI-RV-023", "findings_small_ascii_no_color", ui_rv_023);
    ui_rv_024_widened => ("UI-RV-024", "detail_is_read_after_widening", ui_rv_024);
    ui_rv_040_stop_continue => ("UI-RV-040", "stop_and_continue_a_held_command", ui_rv_040);
    ui_rv_041_restart => ("UI-RV-041", "continue_after_a_daemon_restart", ui_rv_041);
    ui_rv_042_by_file => ("UI-RV-042", "a_file_is_opened_in_the_view_by_file", ui_rv_042);
    ui_rv_060_fix => ("UI-RV-060", "two_of_three_while_an_agent_works", fix::ui_rv_060);
    ui_rv_080_summary => ("UI-RV-080", "summary_is_shown_printed_and_kept", ui_rv_080);
    ui_rv_081_no_summary => ("UI-RV-081", "failed_summary_and_continue", ui_rv_081);
    ui_rv_090_offer_accepted => ("UI-RV-090", "tab_then_accept_opens_the_scope", ui_rv_090);
    ui_rv_091_offer_declined => ("UI-RV-091", "declined_is_not_back", ui_rv_091);
    ui_rv_092_offer_and_typing => ("UI-RV-092", "typing_is_sent_not_answered", ui_rv_092);
    ui_rv_093_offer_sizes => ("UI-RV-093", "small_and_plain_terminals", ui_rv_093);
    ui_rv_094_offer_observer => ("UI-RV-094", "observer_cannot_answer", ui_rv_094);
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
    slash_command(tui);
    tui.wait_text("Code review / scope");
}

fn slash_command(tui: &mut Foreground) {
    tui.key(b"/code-review");
    tui.wait_text("/code-review");
    tui.key(ENTER);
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
    tui.wait_text("finished");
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
    tui.wait_text("finished");
    assert_eq!(reviews(&fixture), 2);
    quit(tui, &mut fixture);
}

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

fn findings_sized(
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
    tui.key(b":");
    tui.key(b"Code review: choose");
    tui.wait_text("Code review: choose the scope and start");
    settle(&mut tui);
    tui.key(ENTER);
    tui.wait_text("src/new.rs:1");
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

fn store(fixture: &Fixture) -> Store {
    Store::open(&fixture.state.join("core.db")).unwrap()
}

fn switch_to(tui: &mut Foreground, session: &str) {
    tui.key(b"o");
    tui.wait_text("switch conversation");
    tui.key(session.as_bytes());
    tui.wait_text(session);
    tui.key(ENTER);
    gone(tui, "switch conversation");
}

fn ui_rv_020() {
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

fn ui_rv_021() {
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

fn ui_rv_022() {
    let mut fixture = reviewed();
    let mut tui = findings(&mut fixture, &[]);
    let id: String = open_writable(&fixture.state.join("core.db"))
        .query_row(
            "SELECT id FROM code_review_findings WHERE number=1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let store = store(&fixture);
    store
        .set_code_review_outcome(REVIEW, &id, Outcome::Waiting, "")
        .unwrap();
    tui.key(b" ");
    tui.wait_text("may not be marked");
    tui.wait_text("marked 0");
    gone(&mut tui, "[x]");
    assert!(marked(&fixture).is_empty());
    quit(tui, &mut fixture);
}

fn ui_rv_023() {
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
fn ui_rv_024() {
    let mut fixture = reviewed();
    let mut tui = findings_sized(&mut fixture, &[], (80, 24));
    gone(&mut tui, "Split it.");
    tui.resize(120, 40);
    tui.wait_text("Split it.");
    quit(tui, &mut fixture);
}

/// Short, so that the title column tells the two apart.
const SECOND: &str = "test -f src/lib.rs";
const QUIT: &[u8] = b"\x03";
const CTRL_X: &[u8] = b"\x18";
const CTRL_R: &[u8] = b"\x12";

/// A project whose first command holds the review until `release` exists in
/// `directory`, with a second command behind it.
fn held_project(
    directory: &Path,
    setup: impl FnOnce(&Path),
    seed: impl FnOnce(&Store, &str),
) -> Fixture {
    let held = common::held_command(directory);
    let config = format!(
        "{}\n[verification]\ncommands = [{held:?}, {SECOND:?}]\n",
        include_str!("../../examples/antislop.toml")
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
    std::fs::remove_file(directory.join("started")).unwrap();
    tui.key(CTRL_R);
    held_runs(tui, directory);
    tui.wait_text("running");
    std::fs::write(directory.join("release"), "release").unwrap();
    both_commands(tui, "passed", "");
}

fn ui_rv_040() {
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
    std::fs::write(&secret, "pub fn secret() {}\n").unwrap();
    std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o000)).unwrap();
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

fn ui_rv_041() {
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
fn ui_rv_042() {
    let held = common::tempdir();
    std::fs::write(held.path().join("release"), "release").unwrap();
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
    tui.wait_text("H001");
    // The size checks are the last of the file.
    tui.key(END);
    tui.wait_for("a size result of the file", |display| {
        let text = display.text();
        let mut rows = text.lines();
        rows.any(|row| row.contains("passed") && row.contains("Function lines"))
    });
    quit(tui, &mut fixture);
}

/// What the fixture agent writes.
const SUMMARY: &str = "The change fixes nothing yet.";
const SUMMARY_CARD: &str = "Code review summary: working diff";
const LEFT: &[u8] = b"\x1b[D";

/// A project with uncommitted changes whose agents are played by the fixture
/// of the recheck tests, steered by the file `provider.<control>`.
fn summarising(control: &str) -> Fixture {
    let setup = |root: &Path, project: &Path| {
        prepare_sources(project);
        let agents = include_str!("../lean_code_review/recheck/agents.py");
        common::install_probe_cli(&root.join("provider"), agents);
        std::fs::write(root.join(format!("provider.{control}")), "").unwrap();
    };
    Fixture::configured(setup, |_, _| {})
}

fn release(fixture: &Fixture, control: &str) {
    let file = fixture
        .project
        .with_file_name(format!("provider.{control}"));
    std::fs::remove_file(file).unwrap();
}

fn start_uncommitted(tui: &mut Foreground) {
    tui.key(LEFT);
    tui.wait_text("< Uncommitted changes >");
    check(tui);
    tui.key(ENTER);
    tui.wait_text("1 Findings");
}

/// The conversation of the session, on its tab of the workbench.
fn open_conversation(tui: &mut Foreground) {
    // Out of the composer, where one holds the focus.
    escape(tui);
    tui.wait_text("NAV");
    tui.key(b"w");
    tui.wait_text("Conversation");
    tui.key(b"3");
}

/// Waits for the summary row of the coverage tab.
fn summary_row(tui: &mut Foreground, state: &str, note: &str) {
    tui.wait_for("the summary row", |display| {
        let text = display.text();
        let mut rows = text.lines();
        rows.any(|row| row.contains("Written summary") && row.contains(state) && row.contains(note))
    });
}

/// `antislop chat` on a pipe, attached before the summary is written; returns
/// it with the file it prints to.
fn piped_chat(fixture: &Fixture, directory: &Path) -> (common::ChildGuard, PathBuf) {
    let printed = directory.join("chat.out");
    let mut command = fixture.piped_chat("hello");
    command.stdin(Stdio::piped());
    command.stdout(std::fs::File::create(&printed).unwrap());
    let child = common::ChildGuard::new(command.spawn().unwrap());
    // The message is sent once chat has read what happened before.
    common::wait_until("chat sent its message", || fixture.sent_count("hello") == 1);
    (child, printed)
}

fn ui_rv_080() {
    let mut fixture = summarising("hold-summary");
    let mut tui = open(&mut fixture);
    start_uncommitted(&mut tui);
    let output = common::tempdir();
    let (mut chat, printed) = piped_chat(&fixture, output.path());
    release(&fixture, "hold-summary");
    common::wait_until("chat prints the summary", || {
        let text = std::fs::read_to_string(&printed).unwrap();
        text.contains(&format!("{SUMMARY_CARD}\n{SUMMARY}"))
    });
    chat.stop();
    tui.key(b"2");
    summary_row(&mut tui, "written", "shown in the conversation");
    escape(&mut tui);
    open_conversation(&mut tui);
    tui.wait_text(SUMMARY_CARD);
    tui.wait_text(SUMMARY);
    quit(tui, &mut fixture);
    restart(&mut fixture);
    let mut tui = fixture.foreground(120, 40, Keyboard::Degraded);
    tui.assert_active();
    open_conversation(&mut tui);
    tui.wait_text(SUMMARY_CARD);
    tui.wait_text(SUMMARY);
    quit(tui, &mut fixture);
}

fn ui_rv_081() {
    let mut fixture = summarising("fail-summary");
    let mut tui = open(&mut fixture);
    start_uncommitted(&mut tui);
    tui.key(b"2");
    summary_row(&mut tui, "not written", "native backend");
    escape(&mut tui);
    open_conversation(&mut tui);
    tui.wait_text("Summary not written");
    tui.wait_text("native backend");
    // A new frontend, for a composer that takes the command again.
    quit(tui, &mut fixture);
    restart(&mut fixture);
    release(&fixture, "fail-summary");
    let mut tui = fixture.foreground(120, 40, Keyboard::Degraded);
    tui.assert_active();
    tui.wait_text("TXT");
    slash_command(&mut tui);
    tui.wait_text("1 Findings");
    tui.key(b"2");
    summary_row(&mut tui, "not written", "native backend");
    tui.key(CTRL_R);
    summary_row(&mut tui, "written", "shown in the conversation");
    escape(&mut tui);
    open_conversation(&mut tui);
    tui.wait_text(SUMMARY_CARD);
    tui.wait_text(SUMMARY);
    quit(tui, &mut fixture);
}

/// The fixture's session is the first of a repository with source code, so it
/// holds the offer.
fn offered(fixture: &mut Fixture, keyboard: Keyboard) -> Foreground {
    let mut tui = fixture.foreground(120, 40, keyboard);
    tui.assert_active();
    tui.wait_text("Review the whole project?");
    tui.wait_text("> 1. Show the scope and checks first");
    tui.wait_text("2. No, do not offer this again");
    tui.wait_text("tab offer");
    tui
}

fn offer_state(fixture: &Fixture) -> String {
    let db = fixture.db();
    let state = db.query_row("SELECT state FROM review_offers", [], |row| row.get(0));
    state.unwrap()
}

/// Tab focuses the offer, which the key row then tells.
fn focus(tui: &mut Foreground) {
    tui.key(TAB);
    tui.wait_text("enter confirm");
}

/// A frontend started by the user clears the mark the shutdown left; the
/// harness starts the daemon itself, so it has to be cleared here.
fn restart(fixture: &mut Fixture) {
    fixture.restart_daemon();
    std::fs::remove_file(fixture.state.join("stopped")).unwrap();
}

fn ui_rv_090() {
    let mut fixture = project();
    let mut tui = offered(&mut fixture, Keyboard::Enhanced);
    focus(&mut tui);
    tui.key(ENTER);
    tui.wait_text("Code review / scope");
    tui.wait_text("< Whole project >");
    tui.wait_text("[ Start review ]");
    tui.wait_text("3 files,");
    assert_eq!(offer_state(&fixture), "accepted");
    assert_eq!((reviews(&fixture), turns(&fixture)), (0, 0));
    escape(&mut tui);
    gone(&mut tui, "Code review / scope");
    gone(&mut tui, "Review the whole project?");
    quit(tui, &mut fixture);
}

fn ui_rv_091() {
    let mut fixture = project();
    let mut tui = offered(&mut fixture, Keyboard::Degraded);
    focus(&mut tui);
    tui.key(DOWN);
    tui.wait_text("> 2. No, do not offer this again");
    tui.key(ENTER);
    gone(&mut tui, "Review the whole project?");
    assert_eq!(offer_state(&fixture), "declined");
    quit(tui, &mut fixture);
    restart(&mut fixture);
    let mut tui = fixture.foreground(120, 40, Keyboard::Degraded);
    tui.assert_active();
    tui.wait_text("TXT");
    settle(&mut tui);
    gone(&mut tui, "Review the whole project?");
    assert_eq!((reviews(&fixture), turns(&fixture)), (0, 0));
    quit(tui, &mut fixture);
}

fn ui_rv_092() {
    for keyboard in [Keyboard::Enhanced, Keyboard::Degraded] {
        let mut fixture = project();
        let mut tui = offered(&mut fixture, keyboard);
        tui.key(b"1fix the login bug");
        tui.wait_text("1fix the login bug");
        tui.key(ENTER);
        tui.wait_for("the sent message", |_| {
            fixture.sent_count("1fix the login bug") == 1
        });
        assert_eq!(offer_state(&fixture), "open");
        quit(tui, &mut fixture);
    }
}

fn ui_rv_093() {
    let mut fixture = project();
    for plain in [("NO_COLOR", "1"), ("ANTISLOP_ASCII", "1")] {
        let mut tui = fixture.foreground_with(80, 24, Keyboard::Degraded, |command| {
            command.env(plain.0, plain.1);
        });
        tui.assert_active();
        tui.wait_text("A full run");
        focus(&mut tui);
        for (columns, rows, first, second) in [
            (12, 5, "Scope", "No"),
            (120, 40, "1. Show the scope", "2. No, do not offer"),
            (80, 24, "1. Show the scope", "2. No, do not offer"),
        ] {
            tui.resize(columns, rows);
            tui.wait_text(&format!("> {first}"));
            tui.wait_text(second);
            tui.key(DOWN);
            tui.wait_text(&format!("> {second}"));
            tui.key(UP);
            tui.wait_text(&format!("> {first}"));
        }
        escape(&mut tui);
        tui.wait_text("tab offer");
        quit(tui, &mut fixture);
        restart(&mut fixture);
    }
    assert_eq!(offer_state(&fixture), "open", "Esc answered the offer");
}

fn ui_rv_094() {
    let mut fixture = project();
    let holder = fixture.client().clone().named();
    holder
        .call(&Request::Conversation(ConversationRequest::TakeControl {
            conversation: fixture.conversation.clone(),
        }))
        .unwrap();
    let mut tui = offered(&mut fixture, Keyboard::Degraded);
    tui.wait_text("observer");
    let (column, row) = tui.wait_text("2. No, do not");
    tui.click(column, row);
    tui.wait_text("> 2. No, do not");
    tui.click(column, row);
    tui.wait_text("observer: another frontend controls this conversation");
    tui.wait_text("Review the whole project?");
    assert_eq!(offer_state(&fixture), "open");
    quit(tui, &mut fixture);
}
