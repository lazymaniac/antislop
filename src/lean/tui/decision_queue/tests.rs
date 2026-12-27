use super::*;
use crate::lean::daemon::{Client, SessionActionKind, SessionActionResult, socket};
use crate::lean::tui::render::direction::Action;
use crate::lean::tui::workspace::ProjectConn;
use crate::lean::tui::{App, InputBuffer, Theme, Update, UpdateReceiver, tests::terminal_text};
use crate::transport;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};
use serde_json::{Value, json};
use std::{
    env,
    io::{BufReader, ErrorKind},
    os::unix::net::{UnixListener, UnixStream},
    path::Path,
    process,
    sync::atomic::Ordering,
    thread,
    time::{Duration, Instant},
};

/// One plain key press, as the frontend's own route receives it.
fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

/// The chat surface with one CLI approval waiting as the head of the
/// decision queue: the two options a dialog offers, nothing written to
/// send, and the focus whose keys the head may hold.
fn chat_app_with_a_queued_approval() -> App {
    let mut app = App::test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.view.apply(&approval_requested(
        3,
        "capture",
        "user",
        "Run the capture check",
    ));
    app
}

/// Which option of the queued decision `id` the frontend has raised as the
/// one a confirm posts, which is the option the dock highlights: the same
/// record the dock reads, since a head nobody moved keeps the answer it
/// arrived with.
fn raised(app: &App, id: &QueueId) -> usize {
    app.raised_options
        .get(&(app.active_conversation_key(), id.clone()))
        .copied()
        .unwrap_or(0)
}

pub(super) fn event(seq: u64, kind: &str, payload: Value) -> Value {
    json!({"seq": seq, "kind": kind, "payload": payload})
}

pub(super) fn approval_requested(seq: u64, request: &str, decider: &str, summary: &str) -> Value {
    event(
        seq,
        "approval_requested",
        json!({
            "request": request,
            "role": "worker:t1",
            "provider": "codex",
            "summary": summary,
            "decider": decider,
            "options": [
                {"id": "allow", "label": "Allow", "decision": "allow_once"},
                {"id": "deny", "label": "Deny", "decision": "deny"}
            ]
        }),
    )
}

pub(super) fn question_requested(seq: u64) -> Value {
    event(
        seq,
        "interview_question",
        json!({
            "id": "scope",
            "context": "Confirm the work scope.",
            "question": "Which scope should the team take?",
            "options": [{"label": "Queue only"}, {"label": "Queue and render"}]
        }),
    )
}

fn session_completed(seq: u64) -> Value {
    event(
        seq,
        "session_completed",
        json!({"branch": "antislop/session/queue", "summary": "Queue ordering landed"}),
    )
}

pub(super) fn apply_page(app: &mut App, events: Vec<Value>) {
    apply_history_page(app, events, false);
}

fn apply_history_page(app: &mut App, events: Vec<Value>, history_pending: bool) {
    if history_pending {
        let page_end = events
            .last()
            .and_then(|event| event["seq"].as_u64())
            .unwrap_or(app.view.after);
        app.history_bounds
            .entry(app.active_conversation_key())
            .or_default()
            .fetch_max(page_end.saturating_add(1), Ordering::SeqCst);
    }
    app.apply_update(Update::Events {
        conversation: app.active_conversation_key(),
        generation: app.generation,
        events,
        idle: false,
        observer: false,
    });
}

fn switched(app: &mut App, conversation: &str) {
    app.open(conversation.into());
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
}

pub(super) fn replay_app() -> (App, UpdateReceiver) {
    replay_app_at(Path::new("/dev/null"))
}

fn replay_app_at(state: &Path) -> (App, UpdateReceiver) {
    let (mut app, updates) = App::test_app_with_client(Client::at(state));
    app.conversation = "session-a".into();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    (app, updates)
}

fn dispatch_reply(updates: &UpdateReceiver, timeout: Duration) -> Option<Update> {
    let deadline = Instant::now() + timeout;
    loop {
        let update = updates
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok()?;
        if matches!(
            update,
            Update::ApprovalResult { .. }
                | Update::SessionAction { .. }
                | Update::InterviewResult { .. }
                | Update::OfferAnswer { .. }
        ) {
            return Some(update);
        }
    }
}

pub(in crate::lean::tui) fn dispatched(updates: &UpdateReceiver) -> Update {
    dispatch_reply(updates, Duration::from_secs(3)).expect("confirmation did not dispatch")
}

pub(in crate::lean::tui) fn assert_no_dispatch(updates: &UpdateReceiver) {
    assert!(
        dispatch_reply(updates, Duration::from_millis(150)).is_none(),
        "a guarded confirmation dispatched an RPC"
    );
}

pub(super) fn frame_text(app: &mut App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(120, 35)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    terminal_text(&terminal)
}

fn assert_compact_retry_dock(app: &mut App, action: SessionActionKind, details: &str, hint: &str) {
    let selected = format!("> Retry {}", view::session_action_name(action));
    for theme in [Theme::new(true, false), Theme::new(false, true)] {
        for width in [40, 48, 60] {
            let mut terminal = Terminal::new(TestBackend::new(width, 8)).unwrap();
            let dock = dock_rows(app, &mut terminal, &theme);
            assert!(dock.iter().any(|row| row.trim() == selected), "{dock:?}");
            if details.len() <= usize::from(app.direction_area.width) {
                assert!(dock.iter().any(|row| row.trim() == details), "{dock:?}");
            }
            // Join wrapped error lines while ignoring terminal cell padding.
            let words = dock
                .iter()
                .flat_map(|row| row.split_whitespace())
                .collect::<Vec<_>>()
                .join(" ");
            for expected in [selected.as_str(), details, hint] {
                assert!(
                    words.contains(expected),
                    "{width}x8 lost {expected:?} (focus={:?}): {dock:?}",
                    app.navigation.focus
                );
            }
        }
    }
}

fn dock_rows(app: &mut App, terminal: &mut Terminal<TestBackend>, theme: &Theme) -> Vec<String> {
    let rendered = terminal
        .draw(|frame| app.draw_with_theme(frame, theme))
        .unwrap();
    let buffer = rendered.buffer;
    buffer
        .content
        .chunks(usize::from(buffer.area.width))
        .skip(usize::from(app.direction_area.y))
        .take(usize::from(app.direction_area.height))
        .enumerate()
        .map(|(index, row)| {
            let holds_mode_indicator =
                usize::from(app.direction_area.y) + index + 1 == usize::from(buffer.area.height);
            let dock = if holds_mode_indicator {
                row.len() - 3
            } else {
                row.len()
            };
            row[..dock].iter().map(|cell| cell.symbol()).collect()
        })
        .collect()
}

fn transcript_text(app: &mut App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(120, 80)).unwrap();
    terminal
        .draw(|frame| app.draw_transcript(frame, frame.area(), &Theme::new(true, false)))
        .unwrap();
    terminal_text(&terminal)
}

fn completion_result(
    app: &App,
    seq: u64,
    action: SessionActionKind,
) -> Option<SessionActionResult> {
    let Some(view::TranscriptCard::Completion { actions, .. }) = app
        .view
        .completion_for(&view::CompletionTarget::Sequence(seq))
    else {
        panic!("completion {seq} was not projected");
    };
    result_for(actions, action)
}

fn pr_success() -> Value {
    event(
        6,
        "session_action_result",
        json!({
            "action": "create_pr",
            "result": {"status": "succeeded", "summary": "PR #12 opened"}
        }),
    )
}

fn create_pr_message(event_seq: u64, message_seq: u64) -> Value {
    event(
        event_seq,
        "message",
        json!({
            "seq": message_seq,
            "author": "user",
            "text": "Continue this completed session by creating a pull request for its preserved branch."
        }),
    )
}

fn action_turn(seq: u64, kind: &str, turn: &str, messages: &[u64]) -> Value {
    let mut value = event(
        seq,
        kind,
        json!({"role": "orchestrator", "action_messages": messages}),
    );
    value["turn_id"] = json!(turn);
    value
}

#[test]
fn approval_submission_survives_switch_during_replay() {
    let (mut app, updates) = replay_app();
    let approval = approval_requested(501, "cli", "user", "Allow?");
    let head = QueueId::Approval("cli".into());
    apply_page(&mut app, vec![approval.clone()]);
    assert!(app.key(key(KeyCode::Enter)));
    let Update::ApprovalResult {
        conversation,
        request,
        operation_id,
        ..
    } = dispatched(&updates)
    else {
        panic!("expected an approval attempt");
    };
    assert_eq!(conversation.conversation, "session-a");
    assert_eq!(request, "cli");
    assert_eq!(
        app.submission(&head).operation(),
        Some(operation_id.as_str())
    );

    switched(&mut app, "session-b");
    switched(&mut app, "session-a");
    app.apply_update(Update::Notice("unrelated transport update".into()));
    apply_history_page(
        &mut app,
        vec![event(1, "notice", json!({"text": "Partial history"}))],
        true,
    );
    assert!(app.decision_queue().is_empty());
    apply_page(&mut app, vec![approval.clone()]);
    assert!(app.key(key(KeyCode::Enter)));
    assert_eq!(
        app.submission(&head).operation(),
        Some(operation_id.as_str())
    );
    assert_no_dispatch(&updates);

    switched(&mut app, "session-b");
    apply_page(&mut app, vec![approval.clone()]);
    app.apply_update(Update::ApprovalResult {
        conversation,
        request,
        operation_id: operation_id.clone(),
        result: Ok(()),
        delivery_uncertain: false,
    });
    assert_eq!(app.submission(&head), Submit::Idle);
    switched(&mut app, "session-a");
    apply_page(&mut app, vec![approval]);
    assert_eq!(
        app.submission(&head),
        Submit::Accepted {
            operation_id,
            answer: "allow".into(),
        }
    );
    assert!(app.key(key(KeyCode::Enter)));
    assert_no_dispatch(&updates);
}

#[test]
fn lost_approval_acknowledgement_keeps_replayed_answer_pending() {
    let state = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(socket(state.path())).unwrap();
    let daemon = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        // Read the answer without acknowledging it, as when a daemon
        // disconnects after committing the answer.
        crate::transport::read::<Value>(&mut BufReader::new(stream))
            .unwrap()
            .unwrap()
    });
    let (mut app, updates) = App::test_app_with_client(Client::at(state.path()));
    app.conversation = "session-a".into();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    let approval = approval_requested(4, "cli", "user", "Allow?");
    let head = QueueId::Approval("cli".into());
    apply_page(&mut app, vec![approval.clone()]);
    assert!(app.key(key(KeyCode::Enter)));

    let reply = dispatched(&updates);
    let Update::ApprovalResult {
        operation_id,
        result: Err(error),
        delivery_uncertain: true,
        ..
    } = &reply
    else {
        panic!("the lost reply did not preserve delivery uncertainty");
    };
    let request = daemon.join().unwrap();
    assert_eq!(request["request"]["op"], "answer_approval");
    assert_eq!(request["request"]["operation_id"], operation_id.as_str());
    assert_eq!(request["request"]["choice"], "allow");

    switched(&mut app, "session-b");
    switched(&mut app, "session-a");
    apply_page(&mut app, vec![approval]);
    let pending = Submit::AwaitingResolution {
        operation_id: operation_id.clone(),
        answer: "allow".into(),
        error: error.clone(),
    };
    app.apply_update(reply);
    assert_eq!(app.submission(&head), pending);
    assert!(frame_text(&mut app).contains("the daemon disconnected"));
    dock(&mut app);
    for code in [KeyCode::Enter, KeyCode::Char('2'), KeyCode::Enter] {
        assert!(app.key(key(code)));
    }
    assert_eq!(app.submission(&head), pending);
    assert_no_dispatch(&updates);

    apply_page(
        &mut app,
        vec![event(5, "approval_resolved", json!({"request": "cli"}))],
    );
    assert_eq!(app.submission(&head), Submit::Idle);
    assert!(app.decision_queue().is_empty());
}

#[test]
fn approval_refusal_during_partial_replay_allows_same_choice_retry() {
    let (mut app, updates) = replay_app();
    let approval = approval_requested(501, "cli", "user", "Allow?");
    let head = QueueId::Approval("cli".into());
    apply_page(&mut app, vec![approval.clone()]);
    dock(&mut app);
    assert!(app.key(key(KeyCode::Char('2'))));
    app.input = InputBuffer::with_text("draft for the first session");
    assert!(app.key(key(KeyCode::Enter)));
    let Update::ApprovalResult {
        conversation,
        request,
        operation_id,
        ..
    } = dispatched(&updates)
    else {
        panic!("expected an approval attempt");
    };

    switched(&mut app, "session-b");
    assert!(app.input.is_empty());
    app.input = InputBuffer::with_text("separate draft for the second session");
    switched(&mut app, "session-a");
    assert_eq!(app.input.text, "draft for the first session");
    apply_history_page(
        &mut app,
        vec![event(1, "notice", json!({"text": "Partial history"}))],
        true,
    );
    assert!(app.decision_queue().is_empty());
    let refusal = "daemon refused: the approval choice could not be applied";
    app.apply_update(Update::ApprovalResult {
        conversation: conversation.clone(),
        request: request.clone(),
        operation_id: operation_id.clone(),
        result: Err(refusal.into()),
        delivery_uncertain: false,
    });
    apply_page(&mut app, vec![approval]);
    assert!(frame_text(&mut app).contains(refusal));
    dock(&mut app);
    assert!(app.key(key(KeyCode::Enter)));
    let retry = app.submission(&head);
    let Submit::Sending {
        operation_id: retry_id,
        answer,
    } = &retry
    else {
        panic!("the failed approval could not be retried");
    };
    assert_eq!(answer, "deny");
    assert_ne!(retry_id, &operation_id);
    let retry_reply = dispatched(&updates);
    assert!(
        matches!(&retry_reply, Update::ApprovalResult { operation_id, .. } if operation_id == retry_id)
    );
    assert!(app.key(key(KeyCode::Enter)));
    assert_eq!(app.submission(&head), retry);
    assert_no_dispatch(&updates);

    apply_page(
        &mut app,
        vec![event(502, "approval_resolved", json!({"request": request}))],
    );
    assert_eq!(app.submission(&head), Submit::Idle);
    assert!(app.decision_queue().is_empty());
    assert!(
        !app.raised_options
            .contains_key(&(conversation, head.clone()))
    );
    app.apply_update(retry_reply);
    assert_eq!(app.submission(&head), Submit::Idle);
    switched(&mut app, "session-b");
    assert_eq!(app.input.text, "separate draft for the second session");
}

#[test]
fn resolved_approval_cannot_be_resubmitted_from_incomplete_replay() {
    let (mut app, updates) = replay_app();
    let approval = approval_requested(4, "cli", "user", "Allow?");
    let resolved = event(7, "approval_resolved", json!({"request": "cli"}));
    let head = QueueId::Approval("cli".into());
    apply_page(&mut app, vec![approval.clone()]);
    assert!(app.key(key(KeyCode::Enter)));
    let Update::ApprovalResult {
        conversation,
        request,
        operation_id,
        ..
    } = dispatched(&updates)
    else {
        panic!("expected an approval attempt");
    };
    app.apply_update(Update::ApprovalResult {
        conversation,
        request,
        operation_id,
        result: Ok(()),
        delivery_uncertain: false,
    });
    apply_page(&mut app, vec![resolved.clone()]);
    assert_eq!(app.submission(&head), Submit::Idle);

    switched(&mut app, "session-b");
    switched(&mut app, "session-a");
    apply_history_page(&mut app, vec![approval], true);
    assert_eq!(app.decision_queue()[0].id, head);
    assert!(app.key(key(KeyCode::Enter)));
    assert_eq!(app.submission(&head), Submit::Idle);
    assert_no_dispatch(&updates);
    apply_page(&mut app, vec![resolved]);
    assert!(app.decision_queue().is_empty());
}

#[test]
fn completion_submission_survives_switch_during_paged_replay() {
    let actions = [
        ('1', SessionActionKind::ContinueWork, "continue_work"),
        ('2', SessionActionKind::CreatePr, "create_pr"),
        ('3', SessionActionKind::MergeWithMain, "merge_with_main"),
    ];
    for ((digit, action, wire_name), refused) in actions
        .into_iter()
        .flat_map(|action| [false, true].map(|refused| (action, refused)))
    {
        let state = tempfile::tempdir().unwrap();
        let path = socket(state.path());
        let mut listener = refused.then(|| UnixListener::bind(&path).unwrap());
        let details = if refused {
            "fixture daemon refused the completion action".to_owned()
        } else {
            UnixStream::connect(&path).unwrap_err().to_string()
        };
        let (mut app, updates) = replay_app_at(state.path());
        app.enhanced_keyboard = false;
        let completion = session_completed(4);
        apply_page(&mut app, vec![completion.clone()]);
        dock(&mut app);
        assert!(app.key(key(KeyCode::Char(digit))));
        assert!(app.key(key(KeyCode::Enter)));
        if let Some(listener) = &listener {
            listener.set_nonblocking(true).unwrap();
            let (mut stream, request) = completion_rpc(listener, Duration::from_secs(3)).unwrap();
            assert_eq!(request["action"], wire_name);
            crate::transport::write(
                &mut stream,
                &json!({"data": {"status": "failed", "details": details}}),
            )
            .unwrap();
        }
        let reply = dispatched(&updates);
        assert!(matches!(&reply, Update::SessionAction {
            completion: 4, action: received, delivery_uncertain: false,
            result: SessionActionResult::Failed { details: raw }, ..
        } if *received == action && raw == &details));

        switched(&mut app, "session-b");
        switched(&mut app, "session-a");
        apply_page(
            &mut app,
            vec![event(1, "notice", json!({"text": "Partial history"}))],
        );
        assert!(app.decision_queue().is_empty());
        apply_page(&mut app, vec![completion.clone()]);
        assert!(app.key(key(KeyCode::Enter)));
        assert_eq!(
            completion_result(&app, 4, action),
            Some(SessionActionResult::Queued { message: 0 })
        );
        assert_no_dispatch(&updates);

        app.apply_update(copy_completion_reply(&reply));
        switched(&mut app, "session-b");
        switched(&mut app, "session-a");
        apply_page(&mut app, vec![completion]);
        let label = format!("Retry {}", view::session_action_name(action));
        let frame = frame_text(&mut app);
        assert!(frame.contains(&label), "{frame}");
        assert!(frame.contains("Alt+R then Enter to retry"), "{frame}");
        assert!(frame.contains(&details), "{frame}");
        assert!(!frame.contains("delivery uncertain"), "{frame}");
        for focus in [NavigationFocus::Navigation, NavigationFocus::Composer] {
            app.navigation.focus = focus;
            app.prompt_focus = PromptFocus::Focused;
            assert_compact_retry_dock(&mut app, action, &details, "Alt+R then Enter to retry");
        }
        app.set_focus(Focus::Chat);
        app.navigation.focus = NavigationFocus::Composer;

        let listener = listener.get_or_insert_with(|| UnixListener::bind(&path).unwrap());
        listener.set_nonblocking(true).unwrap();
        let held_enter =
            KeyEvent::new_with_kind(KeyCode::Enter, KeyModifiers::NONE, KeyEventKind::Repeat);
        assert!(app.key(held_enter));
        // Legacy terminals report the same Press for a new Enter and autorepeat.
        for _ in 0..3 {
            assert!(app.key(key(KeyCode::Enter)));
        }
        assert!(completion_rpc(listener, Duration::from_millis(150)).is_none());
        assert_eq!(
            completion_result(&app, 4, action),
            Some(SessionActionResult::Failed {
                details: details.clone(),
            })
        );
        assert!(app.key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::ALT)));
        assert!(completion_rpc(listener, Duration::from_millis(150)).is_none());
        let frame = frame_text(&mut app);
        assert!(frame.contains(&details), "{frame}");
        assert!(!frame.contains("Alt+R then Enter to retry"), "{frame}");
        assert!(frame.contains("Enter to retry"), "{frame}");
        assert_compact_retry_dock(&mut app, action, &details, "Enter to retry");
        assert!(app.key(key(KeyCode::Enter)));
        let (mut stream, request) = completion_rpc(listener, Duration::from_secs(3)).unwrap();
        assert_eq!(request["action"], wire_name);
        app.apply_update(reply);
        assert!(app.key(key(KeyCode::Enter)));
        assert!(completion_rpc(listener, Duration::from_millis(150)).is_none());
        assert!(!frame_text(&mut app).contains(&details));

        crate::transport::write(
            &mut stream,
            &json!({"data": {"status": "queued", "message": 1}}),
        )
        .unwrap();
        app.apply_update(dispatched(&updates));
        assert!(app.session_action_submissions[&app.active_conversation_key()].contains_key(&4));
        apply_page(
            &mut app,
            vec![event(
                5,
                "message",
                json!({"seq": 1, "author": "user", "text": action.request_text()}),
            )],
        );
        assert!(app.session_action_submissions.is_empty());
    }
}

