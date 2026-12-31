//! The letter that opens the review screen from anywhere, and its hint.

use super::*;
use crate::lean::tui::input_owner::{InputKind, InputOwner};
use crate::lean::tui::palette::Command;
use crate::lean::tui::planview::PlanView;
use crate::lean::tui::tests::send_mouse;
use crate::lean::tui::{Focus, keymap};
use crossterm::event::{MouseButton, MouseEventKind};

const KEY: KeyCode = KeyCode::Char('R');

#[test]
fn the_letter_opens_the_screen_and_esc_hides_it() {
    for focus in [Focus::Chat, Focus::Graph] {
        let mut app = test_app();
        app.set_focus(focus);
        assert!(app.key(key_press(KEY)));
        assert!(app.review_visible());
        app.key(key_press(KeyCode::Esc));
        assert!(!app.review_visible());
    }
}

#[test]
fn over_a_plan_the_letter_opens_the_screen_and_esc_leads_back() {
    let mut app = test_app();
    app.plan_view = Some(PlanView::new("p1".into()));
    app.key(key_press(KEY));
    assert!(app.review_visible());
    app.key(key_press(KeyCode::Esc));
    assert!(app.plan_view.is_some());
    assert_eq!(app.input_owner(InputKind::Key), InputOwner::Plan);
}

#[test]
fn the_letter_is_text_while_the_user_writes() {
    let mut app = test_app();
    app.key(key_press(KeyCode::Char('i')));
    type_text(&mut app, "Run it");
    assert_eq!(app.input.text, "Run it");
    assert!(!app.review_visible());
}

/// A phone has no function keys, and a tap is as good as a letter.
#[test]
fn the_main_screen_shows_the_letter_and_a_tap_opens_the_screen() {
    let key = keymap::key_of(Command::CodeReview).unwrap();
    for (size, label) in [
        ((160, 46), format!("[{key} Code review]")),
        ((110, 34), format!("{key} Review")),
        ((80, 24), format!("{key} Review")),
        ((40, 14), format!("{key} Review")),
    ] {
        let mut app = test_app();
        let drawn = rendering::lines(&mut app, size).join("\n");
        assert!(drawn.contains(&label), "{size:?}:\n{drawn}");
        assert!(drawn.contains("J Att"), "{size:?}:\n{drawn}");
        let badges = app.brand_actions.iter();
        let mut badges = badges.filter(|(_, command)| *command == Command::CodeReview);
        let (area, _) = *badges.next().unwrap();
        let tap = MouseEventKind::Down(MouseButton::Left);
        send_mouse(&mut app, tap, (area.x, area.y));
        assert!(app.review_visible(), "{size:?}");
        assert_eq!(app.input_owner(InputKind::Key), InputOwner::Review);
    }
}
