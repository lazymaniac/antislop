#![allow(dead_code)]

use super::{Fixture, Foreground};
use antislop::lean::store::{Store, Task};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

// Common wire key sequences for driving the foreground PTY.
pub const ESC: &[u8] = b"\x1b";
pub const ENTER: &[u8] = b"\r";
pub const TAB: &[u8] = b"\t";
pub const BACKSPACE: &[u8] = b"\x7f";
pub const UP: &[u8] = b"\x1b[A";
pub const DOWN: &[u8] = b"\x1b[B";
pub const RIGHT: &[u8] = b"\x1b[C";
pub const LEFT: &[u8] = b"\x1b[D";
pub const PAGE_UP: &[u8] = b"\x1b[5~";
pub const PAGE_DOWN: &[u8] = b"\x1b[6~";

pub const CTRL_C: &[u8] = b"\x03";
pub const CTRL_O: &[u8] = b"\x0f";
pub const CTRL_R: &[u8] = b"\x12";
pub const CTRL_S: &[u8] = b"\x13";
pub const CTRL_T: &[u8] = b"\x14";
pub const CTRL_W: &[u8] = b"\x17";
pub const CTRL_Y: &[u8] = b"\x19";
pub const CTRL_ENTER: &[u8] = b"\x1b[13;5u";
pub const ALT_ENTER: &[u8] = b"\x1b\r";
pub const ALT_BACKSPACE: &[u8] = b"\x1b\x7f";
pub const QUIT: &[u8] = CTRL_C;

pub fn propose_task(store: &Store, conversation: &str, document: &str, spec: Value) {
    let tasks = store
        .add_plan(conversation, std::slice::from_ref(&spec))
        .unwrap();
    let plan = &tasks[0].plan_id;
    store
        .append_event(
            conversation,
            None,
            Some(plan),
            "plan_proposed",
            &json!({"plan":plan,"document":document,"tasks":[spec]}),
        )
        .unwrap();
}

pub fn seed_reviewed_plan(
    store: &Store,
    conversation: &str,
    scope: &str,
    document: &str,
    specs: &[Value],
) -> (String, Vec<Task>) {
    let run = store.create_scope(conversation, scope).unwrap();
    let tasks = store.add_plan(conversation, specs).unwrap();
    let plan = tasks[0].plan_id.clone();
    store.bind_plan_scope(conversation, &plan, &run.id).unwrap();
    store
        .append_event(
            conversation,
            None,
            Some(&plan),
            "plan_proposed",
            &json!({"plan":plan,"document":document,"tasks":specs,"review":{"approved":true}}),
        )
        .unwrap();
    (plan, tasks)
}

/// Drain the PTY until the decoded frame stops changing for a quiet window.
/// The window stays shorter than the frontend's one-second elapsed-clock
/// tick, so a settled frame is observed between ticks even while the app
/// emits small cosmetic protocol bytes.
pub fn settle(tui: &mut Foreground) {
    tui.settle();
}

/// Press Escape and wait for the frame to settle, never batching it with the
/// next character byte.
pub fn escape(tui: &mut Foreground) {
    tui.key(ESC);
    settle(tui);
}

/// Select the orchestrator at the top of the graph. The graph goes to whoever
/// works on its own; once a card is selected here, it stays there.
pub fn select_orchestrator(tui: &mut Foreground) {
    for _ in 0..3 {
        tui.key(PAGE_UP);
    }
    settle(tui);
    let (x, y) = tui.wait_text("Orchestration");
    tui.click(x, y);
    settle(tui);
}

/// Press `key` until `expected` appears, again each time the frontend answers
/// `refused` because the session's data has not arrived yet.
pub fn press_until(tui: &mut Foreground, key: &[u8], expected: &str, refused: &str) {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        tui.key(key);
        // The refusal is a notice that can go before it is seen, and a refresh
        // can undo the step: without either answer the key is pressed again.
        let answer = Instant::now() + Duration::from_secs(5);
        while Instant::now() < answer
            && tui.display.find(expected).is_none()
            && tui.display.find(refused).is_none()
        {
            tui.pump_for(Duration::from_millis(50));
        }
        settle(tui);
        if tui.display.find(expected).is_some() {
            return;
        }
        assert!(Instant::now() < deadline, "still refused: {refused}");
    }
}

/// Wait until the interactive provider has read `count` submitted prompts.
/// Input typed before that can reach the CLI ahead of raw mode, or share one
/// read with the prompt, and is then not echoed.
pub fn wait_for_submits(tui: &mut Foreground, state: &Path, count: usize) {
    let log = state.parent().unwrap().join("pty-events.log");
    tui.wait_for(&format!("{count} prompts read by the provider"), |_| {
        std::fs::read_to_string(&log)
            .is_ok_and(|log| log.lines().filter(|line| *line == "SUBMIT").count() >= count)
    });
}

pub fn leave_autofocused_composer(tui: &mut Foreground) {
    tui.wait_text("TXT");
    escape(tui);
    tui.wait_text("NAV");
}

/// Wait until `needle` disappears from the decoded terminal screen.
/// Runs the action of the command palette that `words` name.
pub fn run_action(tui: &mut Foreground, words: &str) {
    tui.key(b":");
    tui.wait_text("Actions");
    tui.key(words.as_bytes());
    tui.key(ENTER);
}

pub fn gone(tui: &mut Foreground, needle: &str) {
    tui.wait_for(&format!("{needle} gone"), |display| {
        display.find(needle).is_none()
    });
}

/// Quit the foreground TUI with Ctrl+C, assert terminal restoration, and stop
/// the owned fixture cleanly.
pub fn quit(mut tui: Foreground, fixture: &mut Fixture) {
    tui.key(QUIT);
    tui.assert_restored();
    drop(tui);
    fixture.stop();
}

/// Run git in `project`, assert that it succeeds and return what it printed.
pub fn git(project: &Path, args: &[&str]) -> String {
    String::from_utf8_lossy(&crate::common::git_output(project, args))
        .trim()
        .to_owned()
}

/// Open a writable SQLite connection with a 5-second busy timeout.
pub fn open_writable(db: &Path) -> rusqlite::Connection {
    let connection = rusqlite::Connection::open(db).unwrap();
    connection.busy_timeout(Duration::from_secs(5)).unwrap();
    connection
}

pub fn wait_for_prompt_read(tui: &mut Foreground, log: &Path, request: &str) {
    tui.wait_for(&format!("provider read {request:?}"), |_| {
        fs::read_to_string(log).is_ok_and(|log| {
            log.lines()
                .any(|line| line.starts_with("PASTE:") && line.contains(request))
        })
    });
}
