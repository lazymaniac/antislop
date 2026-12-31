//! What keys and replies change, without an app around them.

use super::findings::press;
use super::*;
use crate::lean::code_review::{CHECK_SCOPE_AGAIN, Choices, Scope};
use crate::lean::tui::review::{Failure, Hit, Kind, Tab};
use crossterm::event::{KeyEvent, KeyEventKind, KeyModifiers};
use std::time::{Duration, Instant};

const LATER: Duration = Duration::from_secs(5);

fn enter(screen: &mut ReviewScreen, at: Instant) -> Act {
    screen.key(key_press(KeyCode::Enter), at, false)
}

fn holding(held: Held) -> ReviewScreen {
    ReviewScreen {
        held,
        ..Default::default()
    }
}

fn checked() -> (ReviewScreen, Instant) {
    let mut screen = holding(Held::Nothing);
    let start = Instant::now();
    let Act::Check { request, scope, .. } = enter(&mut screen, start) else {
        panic!("the first Enter did not check");
    };
    assert_eq!(scope, Scope::Project);
    let result = Ok(preview());
    screen.apply(Reply::Checked { request, result });
    (screen, start)
}

#[test]
fn the_second_enter_starts_what_the_first_one_checked() {
    let (mut screen, start) = checked();
    let commit = "4f1c2ab0000000".to_owned();
    let scope = Scope::Project;
    let started = Act::Start {
        choices: Choices::for_scope(&scope),
        scope,
        commit,
    };
    assert_eq!(enter(&mut screen, start + LATER), started);
    assert!(matches!(screen.check, ScopeCheck::Starting(_)));
    assert_eq!(enter(&mut screen, start + LATER * 2), Act::None);
}

#[test]
fn a_held_enter_does_not_start() {
    let (mut screen, start) = checked();
    let repeats = (0..100).map(|number| start + Duration::from_millis(1800 + 40 * number));
    for at in repeats {
        assert_eq!(enter(&mut screen, at), Act::None);
    }
    let repeat = KeyEvent::new_with_kind(KeyCode::Enter, KeyModifiers::NONE, KeyEventKind::Repeat);
    assert_eq!(screen.key(repeat, start + LATER * 3, false), Act::None);
    assert!(matches!(screen.check, ScopeCheck::Checked(_)));
}

#[test]
fn editing_makes_the_check_outdated_and_moving_does_not() {
    let (mut screen, _) = checked();
    press(&mut screen, KeyCode::Down);
    press(&mut screen, KeyCode::Up);
    assert!(matches!(screen.check, ScopeCheck::Checked(_)));
    press(&mut screen, KeyCode::Right);
    assert_eq!(screen.check, ScopeCheck::Unchecked);
    assert_eq!(screen.form.kind, Kind::Path);
}

#[test]
fn a_reply_to_an_outdated_check_is_dropped() {
    let mut screen = holding(Held::Nothing);
    let Act::Check { request, .. } = enter(&mut screen, Instant::now()) else {
        panic!("no check");
    };
    press(&mut screen, KeyCode::Right);
    let result = Ok(preview());
    screen.apply(Reply::Checked { request, result });
    assert_eq!(screen.check, ScopeCheck::Unchecked);
}

#[test]
fn check_the_scope_again_checks_and_waits_for_a_new_enter() {
    let (mut screen, start) = checked();
    enter(&mut screen, start + LATER);
    let failure = Failure::refused(CHECK_SCOPE_AGAIN.into());
    let act = screen.apply(Reply::Started(Err(failure)));
    assert!(matches!(act, Act::Check { .. }), "{act:?}");
    assert!(matches!(screen.check, ScopeCheck::Checking(_)));
}

#[test]
fn a_lost_start_reply_reads_the_session_again() {
    let (mut screen, start) = checked();
    enter(&mut screen, start + LATER);
    let failure = Failure {
        reason: "connection lost".into(),
        uncertain: true,
    };
    assert_eq!(screen.apply(Reply::Started(Err(failure))), Act::Read);
}

