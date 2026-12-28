//! The findings tab drawn, at the sizes and terminal modes it has to survive.

use super::findings::{finding, listing, named_review, with};
use super::rendering::{lines, modes, themed};
use super::*;
use crate::lean::code_review::FindingState;
use crate::lean::tui::review::Finding;
use crate::lean::tui::tests::key_ctrl;
use crate::lean::tui::theme::Theme;
use serde_json::Value;

const SIZES: [(u16, u16); 3] = [(12, 5), (80, 24), (120, 40)];

fn app_listing(rows: Vec<Finding>) -> App {
    let mut app = opened();
    *screen(&mut app) = ReviewScreen {
        visible: true,
        ..listing(rows)
    };
    app
}

fn key(app: &mut App, code: KeyCode) {
    app.key(key_press(code));
}

fn drawn(app: &mut App, size: (u16, u16)) -> String {
    lines(app, size).join("\n")
}

fn unicode_path(number: u32) -> String {
    format!("src/zażółć/👩‍💻/e\u{301}界{}.rs", number % 40)
}

fn many() -> Vec<Finding> {
    let severities = ["critical", "high", "medium", "low"];
    let rows = (1..=2500).map(|number| {
        let severity = severities[number as usize % 4];
        let check = if number % 3 == 0 { "cmd:1" } else { "R053" };
        let row = finding(
            number,
            check,
            severity,
            &unicode_path(number),
            number.into(),
        );
        if number % 7 == 0 {
            with(row, "outcome", "fixing")
        } else {
            row
        }
    });
    rows.collect()
}

/// Every view in turn, reached with keys alone.
const TOUR: [KeyCode; 23] = [
    KeyCode::Down,
    KeyCode::Char(' '),
    KeyCode::PageDown,
    KeyCode::End,
    KeyCode::Home,
    KeyCode::Char('g'),
    KeyCode::Char('z'),
    KeyCode::Char('z'),
    KeyCode::Down,
    KeyCode::Enter,
    KeyCode::Right,
    KeyCode::Down,
    KeyCode::Esc,
    KeyCode::Tab,
    // Below 90 columns Tab leads to the next tab.
    KeyCode::Char('1'),
    KeyCode::Char('f'),
    KeyCode::End,
    KeyCode::Down,
    KeyCode::Char(' '),
    KeyCode::Char('r'),
    KeyCode::Esc,
    KeyCode::Char('/'),
    KeyCode::Esc,
];

#[test]
fn every_view_of_2500_findings_draws_at_every_size_and_mode() {
    for size in SIZES {
        for theme in modes() {
            let mut app = app_listing(many());
            themed(&mut app, size, theme);
            for code in TOUR {
                key(&mut app, code);
                let rows = themed(&mut app, size, theme);
                assert_eq!(rows.len(), usize::from(size.1));
                assert!(screen(&mut app).visible, "{code:?} left the screen");
                assert!(rows[0].contains("marked"), "{code:?}: {rows:?}");
                assert_whole_graphemes(&rows);
            }
        }
    }
}

fn assert_whole_graphemes(rows: &[String]) {
    let drawn = rows.join("\n");
    let joined = drawn.matches("👩‍💻").count();
    assert_eq!(drawn.matches('👩').count(), joined, "{drawn}");
    assert_eq!(drawn.matches('💻').count(), joined, "{drawn}");
}

#[test]
fn a_small_terminal_keeps_count_three_rows_and_the_end_of_the_path() {
    let path = "src/lean/tui/a/very/long/way/to/clipboard.rs";
    let fixing = with(finding(2, "R053", "low", path, 9), "outcome", "fixing");
    let mut app = app_listing(vec![finding(1, "R053", "high", path, 88), fixing]);
    let rows = themed(&mut app, (12, 5), Theme::new(true, false));
    assert!(rows[0].contains("marked 0"), "{rows:?}");
    assert!(rows[1].starts_with(" ▼ [ ]"), "{rows:?}");
    assert!(rows[2].starts_with("▸[ ]H …"), "{rows:?}");
    assert!(rows[2].trim_end().ends_with("s:88"), "{rows:?}");
    assert!(rows[3].starts_with(" fixL …"), "{rows:?}");
    let ascii = themed(&mut app, (12, 5), Theme::new(true, true));
    assert!(ascii.join("").is_ascii(), "{ascii:?}");
}

fn marked_listing() -> App {
    let fixing = with(finding(3, "R053", "low", "c.rs", 1), "outcome", "waiting");
    let rows = vec![
        finding(1, "R053", "high", "src/input.rs", 229),
        finding(2, "R053", "high", "src/clipboard.rs", 88),
        fixing,
        finding(4, "cmd:1", "medium", "d.rs", 3),
    ];
    let mut app = app_listing(rows);
    key(&mut app, KeyCode::Char(' '));
    app
}

#[test]
fn the_list_shows_marks_and_groups() {
    let text = drawn(&mut marked_listing(), (80, 24));
    for part in [
        "Code review / project   finished 3/3 checks",
        "marked 1",
        "1 Findings 4",
        "2 Coverage 3/3",
        "3 Fix 1",
        "by check",
        "▼ [-] R053 Path traversal",
        "1 of 2",
        "   [x] high     src/clipboard.rs:88",
        "in fix low      c.rs:1",
        "space mark",
    ] {
        assert!(text.contains(part), "{part:?} missing in\n{text}");
    }
}

