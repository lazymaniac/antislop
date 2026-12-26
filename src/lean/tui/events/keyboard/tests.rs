//! Every chat key the queue head may take, and the one consumer each key the
//! head leaves alone still reaches. These drive the frontend's own `App::key`
//! route, because the claim lives in `key_inner` and is only observable there:
//! a unit test of `route_head_keys` alone could not show a second consumer
//! answering the same keystroke.

use super::*;
use crate::lean::tui::input_owner::{InputKind, InputOwner, Mode};
use crate::lean::tui::tests::{
    chat_app_with_a_queued_approval, chat_app_with_a_queued_completion,
    chat_app_with_a_queued_question, interview_question_event, key_press, raised, test_app,
};
use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug)]
enum Draft {
    Text,
    Digit,
    Image,
}

fn unanswered(app: &App) -> bool {
    let queue = app.decision_queue();
    queue.len() == 1
        && app.submission(&queue[0].id) == decision_queue::Submit::Idle
        && app
            .interview_forms
            .get(&app.active_conversation_key())
            .is_none_or(|form| !form.sending)
        && app.view.cards.iter().all(|card| match card {
            view::TranscriptCard::Completion { actions, .. } => {
                actions.iter().all(|action| action.result.is_none())
            }
            _ => true,
        })
}

