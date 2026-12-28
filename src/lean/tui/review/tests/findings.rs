//! What the findings tab lists, filters and marks, without an app around it.

use super::*;
use crate::lean::code_review::{Origin, Severity};
use crate::lean::tui::review::{Choice, Finding, FindingText, GroupKey, Line, Page};
use crossterm::event::{KeyEvent, KeyModifiers};
use std::time::Instant;

pub(super) fn finding(number: u32, check: &str, severity: &str, path: &str, line: u64) -> Finding {
    serde_json::from_value(json!({
        "id": format!("id{number}"), "number": number, "check": check,
        "origin": "judged", "severity": severity, "state": "open",
        "path": path, "line": line, "marked": false, "outcome": null,
        "revision": 1
    }))
    .unwrap()
}

/// `finding` with other values in some of its fields.
pub(super) fn with(finding: Finding, field: &str, value: &str) -> Finding {
    let mut finding = finding;
    match field {
        "state" => finding.state = serde_json::from_value(json!(value)).unwrap(),
        "outcome" => finding.outcome = Some(serde_json::from_value(json!(value)).unwrap()),
        "origin" => finding.origin = serde_json::from_value(json!(value)).unwrap(),
        other => panic!("unknown field {other}"),
    }
    finding
}

/// A finished review whose checks are a risk, a size rule and a command.
pub(super) fn named_review() -> ReviewInfo {
    serde_json::from_value(json!({
        "scope": "project", "state": "complete", "reason": null, "marked": 0,
        "results": [
            {"check": "R053", "source": {"risk": "implementation"},
             "text": "Path traversal How to check: follow the paths",
             "status": "failed", "findings": {"open": 3}},
            {"check": "size:function_lines", "source": "size", "text": "short",
             "status": "failed", "findings": {"note": 1}},
            {"check": "cmd:1", "source": "command", "text": "cargo test",
             "status": "failed", "findings": {"open": 1}}
        ],
        "files": 42, "skipped": 0, "unreadable": 0, "missing": 0
    }))
    .unwrap()
}

pub(super) fn page(findings: Vec<Finding>, more: bool) -> Page {
    Page { findings, more }
}

pub(super) fn listing(rows: Vec<Finding>) -> ReviewScreen {
    let review = named_review();
    let mut screen = ReviewScreen {
        held: Held::Review(Box::new(review.clone())),
        ..Default::default()
    };
    screen.findings.set_checks(&review.results);
    screen.findings.merge(page(rows, false));
    screen
}

pub(super) fn press(screen: &mut ReviewScreen, code: KeyCode) -> Act {
    screen.key(key_press(code), Instant::now(), false)
}

pub(super) fn letter(screen: &mut ReviewScreen, letter: char) -> Act {
    press(screen, KeyCode::Char(letter))
}

/// The groups as `name: numbers`, in their order.
fn groups(screen: &ReviewScreen) -> Vec<String> {
    let findings = &screen.findings;
    let numbers = |rows: &[usize]| {
        let numbers = rows.iter().map(|&row| findings.listing.rows[row].number);
        numbers.map(|number| number.to_string()).collect::<Vec<_>>()
    };
    let name = |key: &GroupKey| match key {
        GroupKey::Check(check) => check.clone(),
        GroupKey::File(path) => path.clone().unwrap_or_default(),
        GroupKey::NotChecked => "not tested".into(),
        GroupKey::Notes => "notes".into(),
        GroupKey::Outside => "outside".into(),
    };
    let groups = findings.index.groups.iter();
    groups
        .map(|group| {
            format!(
                "{}: {}",
                name(&group.key),
                numbers(&group.members).join(" ")
            )
        })
        .collect()
}

pub(super) fn shown(screen: &ReviewScreen) -> Vec<u32> {
    let findings = &screen.findings;
    let rows = findings
        .index
        .groups
        .iter()
        .flat_map(|group| &group.members);
    let mut numbers: Vec<u32> = rows.map(|&row| findings.listing.rows[row].number).collect();
    numbers.sort_unstable();
    numbers
}

