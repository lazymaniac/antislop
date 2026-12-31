use super::*;
use crate::lean::tui::Help;
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};

const WIDE: (u16, u16) = (120, 40);
const PHONE: (u16, u16) = (40, 24);

/// The text of a frame, with one space where rows and columns are padded.
fn drawn(app: &mut App, (width, height): (u16, u16)) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let cells = terminal.backend().buffer().content.iter();
    let text: String = cells.map(|cell| cell.symbol()).collect();
    let words = text.split([' ', '│']).filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join(" ")
}

fn assert_says(app: &mut App, size: (u16, u16), texts: &[&str]) {
    let screen = drawn(app, size);
    for text in texts.iter().filter(|text| !text.is_empty()) {
        assert!(screen.contains(text), "{text}: {screen}");
    }
}

#[test]
fn a_new_session_says_how_it_goes_on_until_it_has_a_goal() {
    let mut app = App::test_app();
    assert_says(&mut app, WIDE, FULL);
    assert_says(&mut app, PHONE, SHORT);
    app.view.goal = "Add a rate limit".into();
    assert!(!drawn(&mut app, WIDE).contains("This is how it goes"));
    assert!(app.welcome_area.is_empty());
}

/// Its session has no message, goal, task or plan, however long it works.
#[test]
fn a_code_review_takes_the_card_away_before_its_first_agent_starts() {
    for size in [WIDE, PHONE] {
        let mut app = App::test_app();
        assert_says(&mut app, size, &["This is how it goes"]);
        let progress = serde_json::json!({"seq": 1, "kind": "code_review_progress",
            "payload": {"review": "r1", "revision": 1, "state": "running"}});
        app.view.apply(&progress);
        assert!(!drawn(&mut app, size).contains("This is how it goes"));
        assert!(app.welcome_area.is_empty());
    }
}

#[test]
fn the_card_names_the_keys_that_work_now() {
    let mut app = App::test_app();
    assert_says(&mut app, WIDE, &[KEYS]);
    assert_says(&mut app, PHONE, &[SHORT_KEYS]);
    app.start_composer();
    assert_says(&mut app, WIDE, &[TYPING_KEYS]);
    assert_says(&mut app, PHONE, &[SHORT_TYPING_KEYS]);
}

#[test]
fn a_tap_on_the_card_opens_the_way_of_a_request_also_while_typing() {
    for typing in [false, true] {
        let mut app = App::test_app();
        if typing {
            app.start_composer();
        }
        drawn(&mut app, PHONE);
        let card = app.welcome_area;
        app.mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: card.x + 2,
            row: card.y + 1,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!((app.help, app.help_page), (Some(Help::Graph), 1));
        assert!(drawn(&mut app, WIDE).contains("From a request to the result"));
    }
}
