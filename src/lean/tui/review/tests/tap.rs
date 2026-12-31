//! Taps on the lines of the tabs, on their checkboxes and on the hints.

use super::coverage::{coverage, covered};
use super::coverage_drawn::app;
use super::findings::{finding, letter, listing, page, press, with};
use super::rendering::{modes, themed};
use super::*;
use crate::lean::tui::review::{Finding, Findings, Grouping, Tab};
use crate::lean::tui::tests::send_mouse;
use crate::lean::tui::theme::Theme;
use crossterm::event::{MouseButton, MouseEventKind};
use unicode_width::UnicodeWidthStr;

const PHONE: (u16, u16) = (48, 34);
const WIDE: (u16, u16) = (120, 40);
const DOWN: MouseEventKind = MouseEventKind::Down(MouseButton::Left);
const DRAG: MouseEventKind = MouseEventKind::Drag(MouseButton::Left);
const UP: MouseEventKind = MouseEventKind::Up(MouseButton::Left);

fn plain() -> Theme {
    modes()[0]
}

fn tap_at(app: &mut App, at: (u16, u16)) {
    send_mouse(app, DOWN, at);
    send_mouse(app, UP, at);
}

/// Where the drawn screen shows `label`.
fn place(app: &mut App, size: (u16, u16), label: &str, theme: Theme) -> (u16, u16) {
    let lines = themed(app, size, theme);
    let found = (0..).zip(&lines).find_map(|(row, line)| {
        let at = line.find(label)?;
        Some((line[..at].width() as u16, row))
    });
    found.unwrap_or_else(|| panic!("no {label:?} in\n{}", lines.join("\n")))
}

fn tap(app: &mut App, size: (u16, u16), label: &str) {
    let at = place(app, size, label, plain());
    tap_at(app, at);
}

fn findings(app: &mut App) -> &mut Findings {
    &mut screen(app).findings
}

fn current(app: &mut App) -> Option<u32> {
    findings(app).current().map(|finding| finding.number)
}

fn marked(app: &mut App) -> Vec<u32> {
    let findings = findings(app);
    let rows = findings.listing.rows.iter();
    let marked = rows.filter(|row| findings.marks.shown(row));
    marked.map(|row| row.number).collect()
}

fn listed() -> App {
    app(listing(vec![
        finding(1, "R053", "high", "src/one.rs", 11),
        finding(2, "R053", "high", "src/two.rs", 22),
        finding(3, "R054", "low", "src/three.rs", 33),
        with(
            finding(4, "R054", "low", "src/four.rs", 44),
            "state",
            "outside",
        ),
    ]))
}

#[test]
fn a_tap_chooses_a_finding_and_the_next_one_opens_it() {
    for theme in modes() {
        let mut app = listed();
        let tap = |app: &mut App, label| {
            let at = place(app, PHONE, label, theme);
            tap_at(app, at);
        };
        tap(&mut app, "two.rs");
        assert_eq!(current(&mut app), Some(2));
        assert!(!findings(&mut app).reading());
        tap(&mut app, "two.rs");
        assert!(findings(&mut app).covers_list());
        tap(&mut app, "esc back");
        assert!(!findings(&mut app).reading());
        tap(&mut app, "three.rs");
        assert_eq!(current(&mut app), Some(3));
        assert_eq!(marked(&mut app), [0; 0]);
    }
}

#[test]
fn beside_the_detail_a_tap_brings_the_keys_back_to_the_list() {
    // The detail names the file too.
    const ONE: &str = "high     src/one.rs";
    let mut app = listed();
    // The cursor starts there.
    tap(&mut app, WIDE, ONE);
    assert!(findings(&mut app).detail.focus);
    tap(&mut app, WIDE, ONE);
    assert!(!findings(&mut app).detail.focus);
    tap(&mut app, WIDE, ONE);
    tap(&mut app, WIDE, "two.rs");
    assert!(!findings(&mut app).detail.focus);
    assert_eq!(current(&mut app), Some(2));
}