pub(super) fn mixed() -> Vec<Finding> {
    let outside = with(
        finding(5, "cmd:1", "critical", "z.rs", 1),
        "state",
        "outside",
    );
    let note = finding(4, "size:function_lines", "low", "a.rs", 9);
    vec![
        finding(1, "R053", "medium", "b.rs", 7),
        finding(2, "R053", "high", "b.rs", 30),
        finding(3, "cmd:1", "high", "a.rs", 2),
        with(note, "state", "note"),
        outside,
        finding(6, "R053", "high", "b.rs", 4),
    ]
}

#[test]
fn groups_sort_by_severity_path_and_line_with_notes_and_outside_last() {
    let mut screen = listing(mixed());
    let by_check = ["cmd:1: 3", "R053: 6 2 1", "notes: 4", "outside: 5"];
    assert_eq!(groups(&screen), by_check);
    letter(&mut screen, 'g');
    let by_file = ["a.rs: 3", "b.rs: 6 2 1", "notes: 4", "outside: 5"];
    assert_eq!(groups(&screen), by_file);
    letter(&mut screen, 'g');
    assert_eq!(groups(&screen), by_check);
}

/// Checks `choice` in the filter menu.
fn choose(screen: &mut ReviewScreen, choice: Choice) {
    letter(screen, 'f');
    let menu = screen.findings.menu.as_ref().unwrap();
    let at = menu.choices.iter().position(|it| *it == choice).unwrap();
    for _ in 0..at {
        press(screen, KeyCode::Down);
    }
    letter(screen, ' ');
    press(screen, KeyCode::Esc);
}

#[test]
fn every_filter_of_the_menu_narrows_the_list_and_reset_shows_all() {
    let mut rows = mixed();
    rows[0] = with(rows[0].clone(), "origin", "command");
    rows[2].marked = true;
    let cases = [
        (Choice::Severity(Severity::High), vec![2, 3, 6]),
        (Choice::Origin(Origin::Command), vec![1]),
        (Choice::Source("size"), vec![4]),
        (Choice::Check("cmd:1".into()), vec![3, 5]),
        (Choice::Marked, vec![3]),
    ];
    for (choice, expected) in cases {
        let mut screen = listing(rows.clone());
        choose(&mut screen, choice.clone());
        assert_eq!(shown(&screen), expected, "{choice:?}");
        letter(&mut screen, 'f');
        letter(&mut screen, 'r');
        assert_eq!(shown(&screen), [1, 2, 3, 4, 5, 6]);
    }
}

#[test]
fn the_text_filter_is_kept_by_enter_and_cleared_by_escape() {
    let mut screen = listing(mixed());
    letter(&mut screen, '/');
    assert!(screen.typing());
    type_into(&mut screen, "A.RS");
    assert_eq!(shown(&screen), [3, 4]);
    press(&mut screen, KeyCode::Enter);
    assert!(!screen.typing());
    assert_eq!(shown(&screen), [3, 4]);
    press(&mut screen, KeyCode::Esc);
    assert_eq!(shown(&screen).len(), 6);
    assert!(screen.visible || screen.findings.filter.text.is_empty());
    letter(&mut screen, '/');
    screen.paste("traversal\n");
    assert_eq!(shown(&screen), [1, 2, 6]);
    press(&mut screen, KeyCode::Esc);
    assert_eq!(shown(&screen).len(), 6);
}

fn type_into(screen: &mut ReviewScreen, text: &str) {
    for character in text.chars() {
        letter(screen, character);
    }
}

#[test]
fn one_function_shows_the_findings_of_a_single_check() {
    let mut screen = listing(mixed());
    choose(&mut screen, Choice::Severity(Severity::Low));
    screen.findings.show_only_check("R053");
    assert_eq!(shown(&screen), [1, 2, 6]);
}

/// Moves to the finding, or to the group line that starts with `number`.
pub(super) fn go_to(screen: &mut ReviewScreen, number: u32) {
    press(screen, KeyCode::Home);
    while screen
        .findings
        .current()
        .is_none_or(|it| it.number != number)
    {
        press(screen, KeyCode::Down);
    }
}

