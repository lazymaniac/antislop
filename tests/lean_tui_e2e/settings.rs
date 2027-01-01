//! The settings panel (UI-CF-001..007), as somebody at a terminal or a phone
//! uses it: what it shows, and what is in the files afterwards.

use crate::support::helpers::{
    BACKSPACE, DOWN, ENTER, escape, git, gone, leave_autofocused_composer, quit, settle,
};
use crate::support::providers::{DiscoveryMode, install_discovery_provider};
use crate::support::{Fixture, Foreground, Keyboard, cases};
use std::fs;
use std::path::Path;
use std::time::Duration;

const HOME: &[u8] = b"\x1b[H";
const END: &[u8] = b"\x1b[F";

cases! {
    ui_cf_001_a_change_is_saved_at_once => ("UI-CF-001", "tabs_scopes_and_files", ui_cf_001);
    ui_cf_002_a_profile_and_a_check_for_one_agent => ("UI-CF-002", "new_profile_and_check", ui_cf_002);
    ui_cf_003_models_of_a_program => ("UI-CF-003", "asked_chosen_and_typed", ui_cf_003);
    ui_cf_004_refused_text_and_changes_from_outside => ("UI-CF-004", "refusal_and_other_writer", ui_cf_004);
    ui_cf_005_taps_on_a_phone => ("UI-CF-005", "narrow_screens_by_touch", ui_cf_005);
    ui_cf_006_the_first_start => ("UI-CF-006", "found_and_missing_programs", ui_cf_006);
    ui_cf_007_an_agent_of_the_users_own => ("UI-CF-007", "made_chosen_and_deleted", ui_cf_007);
    ui_cf_008_a_command_for_the_end_of_a_plan => ("UI-CF-008", "chosen_by_taps_on_a_phone", ui_cf_008);
}

/// The panel, opened at this size.
fn panel(fixture: &mut Fixture, (columns, rows): (u16, u16)) -> Foreground {
    let mut tui = fixture.foreground(columns, rows, Keyboard::Enhanced);
    leave_autofocused_composer(&mut tui);
    tui.key(b"C");
    tui.wait_text("1 Programs");
    tui
}

/// Moves the cursor to the row that shows `text`.
fn on(tui: &mut Foreground, text: &str) {
    tui.key(HOME);
    for _ in 0..80 {
        settle(tui);
        let shown = tui.display.text();
        let current = shown.lines().find(|line| line.starts_with('▸'));
        if current.is_some_and(|line| line.contains(text)) {
            return;
        }
        tui.key(DOWN);
    }
    panic!("no row {text:?} in\n{}", tui.display.text());
}

fn open(tui: &mut Foreground, row: &str) {
    on(tui, row);
    tui.key(ENTER);
    settle(tui);
}

/// Waits until the file at `path` holds `text`, or no longer does.
fn wait_for_file(path: &Path, text: &str, held: bool) {
    let what = format!("{text:?} in {}: {held} expected", path.display());
    crate::common::wait_until(&what, || {
        fs::read_to_string(path).unwrap_or_default().contains(text) == held
    });
}

fn tap(tui: &mut Foreground, text: &str) {
    let (x, y) = tui.wait_text(text);
    tui.click(x, y);
    settle(tui);
}

fn ui_cf_001() {
    let mut fixture = Fixture::new(|_, _| {});
    let (shared, here) = (fixture.settings(), fixture.state.join("settings.toml"));
    let mut tui = panel(&mut fixture, (100, 30));
    tui.key(b"3");
    tui.wait_text("Talks to you and leads the others.");
    tui.key(b"5");
    tui.wait_text("Lines in a function");

    // What a project asks for is its own to begin with.
    tui.key(END);
    tui.wait_text("▸ [ ] One agent at a time");
    tui.key(b" ");
    tui.wait_text("▸ [x] One agent at a time");
    tui.wait_text("only here");
    wait_for_file(&here, "single_agent = true", true);
    assert!(
        fs::read_to_string(&shared)
            .unwrap()
            .contains("single_agent = false")
    );
    tui.key(b"x");
    gone(&mut tui, "only here");
    wait_for_file(&here, "single_agent", false);

    tui.key(b"o");
    tui.wait_text("(x) all projects");
    tui.key(b" ");
    wait_for_file(&shared, "single_agent = true", true);
    escape(&mut tui);
    gone(&mut tui, "5 Project");
    assert_eq!(git(&fixture.project, &["status", "--porcelain"]), "");
    quit(tui, &mut fixture);
}