#[test]
fn a_tap_on_a_checkbox_marks_and_opens_nothing() {
    for size in [(30, 20), PHONE, WIDE] {
        let mut app = listed();
        let checkbox = |app: &mut App, line: &str| {
            let (_, row) = place(app, size, line, plain());
            let line = &themed(app, size, plain())[usize::from(row)];
            let before = line.find('[').unwrap();
            tap_at(app, (line[..before].width() as u16 + 1, row));
        };
        checkbox(&mut app, "two.rs:22");
        assert_eq!(marked(&mut app), [2], "{size:?}");
        checkbox(&mut app, "three.rs:33");
        assert_eq!((current(&mut app), marked(&mut app)), (Some(3), vec![2, 3]));
        checkbox(&mut app, "two.rs:22");
        assert_eq!(marked(&mut app), [3], "{size:?}");
        assert!(!findings(&mut app).reading());
    }
}

#[test]
fn a_group_folds_with_one_tap_and_its_checkbox_marks_all_of_it() {
    let mut app = listed();
    tap(&mut app, PHONE, "[ ] R053");
    assert_eq!(marked(&mut app), [1, 2]);
    let lines = findings(&mut app).index.lines.len();
    tap(&mut app, PHONE, "R053");
    assert_eq!(findings(&mut app).index.lines.len(), lines - 2);
    tap(&mut app, PHONE, "R053");
    assert_eq!(findings(&mut app).index.lines.len(), lines);
}

/// It has no checkbox, so its whole line only chooses it.
#[test]
fn a_finding_outside_the_scope_is_chosen_but_not_marked() {
    let mut app = listed();
    let (_, row) = place(&mut app, PHONE, "four.rs", plain());
    tap_at(&mut app, (4, row));
    assert_eq!(current(&mut app), Some(4));
    assert_eq!(screen(&mut app).hint, None);
}

#[test]
fn the_checkbox_of_an_open_finding_takes_a_tap_too() {
    let mut app = listed();
    tap(&mut app, PHONE, "one.rs");
    assert!(findings(&mut app).covers_list());
    tap(&mut app, PHONE, "[ ] high");
    assert_eq!(marked(&mut app), [1]);
    assert!(findings(&mut app).covers_list());
    // Beside the list, the detail is the last one with a checkbox.
    let mut app = listed();
    let lines = themed(&mut app, WIDE, plain());
    let (row, line) = (0..)
        .zip(&lines)
        .find(|(_, line)| line.matches("[ ]").count() == 2)
        .unwrap();
    let column = line[..line.rfind("[ ]").unwrap()].width() as u16;
    tap_at(&mut app, (column, row));
    assert_eq!(marked(&mut app), [1]);
}

/// The text under the pointer is selected instead, as anywhere else.
#[test]
fn dragging_over_a_finding_selects_its_text_and_chooses_nothing() {
    let mut app = listed();
    let at = place(&mut app, PHONE, "two.rs", plain());
    send_mouse(&mut app, DOWN, at);
    send_mouse(&mut app, DRAG, (at.0 + 5, at.1));
    send_mouse(&mut app, UP, (at.0 + 5, at.1));
    assert_eq!(app.text_selection.text().as_deref(), Some("two.rs"));
    assert_eq!(current(&mut app), Some(1));
}

/// The tap that opened the screen ends on it, and the list may move under a
/// finger.
#[test]
fn a_release_without_its_press_or_over_a_changed_list_does_nothing() {
    let mut app = listed();
    let at = place(&mut app, PHONE, "two.rs", plain());
    send_mouse(&mut app, UP, at);
    assert_eq!(current(&mut app), Some(1));
    send_mouse(&mut app, DOWN, at);
    let new = finding(5, "R053", "critical", "src/new.rs", 5);
    screen(&mut app).apply(Reply::Findings(Ok(page(vec![new], false))));
    // The finding of the cursor came under the finger, where a tap opens it.
    themed(&mut app, PHONE, plain());
    send_mouse(&mut app, UP, at);
    assert_eq!(current(&mut app), Some(1));
    assert!(!findings(&mut app).reading());
}

/// A stored mark makes the screen read the finding again, and that answer may
/// come while the finger of the next tap is down.
#[test]
fn a_tap_counts_when_what_it_is_on_is_read_again_meanwhile() {
    let mut app = listed();
    let at = place(&mut app, PHONE, "[ ] high     src/two.rs", plain());
    tap_at(&mut app, at);
    assert_eq!(marked(&mut app), [2]);
    themed(&mut app, PHONE, plain());
    send_mouse(&mut app, DOWN, at);
    let stored = Finding {
        marked: true,
        revision: 9,
        ..finding(2, "R053", "high", "src/two.rs", 22)
    };
    screen(&mut app).apply(Reply::Findings(Ok(page(vec![stored], false))));
    themed(&mut app, PHONE, plain());
    send_mouse(&mut app, UP, at);
    assert_eq!(marked(&mut app), [0; 0]);
}

