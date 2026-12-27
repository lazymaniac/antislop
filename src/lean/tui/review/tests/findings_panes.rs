//! When the detail closes, so that no key is left without a pane to act on.

use super::findings::{finding, go_to, letter, listing, mixed, page, press, with};
use super::*;
use crate::lean::tui::review::Line;

fn on_group(screen: &ReviewScreen) -> bool {
    matches!(
        screen.findings.index.lines[screen.findings.at],
        Line::Group(_)
    )
}

/// The screen reading a finding, below 90 columns or from there on.
fn reading(wide: bool) -> ReviewScreen {
    let mut screen = listing(mixed());
    screen.findings.wide = wide;
    go_to(&mut screen, 2);
    press(&mut screen, KeyCode::Enter);
    assert!(screen.findings.reading());
    screen
}

#[test]
fn folding_while_reading_returns_to_the_list() {
    for wide in [false, true] {
        let mut screen = reading(wide);
        letter(&mut screen, 'z');
        assert!(on_group(&screen) && !screen.findings.reading(), "{wide}");
        letter(&mut screen, 'z');
        press(&mut screen, KeyCode::Down);
        assert!(!on_group(&screen), "{wide}");
        assert!(!screen.findings.reading(), "{wide}: opened without Enter");
    }
}

#[test]
fn a_reload_that_removes_the_finding_being_read_closes_the_detail() {
    for wide in [false, true] {
        let mut screen = reading(wide);
        let mut fixed = with(finding(2, "R053", "high", "b.rs", 30), "outcome", "fixed");
        fixed.revision = 2;
        screen.findings.merge(page(vec![fixed], false));
        assert!(!screen.findings.reading(), "{wide}");
        assert!(!screen.findings.detail.open && !screen.findings.detail.focus);
    }
}

#[test]
fn tab_does_not_give_the_keys_to_the_detail_of_a_group_line() {
    let mut screen = listing(mixed());
    screen.findings.wide = true;
    press(&mut screen, KeyCode::Home);
    press(&mut screen, KeyCode::Tab);
    assert!(!screen.findings.detail.focus);
    press(&mut screen, KeyCode::Down);
    assert!(!on_group(&screen));
}
