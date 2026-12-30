//! `/review` typed into the composer, or the name it had before.

use super::*;
use crate::lean::tui::InputBuffer;

pub(super) fn submit(app: &mut App, text: &str) {
    app.input = InputBuffer::with_text(text);
    app.submit();
}

#[test]
fn it_opens_the_screen_sends_nothing_and_keeps_the_images() {
    for command in ["  /review ", "/code-review"] {
        let mut app = test_app();
        let session = app.active_conversation_key();
        app.image_drafts.insert(session, vec!["shot.png".into()]);
        submit(&mut app, command);
        assert!(app.review_visible());
        assert!(app.input.is_empty() && !app.sending);
        assert!(app.pending_send.is_none() && app.has_pending_images());
    }
}

#[test]
fn with_more_words_it_is_a_message() {
    let mut app = test_app();
    submit(&mut app, "/review src");
    assert!(app.review.is_none() && app.sending);
    assert_eq!(app.pending_send.as_deref(), Some("/review src"));
}

#[test]
fn an_enter_held_from_the_composer_checks_at_most() {
    let mut app = test_app();
    submit(&mut app, "/review");
    screen(&mut app).held = Held::Nothing;
    app.key(key_press(KeyCode::Enter));
    let ScopeCheck::Checking(request) = screen(&mut app).check else {
        panic!("the repeat did not check the scope");
    };
    let conversation = app.active_conversation_key();
    let result = Ok(preview());
    app.apply_review(conversation, Reply::Checked { request, result });
    app.key(key_press(KeyCode::Enter));
    assert!(matches!(screen(&mut app).check, ScopeCheck::Checked(_)));
}