#[test]
fn enter_reaches_exactly_one_consumer() {
    let kinds = [
        ("approval", chat_app_with_a_queued_approval as fn() -> App),
        ("question", chat_app_with_a_queued_question),
        ("completion", chat_app_with_a_queued_completion),
    ];
    for enhanced in [true, false] {
        for (kind, waiting) in kinds {
            for draft in [Draft::Text, Draft::Digit, Draft::Image] {
                let case = format!("{kind}, {draft:?}, enhanced={enhanced}");
                let drafted = || {
                    let mut app = waiting();
                    app.enhanced_keyboard = enhanced;
                    match draft {
                        Draft::Text => app.input = InputBuffer::with_text("answer this instead"),
                        Draft::Digit => assert!(app.key(key_press(KeyCode::Char('2')))),
                        Draft::Image => {
                            app.image_drafts
                                .insert(app.active_conversation_key(), vec!["shot.png".into()]);
                        }
                    }
                    app
                };
                let written = drafted().input.text.clone();

                let mut app = drafted();
                assert_eq!(
                    app.head_keys(false),
                    decision_queue::HeadKeys::NONE,
                    "the head claimed a key from a draft: {case}"
                );
                assert!(app.key(key_press(KeyCode::Enter)));
                assert_eq!(
                    app.pending_send.as_deref(),
                    Some(written.as_str()),
                    "{case}"
                );
                assert!(unanswered(&app), "Enter answered the head: {case}");

                let mut app = drafted();
                assert!(app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL)));
                assert_eq!(
                    app.pending_send.as_deref(),
                    Some(written.as_str()),
                    "{case}"
                );
                assert!(unanswered(&app), "Ctrl+Enter answered the head: {case}");

                let mut app = drafted();
                assert!(app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT)));
                assert_eq!(app.input.text, format!("{written}\n"), "{case}");
                assert!(app.pending_send.is_none() && !app.sending, "{case}");
                assert!(unanswered(&app), "Alt+Enter answered the head: {case}");
            }

            let case = format!("{kind}, empty, enhanced={enhanced}");
            let mut app = waiting();
            app.enhanced_keyboard = enhanced;
            assert!(app.key(key_press(KeyCode::Enter)));
            assert!(app.pending_send.is_none() && !app.sending, "{case}");
            assert!(!unanswered(&app), "Enter left the head unanswered: {case}");
        }
    }

    let head = decision_queue::QueueId::Approval("capture".into());
    for enhanced in [true, false] {
        // Nothing written: the same single key belongs to the head alone.
        let mut app = chat_app_with_a_queued_approval();
        app.enhanced_keyboard = enhanced;
        assert!(app.key(key_press(KeyCode::Enter)));
        assert!(
            app.pending_send.is_none(),
            "the head's Enter sent an empty draft at {enhanced}"
        );
        assert!(
            matches!(
                app.submission(&head),
                decision_queue::Submit::Sending { .. }
            ),
            "Enter left the head unanswered at {enhanced}: {:?}",
            app.submission(&head)
        );
        assert_eq!(
            raised(&app, &head),
            0,
            "Enter jumped past the option the dock highlights at {enhanced}"
        );

        // A completion head behaves the same way: a digit raises the action
        // its number names, and Enter fires exactly the one raised — where
        // before this task there were two consumers of that digit.
        let mut app = chat_app_with_a_queued_completion();
        app.enhanced_keyboard = enhanced;
        dock(&mut app);
        assert_eq!(
            app.decision_queue().first().map(|head| head.id.clone()),
            Some(decision_queue::QueueId::Completion(9)),
            "the completion never reached the head of the queue"
        );
        assert!(app.key(key_press(KeyCode::Char('2'))));
        assert_eq!(
            raised(&app, &decision_queue::QueueId::Completion(9)),
            1,
            "the completion head did not raise the action its digit named"
        );
        assert!(
            app.pending_send.is_none(),
            "raising a completion action sent a chat draft"
        );
        assert!(app.key(key_press(KeyCode::Enter)));
        // The daemon learns of a session action only from the request it
        // queues, so the queued mark on exactly the raised action is the
        // evidence of which action Enter fired.
        let view::TranscriptCard::Completion { actions, .. } = &app.view.cards[0] else {
            panic!("the completion card left the transcript");
        };
        assert!(
            matches!(
                actions[1].result,
                Some(crate::lean::daemon::SessionActionResult::Queued { .. })
            ),
            "Enter did not fire the action the head had raised: {actions:?}"
        );
        assert!(
            actions[0].result.is_none() && actions[2].result.is_none(),
            "Enter fired an action other than the one the head had raised: {actions:?}"
        );

        // With no head at all the keys are chat's, exactly as before.
        let mut quiet = test_app();
        quiet.set_focus(Focus::Chat);
        quiet.navigation.focus = NavigationFocus::Composer;
        quiet.input = InputBuffer::with_text("send this");
        assert!(quiet.key(key_press(KeyCode::Enter)));
        assert!(
            quiet.pending_send.is_some(),
            "an empty queue did not leave Enter to chat"
        );
        let mut arrowed = test_app();
        arrowed.set_focus(Focus::Chat);
        arrowed.navigation.focus = NavigationFocus::Composer;
        assert!(arrowed.key(key_press(KeyCode::Down)));
        assert!(
            arrowed.history_index.is_none() && arrowed.input.text.is_empty(),
            "with no head the queue still reached for the arrow keys"
        );
    }

    for focus in [NavigationFocus::Navigation, NavigationFocus::Composer] {
        let mut app = chat_app_with_a_queued_approval();
        app.navigation.focus = focus;
        app.prompt_focus = decision_queue::PromptFocus::Focused;
        assert!(app.key(key_press(KeyCode::Enter)));
        assert!(
            matches!(
                app.submission(&head),
                decision_queue::Submit::Sending { .. }
            ),
            "an Enter the head was given answered nothing at {focus:?}"
        );
        assert!(
            app.pending_send.is_none() && !app.sending,
            "the head's Enter sent chat at {focus:?}"
        );
        assert_eq!(
            app.input.text, "",
            "the head's Enter wrote into the draft at {focus:?}"
        );
    }

    // A question at the head answers on its own surface, and that is the one
    // consumer Enter reaches there: the form records its own send, and the
    // chat message the head would otherwise have written stays unwritten.
    let mut question = chat_app_with_a_queued_question();
    let question_head = question.decision_queue()[0].id.clone();
    assert!(
        matches!(question_head, decision_queue::QueueId::Question(_)),
        "the question never reached the head of the queue"
    );
    assert!(question.key(key_press(KeyCode::Enter)));
    assert!(
        question.interview_forms[&question.active_conversation_key()].sending,
        "a question head answered nothing"
    );
    assert!(
        question.pending_send.is_none() && !question.sending,
        "a question head sent chat text beside its own answer"
    );
    assert_eq!(
        question.decision_queue().len(),
        1,
        "answering the head posted it out of the queue: {question_head:?}"
    );

    // A digit the workbench body answers with is a tab, not an option of the
    // head: the consumer is told apart by the tab that changed, rather than
    // only by the head that kept still.
    let mut workbench = chat_app_with_a_queued_approval();
    workbench.navigation.screen = Screen::Workbench;
    workbench.navigation.focus = NavigationFocus::WorkbenchContent;
    workbench.details = Some(Details::new("worker:t1".into()));
    assert!(workbench.key(key_press(KeyCode::Char('2'))));
    assert_eq!(
        workbench.navigation.presentation().tab,
        WorkbenchTab::Pty,
        "a digit at the workbench body did not switch the tab it names"
    );
    assert_eq!(
        raised(&workbench, &head),
        0,
        "the head raised an option a tab digit was naming"
    );
    assert_eq!(
        workbench.submission(&head),
        decision_queue::Submit::Idle,
        "the head answered a digit the workbench body was given"
    );

    // The native terminal pane holds its own Enter, so the queue claims nothing
    // while that pane has the keys: the head neither answers nor raises, and
    // the keystroke stays with the surface showing the agent.
    let mut terminal = chat_app_with_a_queued_approval();
    terminal.navigation.screen = Screen::Workbench;
    terminal.navigation.focus = NavigationFocus::WorkbenchTerminal;
    terminal.details = Some(Details::new("worker:t1".into()));
    assert!(terminal.key(key_press(KeyCode::Enter)));
    assert_eq!(
        terminal.submission(&head),
        decision_queue::Submit::Idle,
        "the head answered an Enter the terminal pane was holding"
    );
    assert_eq!(
        raised(&terminal, &head),
        0,
        "the head raised an option the terminal pane was given"
    );
    assert!(
        terminal.pending_send.is_none() && !terminal.sending,
        "the head's rule reached past the terminal pane's Enter into chat"
    );

    // Alt+Enter confirms nothing, whether or not the composer holds a draft:
    // it stays the newline its surface gives it today.
    for text in ["", "a draft that keeps its newline"] {
        let mut app = chat_app_with_a_queued_approval();
        app.input = InputBuffer::with_text(text);
        let written = app.input.text.clone();
        assert!(app.key(event::KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT)));
        assert_eq!(
            app.input.text,
            format!("{written}\n"),
            "Alt+Enter confirmed the head instead of breaking the line at {text:?}"
        );
        assert!(
            app.pending_send.is_none() && !app.sending,
            "Alt+Enter sent chat at {text:?}"
        );
        assert_eq!(
            app.submission(&head),
            decision_queue::Submit::Idle,
            "Alt+Enter answered the head at {text:?}"
        );
    }
}

