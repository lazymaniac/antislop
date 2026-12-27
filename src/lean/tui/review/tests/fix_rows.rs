//! The findings of the fixes: their reasons and what their keys do.

use super::coverage_drawn::{app, drawn};
use super::findings::{letter, listing, press};
use super::fix::{SCREEN, answer, assert_in_order, go_to, previewed, ready, row, sent};
use super::*;
use crate::lean::code_review::Outcome;
use crate::lean::tui::workspace::ProjectConn;
use crossterm::event::KeyEvent;
use serde_json::from_value;
use std::time::Instant;

fn unchecked() -> ReviewScreen {
    let mut left = sent(row(1, "src/a.rs", false), Outcome::Left, 1);
    left.unchecked = true;
    left.outcome_note = "the recheck agent exited with status 1".into();
    let mut screen = listing(vec![left]);
    letter(&mut screen, '3');
    screen
}

#[test]
fn a_failed_recheck_shows_its_reason_and_ctrl_r_checks_again() {
    let mut screen = unchecked();
    let Held::Review(review) = &mut screen.held else {
        unreachable!()
    };
    review.missing = 1;
    let text = drawn(&mut app(screen.clone()), SCREEN);
    assert!(
        text.contains("the recheck agent exited with status 1"),
        "{text}"
    );
    assert!(text.contains("ctrl+r check again"), "{text}");
    assert!(!text.contains("continues the review"), "{text}");
    let Held::Review(review) = &mut screen.held else {
        unreachable!()
    };
    review.missing = 2;
    let text = drawn(&mut app(screen.clone()), SCREEN);
    assert!(
        text.contains("ctrl+r check again, continues the review"),
        "{text}"
    );
    let key = KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL);
    let act = screen.key(key, Instant::now(), false);
    assert_eq!(act, Act::Continue);
}

#[test]
fn p_names_the_fix_of_the_row_and_the_newest_one_from_the_new_selection() {
    let first = sent(row(1, "src/a.rs", false), Outcome::Failing, 1);
    let second = sent(row(2, "src/b.rs", false), Outcome::Fixing, 2);
    let mut screen = listing(vec![first, second, row(3, "src/c.rs", true)]);
    letter(&mut screen, '3');
    answer(&mut screen, previewed(&[(3, "ready")], 1, "t1"));
    assert_eq!(letter(&mut screen, 'p'), Act::OpenFix("fix-2".into()));
    go_to(&mut screen, 1);
    assert_eq!(letter(&mut screen, 'p'), Act::OpenFix("fix-1".into()));
    let act = letter(&mut screen, ' ');
    assert!(
        matches!(&act, Act::Mark { ids, marked: true, .. } if ids == &["id1"]),
        "{act:?}"
    );
    go_to(&mut screen, 2);
    assert_eq!(letter(&mut screen, ' '), Act::None, "it is in a fix");
}

#[test]
fn a_waiting_fix_plan_says_so() {
    let waiting = sent(row(1, "src/a.rs", false), Outcome::Waiting, 1);
    let mut screen = listing(vec![waiting]);
    letter(&mut screen, '3');
    let mut app = app(screen);
    let session = json!({"id": "fix-1", "status": "proposed"});
    let client = Client::at(Path::new("/dev/null"));
    let mut project = ProjectConn::new("/work".into(), client);
    project.conversations.push(session);
    app.projects.push(project);
    let text = drawn(&mut app, SCREEN);
    assert!(text.contains("~ waiting"), "{text}");
    assert!(text.contains("the fix plan waits for you"), "{text}");
}

#[test]
fn enter_opens_a_row_and_escape_returns_to_the_list() {
    let failing = sent(row(1, "src/a.rs", false), Outcome::Failing, 1);
    let mut screen = listing(vec![failing]);
    letter(&mut screen, '3');
    assert_eq!(press(&mut screen, KeyCode::Enter), Act::None);
    assert_eq!(screen.follow(), Act::Open { id: "id1".into() });
    let result = Ok(from_value(json!({
        "id": "id1", "revision": 2, "problem": "leaks", "evidence": "seen",
        "suggestion": "close it", "outcome_note": "still there on `fix`"
    }))
    .unwrap());
    screen.apply(Reply::Finding {
        id: "id1".into(),
        result,
    });
    let text = drawn(&mut app(screen.clone()), SCREEN);
    assert_in_order(
        &text,
        &["leaks", "close it", "still there on `fix`", "esc back"],
    );
    press(&mut screen, KeyCode::Down);
    assert_eq!(screen.fix.detail.scroll, 1);
    press(&mut screen, KeyCode::Up);
    assert_eq!(screen.fix.detail.scroll, 0);
    press(&mut screen, KeyCode::Esc);
    assert!(!screen.fix.detail.open);
}

/// Presses Space and returns what it asked to mark.
fn space(screen: &mut ReviewScreen) -> (Vec<String>, bool) {
    match letter(screen, ' ') {
        Act::Mark { ids, marked, .. } => (ids, marked),
        other => panic!("{other:?}"),
    }
}

#[test]
fn space_keeps_the_opened_finding_though_it_leaves_the_tab() {
    let mut screen = ready(2);
    go_to(&mut screen, 1);
    press(&mut screen, KeyCode::Enter);
    let id = vec!["id1".to_string()];
    assert_eq!(space(&mut screen), (id.clone(), false));
    let text = drawn(&mut app(screen.clone()), SCREEN);
    assert!(text.contains("space mark"), "{text}");
    assert_eq!(space(&mut screen), (id, true));
    let text = drawn(&mut app(screen.clone()), SCREEN);
    assert!(text.contains("space unmark"), "{text}");
    assert!(screen.fix.detail.open);
}

#[test]
fn an_opened_finding_in_progress_offers_no_mark() {
    let fixing = sent(row(1, "src/a.rs", false), Outcome::Fixing, 1);
    let mut screen = listing(vec![fixing]);
    letter(&mut screen, '3');
    press(&mut screen, KeyCode::Enter);
    let text = drawn(&mut app(screen), SCREEN);
    assert!(text.contains("esc back"), "{text}");
    assert!(!text.contains("space "), "{text}");
}
