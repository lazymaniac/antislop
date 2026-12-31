//! The summary of a review of a change.

use super::{check, open, prepare_sources, restart, slash_command};
use crate::common;
use crate::support::helpers::{CTRL_R, ENTER, LEFT, escape, quit};
use crate::support::{Fixture, Foreground, Keyboard};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// What the fixture agent writes.
const SUMMARY: &str = "The change fixes nothing yet.";

const SUMMARY_CARD: &str = "Code review summary: working diff";

/// A project with uncommitted changes whose agents are played by the fixture
/// of the recheck tests, steered by the file `provider.<control>`.
fn summarising(control: &str) -> Fixture {
    let setup = |root: &Path, project: &Path| {
        prepare_sources(project);
        let agents = include_str!("../../lean_code_review/recheck/agents.py");
        common::install_probe_cli(&root.join("provider"), agents);
        fs::write(root.join(format!("provider.{control}")), "").unwrap();
    };
    Fixture::configured(setup, |_, _| {})
}

fn release(fixture: &Fixture, control: &str) {
    let file = fixture
        .project
        .with_file_name(format!("provider.{control}"));
    fs::remove_file(file).unwrap();
}

fn start_uncommitted(tui: &mut Foreground) {
    tui.key(LEFT);
    tui.wait_text("What you changed and did not commit yet.");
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
    command.stdout(fs::File::create(&printed).unwrap());
    let child = common::ChildGuard::new(command.spawn().unwrap());
    // The message is sent once chat has read what happened before.
    common::wait_until("chat sent its message", || fixture.sent_count("hello") == 1);
    (child, printed)
}

pub fn ui_rv_080() {
    let mut fixture = summarising("hold-summary");
    let mut tui = open(&mut fixture);
    start_uncommitted(&mut tui);
    let output = common::tempdir();
    let (mut chat, printed) = piped_chat(&fixture, output.path());
    release(&fixture, "hold-summary");
    common::wait_until("chat prints the summary", || {
        let text = fs::read_to_string(&printed).unwrap();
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

pub fn ui_rv_081() {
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
