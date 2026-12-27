use super::*;
use crate::lean::AttentionItem;
use crate::lean::tui::tests::drawn_app;
use serde_json::json;

const MINUTE: i64 = 60_000;

/// A session with the tasks `a`, `b` and `c`, whose user is at `now`.
fn session(now: i64) -> App {
    let mut app = App::test_app();
    let tasks = ["a", "b", "c"]
        .map(|id| json!({"id": id, "title": format!("Task {id}"), "change_kind": "code"}));
    app.view
        .apply(&json!({"seq": 1, "kind": "plan_proposed", "plan_id": "p",
        "payload": {"tasks": tasks}}));
    app.view.plan = Some("p".into());
    app.user_acts(now);
    app
}

fn task(app: &mut App, id: &str, status: &str) {
    let seq = app.view.after + 1;
    app.view.apply(
        &json!({"seq": seq, "kind": "task", "plan_id": "p", "created_ms": seq,
        "payload": {"id": id, "status": status, "round": 1}}),
    );
}

#[test]
fn whoever_comes_back_is_told_what_they_missed_and_then_left_alone() {
    let left = 1_000_000;
    let mut app = session(left);
    task(&mut app, "a", "approved");
    // A break of a few minutes is no absence.
    assert_eq!(app.absence(left + 10 * MINUTE), None);
    let back = left + 192 * MINUTE;
    // It waits for them on the screen, however long they are away.
    let (since, away) = app.absence(back - MINUTE).unwrap();
    assert_eq!((since, away), (1, 191 * MINUTE as u64));
    task(&mut app, "b", "approved");
    app.user_acts(back);
    app.user_acts(back + 5_000);
    let (since, away) = app.absence(back + 6_000).unwrap();
    assert_eq!(app.view.news_since(since).done, ["Task a", "Task b"]);
    assert_eq!(away, 192 * MINUTE as u64, "the time away stands still");
    assert_eq!(app.absence(back + STAYS_MS), None);
    // What happens while they are here is no news to them.
    task(&mut app, "c", "approved");
    app.user_acts(back + STAYS_MS + 1_000);
    assert_eq!(app.absence(back + STAYS_MS + 2_000), None);
}

#[test]
fn a_report_nobody_could_see_yet_waits_for_its_turn() {
    let left = 1_000_000;
    let mut app = session(left);
    task(&mut app, "a", "approved");
    let back = left + 60 * MINUTE;
    app.user_acts(back);
    // They looked at a plan first.
    let later = back + 3 * MINUTE;
    app.user_acts(later);
    assert!(app.absence(later).is_some());
    assert!(app.absence(later + STAYS_MS - 1).is_some());
    assert_eq!(app.absence(later + STAYS_MS), None);
}

#[test]
fn an_absence_without_news_is_not_worth_a_word() {
    let left = 1_000_000;
    let mut app = session(left);
    task(&mut app, "a", "working");
    assert_eq!(app.absence(left + 600 * MINUTE), None);
    app.run_workflow(Command::WhileAway);
    let notice = app.notice.clone().unwrap();
    assert!(notice.contains("Nothing happened"), "{notice}");
}

#[test]
fn a_report_is_closed_with_a_click_and_told_again_on_request() {
    let now = crate::lean::store::now_ms();
    let mut app = session(now - 60 * MINUTE);
    task(&mut app, "a", "approved");
    task(&mut app, "b", "needs_user");
    app.set_focus(Focus::Graph);
    let shown = |app: &mut App| -> String {
        let terminal = drawn_app(app, 140, 44);
        let cells = terminal.backend().buffer().content.iter();
        cells.map(|cell| cell.symbol()).collect()
    };
    let screen = shown(&mut app);
    for part in [
        "While you were away · 1 h 0 min",
        "✓ 1 done",
        "Task a",
        "✗ 1 stopped",
        "Task b",
    ] {
        assert!(screen.contains(part), "{part}: {screen}");
    }
    let area = app.presence.area;
    app.user_acts(now);
    app.mouse(crossterm::event::MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x + 3,
        row: area.y + 1,
        modifiers: KeyModifiers::NONE,
    });
    assert!(!shown(&mut app).contains("While you were away"));
    app.run_workflow(Command::WhileAway);
    assert!(shown(&mut app).contains("While you were away · 1 h 0 min"));
}