#[test]
fn a_digit_behind_the_head_is_text_and_not_an_action() {
    let mut app = chat_app_with_a_queued_completion();
    let completion = decision_queue::QueueId::Completion(9);
    // A dialog queued ahead of it, which is what makes the completion second.
    app.view.apply(&json!({
        "seq": 3,
        "kind": "approval_requested",
        "payload": {
            "request": "capture",
            "role": "worker:t1",
            "provider": "codex",
            "summary": "Run the capture check",
            "decider": "user",
            "options": [
                {"id": "allow", "label": "Allow", "decision": "allow_once"},
                {"id": "deny", "label": "Deny", "decision": "deny"}
            ]
        }
    }));
    let head = decision_queue::QueueId::Approval("capture".into());
    assert_eq!(
        app.decision_queue()
            .iter()
            .map(|decision| decision.id.clone())
            .collect::<Vec<_>>(),
        vec![head.clone(), completion.clone()],
        "the dialog did not queue ahead of the completion"
    );

    // The dialog offers two options, so its third digit names nothing: the
    // completion behind it does not answer it, and the digit is typed.
    let digit = key_press(KeyCode::Char('3'));
    assert!(app.key(digit));
    assert_eq!(
        app.input.text, "3",
        "a digit past the head's options was spent on a completion that was not asked"
    );
    let queued = app
        .view
        .cards
        .iter()
        .find_map(|card| match card {
            view::TranscriptCard::Completion { actions, .. } => Some(actions),
            _ => None,
        })
        .expect("the completion left the transcript it is queued from");
    assert!(
        queued.iter().all(|action| action.result.is_none()),
        "a digit behind the head fired a completion action: {queued:?}"
    );
    assert_eq!(
        raised(&app, &completion),
        0,
        "a digit behind the head moved the completion's own highlight"
    );
    assert_eq!(
        raised(&app, &head),
        0,
        "a digit behind the head moved the head's highlight"
    );

    // The same digit while the completion itself heads the queue raises the
    // action it names, and still posts nothing until that head is confirmed.
    let mut alone = chat_app_with_a_queued_completion();
    dock(&mut alone);
    assert!(alone.key(digit));
    assert_eq!(
        raised(&alone, &completion),
        2,
        "the completion at the head did not raise the action its digit named"
    );
    assert!(
        alone.input.text.is_empty(),
        "the head's digit was typed instead of raising an action"
    );
    let raised_actions = alone
        .view
        .cards
        .iter()
        .find_map(|card| match card {
            view::TranscriptCard::Completion { actions, .. } => Some(actions),
            _ => None,
        })
        .expect("the completion left the transcript it is queued from");
    assert!(
        raised_actions.iter().all(|action| action.result.is_none()),
        "raising an action posted it: {raised_actions:?}"
    );
}

