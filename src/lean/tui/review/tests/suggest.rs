//! The menu below a text field of the form, and the arrows through both.

use super::rendering::{lines, modes, themed};
use super::*;
use crate::lean::code_review::{Offered, Scope, Suggestion, Suggestions};
use crate::lean::tui::review::Kind;
use crate::lean::tui::tests::send_mouse;
use crossterm::event::{KeyEvent, MouseButton, MouseEventKind};
use std::time::Instant;

fn found(entries: &[(&str, &str)]) -> Suggestions {
    let entries = entries.iter().map(|(value, note)| Suggestion {
        value: (*value).into(),
        note: (*note).into(),
    });
    Suggestions {
        entries: entries.collect(),
        more: false,
    }
}

fn paths() -> Suggestions {
    found(&[
        ("src/", "3 files"),
        ("src/api/", "2 files"),
        ("src/api/login.rs", ""),
        ("src/api/zażółć/👩‍💻.rs", ""),
        ("README.md", ""),
    ])
}

fn revisions() -> Suggestions {
    found(&[
        ("HEAD", "current commit"),
        ("main", "branch"),
        ("v1.2", "tag"),
        ("4f1c2ab", "fix the login · 2 days ago"),
    ])
}

/// The form with `kind` chosen and what the daemon lists for it.
fn listing(kind: Kind, offered: Offered, found: Suggestions) -> ReviewScreen {
    let mut screen = ReviewScreen {
        held: Held::Nothing,
        ..Default::default()
    };
    screen.form.take_kind(kind);
    assert_eq!(screen.follow(), Act::Suggest(offered));
    let result = Ok(found);
    screen.apply(Reply::Suggested { offered, result });
    screen
}

fn on_path() -> ReviewScreen {
    let mut screen = listing(Kind::Path, Offered::Paths, paths());
    press(&mut screen, KeyCode::Down);
    assert_eq!(screen.form.focus, Some(Field::Path));
    screen
}

fn press(screen: &mut ReviewScreen, code: KeyCode) -> Act {
    screen.key(key_press(code), Instant::now(), false)
}

fn enter(text: &str, screen: &mut ReviewScreen) {
    for character in text.chars() {
        press(screen, KeyCode::Char(character));
    }
}

fn shown(screen: &ReviewScreen) -> Vec<String> {
    let form = &screen.form;
    let offered = form.offered().unwrap();
    (0..form.suggest.len())
        .filter_map(|row| form.suggest.entry(offered, row))
        .map(|entry| entry.value.clone())
        .collect()
}

fn text(screen: &ReviewScreen, field: Field) -> &str {
    &screen.form.text(field).text
}

fn in_app(screen: ReviewScreen) -> App {
    let mut app = opened();
    app.review = Some(ReviewScreen {
        visible: true,
        ..screen
    });
    app
}

#[test]
fn the_arrows_reach_every_field_and_come_back() {
    let mut screen = ReviewScreen {
        held: Held::Nothing,
        ..Default::default()
    };
    screen.form.take_kind(Kind::Range);
    let stops = [
        Some(Field::From),
        Some(Field::To),
        Some(Field::Topic),
        Some(Field::Reviewers),
        Some(Field::Trifles),
    ];
    for stop in stops {
        press(&mut screen, KeyCode::Down);
        assert_eq!(screen.form.focus, stop);
    }
    press(&mut screen, KeyCode::Down);
    assert_eq!(
        screen.form.focus,
        Some(Field::Trifles),
        "the last one stays"
    );
    for stop in stops.into_iter().rev().skip(1).chain([None, None]) {
        press(&mut screen, KeyCode::Up);
        assert_eq!(screen.form.focus, stop);
    }
}

