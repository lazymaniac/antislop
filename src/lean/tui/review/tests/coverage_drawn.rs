//! The drawn coverage tab at the sizes and terminal modes it has to survive.

use super::coverage::{READABLE, UNREADABLE, coverage, covered, walk_to};
use super::coverage_files::{by_file, open_file};
use super::findings::{letter, press};
use super::rendering::{modes, themed};
use super::*;
use crate::lean::code_review::CheckStatus;
use crate::lean::tui::review::FileRow;
use crate::lean::tui::theme::Theme;

pub(super) fn app(screen: ReviewScreen) -> App {
    let mut app = opened();
    let mut screen = screen;
    screen.visible = true;
    app.review = Some(screen);
    app
}

pub(super) fn drawn(app: &mut App, size: (u16, u16)) -> String {
    themed(app, size, Theme::new(false, false)).join("\n")
}

fn assert_drawn(text: &str, expected: &[&str]) {
    for part in expected {
        assert!(text.contains(part), "{part:?} missing in\n{text}");
    }
}

#[test]
fn every_state_is_a_word_of_its_own_with_its_reason_by_check_and_by_file() {
    let mut app = app(coverage(covered("complete", 1)));
    let words = [
        "✕ FAILED",
        "✓ passed",
        "− n/a",
        "? not reached",
        "switched off in antislop.toml",
        "no comparison in these files",
        "no such command",
        "12 places",
        "0 in scope, 5 outside",
        "permission denied",
        "binary file",
    ];
    let text = drawn(&mut app, (120, 40));
    assert_drawn(&text, &words);
    assert_drawn(
        &text,
        &[
            "2 failed   1 passed   1 n/a   1 not reached   1 switched off",
            "Code review / project   finished 4/5 checks",
            "Unreadable and skipped files",
            "Project commands",
            "Risks: writing",
            "ctrl+r continue",
        ],
    );
    assert!(!text.contains("ctrl+x stop"), "{text}");
}

#[test]
fn by_file_the_states_keep_their_words_and_reasons() {
    let mut screen = by_file(covered("complete", 1));
    open_file(&mut screen, "src/lib.rs");
    let mut app = app(screen);
    let text = drawn(&mut app, (120, 40));
    assert_drawn(
        &text,
        &[
            "✕ FAILED",
            "✓ passed",
            "− n/a",
            "? not reached",
            "switched off R054",
            "in antislop.toml",
            "no comparison in this file",
            "no such agent",
            "1 place",
            "permission denied",
            "binary file",
            "Whole project",
            READABLE,
        ],
    );
}

#[test]
fn a_clean_and_an_unreached_file_differ_in_their_words() {
    let mut app = app(by_file(covered("complete", 1)));
    let text = drawn(&mut app, (120, 40));
    let line = |path: &str| {
        let found = text.lines().find(|line| line.contains(path));
        found.unwrap_or_else(|| panic!("{path} missing in\n{text}"))
    };
    assert!(line("src/lib.rs").contains("1 failed, 1 not reached"));
    assert!(line("src/main.rs").contains("no findings, 95 checks"));
    assert!(line(READABLE).contains("40 checks not reached"));
    for (path, word) in [("lib.rs", "FAIL"), ("main.rs", "ok"), (".rs", "?")] {
        walk_to(screen(&mut app), &full(path));
        let marked = drawn(&mut app, (31, 24));
        assert!(marked.contains(&format!("▸{word} ")), "{marked}");
    }
}

fn full(path: &str) -> String {
    match path {
        "lib.rs" => "src/lib.rs".into(),
        "main.rs" => "src/main.rs".into(),
        _ => READABLE.into(),
    }
}

#[test]
fn files_still_to_reach_follow_the_reason() {
    let mut review = covered("stopped", 1);
    let unreached = review
        .results
        .iter_mut()
        .find(|check| check.check == "R033");
    let unreached = unreached.unwrap();
    unreached.status = CheckStatus::NotReached;
    (unreached.note, unreached.files_left) = ("stopped by you".into(), 25);
    let mut app = app(coverage(review));
    let text = drawn(&mut app, (80, 24));
    assert_drawn(
        &text,
        &["stopped by you, 25 files left", "12 places, 3 files left"],
    );
    walk_to(screen(&mut app), "Risks implementation/R033");
    press(screen(&mut app), KeyCode::Enter);
    assert_drawn(&drawn(&mut app, (80, 24)), &["25 files left"]);
}

