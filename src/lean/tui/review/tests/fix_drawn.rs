//! The drawn Fix tab at the sizes and terminal modes it has to survive.

use super::coverage_drawn::{app, drawn};
use super::findings::{letter, listing, press};
use super::fix::{answer, assert_in_order, previewed, row, sent};
use super::rendering::{modes, themed};
use super::*;
use crate::lean::code_review::Outcome;
use crate::lean::tui::review::{Finding, FixCheck, Tab};

const SIZES: [(u16, u16); 3] = [(12, 5), (80, 24), (120, 40)];
const PATH: &str = "src/zażółć/👩‍💻/e\u{301}界.rs";

fn selection() -> Vec<Finding> {
    (1..=14).map(|n| row(n, PATH, true)).collect()
}

fn fixes() -> Vec<Finding> {
    let outcomes = [Outcome::Fixed, Outcome::Failing, Outcome::Left];
    let rows = outcomes.into_iter().zip(21..);
    rows.map(|(outcome, n)| sent(row(n, PATH, false), outcome, 1))
        .collect()
}

fn on_the_tab(rows: Vec<Finding>) -> ReviewScreen {
    let marked = rows.iter().filter(|row| row.marked).count();
    let mut screen = listing(rows);
    letter(&mut screen, '3');
    if marked > 0 {
        let groups: Vec<_> = (1..=14)
            .map(|n| match n {
                1 => (n, "not_on_main"),
                2 | 3 => (n, "outdated"),
                _ => (n, "ready"),
            })
            .collect();
        answer(&mut screen, previewed(&groups, 13, "t1"));
    }
    screen
}

/// Every row drawn while the cursor walks from the top to the bottom.
fn walked(screen: ReviewScreen, size: (u16, u16), mode: usize) -> String {
    let mut app = app(screen);
    let mut seen = String::new();
    super::screen(&mut app).tab = Tab::Fix;
    for _ in 0..3 {
        press(super::screen(&mut app), KeyCode::Home);
    }
    for _ in 0..80 {
        let theme = modes()[mode];
        let rows = themed(&mut app, size, theme);
        assert_eq!(rows.len(), usize::from(size.1));
        assert_graphemes(&rows);
        if theme.ascii {
            assert!(rows.iter().all(|row| plain(row)), "{rows:?}");
        }
        seen.push_str(&rows.join("\n"));
        seen.push('\n');
        press(super::screen(&mut app), KeyCode::Down);
    }
    seen
}

/// Only the path may hold what ASCII borders and marks do not.
fn plain(row: &str) -> bool {
    row.chars()
        .all(|it| it.is_ascii() || PATH.contains(it) || it == ' ')
}

fn assert_graphemes(rows: &[String]) {
    let drawn = rows.join("\n");
    for (part, whole) in [('👩', "👩‍💻"), ('💻', "👩‍💻"), ('\u{301}', "e\u{301}")]
    {
        assert_eq!(
            drawn.matches(part).count(),
            drawn.matches(whole).count(),
            "{drawn}"
        );
    }
}

#[test]
fn every_view_is_walked_at_every_size_and_mode() {
    let both = [selection(), fixes()].concat();
    for rows in [selection(), fixes(), both] {
        for size in SIZES {
            for mode in 0..3 {
                walked(on_the_tab(rows.clone()), size, mode);
            }
        }
    }
}

#[test]
fn a_terminal_of_twelve_columns_has_short_texts() {
    let both = [selection(), fixes()].concat();
    let seen = walked(on_the_tab(both), (12, 5), 0);
    for short in ["11 ready", "2 outdated", "1 not main", "[Fix 13]"] {
        assert!(seen.contains(short), "{short:?} missing in\n{seen}");
    }
    for short in [
        "1 fixed",
        "1 failing",
        "1 left",
        "x FAIL ",
        "- left ",
        "+ done ",
    ] {
        assert!(seen.contains(short), "{short:?} missing in\n{seen}");
    }
}

#[test]
fn fixed_still_failing_and_left_differ_in_text_alone() {
    for size in [(80, 24), (120, 40)] {
        for mode in 0..3 {
            let seen = walked(on_the_tab(fixes()), size, mode);
            for word in ["+ fixed ", "x STILL FAILING ", "- left "] {
                assert!(seen.contains(word), "{word:?} missing in\n{seen}");
            }
        }
    }
}

#[test]
fn every_row_of_a_long_selection_is_reached() {
    let seen = walked(on_the_tab(selection()), (80, 24), 0);
    assert!(seen.contains("14 marked: 11 ready, 2 outdated, 1 not on main"));
    assert!(seen.contains("You approve the plan before any agent changes code."));
}

#[test]
fn a_reason_longer_than_the_terminal_is_scrolled_to_its_end() {
    let mut screen = listing(vec![row(1, "src/a.rs", true)]);
    letter(&mut screen, '3');
    let blocked = format!("{}the very end", "a reason that goes on ".repeat(12));
    answer(&mut screen, FixCheck::Blocked { blocked });
    let mut app = app(screen);
    for _ in 0..80 {
        press(super::screen(&mut app), KeyCode::Down);
        if drawn(&mut app, (40, 10)).contains("very end") {
            return;
        }
    }
    panic!("{}", drawn(&mut app, (40, 10)));
}

#[test]
fn a_long_path_gives_way_to_the_words_and_the_reason() {
    let path = "src/lean/daemon/dispatch/code_review/view.rs";
    let mut failing = sent(row(1, path, false), Outcome::Failing, 1);
    failing.marked = true;
    let mut before = sent(row(2, path, false), Outcome::Left, 1);
    before.marked = true;
    let mut left = sent(row(3, path, false), Outcome::Left, 1);
    left.outcome_note = "the recheck agent exited with status 1".into();
    let mut stopped = sent(row(4, path, false), Outcome::Fixing, 1);
    stopped.outcome_note = "the plan stopped before it was done".into();
    let mut screen = listing(vec![failing, before, left, stopped]);
    letter(&mut screen, '3');
    answer(
        &mut screen,
        previewed(&[(1, "ready"), (2, "ready")], 2, "t1"),
    );
    let shown = [
        "view.rs:1",
        "still failing before",
        "view.rs:2",
        "left before",
        "view.rs:3",
        "the recheck agent exited with status 1",
        "view.rs:4",
        "the plan stopped before it was done",
    ];
    for width in [80, 60] {
        let text = drawn(&mut app(screen.clone()), (width, 24));
        assert_in_order(&text, &shown);
    }
}

#[test]
fn words_without_room_beside_the_place_take_the_row_below() {
    let path = "src/lean/daemon/dispatch/code_review/view.rs";
    let mut failing = sent(row(1, path, false), Outcome::Failing, 1);
    failing.marked = true;
    let mut left = sent(row(2, path, false), Outcome::Left, 1);
    left.marked = true;
    let mut screen = listing(vec![failing, left]);
    letter(&mut screen, '3');
    answer(
        &mut screen,
        previewed(&[(1, "ready"), (2, "ready")], 2, "t1"),
    );
    for width in [48, 40, 34] {
        let text = drawn(&mut app(screen.clone()), (width, 24));
        let shown = [
            "  [x] high",
            "view.rs:1",
            "still failing before",
            "  [x] high",
            "view.rs:2",
            "left before",
        ];
        assert_in_order(&text, &shown);
    }
}
