//! What a group header, a state word and a failed row say, and the keys for the
//! run on the findings tab.

use super::coverage::{coverage, covered, listed, walk_to};
use super::coverage_drawn::{app, drawn};
use super::coverage_files::{by_file, file_checks};
use super::findings::{letter, press};
use super::*;
use crate::lean::code_review::CheckStatus;
use crate::lean::tui::review::Tab;
use crate::lean::tui::theme::Theme;
use crossterm::event::{KeyEvent, KeyModifiers};
use ratatui::style::Modifier;
use ratatui::{Terminal, backend::TestBackend, buffer::Cell};
use std::time::Instant;

/// Risks: implementation with one check that ran and one switched off.
fn mixed() -> ReviewInfo {
    let mut review = covered("complete", 1);
    let mut off = review.results[0].clone();
    off.check = "R055".into();
    off.status = CheckStatus::SwitchedOff;
    off.note = String::new();
    review.results.push(off);
    review
}

fn text_of(screen: &ReviewScreen) -> String {
    drawn(&mut app(screen.clone()), (120, 40))
}

fn line_with<'a>(text: &'a str, part: &str) -> &'a str {
    let found = text.lines().find(|line| line.contains(part));
    found.unwrap_or_else(|| panic!("{part:?} missing in\n{text}"))
}

fn switched_off_only(screen: &mut ReviewScreen) {
    letter(screen, 'f');
    for _ in 0..4 {
        press(screen, KeyCode::Down);
    }
    press(screen, KeyCode::Char(' '));
    press(screen, KeyCode::Esc);
}

#[test]
fn a_filter_does_not_call_a_partly_switched_off_group_switched_off() {
    let mut by_text = coverage(mixed());
    letter(&mut by_text, '/');
    by_text.paste("R055");
    let row = "Risks implementation/R055";
    assert_eq!(listed(&by_text), ["Risks implementation", row]);
    let mut by_state = coverage(mixed());
    switched_off_only(&mut by_state);
    assert!(listed(&by_state).contains(&row.into()));
    for screen in [&by_text, &by_state] {
        let text = text_of(screen);
        let header = line_with(&text, "Risks: implementation");
        assert!(!header.contains("switched off"), "{text}");
    }
    let mut files = by_file(mixed());
    switched_off_only(&mut files);
    files.apply(Reply::Files(Ok(Vec::new())));
    assert!(listed(&files).contains(&"Scope/R055".into()));
    let text = text_of(&files);
    let header = line_with(&text, "Whole project");
    assert!(!header.contains("switched off"), "{text}");
}

#[test]
fn a_filter_that_matches_nothing_leaves_no_empty_group() {
    let mut screen = coverage(covered("complete", 1));
    letter(&mut screen, '/');
    screen.paste("no such thing");
    assert_eq!(listed(&screen), Vec::<String>::new());
    assert!(text_of(&screen).contains("No check matches the filter."));
}

fn bold_at(row: &[Cell], text: &str) -> Option<bool> {
    let length = text.chars().count();
    let spells = |cells: &[Cell]| cells.iter().map(Cell::symbol).collect::<String>() == text;
    let at = row.windows(length).position(spells)?;
    // The last letter: the mark before the word is one cell.
    Some(row[at + length - 1].modifier.contains(Modifier::BOLD))
}

#[test]
fn failed_and_not_reached_are_bold_in_colour() {
    let mut app = app(coverage(covered("complete", 1)));
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    let theme = Theme::new(true, false);
    terminal
        .draw(|frame| app.draw_with_theme(frame, &theme))
        .unwrap();
    let cells = &terminal.backend().buffer().content;
    for (word, bold) in [
        ("✕ FAILED", true),
        ("? not reached", true),
        ("✓ passed", false),
    ] {
        let rows = cells.chunks(120);
        let found: Vec<bool> = rows.filter_map(|row| bold_at(row, word)).collect();
        assert!(!found.is_empty(), "{word}");
        assert!(found.iter().all(|&found| found == bold), "{word} {found:?}");
    }
}

#[test]
fn i_reads_the_whole_reason_of_a_failed_row() {
    let mut review = covered("stopped", 1);
    let mut failed = review.results.iter_mut();
    let failed = failed.find(|check| check.files_left > 0);
    failed.unwrap().note = "1 of 3 parts not reached: agent exited\nquota exhausted".into();
    let mut screen = coverage(review);
    walk_to(&mut screen, "Size");
    letter(&mut screen, 'i');
    assert_eq!(screen.coverage.open, None);
    walk_to(&mut screen, "Size/size:function_lines");
    letter(&mut screen, 'i');
    let text = text_of(&screen);
    line_with(&text, "parts not reached: agent exited");
    line_with(&text, "quota exhausted");
    letter(&mut screen, 'i');
    assert_eq!(screen.coverage.open, None);
    press(&mut screen, KeyCode::Enter);
    assert_eq!(screen.tab, Tab::Findings);
}

#[test]
fn fixed_places_are_counted_apart_from_those_the_findings_tab_lists() {
    let counted = |findings: &[(&str, u64)]| {
        let mut review = covered("complete", 1);
        let check = &mut review.results[4];
        let found = findings.iter();
        check.findings = found.map(|(state, n)| ((*state).into(), *n)).collect();
        let text = text_of(&coverage(review));
        line_with(&text, "Function lines").to_owned()
    };
    assert!(counted(&[("open", 1), ("fixed", 2)]).contains("1 place, 2 fixed"));
    let others = counted(&[("not_checked", 1), ("repeated", 2)]);
    let said = "1 not tested, 2 also found by another check";
    assert!(
        others.contains(said) && !others.contains("place"),
        "{others}"
    );
    let gone = counted(&[("fixed", 3)]);
    assert!(
        gone.contains("3 fixed") && !gone.contains("place"),
        "{gone}"
    );
}

#[test]
fn a_file_row_counts_fixed_places_apart_too() {
    let mut screen = by_file(covered("complete", 1));
    walk_to(&mut screen, "src/lib.rs");
    press(&mut screen, KeyCode::Enter);
    screen.follow();
    let mut checks = file_checks();
    (checks[1].places, checks[1].fixed) = (0, 1);
    screen.apply(Reply::FileChecks {
        path: "src/lib.rs".into(),
        result: Ok(checks),
    });
    let text = text_of(&screen);
    let row = line_with(&text, "Function lines");
    assert!(row.contains("1 fixed") && !row.contains("place"), "{text}");
}

#[test]
fn the_findings_tab_offers_to_stop_and_to_continue() {
    for (state, offered) in [("running", "ctrl+x stop"), ("stopped", "ctrl+r continue")] {
        let mut screen = coverage(covered(state, 1));
        letter(&mut screen, '1');
        let text = text_of(&screen);
        assert!(text.contains(offered), "{offered} missing in\n{text}");
    }
}

#[test]
fn ctrl_r_does_not_reset_the_filter_of_the_findings_menu() {
    let mut screen = coverage(covered("stopped", 1));
    letter(&mut screen, '1');
    letter(&mut screen, 'f');
    press(&mut screen, KeyCode::Char(' '));
    let filter = screen.findings.filter.clone();
    let chord = KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL);
    assert_eq!(screen.key(chord, Instant::now(), false), Act::None);
    assert_eq!(screen.findings.filter, filter);
    assert!(screen.findings.menu.is_some() && !filter.describe().is_empty());
}