#[test]
fn workbench_completion_refusal_requires_the_dock_retry_gesture() {
    for enhanced in [false, true] {
        let state = tempfile::tempdir().unwrap();
        let listener = UnixListener::bind(socket(state.path())).unwrap();
        listener.set_nonblocking(true).unwrap();
        let (mut app, updates) = replay_app_at(state.path());
        app.enhanced_keyboard = enhanced;
        apply_page(&mut app, vec![session_completed(4)]);
        app.open_details("conversation".into());
        frame_text(&mut app);

        // The digit raises the option, like in every other decision; Enter
        // confirms it.
        assert!(app.key(key(KeyCode::Char('1'))));
        assert!(completion_rpc(&listener, Duration::from_millis(150)).is_none());
        assert!(app.key(key(KeyCode::Enter)));
        let (mut stream, request) = completion_rpc(&listener, Duration::from_secs(3)).unwrap();
        assert_eq!(request["action"], "continue_work");
        let raw_error = "fixture daemon refused the completion action";
        crate::transport::write(
            &mut stream,
            &json!({"data": {"status": "failed", "details": raw_error}}),
        )
        .unwrap();
        drop(stream);
        app.apply_update(dispatched(&updates));
        let frame = frame_text(&mut app);
        assert!(frame.contains(raw_error), "{frame}");
        assert!(frame.contains("Alt+R then Enter to retry"), "{frame}");
        assert_compact_retry_dock(
            &mut app,
            SessionActionKind::ContinueWork,
            raw_error,
            "Alt+R then Enter to retry",
        );

        let digit = KeyEvent::new_with_kind(
            KeyCode::Char('1'),
            KeyModifiers::NONE,
            if enhanced {
                KeyEventKind::Repeat
            } else {
                KeyEventKind::Press
            },
        );
        assert!(app.key(digit));
        assert!(app.key(key(KeyCode::Enter)));
        assert!(completion_rpc(&listener, Duration::from_millis(150)).is_none());
        assert!(app.key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::ALT)));
        assert!(app.key(digit));
        assert!(completion_rpc(&listener, Duration::from_millis(150)).is_none());
        let frame = frame_text(&mut app);
        assert!(frame.contains(raw_error), "{frame}");
        assert!(frame.contains("Enter to retry"), "{frame}");

        assert!(app.key(key(KeyCode::Enter)));
        let (mut stream, request) = completion_rpc(&listener, Duration::from_secs(3)).unwrap();
        assert_eq!(request["action"], "continue_work");
        assert!(app.key(key(KeyCode::Enter)));
        assert!(completion_rpc(&listener, Duration::from_millis(150)).is_none());
        crate::transport::write(
            &mut stream,
            &json!({"data": {"status": "failed", "details": raw_error}}),
        )
        .unwrap();
        drop(stream);
        app.apply_update(dispatched(&updates));
        assert!(app.key(key(KeyCode::Enter)));
        assert!(app.key(digit));
        assert!(completion_rpc(&listener, Duration::from_millis(150)).is_none());
    }
}

#[test]
fn lost_continue_reply_stays_guarded_and_history_can_withdraw_the_card() {
    for committed in [false, true] {
        let state = tempfile::tempdir().unwrap();
        let listener = UnixListener::bind(socket(state.path())).unwrap();
        listener.set_nonblocking(true).unwrap();
        let (mut app, updates) = replay_app_at(state.path());
        let completion = session_completed(4);
        apply_page(&mut app, vec![completion.clone()]);
        assert!(app.key(key(KeyCode::Enter)));
        let (stream, request) = completion_rpc(&listener, Duration::from_secs(3)).unwrap();
        assert_eq!(request["action"], "continue_work");
        let history = if committed {
            vec![event(
                5,
                "message",
                json!({"seq": 1, "author": "user", "text": SessionActionKind::ContinueWork.request_text()}),
            )]
        } else {
            vec![]
        };
        drop(stream);
        let reply = dispatched(&updates);
        assert!(matches!(&reply, Update::SessionAction {
            completion: 4, action: SessionActionKind::ContinueWork, delivery_uncertain: true,
            result: SessionActionResult::Failed { details }, ..
        } if details == "the daemon disconnected"));
        app.apply_update(copy_completion_reply(&reply));
        for replayed in [false, true] {
            if replayed {
                switched(&mut app, "session-b");
                switched(&mut app, "session-a");
                apply_page(&mut app, vec![completion.clone()]);
            }
            for focus in [NavigationFocus::Navigation, NavigationFocus::Composer] {
                app.navigation.focus = focus;
                for theme in [Theme::new(true, false), Theme::new(false, true)] {
                    for width in [40, 48, 60, 72, 80] {
                        let mut terminal = Terminal::new(TestBackend::new(width, 8)).unwrap();
                        terminal
                            .draw(|frame| app.draw_with_theme(frame, &theme))
                            .unwrap();
                        let frame = terminal_text(&terminal);
                        for expected in [
                            &theme.chrome("Continue work · delivery uncertain"),
                            "the daemon disconnected",
                            "Retrying could repeat the action.",
                        ] {
                            assert!(
                                frame.contains(expected),
                                "{width}x8 lost {expected:?} (replayed={replayed}, focus={focus:?}): {frame}"
                            );
                        }
                        assert!(app.direction_choices.is_empty());
                    }
                }
            }
        }
        app.set_focus(Focus::Chat);
        app.navigation.focus = NavigationFocus::Composer;

        let mut received_empty_history = false;
        for _ in 0..2 {
            let frame = frame_text(&mut app);
            assert!(
                frame.contains(&Theme::from_env().chrome("Continue work · delivery uncertain")),
                "{frame}"
            );
            assert!(frame.contains(view::COMPLETION_DELIVERY_WAIT), "{frame}");
            assert!(frame.contains(view::COMPLETION_RETRY_RISK), "{frame}");
            assert!(frame.contains("the daemon disconnected"), "{frame}");
            assert!(!frame.contains("enter confirm"), "{frame}");
            assert!(app.direction_choices.is_empty());
            assert!(app.key(key(KeyCode::Enter)));
            assert!(completion_rpc(&listener, Duration::from_millis(150)).is_none());
            while let Ok(update) = updates.try_recv() {
                if matches!(&update, Update::Events { generation, events, .. }
                    if *generation == app.generation && events.is_empty())
                {
                    app.apply_update(update);
                    received_empty_history = true;
                }
            }
        }
        assert!(
            received_empty_history,
            "the reopened poller returned no empty page"
        );
        let transcript = transcript_text(&mut app);
        assert!(transcript.contains("Continue work · delivery uncertain"));
        assert!(transcript.contains("the daemon disconnected"));

        apply_page(&mut app, history);
        if !committed {
            assert_eq!(app.decision_queue()[0].id, QueueId::Completion(4));
            continue;
        }
        assert!(app.decision_queue().is_empty());
        // The persisted continuation withdraws the card. Only an exact receipt
        // can distinguish this submission from another client's same-text request.
        assert!(
            app.session_action_submissions[&app.active_conversation_key()][&4][0]
                .delivery_uncertain
        );
        assert_eq!(
            completion_result(&app, 4, SessionActionKind::ContinueWork),
            Some(SessionActionResult::Queued { message: 1 })
        );

        apply_page(&mut app, vec![session_completed(6)]);
        dock(&mut app);
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let (mut stream, request) = completion_rpc(&listener, Duration::from_secs(3)).unwrap();
        assert_eq!(request["action"], "create_pr");
        app.apply_update(copy_completion_reply(&reply));
        assert_eq!(
            completion_result(&app, 6, SessionActionKind::CreatePr),
            Some(SessionActionResult::Queued { message: 0 })
        );
        crate::transport::write(
            &mut stream,
            &json!({"data": {"status": "queued", "message": 2}}),
        )
        .unwrap();
        app.apply_update(dispatched(&updates));
        let mut success = pr_success();
        success["seq"] = json!(8);
        apply_page(&mut app, vec![create_pr_message(7, 2), success]);
        app.apply_update(reply);
        assert_eq!(
            completion_result(&app, 6, SessionActionKind::CreatePr),
            Some(SessionActionResult::Succeeded {
                summary: "PR #12 opened".into()
            })
        );
        let submissions = &app.session_action_submissions[&app.active_conversation_key()];
        assert!(submissions[&4][0].delivery_uncertain);
        assert!(!submissions.contains_key(&6));
    }
}

#[test]
fn compact_uncertain_completion_exposes_timeout_and_decode_diagnostics() {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;

    // Seven bases joined by viramas form one seven-column grapheme.
    const CONJUNCT: &str = "क्क्क्क्क्क्क";
    assert_eq!(CONJUNCT.graphemes(true).count(), 1);
    assert_eq!(CONJUNCT.width(), 7);
    for malformed in [false, true] {
        let state = tempfile::tempdir().unwrap();
        let listener = UnixListener::bind(socket(state.path())).unwrap();
        listener.set_nonblocking(true).unwrap();
        let (mut app, updates) = replay_app_at(state.path());
        apply_page(&mut app, vec![session_completed(4)]);
        let action = if malformed {
            dock(&mut app);
            assert!(app.key(key(KeyCode::Char('3'))));
            SessionActionKind::MergeWithMain
        } else {
            SessionActionKind::ContinueWork
        };
        assert!(app.key(key(KeyCode::Enter)));
        let (mut stream, request) = completion_rpc(&listener, Duration::from_secs(3)).unwrap();
        assert_eq!(
            request["action"],
            if malformed {
                "merge_with_main"
            } else {
                "continue_work"
            }
        );
        if malformed {
            crate::transport::write(
                &mut stream,
                &json!({"data": {"status": format!("invalid reply from the fixture with {CONJUNCT} 👩‍💻 and a combining e\u{301} before the diagnostic tail")}}),
            )
            .unwrap();
        }
        // Keep the accepted socket open for the real client's read timeout.
        let reply = dispatch_reply(&updates, Duration::from_secs(15)).expect("missing reply");
        drop(stream);
        let Update::SessionAction {
            result: SessionActionResult::Failed { details },
            delivery_uncertain: true,
            ..
        } = &reply
        else {
            panic!("expected an uncertain delivery diagnostic");
        };
        assert!(
            details.contains(if malformed {
                "unknown variant"
            } else {
                "os error"
            }),
            "{details}"
        );
        let words = details.split_whitespace().collect::<Vec<_>>().join(" ");
        let prefix: String = words.graphemes(true).take(4).collect();
        app.apply_update(reply);
        let name = view::session_action_name(action);
        let heading = format!("{name} · delivery uncertain");
        let compact = |text: &str| text.split_whitespace().collect::<String>();
        for theme in [Theme::new(true, false), Theme::new(false, true)] {
            let (compact_hint, short_hint, tiny_hint) = if theme.ascii {
                ("Alt+^/v", "Alt^v", "^/v")
            } else {
                ("Alt+↑/↓", "Alt↑↓", "↑/↓")
            };
            for (width, height) in [
                (12, 5),
                (13, 5),
                (14, 5),
                (16, 8),
                (20, 8),
                (24, 8),
                (32, 8),
                (36, 8),
                (40, 5),
                (40, 8),
                (48, 8),
                (60, 8),
            ] {
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                let first = dock_rows(&mut app, &mut terminal, &theme);
                let error_area = app.completion_error_scroll.area;
                let start = usize::from(error_area.y - app.direction_area.y);
                let context = first[..start].join(" ");
                let context = context.split_whitespace().collect::<Vec<_>>().join(" ");
                assert!(
                    context.contains(name) && context.contains("delivery uncertain"),
                    "{width}x{height} lost the action or uncertainty status: {first:?}"
                );
                let pinned_risk = context.to_lowercase().contains("repeat");
                if height == 8 {
                    assert!(
                        pinned_risk,
                        "{width}x{height} lost the retry warning: {first:?}"
                    );
                }
                if height == 8 && width >= 40 {
                    assert!(first[0].contains(&theme.chrome(&heading)), "{first:?}");
                    assert!(first[1].contains(view::COMPLETION_RETRY_RISK), "{first:?}");
                }
                assert!(first[start].trim_start().starts_with(&prefix), "{first:?}");
                let single_row = width <= 14 || matches!((width, height), (16, 8) | (40, 5));
                if malformed && single_row {
                    assert_eq!(error_area.height, 1, "{width}x{height}: {first:?}");
                    let hinted = |row: &str| {
                        [compact_hint, short_hint, tiny_hint]
                            .iter()
                            .any(|hint| row.trim_end().ends_with(hint))
                    };
                    assert!(hinted(&first[start]), "{first:?}");
                    assert!(app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::ALT)));
                    let next = dock_rows(&mut app, &mut terminal, &theme);
                    assert_eq!(&next[..start], &first[..start]);
                    assert_ne!(next[start], first[start]);
                    assert!(hinted(&next[start]), "{next:?}");
                    assert!(app.key(KeyEvent::new(KeyCode::Up, KeyModifiers::ALT)));
                    assert_eq!(dock_rows(&mut app, &mut terminal, &theme), first);
                }
                let mut expected = compact(&words);
                let mut current = first.clone();
                let mut read = String::new();
                let mut saw_conjunct_with_hint = false;
                let short_wait = matches!((width, height), (20, 8) | (24, 8));
                let wait = if short_wait {
                    "Waiting for history."
                } else {
                    view::COMPLETION_DELIVERY_WAIT
                };
                let scroll_limit = words.len()
                    + view::COMPLETION_DELIVERY_WAIT.len()
                    + view::COMPLETION_RETRY_RISK.len();
                for _ in 0..=scroll_limit {
                    assert!(app.direction_choices.is_empty());
                    assert_eq!(&current[..start], &first[..start]);
                    let visible_rows = app.completion_error_scroll.area.height;
                    let end = start + usize::from(visible_rows);
                    let rows = current[start..end].iter().map(|row| row.trim());
                    let mut visible = rows.filter_map(|row| {
                        if visible_rows > 1 && row.starts_with("Alt+") {
                            return None;
                        }
                        let with_hint = row
                            .strip_suffix(compact_hint)
                            .or_else(|| row.strip_suffix(short_hint))
                            .or_else(|| row.strip_suffix(tiny_hint));
                        saw_conjunct_with_hint |=
                            with_hint.is_some_and(|text| text.contains(CONJUNCT));
                        Some(compact(with_hint.unwrap_or(row)))
                    });
                    let top = visible.next().unwrap();
                    app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::ALT));
                    let next = dock_rows(&mut app, &mut terminal, &theme);
                    read.push_str(&top);
                    if next == current {
                        read.extend(visible);
                        if short_wait {
                            assert_eq!(current[start].trim(), wait, "{width}x{height}");
                        }
                        expected.push_str(&compact(wait));
                        if !pinned_risk {
                            expected.push_str(&compact(view::COMPLETION_RETRY_RISK));
                        }
                        break;
                    }
                    current = next;
                }
                assert_eq!(read, expected, "{width}x{height} lost diagnostic text");
                let fits_shortcut_beside_grapheme = (13..=14).contains(&width);
                if malformed && fits_shortcut_beside_grapheme {
                    assert!(saw_conjunct_with_hint, "{width}x{height} lost the shortcut");
                }
                if malformed && (width, height) == (40, 8) {
                    let area = app.completion_error_scroll.area;
                    assert!(app.mouse(crossterm::event::MouseEvent {
                        kind: crossterm::event::MouseEventKind::ScrollUp,
                        column: area.x,
                        row: area.y,
                        modifiers: KeyModifiers::NONE,
                    }));
                    let previous = dock_rows(&mut app, &mut terminal, &theme);
                    assert_ne!(previous[start], current[start]);
                    assert_eq!(&previous[..start], &current[..start]);
                    assert!(app.key(KeyEvent::new(KeyCode::Down, KeyModifiers::ALT)));
                    assert_eq!(dock_rows(&mut app, &mut terminal, &theme), current);
                }
            }
        }
        assert!(app.key(key(KeyCode::Enter)));
        assert!(completion_rpc(&listener, Duration::from_millis(150)).is_none());
    }
}

fn completion_rpc(listener: &UnixListener, timeout: Duration) -> Option<(UnixStream, Value)> {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let request = crate::transport::read::<Value>(&mut BufReader::new(&stream))
                    .unwrap()
                    .unwrap()["request"]
                    .clone();
                if request["op"] == "session_action" {
                    return Some((stream, request));
                }
                // Conversation switches also reconnect the history poller.
                let _ = crate::transport::write(&mut stream, &json!({"data": {"events": []}}));
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(error) => panic!("fixture accept failed: {error}"),
        }
    }
    None
}

fn copy_completion_reply(reply: &Update) -> Update {
    let Update::SessionAction {
        conversation,
        completion,
        operation_id,
        action,
        result,
        delivery_uncertain,
    } = reply
    else {
        panic!("expected a completion RPC reply");
    };
    Update::SessionAction {
        conversation: conversation.clone(),
        completion: *completion,
        operation_id: operation_id.clone(),
        action: *action,
        result: result.clone(),
        delivery_uncertain: *delivery_uncertain,
    }
}

#[test]
fn same_text_continue_requests_keep_the_newer_completion_actionable() {
    let action = SessionActionKind::ContinueWork;
    let older = session_completed(4);
    let newer = session_completed(8);
    let request = |at, seq| {
        event(
            at,
            "message",
            json!({"seq": seq, "author": "user", "text": action.request_text()}),
        )
    };
    let first = request(5, 1);
    let second = request(9, 2);

    for (lost_reply, reply_before_second) in [(false, false), (true, false), (true, true)] {
        let (mut app, updates) = replay_app();
        apply_page(&mut app, vec![older.clone()]);
        assert!(app.key(key(KeyCode::Enter)));
        let mut reply = dispatched(&updates);
        let Update::SessionAction {
            completion: 4,
            result,
            delivery_uncertain,
            ..
        } = &mut reply
        else {
            panic!("expected confirmation on completion 4");
        };
        *delivery_uncertain = lost_reply;
        *result = if lost_reply {
            SessionActionResult::Failed {
                details: "daemon disconnected before acknowledging".into(),
            }
        } else {
            SessionActionResult::Queued { message: 2 }
        };

        let mut reply = Some(reply);
        apply_page(&mut app, vec![first.clone()]);
        if reply_before_second {
            app.apply_update(reply.take().unwrap());
        }
        apply_page(&mut app, vec![newer.clone()]);
        apply_page(&mut app, vec![second.clone()]);
        if let Some(reply) = reply {
            app.apply_update(reply);
        }

        let assert_outcomes = |app: &App| {
            let expected_message = if lost_reply {
                let attempt =
                    &app.session_action_submissions[&app.active_conversation_key()][&4][0];
                assert!(attempt.delivery_uncertain);
                assert!(
                    attempt
                        .observed_requests
                        .iter()
                        .any(|item| item.message == 1)
                );
                1
            } else {
                assert!(app.session_action_submissions.is_empty());
                2
            };
            assert_eq!(
                completion_result(app, 4, action),
                Some(SessionActionResult::Queued {
                    message: expected_message
                })
            );
            assert_eq!(completion_result(app, 8, action), None);
            assert_eq!(app.decision_queue()[0].id, QueueId::Completion(8));
        };
        assert_outcomes(&app);
        switched(&mut app, "session-b");
        switched(&mut app, "session-a");
        apply_history_page(&mut app, vec![older.clone(), first.clone()], true);
        apply_history_page(&mut app, vec![newer.clone()], true);
        apply_page(&mut app, vec![second.clone()]);
        assert_outcomes(&app);
        assert_no_dispatch(&updates);
        assert!(app.key(key(KeyCode::Enter)));
        assert!(matches!(
            dispatched(&updates),
            Update::SessionAction {
                completion: 8,
                action: SessionActionKind::ContinueWork,
                ..
            }
        ));
        assert!(app.key(key(KeyCode::Enter)));
        assert_no_dispatch(&updates);
    }
}

#[test]
fn newer_continue_refusal_survives_ambiguous_history_across_pages() {
    let action = SessionActionKind::ContinueWork;
    let older = session_completed(4);
    let newer = session_completed(8);
    let request = |at, seq| {
        event(
            at,
            "message",
            json!({"seq": seq, "author": "user", "text": action.request_text()}),
        )
    };
    let first = request(9, 1);
    let second = request(10, 2);
    let lost = SessionActionResult::Failed {
        details: "older acknowledgement lost".into(),
    };
    let refused = SessionActionResult::Failed {
        details: "newer action refused".into(),
    };
    for split in [true, false] {
        let (mut app, updates) = replay_app();
        for (seq, card, reply, uncertain) in
            [(4, &older, &lost, true), (8, &newer, &refused, false)]
        {
            apply_page(&mut app, vec![card.clone()]);
            assert!(app.key(key(KeyCode::Enter)));
            let mut update = dispatched(&updates);
            let Update::SessionAction {
                completion,
                result,
                delivery_uncertain,
                ..
            } = &mut update
            else {
                panic!("expected a Continue work attempt");
            };
            assert_eq!(*completion, seq);
            *result = reply.clone();
            *delivery_uncertain = uncertain;
            app.apply_update(update);
        }

        let assert_outcomes = |app: &App| {
            assert_eq!(completion_result(app, 8, action), Some(refused.clone()));
            assert_eq!(completion_result(app, 4, action), Some(lost.clone()));
            assert_eq!(app.decision_queue()[0].id, QueueId::Completion(8));
            assert!(
                app.session_action_submissions[&app.active_conversation_key()][&4][0]
                    .delivery_uncertain
            );
            assert!(
                app.session_action_acknowledgements
                    .get(&app.active_conversation_key())
                    .is_none_or(|receipts| receipts.is_empty())
            );
        };
        if split {
            apply_page(&mut app, vec![first.clone()]);
            apply_page(&mut app, vec![second.clone()]);
        } else {
            apply_page(&mut app, vec![first.clone(), second.clone()]);
        }
        assert_outcomes(&app);
        switched(&mut app, "session-b");
        switched(&mut app, "session-a");
        apply_page(&mut app, vec![older.clone(), newer.clone()]);
        apply_page(&mut app, vec![first.clone(), second.clone()]);
        assert_outcomes(&app);
        assert!(frame_text(&mut app).contains("newer action refused"));

        assert!(app.key(key(KeyCode::Enter)));
        assert_no_dispatch(&updates);
        assert!(app.key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::ALT)));
        assert!(app.key(key(KeyCode::Enter)));
        assert!(matches!(
            dispatched(&updates),
            Update::SessionAction {
                completion: 8,
                action: SessionActionKind::ContinueWork,
                ..
            }
        ));
        assert!(app.key(key(KeyCode::Enter)));
        assert_no_dispatch(&updates);
    }
}

#[test]
fn replay_cannot_confirm_a_superseded_completion() {
    let (mut app, updates) = replay_app();
    let action = SessionActionKind::CreatePr;
    let older = session_completed(4);
    let resumed = event(5, "message", json!({"author": "user", "text": "Continue"}));
    let newer = session_completed(7);
    apply_page(
        &mut app,
        vec![older.clone(), resumed.clone(), newer.clone()],
    );
    dock(&mut app);
    assert!(app.key(key(KeyCode::Char('2'))));
    assert!(app.key(key(KeyCode::Enter)));
    let reply = dispatched(&updates);
    assert!(matches!(reply, Update::SessionAction { completion: 7, .. }));

    for _ in 0..2 {
        switched(&mut app, "session-b");
        switched(&mut app, "session-a");
        apply_page(&mut app, vec![older.clone()]);
        dock(&mut app);
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        assert_eq!(completion_result(&app, 4, action), None);
        assert_no_dispatch(&updates);
    }

    apply_page(&mut app, vec![resumed, newer]);
    dock(&mut app);
    assert!(app.key(key(KeyCode::Enter)));
    assert_no_dispatch(&updates);
    assert_eq!(
        completion_result(&app, 7, action),
        Some(SessionActionResult::Queued { message: 0 })
    );
    app.apply_update(reply);
    assert!(app.key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::ALT)));
    assert!(app.key(key(KeyCode::Enter)));
    assert!(matches!(
        dispatched(&updates),
        Update::SessionAction {
            completion: 7,
            action: SessionActionKind::CreatePr,
            ..
        }
    ));
}