#[test]
fn a_queued_head_holds_the_chat_keys_and_leaves_every_other_surface() {
    let head = decision_queue::QueueId::Approval("capture".into());
    let keys = [
        KeyCode::Enter,
        KeyCode::Tab,
        KeyCode::BackTab,
        KeyCode::Up,
        KeyCode::Down,
        KeyCode::Char('1'),
        KeyCode::PageUp,
        KeyCode::PageDown,
        KeyCode::Esc,
    ];
    for (surface, configure) in [
        (
            "the workbench content, which owns its own digits",
            Box::new(|app: &mut App| {
                app.navigation.focus = NavigationFocus::WorkbenchContent;
            }) as Box<dyn Fn(&mut App)>,
        ),
        (
            "the graph surface, whose Enter inspects a node",
            Box::new(|app: &mut App| app.set_focus(Focus::Graph)) as Box<dyn Fn(&mut App)>,
        ),
        (
            "an expanded graph card, which owns the dock's rows",
            Box::new(|app: &mut App| {
                app.graph_expanded = Some("task:t1".into());
            }) as Box<dyn Fn(&mut App)>,
        ),
        (
            "the plan review, which answers with its own rows",
            Box::new(|app: &mut App| {
                app.plan_view = Some(PlanView::new("plan-1".into()));
            }) as Box<dyn Fn(&mut App)>,
        ),
    ] {
        let mut app = chat_app_with_a_queued_approval();
        configure(&mut app);
        for code in keys {
            assert!(app.key(key_press(code)), "{surface} lost {code:?}");
        }
        assert_eq!(
            app.submission(&head),
            decision_queue::Submit::Idle,
            "the head answered a key {surface} was given"
        );
        assert!(
            app.raised_options.is_empty(),
            "the head moved a highlight {surface} was given"
        );
    }

    // The agent composer keeps the Enter that sends its comment.
    let mut app = chat_app_with_a_queued_approval();
    app.editor = Some(Editor {
        diff_anchor: None,
        target: "task:t1".into(),
        input: InputBuffer::with_text("a comment for the writer"),
    });
    assert!(app.key(key_press(KeyCode::Enter)));
    assert!(app.sending_comment, "the composer lost its Enter");
    assert_eq!(
        app.submission(&head),
        decision_queue::Submit::Idle,
        "the head answered the composer's Enter"
    );
}

#[test]
fn the_head_pages_its_own_body_and_leaves_the_transcript_alone() {
    let mut app = chat_app_with_a_queued_question();
    let conversation = app.active_conversation_key();
    assert_eq!(
        app.decision_queue().first().map(|head| head.id.clone()),
        Some(decision_queue::QueueId::Question(5)),
        "the question never reached the head of the queue"
    );

    // A question that has not been opened for an answer has no body the dock
    // paints, so it owns nothing: the transcript scrolled over it, as it did
    // before the interview surface ever had a form.
    assert!(
        !app.interview_forms[&conversation].visible,
        "the fixture opened the body it is meant to leave closed"
    );
    assert!(
        app.key(key_press(KeyCode::PageUp)),
        "the transcript lost PgUp to a question with no body to page"
    );
    assert_eq!(
        app.scroll, 10,
        "a question that was never opened took the transcript's page key"
    );
    assert!(app.key(key_press(KeyCode::PageDown)));
    assert_eq!(
        app.scroll, 0,
        "the transcript's own PgDn did not undo its PgUp"
    );

    // Once the form is on screen the dock paints its body under the head
    // line, and these keys page that body instead: the transcript stays put
    // and the form's own scroll moves, which is how the key is told apart
    // from the transcript's.
    app.interview_forms
        .get_mut(&conversation)
        .expect("the question's own form is projected for this conversation")
        .visible = true;
    assert!(
        !app.interview_visible(),
        "with its focus the interview surface answers these keys itself, so \
         this fixture has to leave that focus elsewhere"
    );
    let scroll = app.scroll;
    assert!(
        app.key(key_press(KeyCode::PageDown)),
        "the head would not page its own body"
    );
    assert_eq!(
        app.scroll, scroll,
        "the head's own body paged the transcript as well"
    );
    assert!(
        app.interview_forms[&conversation].scroll > 0,
        "the page key the head took reached nothing"
    );

    // A head with no body of its own asks for nothing.
    let mut approval = chat_app_with_a_queued_approval();
    approval.scroll = 10;
    assert!(approval.key(key_press(KeyCode::PageDown)));
    assert_eq!(
        approval.scroll, 0,
        "a head with no body of its own took the transcript's page key"
    );

    // A question that waits behind a dialog keeps its answer surface off the
    // head line, so even with that surface open the keys stay the
    // transcript's: the queue pages the body of the head it shows, never the
    // body of a decision further down.
    let mut behind = chat_app_with_a_queued_approval();
    behind.view.apply(&interview_question_event(5));
    behind.sync_interview();
    let conversation = behind.active_conversation_key();
    assert_eq!(
        behind
            .decision_queue()
            .iter()
            .map(|decision| decision.id.clone())
            .collect::<Vec<_>>(),
        vec![
            decision_queue::QueueId::Approval("capture".into()),
            decision_queue::QueueId::Question(5),
        ],
        "the dialog did not queue ahead of the question"
    );
    behind
        .interview_forms
        .get_mut(&conversation)
        .expect("the question's own form is projected for this conversation")
        .visible = true;
    behind.scroll = 10;
    assert!(
        behind.key(key_press(KeyCode::PageDown)),
        "the transcript lost a page key to a question behind the head"
    );
    assert_eq!(
        behind.scroll, 0,
        "a decision behind the head took the transcript's page key"
    );
    assert_eq!(
        behind.interview_forms[&conversation].scroll, 0,
        "a decision behind the head paged a body the dock never showed"
    );
}