#[test]
fn two_and_a_half_thousand_files_are_listed_at_every_size() {
    for size in [(12, 5), (80, 24), (120, 40)] {
        let mut screen = coverage(covered("complete", 1));
        letter(&mut screen, 'g');
        screen.follow();
        let file = |at: u32| FileRow {
            path: format!("src/{at:04}.rs"),
            failed: 0,
            passed: 9,
            not_applicable: 0,
            not_reached: 0,
        };
        screen.apply(Reply::Files(Ok((0..2500).map(file).collect())));
        press(&mut screen, KeyCode::End);
        let mut app = app(screen);
        let rows = themed(&mut app, size, Theme::new(false, false));
        let cursor = format!("{}▸", margin(size));
        let marked = rows.iter().find(|row| row.starts_with(&cursor));
        assert!(marked.is_some_and(|row| row.contains("99.rs")), "{rows:?}");
    }
}

#[test]
fn a_switched_off_row_says_so_in_a_group_that_is_open() {
    let mut app = app(coverage(covered("running", 1)));
    walk_to(screen(&mut app), "Risks writing");
    press(screen(&mut app), KeyCode::Enter);
    let text = drawn(&mut app, (80, 24));
    assert_drawn(&text, &["switched off R054", "ctrl+x stop"]);
    assert!(!text.contains("ctrl+r"), "{text}");
}

#[test]
fn a_reason_is_read_in_full_with_enter() {
    let mut app = app(coverage(covered("complete", 1)));
    walk_to(screen(&mut app), "Commands/cmd:2");
    press(screen(&mut app), KeyCode::Enter);
    let text = drawn(&mut app, (80, 24));
    assert_drawn(
        &text,
        &[
            "cargo clippy",
            "exit status: 127; log: /l",
            "no such command",
        ],
    );
}

#[test]
fn a_narrow_terminal_uses_the_short_words() {
    let mut app = app(coverage(covered("complete", 1)));
    for (line, word) in [
        ("Size/size:function_lines", "▸FAIL Funct"),
        ("Size/size:parameters", "▸ok   Param"),
        ("Risks implementation/R033", "▸n/a  R033"),
        ("Commands/cmd:2", "▸?    cargo"),
    ] {
        walk_to(screen(&mut app), line);
        assert_drawn(&drawn(&mut app, (12, 5)), &[word]);
    }
    walk_to(screen(&mut app), "Risks writing");
    press(screen(&mut app), KeyCode::Enter);
    press(screen(&mut app), KeyCode::Down);
    assert_drawn(&drawn(&mut app, (12, 5)), &["▸off  R054"]);
}

#[test]
fn every_row_is_reached_by_keyboard_at_every_size_and_mode() {
    for size in [(12, 5), (80, 24), (120, 40)] {
        for theme in modes() {
            let mut app = app(coverage(covered("running", 1)));
            walk(&mut app, size, theme);
            let mut files = by_file(covered("running", 1));
            open_file(&mut files, "src/lib.rs");
            walk(&mut self::app(files), size, theme);
        }
    }
}

/// What stands left of the lists.
fn margin((width, _): (u16, u16)) -> &'static str {
    if width < 72 { "" } else { " " }
}

/// Every line in turn, each drawn with the cursor on it.
fn walk(app: &mut App, size: (u16, u16), theme: Theme) {
    press(screen(app), KeyCode::Home);
    for at in 0..screen(app).coverage.index.lines.len() {
        assert_eq!(screen(app).coverage.at, at, "{size:?}");
        let rows = themed(app, size, theme);
        let marker = theme.chrome("▸");
        let cursor = format!("{}{marker}", margin(size));
        let marked = |row: &String| row.starts_with(&cursor);
        assert!(rows.iter().any(marked), "{size:?} {rows:?}");
        assert!(
            !theme.ascii || rows.iter().all(|row| ascii(row)),
            "{rows:?}"
        );
        press(screen(app), KeyCode::Down);
    }
}

/// Only the paths of the test are not ASCII.
fn ascii(row: &str) -> bool {
    let own = |found| UNREADABLE.contains(found) || READABLE.contains(found);
    row.chars()
        .all(|found: char| found.is_ascii() || own(found))
}

#[test]
fn the_menu_and_the_text_filter_are_drawn() {
    let mut app = app(coverage(covered("complete", 1)));
    letter(screen(&mut app), 'f');
    let text = drawn(&mut app, (80, 24));
    assert_drawn(
        &text,
        &["State (none = all)", "▸[ ] failed", "[ ] switched off"],
    );
    press(screen(&mut app), KeyCode::Char(' '));
    press(screen(&mut app), KeyCode::Esc);
    assert_drawn(&drawn(&mut app, (80, 24)), &["filter: failed"]);
    letter(screen(&mut app), '/');
    screen(&mut app).paste("zzz");
    let text = drawn(&mut app, (80, 24));
    assert_drawn(&text, &["/zzz", "No check matches the filter."]);
}
