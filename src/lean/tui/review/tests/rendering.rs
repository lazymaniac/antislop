//! The drawn screen at the sizes and terminal modes it has to survive.

use super::*;
use crate::lean::code_review::Scope;
use crate::lean::tui::review::Failure;
use crate::lean::tui::tests::send_mouse;
use crate::lean::tui::theme::Theme;
use crossterm::event::{MouseButton, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend, buffer::Cell};
use std::time::Instant;
use unicode_width::UnicodeWidthStr;

const SIZES: [(u16, u16); 3] = [(12, 5), (80, 24), (120, 40)];
const PATH: &str = "src/zażółć/👩‍💻/e\u{301}界.rs";

pub(super) fn lines(app: &mut App, size: (u16, u16)) -> Vec<String> {
    themed(app, size, Theme::new(true, false))
}

pub(super) fn themed(app: &mut App, (width, height): (u16, u16), theme: Theme) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| app.draw_with_theme(frame, &theme))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let rows = buffer.content.chunks(usize::from(width));
    rows.map(row_text).collect()
}

fn row_text(cells: &[Cell]) -> String {
    let mut text = String::new();
    let mut covered = 0;
    for cell in cells {
        if covered == 0 {
            text.push_str(cell.symbol());
            covered = cell.symbol().width().saturating_sub(1);
        } else {
            covered -= 1;
        }
    }
    text
}

pub(super) fn modes() -> [Theme; 3] {
    [
        Theme::new(true, false),
        Theme::new(false, false),
        Theme::new(true, true),
    ]
}

fn typed() -> App {
    let mut app = opened();
    focus_path(&mut app);
    app.paste(PATH);
    let screen = screen(&mut app);
    let Act::Check { request, .. } = screen.key(key_press(KeyCode::Enter), Instant::now(), false)
    else {
        panic!("no check");
    };
    let result = Ok(preview());
    screen.apply(Reply::Checked { request, result });
    app
}

/// No grapheme of the path is drawn in part.
fn assert_whole_graphemes(rows: &[String]) {
    let drawn = rows.join("\n");
    assert_eq!(
        drawn.matches('👩').count(),
        drawn.matches("👩‍💻").count(),
        "{drawn}"
    );
    assert_eq!(
        drawn.matches('💻').count(),
        drawn.matches("👩‍💻").count(),
        "{drawn}"
    );
    assert_eq!(
        drawn.matches('\u{301}').count(),
        drawn.matches("e\u{301}").count()
    );
}

#[test]
fn the_scope_step_keeps_graphemes_whole_in_every_mode() {
    for size in SIZES {
        for theme in modes() {
            let mut app = typed();
            let rows = themed(&mut app, size, theme);
            assert_eq!(rows.len(), usize::from(size.1));
            assert!(rows[0].contains("marked 0"), "{rows:?}");
            assert!(size.0 < 40 || rows[0].contains("Code review"), "{rows:?}");
            assert_whole_graphemes(&rows);
            screen(&mut app).form.turn(false);
            screen(&mut app).form.turn(true);
            assert_whole_graphemes(&themed(&mut app, size, theme));
        }
    }
}

#[test]
fn the_focused_field_stays_on_screen_after_typing_at_12x5() {
    let mut app = opened();
    focus_path(&mut app);
    type_text(&mut app, "ab界");
    let rows = lines(&mut app, (12, 5));
    assert!(
        rows[1..4].iter().any(|row| row.contains("ab界")),
        "{rows:?}"
    );
}

#[test]
fn the_scope_step_shows_what_the_check_found() {
    let mut app = typed();
    let drawn = lines(&mut app, (120, 40)).join("\n");
    for expected in [
        "Code review / scope",
        "marked 0",
        "One file, or everything in a directory.",
        "142 files   48,210 lines   3 uncommitted   1 new",
        "and 141 more",
        "1 file cannot be read",
        "src/old.bin: permission denied",
        "5 size   2 project commands   89 risks   5 hygiene   3 gates",
        "Start review",
    ] {
        assert!(drawn.contains(expected), "{expected:?} missing in\n{drawn}");
    }
}

#[test]
fn a_refusal_shows_the_reason_and_that_nothing_started() {
    let mut app = opened();
    let failure = Failure::refused("no file matches src/no".into());
    screen(&mut app).check = ScopeCheck::Refused(failure);
    let drawn = lines(&mut app, (80, 24)).join("\n");
    assert!(drawn.contains("no file matches src/no"), "{drawn}");
    assert!(drawn.contains("No agent was started."), "{drawn}");
}