fn text(id: &str, revision: u64) -> FindingText {
    serde_json::from_value(json!({
        "id": id, "revision": revision, "problem": "a \u{1b}[31mbad",
        "evidence": "seen", "suggestion": "fix it"
    }))
    .unwrap()
}

#[test]
fn the_texts_are_read_when_a_finding_is_opened_and_cleaned() {
    let mut screen = listing(mixed());
    go_to(&mut screen, 2);
    assert_eq!(screen.follow(), Act::None, "closed below 90 columns");
    press(&mut screen, KeyCode::Enter);
    let open = Act::Open { id: "id2".into() };
    assert_eq!(screen.follow(), open);
    assert_eq!(screen.follow(), Act::None);
    let result = Ok(text("id2", 1));
    screen.apply(Reply::Finding {
        id: "id2".into(),
        result,
    });
    assert_eq!(screen.follow(), Act::None);
    assert_eq!(
        screen.findings.detail.text.as_ref().unwrap().problem,
        "a bad"
    );
    let mut changed = finding(2, "R053", "high", "b.rs", 30);
    changed.revision = 4;
    screen.findings.merge(page(vec![changed], false));
    assert_eq!(screen.follow(), open, "a later revision is read again");
}

#[test]
fn below_90_columns_left_and_right_walk_the_findings_and_escape_returns() {
    let mut screen = listing(mixed());
    go_to(&mut screen, 3);
    press(&mut screen, KeyCode::Enter);
    assert!(screen.findings.covers_list());
    press(&mut screen, KeyCode::Right);
    assert_eq!(screen.findings.current().unwrap().number, 6);
    press(&mut screen, KeyCode::Left);
    assert_eq!(screen.findings.current().unwrap().number, 3);
    screen.visible = true;
    press(&mut screen, KeyCode::Esc);
    assert!(!screen.findings.covers_list() && screen.visible);
}

#[test]
fn from_90_columns_tab_changes_between_list_and_detail() {
    let mut screen = listing(mixed());
    screen.findings.wide = true;
    go_to(&mut screen, 3);
    press(&mut screen, KeyCode::Tab);
    press(&mut screen, KeyCode::Down);
    assert_eq!(screen.findings.current().unwrap().number, 3);
    assert_eq!(screen.findings.detail.scroll, 1);
    press(&mut screen, KeyCode::Tab);
    press(&mut screen, KeyCode::Down);
    assert!(matches!(
        screen.findings.index.lines[screen.findings.at],
        Line::Group(_)
    ));
}

#[test]
fn control_keys_are_left_to_the_screen() {
    let mut screen = listing(mixed());
    let key = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL);
    assert_eq!(screen.key(key, Instant::now(), false), Act::None);
    assert_eq!(screen.marked(), Some(0));
}

#[test]
fn findings_nobody_could_test_come_before_the_notes_and_may_be_marked() {
    let mut rows = mixed();
    let untested = finding(7, "R053", "high", "b.rs", 1);
    rows.push(with(untested, "state", "not_checked"));
    let mut screen = listing(rows);
    let by_check = [
        "cmd:1: 3",
        "R053: 6 2 1",
        "not tested: 7",
        "notes: 4",
        "outside: 5",
    ];
    assert_eq!(groups(&screen), by_check);
    let markable = screen.findings.index.groups[2].markable;
    assert_eq!(markable, 1);
    letter(&mut screen, 'g');
    assert_eq!(groups(&screen)[2], "not tested: 7");
}

#[test]
fn a_finding_is_found_by_every_check_that_reported_it() {
    let mut both = finding(1, "R053", "high", "a.rs", 1);
    both.also = vec!["cmd:1".into()];
    let mut screen = listing(vec![both, finding(2, "R053", "high", "a.rs", 9)]);
    screen.findings.show_only_check("cmd:1");
    assert_eq!(shown(&screen), [1]);
    screen.findings.show_only_check("R053");
    assert_eq!(shown(&screen), [1, 2]);
}