#[test]
fn persisted_completion_success_wins_over_transport_failure_in_view_and_replay() {
    let action = SessionActionKind::CreatePr;
    let success = Some(SessionActionResult::Succeeded {
        summary: "PR #12 opened".into(),
    });
    let message = create_pr_message(5, 1);
    let flat_result = event(
        6,
        "session_action_result",
        json!({
            "status": "succeeded", "summary": "PR #12 opened"
        }),
    );
    for (failure_first, persisted_result) in [(false, pr_success()), (true, flat_result)] {
        let (mut app, updates) = replay_app();
        apply_page(&mut app, vec![session_completed(4)]);
        dock(&mut app);
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let reply = dispatched(&updates);
        assert!(matches!(
            reply,
            Update::SessionAction {
                completion: 4,
                action: SessionActionKind::CreatePr,
                result: SessionActionResult::Failed { .. },
                ..
            }
        ));
        if failure_first {
            app.apply_update(reply);
            assert!(matches!(
                completion_result(&app, 4, action),
                Some(SessionActionResult::Failed { .. })
            ));
            switched(&mut app, "session-b");
            switched(&mut app, "session-a");
            apply_page(&mut app, vec![session_completed(4)]);
            assert!(matches!(
                completion_result(&app, 4, action),
                Some(SessionActionResult::Failed { .. })
            ));
            apply_page(&mut app, vec![message.clone(), persisted_result.clone()]);
        } else {
            apply_page(&mut app, vec![message.clone(), persisted_result.clone()]);
            assert_eq!(completion_result(&app, 4, action), success);
            app.apply_update(reply);
        }
        assert_eq!(completion_result(&app, 4, action), success);
        assert!(app.session_action_submissions.is_empty());
        switched(&mut app, "session-b");
        switched(&mut app, "session-a");
        apply_page(
            &mut app,
            vec![
                session_completed(4),
                message.clone(),
                persisted_result.clone(),
            ],
        );
        assert_eq!(completion_result(&app, 4, action), success);
        assert_eq!(
            completion_result(&app, 4, SessionActionKind::ContinueWork),
            None
        );
        assert_no_dispatch(&updates);
    }
}

#[test]
fn persisted_success_follows_the_newer_action_after_its_transport_failure() {
    let (mut app, updates) = replay_app();
    let action = SessionActionKind::CreatePr;
    let older = session_completed(4);
    let older_message = create_pr_message(5, 1);
    let newer = session_completed(7);
    let newer_message = create_pr_message(8, 2);
    let older_started = action_turn(6, "turn_started", "older-pr", &[1]);
    let older_exited = json!({"seq": 9, "kind": "turn_finished", "turn_id": "older-pr",
        "payload": {"role": "orchestrator", "status": "failed", "prompt_bytes": null}});
    let latest = session_completed(10);
    let success = event(
        11,
        "session_action_result",
        json!({"status": "succeeded", "summary": "PR #12 opened"}),
    );
    apply_page(&mut app, vec![older.clone()]);
    dock(&mut app);
    assert!(app.key(key(KeyCode::Char('2'))));
    assert!(app.key(key(KeyCode::Enter)));
    let Update::SessionAction {
        conversation,
        operation_id,
        completion: 4,
        ..
    } = dispatched(&updates)
    else {
        panic!("expected confirmation on completion 4");
    };
    let queued = Some(SessionActionResult::Queued { message: 1 });
    app.apply_update(Update::SessionAction {
        conversation,
        completion: 4,
        operation_id,
        action,
        result: queued.clone().unwrap(),
        delivery_uncertain: false,
    });

    apply_page(
        &mut app,
        vec![older_message.clone(), older_started.clone(), newer.clone()],
    );
    dock(&mut app);
    assert!(app.key(key(KeyCode::Char('2'))));
    assert!(app.key(key(KeyCode::Enter)));
    let mut reply = dispatched(&updates);
    let Update::SessionAction {
        completion: 7,
        result: SessionActionResult::Failed { .. },
        delivery_uncertain,
        ..
    } = &mut reply
    else {
        panic!("expected the newer Create PR attempt");
    };
    *delivery_uncertain = true;
    app.apply_update(reply);
    assert!(matches!(
        completion_result(&app, 7, action),
        Some(SessionActionResult::Failed { .. })
    ));

    apply_page(&mut app, vec![newer_message.clone()]);
    assert_eq!(
        completion_result(&app, 7, action),
        Some(SessionActionResult::Queued { message: 2 })
    );
    assert!(
        app.session_action_submissions[&app.active_conversation_key()][&7][0].delivery_uncertain
    );

    apply_page(
        &mut app,
        vec![older_exited.clone(), latest.clone(), success.clone()],
    );
    let expected = Some(SessionActionResult::Succeeded {
        summary: "PR #12 opened".into(),
    });
    assert_eq!(completion_result(&app, 4, action), queued);
    assert_eq!(completion_result(&app, 7, action), expected);
    assert_eq!(completion_result(&app, 10, action), None);

    switched(&mut app, "session-b");
    switched(&mut app, "session-a");
    apply_page(
        &mut app,
        vec![older, older_message, older_started, newer, newer_message],
    );
    apply_page(&mut app, vec![older_exited, latest, success]);
    assert_eq!(completion_result(&app, 4, action), queued);
    assert_eq!(completion_result(&app, 7, action), expected);
    assert_eq!(completion_result(&app, 10, action), None);
    assert_no_dispatch(&updates);
}

#[test]
fn sole_pr_request_settles_after_legacy_start_or_interrupted_restart() {
    let action = SessionActionKind::CreatePr;
    for (interrupted, explicit_inputs) in [(false, false), (true, false), (true, true)] {
        let (mut app, updates) = replay_app();
        let completion = session_completed(4);
        apply_page(&mut app, vec![completion.clone()]);
        dock(&mut app);
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let mut reply = dispatched(&updates);
        let Update::SessionAction {
            completion: 4,
            result,
            ..
        } = &mut reply
        else {
            panic!("expected confirmation on completion 4");
        };
        let queued = SessionActionResult::Queued { message: 2 };
        *result = queued.clone();
        app.apply_update(reply);

        let with_turn = |seq, kind, turn, payload| {
            let mut value = event(seq, kind, payload);
            value["turn_id"] = json!(turn);
            value
        };
        let legacy_turn =
            |seq, kind, turn| with_turn(seq, kind, turn, json!({"role": "orchestrator"}));
        let mut history = vec![
            create_pr_message(5, 2),
            if explicit_inputs {
                action_turn(6, "turn_queued", "first", &[2])
            } else {
                legacy_turn(6, "turn_queued", "first")
            },
            legacy_turn(7, "turn_started", "first"),
        ];
        if interrupted {
            history.push(with_turn(
                8,
                "turn_finished",
                "first",
                json!({"role": "orchestrator", "status": "interrupted"}),
            ));
            history.push(if explicit_inputs {
                action_turn(9, "turn_queued", "resumed", &[2])
            } else {
                legacy_turn(9, "turn_queued", "resumed")
            });
            history.push(legacy_turn(10, "turn_started", "resumed"));
        }
        let expected = SessionActionResult::Succeeded {
            summary: "PR #27 opened from the completion".into(),
        };
        let mut success = event(11, "session_action_result", json!(expected));
        if explicit_inputs {
            success["turn_id"] = json!("resumed");
        }
        for replay in [false, true] {
            if replay {
                switched(&mut app, "session-b");
                switched(&mut app, "session-a");
                apply_page(&mut app, vec![completion.clone()]);
            }
            apply_page(&mut app, history.clone());
            assert_eq!(completion_result(&app, 4, action), Some(queued.clone()));
            apply_page(&mut app, vec![success.clone()]);
            assert_eq!(completion_result(&app, 4, action), Some(expected.clone()));
            assert!(app.view.session_action_outcome().is_none());
        }
        assert_no_dispatch(&updates);
    }
}

#[test]
fn unrelated_failed_turn_does_not_mask_a_successful_flat_pr_result() {
    let action = SessionActionKind::CreatePr;
    let completion = session_completed(4);
    let turn = |seq, kind, id, fields: Value| {
        let mut payload = fields;
        payload["role"] = json!("orchestrator");
        payload["provider"] = json!("codex");
        let mut entry = event(seq, kind, payload);
        entry["turn_id"] = json!(id);
        entry
    };
    let success = SessionActionResult::Succeeded {
        summary: "PR #12 opened".into(),
    };
    let result = event(9, "session_action_result", json!(success));
    for (scenario, prior_exit, status, prompt_bytes, ambiguous) in [
        ("sole PR turn", None, "failed", None, false),
        (
            "failed before prompt",
            Some(3),
            "failed",
            Some(Value::Null),
            false,
        ),
        (
            "admitted before first completion",
            Some(3),
            "failed",
            Some(json!(100)),
            true,
        ),
        (
            "legacy finish without prompt metadata",
            Some(3),
            "failed",
            None,
            true,
        ),
        (
            "daemon interrupted before the card turn",
            Some(3),
            "interrupted",
            None,
            false,
        ),
        (
            "provider exited after completion",
            Some(5),
            "failed",
            Some(json!(100)),
            true,
        ),
        (
            "provider finished normally",
            Some(5),
            "done",
            Some(json!(100)),
            true,
        ),
    ] {
        let (mut app, updates) = replay_app();
        let mut prior = vec![completion.clone()];
        if let Some(exit) = prior_exit {
            let mut finish = match status {
                "done" => json!({"status": status, "answer_bytes": 100}),
                "interrupted" => {
                    json!({"status": status, "error": "the daemon stopped while this turn ran"})
                }
                _ => json!({"status": status, "error": "provider failed"}),
            };
            if let Some(prompt_bytes) = prompt_bytes {
                finish["prompt_bytes"] = prompt_bytes;
            }
            prior.extend([
                turn(1, "turn_queued", "earlier", json!({})),
                turn(2, "turn_started", "earlier", json!({"comments": []})),
                turn(exit, "turn_finished", "earlier", finish),
            ]);
            prior.sort_by_key(|event| event["seq"].as_u64());
        }
        apply_page(&mut app, prior.clone());
        dock(&mut app);
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let mut reply = dispatched(&updates);
        let Update::SessionAction {
            result: reply_result,
            delivery_uncertain,
            ..
        } = &mut reply
        else {
            panic!("expected a Create PR dispatch");
        };
        *reply_result = SessionActionResult::Failed {
            details: "acknowledgement lost".into(),
        };
        *delivery_uncertain = true;
        app.apply_update(reply);

        let request_and_turn = vec![
            create_pr_message(6, 1),
            turn(7, "turn_queued", "card-pr", json!({})),
            turn(8, "turn_started", "card-pr", json!({"comments": []})),
        ];
        let queued = SessionActionResult::Queued { message: 1 };
        for replay in [false, true] {
            if replay {
                switched(&mut app, "session-b");
                switched(&mut app, "session-a");
                apply_history_page(&mut app, prior.clone(), true);
            }
            apply_history_page(&mut app, request_and_turn.clone(), replay);
            assert_eq!(completion_result(&app, 4, action), Some(queued.clone()));
            apply_history_page(&mut app, vec![result.clone()], replay);
            let expected = if ambiguous { &queued } else { &success };
            assert_eq!(
                completion_result(&app, 4, action).as_ref(),
                Some(expected),
                "{scenario}, replay={replay}"
            );
            assert_eq!(
                app.view.session_action_outcome(),
                ambiguous.then_some((
                    "Create PR",
                    "succeeded: PR #12 opened",
                    crate::lean::tui::Tone::Done
                )),
                "{scenario}, replay={replay}"
            );
            if ambiguous {
                assert!(frame_text(&mut app).contains("PR #12 opened"));
                assert!(
                    app.session_action_submissions[&app.active_conversation_key()][&4][0]
                        .delivery_uncertain
                );
                if replay {
                    // Finish loading history before testing the submission guard.
                    apply_page(&mut app, vec![event(10, "notice", json!({}))]);
                }
                assert!(!app.history_replay_pending());
                dock(&mut app);
                assert!(app.key(key(KeyCode::Char('2'))));
                assert!(app.key(key(KeyCode::Enter)));
                assert_no_dispatch(&updates);
            }
        }
    }
}

#[test]
fn first_flat_pr_result_leaves_a_concurrent_call_eligible_after_cancellation() {
    for (completion, newer_started) in [(10, true), (4, false)] {
        assert_late_flat_pr_result_preserves_newer_request(completion, newer_started);
    }
}

fn assert_late_flat_pr_result_preserves_newer_request(completion: u64, newer_started: bool) {
    let (mut app, updates) = replay_app();
    let action = SessionActionKind::CreatePr;
    let turn = |seq, kind, id, fields: Value| {
        let mut payload = fields;
        payload["role"] = json!("orchestrator");
        payload["provider"] = json!("codex");
        let mut entry = event(seq, kind, payload);
        entry["turn_id"] = json!(id);
        entry
    };
    let older = session_completed(4);
    let first = if completion == 4 {
        SessionActionResult::Failed {
            details: "PR creation failed".into(),
        }
    } else {
        SessionActionResult::Succeeded {
            summary: "PR #4 opened".into(),
        }
    };
    let mut older_work = vec![
        create_pr_message(5, 1),
        turn(6, "turn_queued", "older-pr", json!({})),
        turn(7, "turn_started", "older-pr", json!({"comments": []})),
        event(8, "session_action_result", json!(first)),
        turn(
            9,
            "turn_finished",
            "older-pr",
            json!({"status": "cancelled", "prompt_bytes": 100, "error": "cancelled"}),
        ),
    ];
    if completion != 4 {
        older_work.push(session_completed(completion));
    }
    let mut newer_work = vec![create_pr_message(11, 2)];
    if newer_started {
        newer_work.extend([
            turn(12, "turn_queued", "newer-pr", json!({})),
            turn(13, "turn_started", "newer-pr", json!({"comments": []})),
        ]);
    }
    let second = event(
        14,
        "session_action_result",
        json!({"status": "succeeded", "summary": "PR #5 opened"}),
    );
    apply_page(&mut app, vec![older.clone()]);
    apply_page(&mut app, older_work.clone());
    assert_eq!(completion_result(&app, 4, action), Some(first.clone()));
    assert!(app.view.session_action_outcome().is_none());
    if completion != 4 {
        dock(&mut app);
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let mut reply = dispatched(&updates);
        let Update::SessionAction {
            completion: confirmed,
            result,
            delivery_uncertain,
            ..
        } = &mut reply
        else {
            panic!("expected confirmation on completion {completion}");
        };
        assert_eq!(*confirmed, completion);
        *result = SessionActionResult::Failed {
            details: "acknowledgement lost".into(),
        };
        *delivery_uncertain = true;
        app.apply_update(reply);
    }

    for replay in [false, true] {
        if replay {
            switched(&mut app, "session-b");
            switched(&mut app, "session-a");
            apply_history_page(&mut app, vec![older.clone()], true);
            apply_history_page(&mut app, older_work.clone(), true);
        }
        apply_history_page(&mut app, newer_work.clone(), replay);
        let queued = Some(SessionActionResult::Queued { message: 2 });
        assert_eq!(completion_result(&app, completion, action), queued);
        apply_history_page(&mut app, vec![second.clone()], replay);
        if completion != 4 {
            assert_eq!(completion_result(&app, 4, action), Some(first.clone()));
        }
        assert_eq!(
            completion_result(&app, completion, action),
            queued,
            "completion={completion}, replay={replay}"
        );
        assert!(matches!(
            app.view
                .completion_for(&view::CompletionTarget::Sequence(completion)),
            Some(view::TranscriptCard::Completion { latest_result: Some(summary), .. })
                if summary == "Action queued for the existing session orchestrator."
        ));
        assert_eq!(
            app.view.session_action_outcome(),
            Some((
                "Create PR",
                "succeeded: PR #5 opened",
                crate::lean::tui::Tone::Done
            ))
        );
        assert!(frame_text(&mut app).contains("PR #5 opened"));
        if completion != 4 {
            assert!(
                app.session_action_submissions[&app.active_conversation_key()][&completion][0]
                    .delivery_uncertain
            );
        }
        if replay {
            apply_page(&mut app, vec![event(15, "notice", json!({}))]);
        }
        assert!(!app.history_replay_pending());
        if completion != 4 {
            dock(&mut app);
            assert!(app.key(key(KeyCode::Char('2'))));
            assert!(app.key(key(KeyCode::Enter)));
        } else {
            assert!(app.view.active_completion().is_none());
        }
        assert_no_dispatch(&updates);
    }
}

#[test]
fn late_persisted_pr_success_after_provider_exit_preserves_the_newer_request() {
    let action = SessionActionKind::CreatePr;
    let scenarios = [
        (false, false, false, false),
        (false, false, false, true),
        (false, false, true, false),
        (false, false, true, true),
        (false, true, false, false),
        (true, true, false, true),
    ];
    for (older_status, (tagged, accepted, chat, started)) in ["cancelled", "failed"]
        .into_iter()
        .flat_map(|status| scenarios.map(|scenario| (status, scenario)))
    {
        let (mut app, updates) = replay_app();
        let older = session_completed(4);
        let newer = session_completed(11);
        let turn_event = |seq, kind, turn, status| {
            let mut value = event(seq, kind, json!({"role": "orchestrator", "status": status}));
            value["turn_id"] = json!(turn);
            value
        };
        let older_work = vec![
            create_pr_message(5, 1),
            action_turn(6, "turn_started", "older-pr", &[1]),
            turn_event(7, "turn_finished", "older-pr", older_status),
            event(
                8,
                "message",
                json!({"seq": 2, "author": "user", "text": "Continue work."}),
            ),
            newer,
        ];
        let newer_request = create_pr_message(12, 3);
        let unrelated_chat = event(
            12,
            "message",
            json!({"seq": 3, "author": "user", "text": "Which checks ran?"}),
        );
        let mut older_success = event(
            14,
            "session_action_result",
            json!({"status": "succeeded", "summary": "PR #4 opened"}),
        );
        let newer_started = action_turn(
            13,
            "turn_started",
            "newer-pr",
            if accepted { &[3] } else { &[] },
        );
        if tagged {
            older_success["turn_id"] = json!("older-pr");
        }
        let mut newer_success = event(
            15,
            "session_action_result",
            json!({"status": "succeeded", "summary": "PR #11 opened"}),
        );
        newer_success["turn_id"] = json!("newer-pr");

        apply_page(&mut app, vec![older.clone()]);
        let confirm = |app: &mut App, completion| {
            dock(app);
            assert!(app.key(key(KeyCode::Char('2'))));
            assert!(app.key(key(KeyCode::Enter)));
            let reply = dispatched(&updates);
            assert!(matches!(reply, Update::SessionAction {
                completion: seq, action: SessionActionKind::CreatePr, ..
            } if seq == completion));
            reply
        };
        let mut older_reply = confirm(&mut app, 4);
        let Update::SessionAction { result, .. } = &mut older_reply else {
            unreachable!("confirmation returned a session action reply");
        };
        *result = SessionActionResult::Queued { message: 1 };
        apply_page(&mut app, older_work.clone());
        app.apply_update(older_reply);
        let mut reply = Some(confirm(&mut app, 11));
        let refusal = SessionActionResult::Failed {
            details: "fixture daemon refused the newer request".into(),
        };
        let Some(Update::SessionAction { result, .. }) = &mut reply else {
            unreachable!("confirmation returned a session action reply");
        };
        *result = refusal.clone();

        for replay in [false, true] {
            if replay {
                switched(&mut app, "session-b");
                switched(&mut app, "session-a");
                apply_page(&mut app, vec![older.clone()]);
                apply_page(&mut app, older_work.clone());
            }
            if accepted {
                apply_page(&mut app, vec![newer_request.clone()]);
            }
            if chat {
                apply_page(&mut app, vec![unrelated_chat.clone()]);
            }
            if started {
                apply_page(&mut app, vec![newer_started.clone()]);
            }
            apply_page(&mut app, vec![older_success.clone()]);
            let ambiguous = !tagged && started;
            let older_result = if ambiguous {
                SessionActionResult::Queued { message: 1 }
            } else {
                SessionActionResult::Succeeded {
                    summary: "PR #4 opened".into(),
                }
            };
            assert_eq!(
                completion_result(&app, 4, action),
                Some(older_result),
                "older={older_status}, tagged={tagged}, accepted={accepted}, chat={chat}, started={started}, replay={replay}"
            );
            assert!(transcript_text(&mut app).contains("PR #4 opened"));
            if ambiguous {
                assert_eq!(
                    app.view.session_action_outcome(),
                    Some((
                        "Create PR",
                        "succeeded: PR #4 opened",
                        crate::lean::tui::Tone::Done
                    ))
                );
                assert!(frame_text(&mut app).contains("PR #4 opened"));
            }
            let expected = match (accepted, replay) {
                (true, _) => SessionActionResult::Queued { message: 3 },
                (false, false) => SessionActionResult::Queued { message: 0 },
                (false, true) => refusal.clone(),
            };
            assert_eq!(
                completion_result(&app, 11, action),
                Some(expected),
                "older={older_status}, tagged={tagged}, accepted={accepted}, chat={chat}, replay={replay}"
            );
            if !accepted {
                if let Some(reply) = reply.take() {
                    if !chat {
                        assert!(app.key(key(KeyCode::Enter)));
                        assert_no_dispatch(&updates);
                    }
                    app.apply_update(reply);
                }
                assert_eq!(completion_result(&app, 11, action), Some(refusal.clone()));
                if ambiguous {
                    assert!(frame_text(&mut app).contains("PR #4 opened"));
                }
                assert!(
                    transcript_text(&mut app).contains("fixture daemon refused the newer request")
                );
            }
            if tagged {
                apply_page(&mut app, vec![newer_success.clone()]);
                assert_eq!(
                    completion_result(&app, 11, action),
                    Some(SessionActionResult::Succeeded {
                        summary: "PR #11 opened".into(),
                    })
                );
            }
        }
        if !accepted && !chat {
            assert!(app.key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::ALT)));
            confirm(&mut app, 11);
            assert!(app.key(key(KeyCode::Enter)));
        }
        assert_no_dispatch(&updates);
    }
}

