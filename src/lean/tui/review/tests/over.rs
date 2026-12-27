//! What opens over the screen, and what hides it for a while.

use super::*;
use crate::lean::tui::Screen;
use crate::lean::tui::input_owner::{InputKind, InputOwner};
use crate::lean::tui::review::Started;
use crate::lean::tui::theme::Theme;
use ratatui::{Terminal, backend::TestBackend};

const OVER: [(char, InputOwner); 4] = [
    ('?', InputOwner::Help),
    (':', InputOwner::Picker),
    ('o', InputOwner::Picker),
    ('J', InputOwner::Attention),
];

/// Where the drawn frame leaves the cursor; the corner when it places none.
fn cursor(app: &mut App) -> (u16, u16) {
    let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
    let theme = Theme::new(true, false);
    terminal
        .draw(|frame| app.draw_with_theme(frame, &theme))
        .unwrap();
    terminal.get_cursor_position().unwrap().into()
}

#[test]
fn help_actions_sessions_and_attention_open_over_the_screen() {
    for (key, owner) in OVER {
        let mut app = opened();
        assert!(app.key(key_press(KeyCode::Char(key))));
        assert_eq!(app.input_owner(InputKind::Key), owner, "{key}");
        assert!(app.review_visible(), "{key}");
        app.key(key_press(KeyCode::Esc));
        assert_eq!(app.input_owner(InputKind::Key), InputOwner::Review, "{key}");
        assert!(app.review_visible(), "{key}");
    }
}

#[test]
fn the_same_keys_are_text_in_a_text_field() {
    let mut app = opened();
    focus_path(&mut app);
    type_text(&mut app, "?:oJy");
    assert_eq!(path(&mut app).0, "?:oJy");
    assert!(app.notice.is_none());
    assert!(app.help.is_none() && app.picker.is_none() && app.attention_list.is_none());
}

#[test]
fn y_outside_a_text_field_asks_to_copy() {
    let mut app = opened();
    app.key(key_press(KeyCode::Char('y')));
    let notice = app.notice.as_deref();
    assert_eq!(notice, Some("✗ nothing is selected to copy"));
    assert!(app.review_visible());
}

#[test]
fn a_field_under_the_attention_list_shows_no_cursor() {
    let mut app = opened();
    focus_path(&mut app);
    assert_ne!(cursor(&mut app), (0, 0));
    app.key(key_press(KeyCode::F(9)));
    assert_eq!(app.input_owner(InputKind::Key), InputOwner::Attention);
    assert_eq!(cursor(&mut app), (0, 0));
}

#[test]
fn an_action_without_a_surface_leaves_the_screen_up() {
    for filter in [
        "Pause / continue",
        "Cancel current",
        "ceremony level",
        "Rigor: small-change",
        "accept proposed",
        "hold / release",
    ] {
        let mut app = opened();
        app.view.plan = Some("p".into());
        app.key(key_press(KeyCode::Char(':')));
        type_text(&mut app, filter);
        app.key(key_press(KeyCode::Enter));
        assert!(app.review_visible(), "{filter}");
    }
}

#[test]
fn a_jumps_return_does_not_bring_back_a_screen_whose_start_moved_on() {
    let mut app = opened();
    let origin = app.active_conversation_key();
    app.open_landed_summary("conversation".into(), None);
    let started = Started {
        moved_to: Some("/linked".into()),
        conversation: "new".into(),
        review: Ok(None),
        failed: None,
    };
    app.apply_review(origin, Reply::Started(Ok(started)));
    app.navigation.screen = Screen::Graph;
    app.settle_attention_landing();
    assert!(!app.review_visible());
}

#[test]
fn an_attention_jump_hides_the_screen_and_gives_it_back_held() {
    let mut app = opened();
    focus_path(&mut app);
    type_text(&mut app, "src");
    app.open_landed_summary("conversation".into(), None);
    assert!(!app.review_visible());

    app.navigation.screen = Screen::Graph;
    app.settle_attention_landing();
    assert!(app.review_visible() && app.is_held(InputOwner::Review));
    app.key(key_press(KeyCode::Enter));
    assert_eq!(screen(&mut app).check, ScopeCheck::Unchecked);
    assert_eq!(path(&mut app).0, "src");
}