#[test]
fn every_kind_builds_its_scope() {
    let mut screen = holding(Held::Nothing);
    let mut scopes = Vec::new();
    for _ in 0..6 {
        press(&mut screen, KeyCode::Tab);
        for character in screen.form.focus.map_or("", |_| "a").chars() {
            press(&mut screen, KeyCode::Char(character));
        }
        scopes.push(screen.form.scope());
        press(&mut screen, KeyCode::BackTab);
        screen.form.focus = None;
        press(&mut screen, KeyCode::Right);
    }
    let range = Scope::Range {
        from: "a".into(),
        to: String::new(),
    };
    let expected = [
        Scope::Project,
        Scope::Paths(vec!["a".into()]),
        Scope::Symbol("a".into()),
        Scope::Commit("a".into()),
        range,
        Scope::WorkingDiff,
    ];
    assert_eq!(scopes, expected);
    assert_eq!(screen.form.text(Field::To).text, "");
}

#[test]
fn n_is_refused_only_while_the_review_runs() {
    for (state, paused, opens) in [
        ("running", false, false),
        ("running", true, true),
        ("stopped", false, true),
        ("complete", false, true),
    ] {
        let mut screen = holding(Held::Review(Box::new(review_info(state, 0))));
        let key = key_press(KeyCode::Char('n'));
        screen.key(key, Instant::now(), paused);
        assert_eq!(screen.on_scope_step(), opens, "{state} paused={paused}");
        assert_eq!(screen.hint.is_none(), opens, "{state} paused={paused}");
    }
}

#[test]
fn escape_goes_back_from_a_new_scope_and_then_hides() {
    let mut screen = holding(Held::Review(Box::new(review_info("complete", 0))));
    screen.visible = true;
    press(&mut screen, KeyCode::Char('3'));
    press(&mut screen, KeyCode::Char('n'));
    press(&mut screen, KeyCode::Esc);
    assert!(screen.visible && !screen.on_scope_step());
    assert_eq!(screen.tab, Tab::Fix);
    press(&mut screen, KeyCode::Esc);
    assert!(!screen.visible);
}

#[test]
fn escape_keeps_the_step_while_a_start_is_in_flight() {
    let mut screen = holding(Held::Review(Box::new(review_info("complete", 0))));
    screen.visible = true;
    press(&mut screen, KeyCode::Char('n'));
    let start = Instant::now();
    let Act::Check { request, .. } = enter(&mut screen, start) else {
        panic!("no check");
    };
    let result = Ok(preview());
    screen.apply(Reply::Checked { request, result });
    let act = enter(&mut screen, start + LATER);
    assert!(matches!(act, Act::Start { .. }), "{act:?}");
    press(&mut screen, KeyCode::Esc);
    assert!(!screen.visible && screen.on_scope_step());
    press(&mut screen, KeyCode::Char('n'));
    assert_eq!(enter(&mut screen, start + LATER * 2), Act::None);
    assert!(matches!(screen.check, ScopeCheck::Starting(_)));
}

#[test]
fn a_review_read_before_the_start_answers_refuses_n() {
    let (mut screen, start) = checked();
    enter(&mut screen, start + LATER);
    let request = screen.next_read();
    let result = Ok(Some(review_info("complete", 0)));
    screen.apply(Reply::Read { request, result });
    press(&mut screen, KeyCode::Char('n'));
    assert!(screen.hint.is_some());
    assert!(matches!(screen.check, ScopeCheck::Starting(_)));
    screen.click(Hit::Tab(Tab::Coverage));
    assert_eq!(screen.tab, Tab::Coverage);
}

#[test]
fn marked_is_unknown_until_the_session_is_read() {
    let mut screen = ReviewScreen::default();
    assert_eq!(screen.marked(), None);
    let request = screen.next_read();
    let result = Ok(Some(review_info("complete", 7)));
    screen.apply(Reply::Read { request, result });
    assert_eq!(screen.marked(), Some(7));
    let older = Ok(None);
    screen.apply(Reply::Read {
        request,
        result: older,
    });
    assert_eq!(screen.marked(), Some(7));
}

#[test]
fn a_started_review_that_cannot_be_read_says_why() {
    let (mut screen, start) = checked();
    enter(&mut screen, start + LATER);
    screen.started(Err("daemon is gone".into()));
    let request = screen.next_read();
    let result = Err("still gone".to_owned());
    screen.apply(Reply::Read { request, result });
    let Held::StartedUnread(reason) = &screen.held else {
        panic!("{:?}", screen.held);
    };
    assert!(reason.contains("review started"), "{reason}");
    assert!(reason.contains("daemon is gone"), "{reason}");
    let request = screen.next_read();
    let result = Ok(Some(review_info("running", 0)));
    screen.apply(Reply::Read { request, result });
    assert!(!screen.on_scope_step());
}
