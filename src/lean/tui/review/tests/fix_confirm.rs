//! Confirming a fix: the token, the rigor and who may.

use super::coverage_drawn::{app, drawn};
use super::findings::{letter, listing, page, press};
use super::fix::{SCREEN, answer, assert_in_order, go_to, previewed, ready, row, sent};
use super::rendering::lines;
use super::*;
use crate::lean::code_review::Outcome;
use crate::lean::tasks::Team;
use crate::lean::tui::review::{Confirm, Failure, FixCheck, FixReply};
use crate::lean::tui::tests::{key_press, send_mouse};
use crossterm::event::{MouseButton, MouseEventKind};
use unicode_width::UnicodeWidthStr;

#[test]
fn enter_confirms_once_and_a_refused_token_loads_the_preview_again() {
    let mut screen = ready(2);
    let token = "t1".to_string();
    let team = Team::SmallChange;
    assert_eq!(press(&mut screen, KeyCode::Enter), Act::Fix { token, team });
    assert_eq!(press(&mut screen, KeyCode::Enter), Act::None);
    let reason = "the findings changed; preview again".to_string();
    let refused = Reply::Fix(FixReply::Started(Err(Failure::refused(reason))));
    assert_eq!(screen.apply(refused), Act::None);
    answer(
        &mut screen,
        previewed(&[(1, "ready"), (2, "ready")], 2, "t2"),
    );
    let text = drawn(&mut app(screen.clone()), SCREEN);
    assert_in_order(
        &text,
        &["✗ the findings changed; preview again", "[ Create fix"],
    );
    let token = "t2".to_string();
    assert_eq!(press(&mut screen, KeyCode::Enter), Act::Fix { token, team });
}

#[test]
fn a_started_fix_reads_the_review_and_cannot_be_confirmed_twice() {
    let mut screen = ready(1);
    press(&mut screen, KeyCode::Enter);
    let started = Reply::Fix(FixReply::Started(Ok("fix-1".into())));
    assert_eq!(screen.apply(started), Act::Read);
    assert_eq!(press(&mut screen, KeyCode::Enter), Act::None);
}

#[test]
fn a_late_start_reply_leaves_a_confirmed_fix_and_the_scroll() {
    // As when a progress event showed the review before its start replied.
    let mut screen = ready(1);
    press(&mut screen, KeyCode::Enter);
    screen.scroll = 3;

    screen.started(Ok(Some(review_info("running", 1))));
    assert!(matches!(screen.fix.confirm, Confirm::Sending(_)));
    assert_eq!(screen.scroll, 3);
}

#[test]
fn where_fixing_is_unavailable_the_reason_stands_instead_of_the_button() {
    let mut screen = listing(vec![row(1, "src/a.rs", true)]);
    letter(&mut screen, '3');
    let blocked = "fixing needs a Git repository".to_string();
    answer(&mut screen, FixCheck::Blocked { blocked });
    let text = drawn(&mut app(screen.clone()), SCREEN);
    assert_in_order(&text, &["1 marked", "src/a.rs:1", "fixing needs a Git"]);
    assert!(!text.contains("Create fix plan"), "{text}");
    assert_eq!(press(&mut screen, KeyCode::Enter), Act::None);
}

#[test]
fn an_observer_cannot_confirm() {
    let mut screen = ready(1);
    screen.observer = true;
    assert_eq!(press(&mut screen, KeyCode::Enter), Act::None);
    let text = drawn(&mut app(screen), SCREEN);
    assert!(
        text.contains("An observer cannot create a fix plan."),
        "{text}"
    );
}

#[test]
fn t_turns_only_the_rigor_that_is_sent_with_the_confirmation() {
    let mut screen = ready(1);
    let turns = [
        Team::Refactoring,
        Team::SecurityFix,
        Team::Feature,
        Team::NoQualityGates,
        Team::SmallChange,
        Team::Refactoring,
    ];
    for team in turns {
        assert_eq!(letter(&mut screen, 't'), Act::None);
        assert_eq!(screen.rigor(), Some(team));
    }
    let text = drawn(&mut app(screen.clone()), SCREEN);
    assert!(text.contains("recommended small-change: 3 files"), "{text}");
    let token = "t1".to_string();
    let team = Team::Refactoring;
    assert_eq!(press(&mut screen, KeyCode::Enter), Act::Fix { token, team });
}

