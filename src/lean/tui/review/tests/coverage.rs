//! What the coverage tab lists, filters and asks for.

use super::coverage_files::open_file;
use super::findings::{finding, letter, page, press, with};
use super::*;
use crate::lean::tui::review::{CoverageKey, CoverageLine, Line, SkippedFile, Tab};

pub(super) const UNREADABLE: &str = "src/zażółć/👩‍💻/e\u{301}界.rs";
pub(super) const READABLE: &str = "src/ünï/модуль.rs";

/// One check in every state, from every kind of source.
pub(super) fn covered(state: &str, missing: u64) -> ReviewInfo {
    serde_json::from_value(json!({
        "scope": "project", "state": state, "reason": null, "marked": 0,
        "results": [
            {"check": "R033", "source": {"risk": "implementation"},
             "text": "Options compared How to check: compare", "status": "not_applicable",
             "note": "no comparison in these files", "findings": {}},
            {"check": "R054", "source": {"risk": "writing"}, "text": "Unsafe parsing",
             "status": "switched_off", "note": "", "findings": {}},
            {"check": "cmd:2", "source": "command", "text": "cargo clippy",
             "status": "not_reached", "note": "exit status: 127; log: /l\nno such command",
             "findings": {}},
            {"check": "cmd:1", "source": "command", "text": "cargo test", "status": "failed",
             "note": "exit status: 1; log: /l", "findings": {"outside": 5}},
            {"check": "size:function_lines", "source": "size", "text": "short",
             "status": "failed", "note": "", "findings": {"open": 12}, "files_left": 3},
            {"check": "size:parameters", "source": "size", "text": "few",
             "status": "passed", "note": "", "findings": {}}
        ],
        "files": 2, "skipped": 2, "unreadable": 1, "missing": missing, "revision": 1
    }))
    .unwrap()
}

pub(super) fn left_out() -> Vec<SkippedFile> {
    let file = |path: &str, reason: &str, unreadable: bool| SkippedFile {
        path: path.into(),
        reason: reason.into(),
        unreadable,
    };
    vec![
        file("assets/logo.bin", "binary file", false),
        file(UNREADABLE, "permission denied", true),
    ]
}

/// The tab with its findings listed and its skipped files read.
pub(super) fn coverage(review: ReviewInfo) -> ReviewScreen {
    let mut screen = ReviewScreen::default();
    let request = screen.next_read();
    screen.apply(Reply::Read {
        request,
        result: Ok(Some(review)),
    });
    let rows = vec![
        finding(1, "size:function_lines", "high", "src/lib.rs", 2),
        finding(2, "size:function_lines", "high", UNREADABLE, 1),
        with(
            finding(3, "cmd:1", "high", "other.rs", 1),
            "state",
            "outside",
        ),
        finding(4, "R053", "low", "src/lib.rs", 9),
        finding(5, "size:function_lines", "low", READABLE, 3),
    ];
    screen.apply(Reply::Findings(Ok(page(rows, false))));
    press(&mut screen, KeyCode::Char('2'));
    assert_eq!(screen.follow(), Act::Skipped);
    screen.apply(Reply::Skipped(Ok(left_out())));
    screen
}

/// Every line as `group` or `group/row`.
pub(super) fn listed(screen: &ReviewScreen) -> Vec<String> {
    let index = &screen.coverage.index;
    let name = |key: &CoverageKey| match key {
        CoverageKey::Risks(kind) => format!("Risks {kind}"),
        CoverageKey::File(path) => path.clone(),
        other => format!("{other:?}"),
    };
    let line = |line: &CoverageLine| match *line {
        CoverageLine::Group(at) => name(&index.groups[at].key),
        CoverageLine::Row(at, row) => {
            let group = &index.groups[at];
            format!("{}/{}", name(&group.key), group.rows[row].name)
        }
    };
    index.lines.iter().map(line).collect()
}

/// Moves the cursor to the line `wanted` with the keys.
pub(super) fn walk_to(screen: &mut ReviewScreen, wanted: &str) {
    press(screen, KeyCode::Home);
    for _ in 0..screen.coverage.index.lines.len() {
        if listed(screen)[screen.coverage.at] == wanted {
            return;
        }
        press(screen, KeyCode::Down);
    }
    panic!("{wanted} is not listed: {:?}", listed(screen));
}

#[test]
fn checks_are_grouped_by_source_and_unreadable_files_come_first() {
    let screen = coverage(covered("complete", 1));
    let expected = [
        "Skipped",
        &format!("Skipped/{UNREADABLE}"),
        "Skipped/assets/logo.bin",
        "Size",
        "Size/size:function_lines",
        "Size/size:parameters",
        "Commands",
        "Commands/cmd:2",
        "Commands/cmd:1",
        "Risks implementation",
        "Risks implementation/R033",
        // Every check of it is switched off, so it starts folded.
        "Risks writing",
    ];
    assert_eq!(listed(&screen), expected);
}

