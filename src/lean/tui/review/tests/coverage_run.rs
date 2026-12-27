//! Stopping and continuing a review from the screen.

use super::coverage::{coverage, covered};
use super::findings::press;
use super::*;
use crossterm::event::{KeyEvent, KeyModifiers};
use std::time::Instant;

fn chord(screen: &mut ReviewScreen, letter: char) -> Act {
    let key = KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL);
    screen.key(key, Instant::now(), false)
}

#[test]
fn a_stop_or_continue_is_not_sent_twice_and_a_failure_is_shown_raw() {
    let mut screen = coverage(covered("running", 1));
    assert_eq!(chord(&mut screen, 'x'), Act::Stop);
    assert_eq!(chord(&mut screen, 'x'), Act::None);
    assert_eq!(chord(&mut screen, 'r'), Act::None);
    let refused = "the session is paused and also holds unanswered messages";
    let act = screen.apply(Reply::Controlled(Err(refused.into())));
    assert_eq!((act, screen.hint.as_deref()), (Act::None, Some(refused)));
    assert_eq!(chord(&mut screen, 'r'), Act::Continue);
    assert_eq!(screen.apply(Reply::Controlled(Ok(()))), Act::Read);
    // On every tab of the review, but not on the scope step.
    press(&mut screen, KeyCode::Char('1'));
    assert_eq!(chord(&mut screen, 'x'), Act::Stop);
    screen.apply(Reply::Controlled(Ok(())));
    screen.renewing = true;
    assert_eq!(chord(&mut screen, 'x'), Act::None);
}

#[test]
fn control_keys_in_the_state_menu_leave_the_filter() {
    let mut screen = coverage(covered("complete", 1));
    press(&mut screen, KeyCode::Char('f'));
    press(&mut screen, KeyCode::Char(' '));
    assert_eq!(chord(&mut screen, 'r'), Act::None);
    assert!(!screen.coverage.filter.is_empty() && screen.coverage.menu.is_some());
}

#[test]
fn an_observer_can_neither_stop_nor_continue() {
    let mut screen = coverage(covered("running", 1));
    screen.observer = true;
    for key in ['x', 'r'] {
        assert_eq!(chord(&mut screen, key), Act::None);
        assert!(screen.hint.as_deref().unwrap().contains("observer"));
    }
    assert!(!screen.controlling);
}

#[test]
fn continue_is_offered_only_when_something_is_missing_and_nothing_runs() {
    for (state, missing, paused, offered) in [
        ("running", 1, false, false),
        ("running", 1, true, true),
        ("stopped", 1, false, true),
        ("interrupted", 1, true, true),
        // A finished review with a command that could not run.
        ("complete", 1, false, true),
        ("complete", 0, false, false),
    ] {
        let review = covered(state, missing);
        assert_eq!(review.can_continue(paused), offered, "{state} {missing}");
    }
}
