//! Marking many findings at once and fixing them in rounds.

use super::coverage_drawn::{app, drawn};
use super::findings::{finding, letter, listing, press, with};
use super::fix::{SCREEN, answer, assert_in_order, previewed, row, sent};
use super::*;
use crate::lean::code_review::{FixRounds, Outcome};
use crate::lean::tui::review::{Bulk, Confirm, FixButton, FixCheck, FixLine, FixReply};

const PHONE: (u16, u16) = (30, 24);

/// One finding of each severity and one of a size rule.
fn unmarked() -> ReviewScreen {
    let severities = ["critical", "high", "medium", "low"];
    let rows = (1..).zip(severities);
    let mut rows: Vec<_> = rows
        .map(|(number, severity)| finding(number, "R053", severity, "src/a.rs", 1))
        .collect();
    let long = finding(5, "size:function", "medium", "src/b.rs", 1);
    rows.push(with(long, "origin", "measured"));
    let mut screen = listing(rows);
    letter(&mut screen, '3');
    screen
}

fn in_rounds(rounds: u64, count: u32) -> FixCheck {
    let groups: Vec<_> = (1..=count).map(|n| (n, "ready")).collect();
    let FixCheck::Shown(mut shown) = previewed(&groups, count.into(), "t1") else {
        panic!("nothing is previewed");
    };
    shown.rounds = rounds;
    FixCheck::Shown(shown)
}

/// Marked findings whose fix takes two rounds.
fn two_rounds() -> ReviewScreen {
    let mut screen = listing((1..=3).map(|n| row(n, "src/a.rs", true)).collect());
    letter(&mut screen, '3');
    answer(&mut screen, in_rounds(2, 3));
    screen
}

fn running(screen: &mut ReviewScreen, rounds: FixRounds) {
    let Held::Review(review) = &mut screen.held else {
        panic!("no review is held");
    };
    review.rounds = Some(rounds);
}

const ASKS: FixRounds = FixRounds {
    agents: None,
    accept_plans: false,
};
const ACCEPTS: FixRounds = FixRounds {
    agents: None,
    accept_plans: true,
};

#[test]
fn what_is_marked_at_once_leaves_out_the_size_rules_until_everything_is_asked_for() {
    let mut screen = unmarked();
    let text = drawn(&mut app(screen.clone()), SCREEN);
    let lines = [
        "Nothing marked",
        "[ Mark 1: critical ]",
        "[ Mark 2: high and worse ]",
        "[ Mark 3: medium and worse ]",
        "[ Mark 4: low and worse ]",
        "[ Mark 5: all, with what is over the size limits ]",
    ];
    assert_in_order(&text, &lines);
    assert_eq!(press(&mut screen, KeyCode::Enter), Act::None, "none chosen");
    for _ in 0..3 {
        press(&mut screen, KeyCode::Down);
    }
    let act = press(&mut screen, KeyCode::Enter);
    let Act::Mark {
        mut ids, marked, ..
    } = act
    else {
        panic!("{act:?}");
    };
    ids.sort();
    assert_eq!(
        (ids, marked),
        (["id1", "id2", "id3"].map(String::from).into(), true)
    );
}

#[test]
fn a_choice_that_marks_nothing_more_is_left_out() {
    let mut screen = listing(vec![row(1, "src/a.rs", false)]);
    letter(&mut screen, '3');
    let lines = screen.fix_lines();
    let bulk = lines
        .iter()
        .filter(|line| matches!(line, FixLine::Bulk(..)));
    assert_eq!(bulk.count(), 1, "{lines:?}");
}

#[test]
fn one_tap_on_such_a_line_marks() {
    let mut screen = unmarked();
    let everything = |line: &FixLine| matches!(line, FixLine::Bulk(Bulk::Everything, _));
    let at = screen.fix_lines().iter().position(everything).unwrap();
    let act = screen.tap_fix(at);
    assert!(
        matches!(&act, Act::Mark { ids, .. } if ids.len() == 5),
        "{act:?}"
    );
}