#[test]
fn chat_pr_result_does_not_settle_an_unrelated_local_submission() {
    let (mut app, updates) = replay_app();
    let action = SessionActionKind::CreatePr;
    let completion = session_completed(4);
    apply_page(&mut app, vec![completion.clone()]);
    dock(&mut app);
    assert!(app.key(key(KeyCode::Char('2'))));
    assert!(app.key(key(KeyCode::Enter)));
    let mut reply = dispatched(&updates);
    let refusal = SessionActionResult::Failed {
        details: "fixture daemon refused the card request".into(),
    };
    let Update::SessionAction { result, .. } = &mut reply else {
        panic!("expected confirmation on completion 4");
    };
    *result = refusal.clone();

    let mut started = event(6, "turn_started", json!({"role": "orchestrator"}));
    started["turn_id"] = json!("chat-pr");
    let history = vec![
        event(
            5,
            "message",
            json!({"seq": 1, "author": "user", "text": "Please open a PR."}),
        ),
        started,
        event(
            7,
            "session_action_result",
            json!({"status": "succeeded", "summary": "PR #23 opened"}),
        ),
    ];
    apply_page(&mut app, history.clone());
    assert_eq!(
        completion_result(&app, 4, action),
        Some(SessionActionResult::Queued { message: 0 })
    );
    app.apply_update(reply);
    for replay in [false, true] {
        if replay {
            switched(&mut app, "session-b");
            switched(&mut app, "session-a");
            apply_page(&mut app, vec![completion.clone()]);
            apply_page(&mut app, history.clone());
        }
        assert_eq!(completion_result(&app, 4, action), Some(refusal.clone()));
        let frame = transcript_text(&mut app);
        assert!(frame.contains("fixture daemon refused the card request"));
        assert!(frame.contains("PR #23 opened"));
    }
    assert_no_dispatch(&updates);
}

#[test]
fn pr_result_follows_snapshotted_turn_inputs_live_and_during_replay() {
    let action = SessionActionKind::CreatePr;
    let completion = session_completed(4);
    let chat_request = event(
        5,
        "message",
        json!({"seq": 1, "author": "user", "text": "Please open a PR."}),
    );
    let queued = SessionActionResult::Queued { message: 2 };
    for (request_before_queue, recorded_inputs, tagged) in [
        (true, true, true),
        (true, true, false),
        (true, false, false),
        (false, true, false),
    ] {
        let (request_seq, queue_seq) = if request_before_queue { (6, 7) } else { (7, 6) };
        let card_request = create_pr_message(request_seq, 2);
        let mut chat_queue = action_turn(queue_seq, "turn_queued", "chat-pr", &[]);
        if !recorded_inputs {
            chat_queue["payload"]
                .as_object_mut()
                .unwrap()
                .remove("action_messages");
        }
        let (mut app, updates) = replay_app();
        apply_page(&mut app, vec![completion.clone()]);
        // Confirm before the poller delivers the concurrent chat request.
        dock(&mut app);
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let mut reply = dispatched(&updates);
        let Update::SessionAction {
            completion: 4,
            result,
            ..
        } = &mut reply
        else {
            panic!("expected confirmation on completion 4");
        };
        *result = queued.clone();
        app.apply_update(reply);
        let mut chat_result = event(
            9,
            "session_action_result",
            json!({"status": "succeeded", "summary": "PR #27 opened from chat"}),
        );
        if tagged {
            chat_result["turn_id"] = json!("chat-pr");
        }
        let chat_finished = vec![
            json!({"seq": 8, "kind": "turn_started", "turn_id": "chat-pr", "payload": {"role": "orchestrator"}}),
            chat_result,
            json!({"seq": 10, "kind": "turn_finished", "turn_id": "chat-pr", "payload": {"status": "done"}}),
        ];
        let card_success = SessionActionResult::Succeeded {
            summary: "PR #28 opened from the completion".into(),
        };
        let mut card_queue = action_turn(11, "turn_queued", "card-pr", &[2]);
        let mut card_result = event(13, "session_action_result", json!(card_success));
        if recorded_inputs {
            card_result["turn_id"] = json!("card-pr");
        } else {
            card_queue["payload"]
                .as_object_mut()
                .unwrap()
                .remove("action_messages");
        }
        let card_finished = vec![
            card_queue,
            json!({"seq": 12, "kind": "turn_started", "turn_id": "card-pr", "payload": {"role": "orchestrator"}}),
            card_result,
        ];
        for replay in [false, true] {
            if replay {
                switched(&mut app, "session-b");
                switched(&mut app, "session-a");
                apply_page(&mut app, vec![completion.clone()]);
            }
            let mut history = vec![
                chat_request.clone(),
                chat_queue.clone(),
                card_request.clone(),
            ];
            history.sort_by_key(|event| event["seq"].as_u64().unwrap());
            apply_page(&mut app, history);
            apply_page(&mut app, chat_finished.clone());
            assert_eq!(
                completion_result(&app, 4, action),
                Some(queued.clone()),
                "request_before_queue={request_before_queue}, recorded_inputs={recorded_inputs}, tagged={tagged}, replay={replay}"
            );
            assert!(transcript_text(&mut app).contains("PR #27 opened from chat"));
            assert_eq!(
                app.view.session_action_outcome(),
                Some((
                    "Create PR",
                    "succeeded: PR #27 opened from chat",
                    crate::lean::tui::Tone::Done
                ))
            );
            apply_page(&mut app, card_finished.clone());
            let expected = if recorded_inputs {
                card_success.clone()
            } else {
                // The preceding turn's result does not identify which
                // inputs it received. The chat input remains possible.
                assert_eq!(
                    app.view.session_action_outcome(),
                    Some((
                        "Create PR",
                        "succeeded: PR #28 opened from the completion",
                        crate::lean::tui::Tone::Done
                    ))
                );
                queued.clone()
            };
            assert_eq!(completion_result(&app, 4, action), Some(expected));
        }
        assert_no_dispatch(&updates);
    }
}

#[test]
fn chat_arriving_before_an_earlier_turn_queues_can_still_produce_a_pr() {
    let (mut app, updates) = replay_app();
    let completion = session_completed(4);
    apply_page(&mut app, vec![completion.clone()]);
    dock(&mut app);
    assert!(app.key(key(KeyCode::Char('2'))));
    assert!(app.key(key(KeyCode::Enter)));
    let mut reply = dispatched(&updates);
    let Update::SessionAction {
        completion: 4,
        action: SessionActionKind::CreatePr,
        result,
        ..
    } = &mut reply
    else {
        panic!("expected Create PR on completion 4");
    };
    let queued = SessionActionResult::Queued { message: 4 };
    *result = queued.clone();
    app.apply_update(reply);

    let chat = |seq, message, text| {
        event(
            seq,
            "message",
            json!({"seq": message, "author": "user", "text": text}),
        )
    };
    let turn = |seq, kind, id, status| {
        json!({"seq": seq, "kind": kind, "turn_id": id,
            "payload": {"role": "orchestrator", "status": status}})
    };
    let history = vec![
        chat(5, 1, "Please summarize the completed work."),
        // This chat arrives after the earlier turn chose its input and
        // before that turn's queue event is appended.
        chat(6, 2, "Please open a PR for the completed branch."),
        turn(7, "turn_queued", "summary", "running"),
        turn(8, "turn_started", "summary", "running"),
        turn(9, "turn_finished", "summary", "done"),
        event(
            10,
            "message",
            json!({"seq": 3, "author": "orchestrator", "text": "The work is complete."}),
        ),
        // The chat turn can choose its input before this card request is
        // appended, even though its queue event comes later.
        create_pr_message(11, 4),
        turn(12, "turn_queued", "chat-pr", "running"),
        turn(13, "turn_started", "chat-pr", "running"),
    ];
    let success = event(
        14,
        "session_action_result",
        json!({"status": "succeeded", "summary": "PR #27 opened from chat"}),
    );
    for replay in [false, true] {
        if replay {
            switched(&mut app, "session-b");
            switched(&mut app, "session-a");
            apply_page(&mut app, vec![completion.clone()]);
        }
        apply_page(&mut app, history.clone());
        assert_eq!(
            completion_result(&app, 4, SessionActionKind::CreatePr),
            Some(queued.clone())
        );
        apply_page(&mut app, vec![success.clone()]);
        assert_eq!(
            completion_result(&app, 4, SessionActionKind::CreatePr),
            Some(queued.clone())
        );
        assert_eq!(
            app.view.session_action_outcome(),
            Some((
                "Create PR",
                "succeeded: PR #27 opened from chat",
                crate::lean::tui::Tone::Done
            ))
        );
        assert!(frame_text(&mut app).contains("PR #27 opened from chat"));
    }
    assert_no_dispatch(&updates);
}

#[test]
fn comment_pr_result_keeps_later_completion_request_queued() {
    let action = SessionActionKind::CreatePr;
    let completion = session_completed(4);
    let queued = SessionActionResult::Queued { message: 2 };
    let comment = "Please open a PR for the completed branch.";
    let comment_input = event(
        5,
        "message",
        json!({"seq": 1, "author": "user", "text": format!("[user comment #1 on plan] {comment}")}),
    );
    let comment_event = event(
        6,
        "comment",
        json!({"id": 1, "target": "plan:example", "label": "plan", "text": comment, "status": "open", "message": 1}),
    );
    let card_request = create_pr_message(7, 2);
    let success = event(
        10,
        "session_action_result",
        json!({"status": "succeeded", "summary": "PR #27 opened from the plan comment"}),
    );

    for with_turn in [true, false] {
        let (mut app, updates) = replay_app();
        apply_page(&mut app, vec![completion.clone()]);
        dock(&mut app);
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let mut reply = dispatched(&updates);
        let Update::SessionAction {
            completion: 4,
            action: SessionActionKind::CreatePr,
            result,
            ..
        } = &mut reply
        else {
            panic!("expected Create PR on completion 4");
        };
        *result = queued.clone();
        app.apply_update(reply);

        // The comment marks the orchestration boundary before the card
        // request. Legacy results may have neither turn nor input IDs.
        let mut history = vec![
            comment_input.clone(),
            comment_event.clone(),
            card_request.clone(),
        ];
        if with_turn {
            for (seq, kind) in [(8, "turn_queued"), (9, "turn_started")] {
                let mut turn = event(seq, kind, json!({"role": "orchestrator"}));
                turn["turn_id"] = json!("comment-pr");
                history.push(turn);
            }
        }
        for replay in [false, true] {
            if replay {
                switched(&mut app, "session-b");
                switched(&mut app, "session-a");
                apply_page(&mut app, vec![completion.clone()]);
            }
            apply_page(&mut app, history.clone());
            assert_eq!(completion_result(&app, 4, action), Some(queued.clone()));
            apply_page(&mut app, vec![success.clone()]);
            assert_eq!(
                completion_result(&app, 4, action),
                Some(queued.clone()),
                "with_turn={with_turn}, replay={replay}"
            );
            assert_eq!(
                app.view.session_action_outcome(),
                Some((
                    "Create PR",
                    "succeeded: PR #27 opened from the plan comment",
                    crate::lean::tui::Tone::Done
                ))
            );
            assert!(frame_text(&mut app).contains("PR #27 opened from the plan comment"));
            assert!(app.key(key(KeyCode::Enter)));
        }
        assert_no_dispatch(&updates);
    }
}

#[test]
fn card_pr_result_settles_after_a_previously_answered_and_resolved_comment() {
    let action = SessionActionKind::CreatePr;
    let completion = session_completed(4);
    let comment = |seq, id, status| {
        event(
            seq,
            "comment",
            json!({"id": id, "target": "plan:example", "text": "Which checks ran?",
                "status": status, "message": 1}),
        )
    };
    let turn = |seq, kind, id, fields: Value| {
        let mut payload = fields;
        payload["role"] = json!("orchestrator");
        let mut entry = event(seq, kind, payload);
        entry["turn_id"] = json!(id);
        entry
    };
    let success = SessionActionResult::Succeeded {
        summary: "PR #27 opened from the completion".into(),
    };
    let queued = SessionActionResult::Queued { message: 3 };
    let scenarios = [
        ("done", Some(7), json!({"comments": []}), false, true, true),
        (
            "interrupted",
            Some(7),
            json!({"comments": []}),
            false,
            true,
            false,
        ),
        (
            "done",
            Some(11),
            json!({"comments": []}),
            false,
            true,
            false,
        ),
        ("done", Some(11), json!({}), false, true, true),
        (
            "done",
            Some(11),
            json!({"comments": [1]}),
            false,
            true,
            true,
        ),
        (
            "done",
            Some(11),
            json!({"comments": [1, 2]}),
            true,
            true,
            true,
        ),
        (
            "done",
            Some(11),
            json!({"comments": [1]}),
            true,
            true,
            false,
        ),
        ("done", Some(11), json!({}), false, false, false),
        ("done", None, json!({}), false, true, false),
        ("done", Some(14), json!({}), false, true, false),
        ("interrupted", Some(11), json!({}), false, true, false),
    ];
    // A successful turn with no open comments cannot disambiguate two
    // separate submitted messages, even after both comments are closed.
    let ambiguous = ("done", Some(7), json!({"comments": []}), false, true, false);
    for ((comment_status, closed_at, membership, batch, card_turn, settles), separate) in scenarios
        .into_iter()
        .map(|scenario| (scenario, false))
        .chain([(ambiguous, true)])
    {
        let (mut app, updates) = replay_app();
        let mut prior = vec![
            event(
                5,
                "message",
                json!({"seq": 1, "author": "user", "text": "[user comment #1 on plan] Which checks ran?"}),
            ),
            comment(6, 1, "open"),
        ];
        if batch {
            prior.push(comment(7, 2, "open"));
        }
        let queued_at = if separate {
            prior.push(event(
                8,
                "message",
                json!({"seq": 2, "author": "user", "text": "[user comment #2 on plan] Please summarize the work."}),
            ));
            let mut second_comment = comment(9, 2, "resolved");
            second_comment["payload"]["message"] = json!(2);
            prior.push(second_comment);
            10
        } else {
            8
        };
        prior.extend([
            turn(queued_at, "turn_queued", "comment", json!({})),
            turn(queued_at + 1, "turn_started", "comment", membership.clone()),
            turn(
                queued_at + 2,
                "turn_finished",
                "comment",
                json!({"status": comment_status}),
            ),
        ]);
        let mut result_page = vec![create_pr_message(13, 3)];
        if let Some(seq) = closed_at {
            if seq < 13 {
                prior.push(comment(seq, 1, "resolved"));
                if batch {
                    prior.push(comment(seq + 1, 2, "resolved"));
                }
            } else {
                result_page.push(comment(seq, 1, "resolved"));
            }
        }
        prior.sort_by_key(|event| event["seq"].as_u64());
        if card_turn {
            result_page.extend([
                turn(15, "turn_queued", "card-pr", json!({})),
                turn(16, "turn_started", "card-pr", json!({})),
            ]);
        }
        let mut result = event(17, "session_action_result", json!(success));
        if card_turn {
            // The earlier comment turn can still produce an untagged result.
            result["turn_id"] = json!("card-pr");
        }
        result_page.push(result);

        apply_page(&mut app, vec![completion.clone()]);
        apply_page(&mut app, prior.clone());
        dock(&mut app);
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let mut reply = dispatched(&updates);
        let Update::SessionAction {
            completion: 4,
            action: SessionActionKind::CreatePr,
            result,
            ..
        } = &mut reply
        else {
            panic!("expected Create PR on completion 4");
        };
        *result = queued.clone();
        app.apply_update(reply);

        for replay in [false, true] {
            if replay {
                switched(&mut app, "session-b");
                switched(&mut app, "session-a");
                apply_page(&mut app, vec![completion.clone()]);
                apply_page(&mut app, prior.clone());
            }
            apply_page(&mut app, result_page.clone());
            let expected = if settles { &success } else { &queued };
            assert_eq!(
                completion_result(&app, 4, action).as_ref(),
                Some(expected),
                "status={comment_status}, closed_at={closed_at:?}, membership={membership}, batch={batch}, separate={separate}, card_turn={card_turn}, replay={replay}"
            );
            assert_eq!(app.view.session_action_outcome().is_none(), settles);
        }
        assert_no_dispatch(&updates);
    }
}

#[test]
fn older_action_failure_stays_on_its_row_after_replaying_pr_success() {
    let (mut app, updates) = replay_app();
    let completion = session_completed(4);
    let request = create_pr_message(5, 1);
    let persisted = pr_success();
    apply_page(&mut app, vec![completion.clone()]);
    dock(&mut app);
    assert!(app.key(key(KeyCode::Char('3'))));
    assert!(app.key(key(KeyCode::Enter)));
    let mut reply = dispatched(&updates);
    let Update::SessionAction {
        completion: 4,
        action: SessionActionKind::MergeWithMain,
        result,
        ..
    } = &mut reply
    else {
        panic!("expected a merge attempt");
    };
    let merge_refusal = SessionActionResult::Failed {
        details: "merge request failed before acceptance".into(),
    };
    *result = merge_refusal.clone();
    app.apply_update(reply);

    dock(&mut app);
    assert!(app.key(key(KeyCode::Char('2'))));
    assert!(app.key(key(KeyCode::Enter)));
    let late_reply = dispatched(&updates);
    assert!(matches!(
        late_reply,
        Update::SessionAction {
            completion: 4,
            action: SessionActionKind::CreatePr,
            result: SessionActionResult::Failed { .. },
            ..
        }
    ));
    apply_page(&mut app, vec![request.clone(), persisted.clone()]);
    app.apply_update(late_reply);
    let check_card = |app: &App| {
        let Some(view::TranscriptCard::Completion {
            actions,
            latest_result,
            ..
        }) = app
            .view
            .completion_for(&view::CompletionTarget::Sequence(4))
        else {
            panic!("missing completion 4");
        };
        assert_eq!(latest_result.as_deref(), Some("PR #12 opened"));
        assert_eq!(
            result_for(actions, SessionActionKind::CreatePr),
            Some(SessionActionResult::Succeeded {
                summary: "PR #12 opened".into()
            })
        );
        assert_eq!(
            result_for(actions, SessionActionKind::MergeWithMain),
            Some(merge_refusal.clone())
        );
    };
    check_card(&app);

    switched(&mut app, "session-b");
    switched(&mut app, "session-a");
    apply_page(&mut app, vec![completion, request, persisted]);
    check_card(&app);
    assert_no_dispatch(&updates);
}

#[test]
fn persisted_pr_success_uses_the_current_completion_after_an_abandoned_request() {
    let action = SessionActionKind::CreatePr;
    for (finish, requested_in_chat) in [
        (Some("failed"), false),
        (None, true),
        (Some("failed"), true),
        (Some("cancelled"), true),
    ] {
        let (mut app, updates) = replay_app();
        let older = session_completed(4);
        let newer = session_completed(8);
        apply_page(&mut app, vec![older.clone()]);
        dock(&mut app);
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let Update::SessionAction {
            conversation,
            operation_id,
            completion: 4,
            ..
        } = dispatched(&updates)
        else {
            panic!("expected confirmation on completion 4");
        };
        let queued = SessionActionResult::Queued { message: 1 };
        app.apply_update(Update::SessionAction {
            conversation,
            completion: 4,
            operation_id,
            action,
            result: queued.clone(),
            delivery_uncertain: false,
        });
        let mut first_page = vec![create_pr_message(5, 1)];
        if let Some(status) = finish {
            first_page.push(action_turn(6, "turn_started", "create-pr", &[1]));
            let mut finished = event(7, "turn_finished", json!({"status": status}));
            finished["turn_id"] = json!("create-pr");
            if status == "failed" {
                finished["payload"]["prompt_bytes"] = Value::Null;
            }
            first_page.push(finished);
        }
        first_page.push(newer);
        let mut second_page = Vec::new();
        if requested_in_chat {
            second_page.push(event(
                9,
                "message",
                json!({
                    "seq": 2, "author": "user", "text": "Open a PR for the completed branch."
                }),
            ));
            if finish.is_some() {
                second_page.push(action_turn(10, "turn_started", "chat-pr", &[]));
            }
        }
        let mut success = event(
            11,
            "session_action_result",
            json!({
                "status": "succeeded", "summary": "PR #23 opened"
            }),
        );
        if finish == Some("cancelled") {
            success["turn_id"] = json!("chat-pr");
        }
        second_page.push(success);
        let expected = Some(SessionActionResult::Succeeded {
            summary: "PR #23 opened".into(),
        });
        for replay in [false, true] {
            if replay {
                switched(&mut app, "session-b");
                switched(&mut app, "session-a");
                apply_page(&mut app, vec![older.clone()]);
            }
            apply_page(&mut app, first_page.clone());
            apply_page(&mut app, second_page.clone());
            assert_eq!(
                completion_result(&app, 4, action),
                Some(queued.clone()),
                "older card changed (finish={finish:?}, chat={requested_in_chat}, replay={replay})"
            );
            assert_eq!(
                completion_result(&app, 8, action),
                expected,
                "newer card missed its PR result (finish={finish:?}, chat={requested_in_chat}, replay={replay})"
            );
        }
        assert_no_dispatch(&updates);
    }
}