#[test]
fn marks_hidden_by_a_filter_are_named_while_there_is_room() {
    let mut app = marked_listing();
    screen(&mut app).findings.show_only_check("cmd:1");
    let text = drawn(&mut app, (80, 24));
    assert!(text.contains("marked 1 (1 hidden)"), "{text}");
    assert!(text.contains("filter: cmd:1"), "{text}");
    let narrow = lines(&mut app, (18, 24)).remove(0);
    assert!(narrow.contains("marked 1") && !narrow.contains("hidden"));
}

fn opened_detail(row: Finding, size: (u16, u16)) -> String {
    let id = row.id.clone();
    let untested = row.state == FindingState::NotChecked;
    let note = if untested { "No database here." } else { "" };
    let mut app = app_listing(vec![row]);
    drawn(&mut app, size);
    key(&mut app, KeyCode::Enter);
    let result = Ok(serde_json::from_value(json!({
        "id": id, "revision": 1, "problem": "The path is not checked.",
        "evidence": "join(name)", "suggestion": "Reject parent parts.",
        "outcome_note": note
    }))
    .unwrap());
    screen(&mut app).apply(Reply::Finding { id, result });
    drawn(&mut app, size)
}

#[test]
fn the_detail_shows_every_field_below_and_above_90_columns() {
    let origins = [
        ("judged", "judged, confirmed by a second agent"),
        ("measured", "measured"),
        ("command", "command"),
    ];
    for (origin, phrase) in origins {
        for size in [(80, 24), (120, 40)] {
            let row = finding(1, "R053", "high", "src/a.rs", 88);
            let text = opened_detail(with(row, "origin", origin), size);
            for part in [
                "[ ] high",
                "R053 Path traversal",
                phrase,
                "src/a.rs:88",
                "Problem",
                "The path is not checked.",
                "Evidence",
                "join(name)",
                "Suggested fix",
                "Reject parent parts.",
            ] {
                assert!(text.contains(part), "{part:?} at {size:?}:\n{text}");
            }
            let beside = text.contains("by check") && text.contains("▼ [ ]");
            assert_eq!(beside, size.0 >= 90, "{text}");
        }
    }
}

#[test]
fn the_detail_names_the_other_checks_and_why_nobody_could_test_it() {
    let mut row = finding(1, "R053", "high", "src/a.rs", 88);
    row.also = vec!["cmd:1".into(), "size:function_lines".into()];
    let text = opened_detail(row.clone(), (120, 40));
    let named = "Also found by: cargo test, Function lines";
    assert!(text.contains(named), "{text}");
    assert!(!text.contains("could not"), "{text}");

    let text = opened_detail(with(row, "state", "not_checked"), (120, 40));
    for part in [
        "judged, but a second agent could not test it",
        "Why it could not be tested",
        "Could not be tested: please judge them",
    ] {
        assert!(text.contains(part), "{part:?} missing in\n{text}");
    }
}

fn empty(review: Value) -> String {
    let mut app = app_listing(Vec::new());
    screen(&mut app).held = Held::Review(Box::new(serde_json::from_value(review).unwrap()));
    drawn(&mut app, (120, 40))
}

#[test]
fn an_empty_list_says_which_case_it_is() {
    let complete = json!({
        "scope": "project", "state": "complete", "reason": null, "marked": 0,
        "results": [{"check": "R053", "status": "passed", "findings": {}},
                    {"check": "R054", "status": "not_applicable", "findings": {}},
                    {"check": "R055", "status": "switched_off", "findings": {}}],
        "files": 42, "skipped": 0, "unreadable": 0, "missing": 0
    });
    let text = empty(complete.clone());
    let all = "+ No findings. All 2 checks have a result for 42 files.";
    assert!(text.contains(all), "{text}");
    let mut unread = complete;
    unread["unreadable"] = json!(3);
    unread["results"][0]["status"] = json!("not_reached");
    let text = empty(unread);
    let some = "? No findings so far. 1 of 2 checks were not reached; see 2 Coverage. \
                3 files could not be read.";
    assert!(text.contains(some), "{text}");
}

#[test]
fn a_list_that_is_not_read_or_is_filtered_says_so() {
    let mut app = app_listing(Vec::new());
    screen(&mut app).findings = Default::default();
    assert!(drawn(&mut app, (80, 24)).contains("Reading the findings"));
    let mut app = app_listing(vec![finding(1, "R053", "high", "a.rs", 1)]);
    screen(&mut app).findings.show_only_check("cmd:1");
    assert!(drawn(&mut app, (80, 24)).contains("No finding matches the filter."));
}

#[test]
fn a_new_review_info_names_its_checks() {
    let screen = listing(Vec::new());
    let titles = screen.findings.checks.values().map(|it| it.title.as_str());
    let titles: Vec<_> = titles.collect();
    assert_eq!(
        titles,
        ["R053 Path traversal", "cargo test", "Function lines"]
    );
    assert_eq!(named_review().checks_total(), 3);
}

#[test]
fn ctrl_y_copies_the_finding_under_the_cursor() {
    let mut app = app_listing(vec![finding(1, "R053", "high", "a.rs", 7)]);
    drawn(&mut app, (80, 24));
    app.key(key_ctrl('y'));
    let copied = app.pending_clipboard.as_deref();
    assert_eq!(copied, Some("F1 high R053 a.rs:7"));
}

#[test]
fn a_review_is_read_again_when_its_session_comes_back() {
    let mut app = app_listing(Vec::new());
    let first = app.conversation.clone();
    let reads = screen(&mut app).reads;
    app.open("another".into());
    app.open(first);
    assert_eq!(screen(&mut app).reads, reads + 1);
}