#[test]
fn from_fifty_findings_smaller_batches_are_suggested_and_still_allowed() {
    for (count, suggested) in [(49, false), (50, true)] {
        let mut screen = ready(count);
        let text = drawn(&mut app(screen.clone()), SCREEN);
        assert!(text.contains(&format!("for {count} findings ]")), "{text}");
        assert_eq!(text.contains("smaller batches"), suggested, "{text}");
        assert!(matches!(
            press(&mut screen, KeyCode::Enter),
            Act::Fix { .. }
        ));
    }
}

#[test]
fn the_rigor_of_the_session_stays_as_it_was() {
    let mut app = app(ready(1));
    let before = app.view.active_rigor();
    app.key(key_press(KeyCode::Char('t')));
    assert_eq!(app.view.active_rigor(), before);
    assert_eq!(screen(&mut app).rigor(), Some(Team::Refactoring));
}

#[test]
fn a_long_selection_keeps_its_counts_and_rigor_above_the_button() {
    let text = drawn(&mut app(ready(40)), (80, 24));
    assert_in_order(
        &text,
        &["40 marked", "Rigor", "[ Create fix plan for 40 findings ]"],
    );
}

const LOST: &str = "the connection was lost";

/// Confirmed, and the reply was lost.
fn unanswered(count: u32) -> ReviewScreen {
    let mut screen = ready(count);
    press(&mut screen, KeyCode::Enter);
    let lost = Failure {
        reason: LOST.into(),
        uncertain: true,
    };
    assert_eq!(
        screen.apply(Reply::Fix(FixReply::Started(Err(lost)))),
        Act::Read
    );
    screen
}

#[test]
fn a_refusal_is_said_also_when_the_marks_are_gone() {
    let mut screen = unanswered(1);
    let fixing = sent(row(1, "src/a.rs", false), Outcome::Fixing, 1);
    screen.apply(Reply::Findings(Ok(page(vec![fixing], false))));
    let text = drawn(&mut app(screen), SCREEN);
    assert_in_order(&text, &["Nothing marked", LOST, "1 in progress"]);
}

#[test]
fn a_refusal_leaves_when_the_marks_change() {
    let mut screen = unanswered(2);
    let text = drawn(&mut app(screen.clone()), SCREEN);
    assert!(text.contains(LOST), "{text}");
    go_to(&mut screen, 2);
    letter(&mut screen, ' ');
    let text = drawn(&mut app(screen), SCREEN);
    assert!(!text.contains(LOST), "{text}");
}

/// Clicks the first letter of `label` on the drawn tab.
fn click(app: &mut App, label: &str) {
    let rows = lines(app, SCREEN);
    let row = rows.iter().position(|row| row.contains(label)).unwrap();
    let column = rows[row].split(label).next().unwrap().width();
    let down = MouseEventKind::Down(MouseButton::Left);
    send_mouse(app, down, (column as u16, row as u16));
}

#[test]
fn a_click_on_the_button_confirms_and_one_beside_it_does_not() {
    let mut app = app(ready(1));
    click(&mut app, "You approve the plan");
    assert_eq!(screen(&mut app).fix.confirm, Confirm::Idle);
    click(&mut app, "Create fix plan");
    let confirm = &screen(&mut app).fix.confirm;
    assert!(matches!(confirm, Confirm::Sending(_)), "{confirm:?}");
}

#[test]
fn a_click_goes_by_who_controls_the_session_now() {
    let mut app = app(ready(1));
    app.observer = true;
    click(&mut app, "Create fix plan");
    assert_eq!(screen(&mut app).fix.confirm, Confirm::Idle);
    let text = drawn(&mut app, SCREEN);
    assert!(
        text.contains("An observer cannot create a fix plan."),
        "{text}"
    );
    app.observer = false;
    click(&mut app, "Create fix plan");
    let confirm = &screen(&mut app).fix.confirm;
    assert!(matches!(confirm, Confirm::Sending(_)), "{confirm:?}");
}

#[test]
fn a_button_too_long_for_one_row_is_the_short_one() {
    for (width, label) in [(32, "[Fix 2]"), (34, "[Fix 2]"), (44, "findings ]")] {
        let rows = lines(&mut app(ready(2)), (width, 24));
        assert!(rows.iter().any(|row| row.contains(label)), "{rows:#?}");
        let split = rows.iter().any(|row| row.trim() == "]");
        assert!(!split, "{rows:#?}");
    }
}