#[test]
fn delayed_reply_for_older_completion_preserves_newer_cards_queued_action() {
    for persisted_older_result in [false, true] {
        let (mut app, updates) = replay_app();
        let action = SessionActionKind::CreatePr;
        apply_page(&mut app, vec![session_completed(4)]);
        dock(&mut app);
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let older = dispatched(&updates);
        assert!(matches!(
            older,
            Update::SessionAction {
                completion: 4,
                action: SessionActionKind::CreatePr,
                ..
            }
        ));
        let mut history = Vec::new();
        if persisted_older_result {
            history.push(create_pr_message(5, 1));
            history.push(pr_success());
        }
        history.push(session_completed(7));
        apply_page(&mut app, history);
        dock(&mut app);
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let newer = dispatched(&updates);
        assert!(matches!(
            newer,
            Update::SessionAction {
                completion: 7,
                action: SessionActionKind::CreatePr,
                ..
            }
        ));
        app.apply_update(older);
        assert_eq!(
            completion_result(&app, 7, action),
            Some(SessionActionResult::Queued { message: 0 })
        );
        let older_result = completion_result(&app, 4, action);
        if persisted_older_result {
            assert_eq!(
                older_result,
                Some(SessionActionResult::Succeeded {
                    summary: "PR #12 opened".into()
                })
            );
        } else {
            assert!(matches!(
                older_result,
                Some(SessionActionResult::Failed { .. })
            ));
        }
        assert!(app.key(key(KeyCode::Enter)));
        assert_no_dispatch(&updates);
        app.apply_update(newer);
        assert!(matches!(
            completion_result(&app, 7, action),
            Some(SessionActionResult::Failed { .. })
        ));
    }
}

#[test]
fn older_acceptance_and_outcome_preserve_the_newer_submission() {
    let action = SessionActionKind::CreatePr;
    for (acknowledgement_first, followed_up) in
        [(true, false), (false, false), (true, true), (false, true)]
    {
        let (mut app, updates) = replay_app();
        let older = session_completed(4);
        let newer = session_completed(7);
        let mut action_history = vec![create_pr_message(8, 2)];
        if followed_up {
            action_history.push(event(
                9,
                "message",
                json!({"seq": 3, "author": "user", "text": "Which checks passed?"}),
            ));
        }
        action_history.push(action_turn(10, "turn_started", "create-pr", &[2]));
        action_history.push(event(
            11,
            "session_action_result",
            json!({
                "status": "succeeded", "summary": "PR #4 opened"
            }),
        ));
        let confirm = |app: &mut App, completion| {
            dock(app);
            assert!(app.key(key(KeyCode::Char('2'))));
            assert!(app.key(key(KeyCode::Enter)));
            let Update::SessionAction {
                completion: dispatched_completion,
                operation_id,
                ..
            } = dispatched(&updates)
            else {
                panic!("expected a Create PR dispatch");
            };
            assert_eq!(dispatched_completion, completion);
            operation_id
        };
        apply_page(&mut app, vec![older.clone()]);
        let older_operation = confirm(&mut app, 4);
        let acknowledgement = Update::SessionAction {
            conversation: app.active_conversation_key(),
            completion: 4,
            operation_id: older_operation,
            action,
            result: SessionActionResult::Queued { message: 2 },
            delivery_uncertain: false,
        };
        let mut late_acknowledgement = Some(acknowledgement);
        if acknowledgement_first {
            app.apply_update(late_acknowledgement.take().unwrap());
        }
        apply_page(&mut app, vec![newer.clone()]);
        let newer_operation = confirm(&mut app, 7);
        apply_page(&mut app, action_history.clone());
        if !acknowledgement_first {
            assert!(frame_text(&mut app).contains("succeeded: PR #4 opened"));
            if !followed_up {
                switched(&mut app, "session-b");
                switched(&mut app, "session-a");
                apply_page(&mut app, vec![older.clone(), newer.clone()]);
                apply_page(&mut app, action_history.clone());
                assert!(frame_text(&mut app).contains("succeeded: PR #4 opened"));
            }
            assert_eq!(
                completion_result(&app, 4, action),
                Some(SessionActionResult::Queued { message: 0 })
            );
        }
        if let Some(acknowledgement) = late_acknowledgement {
            app.apply_update(acknowledgement);
        }
        let older_success = Some(SessionActionResult::Succeeded {
            summary: "PR #4 opened".into(),
        });
        assert_eq!(
            completion_result(&app, 4, action),
            older_success,
            "live result after acknowledgement (acknowledgement_first={acknowledgement_first}, followed_up={followed_up})"
        );
        assert_eq!(
            completion_result(&app, 7, action),
            Some(SessionActionResult::Queued { message: 0 })
        );
        assert!(app.key(key(KeyCode::Enter)));
        assert_no_dispatch(&updates);

        let refusal = SessionActionResult::Failed {
            details: "fixture daemon refused the newer request".into(),
        };
        app.apply_update(Update::SessionAction {
            conversation: app.active_conversation_key(),
            completion: 7,
            operation_id: newer_operation,
            action,
            result: refusal.clone(),
            delivery_uncertain: false,
        });
        assert_eq!(completion_result(&app, 4, action), older_success);
        assert_eq!(completion_result(&app, 7, action), Some(refusal.clone()));

        switched(&mut app, "session-b");
        switched(&mut app, "session-a");
        apply_page(&mut app, vec![older, newer]);
        apply_page(&mut app, action_history);
        assert_eq!(completion_result(&app, 4, action), older_success);
        assert_eq!(completion_result(&app, 7, action), Some(refusal));
        if followed_up {
            assert!(app.view.active_completion().is_none());
        } else {
            assert!(frame_text(&mut app).contains("fixture daemon refused the newer request"));
            assert!(app.key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::ALT)));
            confirm(&mut app, 7);
        }
        assert!(app.key(key(KeyCode::Enter)));
        assert_no_dispatch(&updates);
    }
}

#[test]
fn foreign_request_before_ack_does_not_reassign_local_pr() {
    let action = SessionActionKind::CreatePr;
    let older = session_completed(4);
    let newer = session_completed(8);
    let foreign = vec![
        create_pr_message(5, 1),
        action_turn(6, "turn_started", "foreign", &[1]),
        json!({"seq": 7, "kind": "turn_finished", "turn_id": "foreign", "payload": {"status": "done"}}),
    ];
    let local = vec![
        create_pr_message(9, 2),
        action_turn(10, "turn_started", "local", &[2]),
        json!({"seq": 11, "kind": "session_action_result", "turn_id": "local",
            "payload": {"status": "succeeded", "summary": "PR #42 opened"}}),
    ];
    for (lost_reply, reply_before_outcome, replay_before_reply) in [
        (false, true, false),
        (false, false, false),
        (true, true, false),
        (true, false, false),
        (true, false, true),
    ] {
        let (mut app, updates) = replay_app();
        apply_page(&mut app, vec![older.clone()]);
        dock(&mut app);
        assert!(app.key(key(KeyCode::Char('2'))));
        assert!(app.key(key(KeyCode::Enter)));
        let mut reply = dispatched(&updates);
        let Update::SessionAction {
            completion: 4,
            result,
            delivery_uncertain,
            ..
        } = &mut reply
        else {
            panic!("expected confirmation on completion 4");
        };
        *delivery_uncertain = lost_reply;
        *result = if lost_reply {
            SessionActionResult::Failed {
                details: "daemon disconnected before acknowledging".into(),
            }
        } else {
            SessionActionResult::Queued { message: 2 }
        };
        apply_page(&mut app, foreign.clone());
        assert_eq!(
            completion_result(&app, 4, action),
            Some(SessionActionResult::Queued { message: 1 })
        );
        apply_page(&mut app, vec![newer.clone()]);
        if reply_before_outcome {
            app.apply_update(reply);
            apply_page(&mut app, local.clone());
        } else {
            apply_page(&mut app, local.clone());
            assert_eq!(completion_result(&app, 8, action), None);
            if replay_before_reply {
                switched(&mut app, "session-b");
            }
            app.apply_update(reply);
            if replay_before_reply {
                switched(&mut app, "session-a");
                apply_page(&mut app, vec![older.clone()]);
                apply_history_page(&mut app, foreign.clone(), true);
                apply_page(&mut app, vec![newer.clone()]);
                apply_page(&mut app, local.clone());
            }
        }
        let assert_outcomes = |app: &mut App| {
            let expected = if lost_reply {
                assert!(
                    app.session_action_submissions[&app.active_conversation_key()][&4][0]
                        .delivery_uncertain
                );
                assert!(frame_text(app).contains("succeeded: PR #42 opened"));
                SessionActionResult::Queued { message: 1 }
            } else {
                assert!(app.session_action_submissions.is_empty());
                SessionActionResult::Succeeded {
                    summary: "PR #42 opened".into(),
                }
            };
            assert_eq!(completion_result(app, 4, action), Some(expected));
            assert_eq!(completion_result(app, 8, action), None);
        };
        assert_outcomes(&mut app);
        switched(&mut app, "session-b");
        switched(&mut app, "session-a");
        apply_page(&mut app, vec![older.clone()]);
        apply_page(&mut app, foreign.clone());
        apply_page(&mut app, vec![newer.clone()]);
        apply_page(&mut app, local.clone());
        assert_outcomes(&mut app);
        assert_no_dispatch(&updates);
    }
}

#[test]
fn two_acknowledged_pr_requests_in_one_turn_leave_the_result_at_session_level() {
    let action = SessionActionKind::CreatePr;
    for (tagged, older_first) in [(false, true), (true, false)] {
        let (mut app, updates) = replay_app();
        let older = session_completed(4);
        let newer = session_completed(7);
        let requests = [create_pr_message(8, 1), create_pr_message(9, 2)];
        let started = action_turn(10, "turn_started", "shared-turn", &[1, 2]);
        let details = "gh pr create failed: the preserved branch diverged";
        let payload = if tagged {
            json!({"status": "failed", "details": details})
        } else {
            json!({"status": "succeeded", "summary": "PR #12 opened"})
        };
        let mut result = event(11, "session_action_result", payload);
        if tagged {
            result["turn_id"] = json!("shared-turn");
        }
        let expected_text = if tagged { details } else { "PR #12 opened" };

        let older_message = if older_first { 1 } else { 2 };
        let newer_message = if older_first { 2 } else { 1 };
        let acknowledge = |app: &mut App, completion, message| {
            dock(app);
            assert!(app.key(key(KeyCode::Char('2'))));
            assert!(app.key(key(KeyCode::Enter)));
            let mut reply = dispatched(&updates);
            let Update::SessionAction {
                completion: target,
                result,
                ..
            } = &mut reply
            else {
                panic!("expected a Create PR dispatch");
            };
            assert_eq!(*target, completion);
            *result = SessionActionResult::Queued { message };
            app.apply_update(reply);
        };

        apply_page(&mut app, vec![older.clone()]);
        acknowledge(&mut app, 4, older_message);
        apply_page(&mut app, vec![newer.clone()]);
        acknowledge(&mut app, 7, newer_message);
        for replay in [false, true] {
            if replay {
                switched(&mut app, "session-b");
                switched(&mut app, "session-a");
                apply_page(&mut app, vec![older.clone(), newer.clone()]);
            }
            apply_page(&mut app, requests.to_vec());
            apply_page(&mut app, vec![started.clone(), result.clone()]);
            for (completion, message) in [(4, older_message), (7, newer_message)] {
                assert_eq!(
                    completion_result(&app, completion, action),
                    Some(SessionActionResult::Queued { message }),
                    "completion={completion}, tagged={tagged}, replay={replay}"
                );
            }
            let (title, outcome, _) = app.view.session_action_outcome().unwrap();
            assert_eq!(title, "Create PR");
            assert!(outcome.contains(expected_text));
            assert!(transcript_text(&mut app).contains(expected_text));
            assert!(app.key(key(KeyCode::Enter)));
            assert_no_dispatch(&updates);
        }
    }
}

#[test]
fn newer_refusal_keeps_unattributed_pr_success_at_session_level() {
    let action = SessionActionKind::CreatePr;
    let older = session_completed(4);
    let newer = session_completed(7);
    let accepted = create_pr_message(8, 2);
    let mut started = event(9, "turn_started", json!({"role": "orchestrator"}));
    started["turn_id"] = json!("pr-request");
    let success = event(
        10,
        "session_action_result",
        json!({"status": "succeeded", "summary": "PR #4 opened"}),
    );
    let refusal = SessionActionResult::Failed {
        details: "fixture daemon refused the newer request".into(),
    };
    let lost_reply = SessionActionResult::Failed {
        details: "daemon disconnected before acknowledging".into(),
    };
    let competing_request = create_pr_message(11, 3);
    for (reply_while_away, ambiguous) in [(false, false), (true, false), (true, true)] {
        let (mut app, updates) = replay_app();
        let mut replies = Vec::new();
        for (seq, card) in [(4, &older), (7, &newer)] {
            apply_page(&mut app, vec![card.clone()]);
            dock(&mut app);
            assert!(app.key(key(KeyCode::Char('2'))));
            assert!(app.key(key(KeyCode::Enter)));
            let Update::SessionAction {
                conversation,
                completion,
                operation_id,
                ..
            } = dispatched(&updates)
            else {
                panic!("expected a Create PR dispatch");
            };
            assert_eq!(completion, seq);
            replies.push(Update::SessionAction {
                conversation,
                completion,
                operation_id,
                action,
                result: if seq == 4 {
                    lost_reply.clone()
                } else {
                    refusal.clone()
                },
                delivery_uncertain: seq == 4,
            });
        }
        let newer_reply = replies.pop().unwrap();
        app.apply_update(replies.pop().unwrap());
        apply_page(
            &mut app,
            vec![accepted.clone(), started.clone(), success.clone()],
        );
        assert_eq!(completion_result(&app, 4, action), Some(lost_reply.clone()));
        assert_eq!(
            completion_result(&app, 7, action),
            Some(SessionActionResult::Queued { message: 0 })
        );
        assert_eq!(
            app.view.session_action_outcome(),
            Some((
                "Create PR",
                "succeeded: PR #4 opened",
                crate::lean::tui::Tone::Done
            ))
        );
        assert!(frame_text(&mut app).contains("succeeded: PR #4 opened"));
        assert!(app.key(key(KeyCode::Enter)));
        assert_no_dispatch(&updates);

        if reply_while_away {
            switched(&mut app, "session-b");
        }
        app.apply_update(newer_reply);
        if !reply_while_away {
            assert_eq!(completion_result(&app, 4, action), Some(lost_reply.clone()));
            assert_eq!(completion_result(&app, 7, action), Some(refusal.clone()));
            switched(&mut app, "session-b");
        }
        switched(&mut app, "session-a");
        apply_history_page(
            &mut app,
            vec![
                older.clone(),
                newer.clone(),
                accepted.clone(),
                started.clone(),
                success.clone(),
            ],
            ambiguous,
        );
        if ambiguous {
            apply_page(&mut app, vec![competing_request.clone()]);
        }
        assert_eq!(completion_result(&app, 4, action), Some(lost_reply.clone()));
        assert_eq!(completion_result(&app, 7, action), Some(refusal.clone()));
        let frame = frame_text(&mut app);
        assert!(frame.contains("succeeded: PR #4 opened"));
        assert!(frame.contains("fixture daemon refused the newer request"));
        assert_no_dispatch(&updates);
    }
}

fn projected(events: [Value; 4]) -> App {
    let mut app = App::test_app();
    for event in &events {
        app.view.apply(event);
    }
    app.sync_interview();
    app
}

