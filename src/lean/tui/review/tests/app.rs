//! What the screen keeps from the rest of the frontend, driven through
//! `App::key`, because the routing order is what decides who gets a key.

use super::*;
use crate::lean::tui::consent::RecoveryConsent;
use crate::lean::tui::decision_queue::PromptFocus;
use crate::lean::tui::input_owner::{InputKind, InputOwner};
use crate::lean::tui::planhistory::Browser;
use crate::lean::tui::review::Tab;
use crate::lean::tui::tests::key_ctrl;
use crate::lean::tui::{Editor, InputBuffer, NavigationFocus, Screen};

const WORKBENCH_KEYS: &str = " q123hspzt";

fn on_workbench(app: &mut App) {
    app.navigation.screen = Screen::Workbench;
    app.navigation.focus = NavigationFocus::WorkbenchContent;
}

fn on_canvas(app: &mut App) {
    app.navigation.screen = Screen::Graph;
    app.navigation.focus = NavigationFocus::Graph;
}

/// Presses the keys of the Workbench and Canvas on the visible screen.
fn assert_keys_stay(app: &mut App) {
    for review in [None, Some(review_info("complete", 0))] {
        screen(app).held = review.map_or(Held::Nothing, |info| Held::Review(Box::new(info)));
        let before = app.navigation.clone();
        type_text(app, WORKBENCH_KEYS);
        for code in [KeyCode::Tab, KeyCode::BackTab, KeyCode::Enter] {
            assert!(app.key(key_press(code)));
        }
        assert_eq!(app.navigation, before);
        assert!(app.picker.is_none() && app.plan_history.is_none());
        assert!(app.graph_filters.is_none() && app.review_visible());
    }
}

#[test]
fn workbench_and_canvas_keys_stop_at_the_visible_screen() {
    let (mut app, updates) = connected();
    app.view.plan = Some("p".into());
    on_workbench(&mut app);
    assert!(app.key(key_press(KeyCode::Char(' '))));
    assert!(notices(&updates) > 0, "Space does not pause without it");

    for surface in [on_workbench, on_canvas] {
        let (mut app, updates) = connected();
        app.view.plan = Some("p".into());
        surface(&mut app);
        open(&mut app);
        assert_keys_stay(&mut app);
        assert_eq!(notices(&updates), 0, "a key paused or changed the session");
    }
}

#[test]
fn workbench_keys_are_text_in_a_text_field() {
    let mut app = opened();
    focus_path(&mut app);
    type_text(&mut app, WORKBENCH_KEYS);
    app.paste("a\nb\u{1b}[2J");
    let (text, _) = path(&mut app);
    assert!(text.starts_with(WORKBENCH_KEYS), "{text:?}");
    assert!(!text.contains(['\n', '\u{1b}']), "{text:?}");
    assert!(app.input.is_empty());
}

#[test]
fn paste_without_a_focused_field_goes_nowhere() {
    let mut app = opened();
    app.key(key_press(KeyCode::Right));
    app.paste("src");
    assert_eq!(path(&mut app).0, "");
    assert!(app.input.is_empty());
}

#[test]
fn escape_and_a_session_switch_keep_the_text_cursor_and_tab() {
    let mut app = opened();
    let first = app.conversation.clone();
    focus_path(&mut app);
    type_text(&mut app, "src/zażółć");
    app.key(key_press(KeyCode::Left));
    let typed = path(&mut app);
    screen(&mut app).tab = Tab::Fix;
    app.key(key_press(KeyCode::Esc));
    assert!(!app.review_visible());

    app.open("other".into());
    assert!(app.review.is_none());
    app.open(first);
    assert!(!app.review_visible());
    app.open_code_review();
    assert_eq!(path(&mut app), typed);
    assert_eq!(screen(&mut app).tab, Tab::Fix);
}

#[test]
fn daemon_errors_keep_the_typed_scope() {
    let mut app = opened();
    focus_path(&mut app);
    type_text(&mut app, "src");
    app.key(key_press(KeyCode::Enter));
    let ScopeCheck::Checking(request) = screen(&mut app).check else {
        panic!("Enter did not check the scope");
    };
    let conversation = app.active_conversation_key();
    let result = Err("daemon is gone".to_owned());
    app.apply_review(conversation.clone(), Reply::Checked { request, result });
    let result = Err("daemon is gone".to_owned());
    app.apply_review(conversation, Reply::Read { request: 9, result });
    assert_eq!(path(&mut app), ("src".into(), 3));
    assert!(matches!(screen(&mut app).check, ScopeCheck::Refused(_)));
}

#[test]
fn an_arriving_approval_waits_for_escape() {
    let mut app = opened();
    focus_path(&mut app);
    let approval = json!({
        "seq": 3, "kind": "approval_requested",
        "payload": {"request": "capture", "role": "worker:t1", "provider": "codex",
            "summary": "Run the check", "decider": "user",
            "options": [{"id": "allow", "label": "Allow", "decision": "allow_once"}]}
    });
    app.apply_update(Update::Events {
        conversation: app.active_conversation_key(),
        generation: app.generation,
        events: vec![approval],
        idle: false,
        observer: false,
    });
    assert_eq!(app.input_owner(InputKind::Key), InputOwner::Review);
    type_text(&mut app, "1");
    app.key(key_press(KeyCode::Enter));
    assert_eq!(path(&mut app).0, "1");
    assert_eq!(app.decision_queue().len(), 1);
    let last = rendering::lines(&mut app, (80, 24)).pop().unwrap();
    assert!(last.contains("1 of 1") && last.contains("Allow"), "{last}");

    app.key(key_press(KeyCode::Esc));
    assert!(app.prompt_focus == PromptFocus::Focused);
    assert_eq!(app.input_owner(InputKind::Key), InputOwner::Decision);
}

