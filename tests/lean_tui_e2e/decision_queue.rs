//! Unified inline decision queue, approvals, interview modal, and session
//! completion actions (UI-DQ-001..004).

use crate::faults::{Phase, Relay, Selector};
use crate::support::helpers::leave_autofocused_composer;
use crate::support::{Fixture, FixtureOptions, Foreground, Keyboard, cases, helpers, providers};
use antislop::lean::daemon::{ConversationRequest, Request};
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};
use uuid::Uuid;

const ALT_UP: &[u8] = b"\x1b[1;3A";
const ALT_DOWN: &[u8] = b"\x1b[1;3B";
const ALT_R: &[u8] = b"\x1br";

cases! {
    ui_dq_001_supervised_approval_queue => (
        "UI-DQ-001",
        "supervised-approval-queue",
        supervised_approval_queue
    );
    ui_dq_001_enter_sends_draft_while_approval_waits => (
        "UI-DQ-001",
        "enter-sends-draft-while-approval-waits",
        enter_sends_draft_while_approval_waits
    );
    ui_dq_002_autonomous_vs_supervised_counts => (
        "UI-DQ-002",
        "autonomous-vs-supervised-counts",
        autonomous_vs_supervised_counts
    );
    ui_dq_003_interview_modal_isolation => (
        "UI-DQ-003",
        "interview-modal-isolation",
        interview_modal_isolation
    );
    ui_dq_004_completion_actions_retry_and_uncertain => (
        "UI-DQ-004",
        "completion-actions-retry-and-uncertain",
        completion_actions_retry_and_uncertain
    );
}

fn wait_durable(
    what: &str,
    fixture: &Fixture,
    tui: &mut Foreground,
    done: impl Fn(&Fixture) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while !done(fixture) {
        tui.pump_for(Duration::from_millis(100));
        assert!(
            Instant::now() < deadline,
            "{what}; screen:\n{}",
            tui.display.text()
        );
    }
}

fn wait_file_nonempty(path: &Path, tui: &mut Foreground) -> String {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if let Ok(contents) = std::fs::read_to_string(path)
            && !contents.trim().is_empty()
        {
            return contents;
        }
        tui.pump_for(Duration::from_millis(100));
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {}; screen:\n{}",
            path.display(),
            tui.display.text()
        );
    }
}

fn approval_mode(fixture: &Fixture) -> Option<String> {
    let db = fixture.db();
    match db.query_row(
        "SELECT mode FROM approval_modes WHERE conversation_id=?1",
        [&fixture.conversation],
        |row| row.get(0),
    ) {
        Ok(mode) => Some(mode),
        Err(rusqlite::Error::QueryReturnedNoRows) => None,
        Err(error) => panic!("query approval_modes: {error}"),
    }
}

fn messages_containing(fixture: &Fixture, needle: &str) -> usize {
    let db = fixture.db();
    let content = antislop::lean::content::Content::new(&fixture.state.join("core.db"));
    let mut stmt = db
        .prepare("SELECT text FROM messages WHERE conversation_id=?1 AND author='user'")
        .unwrap();
    stmt.query_map([&fixture.conversation], |row| content.sql_text(row, 0))
        .unwrap()
        .map(Result::unwrap)
        .filter(|text| text.contains(needle))
        .count()
}

fn live_approval_fixture() -> Fixture {
    // The fixture shows a Codex dialog, so the orchestrator has to be Codex.
    let example = include_str!("../../examples/antislop.toml");
    let config = example.replace("provider = \"agy\"", "provider = \"codex\"");
    assert_ne!(config, example, "the example profile no longer names agy");
    Fixture::with_options(
        FixtureOptions {
            custom_config_toml: Some(config),
            ..FixtureOptions::default()
        },
        |root, _| {
            providers::install_approval_provider(root);
        },
        |_, _| {},
    )
}

/// Trigger the orchestrator turn via the daemon client so approval-codex emits
/// its live CLI approval dialog, and wait for it at the queue head.
fn raise_live_approval(fixture: &mut Fixture, tui: &mut Foreground) {
    fixture
        .client()
        .call(&Request::Conversation(ConversationRequest::Send {
            conversation: fixture.conversation.clone(),
            text: "trigger live approval".into(),
            to: None,
            operation_id: Some(Uuid::new_v4().to_string()),
            images: Vec::new(),
        }))
        .unwrap();
    tui.wait_text("Yes, proceed");
    tui.wait_text("1 of 1");
    tui.wait_text("No, and tell Codex");
}