#[test]
fn the_place_in_a_session_outlives_the_window() {
    let state = tempfile::tempdir().unwrap();
    let mut app = App::test_app();
    app.load_history(state.path());
    app.view
        .apply(&json!({"seq": 7, "kind": "notice", "payload": {"text": "x"}}));
    app.user_acts(1_000_000);
    app.save_place();
    let mut next = App::test_app();
    next.load_history(state.path());
    let session = ConversationKey::new(state.path(), next.conversation.clone());
    let seen = Seen {
        seq: app.view.after,
        at_ms: 1_000_000,
    };
    assert_eq!(next.presence.seen.get(&session), Some(&seen));
}

fn waits(app: &mut App, items: &[(&str, AttentionKind, &str)]) {
    let state = std::path::Path::new("/state");
    let scope = app.attention.register(state, "/work/demo".as_ref());
    let turn = scope.poll_turn("/work/demo".as_ref()).unwrap();
    let items = items.iter().map(|(identity, kind, title)| AttentionItem {
        conversation: "s".into(),
        project: "/work/demo".into(),
        label: "Session".into(),
        plan: None,
        task: None,
        role: None,
        kind: *kind,
        subtype: None,
        identity: (*identity).into(),
        arrival_seq: 1,
        created_ms: 1,
        title: (*title).into(),
        status: "waiting".into(),
        reason: None,
    });
    let items: Vec<_> = items.collect();
    let reply = json!({"items": items, "watermark": 1, "complete": true, "failures": []});
    app.attention
        .apply(&scope.daemon, turn.0, turn.1, Ok(reply));
}

#[test]
fn the_user_is_called_once_for_what_stays_open_while_they_are_away() {
    let start = 1_000_000;
    let mut app = session(start);
    let away = start + 10 * MINUTE;
    let question = ("q", AttentionKind::UserDecision, "Which database?");
    waits(&mut app, &[question]);
    assert_eq!(app.call_user(away), None, "it may settle by itself");
    assert_eq!(app.call_user(away + SETTLES_MS - 1), None);
    let call = app.call_user(away + SETTLES_MS).unwrap();
    assert_eq!(
        call,
        "antislop: demo has a question for you: Which database?"
    );
    assert_eq!(app.call_user(away + 2 * SETTLES_MS), None);
    // It is answered, and two others come.
    waits(&mut app, &[]);
    assert_eq!(app.call_user(away + MINUTE), None);
    let stops = [
        ("t", AttentionKind::TaskStop, "Parser"),
        ("a", AttentionKind::Approval, "cargo add regex"),
    ];
    waits(&mut app, &stops);
    assert_eq!(app.call_user(away + 2 * MINUTE), None);
    let call = app.call_user(away + 3 * MINUTE).unwrap();
    assert_eq!(call, "antislop: 2 things wait for you");
}

#[test]
fn whoever_is_here_or_wants_no_notifications_is_not_called() {
    let start = 1_000_000;
    let asks = [("a", AttentionKind::Approval, "cargo add regex")];
    let begin = || {
        let mut app = session(start);
        waits(&mut app, &asks);
        assert_eq!(app.call_user(start), None);
        app
    };
    // They look at the screen, and saw it when they pressed the next key.
    let mut app = begin();
    assert_eq!(app.call_user(start + SETTLES_MS), None);
    app.user_acts(start + SETTLES_MS + 1);
    assert_eq!(app.call_user(start + 60 * MINUTE), None);
    // Another window is in front.
    let mut app = begin();
    app.window_in_front(false, start);
    let call = app.call_user(start + SETTLES_MS).unwrap();
    assert!(call.contains("asks for your approval"), "{call}");
    // They bring it to the front long after the last key.
    let mut app = begin();
    app.window_in_front(false, start);
    app.window_in_front(true, start + 5 * MINUTE);
    assert_eq!(app.call_user(start + 5 * MINUTE), None);
    let mut app = begin();
    app.window_in_front(false, start);
    app.run_workflow(Command::ToggleNotifications);
    assert_eq!(app.notice.as_deref(), Some("Notifications: off"));
    assert_eq!(app.call_user(start + SETTLES_MS), None);
}