#[test]
fn control_chords_do_not_leave_the_screen() {
    let mut app = opened();
    for chord in ['k', 'n', 'g', 'l', 'o', 'p', 'r', 't', 'w', 'f'] {
        assert!(app.key(key_ctrl(chord)));
        assert!(app.review_visible(), "ctrl+{chord} left the screen");
        assert!(app.picker.is_none(), "ctrl+{chord} opened a picker");
    }
    assert!(!app.key(key_ctrl('c')));
}

#[test]
fn opening_takes_the_keys_from_settings_and_plan_history() {
    let mut app = test_app();
    app.plan_history = Some(Browser::new());
    app.open_code_review();
    assert_eq!(app.input_owner(InputKind::Key), InputOwner::Review);
}

fn settings_reply(app: &mut App) {
    let toml = include_str!("../../../../../examples/antislop.toml");
    app.apply_update(Update::Config {
        project: app.client.state_dir().to_string_lossy().into_owned(),
        save: false,
        reply: Ok(json!({"toml": toml, "path": "/project/antislop.toml"})),
    });
}

#[test]
fn a_late_settings_reply_stays_hidden_under_the_screen() {
    let mut app = opened();
    settings_reply(&mut app);
    assert!(app.config_editor.is_some());
    assert_eq!(app.input_owner(InputKind::Key), InputOwner::Review);
}

#[test]
fn settings_open_from_another_session_are_drawn_instead_of_the_screen() {
    let mut app = opened();
    let first = app.conversation.clone();
    app.open("other".into());
    app.key(key_press(KeyCode::F(8)));
    settings_reply(&mut app);
    app.open(first);
    assert!(app.review_visible());
    assert_eq!(app.input_owner(InputKind::Key), InputOwner::Config);
    let drawn = rendering::lines(&mut app, (80, 24)).join("\n");
    assert!(!drawn.contains("Code review / scope"), "{drawn}");
    app.key(key_press(KeyCode::Esc));
    let drawn = rendering::lines(&mut app, (80, 24)).join("\n");
    assert!(drawn.contains("Code review / scope"), "{drawn}");
}

fn note_to_worker() -> Editor {
    Editor {
        diff_anchor: None,
        target: "worker:t1".into(),
        input: InputBuffer::with_text("my note"),
    }
}

#[test]
fn a_comment_that_fails_to_send_does_not_open_under_the_screen() {
    for switched_away in [false, true] {
        let mut app = test_app();
        app.editor = Some(note_to_worker());
        app.submit_comment();
        let session = app.active_conversation_key();
        let (generation, request_id) = (app.generation, app.comment_request_id);
        open(&mut app);
        if switched_away {
            app.open("other".into());
        }
        app.apply_update(Update::CommentResult {
            conversation: session.clone(),
            plan: None,
            operation_id: crate::id(),
            generation,
            request_id,
            editor: note_to_worker(),
            result: Err("daemon is gone".into()),
        });
        app.open(session.conversation);
        assert!(app.review_visible());
        assert_eq!(app.input_owner(InputKind::Key), InputOwner::Review);
        type_text(&mut app, "z");
        assert_eq!(app.get_comment_draft("worker:t1").text, "my note");
    }
}

#[test]
fn a_failed_command_shows_on_the_screen_beside_a_reply_hint() {
    let mut app = opened();
    screen(&mut app).hint = Some("Started in a new session.".into());
    app.apply_update(Update::Notice("✗ take control failed".into()));
    let drawn = rendering::lines(&mut app, (80, 24)).join("\n");
    let notice = drawn.find("✗ take control failed").expect("notice drawn");
    let hint = drawn.find("Started in a new session.").expect("hint drawn");
    assert!(notice < hint, "{drawn}");
}

#[test]
fn a_recovery_consent_that_arrives_is_drawn_over_the_screen() {
    let mut app = opened();
    app.view.plan = Some("p".into());
    let consent = RecoveryConsent {
        plan: "p".into(),
        task: "t".into(),
        status: "needs_user".into(),
        target: "target".into(),
        base: "base".into(),
        result: "result".into(),
        token: "token".into(),
        require_all: false,
        files: vec![("kept.rs".into(), true)],
        selected: 0,
        scroll: 0,
        confirming: false,
        error: None,
    };
    app.apply_update(Update::RecoveryConsent {
        conversation: app.active_conversation_key(),
        generation: app.generation,
        plan: "p".into(),
        task: "t".into(),
        result: Ok(consent),
    });
    assert_eq!(app.input_owner(InputKind::Key), InputOwner::Consent);
    let drawn = rendering::lines(&mut app, (80, 24)).join("\n");
    assert!(drawn.contains("kept.rs"), "{drawn}");
}