#[test]
fn composer_returns_to_previous_surface() {
    use crate::lean::tui::input_owner::Mode;
    let ctrl_k = key_press(KeyCode::Char('i'));
    let mut app = App::test_app();
    app.open("returning".into());
    app.open_details("conversation".into());
    app.navigation.screen = Screen::Workbench;
    app.navigation.focus = NavigationFocus::WorkbenchList;

    app.key(ctrl_k);
    assert_eq!(app.navigation.focus, NavigationFocus::Composer);
    assert_eq!(app.mode(), Mode::Text);
    for character in "né 👩‍💻".chars() {
        app.key(key_press(KeyCode::Char(character)));
    }
    app.key(key_press(KeyCode::Left));
    let draft = app.input.clone();
    app.key(key_press(KeyCode::Esc));
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchList);
    assert_eq!(app.mode(), Mode::Navigation);
    assert_eq!(app.input, draft);

    app.key(ctrl_k);
    app.open("elsewhere".into());
    app.open("returning".into());
    assert_eq!(app.navigation.focus, NavigationFocus::Composer);
    app.key(key_press(KeyCode::Esc));
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchList);
    assert_eq!(app.input, draft);

    app.open_details("worker:t1".into());
    app.details.as_mut().unwrap().task_uuid = Some("uuid".into());
    app.navigation.focus = NavigationFocus::WorkbenchList;
    let background = app.navigation.background_focus;
    app.key(key_press(KeyCode::Char('i')));
    assert!(app.details.as_ref().unwrap().editing);
    assert_eq!(app.mode(), Mode::Text);
    app.key(key_press(KeyCode::Char('x')));
    app.key(key_press(KeyCode::Esc));
    assert!(!app.details.as_ref().unwrap().editing);
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchList);
    assert_eq!(app.navigation.background_focus, background);
    let details = app.details.as_ref().unwrap();
    assert_eq!(
        details.drafts.borrow()[&details.composer_key()].input.text,
        "x"
    );

    app.details.as_mut().unwrap().selected_round = Some(1);
    app.key(key_press(KeyCode::Char('i')));
    app.key(ctrl_k);
    assert_eq!(
        app.notice.as_deref(),
        Some("Select the live round to send a message.")
    );
    assert!(!app.details.as_ref().unwrap().editing);
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchList);
}

#[test]
fn sending_before_the_task_loads_says_so_and_keeps_the_message() {
    let mut app = App::test_app();
    app.open("loading".into());
    app.open_details("worker:t1".into());

    app.key(key_press(KeyCode::Char('i')));
    app.key(key_press(KeyCode::Enter));
    assert_eq!(app.notice, None);

    app.key(key_press(KeyCode::Char('x')));
    app.key(key_press(KeyCode::Enter));
    assert_eq!(
        app.notice.as_deref(),
        Some("✗ the task is still loading; the message is kept")
    );
    for (width, height) in [(100, 30), (80, 24)] {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buffer = terminal.backend().buffer();
        let (y, row) = (0..height)
            .map(|y| {
                let cells = (0..width).map(|x| buffer[(x, y)].symbol());
                (y, cells.collect::<String>())
            })
            .find(|(_, row)| row.contains("✗ the task is still loading"))
            .unwrap();
        let shown = row.trim_end().trim_end_matches("TXT").trim();
        assert_eq!(shown, "✗ the task is still loading; the message is kept");
        for column in 0..width {
            app.mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row: y,
                modifiers: KeyModifiers::NONE,
            });
            let details = app.details.as_ref().unwrap();
            assert!(
                details.editing
                    && app.picker.is_none()
                    && details.drafts.borrow()[&details.composer_key()].input.text == "x",
                "a click at {column} under the notice sent a hidden key at {width}x{height}"
            );
        }
    }

    app.details.as_mut().unwrap().fetch_failed("disk is gone");
    app.key(key_press(KeyCode::Enter));
    assert_eq!(
        app.notice.as_deref(),
        Some("✗ disk is gone; the message is kept")
    );
    let details = app.details.as_ref().unwrap();
    assert!(details.editing);
    assert_eq!(
        details.drafts.borrow()[&details.composer_key()].input.text,
        "x"
    );
}

