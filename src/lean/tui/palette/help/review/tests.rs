use super::super::{Help, help_box_area, help_width};
use ratatui::{Terminal, backend::TestBackend, layout::Rect};
use unicode_width::UnicodeWidthStr;

/// The keys that start a row of the Fix section.
const KEYS: [&str; 6] = ["Space", "Enter", "t", "p", "r", "Esc"];
/// The keys that share one row where it is wide enough.
const CHORDS: [&str; 2] = ["Ctrl+X", "Ctrl+R"];

fn starts_with_key(row: &str, key: &str) -> bool {
    row.strip_prefix(key)
        .is_some_and(|rest| rest.starts_with([':', ' ']))
}

/// The rows from the Fix heading up to the keys that work anywhere.
fn fix_section(rows: &[String]) -> &[String] {
    let from = rows.iter().position(|row| row == "Fix:").unwrap();
    let rows = &rows[from..];
    let to = rows.iter().position(|row| starts_with_key(row, "n"));
    &rows[..to.unwrap()]
}

fn assert_names_every_key(section: &[String]) {
    for key in KEYS {
        assert!(
            section.iter().any(|row| starts_with_key(row, key)),
            "missing {key}: {section:?}"
        );
    }
    for chord in CHORDS {
        assert!(
            section.iter().any(|row| row.contains(chord)),
            "missing {chord}: {section:?}"
        );
    }
}

/// Every row of the help as it is drawn, read while scrolling to the end.
fn drawn_rows(area: Rect, lines: usize) -> Vec<String> {
    let (width, margin) = help_width(area.width);
    let height = (lines as u16 + 2).min(area.height);
    let shown = help_box_area(area, width, height);
    let mut terminal = Terminal::new(TestBackend::new(area.width, area.height)).unwrap();
    let mut rows = Vec::new();
    for scroll in 0..=Help::Review.max_scroll(area) {
        terminal
            .draw(|frame| Help::Review.draw_scroll(frame, scroll))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let page = (shown.top() + 1..shown.bottom() - 1).map(|y| {
            let cells = shown.left() + margin..shown.right() - margin;
            let row: String = cells.map(|x| buffer[(x, y)].symbol()).collect();
            row.trim_end().to_owned()
        });
        let seen = if scroll == 0 { 0 } else { page.len() - 1 };
        rows.extend(page.skip(seen));
    }
    rows
}

#[test]
fn review_help_names_the_keys_of_the_fix_tab() {
    let lines = Help::Review.lines_for_width(100);
    let section = fix_section(&lines);
    assert_names_every_key(section);
    let at = |heading: &str| lines.iter().position(|line| line == heading);
    assert!(at("Coverage:") < at("Fix:"));
    for chord in CHORDS {
        let named = lines.iter().filter(|line| line.contains(chord)).count();
        assert_eq!(named, 1, "{chord} is named once: {lines:?}");
    }
}

#[test]
fn review_help_reaches_every_fix_key_within_its_box() {
    for (width, height) in [(12, 5), (39, 12), (120, 40)] {
        let (box_width, margin) = help_width(width);
        let inner = usize::from(box_width - 2 * margin);
        let lines = Help::Review.lines_for_width(inner);
        assert!(
            lines.iter().all(|line| line.width() <= inner),
            "wider than {inner}: {lines:?}"
        );
        let rows = drawn_rows(Rect::new(0, 0, width, height), lines.len());
        assert_eq!(rows, lines, "not drawn in full at {width}x{height}");
        assert_names_every_key(fix_section(&rows));
    }
}
