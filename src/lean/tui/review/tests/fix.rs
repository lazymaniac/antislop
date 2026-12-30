//! What the Fix tab lists, previews and confirms.

use super::coverage_drawn::{app, drawn};
use super::findings::{finding, letter, listing, page, press};
use super::*;
use crate::lean::code_review::Outcome;
use crate::lean::store::FixRef;
use crate::lean::tui::review::{Finding, FixCheck, FixLine, FixReply};
use serde_json::from_value;

pub(super) const SCREEN: (u16, u16) = (120, 40);

/// An open finding in `path`, marked or not.
pub(super) fn row(number: u32, path: &str, marked: bool) -> Finding {
    let mut row = finding(number, "R053", "high", path, u64::from(number));
    row.marked = marked;
    row
}

/// The finding as a fix of the session `fix-<order>` left it.
pub(super) fn sent(mut row: Finding, outcome: Outcome, order: i64) -> Finding {
    row.marked = false;
    row.outcome = Some(outcome);
    row.fix = Some(FixRef {
        conversation: format!("fix-{order}"),
        order,
    });
    row.revision += 1;
    row
}

pub(super) fn previewed(groups: &[(u32, &str)], fixes: u64, token: &str) -> FixCheck {
    let findings: Vec<_> = groups
        .iter()
        .map(|(number, group)| {
            json!({"id": format!("id{number}"), "number": number, "group": group,
                   "line": number, "reason": "gone"})
        })
        .collect();
    from_value(json!({
        "findings": findings, "fixes": fixes, "token": token,
        "recommendation": {"agents": ["testing"], "reason": "3 files"}
    }))
    .unwrap()
}

/// Answers the preview the screen asks for now.
pub(super) fn answer(screen: &mut ReviewScreen, check: FixCheck) {
    let Act::PreviewFix { request } = screen.follow() else {
        panic!("no preview was asked for");
    };
    let result = Ok(check);
    let act = screen.apply(Reply::Fix(FixReply::Checked { request, result }));
    assert_eq!(act, Act::None);
}

/// Marked findings `1..=count`, all ready, on the answered Fix tab.
pub(super) fn ready(count: u32) -> ReviewScreen {
    let mut screen = listing((1..=count).map(|n| row(n, "src/a.rs", true)).collect());
    letter(&mut screen, '3');
    let groups: Vec<_> = (1..=count).map(|n| (n, "ready")).collect();
    answer(&mut screen, previewed(&groups, u64::from(count), "t1"));
    screen
}

pub(super) fn go_to(screen: &mut ReviewScreen, number: u32) {
    press(screen, KeyCode::Home);
    for _ in 0..200 {
        if screen
            .finding_at_cursor()
            .is_some_and(|it| it.number == number)
        {
            return;
        }
        press(screen, KeyCode::Down);
    }
    panic!("finding {number} is not on the tab");
}

pub(super) fn assert_in_order(text: &str, parts: &[&str]) {
    let mut rest = text;
    for part in parts {
        let at = rest.find(part);
        let at = at.unwrap_or_else(|| panic!("{part:?} missing or out of order in\n{text}"));
        rest = &rest[at + part.len()..];
    }
}

fn three_groups() -> ReviewScreen {
    let mut screen = listing((1..=14).map(|n| row(n, "src/a.rs", true)).collect());
    letter(&mut screen, '3');
    let groups: Vec<_> = (1..=14)
        .map(|n| match n {
            1 => (n, "not_on_main"),
            2 | 3 => (n, "outdated"),
            _ => (n, "ready"),
        })
        .collect();
    answer(&mut screen, previewed(&groups, 13, "t1"));
    screen
}

#[test]
fn marked_findings_come_in_three_groups_with_their_counts_and_the_button() {
    let text = drawn(&mut app(three_groups()), SCREEN);
    assert!(text.contains("marked 14"), "{text}");
    assert_in_order(
        &text,
        &[
            "14 marked: 11 ready, 2 outdated, 1 not on main",
            "Agents   Regression and edge cases   t change   recommended: 3 files",
            "Not on main, cannot be fixed yet (1)",
            "src/a.rs:1 ",
            "Outdated, code changed since the review (2)",
            "src/a.rs:2 ",
            "Ready (11)",
            "[x] high     src/a.rs:4",
            "[ Create fix plan for 13 findings ]",
            "You approve the plan before any agent changes code.",
        ],
    );
    assert!(!text.contains("Nothing marked"), "{text}");
}