#[test]
fn composer_returns_to_the_surface_the_entry_point_left() {
    let mut app = App::test_app();
    app.open("origins".into());
    app.set_focus(Focus::Graph);
    app.navigation.screen = Screen::Graph;
    app.navigation.focus = NavigationFocus::Graph;

    app.open_live_steer();
    assert_eq!(app.navigation.focus, NavigationFocus::Composer);
    app.key(key_press(KeyCode::Esc));
    assert_eq!(app.navigation.focus, NavigationFocus::Graph);
    assert_eq!(app.navigation.screen, Screen::Graph);
    assert!(app.details.is_none());

    app.open_details("worker:t1".into());
    app.navigation.focus = NavigationFocus::WorkbenchList;
    app.picker = Some(Picker::new(Kind::Recipients));
    app.key(key_press(KeyCode::Enter));
    assert_eq!(app.navigation.focus, NavigationFocus::Composer);
    app.key(key_press(KeyCode::Esc));
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchList);
    assert_eq!(app.navigation.screen, Screen::Workbench);
    assert_eq!(app.details.as_ref().unwrap().key, "worker:t1");
}

const PRINTABLE: &str = "12q?:/@ sphzxy 👩\u{200d}💻";

#[test]
fn text_owners_insert_every_printable() {
    type Setup = fn(&mut App);
    type Read = fn(&App) -> String;
    let owners: [(&str, Setup, Read); 7] = [
        (
            "composer",
            |app| enter(app, Field::Composer),
            |app| written(app, Field::Composer),
        ),
        (
            "comment editor",
            |app| {
                app.editor = Some(Editor {
                    diff_anchor: None,
                    target: "worker:t1".into(),
                    input: InputBuffer::new(),
                });
            },
            |app| app.editor.as_ref().unwrap().input.text.clone(),
        ),
        (
            "agent message",
            |app| enter(app, Field::AgentMessage),
            |app| written(app, Field::AgentMessage),
        ),
        (
            "search",
            |app| enter(app, Field::Search),
            |app| written(app, Field::Search),
        ),
        (
            "picker query",
            |app| app.picker = Some(Picker::new(Kind::History)),
            |app| app.picker.as_ref().unwrap().query.clone(),
        ),
        (
            "configuration field",
            |app| {
                let mut editor = config::ConfigEditor::new(
                    include_str!("../../../../../examples/antislop.toml"),
                    "antislop.toml".into(),
                )
                .unwrap();
                editor.selected = editor
                    .fields
                    .iter()
                    .position(|field| field.path.last().is_some_and(|key| key == "binary"))
                    .unwrap();
                editor.fields[editor.selected].input = InputBuffer::new();
                app.config_editor = Some(editor);
            },
            |app| {
                let editor = app.config_editor.as_ref().unwrap();
                editor.fields[editor.selected].input.text.clone()
            },
        ),
        (
            "flow editor",
            |app| {
                let task = view::TaskRow {
                    id: "t1".into(),
                    ..Default::default()
                };
                let mut editor = FlowEditor::edit_task(&app.view, &task);
                editor.title_input = InputBuffer::new();
                app.flow_editor = Some(editor);
            },
            |app| app.flow_editor.as_ref().unwrap().title_input.text.clone(),
        ),
    ];
    let head = decision_queue::QueueId::Approval("capture".into());
    for (name, setup, read) in owners {
        let mut app = chat_app_with_a_queued_approval();
        setup(&mut app);
        app.prompt_focus = decision_queue::PromptFocus::Focused;
        assert_eq!(app.mode(), Mode::Text, "{name}");
        let navigation = app.navigation.clone();
        let picker = app.picker.is_some();
        for ch in PRINTABLE.chars() {
            assert!(app.key(key_press(KeyCode::Char(ch))), "{name} quit at {ch}");
        }
        assert_eq!(read(&app), PRINTABLE, "{name}");
        assert_eq!(app.navigation, navigation, "{name} moved focus");
        assert!(app.help.is_none(), "{name} opened help");
        assert_eq!(app.picker.is_some(), picker, "{name} opened a picker");
        assert_eq!(app.submission(&head), decision_queue::Submit::Idle);
        assert!(app.raised_options.is_empty(), "{name} raised an option");
        assert!(app.pending_send.is_none(), "{name} sent chat");
    }

    let mut app = chat_app_with_a_queued_question();
    dock(&mut app);
    let conversation = app.active_conversation_key();
    app.key(key_press(KeyCode::Char('2')));
    assert_eq!(app.interview_forms[&conversation].selected, 1);
    let form = app.interview_forms.get_mut(&conversation).unwrap();
    form.selected = form.question.options.len();
    assert_eq!(app.mode(), Mode::Text);
    for ch in PRINTABLE.chars() {
        assert!(app.key(key_press(KeyCode::Char(ch))));
    }
    let form = &app.interview_forms[&conversation];
    assert_eq!(form.input.text, PRINTABLE);
    assert!(!form.sending);
    assert!(app.help.is_none() && app.picker.is_none());
}