fn slots(queue: &[Decision<'_>]) -> Vec<(u64, QueueId)> {
    queue
        .iter()
        .map(|decision| (decision.seq, decision.id.clone()))
        .collect()
}

#[test]
fn queue_orders_every_kind_by_arrival_seq() {
    // Events arrive out of sequence order so the order cannot come from
    // the order the view happened to store its items in.
    let app = projected([
        approval_requested(9, "late", "user", "Allow the later command?"),
        approval_requested(3, "early", "user", "Allow the earlier command?"),
        session_completed(7),
        question_requested(5),
    ]);
    assert_eq!(
        slots(&app.decision_queue()),
        vec![
            (3, QueueId::Approval("early".into())),
            (5, QueueId::Question(5)),
            (7, QueueId::Completion(7)),
            (9, QueueId::Approval("late".into())),
        ]
    );
}

#[test]
fn question_dock_fits_descriptions_and_scrolls_past_three_quarters() {
    use crossterm::event::{MouseEvent, MouseEventKind};

    for (height, fits) in [(36, true), (15, false)] {
        let mut app = App::test_app();
        let mut question = question_requested(1);
        question["payload"]["options"][0]["description"] =
            json!("First description\nSecond description\nThird description");
        question["payload"]["options"][1]["description"] =
            json!("Fourth description\nFifth description\nLast description 👩‍💻");
        apply_page(&mut app, vec![question]);
        let mut terminal = Terminal::new(TestBackend::new(120, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let painted = terminal_text(&terminal);
        assert!(app.direction_area.height < height * 3 / 4);
        assert_eq!(painted.contains("Last description 👩‍💻"), fits);
        if fits {
            assert!(painted.contains("First description"));
            assert!(!painted.contains("PgUp/PgDn / Mouse wheel"));
        } else {
            assert!(painted.contains("PgUp/PgDn / Mouse wheel"));
            for _ in 0..8 {
                app.mouse(MouseEvent {
                    kind: MouseEventKind::ScrollDown,
                    column: app.direction_area.x + 2,
                    row: app.direction_area.y + 2,
                    modifiers: KeyModifiers::NONE,
                });
                terminal.draw(|frame| app.draw(frame)).unwrap();
            }
            assert!(terminal_text(&terminal).contains("Last description 👩‍💻"));
            for _ in 0..8 {
                app.key(key(KeyCode::PageUp));
                terminal.draw(|frame| app.draw(frame)).unwrap();
            }
            let painted = terminal_text(&terminal);
            assert!(painted.contains("Which scope should the team take?"));
            assert!(!painted.contains("Last description"));
        }
    }
}

#[test]
fn arriving_prompts_take_input_from_graph_composer_and_workbench_terminal() {
    use crate::lean::tui::{
        input_owner::{InputKind, InputOwner},
        view::TaskRow,
    };
    use crossterm::event::{MouseEvent, MouseEventKind};

    for screen in [Screen::Graph, Screen::Workbench] {
        let mut app = App::test_app();
        app.input = InputBuffer::with_text("saved draft 👩‍💻");
        let mut terminal = Terminal::new(TestBackend::new(120, 30)).unwrap();
        let native = if screen == Screen::Workbench {
            app.view.tasks.push(TaskRow {
                id: "t1".into(),
                ..Default::default()
            });
            app.open_details("worker:t1".into());
            app.workbench_select_tab(WorkbenchTab::Pty);
            terminal.draw(|frame| app.draw(frame)).unwrap();
            let received = app.bind_native_input_for_test();
            app.key(key(KeyCode::Char('t')));
            assert!(app.native_focused());
            Some(received)
        } else {
            app.key(key(KeyCode::Char('i')));
            assert_eq!(app.input_owner(InputKind::Key), InputOwner::Composer);
            None
        };
        let mut navigation = app.navigation.clone();
        let wheel = MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column: 8,
            row: 6,
            modifiers: KeyModifiers::NONE,
        };

        apply_page(
            &mut app,
            vec![approval_requested(2, "cli", "orchestrator", "Allow?")],
        );
        assert!(!app.native_input_blocked() || screen == Screen::Graph);
        apply_page(
            &mut app,
            vec![event(3, "approval_escalated", json!({"request": "cli"}))],
        );
        if screen == Screen::Graph {
            assert_eq!(app.input_owner(InputKind::Key), InputOwner::Composer);
            app.key(key(KeyCode::Esc));
            navigation = app.navigation.clone();
        }
        assert_eq!(app.input_owner(InputKind::Key), InputOwner::Decision);
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(terminal_text(&terminal).contains("enter confirm"));
        assert!(!app.native_focused());
        let approval = QueueId::Approval("cli".into());
        app.mouse(wheel);
        assert_eq!(raised(&app, &approval), 1);
        app.key(key(KeyCode::Up));
        assert_eq!(raised(&app, &approval), 0);
        app.paste("clipboard text");
        app.key(key(KeyCode::Down));
        assert_eq!(app.submission(&approval), Submit::Idle);
        app.key(key(KeyCode::Enter));
        assert!(
            matches!(app.submission(&approval), Submit::Sending { answer, .. } if answer == "deny")
        );

        apply_page(&mut app, vec![question_requested(4)]);
        assert_eq!(app.input_owner(InputKind::Key), InputOwner::Decision);
        apply_page(
            &mut app,
            vec![event(5, "approval_resolved", json!({"request": "cli"}))],
        );
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert_eq!(app.input_owner(InputKind::Key), InputOwner::Interview);
        let painted = terminal_text(&terminal);
        assert!(painted.contains("enter answer"));
        assert!(!painted.contains("click scope to focus"));
        app.mouse(wheel);
        assert!(app.live_question().unwrap().scroll > 0);
        app.key(key(KeyCode::Down));
        assert_eq!(app.live_question().unwrap().selected, 1);
        app.key(key(KeyCode::Esc));
        terminal.draw(|frame| app.draw(frame)).unwrap();
        assert!(!app.interview_visible());
        assert_eq!(app.navigation, navigation);
        assert_eq!(app.input.text, "saved draft 👩‍💻");
        if let Some(native) = native {
            assert!(app.native_focused());
            assert!(native.try_iter().all(|command| !matches!(
                command,
                crate::lean::tui::native_view::Command::Input(_)
            )));
        }

        // A later prompt restores focus even when the previous one was dismissed.
        apply_page(&mut app, vec![question_requested(6)]);
        assert_eq!(app.input_owner(InputKind::Key), InputOwner::Interview);
        app.key(key(KeyCode::Down));
        app.key(key(KeyCode::Enter));
        assert!(app.live_question().unwrap().sending);
    }
}

#[test]
fn all_three_kinds_share_one_queue() {
    let app = projected([
        approval_requested(3, "cli", "user", "Allow the command?"),
        question_requested(5),
        session_completed(7),
        session_completed(11),
    ]);
    let queue = app.decision_queue();
    assert_eq!(
        queue
            .iter()
            .map(|decision| match decision.subject {
                Subject::Approval(_) => "approval",
                Subject::Question(_) => "question",
                Subject::Completion(_) => "completion",
                Subject::Offer(_) => "offer",
            })
            .collect::<Vec<_>>(),
        ["approval", "question", "completion"]
    );
}

#[test]
fn replay_rebuilds_the_same_head() {
    let events = [
        approval_requested(3, "early", "user", "Allow the earlier command?"),
        question_requested(5),
        session_completed(7),
        approval_requested(9, "late", "user", "Allow the later command?"),
    ];
    let mut live = App::test_app();
    let mut reconnected = App::test_app();
    for event in &events {
        live.view.apply(event);
        reconnected.view.apply(event);
    }
    live.sync_interview();
    reconnected.sync_interview();
    let before = live.decision_queue();
    let after = reconnected.decision_queue();
    assert_eq!(slots(&before), slots(&after));
    assert_eq!(before, after, "the queue is a function of the event stream");
}

#[test]
fn re_publish_keeps_arrival_position() {
    let app = projected([
        approval_requested(4, "again", "user", "Run the capture check"),
        approval_requested(8, "other", "user", "Run the release check"),
        approval_requested(12, "again", "user", "Run the capture check again"),
        session_completed(14),
    ]);
    let queue = app.decision_queue();
    assert_eq!(
        slots(&queue),
        vec![
            (4, QueueId::Approval("again".into())),
            (8, QueueId::Approval("other".into())),
            (14, QueueId::Completion(14)),
        ]
    );
    let Subject::Approval(again) = queue[0].subject else {
        panic!("the re-published dialog keeps the head slot");
    };
    assert_eq!(again.summary, "Run the capture check again");
}

#[test]
fn escalation_moves_an_item_into_the_queue() {
    let app = projected([
        approval_requested(2, "cli", "orchestrator", "Allow the command?"),
        question_requested(5),
        session_completed(7),
        event(11, "approval_escalated", json!({"request": "cli"})),
    ]);
    let queue = app.decision_queue();
    assert_eq!(
        slots(&queue),
        vec![
            (5, QueueId::Question(5)),
            (7, QueueId::Completion(7)),
            (11, QueueId::Approval("cli".into())),
        ]
    );
}

#[test]
fn an_orchestrator_owned_approval_stays_out_until_it_escalates() {
    let mut app = App::test_app();
    app.view
        .apply(&approval_requested(2, "cli", "orchestrator", "Allow?"));
    assert!(app.decision_queue().is_empty());
}

#[test]
fn a_failed_answer_retries_the_pinned_choice() {
    let mut app = App::test_app();
    let conversation = app.active_conversation_key();
    let another = app.conversation_key("another-conversation");
    app.view
        .apply(&approval_requested(3, "cli", "user", "Allow?"));
    let key = (conversation.clone(), QueueId::Approval("cli".into()));
    assert_eq!(
        app.decision_submissions
            .get(&key)
            .cloned()
            .unwrap_or(Submit::Idle),
        Submit::Idle
    );
    app.send_approval_decision("cli".into(), "deny");
    let Submit::Sending {
        operation_id,
        answer,
    } = &app.decision_submissions[&key]
    else {
        panic!("sending records the operation and the choice it sent");
    };
    assert_eq!(answer, "deny");
    let operation_id = operation_id.clone();
    app.apply_approval_result(Update::ApprovalResult {
        conversation: conversation.clone(),
        request: "cli".into(),
        operation_id: "older-operation".into(),
        result: Err("a late reply for another submit".into()),
        delivery_uncertain: false,
    });
    assert!(
        matches!(app.decision_submissions[&key], Submit::Sending { .. }),
        "only the matching operation settles the decision"
    );
    // Every conversation shares one update channel, so a failure of another
    // conversation's dialog arrives here too. It names the same request id,
    // which is only unique within a conversation.
    app.apply_approval_result(Update::ApprovalResult {
        conversation: another.clone(),
        request: "cli".into(),
        operation_id: operation_id.clone(),
        result: Err("another conversation's dialog failed".into()),
        delivery_uncertain: false,
    });
    assert!(
        matches!(app.decision_submissions[&key], Submit::Sending { .. }),
        "another conversation's answer settled this one's decision"
    );
    assert!(
        !app.decision_submissions
            .contains_key(&(another, QueueId::Approval("cli".into()))),
        "an answer nobody sent here created submit state"
    );
    app.apply_approval_result(Update::ApprovalResult {
        conversation,
        request: "cli".into(),
        operation_id,
        result: Err("raw daemon error".into()),
        delivery_uncertain: false,
    });
    let Submit::Failed { answer, error, .. } = &app.decision_submissions[&key] else {
        panic!("the raw failure stays visible with the decision");
    };
    assert_eq!(answer, "deny");
    assert_eq!(error, "raw daemon error");
}

#[test]
fn a_result_reaches_the_completion_whose_action_retired_it() {
    let mut app = App::test_app();
    app.view.apply(&session_completed(4));
    // The user confirmed the completion's second option, Create PR, which
    // is the confirm the dock's raised row makes.
    assert!(
        app.select_session_action(1),
        "the dock's confirm chose the completion's second option"
    );
    // The daemon's own route posts the action as a user message, and a card
    // the user has written to is no longer offered for a choice.
    app.view.apply(&create_pr_message(5, 1));
    assert!(
        app.decision_queue().is_empty(),
        "the completion left the queue the moment its action was sent"
    );
    // Then the daemon reports what the action did.
    app.view.apply(&event(
        6,
        "session_action_result",
        json!({"action": "create_pr",
               "result": {"status": "succeeded", "summary": "PR #12 opened"}}),
    ));
    let reported = app
        .view
        .cards
        .iter()
        .find_map(|card| match card {
            view::TranscriptCard::Completion {
                seq,
                actions,
                latest_result,
                ..
            } if *seq == 4 => Some((
                result_for(actions, SessionActionKind::CreatePr),
                latest_result.clone(),
            )),
            _ => None,
        })
        .expect("the completion the action was taken on is in the transcript");
    let (created, latest_result) = reported;
    assert_eq!(
        created,
        Some(SessionActionResult::Succeeded {
            summary: "PR #12 opened".into()
        }),
        "the result reaches the card that asked for it rather than being \
         dropped because its queue entry is gone"
    );
    assert_eq!(
        latest_result.as_deref(),
        Some("PR #12 opened"),
        "the card reads the daemon's own summary"
    );
}

#[test]
fn a_result_does_not_move_onto_a_completion_that_never_asked() {
    let mut app = App::test_app();
    app.view.apply(&session_completed(4));
    assert!(
        app.select_session_action(1),
        "Create PR was confirmed on the first completion"
    );
    app.view.apply(&create_pr_message(5, 1));
    // The session completed again while that action was still running, so a
    // newer card is queued now and never had an action sent from it.
    app.view.apply(&session_completed(9));
    app.view.apply(&event(
        10,
        "session_action_result",
        json!({"action": "create_pr",
               "result": {"status": "succeeded", "summary": "PR #12 opened"}}),
    ));
    let result = |seq| {
        app.view.cards.iter().find_map(|card| match card {
            view::TranscriptCard::Completion {
                seq: at, actions, ..
            } if *at == seq => result_for(actions, SessionActionKind::CreatePr),
            _ => None,
        })
    };
    assert_eq!(
        result(9),
        None,
        "the newer completion is not credited with an action it never took"
    );
    assert_eq!(
        result(4),
        Some(SessionActionResult::Succeeded {
            summary: "PR #12 opened".into()
        }),
        "the answer reaches the card that is still waiting on it"
    );
}

/// One rule on every keyboard: a plain Enter sends a written draft and leaves
/// the decision waiting, and an empty composer leaves that Enter to the head.
#[test]
fn degraded_enter_sends_text_and_empty_enter_answers_the_head() {
    let head = QueueId::Approval("capture".into());
    for enhanced in [false, true] {
        let mut app = chat_app_with_a_queued_approval();
        app.enhanced_keyboard = enhanced;
        app.input = InputBuffer::with_text("a draft for the orchestrator");
        assert!(app.key(key(KeyCode::Enter)));
        assert_eq!(
            app.pending_send.as_deref(),
            Some("a draft for the orchestrator"),
            "Enter did not send the draft at {enhanced}"
        );
        assert_eq!(
            app.submission(&head),
            Submit::Idle,
            "Enter answered the head while a draft waited at {enhanced}"
        );
        // Nothing written leaves the key to the head, as the dock's own row
        // promises, and the send already in flight stays the one request chat
        // made.
        assert!(app.input.is_empty());
        assert!(app.key(key(KeyCode::Enter)));
        assert_eq!(
            app.pending_send.as_deref(),
            Some("a draft for the orchestrator"),
            "the head's Enter made a second chat request at {enhanced}"
        );
        assert!(
            matches!(app.submission(&head), Submit::Sending { .. }),
            "an empty Enter answered nothing at {enhanced}"
        );
    }
}

#[test]
fn a_draft_sends_over_a_failed_or_uncertain_completion_action() {
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum State {
        Unarmed,
        Armed,
        Uncertain,
    }
    let alt_r = KeyEvent::new(KeyCode::Char('r'), KeyModifiers::ALT);
    for enhanced in [false, true] {
        for state in [State::Unarmed, State::Armed, State::Uncertain] {
            for image in [false, true] {
                let case = format!("{state:?}, image={image}, enhanced={enhanced}");
                let directory = tempfile::tempdir().unwrap();
                let listener = UnixListener::bind(socket(directory.path())).unwrap();
                listener.set_nonblocking(true).unwrap();
                let (mut app, updates) = replay_app_at(directory.path());
                app.enhanced_keyboard = enhanced;
                apply_page(&mut app, vec![session_completed(4)]);
                assert!(app.key(key(KeyCode::Enter)));
                let (mut stream, _) =
                    completion_rpc(&listener, Duration::from_secs(3)).expect("no session action");
                if state != State::Uncertain {
                    transport::write(
                        &mut stream,
                        &json!({"data": {"status": "failed", "details": "refused"}}),
                    )
                    .unwrap();
                }
                drop(stream);
                app.apply_update(dispatched(&updates));
                if state == State::Armed {
                    assert!(app.key(alt_r));
                }

                let theme = Theme::from_env();
                let send_chord = if enhanced {
                    "ctrl enter send"
                } else {
                    "ctrl s send"
                };
                let confirm_hint = theme.chrome("↵ confirm  Send");
                let send_glyph = theme.chrome("Send ↵");
                let frame = frame_text(&mut app);
                assert!(frame.contains(send_chord), "{case}: {frame}");
                assert!(!frame.contains(&send_glyph), "{case}: {frame}");
                if state == State::Armed {
                    assert!(frame.contains(&confirm_hint), "{case}: {frame}");
                    assert!(frame.contains("enter confirm"), "{case}: {frame}");
                } else {
                    let waiting = if state == State::Unarmed {
                        "alt+r arm retry"
                    } else {
                        "waiting for history"
                    };
                    assert!(frame.contains(waiting), "{case}: {frame}");
                    assert!(frame.contains("Send    Cancel"), "{case}: {frame}");
                    assert!(!frame.contains(&confirm_hint), "{case}: {frame}");
                }

                if state == State::Unarmed && !image {
                    assert!(app.key(key(KeyCode::Enter)));
                    assert!(
                        completion_rpc(&listener, Duration::from_millis(150)).is_none(),
                        "{case}: an unarmed Enter retried"
                    );
                }

                if image {
                    app.image_drafts
                        .insert(app.active_conversation_key(), vec!["shot.png".into()]);
                } else {
                    app.input = InputBuffer::with_text("2");
                }
                let frame = frame_text(&mut app);
                assert!(frame.contains(&send_glyph), "{case}: {frame}");
                assert!(frame.contains("enter send"), "{case}: {frame}");
                assert!(!frame.contains(&confirm_hint), "{case}: {frame}");
                assert!(app.key(key(KeyCode::Enter)));
                assert_eq!(
                    app.pending_send.as_deref(),
                    Some(if image { "" } else { "2" }),
                    "{case}: Enter did not send the draft"
                );
                assert!(
                    completion_rpc(&listener, Duration::from_millis(150)).is_none(),
                    "{case}: a draft's Enter requested a session action"
                );
                assert_eq!(app.decision_queue().len(), 1, "{case}");

                if state != State::Uncertain && !image {
                    assert!(app.input.is_empty());
                    if state == State::Unarmed {
                        assert!(app.key(alt_r));
                    }
                    assert!(app.key(key(KeyCode::Enter)));
                    let (_stream, request) = completion_rpc(&listener, Duration::from_secs(3))
                        .unwrap_or_else(|| panic!("{case}: the retry was not requested"));
                    assert_eq!(request["action"], "continue_work", "{case}");
                }
            }
        }
    }
}

/// Ctrl+Enter is the chat send while a decision waits, on either keyboard
/// rule, at either chat focus. It never answers the head and never opens
/// the rigor picker.
#[test]
fn ctrl_enter_sends_chat_while_a_decision_is_queued() {
    let head = QueueId::Approval("capture".into());
    for enhanced in [true, false] {
        let mut app = chat_app_with_a_queued_approval();
        app.enhanced_keyboard = enhanced;
        app.navigation.focus = NavigationFocus::Composer;
        app.input = InputBuffer::with_text("the draft, never the answer");
        assert!(app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL)));
        assert_eq!(
            app.pending_send.as_deref(),
            Some("the draft, never the answer"),
            "Ctrl+Enter did not send while the terminal reported {enhanced}"
        );
        assert_eq!(
            app.submission(&head),
            Submit::Idle,
            "Ctrl+Enter answered the head at {enhanced}"
        );
        assert!(
            app.picker.is_none(),
            "Ctrl+Enter opened a picker at {enhanced}"
        );
    }
}

/// The keys that move the queue head's highlight never reach into the
/// composer. While nothing is written they move the highlight and nothing
/// else; once a draft is written the head keeps only the Enter it cannot
/// take from a send, so every other key keeps the chat meaning that made
/// it — Up and Down recall history, Tab cycles the surface, the page keys
/// scroll the transcript and a digit is text. An arrow at either end of the
/// options has no highlight left to move, so it stays the chat surface's
/// even with nothing written. Alt+Enter confirms nothing on
/// either surface, and Esc neither answers a head nor takes one out of the
/// queue: it keeps the draft stash it makes today, and the stash it brings
/// back.
#[test]
fn highlight_movement_leaves_the_draft_and_history_untouched() {
    let head = QueueId::Approval("capture".into());
    let mut app = chat_app_with_a_queued_approval();
    assert_eq!(raised(&app, &head), 0);
    for (key, expected) in [
        (key(KeyCode::Tab), 1),
        (key(KeyCode::BackTab), 0),
        (key(KeyCode::Down), 1),
        (key(KeyCode::Up), 0),
    ] {
        app.history = vec!["an earlier message".into()];
        let code = key.code;
        assert!(app.key(key), "the head would not take {code:?}");
        assert_eq!(
            raised(&app, &head),
            expected,
            "{code:?} did not move the highlight"
        );
        assert!(app.input.text.is_empty(), "{code:?} wrote into the draft");
        assert!(
            app.history_index.is_none(),
            "{code:?} recalled chat history"
        );
        assert!(app.pending_send.is_none(), "{code:?} sent an empty draft");
    }

    // A digit past the options the head offers is the chat text it always
    // was, and a highlight already at the top of a draft stays put.
    assert!(app.key(key(KeyCode::Char('7'))));
    assert_eq!(
        app.input.text, "7",
        "a digit the head cannot name was stolen from the draft"
    );
    assert_eq!(raised(&app, &head), 0);

    // At either end of its options the head has no further highlight to
    // move, so the arrow keeps the chat meaning it has always had: at the
    // first option an Up still recalls the earlier message, and at the
    // last a Down still belongs to the chat surface.
    let mut first = chat_app_with_a_queued_approval();
    first.history = vec!["an earlier message".into()];
    assert_eq!(raised(&first, &head), 0);
    assert!(
        first.key(key(KeyCode::Up)),
        "the head swallowed the Up its first option cannot answer"
    );
    assert_eq!(
        raised(&first, &head),
        0,
        "an Up at the first option moved the highlight"
    );
    assert_eq!(
        first.input.text, "an earlier message",
        "the head's first option cost the chat surface its history recall"
    );
    assert!(
        first.history_index.is_some(),
        "the recall the head left alone did not record itself"
    );

    let mut last = chat_app_with_a_queued_approval();
    assert!(last.key(key(KeyCode::Tab)), "the head would not take Tab");
    assert_eq!(raised(&last, &head), 1);
    assert!(
        last.key(key(KeyCode::Down)),
        "the head swallowed the Down its last option cannot answer"
    );
    assert_eq!(
        raised(&last, &head),
        1,
        "a Down at the last option moved the highlight"
    );
    assert!(
        last.input.text.is_empty(),
        "a delegated Down wrote into the draft"
    );
    assert!(
        last.pending_send.is_none(),
        "a delegated Down sent an empty draft"
    );

    // Alt+Enter is delegated, so it keeps inserting a newline and can never
    // gain a confirm or a scroll meaning.
    assert!(app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT)));
    assert_eq!(
        app.input.text, "7\n",
        "Alt+Enter confirmed the head instead of breaking the line"
    );

    // Esc never answers a head nor takes one out of the queue, and it keeps
    // the draft where it was written.
    assert!(app.key(key(KeyCode::Esc)));
    assert_eq!(app.input.text, "7\n", "Esc discarded the draft");
    assert_eq!(app.submission(&head), Submit::Idle, "Esc answered the head");
    assert_eq!(
        app.decision_queue().len(),
        1,
        "Esc took the decision out of the queue"
    );

    // With a draft written the head claims only that Enter, so every key it
    // leaves alone keeps the meaning that edits a draft: Up and Down are
    // history recall, and neither the highlight nor the queue moved.
    let mut drafted = chat_app_with_a_queued_approval();
    drafted.history = vec!["an earlier message".into()];
    drafted.input = InputBuffer::with_text("a draft waiting for its send");
    assert!(drafted.key(key(KeyCode::Up)), "the draft lost Up");
    assert_eq!(
        drafted.input.text, "an earlier message",
        "Up did not recall the history a drafted composer recalls today"
    );
    assert_eq!(
        drafted.history_draft, "a draft waiting for its send",
        "the recalled message discarded the draft it was recalled over"
    );
    assert_eq!(
        raised(&drafted, &head),
        0,
        "the head moved the highlight a draft was editing"
    );
    assert_eq!(
        drafted.submission(&head),
        Submit::Idle,
        "a drafted Up answered the head"
    );
    assert!(
        drafted.pending_send.is_none(),
        "a drafted Up sent the draft it was given"
    );
    assert!(drafted.key(key(KeyCode::Down)), "the draft lost Down");
    assert_eq!(
        drafted.input.text, "a draft waiting for its send",
        "Down did not return to the draft history recall had stashed"
    );
    assert!(
        drafted.history_index.is_none(),
        "Down left the history recall open"
    );

    // The page keys stay the transcript scroll they are today, and a digit
    // is text the user typed rather than an option the head named.
    assert!(drafted.key(key(KeyCode::PageUp)), "the draft lost PgUp");
    assert_eq!(
        drafted.scroll, 10,
        "the head paged its own body instead of leaving the transcript scroll"
    );
    assert!(drafted.key(key(KeyCode::Char('2'))));
    assert_eq!(
        drafted.input.text, "a draft waiting for its send2",
        "a digit was taken from a draft instead of typed into it"
    );
    assert_eq!(raised(&drafted, &head), 0);

    // Alt+Enter is delegated on this surface too, so a draft keeps its
    // newline where the head holds its Enter.
    let written = drafted.input.text.clone();
    assert!(drafted.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT)));
    assert_eq!(
        drafted.input.text,
        format!("{written}\n"),
        "Alt+Enter confirmed the head instead of breaking the line a draft was written in"
    );
    assert_eq!(
        drafted.submission(&head),
        Submit::Idle,
        "Alt+Enter answered the head a draft was editing"
    );

    // Esc answers nothing either: with a recall open it brings back exactly
    // the draft that recall stashed, and leaves the queue and its head be.
    let mut restored = chat_app_with_a_queued_approval();
    restored.history = vec!["an earlier message".into()];
    restored.input = InputBuffer::with_text("a draft waiting for its send");
    assert!(restored.key(key(KeyCode::Up)));
    let stashed = restored.history_draft.clone();
    assert_eq!(
        restored
            .decision_queue()
            .first()
            .map(|decision| decision.id.clone()),
        Some(head.clone()),
        "history recall changed which decision heads the queue"
    );
    assert!(restored.key(key(KeyCode::Esc)), "the draft lost Esc");
    assert_eq!(
        restored.input.text, stashed,
        "Esc did not restore the draft it restores today"
    );
    assert!(
        restored.history_index.is_none(),
        "Esc left the history recall open"
    );
    assert_eq!(
        restored.decision_queue().len(),
        1,
        "Esc took the decision out of the queue"
    );
    assert_eq!(
        restored.decision_queue()[0].id,
        head,
        "Esc changed which decision heads the queue"
    );
    assert_eq!(
        restored.submission(&head),
        Submit::Idle,
        "Esc answered the head"
    );

    // At the chat surface a draft's Tab is still the cycle to the graph;
    // at the composer it is a key the composer ignores. Either way the
    // head never answers it, and raises nothing.
    let mut cycled = chat_app_with_a_queued_approval();
    cycled.navigation.focus = NavigationFocus::Navigation;
    cycled.input = InputBuffer::with_text("a draft waiting for its send");
    assert!(cycled.key(key(KeyCode::Tab)), "the draft lost Tab");
    assert_eq!(
        cycled.navigation.background_focus,
        Focus::Graph,
        "the head took the focus cycle a draft's Tab performs"
    );
    assert_eq!(raised(&cycled, &head), 0);

    let mut composer = chat_app_with_a_queued_approval();
    composer.navigation.focus = NavigationFocus::Composer;
    composer.input = InputBuffer::with_text("a draft waiting for its send");
    assert!(composer.key(key(KeyCode::Tab)), "the composer lost Tab");
    assert_eq!(
        composer.input.text, "a draft waiting for its send",
        "the head took a Tab the composer was editing"
    );
    assert_eq!(raised(&composer, &head), 0);
    assert_eq!(
        composer.navigation.background_focus,
        Focus::Chat,
        "a composer Tab left the chat surface it began on"
    );
}