#[test]
fn more_than_one_round_is_offered_as_rounds_with_the_users_approval() {
    let mut screen = two_rounds();
    let text = drawn(&mut app(screen.clone()), SCREEN);
    let lines = [
        "Agents   the recommended ones of each round   t change",
        "[ Fix 3 findings in 2 rounds ]",
        "A round takes up to 100 findings",
        "You approve each plan before any agent changes code.",
    ];
    assert_in_order(&text, &lines);
    assert_eq!(press(&mut screen, KeyCode::Enter), Act::Rounds(Some(ASKS)));
    assert_eq!(press(&mut screen, KeyCode::Enter), Act::None, "asked once");
}

#[test]
fn a_lets_the_plans_start_and_back() {
    let mut screen = two_rounds();
    assert_eq!(letter(&mut screen, 'a'), Act::None);
    let text = drawn(&mut app(screen.clone()), SCREEN);
    assert!(text.contains("Each plan starts once its reviewer approved it."));
    assert_eq!(
        press(&mut screen.clone(), KeyCode::Enter),
        Act::Rounds(Some(ACCEPTS))
    );
    letter(&mut screen, 'a');
    assert_eq!(press(&mut screen, KeyCode::Enter), Act::Rounds(Some(ASKS)));
}

#[test]
fn what_is_marked_beside_a_running_fix_can_wait_for_its_round() {
    let mut fixing = sent(row(1, "src/a.rs", false), Outcome::Fixing, 1);
    fixing.fix.as_mut().unwrap().conversation = "here".into();
    let mut screen = listing(vec![fixing, row(2, "src/b.rs", true)]);
    screen.fix.session = "here".into();
    letter(&mut screen, '3');
    let request = match screen.follow() {
        Act::PreviewFix { request } => request,
        act => panic!("{act:?}"),
    };
    let result = Ok(in_rounds(1, 2));
    screen.apply(Reply::Fix(FixReply::Checked { request, result }));
    let mut app = app(screen.clone());
    app.conversation = "here".into();
    let text = drawn(&mut app, SCREEN);
    assert!(text.contains("[ Fix 2 findings after this fix ]"), "{text}");
    assert_eq!(press(&mut screen, KeyCode::Enter), Act::Rounds(Some(ASKS)));
}

#[test]
fn running_rounds_can_be_changed_and_ended_but_not_started_twice() {
    let mut screen = two_rounds();
    running(&mut screen, ASKS);
    assert_eq!(screen.fix_button(), FixButton::Rounds);
    let text = drawn(&mut app(screen.clone()), SCREEN);
    assert!(text.contains("Fixing in rounds"), "{text}");
    assert!(text.contains("x end the rounds"), "{text}");
    assert_eq!(letter(&mut screen, 'a'), Act::Rounds(Some(ACCEPTS)));
    assert_eq!(letter(&mut screen, 'x'), Act::Rounds(None));
    assert_eq!(letter(&mut screen, 't'), Act::None);
    screen.observer = true;
    assert_eq!(letter(&mut screen, 'x'), Act::None);
}

#[test]
fn a_refusal_of_the_rounds_is_shown_above_the_button() {
    let mut screen = two_rounds();
    press(&mut screen, KeyCode::Enter);
    let refused = Reply::Fix(FixReply::Rounds(Err("a plan is not done".into())));
    assert_eq!(screen.apply(refused), Act::Read);
    assert!(matches!(screen.fix.confirm, Confirm::Refused(_)));
    let text = drawn(&mut app(screen), SCREEN);
    assert_in_order(&text, &["✗ a plan is not done", "[ Fix 3 findings"]);
}

#[test]
fn a_phone_shows_the_rounds_and_who_approves_the_plans() {
    let text = drawn(&mut app(two_rounds()), PHONE);
    assert_in_order(&text, &["[Fix 3]", "2 rounds", "a plans: you"]);
    let text = drawn(&mut app(unmarked()), PHONE);
    assert_in_order(&text, &["[ Mark 2: high+ ]", "[ Mark 5: all ]"]);
}