/// Unmarks finding 2 and has the daemon store it.
fn unmark_the_second(screen: &mut ReviewScreen) {
    go_to(screen, 2);
    let act = letter(screen, ' ');
    let Act::Mark {
        request,
        ids,
        marked: false,
    } = act
    else {
        panic!("{act:?}");
    };
    assert_eq!(ids, ["id2"]);
    assert_eq!(screen.follow(), Act::None, "the mark is not stored yet");
    let text = drawn(&mut app(screen.clone()), SCREEN);
    assert!(text.contains("13 marked: checking the code"), "{text}");
    assert!(!text.contains("Create fix plan"), "{text}");
    let result = Ok(());
    screen.apply(Reply::Marked { request, result });
}

#[test]
fn an_unmarked_outdated_finding_leaves_the_count_and_the_preview_is_asked_again() {
    let mut screen = three_groups();
    unmark_the_second(&mut screen);
    assert_eq!(screen.marked(), Some(13));
    let groups = [(1, "not_on_main"), (3, "outdated")];
    let ready = (4..=14).map(|n| (n, "ready"));
    let groups: Vec<_> = groups.into_iter().chain(ready).collect();
    answer(&mut screen, previewed(&groups, 12, "t2"));
    let text = drawn(&mut app(screen), SCREEN);
    let summary = "13 marked: 11 ready, 1 outdated, 1 not on main";
    assert!(text.contains(summary), "{text}");
    assert!(text.contains("for 12 findings ]"), "{text}");
    assert!(!text.contains("src/a.rs:2 "), "{text}");
}

#[test]
fn a_finished_check_or_a_new_finding_does_not_reload_the_preview() {
    let mut screen = ready(2);
    screen
        .findings
        .merge(page(vec![row(3, "src/b.rs", false)], false));
    assert_eq!(screen.follow(), Act::None);
}

#[test]
fn opening_the_tab_asks_again_and_a_filter_of_the_findings_hides_no_mark() {
    let mut screen = ready(2);
    letter(&mut screen, '1');
    letter(&mut screen, '/');
    screen.paste("nothing like this");
    press(&mut screen, KeyCode::Enter);
    letter(&mut screen, '3');
    assert!(matches!(screen.follow(), Act::PreviewFix { .. }));
    let marked = screen.fix_lines().into_iter();
    let marked = marked.filter(|line| matches!(line, FixLine::Marked(_)));
    assert_eq!(marked.count(), 2);
}

#[test]
fn nothing_marked_shows_the_started_fixes_alone_and_confirms_nothing() {
    let mut failing = sent(row(2, "src/b.rs", false), Outcome::Failing, 1);
    failing.outcome_note = "still there on `fix`".into();
    let mut left = sent(row(3, "src/c.rs", false), Outcome::Left, 1);
    left.outcome_note = "file was deleted".into();
    let fixed = sent(row(1, "src/a.rs", false), Outcome::Fixed, 1);
    let mut screen = listing(vec![fixed, failing, left]);
    letter(&mut screen, '3');
    assert_eq!(screen.follow(), Act::None, "no preview without a mark");
    assert_eq!(press(&mut screen, KeyCode::Enter), Act::None);
    press(&mut screen, KeyCode::Esc);
    let text = drawn(&mut app(screen), SCREEN);
    assert_in_order(
        &text,
        &[
            "Nothing marked",
            "1 fixed, 1 still failing, 1 left",
            "x STILL FAILING  src/b.rs:2",
            "still there on `fix`",
            "- left           src/c.rs:3",
            "file was deleted",
            "+ fixed          src/a.rs:1",
        ],
    );
    assert!(!text.contains("Create fix plan"), "{text}");
}

#[test]
fn an_empty_tab_does_nothing_on_enter() {
    let mut screen = listing(vec![row(1, "src/a.rs", false)]);
    letter(&mut screen, '3');
    assert_eq!(press(&mut screen, KeyCode::Enter), Act::None);
    assert!(!screen.fix.detail.open);
    let text = drawn(&mut app(screen), SCREEN);
    assert!(text.contains("Nothing marked"), "{text}");
    assert!(!text.contains("fixed"), "{text}");
}
