//! What Space and `a` mark, and what becomes of a mark the daemon answers.

use super::findings::{finding, go_to, letter, listing, mixed, page, press, shown, with};
use super::*;
use crate::lean::tui::review::Finding;

/// The numbers a `mark_findings` request names, and its wanted value.
fn sent(act: &Act) -> (Vec<String>, bool) {
    let Act::Mark { ids, marked, .. } = act else {
        panic!("no marks were sent: {act:?}");
    };
    let mut ids = ids.clone();
    ids.sort();
    (ids, *marked)
}

fn ids(numbers: &[u32]) -> Vec<String> {
    numbers.iter().map(|number| format!("id{number}")).collect()
}

#[test]
fn space_marks_one_finding_and_a_group_with_the_wanted_value() {
    let mut screen = listing(mixed());
    go_to(&mut screen, 2);
    assert_eq!(sent(&letter(&mut screen, ' ')), (ids(&[2]), true));
    assert_eq!(screen.marked(), Some(1));
    press(&mut screen, KeyCode::Char('z'));
    let group = screen.findings.current_group().unwrap();
    assert_eq!((group.marked, group.markable), (1, 3));
    assert_eq!(sent(&letter(&mut screen, ' ')), (ids(&[1, 6]), true));
    assert_eq!(sent(&letter(&mut screen, ' ')), (ids(&[1, 2, 6]), false));
    assert_eq!(screen.marked(), Some(0));
}

#[test]
fn notes_can_be_marked_and_places_outside_the_scope_cannot() {
    let mut screen = listing(mixed());
    go_to(&mut screen, 4);
    assert_eq!(sent(&letter(&mut screen, ' ')), (ids(&[4]), true));
    go_to(&mut screen, 5);
    assert_eq!(letter(&mut screen, ' '), Act::None);
    let hint = screen.hint.as_deref().unwrap();
    assert_eq!(hint, "A place outside the scope cannot be marked.");
}

fn ten_with_four_in_a_fix() -> Vec<Finding> {
    let outcomes = ["waiting", "fixing", "checking", "waiting"];
    let rows = (1..=10).map(|number| {
        let row = finding(number, "R053", "high", "a.rs", u64::from(number));
        match outcomes.get(number as usize - 1) {
            Some(outcome) => with(row, "outcome", outcome),
            None => row,
        }
    });
    rows.collect()
}

#[test]
fn everything_shown_leaves_the_findings_in_a_fix_alone() {
    let mut rows = ten_with_four_in_a_fix();
    rows[4] = with(rows[4].clone(), "outcome", "failing");
    rows[5] = with(rows[5].clone(), "outcome", "left");
    rows.push(with(
        finding(11, "R053", "high", "a.rs", 11),
        "outcome",
        "fixed",
    ));
    let mut screen = listing(rows);
    assert_eq!(shown(&screen).len(), 10, "a fixed finding is not listed");
    let group = &screen.findings.index.groups[0];
    assert_eq!(group.markable, 6);
    let six = ids(&[10, 5, 6, 7, 8, 9]);
    assert_eq!(sent(&letter(&mut screen, 'a')), (six.clone(), true));
    assert_eq!(screen.marked(), Some(6));
    assert_eq!(sent(&letter(&mut screen, 'a')), (six, false));
    go_to(&mut screen, 1);
    assert_eq!(letter(&mut screen, ' '), Act::None);
    assert!(
        screen
            .hint
            .as_deref()
            .unwrap()
            .starts_with("F1 is in a fix")
    );
}

#[test]
fn marks_that_a_filter_hides_are_counted() {
    let mut screen = listing(mixed());
    letter(&mut screen, 'a');
    screen.findings.show_only_check("cmd:1");
    assert_eq!(screen.marked(), Some(5));
    assert_eq!(screen.findings.index.hidden, 4);
    assert_eq!(sent(&letter(&mut screen, 'a')), (ids(&[3]), false));
}

fn answer(screen: &mut ReviewScreen, act: &Act, result: Result<(), &str>) {
    let Act::Mark { request, .. } = act else {
        panic!("no marks were sent: {act:?}");
    };
    let result = result.map_err(str::to_owned);
    screen.apply(Reply::Marked {
        request: *request,
        result,
    });
}

#[test]
fn a_refused_mark_is_undone_with_the_raw_error() {
    let mut screen = listing(mixed());
    go_to(&mut screen, 2);
    let act = letter(&mut screen, ' ');
    answer(&mut screen, &act, Err("cannot change marks: F2"));
    assert_eq!(screen.marked(), Some(0));
    assert_eq!(screen.hint.as_deref(), Some("cannot change marks: F2"));
    let act = letter(&mut screen, ' ');
    answer(&mut screen, &act, Ok(()));
    assert_eq!(screen.marked(), Some(1));
}

#[test]
fn an_observer_marks_nothing() {
    let mut screen = listing(mixed());
    screen.observer = true;
    assert_eq!(letter(&mut screen, 'a'), Act::None);
    assert_eq!(screen.marked(), Some(0));
    assert_eq!(screen.hint.as_deref(), Some("An observer cannot mark."));
}

#[test]
fn a_finding_that_arrives_above_the_cursor_does_not_move_it() {
    let mut screen = listing(mixed());
    go_to(&mut screen, 1);
    let mut above = finding(7, "cmd:1", "critical", "a.rs", 1);
    above.revision = 2;
    screen.findings.merge(page(vec![above], false));
    assert_eq!(screen.findings.current().unwrap().number, 1);
    assert_eq!(sent(&letter(&mut screen, ' ')), (ids(&[1]), true));
}
