//! A fix that runs in the session of its review.

use super::coverage_drawn::{app, drawn};
use super::findings::{letter, listing, page, press};
use super::fix::{SCREEN, answer, previewed, row, sent};
use super::*;
use crate::lean::code_review::Outcome;
use crate::lean::tui::review::{FixButton, FixCheck};
use crossterm::event::KeyEvent;

const RUNNING: &str = "A fix is in progress. The next one can start when it is done.";
const REPLACES: &str = "Its plan replaces the unfinished plan of this session.";

/// Finding 1 is in a fix of the review's own session; 2 is marked.
fn beside_a_fix() -> ReviewScreen {
    let fixing = sent(row(1, "src/a.rs", false), Outcome::Fixing, 1);
    let mut screen = listing(vec![fixing, row(2, "src/b.rs", true)]);
    screen.fix.session = "fix-1".into();
    letter(&mut screen, '3');
    answer(&mut screen, previewed(&[(2, "ready")], 1, "t1"));
    screen
}

#[test]
fn the_next_fix_waits_for_the_one_in_its_session_and_is_previewed_again() {
    let mut screen = beside_a_fix();
    assert_eq!(screen.fix_button(), FixButton::Running);

    let mut done = sent(row(1, "src/a.rs", false), Outcome::Fixed, 1);
    done.revision += 1;
    screen.findings.merge(page(vec![done], false));

    answer(&mut screen, previewed(&[(2, "ready")], 1, "t2"));
    let act = press(&mut screen, KeyCode::Enter);
    assert!(
        matches!(&act, Act::Fix { token, .. } if token == "t2"),
        "{act:?}"
    );
}

#[test]
fn a_running_fix_of_the_shown_session_stands_instead_of_the_button() {
    let mut app = app(beside_a_fix());
    let elsewhere = drawn(&mut app, SCREEN);
    assert!(elsewhere.contains("[ Create fix plan"), "{elsewhere}");

    app.conversation = "fix-1".into();

    let here = drawn(&mut app, SCREEN);
    assert!(here.contains(RUNNING), "{here}");
    assert!(!here.contains("[ Create fix plan"), "{here}");
}

/// The preview of a session whose branch has work that is not on `main`.
fn from_its_branch(fixes: u64) -> FixCheck {
    let groups = [(1, "ready"), (2, "not_on_main")];
    let FixCheck::Shown(mut shown) = previewed(&groups, fixes, "t1") else {
        unreachable!()
    };
    shown.start = "feat/export".into();
    shown.replaces_plan = true;
    FixCheck::Shown(shown)
}

fn two_marked(check: FixCheck) -> String {
    let mut screen = listing(vec![row(1, "src/a.rs", true), row(2, "src/b.rs", true)]);
    letter(&mut screen, '3');
    answer(&mut screen, check);
    drawn(&mut app(screen), SCREEN)
}

#[test]
fn the_branch_a_fix_starts_from_and_the_plan_it_replaces_are_named() {
    let text = two_marked(from_its_branch(1));
    for part in [
        "2 marked: 1 ready, 1 not on this branch",
        "Not on feat/export, cannot be fixed yet (1)",
        REPLACES,
    ] {
        assert!(text.contains(part), "{part:?} missing in\n{text}");
    }
    let none = two_marked(from_its_branch(0));
    assert!(none.contains("is on `feat/export`, so there"), "{none}");
    let main = two_marked(previewed(&[(1, "ready"), (2, "ready")], 2, "t1"));
    assert!(!main.contains(REPLACES), "{main}");
}

#[test]
fn p_only_hides_the_screen_when_the_fix_runs_in_the_shown_session() {
    let mut app = app(beside_a_fix());
    app.conversation = "fix-1".into();
    let before = app.active_conversation_key();
    let key = KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE);

    app.review_key(key);

    assert!(!app.review_visible());
    assert_eq!(app.active_conversation_key(), before);
}

#[test]
fn a_plan_proposed_beside_the_running_review_waits_for_the_user() {
    let waiting = sent(row(1, "src/a.rs", false), Outcome::Waiting, 1);
    let mut screen = listing(vec![waiting]);
    letter(&mut screen, '3');
    let mut app = app(screen);
    app.conversation = "fix-1".into();
    app.view.pending_scope_revision = true;
    app.view.plan = Some("plan-1".into());

    let text = drawn(&mut app, SCREEN);
    assert!(text.contains("the fix plan waits for you"), "{text}");

    app.review_key(KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE));
    let shown = app.plan_view.as_ref().map(|plan| plan.plan_id.as_str());
    assert_eq!(shown, Some("plan-1"));
}