fn enter_sends_draft_while_approval_waits() {
    let mut fixture = live_approval_fixture();
    let keys_log = fixture.state.parent().unwrap().join("approval-keys.log");
    let mut relay = Relay::install(&fixture.state);
    let mut tui = fixture.foreground(140, 40, Keyboard::Enhanced);
    leave_autofocused_composer(&mut tui);
    tui.wait_text("i type");
    let _client = relay.wait_clients(1).remove(0);
    raise_live_approval(&mut fixture, &mut tui);
    helpers::escape(&mut tui);
    tui.key(b"i");

    let draft = "written while an approval waits";
    tui.paste(draft);
    tui.wait_text(draft);
    tui.wait_text("enter send");
    let before_send = relay.mark();
    tui.key(b"\r");
    wait_durable("the draft was not sent", &fixture, &mut tui, |fixture| {
        messages_containing(fixture, draft) == 1
    });
    tui.wait_text("enter confirm");
    tui.pump_for(Duration::from_millis(300));
    assert!(
        !relay.snapshot()[before_send..]
            .iter()
            .any(|obs| obs.phase == Phase::Request && obs.op == "answer_approval"),
        "Enter with a draft answered the approval"
    );
    assert!(tui.display.find("Yes, proceed").is_some());
    assert_eq!(messages_containing(&fixture, draft), 1);

    let before_answer = relay.mark();
    tui.key(b"\r");
    relay.wait_from(before_answer, "accepted answer_approval", |obs| {
        obs.phase == Phase::Upstream && obs.op == "answer_approval"
    });
    wait_file_nonempty(&keys_log, &mut tui);
    helpers::gone(&mut tui, "Yes, proceed");

    tui.key(helpers::ESC);
    tui.key(helpers::QUIT);
    tui.assert_restored();
    drop(tui);
    relay.stop();
    fixture.stop();
}

// ---------------------------------------------------------------------------
// UI-DQ-001: Supervised approval queue, draft protection, two-step click
// guard, and failed submit retaining queue head + draft.

fn supervised_approval_queue() {
    let mut fixture = live_approval_fixture();
    let root = fixture.state.parent().unwrap().to_path_buf();
    let keys_log = root.join("approval-keys.log");

    let mut relay = Relay::install(&fixture.state);
    let mut tui = fixture.foreground(140, 40, Keyboard::Enhanced);
    leave_autofocused_composer(&mut tui);
    tui.wait_text("i type");
    tui.assert_active();
    let _client = relay.wait_clients(1).remove(0);

    // Focus the composer and write a non-empty Unicode draft BEFORE the live
    // CLI approval dialog arrives.
    tui.key(b"i");
    tui.wait_text("enter send");
    let draft = "Fix \u{1f469}\u{200d}\u{1f4bb} caf\u{65}\u{301}";
    tui.paste(draft);
    tui.wait_text(draft);

    // Raise the live approval while the user's draft is open.
    raise_live_approval(&mut fixture, &mut tui);

    // Re-focus the composer if the arriving prompt focused the decision head,
    // and verify the non-empty draft is still intact.
    helpers::escape(&mut tui);
    tui.key(b"i");
    tui.wait_text(draft);

    // With a non-empty composer draft, ↑/↓/1/2 must operate on the composer
    // draft and NEVER answer the queued approval.
    let before_keys = relay.mark();
    tui.key(helpers::UP);
    tui.key(helpers::DOWN);
    tui.key(b"1");
    tui.key(b"2");
    let updated_draft = format!("{draft}12");
    tui.wait_text(&updated_draft);
    tui.pump_for(Duration::from_millis(300));
    assert!(
        !relay.snapshot()[before_keys..]
            .iter()
            .any(|obs| obs.phase == Phase::Request && obs.op == "answer_approval"),
        "draft-protected keys unexpectedly answered the approval"
    );
    assert!(
        tui.display.find("Yes, proceed").is_some(),
        "approval head disappeared after draft-protected keys"
    );

    // Two-step click guard: clicking an unhighlighted option ONCE only
    // highlights it and does NOT submit an answer_approval request.
    let (deny_x, deny_y) = tui.wait_text("No, and tell Codex");
    let before_first_click = relay.mark();
    tui.click(deny_x, deny_y);
    tui.wait_text("1 of 1 · No, and tell Codex");
    tui.pump_for(Duration::from_millis(300));
    assert!(
        !relay.snapshot()[before_first_click..]
            .iter()
            .any(|obs| obs.phase == Phase::Request && obs.op == "answer_approval"),
        "first click on an unhighlighted approval option must only highlight it"
    );

    // Arm a one-shot refusal on answer_approval, then click the now-highlighted
    // option row a SECOND time: the submit fails, retaining both the queue head
    // and the composer draft while surfacing the raw refusal error.
    let refusal = "simulated approval refusal";
    relay.refuse_next(
        Selector {
            op: Some("answer_approval".into()),
            client: None,
        },
        refusal,
    );
    let before_refused_click = relay.mark();
    tui.click(deny_x, deny_y);
    relay.wait_from(before_refused_click, "refused answer_approval", |obs| {
        obs.phase == Phase::Refused && obs.op == "answer_approval"
    });
    tui.wait_text(refusal);
    assert!(
        tui.display.find("1 of 1").is_some(),
        "failed submit must retain the approval at queue head"
    );
    tui.wait_text(&updated_draft);

    // Now click the highlighted option row again without a refusal: the answer
    // reaches the real daemon and answers the underlying approval-codex PTY,
    // clearing the queue head while keeping the composer draft intact.
    let before_ok_click = relay.mark();
    tui.click(deny_x, deny_y);
    relay.wait_from(before_ok_click, "accepted answer_approval", |obs| {
        obs.phase == Phase::Upstream && obs.op == "answer_approval"
    });
    let answered = wait_file_nonempty(&keys_log, &mut tui);
    assert!(
        !answered.is_empty(),
        "approval-codex did not record the answered key"
    );
    helpers::gone(&mut tui, "Yes, proceed");
    tui.wait_text(&updated_draft);

    tui.key(helpers::QUIT);
    tui.assert_restored();
    drop(tui);
    relay.stop();
    fixture.stop();
}