#[test]
fn the_fix_tab_opens_a_finding_and_unmarks_it() {
    let mut app = app(super::fix::ready(3));
    let shown = |app: &mut App| screen(app).finding_at_cursor().map(|it| it.number);
    tap(&mut app, PHONE, "a.rs:2");
    assert_eq!(shown(&mut app), Some(2));
    assert!(!screen(&mut app).fix.detail.open);
    tap(&mut app, PHONE, "a.rs:2");
    assert!(screen(&mut app).fix.detail.open);
    tap(&mut app, PHONE, "esc back");
    assert!(!screen(&mut app).fix.detail.open);
    tap(&mut app, PHONE, "[x]");
    assert_eq!(marked(&mut app), [2, 3]);
}

#[test]
fn the_coverage_tab_folds_a_group_and_shows_the_findings_of_a_failed_check() {
    let mut screen_ = coverage(covered("complete", 1));
    letter(&mut screen_, '2');
    press(&mut screen_, KeyCode::Home);
    let mut app = app(screen_);
    let lines = |app: &mut App| screen(app).coverage.index.lines.len();
    let all = lines(&mut app);
    tap(&mut app, WIDE, "Project commands");
    assert_eq!(lines(&mut app), all - 2);
    tap(&mut app, WIDE, "Project commands");
    tap(&mut app, WIDE, "cargo test");
    assert_eq!(screen(&mut app).tab, Tab::Coverage);
    tap(&mut app, WIDE, "cargo test");
    assert_eq!(screen(&mut app).tab, Tab::Findings);
}

#[test]
fn a_tap_on_the_coverage_tab_does_nothing_when_another_check_moved_there() {
    let mut screen_ = coverage(covered("running", 1));
    letter(&mut screen_, '2');
    let mut app = app(screen_);
    let at = place(&mut app, WIDE, "cargo clippy", plain());
    send_mouse(&mut app, DOWN, at);
    let mut review = covered("running", 1);
    review.results.retain(|check| check.check != "cmd:2");
    let request = screen(&mut app).next_read();
    let result = Ok(Some(review));
    screen(&mut app).apply(Reply::Read { request, result });
    let (_, row) = place(&mut app, WIDE, "cargo test", plain());
    assert_eq!(row, at.1);
    let before = screen(&mut app).coverage.clone();
    send_mouse(&mut app, UP, at);
    assert_eq!(screen(&mut app).coverage, before);
}

#[test]
fn a_tap_on_a_hint_presses_its_key() {
    let mut app = listed();
    tap(&mut app, WIDE, "g by file");
    assert_eq!(findings(&mut app).grouping, Grouping::File);
    tap(&mut app, WIDE, "f filter");
    assert!(findings(&mut app).menu.is_some());
    tap(&mut app, WIDE, "esc close");
    assert!(findings(&mut app).menu.is_none());
    tap(&mut app, WIDE, "/ text");
    assert!(findings(&mut app).searching);
    tap(&mut app, WIDE, "Esc clear");
    // Of two keys each has its own columns.
    let before = findings(&mut app).at;
    let (up, row) = place(&mut app, WIDE, "↑/↓ move", plain());
    tap_at(&mut app, (up + 2, row));
    assert_eq!(findings(&mut app).at, before + 1);
    tap(&mut app, WIDE, "↑/↓ move");
    assert_eq!(findings(&mut app).at, before);
    tap(&mut app, WIDE, "esc hide");
    assert!(!app.review_visible());
}

/// Nothing of the last frame is there to be hit any more.
#[test]
fn a_terminal_too_small_to_draw_in_takes_no_tap() {
    let mut app = listed();
    let at = place(&mut app, (30, 20), "two.rs", plain());
    themed(&mut app, (11, 4), plain());
    tap_at(&mut app, at);
    assert_eq!(current(&mut app), Some(1));
}
