//! A second fix of the findings a running or ended fix does not hold.

use super::coverage_drawn::{app, drawn};
use super::findings::{letter, listing, page, press};
use super::fix::{SCREEN, answer, assert_in_order, go_to, previewed, ready, row, sent};
use super::*;
use crate::lean::code_review::Outcome;
use crate::lean::tui::review::{Finding, FixLine, FixReply};

/// Findings 1 and 2 are in a running fix, 3 failed in it, 4 and 5 are open.
fn after_the_first_fix() -> Vec<Finding> {
    let mut failing = sent(row(3, "src/c.rs", false), Outcome::Failing, 1);
    failing.outcome_note = "still there on `fix-1`".into();
    vec![
        sent(row(1, "src/a.rs", false), Outcome::Fixing, 1),
        sent(row(2, "src/b.rs", false), Outcome::Waiting, 1),
        failing,
        row(4, "src/d.rs", false),
        row(5, "src/e.rs", false),
    ]
}

/// Presses `a` on the Findings tab and has the daemon store the marks.
fn mark_all(screen: &mut ReviewScreen) -> Vec<String> {
    let act = letter(screen, 'a');
    let Act::Mark {
        request,
        mut ids,
        marked: true,
    } = act
    else {
        panic!("{act:?}");
    };
    screen.apply(Reply::Marked {
        request,
        result: Ok(()),
    });
    ids.sort();
    ids
}

#[test]
fn marking_all_beside_a_running_fix_takes_only_what_is_not_in_it() {
    let mut screen = listing(after_the_first_fix());
    assert_eq!(mark_all(&mut screen), ["id3", "id4", "id5"]);
    letter(&mut screen, '3');
    let groups = [(3, "ready"), (4, "ready"), (5, "ready")];
    answer(&mut screen, previewed(&groups, 3, "t2"));
    let text = drawn(&mut app(screen.clone()), SCREEN);
    assert!(text.contains("marked 3"), "{text}");
    let shown = [
        "3 marked: 3 ready",
        "src/c.rs:3  still failing before",
        "[ Create fix plan for 3 findings ]",
        "1 still failing, 2 in progress",
        "~ fixing",
        "~ waiting",
    ];
    assert_in_order(&text, &shown);
    assert_eq!(text.matches("src/c.rs:3").count(), 1, "listed once\n{text}");
    let act = press(&mut screen, KeyCode::Enter);
    assert!(matches!(act, Act::Fix { .. }), "{act:?}");
}

#[test]
fn the_tab_shows_both_fixes_after_the_second_batch_started() {
    let mut rows = after_the_first_fix();
    rows[3].marked = true;
    let mut screen = listing(rows);
    letter(&mut screen, '3');
    answer(&mut screen, previewed(&[(4, "ready")], 1, "t2"));
    press(&mut screen, KeyCode::Enter);
    let started = Reply::Fix(FixReply::Started(Ok("fix-2".into())));
    assert_eq!(screen.apply(started), Act::Read);
    let second = sent(row(4, "src/d.rs", false), Outcome::Waiting, 2);
    screen.findings.merge(page(vec![second], false));
    assert_eq!(screen.follow(), Act::None, "nothing is marked");
    assert_eq!(screen.marked(), Some(0));
    let text = drawn(&mut app(screen.clone()), SCREEN);
    assert_in_order(&text, &["Nothing marked", "1 still failing, 3 in progress"]);
    let lines = screen.fix_lines().into_iter();
    let listed = lines.filter(|line| matches!(line, FixLine::Started(_)));
    assert_eq!(listed.count(), 4);
    go_to(&mut screen, 4);
    assert_eq!(letter(&mut screen, 'p'), Act::OpenFix("fix-2".into()));
    go_to(&mut screen, 1);
    assert_eq!(letter(&mut screen, 'p'), Act::OpenFix("fix-1".into()));
}

#[test]
fn what_failed_and_is_marked_again_alone_can_be_confirmed_again() {
    let mut screen = ready(1);
    press(&mut screen, KeyCode::Enter);
    screen.apply(Reply::Fix(FixReply::Started(Ok("fix-1".into()))));
    letter(&mut screen, '1');
    let failing = sent(row(1, "src/a.rs", false), Outcome::Failing, 1);
    screen.apply(Reply::Findings(Ok(page(vec![failing], false))));
    mark_all(&mut screen);
    letter(&mut screen, '3');
    answer(&mut screen, previewed(&[(1, "ready")], 1, "t2"));
    let act = press(&mut screen, KeyCode::Enter);
    assert!(matches!(act, Act::Fix { .. }), "{act:?}");
}