#[test]
fn every_kind_with_a_field_asks_for_its_list_once() {
    let lists = [
        (Kind::Project, None),
        (Kind::Path, Some(Offered::Paths)),
        (Kind::Symbol, Some(Offered::Symbols)),
        (Kind::Commit, Some(Offered::Commits)),
        (Kind::Range, Some(Offered::Revisions)),
        (Kind::Uncommitted, None),
    ];
    let mut screen = ReviewScreen {
        held: Held::Nothing,
        ..Default::default()
    };
    for (kind, offered) in lists {
        screen.form.take_kind(kind);
        assert_eq!(screen.follow(), offered.map_or(Act::None, Act::Suggest));
        assert_eq!(screen.follow(), Act::None, "{kind:?} asked twice");
    }
}

#[test]
fn an_entry_is_chosen_with_the_arrows_and_enter() {
    let mut screen = on_path();
    assert_eq!(
        shown(&screen).len(),
        5,
        "all of them before anything is typed"
    );
    press(&mut screen, KeyCode::Down);
    press(&mut screen, KeyCode::Down);
    assert_eq!(press(&mut screen, KeyCode::Enter), Act::None);
    assert_eq!(text(&screen, Field::Path), "src/api/login.rs");
    assert!(!screen.form.choosing());
    assert_eq!(
        screen.form.scope(),
        Scope::Paths(vec!["src/api/login.rs".into()])
    );
    let check = press(&mut screen, KeyCode::Enter);
    assert!(matches!(check, Act::Check { .. }), "{check:?}");
}

#[test]
fn the_arrows_leave_the_menu_at_its_ends() {
    let mut screen = on_path();
    for _ in 0..4 {
        press(&mut screen, KeyCode::Down);
        assert_eq!(screen.form.focus, Some(Field::Path));
    }
    press(&mut screen, KeyCode::Down);
    assert_eq!(screen.form.focus, Some(Field::Topic));

    let mut screen = on_path();
    press(&mut screen, KeyCode::Up);
    assert_eq!(screen.form.focus, None);
}

#[test]
fn typing_narrows_the_menu_and_puts_the_best_match_first() {
    let mut screen = on_path();
    enter("api", &mut screen);
    assert_eq!(shown(&screen)[0], "src/api/");
    assert_eq!(shown(&screen).len(), 3);
    enter(" log", &mut screen);
    assert_eq!(shown(&screen), ["src/api/login.rs"]);
    press(&mut screen, KeyCode::Enter);
    assert_eq!(text(&screen, Field::Path), "src/api/login.rs");
}

#[test]
fn what_matches_no_entry_is_checked_as_typed() {
    let mut screen = listing(Kind::Range, Offered::Revisions, revisions());
    press(&mut screen, KeyCode::Down);
    enter("HEAD~3", &mut screen);
    assert_eq!(shown(&screen), [""; 0]);
    let check = press(&mut screen, KeyCode::Enter);
    assert!(matches!(check, Act::Check { .. }), "{check:?}");
}

#[test]
fn a_range_goes_on_to_its_end_once_the_start_is_chosen() {
    let mut screen = listing(Kind::Range, Offered::Revisions, revisions());
    press(&mut screen, KeyCode::Down);
    enter("v1", &mut screen);
    press(&mut screen, KeyCode::Enter);
    assert_eq!(screen.form.focus, Some(Field::To));
    enter("login", &mut screen);
    assert_eq!(shown(&screen), ["4f1c2ab"], "found by its subject");
    press(&mut screen, KeyCode::Enter);
    let range = Scope::Range {
        from: "v1.2".into(),
        to: "4f1c2ab".into(),
    };
    assert_eq!(screen.form.scope(), range);
}

#[test]
fn esc_closes_the_menu_before_it_hides_the_screen() {
    let mut screen = ReviewScreen {
        visible: true,
        ..on_path()
    };
    press(&mut screen, KeyCode::Esc);
    assert!(screen.visible && !screen.form.choosing());
    enter("s", &mut screen);
    assert!(screen.form.choosing(), "typing opens it again");
    press(&mut screen, KeyCode::Esc);
    press(&mut screen, KeyCode::Esc);
    assert!(!screen.visible);
}

