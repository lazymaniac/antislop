//! The view by file: what it reads, and what it lists under a file and under
//! the whole project.

use super::coverage::{READABLE, coverage, covered, listed, walk_to};
use super::findings::{finding, letter, page, press};
use super::*;
use crate::lean::code_review::CheckStatus::{self, Failed, NotApplicable, NotReached, Passed};
use crate::lean::tui::review::{Asked, FileCheck, FileRow};

fn file(path: &str, [failed, passed, not_applicable, not_reached]: [u64; 4]) -> FileRow {
    FileRow {
        path: path.into(),
        failed,
        passed,
        not_applicable,
        not_reached,
    }
}

/// A file with a failure, a clean one and one no agent has reached.
pub(super) fn file_rows() -> Vec<FileRow> {
    vec![
        file("src/lib.rs", [1, 1, 1, 1]),
        file("src/main.rs", [0, 94, 1, 0]),
        file(READABLE, [0, 0, 0, 40]),
    ]
}

fn check(check: &str, status: CheckStatus, note: &str, places: u64) -> FileCheck {
    FileCheck {
        check: check.into(),
        status,
        note: note.into(),
        places,
        fixed: 0,
    }
}

pub(super) fn file_checks() -> Vec<FileCheck> {
    vec![
        check("R033", NotApplicable, "no comparison in this file", 0),
        check("size:function_lines", Failed, "", 1),
        check("size:nesting", NotReached, "no such agent", 0),
        check("size:parameters", Passed, "", 0),
    ]
}

fn asked(screen: &mut ReviewScreen) -> Asked {
    match screen.follow() {
        Act::Files(asked) => asked,
        other => panic!("no files were asked for: {other:?}"),
    }
}

/// The view by file with its list read.
pub(super) fn by_file(review: ReviewInfo) -> ReviewScreen {
    let mut screen = coverage(review);
    letter(&mut screen, 'g');
    asked(&mut screen);
    screen.apply(Reply::Files(Ok(file_rows())));
    screen
}

/// Unfolds `path` and answers the read of its checks.
pub(super) fn open_file(screen: &mut ReviewScreen, path: &str) {
    if screen.coverage.files.rows.is_empty() {
        letter(screen, 'g');
        asked(screen);
        screen.apply(Reply::Files(Ok(file_rows())));
    }
    walk_to(screen, path);
    press(screen, KeyCode::Enter);
    assert!(matches!(screen.follow(), Act::FileChecks { .. }));
    screen.apply(Reply::FileChecks {
        path: path.into(),
        result: Ok(file_checks()),
    });
}

fn read_again(screen: &mut ReviewScreen, revision: u64) {
    let request = screen.next_read();
    let mut review = covered("running", 1);
    review.revision = revision;
    screen.apply(Reply::Read {
        request,
        result: Ok(Some(review)),
    });
}

#[test]
fn one_read_is_out_at_a_time_and_a_change_of_the_review_reads_again() {
    let mut screen = coverage(covered("running", 1));
    assert_eq!(screen.follow(), Act::None);
    letter(&mut screen, 'g');
    assert_eq!(asked(&mut screen).revision, 1);
    read_again(&mut screen, 2);
    assert_eq!(screen.follow(), Act::None, "a read is out");
    screen.apply(Reply::Files(Ok(file_rows())));
    assert_eq!(asked(&mut screen).revision, 2);
    screen.apply(Reply::Files(Ok(file_rows())));
    open_file(&mut screen, "src/lib.rs");
    assert_eq!(screen.follow(), Act::None);
    read_again(&mut screen, 3);
    assert_eq!(asked(&mut screen).revision, 3);
    screen.apply(Reply::Files(Ok(file_rows())));
    let again = screen.follow();
    assert!(matches!(&again, Act::FileChecks { path, .. } if path == "src/lib.rs"));
    // The rows stay while they are read again.
    assert!(listed(&screen).contains(&"src/lib.rs/size:nesting".into()));
    screen.abandon(&again);
    press(&mut screen, KeyCode::Char('1'));
    assert!(!matches!(
        screen.follow(),
        Act::Files(_) | Act::FileChecks { .. }
    ));
}

#[test]
fn a_failed_read_is_not_repeated_until_r() {
    let mut screen = coverage(covered("running", 1));
    letter(&mut screen, 'g');
    asked(&mut screen);
    screen.apply(Reply::Files(Err("daemon is gone".into())));
    assert_eq!(screen.follow(), Act::None);
    letter(&mut screen, 'r');
    asked(&mut screen);
}

#[test]
fn a_file_that_cannot_be_read_keeps_its_reason_while_others_are_read() {
    let mut screen = by_file(covered("complete", 1));
    for path in ["src/lib.rs", "src/main.rs"] {
        walk_to(&mut screen, path);
        press(&mut screen, KeyCode::Enter);
    }
    for path in ["src/lib.rs", "src/main.rs"] {
        assert!(matches!(screen.follow(), Act::FileChecks { .. }), "{path}");
        let result = match path {
            "src/lib.rs" => Err("daemon is gone".into()),
            _ => Ok(file_checks()),
        };
        screen.apply(Reply::FileChecks {
            path: path.into(),
            result,
        });
    }
    assert_eq!(screen.follow(), Act::None);
    assert_eq!(
        screen.coverage.files.failed.as_deref(),
        Some("daemon is gone")
    );
}

#[test]
fn the_filter_is_read_by_the_daemon() {
    let mut screen = by_file(covered("complete", 1));
    letter(&mut screen, 'f');
    press(&mut screen, KeyCode::Char(' '));
    press(&mut screen, KeyCode::Esc);
    letter(&mut screen, '/');
    screen.paste("lib");
    let wanted = asked(&mut screen);
    assert_eq!((wanted.states, wanted.text.as_str()), (vec![Failed], "lib"));
}

#[test]
fn what_belongs_to_no_file_stands_for_the_whole_project() {
    let mut screen = by_file(covered("complete", 1));
    let whole = |screen: &ReviewScreen| {
        let lines = listed(screen).into_iter();
        let lines = lines.filter_map(|line| line.strip_prefix("Scope/").map(str::to_owned));
        lines.collect::<Vec<_>>()
    };
    assert_eq!(whole(&screen), ["R054", "cmd:2", "cmd:1"]);
    // A size check joins them when its failure names no place.
    let mut unplaced = finding(9, "size:function_lines", "low", "x", 1);
    (unplaced.path, unplaced.revision) = (None, 2);
    screen.apply(Reply::Findings(Ok(page(vec![unplaced], false))));
    assert!(whole(&screen).contains(&"size:function_lines".into()));
    // Each file is folded; its own checks are read when it is opened.
    assert!(listed(&screen).contains(&"src/lib.rs".into()));
    open_file(&mut screen, "src/lib.rs");
    assert!(listed(&screen).contains(&"src/lib.rs/size:function_lines".into()));
}
