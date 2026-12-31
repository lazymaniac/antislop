use super::*;
use crate::lean::tui::App;
use crate::lean::tui::tests::key_press;
use crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend, layout::Rect};

const PLACES: [Help; 9] = [
    Help::Chat,
    Help::Graph,
    Help::Details,
    Help::Diff,
    Help::Comment,
    Help::Plan,
    Help::History,
    Help::Config,
    Help::Review,
];

/// All rows of a page, read while scrolling to its end.
fn read(help: Help, page: usize, (width, height): (u16, u16), theme: &Theme) -> String {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let area = Rect::new(0, 0, width, height);
    let mut text = String::new();
    for scroll in 0..=help.max_scroll_of(page, area) {
        terminal
            .draw(|frame| help.draw_themed(frame, (page, scroll), theme))
            .unwrap();
        let cells = terminal.backend().buffer().content.iter();
        text.extend(cells.map(|cell| cell.symbol()));
    }
    text
}

#[test]
fn every_place_shows_its_own_topics_first_and_every_topic_once() {
    for help in PLACES {
        assert!(help.topic(0).is_none());
        let topics = (1..Help::pages()).map(|page| help.topic(page).unwrap().name);
        let topics: Vec<_> = topics.collect();
        assert!(topics.starts_with(help.related()), "{help:?}: {topics:?}");
        assert!(TOPICS.iter().all(|topic| topics.contains(&topic.name)));
        assert_eq!(topics.len(), TOPICS.len(), "{help:?}");
    }
}

#[test]
fn a_topic_can_be_read_to_its_end_on_a_phone_and_without_unicode() {
    let last_words = "plain characters only";
    let page = (1..Help::pages()).find(|page| Help::Chat.topic(*page).unwrap().name == "look");
    for (theme, size) in [
        (Theme::new(true, false), (40, 12)),
        (Theme::new(false, true), (100, 30)),
    ] {
        let text = read(Help::Chat, page.unwrap(), size, &theme);
        assert!(
            text.contains("characters") && text.contains("only"),
            "{text}"
        );
        assert!(!theme.ascii || text.is_ascii(), "{text}");
    }
    let wide = read(
        Help::Chat,
        page.unwrap(),
        (100, 30),
        &Theme::new(true, false),
    );
    assert!(wide.contains(last_words) && !wide.contains('`'));
}

#[test]
fn keys_and_taps_on_the_title_turn_the_pages() {
    let mut app = App::test_app();
    app.terminal_area = Rect::new(0, 0, 80, 24);
    app.show_help(Help::Review);
    app.key(key_press(KeyCode::Right));
    assert_eq!(app.help_page, 1);
    app.key(key_press(KeyCode::Left));
    app.key(key_press(KeyCode::Left));
    assert_eq!(app.help_page, Help::pages() - 1);
    let tap = |app: &mut App, right: bool| {
        let header = Help::Review.header(app.help_page, app.terminal_area);
        let column = if right {
            header.right() - 2
        } else {
            header.x + 1
        };
        app.mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row: header.y,
            modifiers: KeyModifiers::NONE,
        });
    };
    tap(&mut app, true);
    assert_eq!(app.help_page, 0);
    tap(&mut app, true);
    tap(&mut app, true);
    tap(&mut app, false);
    assert_eq!(app.help_page, 1);
    // It opens with the keys again.
    app.key(key_press(KeyCode::Esc));
    app.show_help(Help::Graph);
    assert_eq!(app.help_page, 0);
}