// ---------------------------------------------------------------------------
// UI-DQ-002: Autonomous vs supervised approvals: header `N decision(s) waiting`
// vs dock `1 of M` when orchestrator holds an approval alongside user approvals.

fn autonomous_vs_supervised_counts() {
    let mut fixture = Fixture::new(|store, conversation| {
        store
            .append_event(
                conversation,
                None,
                None,
                "approval_requested",
                &json!({
                    "request": "orch-held-approval",
                    "role": "worker:dq-orch",
                    "provider": "codex",
                    "decider": "orchestrator",
                    "summary": "Orchestrator-held approval fixture",
                    "options": [
                        {"id": "allow", "label": "Allow", "decision": "allow_once"},
                        {"id": "deny", "label": "Deny", "decision": "deny"}
                    ]
                }),
            )
            .unwrap();
        store
            .append_event(
                conversation,
                None,
                None,
                "approval_requested",
                &json!({
                    "request": "user-visible-approval",
                    "role": "worker:dq-user",
                    "provider": "codex",
                    "decider": "user",
                    "summary": "User-facing approval fixture",
                    "options": [
                        {"id": "allow", "label": "Allow", "decision": "allow_once"},
                        {"id": "deny", "label": "Deny", "decision": "deny"}
                    ]
                }),
            )
            .unwrap();
    });
    let mut tui = fixture.foreground(140, 40, Keyboard::Enhanced);
    tui.wait_text("User-facing approval fixture");
    tui.assert_active();

    // Header counts ALL waiting decisions (orchestrator-held + user-facing = 2),
    // while the dock counts only user-drawable items (1 of 1).
    tui.wait_text("2 decision(s) waiting");
    tui.wait_text("1 of 1");
    assert!(
        tui.display
            .find("Orchestrator-held approval fixture")
            .is_none(),
        "orchestrator-held approval must not appear as a user dock row"
    );

    // Switch approval mode to Autonomous via Command Palette (`:`).
    helpers::escape(&mut tui);
    tui.key(b":");
    tui.wait_text("Actions");
    tui.key(b"orchestrator decides");
    tui.wait_text("Approvals: the orchestrator decides, you can overrule");
    tui.key(helpers::ENTER);
    wait_durable(
        "approval mode switched to autonomous",
        &fixture,
        &mut tui,
        |fixture| approval_mode(fixture).as_deref() == Some("autonomous"),
    );

    // Automatic is also available for concurrent execution.
    tui.key(b":");
    tui.wait_text("Actions");
    tui.key(b"automatic one-time");
    tui.wait_text("Approvals: automatic one-time permissions");
    tui.key(helpers::ENTER);
    wait_durable(
        "approval mode switched to automatic",
        &fixture,
        &mut tui,
        |fixture| approval_mode(fixture).as_deref() == Some("automatic"),
    );

    // Switch approval mode back to Supervised via Command Palette (`:`).
    tui.key(b":");
    tui.wait_text("Actions");
    tui.key(b"you decide");
    tui.wait_text("Approvals: you decide what agents may do");
    tui.key(helpers::ENTER);
    wait_durable(
        "approval mode switched back to supervised",
        &fixture,
        &mut tui,
        |fixture| approval_mode(fixture).as_deref() == Some("supervised"),
    );

    // Header and dock counts remain consistent after mode toggles.
    tui.wait_text("2 decision(s) waiting");
    tui.wait_text("1 of 1");

    helpers::quit(tui, &mut fixture);
}