/// One CLI dialog offering a single option answers a digit and a confirm,
/// and nothing else: its highlight is already at both ends of a list of one,
/// so Up and Down reach the chat surface rather than moving the highlight
/// they cannot move. This is the same rule the queue applies at the ends of
/// a longer list, applied where the clamp has nowhere to go.
#[test]
fn a_head_with_one_option_answers_no_arrow_it_cannot_move() {
    let head = QueueId::Approval("confirm".into());
    let mut app = App::test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.view.apply(&event(
        3,
        "approval_requested",
        json!({
            "request": "confirm",
            "role": "worker:t1",
            "provider": "codex",
            "summary": "Continue the session on its session branch?",
            "decider": "user",
            "options": [
                {"id": "continue", "label": "Continue work", "decision": "allow_once"}
            ]
        }),
    ));
    assert_eq!(
        app.decision_queue().len(),
        1,
        "the one-option dialog is not the queue head"
    );
    app.history = vec!["an earlier message".into()];

    assert!(
        app.key(key(KeyCode::Up)),
        "the head swallowed the Up its only option cannot answer"
    );
    assert_eq!(raised(&app, &head), 0, "an Up moved a lone option");
    assert_eq!(
        app.input.text, "an earlier message",
        "the head cost the chat surface its history recall"
    );
    assert!(
        app.history_index.is_some(),
        "the recall the head left alone did not record itself"
    );
    assert_eq!(
        app.submission(&head),
        Submit::Idle,
        "an arrow answered the head"
    );

    assert!(
        app.key(key(KeyCode::Down)),
        "the head swallowed the Down its only option cannot answer"
    );
    assert_eq!(raised(&app, &head), 0, "a Down moved a lone option");
    assert!(
        app.input.text.is_empty(),
        "the Down left the recalled message in the draft it restores from"
    );
    assert!(
        app.history_index.is_none(),
        "the Down left the history recall open"
    );

    // The keys that do name its option still answer it: on the focused dock
    // the digit raises the lone option, and Enter posts exactly that answer.
    dock(&mut app);
    assert!(app.key(key(KeyCode::Char('1'))), "the head lost '1'");
    assert!(app.key(key(KeyCode::Enter)), "the head lost Enter");
    assert!(
        matches!(app.submission(&head), Submit::Sending { .. }),
        "a one-option head answered nothing: {:?}",
        app.submission(&head)
    );
}

/// Confirming the queued scope decision (via Enter or clicking the dock row)
/// must send the structured `Interview answer (<id>)` message so the store
/// records scope confirmation and promotes the workflow into planning.
#[test]
fn confirming_scope_from_the_queue_starts_planning() {
    let dir = tempfile::tempdir().unwrap();
    let store = crate::lean::store::Store::open(&dir.path().join("state.db")).unwrap();
    let conversation = store.create_conversation("project").unwrap().id;
    let first = store
        .add_message(&conversation, "user", "Build the feature")
        .unwrap();
    store
        .interview_summary(&conversation, "Deliver the requested feature", first.seq)
        .unwrap();
    assert!(!store.finish_interview(&conversation).unwrap());
    let initial_events: Vec<Value> = store
        .events_since(&conversation, 0, 100)
        .unwrap()
        .into_iter()
        .map(|ev| event(ev.seq, &ev.kind, ev.payload))
        .collect();
    let after_request = initial_events.last().unwrap()["seq"].as_u64().unwrap();

    let state = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(socket(state.path())).unwrap();
    let daemon = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let envelope = crate::transport::read::<Value>(&mut BufReader::new(&stream))
            .unwrap()
            .unwrap();
        crate::transport::write(&mut stream, &json!({"data": 2})).unwrap();
        envelope["request"].clone()
    });

    let (mut app, updates) = App::test_app_with_client(Client::at(state.path()));
    app.conversation = conversation.clone();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    apply_page(&mut app, initial_events);
    app.sync_interview();
    assert!(app.view.scope_confirmation_summary.is_some());
    assert!(matches!(
        app.decision_queue().first().map(|head| &head.subject),
        Some(Subject::Question(_))
    ));

    // Confirming "Confirm scope" (option 0) via the dock queue path (used by
    // clicking the raised option or pressing Enter on the head).
    app.confirm_head_option(0);
    let request = daemon.join().unwrap();
    let sent_text = request["text"].as_str().unwrap().to_owned();
    assert!(
        sent_text.starts_with("Interview answer (scope-confirmation-")
            && sent_text.contains("\nAnswer: Confirm scope"),
        "expected structured interview answer, got: {sent_text:?}"
    );
    let deadline = Instant::now() + Duration::from_secs(120);
    let reply = loop {
        let update = updates
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .unwrap();
        if matches!(update, Update::InterviewResult { .. }) {
            break update;
        }
    };
    assert!(matches!(
        reply,
        Update::InterviewResult { result: Ok(()), .. }
    ));
    app.apply_update(reply);

    // Deliver the exact text the TUI sent into the store, as the daemon does.
    store
        .add_message(&conversation, "user", &sent_text)
        .unwrap();
    let workflow = store.workflow(&conversation).unwrap();
    assert!(
        workflow.planning(),
        "confirming scope must transition workflow to planning, got {:?}",
        workflow.phase
    );
    assert!(store.awaiting_first_plan(&conversation).unwrap());
    assert_eq!(store.open_user_decision(&conversation).unwrap(), Some(None));

    // Replaying the resulting events clears the pending scope decision in the TUI.
    let followup_events: Vec<Value> = store
        .events_since(&conversation, after_request, 100)
        .unwrap()
        .into_iter()
        .map(|ev| event(ev.seq, &ev.kind, ev.payload))
        .collect();
    apply_page(&mut app, followup_events);
    assert_eq!(app.view.workflow_phase.as_deref(), Some("planning"));
    assert!(app.view.interview_question.is_none());
    assert!(!app.view.user_decision);
    assert!(app.view.scope_confirmation_summary.is_none());
}

fn result_for(
    actions: &[crate::lean::tui::view::CompletionActionState],
    kind: SessionActionKind,
) -> Option<SessionActionResult> {
    actions
        .iter()
        .find(|action| action.kind == kind)
        .and_then(|action| action.result.clone())
}

fn dock(app: &mut App) {
    if app.navigation.focus == NavigationFocus::Composer {
        app.navigation.focus = NavigationFocus::Navigation;
    }
    app.prompt_focus = PromptFocus::Focused;
}

#[test]
fn attention_items_carry_the_docks_identity_and_arrival() {
    use crate::lean::AttentionKind;
    use crate::lean::store::{ApprovalRequest, Store};

    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store.create_conversation("/worktree").unwrap().id;
    let request = store
        .open_approval(
            &conversation,
            &ApprovalRequest {
                turn: "turn",
                role: "worker:t1",
                provider: "codex",
                kind: "permission",
                summary: "Run it?",
                options: &json!([{"id":"a","label":"A"},{"id":"b","label":"B"}]),
                fingerprint: "f",
                decider: "orchestrator",
            },
        )
        .unwrap();
    store
        .append_event(
            &conversation,
            None,
            None,
            "session_completed",
            &json!({"summary":"Finished","cleanup_complete":true}),
        )
        .unwrap();
    store
        .ask_interview_question(
            &conversation,
            &serde_json::from_value(question_requested(0)["payload"].clone()).unwrap(),
        )
        .unwrap();
    store.escalate_approval(&conversation, &request).unwrap();

    let mut app = App::test_app();
    app.conversation = conversation.clone();
    for event in store.events_since(&conversation, 0, 100).unwrap() {
        app.view.apply(&serde_json::to_value(event).unwrap());
    }
    app.sync_interview();
    let dock: Vec<_> = app
        .decision_queue()
        .iter()
        .map(|decision| {
            let kind = match decision.id {
                QueueId::Approval(_) => AttentionKind::Approval,
                QueueId::Question(_) => AttentionKind::InterviewQuestion,
                QueueId::Completion(_) => AttentionKind::SessionCompletion,
                QueueId::Offer => unreachable!("the offer is no attention item"),
            };
            (kind, decision.seq)
        })
        .collect();
    let snapshot: Vec<_> = store
        .attention_snapshot()
        .unwrap()
        .items
        .iter()
        .map(|item| (item.kind, item.arrival_seq))
        .collect();
    assert_eq!(dock.len(), 3);
    assert_eq!(snapshot, dock);

    // Free text answers no question; the sent answer clears it in both.
    let question = app.view.interview_question.as_ref().unwrap().1.id.clone();
    for (text, open) in [
        ("what do you mean?".to_owned(), true),
        (format!("Interview answer ({question})\nAnswer: A"), false),
    ] {
        let after = app.view.after;
        store.add_message(&conversation, "user", &text).unwrap();
        for event in store.events_since(&conversation, after, 100).unwrap() {
            app.view.apply(&serde_json::to_value(event).unwrap());
        }
        app.sync_interview();
        assert_eq!(app.live_question().is_some(), open, "dock: {text}");
        let items = store.attention_snapshot().unwrap().items;
        assert_eq!(
            items
                .iter()
                .any(|item| item.kind == AttentionKind::InterviewQuestion),
            open,
            "snapshot: {text}"
        );
    }
}

#[test]
fn selecting_non_head_decision_renders_and_acts_only_on_it_then_restores_oldest() {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

    let (mut app, updates) = replay_app();
    // Queue three outstanding decisions in arrival order:
    // 1. approval:first (seq 3)
    // 2. question (seq 5)
    // 3. approval:second (seq 7)
    // 4. completion (seq 9)
    // Plus an informational orchestrator-held approval (seq 4) that stays out of the queue.
    apply_page(
        &mut app,
        vec![
            approval_requested(3, "first", "user", "First approval summary"),
            approval_requested(4, "orch-held", "orchestrator", "Orchestrator held summary"),
            question_requested(5),
            approval_requested(7, "second", "user", "Second approval summary"),
            session_completed(9),
        ],
    );
    assert_eq!(app.decision_queue().len(), 4);
    assert_eq!(app.decisions_waiting(), 5);
    assert_eq!(
        app.selected_decision().map(|d| d.id),
        Some(QueueId::Approval("first".into()))
    );

    // Jump directly to the later approval ("second", position 3 of 4).
    assert!(app.select_decision(QueueId::Approval("second".into())));
    let rendered = frame_text(&mut app);
    assert!(
        rendered.contains("Second approval summary"),
        "dock must render selected non-head approval:\n{rendered}"
    );
    assert!(
        rendered.contains("3 of 4"),
        "dock head line must show selected position 3 of 4:\n{rendered}"
    );
    assert!(
        !rendered.contains("First approval summary"),
        "dock must not render the non-selected head:\n{rendered}"
    );
    assert!(
        !rendered.contains("Orchestrator held summary"),
        "orchestrator-held approval must remain informational:\n{rendered}"
    );

    // Mouse highlight & click on the second option ("Deny") must address only "second".
    let highlight_rect = app
        .direction_choices
        .iter()
        .find_map(|(rect, action)| matches!(action, Action::Highlight(1)).then_some(*rect))
        .expect("second option highlight rect");
    app.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: highlight_rect.x,
        row: highlight_rect.y,
        modifiers: KeyModifiers::NONE,
    });
    assert_eq!(raised(&app, &QueueId::Approval("second".into())), 1);
    assert_eq!(raised(&app, &QueueId::Approval("first".into())), 0);

    // Keyboard Enter confirms only "second" with "deny".
    assert!(app.key(key(KeyCode::Enter)));
    let reply = dispatched(&updates);
    match reply {
        Update::ApprovalResult { request, .. } => assert_eq!(request, "second"),
        _other => panic!("expected ApprovalResult for second, got unexpected update"),
    }
    assert_eq!(
        app.submission(&QueueId::Approval("first".into())),
        Submit::Idle
    );
    assert_ne!(
        app.submission(&QueueId::Approval("second".into())),
        Submit::Idle
    );

    // Resolving "second" restores the oldest remaining item ("first").
    apply_page(
        &mut app,
        vec![event(10, "approval_resolved", json!({"request": "second"}))],
    );
    assert_eq!(
        app.selected_decision().map(|d| d.id),
        Some(QueueId::Approval("first".into()))
    );
    let rendered = frame_text(&mut app);
    assert!(rendered.contains("First approval summary"));
    assert!(rendered.contains("1 of 3"));

    // Jump directly to the non-head completion (position 3 of 3) and verify keyboard/mouse target it.
    assert!(app.select_decision(QueueId::Completion(9)));
    assert_eq!(
        app.selected_decision().map(|d| d.id),
        Some(QueueId::Completion(9))
    );
    let rendered = frame_text(&mut app);
    assert!(rendered.contains("Queue ordering landed"));
    assert!(rendered.contains("3 of 3"));

    // Jump directly to the non-head question (position 2 of 3) and verify interview form is shown.
    assert!(app.select_decision(QueueId::Question(5)));
    assert_eq!(
        app.selected_decision().map(|d| d.id),
        Some(QueueId::Question(5))
    );
    dock(&mut app);
    assert!(app.interview_visible());
    let rendered = frame_text(&mut app);
    assert!(rendered.contains("Which scope should the team take?"));

    // Answering/resolving the question restores oldest remaining ("first").
    apply_page(
        &mut app,
        vec![event(
            11,
            "message",
            json!({"author": "user", "text": "Interview answer (scope)\nQueue only"}),
        )],
    );
    assert_eq!(
        app.selected_decision().map(|d| d.id),
        Some(QueueId::Approval("first".into()))
    );
}

#[test]
fn stale_or_unseen_decision_submission_is_guarded() {
    let (mut app, updates) = replay_app();
    apply_page(
        &mut app,
        vec![
            approval_requested(3, "orch-only", "orchestrator", "Orch held"),
            question_requested(5),
        ],
    );
    // Cannot select or submit an orchestrator-held or nonexistent approval.
    assert!(!app.select_decision(QueueId::Approval("orch-only".into())));
    app.send_approval_decision("orch-only".into(), "allow");
    assert_no_dispatch(&updates);
    assert!(
        app.notice
            .as_deref()
            .is_some_and(|n| n.contains("no longer waiting"))
    );

    // Question submission is guarded while history replay is pending.
    switched(&mut app, "session-b");
    switched(&mut app, "session-a");
    apply_history_page(&mut app, vec![question_requested(5)], true);
    assert!(app.history_replay_pending());
    app.send_interview_answer("Interview answer (scope)\nQueue only".into());
    assert_no_dispatch(&updates);
    assert!(
        app.notice
            .as_deref()
            .is_some_and(|n| n.contains("catch up"))
    );
}

#[test]
fn a_later_live_page_does_not_block_a_question_answer() {
    let (mut app, updates) = replay_app();
    apply_history_page(
        &mut app,
        vec![event(3, "message", json!({"author": "user", "text": "go"}))],
        true,
    );
    apply_page(&mut app, vec![question_requested(5)]);
    app.history_bounds[&app.active_conversation_key()].store(7, Ordering::SeqCst);
    assert!(app.history_replay_pending());

    assert!(app.key(key(KeyCode::Enter)));
    assert!(app.key(key(KeyCode::Enter)));

    assert!(matches!(
        dispatched(&updates),
        Update::InterviewResult { question: 5, .. }
    ));
    assert_no_dispatch(&updates);
}

#[test]
fn a_reopened_conversation_blocks_question_answers_until_its_replay_catches_up() {
    let (mut app, updates) = replay_app();
    apply_page(&mut app, vec![question_requested(5)]);
    switched(&mut app, "session-b");
    switched(&mut app, "session-a");
    apply_page(&mut app, vec![]);
    apply_history_page(&mut app, vec![question_requested(5)], true);

    assert!(app.key(key(KeyCode::Enter)));
    assert_no_dispatch(&updates);
    assert!(
        app.notice
            .as_deref()
            .is_some_and(|n| n.contains("catch up"))
    );

    apply_page(
        &mut app,
        vec![event(6, "message", json!({"author": "user", "text": "go"}))],
    );
    assert!(app.key(key(KeyCode::Enter)));
    assert!(matches!(
        dispatched(&updates),
        Update::InterviewResult { question: 5, .. }
    ));
    assert_no_dispatch(&updates);
}

/// What the one attention entry of a test lands on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    Approval,
    Question,
    Completion,
    Stop,
}

const DOCK_TARGETS: [Target; 3] = [Target::Approval, Target::Question, Target::Completion];
const TARGETS: [Target; 4] = [
    Target::Approval,
    Target::Question,
    Target::Completion,
    Target::Stop,
];

impl Target {
    fn item(self, project: &Path) -> Value {
        let (kind, identity, role) = match self {
            Self::Approval => ("approval", "approval:a".to_owned(), "worker:t1"),
            Self::Question => ("interview_question", "question:scope:5".to_owned(), ""),
            Self::Completion => ("session_completion", "completion:5".to_owned(), ""),
            Self::Stop => ("session_stop", "session:stop".to_owned(), "orchestrator"),
        };
        json!({
            "conversation": "session-a",
            "project": project.to_string_lossy(),
            "label": "session-a",
            "kind": kind,
            "identity": identity,
            "arrival_seq": 5,
            "created_ms": 5,
            "title": "The entry under test",
            "status": "stopped",
            "role": (!role.is_empty()).then_some(role),
            "reason": "the agent stopped",
        })
    }

    fn event(self) -> Value {
        match self {
            Self::Approval => approval_requested(5, "a", "user", "rm -rf build"),
            Self::Question => question_requested(5),
            Self::Completion => session_completed(5),
            Self::Stop => event(5, "notice", json!({"text": "stopped"})),
        }
    }
}

/// A conversation with `items` in its attention queue, and `target`'s history
/// delivered, or only its first page while `loading`.
fn attention_app_with(
    target: Target,
    items: &[Value],
    project: &Path,
    loading: bool,
) -> (App, UpdateReceiver) {
    let (mut app, updates) = replay_app();
    let scope = app.attention.register(app.client.state_dir(), project);
    app.projects = vec![ProjectConn::new(project.to_path_buf(), app.client.clone())];
    app.active_project = 0;
    let (generation, serial) = scope.poll_turn(project).unwrap();
    app.apply_update(Update::Attention {
        daemon: scope.daemon.clone(),
        generation,
        serial,
        reply: Ok(json!({"items": items, "watermark": 10, "complete": true})),
    });
    if loading {
        app.history_bounds
            .entry(app.active_conversation_key())
            .or_default()
            .store(5, Ordering::SeqCst);
        apply_page(
            &mut app,
            vec![event(1, "notice", json!({"text": "first page"}))],
        );
        assert!(app.history_replay_pending());
    } else {
        apply_page(&mut app, vec![target.event()]);
    }
    (app, updates)
}

fn attention_app(target: Target, loading: bool) -> (App, UpdateReceiver) {
    let project = Path::new("/project/a");
    attention_app_with(target, &[target.item(project)], project, loading)
}

fn jump_by_enter(app: &mut App) {
    assert!(app.key(key(KeyCode::F(9))));
    assert!(app.key(key(KeyCode::Enter)));
    assert!(app.attention_list.is_none(), "{:?}", app.notice);
}

fn assert_landed(app: &mut App, target: Target) {
    assert!(!app.has_pending_attention_landing(), "{target:?}");
    if target == Target::Stop {
        assert!(app.unblock.is_some());
    } else {
        assert_eq!(app.prompt_focus, PromptFocus::Focused, "{target:?}");
        assert!(app.selected_decision().is_some(), "{target:?}");
    }
}

fn repeat(code: KeyCode) -> KeyEvent {
    let mut event = key(code);
    event.kind = KeyEventKind::Repeat;
    event
}

fn release(code: KeyCode) -> KeyEvent {
    let mut event = key(code);
    event.kind = KeyEventKind::Release;
    event
}

fn many_enters(app: &mut App) {
    for _ in 0..3 {
        assert!(app.key(key(KeyCode::Enter)));
        assert!(app.key(repeat(KeyCode::Enter)));
        assert!(app.key(release(KeyCode::Enter)));
    }
}

/// An answer or a recovery request leaving the frontend. A recovery reports
/// back as a notice.
fn answer_reply(updates: &UpdateReceiver, timeout: Duration) -> Option<Update> {
    let deadline = Instant::now() + timeout;
    loop {
        let update = updates
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok()?;
        if matches!(
            update,
            Update::ApprovalResult { .. }
                | Update::SessionAction { .. }
                | Update::InterviewResult { .. }
                | Update::Notice(_)
        ) {
            return Some(update);
        }
    }
}

fn assert_nothing_sent(updates: &UpdateReceiver) {
    let reply = answer_reply(updates, Duration::from_millis(150));
    let kind = reply.map(|reply| match reply {
        Update::Notice(text) => format!("notice: {text}"),
        Update::ApprovalResult { .. } => "approval".into(),
        Update::SessionAction { .. } => "session action".into(),
        _ => "interview answer".into(),
    });
    assert_eq!(kind, None, "something was sent");
}

fn assert_sent_once(updates: &UpdateReceiver, target: Target) {
    let reply = answer_reply(updates, Duration::from_secs(3));
    assert!(
        matches!(
            (&reply, target),
            (Some(Update::ApprovalResult { .. }), Target::Approval)
                | (Some(Update::InterviewResult { .. }), Target::Question)
                | (Some(Update::SessionAction { .. }), Target::Completion)
                | (Some(Update::Notice(_)), Target::Stop)
        ),
        "{target:?} was not sent"
    );
    assert_nothing_sent(updates);
}

#[test]
fn repeated_enter_after_a_jump_sends_nothing() {
    for target in TARGETS {
        for loading in [false, true] {
            let (mut app, updates) = attention_app(target, loading);
            jump_by_enter(&mut app);
            assert_eq!(app.has_pending_attention_landing(), loading);
            many_enters(&mut app);
            if loading {
                apply_page(&mut app, vec![target.event()]);
            }
            assert_landed(&mut app, target);
            many_enters(&mut app);
            assert_nothing_sent(&updates);
            assert!(app.enter_held());
        }
    }
}

#[test]
fn a_selection_key_or_a_typed_answer_lets_one_enter_answer() {
    for target in DOCK_TARGETS {
        for selection in [KeyCode::Char('1'), KeyCode::Down, KeyCode::Char('2')] {
            let (mut app, updates) = attention_app(target, false);
            jump_by_enter(&mut app);
            many_enters(&mut app);
            assert!(app.key(key(selection)));
            assert_nothing_sent(&updates);
            assert!(app.key(key(KeyCode::Enter)));
            assert_sent_once(&updates, target);
        }
    }
    let (mut app, updates) = attention_app(Target::Question, false);
    jump_by_enter(&mut app);
    for character in "7 days".chars() {
        assert!(app.key(key(KeyCode::Char(character))));
    }
    assert_nothing_sent(&updates);
    assert!(app.key(key(KeyCode::Enter)));
    assert_sent_once(&updates, Target::Question);

    // A paste is a different input too.
    let (mut app, updates) = attention_app(Target::Question, false);
    jump_by_enter(&mut app);
    app.paste("pasted answer");
    assert!(app.key(key(KeyCode::Enter)));
    assert_sent_once(&updates, Target::Question);
}