fn arrive(app: &mut App, event: Value) {
    app.apply_update(Update::Events {
        conversation: app.active_conversation_key(),
        generation: app.generation,
        events: vec![event],
        idle: false,
        observer: false,
    });
}

fn approval_event() -> Value {
    json!({"seq": 3, "kind": "approval_requested", "payload": {
    "request": "capture", "role": "worker:t1", "provider": "codex",
    "summary": "Run the capture check", "decider": "user",
    "options": [
        {"id": "allow", "label": "Allow", "decision": "allow_once"},
        {"id": "deny", "label": "Deny", "decision": "deny"}
    ]}})
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Field {
    Composer,
    AgentMessage,
    Search,
}

fn typing_in(field: Field) -> App {
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    enter(&mut app, field);
    app
}

fn enter(app: &mut App, field: Field) {
    match field {
        Field::Composer => app.enter_composer(),
        Field::AgentMessage => {
            app.open_details("worker:t1".into());
            app.details.as_mut().unwrap().editing = true;
            app.enter_composer();
        }
        Field::Search => {
            app.open_details("worker:t1".into());
            app.details.as_mut().unwrap().searching = true;
        }
    }
}

fn written(app: &App, field: Field) -> String {
    match field {
        Field::Composer => app.input.text.clone(),
        Field::AgentMessage => {
            let details = app.details.as_ref().unwrap();
            let drafts = details.drafts.borrow();
            drafts[&details.composer_key()].input.text.clone()
        }
        Field::Search => app.details.as_ref().unwrap().query.clone(),
    }
}

fn answered(app: &App, question: bool) -> bool {
    if question {
        app.interview_forms[&app.active_conversation_key()].sending
    } else {
        app.submission(&decision_queue::QueueId::Approval("capture".into()))
            != decision_queue::Submit::Idle
    }
}

#[test]
fn prompt_arriving_mid_typing_keeps_the_draft() {
    for question in [false, true] {
        let prompt = || {
            if question {
                interview_question_event(5)
            } else {
                approval_event()
            }
        };
        for field in [Field::Composer, Field::AgentMessage, Field::Search] {
            let mut app = typing_in(field);
            app.key(key_press(KeyCode::Char('a')));
            arrive(&mut app, prompt());
            for ch in "1b2".chars() {
                app.key(key_press(KeyCode::Char(ch)));
            }
            assert_eq!(written(&app, field), "a1b2", "{field:?} {question}");
            assert!(!app.interview_visible(), "{field:?}");
            assert!(!answered(&app, question), "{field:?}");
            assert!(app.pending_send.is_none(), "{field:?}");

            app.key(key_press(KeyCode::Esc));
            if field != Field::Search {
                assert_eq!(written(&app, field), "a1b2", "{field:?}");
            }
            app.key(key_press(KeyCode::Char('2')));
            app.key(key_press(KeyCode::Up));
            app.key(key_press(KeyCode::Down));
            app.key(key_press(KeyCode::Enter));
            assert!(answered(&app, question), "{field:?} {question}");
            assert!(app.pending_send.is_none(), "{field:?}");
        }

        let mut app = typing_in(Field::Composer);
        arrive(&mut app, prompt());
        app.key(key_press(KeyCode::Down));
        app.key(key_press(KeyCode::Enter));
        assert!(answered(&app, question));

        for enhanced in [false, true] {
            let mut app = typing_in(Field::Composer);
            app.enhanced_keyboard = enhanced;
            app.key(key_press(KeyCode::Char('a')));
            app.key(key_press(KeyCode::Char('b')));
            arrive(&mut app, prompt());
            app.key(key_press(KeyCode::Left));
            app.key(key_press(KeyCode::Char('x')));
            assert_eq!(app.input.text, "axb");
            app.key(key_press(KeyCode::Enter));
            assert!(!answered(&app, question), "{enhanced}");
            assert_eq!(app.pending_send.as_deref(), Some("axb"), "{enhanced}");
            app.key(key_press(KeyCode::Enter));
            assert!(answered(&app, question), "{enhanced}");
        }
    }
}

#[test]
fn a_question_summoned_behind_an_approval_leaves_the_composer_its_keys() {
    let mut app = test_app();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    arrive(&mut app, approval_event());
    arrive(&mut app, interview_question_event(5));
    app.view.user_decision = true;
    app.key(key_press(KeyCode::Esc));
    app.key(key_press(KeyCode::F(3)));
    app.enter_composer();
    app.key(key_press(KeyCode::Char('a')));
    arrive(
        &mut app,
        json!({"seq": 6, "kind": "approval_resolved",
            "payload": {"request": "capture", "decider": "orchestrator"}}),
    );
    for ch in "b2c".chars() {
        app.key(key_press(KeyCode::Char(ch)));
    }
    assert_eq!(app.input.text, "ab2c");
    assert!(!app.interview_visible());
    let form = &app.interview_forms[&app.active_conversation_key()];
    assert!(form.input.text.is_empty());
    assert_eq!(form.selected, 0);
}

#[test]
fn entering_a_text_field_releases_a_summoned_question() {
    for command in [
        Command::SteerAgent,
        Command::Comment,
        Command::AddressMessage,
    ] {
        let mut app = test_app();
        app.set_focus(Focus::Chat);
        app.navigation.focus = NavigationFocus::Composer;
        if command == Command::AddressMessage {
            app.enter_composer();
        }
        arrive(&mut app, interview_question_event(5));
        app.view.user_decision = true;
        app.run_workflow(Command::InterviewQuestion);
        assert_eq!(app.input_owner(InputKind::Key), InputOwner::Interview);

        app.run(command);
        if command == Command::AddressMessage {
            app.key(key_press(KeyCode::Enter));
        }
        for ch in "b2c".chars() {
            app.key(key_press(KeyCode::Char(ch)));
        }

        let typed = match command {
            Command::SteerAgent => written(&app, Field::AgentMessage),
            Command::Comment => app.editor.as_ref().unwrap().input.text.clone(),
            _ => app.input.text.clone(),
        };
        assert_eq!(typed, "b2c", "{command:?}");
        assert!(!app.interview_visible(), "{command:?}");
        let form = &app.interview_forms[&app.active_conversation_key()];
        assert!(form.input.text.is_empty(), "{command:?}");
        assert_eq!(form.selected, 0, "{command:?}");
    }
}

#[test]
fn a_focused_dock_consumes_unlisted_letters() {
    for screen in [Screen::Graph, Screen::Workbench] {
        let mut app = test_app();
        if screen == Screen::Workbench {
            app.open_details("worker:t1".into());
        }
        arrive(&mut app, approval_event());
        assert_eq!(app.input_owner(InputKind::Key), InputOwner::Decision);
        let navigation = app.navigation.clone();
        for ch in "abcdefghjklmnpqrstuvwxyz/@ ".chars() {
            assert!(app.key(key_press(KeyCode::Char(ch))), "quit at {ch}");
        }
        assert_eq!(app.navigation, navigation, "{screen:?}");
        assert!(app.picker.is_none() && app.help.is_none());
        assert!(app.editor.is_none() && app.graph_filters.is_none());
        assert!(app.plan_view.is_none() && app.unblock.is_none());
        assert!(!answered(&app, false));
        assert!(app.pending_send.is_none() && app.input.is_empty());

        assert!(app.key(key_press(KeyCode::Char(':'))));
        assert!(app.picker.take().is_some(), "{screen:?}: `:`");
        assert!(app.key(key_press(KeyCode::Char('?'))));
        assert!(app.help.take().is_some(), "{screen:?}: `?`");
        assert!(app.key(key_press(KeyCode::Char('o'))));
        assert!(app.picker.take().is_some(), "{screen:?}: `o`");
        assert!(app.key(key_press(KeyCode::Char('i'))));
        assert_eq!(
            app.navigation.focus,
            NavigationFocus::Composer,
            "{screen:?}"
        );
        assert!(!answered(&app, false));
    }
}

fn dock(app: &mut App) {
    app.navigation.focus = NavigationFocus::Navigation;
    app.prompt_focus = decision_queue::PromptFocus::Focused;
}

mod surfaces;