// ---------------------------------------------------------------------------
// UI-DQ-003: Interview modal: unfocused wheel scroll, empty custom-answer
// rejection, independent custom answer draft vs dock draft, and
// `o` / `:` passthrough.

fn interview_modal_isolation() {
    let long_scope: String = (1..=40)
        .map(|n| format!("Scope detail line {n:02} of the interview confirmation."))
        .collect::<Vec<_>>()
        .join("\n");
    let question = json!({
        "id": "dq-interview-1",
        "context": "Review the scope summary above.",
        "question": "Confirm scope direction?",
        "options": [
            {"label": "Proceed as scoped"},
            {"label": "Narrow scope"}
        ]
    });
    let mut fixture = Fixture::new(|store, conversation| {
        store
            .append_event(
                conversation,
                None,
                None,
                "user_decision_requested",
                &question,
            )
            .unwrap();
        store
            .append_event(
                conversation,
                None,
                None,
                "scope_confirmation_requested",
                &json!({
                    "question": question,
                    "title": "Scope Confirmation",
                    "summary": long_scope,
                    "upto_message": 0
                }),
            )
            .unwrap();
    });
    let mut tui = fixture.foreground(140, 40, Keyboard::Enhanced);
    tui.wait_text("Scope detail line 01");
    tui.wait_text("PgUp/PgDn / Mouse wheel");
    tui.assert_active();

    // Dismiss initial prompt focus so the scope confirmation stays visible as
    // an unfocused preview in the dock.
    helpers::escape(&mut tui);
    tui.wait_text("i type");

    // Unfocused mouse wheel scroll DOWN over the scope preview scrolls down
    // through the scope detail lines without stealing keyboard focus.
    let (scope_x, scope_y) = tui.wait_text("Scope detail line 01");
    for _ in 0..8 {
        tui.mouse(65, scope_x, scope_y, true);
    }
    tui.wait_for("unfocused wheel scrolled scope preview", |display| {
        display.find("Scope detail line 01").is_none()
            && display.find("Scope detail line").is_some()
    });
    // Still unfocused: dock still offers `i type`.
    tui.wait_text("i type");

    // Enter a Direction Dock draft and leave the composer so we can verify
    // custom interview draft isolation.
    tui.key(b"i");
    tui.wait_text("enter send");
    tui.key(b"dock draft isolated");
    tui.wait_text("dock draft isolated");
    helpers::escape(&mut tui);

    // Open the interview modal via `I`.
    tui.key(b"I");
    tui.wait_text("Tab choices");

    // Select "Other / own answer…" (option index 2) and press Enter while empty:
    // must reject with "Enter your answer first." and stay open.
    tui.key(helpers::DOWN);
    tui.key(helpers::DOWN);
    tui.key(helpers::ENTER);
    tui.wait_text("Enter your answer first.");

    // Type a custom answer draft in the interview form.
    tui.key(b"custom interview reply");
    tui.wait_text("custom interview reply");

    // The own-answer row is a text field: command keys are part of the answer.
    tui.key(b":o");
    tui.wait_text("custom interview reply:o");
    assert!(tui.display.find("Actions").is_none());
    assert!(tui.display.find("switch conversation").is_none());
    tui.key(b"\x7f\x7f");
    helpers::gone(&mut tui, "custom interview reply:o");

    // From an option row `:` passes through to the Command Palette, and Esc
    // returns with the custom draft intact.
    tui.key(helpers::UP);
    tui.key(b":");
    tui.wait_text("Actions");
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "Actions");
    tui.wait_text("custom interview reply");

    // `o` passes through to the Conversations picker the same way.
    tui.key(b"o");
    tui.wait_text("switch conversation");
    helpers::escape(&mut tui);
    helpers::gone(&mut tui, "switch conversation");
    tui.wait_text("custom interview reply");
    tui.key(helpers::DOWN);

    // Esc hides the interview form; focusing the composer shows the independent
    // Direction Dock draft untouched.
    helpers::escape(&mut tui);
    tui.key(b"i");
    tui.wait_text("dock draft isolated");
    helpers::escape(&mut tui);

    // Reopen interview form via `I`: custom answer draft is restored; Enter
    // submits it durably.
    tui.key(b"I");
    tui.wait_text("custom interview reply");
    tui.key(helpers::ENTER);
    wait_durable(
        "custom interview answer persisted in durable messages",
        &fixture,
        &mut tui,
        |fixture| messages_containing(fixture, "custom interview reply") == 1,
    );

    helpers::quit(tui, &mut fixture);
}