fn ui_cf_002() {
    let mut fixture = Fixture::new(|_, _| {});
    let here = fixture.state.join("settings.toml");
    let shared = fixture.settings();
    let mut tui = panel(&mut fixture, (80, 24));
    tui.key(b"2");
    on(&mut tui, "agent");
    tui.key(b"n");
    tui.wait_text("Name of the new profile");
    tui.key(b"fast\r");
    tui.wait_text("Settings / fast");
    open(&mut tui, "Effort");
    open(&mut tui, "low");
    wait_for_file(&shared, "effort = \"low\"", true);

    // Only the workers of this project get it.
    tui.key(b"3o");
    open(&mut tui, "Workers");
    open(&mut tui, "Profile");
    open(&mut tui, "fast");
    tui.wait_text("only here");
    wait_for_file(&here, "executor = \"fast\"", true);
    tui.key(b"2");
    on(&mut tui, "fast");
    tui.key(b"x");
    tui.wait_text("fast is in use by Workers.");

    // And a check that is theirs alone.
    tui.key(b"3");
    open(&mut tui, "Workers");
    tui.key(b"n");
    tui.wait_text("What must not be there?");
    tui.key(b"Money is a float.\r");
    tui.wait_text("How does a reviewer find it?");
    tui.key(b"Look at every sum.\r");
    wait_for_file(&here, "Look at every sum.", true);
    wait_for_file(&here, "R5000 = true", true);
    on(&mut tui, "Money is a float.");
    tui.key(b" ");
    wait_for_file(&here, "R5000 = false", true);
    quit(tui, &mut fixture);
}

fn ui_cf_003() {
    let mut fixture = Fixture::new(|_, _| {});
    let root = fixture.project.parent().unwrap().to_path_buf();
    let slow = Duration::from_secs(2);
    let models = vec!["model-alpha".into(), "model-beta".into()];
    install_discovery_provider(&root, DiscoveryMode::SlowSuccess(slow, models));
    fs::copy(root.join("discovery-provider"), root.join("codex")).unwrap();
    let mut tui = panel(&mut fixture, (100, 30));
    tui.key(b"2");
    open(&mut tui, "agent");
    open(&mut tui, "Model");
    tui.wait_text("The program is being asked for its models.");
    tui.wait_text("model-beta");
    open(&mut tui, "model-beta");
    tui.wait_text("Settings / agent");
    wait_for_file(&fixture.settings(), "model = \"model-beta\"", true);

    // A program that cannot tell its models leaves the name to the user.
    let failure = DiscoveryMode::Failure("not signed in".into());
    install_discovery_provider(&root, failure);
    open(&mut tui, "Command");
    tui.wait_text("Command that starts agent");
    let failing = root.join("discovery-provider");
    tui.key(format!("{}\r", failing.display()).as_bytes());
    settle(&mut tui);
    open(&mut tui, "Model");
    on(&mut tui, "another one");
    tui.key(ENTER);
    tui.wait_text("As the program expects it.");
    tui.key(&BACKSPACE.repeat("model-beta".len()));
    tui.key(b"model-gamma\r");
    wait_for_file(&fixture.settings(), "model = \"model-gamma\"", true);
    tui.wait_text("Settings / agent");
    quit(tui, &mut fixture);
}

fn ui_cf_004() {
    let mut fixture = Fixture::new(|_, _| {});
    let shared = fixture.settings();
    let mut tui = panel(&mut fixture, (80, 24));
    tui.key(b"2");
    on(&mut tui, "agent");
    tui.key(b"nagent\r");
    tui.wait_text("There is a profile agent already.");
    tui.key(b"2\r");
    tui.wait_text("Settings / agent2");

    // A text that the daemon refuses stays there too.
    tui.key(b"5");
    open(&mut tui, "Lines in a function");
    tui.key(BACKSPACE);
    tui.key(BACKSPACE);
    tui.key(b"0\r");
    settle(&mut tui);
    tui.wait_text("The largest number that is fine");
    escape(&mut tui);
    gone(&mut tui, "The largest number that is fine");

    // Another antislop changes the shared file: neither change is lost.
    let other = fs::read_to_string(&shared).unwrap();
    let other = other.replace("local_commits = true", "local_commits = false");
    fs::write(&shared, other).unwrap();
    tui.key(b"o");
    tui.wait_text("(x) all projects");
    on(&mut tui, "One agent at a time");
    tui.key(b" ");
    wait_for_file(&shared, "single_agent = true", true);
    wait_for_file(&shared, "local_commits = false", true);
    tui.wait_text("[ ] Commit accepted work");
    quit(tui, &mut fixture);
}

