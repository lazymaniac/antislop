//! The offer to review a project when it is first opened.

use super::{project, restart, reviews, turns};
use crate::support::helpers::{DOWN, ENTER, TAB, UP, escape, gone, quit, settle};
use crate::support::{Fixture, Foreground, Keyboard};
use antislop::lean::daemon::{ConversationRequest, Request};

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

pub fn ui_rv_090() {
    let mut fixture = project();
    let mut tui = offered(&mut fixture, Keyboard::Enhanced);
    focus(&mut tui);
    tui.key(ENTER);
    tui.wait_text("Code review / scope");
    tui.wait_text("Every file of the project.");
    tui.wait_text("Start review");
    tui.wait_text("3 files");
    assert_eq!(offer_state(&fixture), "accepted");
    assert_eq!((reviews(&fixture), turns(&fixture)), (0, 0));
    escape(&mut tui);
    gone(&mut tui, "Code review / scope");
    gone(&mut tui, "Review the whole project?");
    quit(tui, &mut fixture);
}

pub fn ui_rv_091() {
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

pub fn ui_rv_092() {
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

pub fn ui_rv_093() {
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

pub fn ui_rv_094() {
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