// ---------------------------------------------------------------------------
// UI-DQ-004: Completion actions: Alt+R + Enter two-step retry arming,
// scrollable raw error output, and `delivery uncertain` lock via faults::Relay
// until history replay confirms state.

fn completion_actions_retry_and_uncertain() {
    let mut fixture = Fixture::new(|store, conversation| {
        store
            .append_event(
                conversation,
                None,
                None,
                "session_completed",
                &json!({
                    "branch": "feat/dq-complete",
                    "summary": "All tasks finished cleanly.",
                    "cleanup_complete": true
                }),
            )
            .unwrap();
    });
    let mut relay = Relay::install(&fixture.state);
    let mut tui = fixture.foreground(140, 30, Keyboard::Enhanced);
    tui.wait_text("Continue work");
    tui.assert_active();
    let _client = relay.wait_clients(1).remove(0);

    // Focus the dock composer (with an empty draft) so the completion queue
    // head owns Enter and Alt+R.
    tui.key(b"i");
    tui.wait_text("enter confirm");

    // Arm a refusal on `session_action` with a multi-line raw error long enough
    // to require scrolling inside the diagnostic pane.
    let long_error: String = (1..=16)
        .map(|n| format!("RAW-ERR-LINE-{n:02}: synthetic daemon rejection detail"))
        .collect::<Vec<_>>()
        .join("\n");
    relay.refuse_next(
        Selector {
            op: Some("session_action".into()),
            client: None,
        },
        &long_error,
    );
    let before_refuse = relay.mark();
    tui.key(helpers::ENTER);
    relay.wait_from(before_refuse, "refused session_action", |obs| {
        obs.phase == Phase::Refused && obs.op == "session_action"
    });

    // Dock enters two-step retry state with raw error visible.
    tui.wait_text("Alt+R then Enter to retry");
    tui.wait_text("RAW-ERR-LINE-01");

    // Plain Enter must NOT retry before Alt+R arming.
    let before_unarmed = relay.mark();
    tui.key(helpers::ENTER);
    tui.pump_for(Duration::from_millis(400));
    assert!(
        !relay.snapshot()[before_unarmed..]
            .iter()
            .any(|obs| obs.phase == Phase::Request && obs.op == "session_action"),
        "plain Enter retried a failed completion action before Alt+R arming"
    );

    // Scroll the raw error output with Alt+Down and back up with Alt+Up.
    for _ in 0..8 {
        tui.key(ALT_DOWN);
    }
    tui.wait_for("Alt+Down scrolled raw error diagnostic", |display| {
        display.find("RAW-ERR-LINE-01").is_none() && display.find("RAW-ERR-LINE-").is_some()
    });
    for _ in 0..8 {
        tui.key(ALT_UP);
    }
    tui.wait_text("RAW-ERR-LINE-01");

    // Arm retry with Alt+R, then drop the next `session_action` reply after
    // upstream commits AND hold the next `events` poll so we can observe the
    // `delivery uncertain` lock deterministically before history replay
    // confirms the committed outcome.
    tui.key(ALT_R);
    tui.wait_text("Enter to retry");
    relay.drop_next(Selector {
        op: Some("session_action".into()),
        client: None,
    });
    relay.hold_next(Selector {
        op: Some("events".into()),
        client: None,
    });
    let before_drop = relay.mark();
    tui.key(helpers::ENTER);
    relay.wait_from(before_drop, "dropped session_action reply", |obs| {
        obs.phase == Phase::Dropped && obs.op == "session_action"
    });

    // Delivery uncertainty locks further submission until history replay
    // confirms the committed outcome.
    tui.wait_text("delivery uncertain");
    let before_locked_enter = relay.mark();
    tui.key(helpers::ENTER);
    tui.pump_for(Duration::from_millis(300));
    assert!(
        !relay.snapshot()[before_locked_enter..]
            .iter()
            .any(|obs| obs.phase == Phase::Request && obs.op == "session_action"),
        "Enter submitted a duplicate session_action while delivery uncertain"
    );

    // Release the held events poll: history replay confirms the committed
    // ContinueWork message and clears the delivery-uncertain lock.
    relay.release();
    helpers::gone(&mut tui, "delivery uncertain");

    tui.key(helpers::QUIT);
    tui.assert_restored();
    drop(tui);
    relay.stop();
    fixture.stop();
}