fn ui_cf_005() {
    let mut fixture = Fixture::new(|_, _| {});
    let shared = fixture.settings();
    let mut tui = fixture.foreground(40, 24, Keyboard::Degraded);
    leave_autofocused_composer(&mut tui);
    tui.key(b"C");
    tui.wait_text("1 Programs");
    tap(&mut tui, " 3 ");
    tui.wait_text("3 Agents");
    tap(&mut tui, "Workers");
    tui.wait_text("▸ Workers");
    tap(&mut tui, "Workers");
    tui.wait_text("Settings / Workers");
    tap(&mut tui, "[x]");
    wait_for_file(&shared, "[checks.implementation]", true);
    tui.wait_text("[ ]");
    tap(&mut tui, "← Agents");
    tui.wait_text("3 Agents");

    // The smallest screen still shows the row and the way out.
    tui.resize(12, 5);
    settle(&mut tui);
    tui.key(DOWN);
    tui.wait_text("▸ ");
    tui.resize(40, 24);
    tui.wait_text("3 Agents");
    tap(&mut tui, "esc close");
    gone(&mut tui, "3 Agents");
    quit(tui, &mut fixture);
}

fn ui_cf_006() {
    let missing = |provider: &str, command: &str| {
        format!("[providers.{provider}]\ncommand = [{command:?}]\n")
    };
    let others = ["agy", "claude", "gemini", "opencode", "pi"];
    let others = others.map(|provider| missing(provider, "antislop-no-such-cli"));
    let nothing = others.concat() + &missing("codex", "antislop-no-such-cli");
    let mut fixture = Fixture::with_config(nothing);
    let mut tui = fixture.foreground(80, 24, Keyboard::Enhanced);
    tui.wait_text("No agent CLI was found on this computer.");
    tui.wait_text("not installed");
    quit(tui, &mut fixture);

    let mut fixture = Fixture::with_config(others.concat() + &missing("codex", "codex"));
    let mut tui = fixture.foreground(80, 24, Keyboard::Enhanced);
    tui.wait_text("Welcome. codex does all the work for now.");
    wait_for_file(&fixture.settings(), "profile = \"codex\"", true);
    escape(&mut tui);
    gone(&mut tui, "Welcome.");
    tui.wait_text("TXT");
    quit(tui, &mut fixture);
}

fn ui_cf_008() {
    let mut fixture = Fixture::new(|_, _| {});
    let here = fixture.state.join("settings.toml");
    let mut tui = panel(&mut fixture, (44, 30));
    tui.key(b"5n");
    tui.wait_text("Command that has to pass");
    tui.key(b"make test\r");
    wait_for_file(&here, "run = \"make test\"", true);
    tui.wait_text("after every task");

    // The first tap selects a row, the second one is Enter.
    on(&mut tui, "make test");
    tap(&mut tui, "make test");
    tui.wait_text("When it runs");
    tap(&mut tui, "once at the end");
    tap(&mut tui, "once at the end");
    wait_for_file(&here, "when = \"plan_end\"", true);
    gone(&mut tui, "When it runs");
    tui.wait_text("once at the end");
    quit(tui, &mut fixture);
}

fn ui_cf_007() {
    let mut fixture = Fixture::new(|_, _| {});
    let shared = fixture.settings();
    let mut tui = panel(&mut fixture, (100, 30));
    tui.key(b"3n");
    tui.wait_text("Name of the new agent");
    tui.key(b"testing\r");
    tui.wait_text("testing");
    tui.key(&BACKSPACE.repeat("testing".len()));
    tui.key(b"Clear words\r");
    tui.wait_text("What does Clear words do?");
    tui.key(b"Reads every text.\r");
    tui.wait_text("Settings / Clear words");
    wait_for_file(&shared, "task = \"Reads every text.\"", true);

    // Its first check is one that the workers have.
    tui.key(b"a");
    tui.wait_text("Checks for Clear words");
    tui.key(b"/credentials\r");
    settle(&mut tui);
    tui.key(b" ");
    wait_for_file(&shared, "[checks.\"Clear words\"]", true);
    for _ in 0..4 {
        escape(&mut tui);
    }
    gone(&mut tui, "3 Agents");

    tui.key(b"M");
    tui.wait_text("[ ] Clear words");
    tui.key(END);
    tui.wait_text("Reads every text.");
    tui.key(b" ");
    tui.wait_text("[x] Clear words");
    escape(&mut tui);
    gone(&mut tui, "[x] Clear words");

    // What the settings said about it goes too.
    tui.key(b"C");
    tui.wait_text("1 Programs");
    tui.key(b"3");
    on(&mut tui, "Clear words");
    tui.key(b"x");
    tui.wait_text("Press x again to delete: Clear words");
    tui.key(b"x");
    wait_for_file(&shared, "Clear words", false);
    quit(tui, &mut fixture);
}
