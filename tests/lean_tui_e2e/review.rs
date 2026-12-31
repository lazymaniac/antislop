//! The code review screen (UI-RV), driven through a real terminal session.
//!
//! The harness does not notice one id used for two cases, so each group has
//! its own range and module:
//!
//! | ids     | module   | cases            |
//! |---------|----------|------------------|
//! | 001-019 | scope    | scope step       |
//! | 020-039 | findings | findings         |
//! | 040-059 | coverage | coverage         |
//! | 060-079 | fix      | fixes            |
//! | 080-089 | summary  | summary          |
//! | 090-099 | offer    | first-open offer |

use crate::support::helpers::{ENTER, git, gone};
use crate::support::{Fixture, Foreground, Keyboard, cases};
use antislop::lean::store::Store;
use std::fs;
use std::path::Path;
use std::time::Duration;

#[path = "review/coverage.rs"]
mod coverage;
#[path = "review/findings.rs"]
mod findings;
#[path = "review/fix.rs"]
mod fix;
#[path = "review/offer.rs"]
mod offer;
#[path = "review/scope.rs"]
mod scope;
#[path = "review/summary.rs"]
mod summary;

/// Longer than the pause the screen takes for a held key.
const RELEASED: Duration = Duration::from_millis(2300);

cases! {
    ui_rv_001_slash_command => ("UI-RV-001", "slash_command", scope::ui_rv_001);
    ui_rv_002_actions_menu => ("UI-RV-002", "actions_menu", scope::ui_rv_002);
    ui_rv_003_two_enters => ("UI-RV-003", "check_then_start", scope::ui_rv_003);
    ui_rv_004_held_enter => ("UI-RV-004", "held_enter_does_not_start", scope::ui_rv_004);
    ui_rv_005_unmatched_path => ("UI-RV-005", "reason_and_no_turn", scope::ui_rv_005);
    ui_rv_006_keys_are_text => ("UI-RV-006", "keys_are_text_and_escape_keeps_it", scope::ui_rv_006);
    ui_rv_007_new_session => ("UI-RV-007", "second_review_in_a_new_session", scope::ui_rv_007);
    ui_rv_008_small_terminal => ("UI-RV-008", "small_terminal", scope::ui_rv_008);
    ui_rv_009_keys_over_it => ("UI-RV-009", "help_actions_and_sessions_over_it", scope::ui_rv_009);
    ui_rv_010_without_git => ("UI-RV-010", "second_review_without_git", scope::ui_rv_010);
    ui_rv_011_chosen_path => ("UI-RV-011", "a_letter_opens_it_and_a_path_is_chosen", scope::ui_rv_011);
    ui_rv_020_marks_stay => ("UI-RV-020", "marks_after_restart_and_session_switch", findings::ui_rv_020);
    ui_rv_021_arriving_finding => ("UI-RV-021", "finding_arrives_above_cursor", findings::ui_rv_021);
    ui_rv_022_refused_mark => ("UI-RV-022", "refused_mark_is_undone", findings::ui_rv_022);
    ui_rv_023_small_ascii => ("UI-RV-023", "findings_small_ascii_no_color", findings::ui_rv_023);
    ui_rv_024_widened => ("UI-RV-024", "detail_is_read_after_widening", findings::ui_rv_024);
    ui_rv_025_taps => ("UI-RV-025", "findings_are_chosen_opened_and_marked_by_tap", findings::ui_rv_025);
    ui_rv_040_stop_continue => ("UI-RV-040", "stop_and_continue_a_held_command", coverage::ui_rv_040);
    ui_rv_041_restart => ("UI-RV-041", "continue_after_a_daemon_restart", coverage::ui_rv_041);
    ui_rv_042_by_file => ("UI-RV-042", "a_file_is_opened_in_the_view_by_file", coverage::ui_rv_042);
    ui_rv_060_fix => ("UI-RV-060", "two_of_three_while_an_agent_works", fix::ui_rv_060);
    ui_rv_080_summary => ("UI-RV-080", "summary_is_shown_printed_and_kept", summary::ui_rv_080);
    ui_rv_081_no_summary => ("UI-RV-081", "failed_summary_and_continue", summary::ui_rv_081);
    ui_rv_090_offer_accepted => ("UI-RV-090", "tab_then_accept_opens_the_scope", offer::ui_rv_090);
    ui_rv_091_offer_declined => ("UI-RV-091", "declined_is_not_back", offer::ui_rv_091);
    ui_rv_092_offer_and_typing => ("UI-RV-092", "typing_is_sent_not_answered", offer::ui_rv_092);
    ui_rv_093_offer_sizes => ("UI-RV-093", "small_and_plain_terminals", offer::ui_rv_093);
    ui_rv_094_offer_observer => ("UI-RV-094", "observer_cannot_answer", offer::ui_rv_094);
}

/// Commits the sources and the config, then changes one file and adds one.
fn prepare_sources(project: &Path) {
    fs::create_dir_all(project.join("src")).unwrap();
    let lib = project.join("src/lib.rs");
    fs::write(&lib, "pub fn answer() -> u8 {\n    42\n}\n").unwrap();
    git(project, &["add", "-A"]);
    let identity = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
    git(
        project,
        &[&identity[..], &["commit", "-qm", "sources"]].concat(),
    );
    fs::write(&lib, "pub fn answer() -> u8 {\n    43\n}\n").unwrap();
    fs::write(project.join("src/new.rs"), "pub fn new() {}\n").unwrap();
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
    tui.key(b"/review");
    tui.wait_text("/review");
    tui.key(ENTER);
}

/// The first Enter; waits for what the daemon found.
fn check(tui: &mut Foreground) {
    tui.key(ENTER);
    tui.wait_text("Start review");
    tui.pump_for(RELEASED);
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

/// A frontend started by the user clears the mark the shutdown left; the
/// harness starts the daemon itself, so it has to be cleared here.
fn restart(fixture: &mut Fixture) {
    fixture.restart_daemon();
    fs::remove_file(fixture.state.join("stopped")).unwrap();
}