#[test]
fn ascii_mode_writes_only_ascii_chrome_and_states_as_words() {
    let mut app = opened();
    screen(&mut app).held = Held::Review(Box::new(review_info("running", 4)));
    let rows = themed(&mut app, (80, 24), Theme::new(true, true));
    let drawn = rows.join("\n");
    assert!(drawn.is_ascii(), "{drawn}");
    assert!(
        drawn.contains("running") && drawn.contains("marked 4"),
        "{drawn}"
    );
    app.view.paused = true;
    let header = themed(&mut app, (80, 24), Theme::new(false, false)).remove(0);
    assert!(
        header.contains("paused") && !header.contains("running"),
        "{header}"
    );
}

#[test]
fn the_tab_row_gives_way_on_a_small_terminal() {
    let mut app = opened();
    screen(&mut app).held = Held::Review(Box::new(review_info("complete", 0)));
    assert!(lines(&mut app, (80, 24)).join("\n").contains("1 Findings"));
    for size in [(39, 24), (80, 9), (12, 5)] {
        assert!(
            !lines(&mut app, size).join("\n").contains("1 Findings"),
            "{size:?}"
        );
    }
}

#[test]
fn a_click_reaches_the_start_button() {
    let mut app = typed();
    let rows = lines(&mut app, (80, 24));
    let row = rows
        .iter()
        .position(|row| row.contains("Start review"))
        .unwrap();
    let column = rows[row].find("Start").unwrap();
    send_mouse(
        &mut app,
        MouseEventKind::Down(MouseButton::Left),
        (column as u16, row as u16),
    );
    assert!(matches!(screen(&mut app).check, ScopeCheck::Starting(_)));
}

#[test]
fn a_long_scope_gives_way_to_the_state_and_the_checks_done() {
    let mut app = opened();
    let mut review = review_info("running", 14);
    review.scope = Scope::Paths(vec!["src/lean/daemon/dispatch/code_review/view.rs".into()]);
    screen(&mut app).held = Held::Review(Box::new(review));
    app.view.paused = true;
    for width in [40, 80, 100] {
        for theme in modes() {
            let header = themed(&mut app, (width, 24), theme).remove(0);
            for part in ["paused", "1/2 checks", "marked 14"] {
                assert!(header.contains(part), "{part:?} at {width}: {header}");
            }
        }
    }
    let header = lines(&mut app, (80, 24)).remove(0);
    assert!(header.contains("Code review / src/lean/daemon"), "{header}");
}

#[test]
fn a_field_fills_its_row_by_display_width() {
    for text in ["界界界", "👩‍💻e\u{301}"] {
        let mut app = opened();
        focus_path(&mut app);
        type_text(&mut app, text);
        let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();
        let theme = Theme::new(true, false);
        terminal
            .draw(|frame| app.draw_with_theme(frame, &theme))
            .unwrap();
        let buffer = terminal.backend().buffer();
        let row = (0..12).find(|&y| buffer[(2, y)].symbol() == "P").unwrap();
        assert_eq!(Some(buffer[(39, row)].bg), theme.selected().bg, "{text}");
    }
}

/// The town behind the panels would run through the words of a list.
#[test]
fn the_office_look_keeps_a_calm_ground_under_the_lists_and_caps_the_keys() {
    let mut app = super::coverage_drawn::app(super::findings::listing(Vec::new()));
    app.office_view = true;
    let mut terminal = Terminal::new(TestBackend::new(120, 40)).unwrap();
    let theme = Theme::new(true, false);
    terminal
        .draw(|frame| app.draw_with_theme(frame, &theme))
        .unwrap();
    let buffer = terminal.backend().buffer();
    let lists: Vec<_> = (2..38).map(|y| buffer[(0, y)].bg).collect();
    assert!(lists.iter().all(|ground| *ground == lists[0]), "{lists:?}");
    let footer: String = (0..120).map(|x| buffer[(x, 39)].symbol()).collect();
    let help = footer.chars().position(|key| key == '?').unwrap() as u16;
    assert_ne!(buffer[(help, 39)].bg, buffer[(help + 3, 39)].bg, "{footer}");
}