#[test]
fn a_held_enter_that_chose_an_entry_does_not_go_on_to_start() {
    let mut screen = on_path();
    let start = Instant::now();
    let hold = |screen: &mut ReviewScreen, after: u64| {
        let at = start + Duration::from_millis(after);
        screen.key(KeyEvent::from(KeyCode::Enter), at, false)
    };
    assert_eq!(hold(&mut screen, 0), Act::None);
    let Act::Check { request, .. } = hold(&mut screen, 500) else {
        panic!("no check");
    };
    let result = Ok(preview());
    screen.apply(Reply::Checked { request, result });
    for after in (540..2400).step_by(40) {
        assert_eq!(hold(&mut screen, after), Act::None);
    }
}

#[test]
fn a_list_that_cannot_be_read_says_why_and_leaves_typing() {
    let mut screen = ReviewScreen {
        held: Held::Nothing,
        ..Default::default()
    };
    screen.form.take_kind(Kind::Commit);
    screen.follow();
    let result = Err("the project has no Git repository".into());
    let offered = Offered::Commits;
    screen.apply(Reply::Suggested { offered, result });
    press(&mut screen, KeyCode::Down);
    enter("4f1c", &mut screen);
    let mut app = in_app(screen);
    let drawn = lines(&mut app, (100, 30)).join("\n");
    for expected in [
        "Nothing to choose from: the project has no Git repository",
        "4f1c",
    ] {
        assert!(drawn.contains(expected), "{expected:?} missing in\n{drawn}");
    }
    // Chosen again, the kind asks once more.
    let screen = screen_of(&mut app);
    screen.form.take_kind(Kind::Commit);
    assert_eq!(screen.follow(), Act::Suggest(Offered::Commits));
}

fn screen_of(app: &mut App) -> &mut ReviewScreen {
    app.review.as_mut().unwrap()
}

#[test]
fn opening_the_screen_again_reads_the_lists_again() {
    let mut app = in_app(on_path());
    app.open_code_review();
    assert_eq!(screen_of(&mut app).follow(), Act::Suggest(Offered::Paths));
}

#[test]
fn the_menu_is_drawn_in_every_mode_and_a_click_takes_an_entry() {
    for size in [(160, 46), (80, 24), (40, 30), (40, 14)] {
        for theme in modes() {
            let mut app = in_app(on_path());
            let rows = themed(&mut app, size, theme);
            let row = rows.iter().position(|row| row.contains("src/api/ "));
            let row = row.unwrap_or_else(|| panic!("{size:?}: {rows:#?}"));
            let column = rows[row].find("src/api/").unwrap();
            let click = MouseEventKind::Down(MouseButton::Left);
            send_mouse(&mut app, click, (column as u16, row as u16));
            assert_eq!(text(screen_of(&mut app), Field::Path), "src/api/");
        }
    }
}

#[test]
fn the_cursor_stays_in_view_through_a_long_list() {
    let names: Vec<String> = (0..300).map(|at| format!("src/{at:03}.rs")).collect();
    let entries: Vec<(&str, &str)> = names.iter().map(|name| (name.as_str(), "")).collect();
    for size in [(160, 46), (80, 24), (40, 30), (30, 10), (12, 5)] {
        let mut screen = listing(Kind::Path, Offered::Paths, found(&entries));
        press(&mut screen, KeyCode::Down);
        let mut app = in_app(screen);
        for steps in [0, 1, 40, 200] {
            for _ in 0..steps {
                press(screen_of(&mut app), KeyCode::Down);
            }
            let at = screen_of(&mut app).form.suggest.cursor;
            let drawn = lines(&mut app, size).join("\n");
            let expected = format!("{at:03}.rs");
            assert!(drawn.contains(&expected), "{size:?} {expected}\n{drawn}");
        }
    }
}
