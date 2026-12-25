#![allow(dead_code)]

use super::{Fixture, Foreground};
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

/// Drain the PTY until the decoded frame stops changing for a quiet window.
/// The window stays shorter than the frontend's one-second elapsed-clock
/// tick, so a settled frame is observed between ticks even while the app
/// emits small cosmetic protocol bytes.
pub fn settle(tui: &mut Foreground) {
    let quiet = Duration::from_millis(400);
    let mut last_change = Instant::now();
    let mut last_text = String::new();
    tui.wait_for("frame settles", |display| {
        let now = Instant::now();
        let text = display.text();
        if text != last_text {
            last_text = text;
            last_change = now;
        }
        now.duration_since(last_change) >= quiet
    });
}

/// Press Escape and wait for the frame to settle, never batching it with the
/// next character byte.
pub fn escape(tui: &mut Foreground) {
    tui.key(ESC);
    settle(tui);
}

pub fn leave_autofocused_composer(tui: &mut Foreground) {
    tui.wait_text("TXT");
    escape(tui);
    tui.wait_text("NAV");
}

/// Wait until `needle` disappears from the decoded terminal screen.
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