#[test]
fn the_skipped_files_are_read_once_per_review() {
    let mut screen = coverage(covered("complete", 1));
    assert_eq!(screen.follow(), Act::None);
    let request = screen.next_read();
    screen.apply(Reply::Read {
        request,
        result: Ok(Some(covered("running", 1))),
    });
    press(&mut screen, KeyCode::Char('1'));
    press(&mut screen, KeyCode::Char('2'));
    assert_eq!(screen.follow(), Act::None);
    let request = screen.next_read();
    screen.apply(Reply::Read {
        request,
        result: Ok(Some(covered("complete", 1))),
    });
    press(&mut screen, KeyCode::Char('n'));
    screen.started(Ok(Some(covered("running", 1))));
    press(&mut screen, KeyCode::Char('2'));
    assert_eq!(screen.follow(), Act::Skipped);
}

#[test]
fn z_folds_f_filters_by_state_and_slash_by_text() {
    let mut screen = coverage(covered("complete", 1));
    walk_to(&mut screen, "Size/size:parameters");
    letter(&mut screen, 'z');
    assert_eq!(listed(&screen)[screen.coverage.at], "Size");
    assert!(!listed(&screen).contains(&"Size/size:parameters".into()));
    press(&mut screen, KeyCode::Enter);
    assert!(listed(&screen).contains(&"Size/size:parameters".into()));

    letter(&mut screen, 'f');
    press(&mut screen, KeyCode::Char(' '));
    press(&mut screen, KeyCode::Esc);
    let failed = [
        "Size",
        "Size/size:function_lines",
        "Commands",
        "Commands/cmd:1",
    ];
    assert_eq!(listed(&screen), failed);
    press(&mut screen, KeyCode::Esc);
    assert!(screen.coverage.filter.is_empty() && listed(&screen).len() > 4);

    letter(&mut screen, '/');
    assert!(screen.typing());
    screen.paste("no such");
    press(&mut screen, KeyCode::Enter);
    let found = listed(&screen);
    assert!(found.contains(&"Commands/cmd:2".into()), "{found:?}");
    assert!(!found.contains(&"Commands/cmd:1".into()), "{found:?}");
}

#[test]
fn enter_on_a_failed_check_shows_exactly_its_findings() {
    for (grouping, line) in [
        (false, "Size/size:function_lines"),
        (true, "src/lib.rs/size:function_lines"),
    ] {
        let mut screen = coverage(covered("complete", 1));
        press(&mut screen, KeyCode::Char('1'));
        // Another filter and a fold from before.
        letter(&mut screen, '/');
        screen.paste("lib.rs:9");
        press(&mut screen, KeyCode::Enter);
        letter(&mut screen, 'z');
        press(&mut screen, KeyCode::Char('2'));
        if grouping {
            open_file(&mut screen, "src/lib.rs");
        }
        walk_to(&mut screen, line);
        press(&mut screen, KeyCode::Enter);
        assert_eq!(screen.tab, Tab::Findings);
        assert_eq!(shown(&screen), [1, 2, 5], "{line}");
        assert_eq!(screen.findings.filter.describe(), "size:function_lines");
        press(&mut screen, KeyCode::Esc);
        assert_eq!(shown(&screen), [1, 2, 3, 4, 5], "{line}");
    }
}

fn shown(screen: &ReviewScreen) -> Vec<u32> {
    let findings = &screen.findings;
    let lines = findings.index.lines.iter();
    let rows = lines.filter_map(|line| match line {
        Line::Finding(row) => Some(*row),
        Line::Group(_) => None,
    });
    let mut numbers: Vec<u32> = rows.map(|row| findings.listing.rows[row].number).collect();
    numbers.sort_unstable();
    numbers
}

#[test]
fn enter_on_any_other_row_shows_it_in_full_and_escape_returns() {
    for line in [
        "Commands/cmd:2",
        "Size/size:parameters",
        "Skipped/assets/logo.bin",
    ] {
        let mut screen = coverage(covered("complete", 1));
        screen.visible = true;
        walk_to(&mut screen, line);
        press(&mut screen, KeyCode::Enter);
        assert_eq!(screen.coverage.open, Some(0), "{line}");
        assert_eq!(screen.tab, Tab::Coverage);
        press(&mut screen, KeyCode::Down);
        assert_eq!(screen.coverage.open, Some(1), "{line}");
        press(&mut screen, KeyCode::Esc);
        assert!(screen.visible && screen.coverage.open.is_none(), "{line}");
    }
}