#[test]
fn a_problem_row_arms_no_jump_guard() {
    let (mut app, updates) = attention_app(Target::Approval, false);
    let project = Path::new("/project/beta");
    let scope = app
        .attention
        .register(Path::new("/nonexistent/daemon-b"), project);
    let (generation, serial) = scope.poll_turn(project).unwrap();
    app.apply_update(Update::Attention {
        daemon: scope.daemon.clone(),
        generation,
        serial,
        reply: Err("E_BUSY".into()),
    });
    assert!(app.key(key(KeyCode::F(9))));
    assert!(app.key(key(KeyCode::Up)));
    assert!(app.key(key(KeyCode::Enter)));
    assert!(app.attention_list.is_some() && app.jump_guard.is_none());

    let rows = draw_at(&mut app, (120, 40), &Theme::new(true, false));
    let row = rows.iter().position(|row| row.contains("E_BUSY")).unwrap();
    click(&mut app, (60, row as u16));
    assert!(app.attention_list.is_some() && app.jump_guard.is_none());
    assert_nothing_sent(&updates);
}

#[test]
fn a_jump_guard_leaves_the_recovery_panel_its_arrows_and_digits() {
    let (mut app, updates) = attention_app(Target::Stop, false);
    jump_by_enter(&mut app);
    many_enters(&mut app);
    assert!(app.key(key(KeyCode::Down)));
    assert_nothing_sent(&updates);
    assert!(app.key(key(KeyCode::Enter)));
    assert_sent_once(&updates, Target::Stop);

    let (mut app, updates) = attention_app(Target::Stop, false);
    jump_by_enter(&mut app);
    many_enters(&mut app);
    assert!(app.key(key(KeyCode::Char('1'))));
    assert_sent_once(&updates, Target::Stop);
}

/// A completion whose first action failed, so that trying again must be armed.
fn failed_completion_app() -> (App, UpdateReceiver) {
    let (mut app, updates) = attention_app(Target::Completion, false);
    app.prompt_focus = PromptFocus::Focused;
    assert!(app.key(key(KeyCode::Enter)));
    let Some(Update::SessionAction {
        conversation,
        completion,
        operation_id,
        action,
        ..
    }) = answer_reply(&updates, Duration::from_secs(3))
    else {
        panic!("expected a first attempt");
    };
    app.apply_update(Update::SessionAction {
        conversation,
        completion,
        operation_id,
        action,
        result: SessionActionResult::Failed {
            details: "refused".into(),
        },
        delivery_uncertain: false,
    });
    (app, updates)
}

#[test]
fn an_armed_retry_waits_for_a_selection_after_a_jump() {
    let (mut app, updates) = failed_completion_app();
    assert!(app.key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::ALT)));
    jump_by_enter(&mut app);
    many_enters(&mut app);
    assert_nothing_sent(&updates);
    let screen = frame_text(&mut app);
    assert!(screen.contains("1→Enter to retry"), "{screen}");
    assert!(!screen.contains("enter confirm"), "{screen}");
    assert!(app.key(key(KeyCode::Char('1'))));
    assert_nothing_sent(&updates);
    assert!(frame_text(&mut app).contains("Enter to retry"));
    assert!(app.key(key(KeyCode::Enter)));
    assert_sent_once(&updates, Target::Completion);
}

fn draw_at(app: &mut App, (width, height): (u16, u16), theme: &Theme) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    terminal
        .draw(|frame| app.draw_with_theme(frame, theme))
        .unwrap();
    terminal
        .backend()
        .buffer()
        .content
        .chunks(usize::from(width))
        .map(|row| row.iter().map(|cell| cell.symbol()).collect())
        .collect()
}

fn pointer(app: &mut App, kind: MouseEventKind, (column, row): (u16, u16)) {
    app.mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    });
}

fn click(app: &mut App, cell: (u16, u16)) {
    pointer(app, MouseEventKind::Down(MouseButton::Left), cell);
    pointer(app, MouseEventKind::Up(MouseButton::Left), cell);
}

fn option_cell(app: &App, wanted: Action) -> (u16, u16) {
    app.direction_choices
        .iter()
        .find_map(|(rect, action)| (*action == wanted).then_some((rect.x, rect.y)))
        .unwrap_or_else(|| panic!("{wanted:?} is not drawn: {:?}", app.direction_choices))
}

fn text_cell(rows: &[String], text: &str) -> (u16, u16) {
    rows.iter()
        .enumerate()
        .find_map(|(y, row)| {
            row.find(text)
                .map(|at| (row[..at].chars().count() as u16, y as u16))
        })
        .unwrap_or_else(|| panic!("{text} is not drawn: {rows:?}"))
}

/// Whether a click on `cell` would take a recovery choice or a dock option.
fn takes_a_choice(app: &App, target: Target, cell: (u16, u16)) -> bool {
    if target == Target::Stop {
        app.unblock
            .as_ref()
            .is_some_and(|modal| modal.rects.iter().any(|rect| rect.contains(cell.into())))
    } else {
        app.direction_choices
            .iter()
            .find(|(rect, _)| rect.contains(cell.into()))
            .is_some_and(|(_, action)| matches!(action, Action::Answer(_) | Action::Highlight(_)))
    }
}

/// Clicks the list row of the entry under test, and returns that cell.
fn click_entry(app: &mut App, size: (u16, u16)) -> (u16, u16) {
    assert!(app.key(key(KeyCode::F(9))));
    let rows = draw_at(app, size, &Theme::new(true, false));
    let row = rows
        .iter()
        .position(|row| row.contains("The entry under test"))
        .unwrap_or_else(|| panic!("the entry is not listed: {rows:?}"));
    let cell = (size.0 / 2, row as u16);
    click(app, cell);
    assert!(app.attention_list.is_none(), "{:?}", app.notice);
    cell
}

fn jump_by_click(target: Target) -> (App, UpdateReceiver) {
    let (mut app, updates) = attention_app(target, false);
    click_entry(&mut app, (120, 40));
    (app, updates)
}

/// Shrinks or grows the terminal until a choice of `target`'s surface is under
/// `cell`, so that another click there is the double click to guard against.
fn draw_a_choice_under(app: &mut App, target: Target, cell: (u16, u16)) -> (u16, u16) {
    let theme = Theme::new(true, false);
    (5..=40)
        .map(|height| (120, height))
        .find(|size| {
            draw_at(app, *size, &theme);
            takes_a_choice(app, target, cell)
        })
        .unwrap_or_else(|| panic!("no height puts a {target:?} choice under {cell:?}"))
}

#[test]
fn a_repeated_click_after_a_jump_neither_sends_nor_highlights() {
    for target in TARGETS {
        for loading in [false, true] {
            let (mut app, updates) = attention_app(target, loading);
            let cell = click_entry(&mut app, (120, 40));
            click(&mut app, cell);
            if loading {
                apply_page(&mut app, vec![target.event()]);
            }
            assert_landed(&mut app, target);
            draw_a_choice_under(&mut app, target, cell);
            // None of these is a different input.
            pointer(&mut app, MouseEventKind::Moved, (1, 1));
            pointer(&mut app, MouseEventKind::ScrollDown, (1, 1));
            pointer(&mut app, MouseEventKind::ScrollUp, (1, 1));
            assert!(app.key(release(KeyCode::Left)));
            app.raised_options.clear();
            for button in [MouseButton::Right, MouseButton::Middle] {
                pointer(&mut app, MouseEventKind::Down(button), cell);
                pointer(&mut app, MouseEventKind::Up(button), cell);
            }
            for _ in 0..3 {
                click(&mut app, cell);
            }
            assert!(app.raised_options.is_empty(), "{target:?}");
            assert_eq!(
                app.prompt_focus == PromptFocus::Focused,
                target != Target::Stop
            );
            assert!(app.unblock.as_ref().is_none_or(|modal| modal.selected == 0));
            assert_nothing_sent(&updates);
        }
    }
}

#[test]
fn scrolling_and_releases_keep_enter_held() {
    for target in TARGETS {
        let (mut app, updates) = attention_app(target, false);
        jump_by_enter(&mut app);
        frame_text(&mut app);
        pointer(&mut app, MouseEventKind::Moved, (1, 1));
        pointer(&mut app, MouseEventKind::ScrollDown, (1, 1));
        pointer(&mut app, MouseEventKind::ScrollUp, (1, 1));
        assert!(app.key(release(KeyCode::Left)));
        assert!(app.enter_held(), "{target:?}");
        many_enters(&mut app);
        assert_nothing_sent(&updates);
    }
}

#[test]
fn the_first_click_elsewhere_only_highlights() {
    const SIZE: (u16, u16) = (120, 40);
    let theme = Theme::new(true, false);
    for target in DOCK_TARGETS {
        let (mut app, updates) = jump_by_click(target);
        draw_at(&mut app, SIZE, &theme);
        let elsewhere = option_cell(&app, Action::Highlight(1));
        click(&mut app, elsewhere);
        let id = app.selected_decision().unwrap().id;
        assert_eq!(raised(&app, &id), 1, "{target:?}");
        assert_nothing_sent(&updates);
        draw_at(&mut app, SIZE, &theme);
        let raised_option = option_cell(&app, Action::Answer(1));
        click(&mut app, raised_option);
        assert_sent_once(&updates, target);

        // The highlighted option itself.
        let (mut app, updates) = jump_by_click(target);
        draw_at(&mut app, SIZE, &theme);
        let highlighted = option_cell(&app, Action::Answer(0));
        click(&mut app, highlighted);
        assert_nothing_sent(&updates);
        click(&mut app, highlighted);
        assert_sent_once(&updates, target);
    }

    // The Send button and the key row's confirm hint.
    for button in ["Send ↵", "enter answer", "enter confirm"] {
        let target = if button == "enter confirm" {
            Target::Approval
        } else {
            Target::Question
        };
        let (mut app, updates) = jump_by_click(target);
        let rows = draw_at(&mut app, SIZE, &theme);
        let cell = text_cell(&rows, button);
        click(&mut app, cell);
        assert_nothing_sent(&updates);
        click(&mut app, cell);
        assert_sent_once(&updates, target);
    }

    let (mut app, updates) = jump_by_click(Target::Stop);
    draw_at(&mut app, SIZE, &theme);
    let choice = app.unblock.as_ref().unwrap().rects[0];
    // Another cell of the same choice row.
    let elsewhere = (choice.x, choice.y);
    click(&mut app, elsewhere);
    assert!(app.unblock.is_some());
    assert_nothing_sent(&updates);
    click(&mut app, elsewhere);
    assert_sent_once(&updates, Target::Stop);

    // A key press after a click ends the guard, so Enter answers at once.
    let (mut app, updates) = jump_by_click(Target::Approval);
    assert!(app.key(key(KeyCode::Enter)));
    assert_sent_once(&updates, Target::Approval);
}

#[test]
fn the_first_click_elsewhere_after_a_jump_arms_no_retry() {
    const SIZE: (u16, u16) = (120, 40);
    let theme = Theme::new(true, false);
    let (mut app, updates) = failed_completion_app();
    click_entry(&mut app, SIZE);
    let rows = draw_at(&mut app, SIZE, &theme);
    let hint = text_cell(&rows, "alt+r arm retry");
    click(&mut app, hint);
    let screen = draw_at(&mut app, SIZE, &theme).join("\n");
    assert!(screen.contains("Alt+R then Enter to retry"), "{screen}");
    click(&mut app, hint);
    let screen = draw_at(&mut app, SIZE, &theme).join("\n");
    assert!(!screen.contains("Alt+R then Enter"), "{screen}");
    assert!(screen.contains("Enter to retry"), "{screen}");
    assert_nothing_sent(&updates);
}

#[test]
fn held_enter_is_never_promised_alone() {
    let promises = [
        "enter confirm",
        "enter answer",
        "Enter or 1-9",
        "Send ↵",
        "Enter send · PgUp",
    ];
    for theme in [Theme::new(true, false), Theme::new(false, true)] {
        let ascii = theme.ascii;
        let dock_hint = if ascii {
            "^/v or 1-9, then Enter"
        } else {
            "↑/↓ or 1-9, then Enter"
        };
        let narrow_hint = if ascii { "^v>Enter" } else { "↑↓→Enter" };
        for size in [(120, 40), (12, 5)] {
            for target in TARGETS {
                let (mut app, _updates) = attention_app(target, false);
                jump_by_enter(&mut app);
                let screen = draw_at(&mut app, size, &theme).join("\n");
                for promise in promises {
                    assert!(
                        !screen.contains(&theme.chrome(promise)),
                        "{target:?} {size:?} promises {promise}:\n{screen}"
                    );
                }
                let narrow = size.0 == 12;
                if target == Target::Stop {
                    // The smallest panel has no row for a hint.
                    if !narrow {
                        // The panel takes its character set from the environment.
                        let hint = Theme::from_env().chrome("↑/↓ then Enter, or 1-9");
                        assert!(screen.contains(&hint), "{screen}");
                    }
                } else if !(narrow && target == Target::Question) {
                    // A minimum question dock keeps no key row.
                    let hint = if narrow { narrow_hint } else { dock_hint };
                    assert!(screen.contains(hint), "{target:?} {size:?}:\n{screen}");
                }
                // Any other key brings the usual hints back.
                assert!(app.key(key(KeyCode::Left)));
                let screen = draw_at(&mut app, size, &theme).join("\n");
                assert!(!screen.contains("then Enter"), "{screen}");
                assert!(!screen.contains(narrow_hint), "{screen}");
                if !narrow {
                    let usual = match target {
                        Target::Question => "enter answer",
                        Target::Stop => "Enter or 1-9 do it",
                        _ => "enter confirm",
                    };
                    assert!(screen.contains(usual), "{target:?}:\n{screen}");
                }
            }
        }
    }
}

#[test]
fn a_jump_still_loading_offers_no_plain_enter() {
    for target in TARGETS {
        for draft in ["", "draft"] {
            let (mut app, _updates) = attention_app(target, true);
            app.input = InputBuffer::with_text(draft);
            jump_by_enter(&mut app);
            assert!(app.has_pending_attention_landing(), "{target:?}");
            let screen = frame_text(&mut app);
            for hint in ["enter send", "enter inspect"] {
                assert!(!screen.contains(hint), "{target:?} {draft:?}:\n{screen}");
            }
        }
    }
}

/// The footer row of the recovery panel is its only one that offers the digits.
fn assert_recovery_hint_keeps_digits(app: &mut App, theme: &Theme) {
    let forms =
        ["↑/↓ then Enter, or 1-9", "↑↓→Enter, 1-9", "↑↓→Ent,1-9"].map(|form| theme.chrome(form));
    for width in 12..=140 {
        for height in [7, 8, 12, 20, 40] {
            let screen = draw_at(app, (width, height), theme).join("\n");
            assert!(
                forms.iter().any(|form| screen.contains(form)),
                "{width}x{height}:\n{screen}"
            );
        }
    }
}

#[test]
fn the_held_recovery_hint_keeps_the_digits_at_every_width() {
    let (mut app, _updates) = attention_app(Target::Stop, false);
    jump_by_enter(&mut app);
    assert_recovery_hint_keeps_digits(&mut app, &Theme::from_env());
}

#[test]
fn a_normal_arrival_and_a_directly_opened_panel_take_the_first_enter() {
    for target in DOCK_TARGETS {
        let (mut app, updates) = attention_app(target, false);
        app.prompt_focus = PromptFocus::Focused;
        assert!(app.key(key(KeyCode::Enter)));
        assert_sent_once(&updates, target);
    }
    let (mut app, updates) = attention_app(Target::Stop, false);
    app.open_unblock(Some("orchestrator".into()));
    assert!(app.key(key(KeyCode::Enter)));
    assert_sent_once(&updates, Target::Stop);

    // A jump made without an input guards nothing.
    let (mut app, updates) = attention_app(Target::Approval, false);
    let entry = app.attention.records()[0].key.clone();
    app.jump_to_attention(&entry).unwrap();
    assert!(app.key(key(KeyCode::Enter)));
    assert_sent_once(&updates, Target::Approval);
}

/// A focused question in a reopened conversation whose replay has not caught up.
fn reopened_question_app() -> (App, UpdateReceiver) {
    let (mut app, updates) = replay_app();
    apply_page(&mut app, vec![question_requested(5)]);
    switched(&mut app, "session-b");
    switched(&mut app, "session-a");
    apply_page(&mut app, vec![]);
    apply_history_page(&mut app, vec![question_requested(5)], true);
    app.history_bounds[&app.active_conversation_key()].store(7, Ordering::SeqCst);
    dock(&mut app);
    assert!(app.interview_visible());
    (app, updates)
}

#[test]
fn the_dock_says_why_a_question_answer_was_held_until_replay_catches_up() {
    for theme in [Theme::new(true, false), Theme::new(false, true)] {
        for (size, wait) in [
            ((120, 40), "Wait for session history to catch up"),
            ((12, 5), "Wait "),
        ] {
            let (mut app, updates) = reopened_question_app();
            app.paste("ship it");
            assert!(app.key(key(KeyCode::Enter)));
            assert_nothing_sent(&updates);
            let screen = draw_at(&mut app, size, &theme).join("\n");
            assert!(screen.contains(wait), "{size:?}:\n{screen}");
            // The shell clears the notice at the next key; the dock keeps it.
            app.notice = None;
            assert!(app.key(key(KeyCode::Left)));
            let screen = draw_at(&mut app, size, &theme).join("\n");
            assert!(screen.contains(wait), "{size:?}:\n{screen}");
            let form = app.live_question().unwrap();
            assert_eq!(form.input.text, "ship it");
            assert_eq!(form.selected, form.question.options.len());

            assert!(app.key(key(KeyCode::Enter)));
            apply_page(
                &mut app,
                vec![event(6, "message", json!({"author": "user", "text": "go"}))],
            );
            apply_page(
                &mut app,
                vec![event(7, "notice", json!({"text": "caught up"}))],
            );
            assert!(app.notice.is_none(), "{:?}", app.notice);
            let screen = draw_at(&mut app, size, &theme).join("\n");
            assert!(!screen.contains("Wait "), "{size:?}:\n{screen}");
            assert!(app.key(key(KeyCode::Enter)));
            assert_sent_once(&updates, Target::Question);
        }
    }
}

#[test]
fn a_history_wait_does_not_replace_a_delivery_error() {
    let (mut app, updates) = reopened_question_app();
    assert!(app.key(key(KeyCode::Down)));
    let conversation = app.active_conversation_key();
    app.interview_forms.get_mut(&conversation).unwrap().error = Some("daemon refused it".into());
    assert!(app.key(key(KeyCode::Enter)));
    assert_nothing_sent(&updates);
    assert_eq!(app.live_question().unwrap().selected, 1);
    let screen = draw_at(&mut app, (120, 40), &Theme::new(true, false)).join("\n");
    assert!(screen.contains("daemon refused it"), "{screen}");
    assert!(!screen.contains("Wait for session history"), "{screen}");
}

#[test]
fn a_history_wait_outlives_an_earlier_empty_answer_complaint() {
    let (mut app, updates) = reopened_question_app();
    assert!(app.key(key(KeyCode::Down)));
    assert!(app.key(key(KeyCode::Down)));
    assert!(app.key(key(KeyCode::Enter)));
    app.paste("now answered");
    assert!(app.key(key(KeyCode::Enter)));
    assert_nothing_sent(&updates);
    let screen = draw_at(&mut app, (120, 40), &Theme::new(true, false)).join("\n");
    assert!(screen.contains("Wait for session history"), "{screen}");
}

#[test]
fn an_unfocused_dock_answer_keeps_saying_why_it_was_held() {
    const SIZE: (u16, u16) = (120, 40);
    let theme = Theme::new(true, false);
    let (mut app, updates) = reopened_question_app();
    assert!(app.key(key(KeyCode::Esc)));
    draw_at(&mut app, SIZE, &theme);
    let option = option_cell(&app, Action::Highlight(1));
    click(&mut app, option);
    draw_at(&mut app, SIZE, &theme);
    let raised = option_cell(&app, Action::Answer(1));
    click(&mut app, raised);
    assert_nothing_sent(&updates);
    assert_eq!(app.prompt_focus, PromptFocus::Dismissed);
    // The shell clears the notice at the next key; the dock keeps the reason.
    app.notice = None;
    let screen = draw_at(&mut app, SIZE, &theme).join("\n");
    assert!(screen.contains("Wait for session history"), "{screen}");
}

/// The panel takes its character set from the environment, so this runs again
/// in a process of its own with ASCII chrome selected.
#[test]
fn the_ascii_recovery_panel_offers_the_digits_while_enter_is_held() {
    const CHILD: &str = "ANTISLOP_TEST_ASCII_RECOVERY";
    if env::var_os(CHILD).is_none() {
        let name = thread::current().name().unwrap().to_owned();
        let output = process::Command::new(env::current_exe().unwrap())
            .args(["--exact", &name])
            .env(CHILD, "1")
            .env("ANTISLOP_ASCII", "1")
            .output()
            .unwrap();
        let report = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{report}");
        assert!(report.contains("1 passed"), "{report}");
        return;
    }
    let theme = Theme::new(false, true);
    let (mut app, _updates) = attention_app(Target::Stop, false);
    jump_by_enter(&mut app);
    let screen = draw_at(&mut app, (120, 40), &theme).join("\n");
    assert!(screen.contains("^/v then Enter, or 1-9"), "{screen}");
    assert!(!screen.contains("Enter or 1-9"), "{screen}");
    assert_recovery_hint_keeps_digits(&mut app, &theme);
    assert!(app.key(key(KeyCode::Left)));
    let screen = draw_at(&mut app, (120, 40), &theme).join("\n");
    assert!(screen.contains("Enter or 1-9 do it"), "{screen}");
}
