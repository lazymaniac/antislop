use super::super::super::tests::{key_press, painted_at, send_mouse, test_app};
use super::*;
use crate::lean::daemon::{Client, socket};
use crate::lean::tasks::OptionalAgent;
use crate::lean::tui::input_owner::{InputKind, InputOwner};
use serde_json::{Value, json};
use std::io::BufReader;
use std::os::unix::net::UnixListener;
use std::sync::mpsc::Receiver;
use std::time::Duration;

/// An app whose daemon passes on every request but the reading of profiles.
fn connected() -> (tempfile::TempDir, App, Receiver<Value>) {
    let state = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(socket(state.path())).unwrap();
    let (requests, received) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut reader = BufReader::new(stream.unwrap());
            let request: Value = crate::transport::read(&mut reader).unwrap().unwrap();
            crate::transport::write(reader.get_mut(), &json!({"data": {}})).unwrap();
            if request["request"]["op"] == "get_config" {
                continue;
            }
            if requests.send(request["request"].clone()).is_err() {
                return;
            }
        }
    });
    let mut app = test_app();
    app.client = Client::at(state.path());
    (state, app, received)
}

fn press(app: &mut App, keys: &[KeyCode]) {
    for key in keys {
        assert!(app.key(key_press(*key)));
    }
}

#[test]
fn only_a_changed_choice_for_the_goal_is_sent() {
    let (_state, mut app, received) = connected();
    app.view.chosen_agents = Some(AgentSet::NONE);
    press(&mut app, &[KeyCode::Char('M'), KeyCode::Enter]);
    assert!(app.agent_choice.is_none());
    let last = [KeyCode::Char('M'), KeyCode::End, KeyCode::Char(' ')];
    press(&mut app, &last);
    press(&mut app, &[KeyCode::Esc]);
    press(&mut app, &last);
    press(&mut app, &[KeyCode::Enter]);
    assert!(app.agent_choice.is_none());
    let request = received.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(request["op"], "choose_agents");
    assert_eq!(request["conversation"], app.conversation);
    assert_eq!(request["agents"], json!(["final_audit"]));
}

/// The popup of an app with two profiles, after `p` and Enter.
fn save_a_profile(app: &mut App) {
    let backup = "[profiles.backup]\nprovider = \"codex\"\neffort = \"high\"\n";
    let toml = format!("{}\n{backup}", crate::config::EXAMPLE_TOML);
    let reply = Ok(json!({"toml": toml, "path": "/project/antislop.toml"}));
    app.apply_agent_profiles(app.active_conversation_key(), None, reply);
    let keys = [' ', 'p'].map(KeyCode::Char);
    press(app, &keys);
    press(app, &[KeyCode::Enter]);
}

#[test]
fn the_choice_applies_only_after_its_profiles_are_saved() {
    let (_state, mut app, received) = connected();
    app.view.chosen_agents = Some(AgentSet::NONE);
    press(&mut app, &[KeyCode::Char('M')]);
    save_a_profile(&mut app);
    let save = received.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(save["op"], "set_config");
    let toml = save["toml"].as_str().unwrap().to_owned();
    assert!(toml.contains("[routing.analysis]\nexecutor = \"backup\"\n"));
    let here = app.active_conversation_key();
    let failed = Err("changed elsewhere".into());
    app.apply_agent_profiles(here.clone(), Some(toml.clone()), failed);
    assert!(app.agent_choice.is_some(), "the choice waits for a new try");
    press(&mut app, &[KeyCode::Enter]);
    assert_eq!(
        received.recv_timeout(Duration::from_secs(120)).unwrap(),
        save
    );
    app.apply_agent_profiles(here, Some(toml), Ok(json!({"warnings": []})));
    assert!(app.agent_choice.is_none());
    let request = received.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(request["op"], "choose_agents");
    assert_eq!(request["agents"], json!(["analysis"]));
}

#[test]
fn a_save_that_fails_after_the_popup_closed_is_told() {
    let mut app = test_app();
    let here = app.active_conversation_key();
    let failed = Err("changed elsewhere".into());
    app.apply_agent_profiles(here, Some(String::new()), failed);
    let notice = "The profiles were not saved: changed elsewhere";
    assert_eq!(app.notice.as_deref(), Some(notice));
}

#[test]
fn the_popup_takes_the_keys_above_an_open_plan_and_a_draft() {
    let mut app = test_app();
    app.input = InputBuffer::with_text("unsent");
    app.view.plan = Some("p1".into());
    app.plan_view = Some(PlanView::new("p1".into()));
    press(&mut app, &[KeyCode::Char('M')]);
    assert_eq!(app.input_owner(InputKind::Key), InputOwner::AgentChoice);
    press(&mut app, &[KeyCode::Char('x'), KeyCode::Esc]);
    assert!(app.plan_view.is_some() && app.editor.is_none());
    assert_eq!(app.input.text, "unsent");
}

#[test]
fn a_scope_that_was_answered_elsewhere_gets_no_second_answer() {
    let mut app = test_app();
    app.open_scope_agents("Interview answer (old)\nAnswer: Confirm scope".into());
    press(&mut app, &[KeyCode::Enter]);
    assert!(app.agent_choice.is_none());
    let notice = app.notice.as_deref();
    assert_eq!(notice, Some("That scope no longer waits for an answer."));
}

#[test]
fn a_wheel_and_a_click_reach_the_popup() {
    let mut app = test_app();
    app.view.chosen_agents = Some(AgentSet::NONE);
    app.open_goal_agents();
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(90, 30)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    let at = painted_at(&terminal, app.terminal_area, "[ ] Final audit");
    send_mouse(&mut app, MouseEventKind::ScrollDown, at);
    let press = MouseEventKind::Down(MouseButton::Left);
    send_mouse(&mut app, press, at);
    let chosen = app.agent_choice.as_ref().unwrap().agents;
    assert_eq!(chosen, AgentSet::NONE.with(OptionalAgent::FinalAudit));
}
