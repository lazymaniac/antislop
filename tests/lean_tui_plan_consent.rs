mod common;
mod support;

use antislop::{
    config::Config,
    lean::{
        Core,
        daemon::{Client, ControlRequest, HistoryRequest, Request},
        tui::{
            App, Focus, NavigationFocus, PlanAction, Screen, Update, UpdateReceiver, WorkbenchTab,
            palette::Command, planview::BottomButton,
        },
    },
};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{Terminal, backend::TestBackend};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::{Command as ProcessCommand, Stdio},
    thread,
    time::{Duration, Instant},
};

struct Daemon {
    child: common::ChildGuard,
    client: Client,
}

impl Daemon {
    fn start(project: &Path, config: &Path, state: &Path, registry: &Path) -> Self {
        antislop::lean::daemon::private_directory(state).unwrap();
        let mut child = ProcessCommand::new(env!("CARGO_BIN_EXE_antislop"))
            .args(["__core"])
            .arg(project)
            .arg(config)
            .arg(state)
            .env("ANTISLOP_CONFIG_DIR", registry)
            .env("ANTISLOP_STATE_ROOT", state.join("runtime"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .map(common::ChildGuard::new)
            .unwrap();
        let client = Client::at(state);
        let deadline = Instant::now() + Duration::from_secs(120);
        while Instant::now() < deadline {
            if client
                .call(&Request::Control(ControlRequest::Identity))
                .is_ok()
            {
                return Self { child, client };
            }
            if let Some(status) = child.try_wait().unwrap() {
                panic!("fixture daemon exited during startup: {status}");
            }
            thread::sleep(Duration::from_millis(25));
        }
        let _ = child.kill();
        let _ = child.wait();
        panic!("fixture daemon did not become ready within 120 seconds");
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        common::stop_daemon(&self.client);
        self.child.stop();
    }
}

struct RunDir(common::TestDir);
impl RunDir {
    fn new() -> Self {
        Self(common::tempdir())
    }
    fn path(&self) -> &Path {
        self.0.path()
    }
}

#[test]
fn plan_review_acceptance_is_tokened_and_keeps_tui_state_correlated() {
    let run = RunDir::new();
    let project = run.path().join("project");
    let state = run.path().join("state");
    let registry = run.path().join("config-registry");
    std::fs::create_dir_all(&project).unwrap();
    git(&project, &["init", "--quiet", "--initial-branch=main"]);
    git(
        &project,
        &[
            "-c",
            "user.name=Antislop Test",
            "-c",
            "user.email=antislop-test@example.invalid",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "initialize test project",
        ],
    );
    let codex = fake_cli(run.path(), "codex");
    let agy = fake_cli(run.path(), "agy");
    let config_text = common::fixture_config_toml(&codex, Some(&agy));
    let config = run.path().join("antislop.toml");
    std::fs::write(&config, config_text).unwrap();
    let core = Core::open(
        &state,
        Config::from_toml(&std::fs::read_to_string(&config).unwrap()).unwrap(),
    )
    .unwrap();
    let conversation = support::fixture_conversation(&core, &project).unwrap();
    let rejection_conversation = support::fixture_conversation(&core, &project).unwrap();
    let conversation_id = conversation.id.clone();
    let rejection_id = rejection_conversation.id.clone();
    drop(core);

    let daemon = Daemon::start(&project, &config, &state, &registry);
    support::continue_held_session(&daemon.client, &conversation_id);
    support::continue_held_session(&daemon.client, &rejection_id);
    let (mut app, updates) = App::test_app_with_client(daemon.client.clone());
    app.project = project.to_string_lossy().into_owned();
    app.conversation = conversation_id.clone();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.navigation.screen = Screen::Graph;

    let mut dialog_path = codex.as_os_str().to_owned();
    dialog_path.push(".dialog.turn");
    let mut key_path = codex.as_os_str().to_owned();
    key_path.push(".keys");
    std::fs::write(
        &dialog_path,
        include_str!("fixtures/approvals/codex/command.txt"),
    )
    .unwrap();

    app.input = antislop::lean::tui::InputBuffer::with_text("Review storage and the TUI");
    app.key(key(KeyCode::Enter));
    wait_until("fake CLI approval was not requested", || {
        events(&daemon.client, &conversation_id)
            .iter()
            .any(|event| event["kind"] == "approval_requested")
    });
    pump_until_plan(&mut app, &updates, &conversation_id, |app| {
        !app.view.approvals.is_empty()
    });
    let approval_request = events(&daemon.client, &conversation_id)
        .into_iter()
        .find(|event| event["kind"] == "approval_requested")
        .unwrap()["payload"]["request"]
        .as_str()
        .unwrap()
        .to_owned();
    // The dock's head is the approval itself: no key opens a surface to show
    // it, and the options the CLI offered are already on screen. Sending the
    // chat moved the user into this session's workbench content, whose Enter
    // belongs to that pane, so these answers are given on the chat surface,
    // where the dock and the keys that confirm it are.
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    let head = draw(&mut app);
    assert!(head.contains("Yes, proceed"), "{head}");
    assert!(head.contains("don't ask again"), "{head}");
    let raised = app.view.approvals[0].options[0].0.clone();

    // An answer that does not land must not cost the user the decision. Post
    // it to a second daemon that never asked: its refusal is the daemon's own
    // words, so the dock has to paint those and keep the head, the CLI dialog
    // stays unanswered, and a reply typed meanwhile stays in the composer.
    let stray_project = run.path().join("other-project");
    let stray_state = run.path().join("stray-state");
    let stray_registry = run.path().join("stray-registry");
    std::fs::create_dir_all(&stray_project).unwrap();
    git(
        &stray_project,
        &["init", "--quiet", "--initial-branch=main"],
    );
    git(
        &stray_project,
        &[
            "-c",
            "user.name=Antislop Test",
            "-c",
            "user.email=antislop-test@example.invalid",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "initialize test project",
        ],
    );
    let stray = Daemon::start(&stray_project, &config, &stray_state, &stray_registry);
    let refusal = stray
        .client
        .call(&Request::Conversation(
            antislop::lean::daemon::ConversationRequest::AnswerApproval {
                conversation: conversation_id.clone(),
                operation_id: None,
                request: approval_request.clone(),
                choice: raised.clone(),
            },
        ))
        .expect_err("a daemon that never asked must refuse this approval")
        .to_string();
    // The same answer, now through the dock, on the chat surface: that is the
    // surface carrying a decision the user has not answered, and the words the
    // daemon answered with are the words it has to show. Sending the chat
    // opened this session's workbench, where the decision is only a headline,
    // so leave it first.
    app.input.insert_str("wait, keep the rollback note");
    app.client = stray.client.clone();
    app.details = None;
    app.navigation.screen = Screen::Graph;
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.key(key(KeyCode::Esc));
    app.key(key(KeyCode::Enter));
    app.set_focus(Focus::Chat);
    let painted = refusal.split(' ').take(2).collect::<Vec<_>>().join(" ");
    let refused_deadline = Instant::now() + Duration::from_secs(120);
    let failed = loop {
        let screen = draw_sized(&mut app, 160, 50);
        if screen.contains(&painted) {
            break screen;
        }
        assert!(
            Instant::now() < refused_deadline,
            "the refused answer never painted the daemon's own words ({refusal:?})\n{screen}"
        );
        if let Ok(update) = updates.recv_timeout(Duration::from_millis(50)) {
            app.apply_update(update);
        }
    };
    assert!(
        !failed.contains("plan accepted"),
        "a refused answer must not read as a settled one:\n{failed}"
    );
    assert_eq!(
        app.view
            .approvals
            .iter()
            .map(|approval| approval.request.as_str())
            .collect::<Vec<_>>(),
        [approval_request.as_str()],
        "the refusal took the decision out of the queue it still waits in"
    );
    assert!(
        !PathBuf::from(&key_path).exists(),
        "the refusal reached the CLI dialog it was refused for"
    );
    assert_eq!(
        app.input.text, "wait, keep the rollback note",
        "the refused answer sent the reply typed in the composer"
    );
    // An unsent reply belongs to the conversation, and so does the reason the
    app.open(rejection_id.clone());
    assert_eq!(app.input.text, "");
    app.open(conversation_id.clone());
    assert_eq!(app.input.text, "wait, keep the rollback note");
    assert_eq!(app.navigation.background_focus, Focus::Chat);
    app.apply_update(Update::Events {
        conversation: app.conversation_key(&conversation_id),
        generation: app.generation,
        events: events(&daemon.client, &conversation_id),
        idle: false,
        observer: false,
    });
    assert!(
        draw(&mut app).contains(&painted),
        "the head this conversation came back to lost the reason the last answer failed"
    );

    app.client = daemon.client.clone();
    app.open(conversation_id.clone());
    pump_until_plan(&mut app, &updates, &conversation_id, |app| {
        app.view
            .approvals
            .iter()
            .any(|approval| approval.request == approval_request)
    });
    assert!(
        !draw(&mut app).contains(&painted),
        "one daemon's refusal was painted on another daemon's decision"
    );

    // Enter again posts the choice the dock raised, and the daemon that asked
    // takes it: the event it records names that choice and who answered.
    app.details = None;
    app.navigation.screen = Screen::Graph;
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.key(key(KeyCode::Esc));
    app.key(key(KeyCode::Enter));
    wait_until("the retried answer did not resolve the approval", || {
        events(&daemon.client, &conversation_id)
            .iter()
            .any(|event| {
                event["kind"] == "approval_resolved"
                    && event["payload"]["request"] == approval_request
            })
    });
    let resolved = events(&daemon.client, &conversation_id)
        .into_iter()
        .find(|event| event["kind"] == "approval_resolved")
        .unwrap();
    assert_eq!(resolved["payload"]["request"], approval_request);
    assert_eq!(
        resolved["payload"]["choice"], raised,
        "the retry answered something other than the choice the dock raised"
    );
    assert_eq!(resolved["payload"]["by"], "user");
    wait_until("the retried answer did not reach the CLI dialog", || {
        std::fs::read(&key_path).is_ok_and(|keys| keys == b"y")
    });
    assert_eq!(
        app.input.text, "wait, keep the rollback note",
        "confirming a decision must not swallow the drafted reply"
    );
    app.input.clear();
    std::fs::remove_file(&dialog_path).unwrap();
    pump_until_plan(&mut app, &updates, &conversation_id, |app| {
        app.view.plan_proposed() && app.view.plan_revision_token.is_some()
    });
    let original_plan = app.view.plan.clone().unwrap();
    let original_token = app.view.plan_revision_token.clone().unwrap();
    assert_eq!(latest_statuses(&state, &conversation_id), vec!["proposed"]);
    assert!(
        events(&daemon.client, &conversation_id)
            .iter()
            .any(|event| event["kind"] == "plan_proposed"
                && event["payload"]["review"]["approved"] == true),
        "only an independently reviewed proposal is eligible for this flow"
    );

    app.key(key(KeyCode::Esc));
    app.key(KeyEvent::from(KeyCode::Char('p')));
    assert!(app.plan_view.is_some());
    draw(&mut app);
    let action = app
        .plan_view
        .as_mut()
        .unwrap()
        .key(key(KeyCode::Char('W')), &app.view);
    assert_eq!(action, PlanAction::CommentWholePlan);
    app.handle_plan_action(action);
    assert_eq!(
        app.editor.as_ref().unwrap().target,
        format!("plan:{original_plan}")
    );
    app.editor.as_mut().unwrap().input =
        antislop::lean::tui::InputBuffer::with_text("Clarify the acceptance evidence");
    assert_eq!(
        app.editor.as_ref().unwrap().input.text,
        "Clarify the acceptance evidence"
    );
    assert!(draw(&mut app).contains("Clarify the acceptance evidence"));

    // Keep an unsent comment draft across a conversation switch and restore it.
    let comment_draft = app.editor.take().unwrap();
    app.save_comment_draft(&comment_draft.target, comment_draft.input);
    assert!(
        app.comment_drafts
            .values()
            .any(|text| text == "Clarify the acceptance evidence")
    );
    app.open("other-session".into());
    assert_eq!(app.input.text, "");
    app.open(conversation_id.clone());
    assert_eq!(app.conversation, conversation_id);
    pump_until_plan(&mut app, &updates, &conversation_id, |app| {
        app.view.plan.as_deref() == Some(original_plan.as_str())
    });
    app.key(KeyEvent::from(KeyCode::Char('p')));
    let action = app
        .plan_view
        .as_mut()
        .unwrap()
        .key(key(KeyCode::Char('W')), &app.view);
    app.handle_plan_action(action);
    assert_eq!(
        app.editor.as_ref().unwrap().input.text,
        "Clarify the acceptance evidence"
    );
    app.submit_comment();
    pump_until_plan(&mut app, &updates, &conversation_id, |app| {
        !app.sending_comment && !app.view.draft_plan_comments().is_empty()
    });
    assert_eq!(latest_statuses(&state, &conversation_id), vec!["proposed"]);

    // The plan view must hold the draft until Review is submitted. Acceptance
    // through its keyboard action is blocked locally while the comment is open.
    app.key(key(KeyCode::Char('a')));
    assert!(app.view.plan_proposed());
    assert!(
        latest_statuses(&state, &conversation_id)
            .iter()
            .all(|s| s == "proposed")
    );
    app.key(key(KeyCode::Char('V')));
    pump_until_plan(&mut app, &updates, &conversation_id, |app| {
        app.view.plan.as_deref() != Some(original_plan.as_str())
            && app.view.plan_proposed()
            && app.view.plan_revision_token.as_deref() != Some(original_token.as_str())
    });
    let revised_plan = app.view.plan.clone().unwrap();
    let revised_token = app.view.plan_revision_token.clone().unwrap();
    assert_ne!(revised_plan, original_plan);
    assert_ne!(revised_token, original_token);
    let comment_events = events(&daemon.client, &conversation_id);
    assert!(comment_events.iter().any(|event| {
        event["kind"] == "comment"
            && event["payload"]["target"] == format!("plan:{original_plan}")
            && event["payload"]["text"] == "Clarify the acceptance evidence"
    }));
    assert!(
        comment_events
            .iter()
            .any(|event| event["kind"] == "plan_proposed"
                && event["payload"]["plan"] == revised_plan
                && event["payload"]["review"]["approved"] == true),
        "the changed version must have its own independent review"
    );

    // The stale-token request is rejected by the real daemon handler and must
    // leave the newer proposal unaccepted.
    let stale = daemon.client.call(&Request::Conversation(
        antislop::lean::daemon::ConversationRequest::Resume {
            conversation: conversation_id.clone(),
            operation_id: Some(uuid::Uuid::new_v4().to_string()),
            plan: revised_plan.clone(),
            revision_token: Some(original_token.clone()),
        },
    ));
    assert!(
        stale
            .as_ref()
            .is_err_and(|error| error.to_string().contains("stale")),
        "{stale:?}"
    );
    assert_eq!(app.view.plan.as_deref(), Some(revised_plan.as_str()));
    assert_eq!(
        app.view.plan_revision_token.as_deref(),
        Some(revised_token.as_str())
    );
    assert_eq!(latest_statuses(&state, &conversation_id), vec!["proposed"]);

    // Keyboard focus in the plan action bar is observable, and the valid key
    // goes through App::key -> daemon Resume with the latest token.
    for _ in 0..4 {
        if app.plan_view.as_ref().unwrap().button == BottomButton::Accept {
            break;
        }
        let plan_view = app.plan_view.as_mut().unwrap();
        plan_view.key(key(KeyCode::Tab), &app.view);
    }
    assert_eq!(app.plan_view.as_ref().unwrap().button, BottomButton::Accept);
    app.key(key(KeyCode::Enter));
    pump_until_plan(&mut app, &updates, &conversation_id, |app| {
        !app.view.plan_proposed() || app.notice.as_deref() == Some("plan accepted")
    });
    wait_until("plan was not accepted by the daemon", || {
        latest_statuses(&state, &conversation_id)
            .iter()
            .any(|status| status != "proposed")
    });
    assert!(
        events(&daemon.client, &conversation_id)
            .iter()
            .any(|event| event["kind"] == "workflow"
                && event["payload"]["phase"] == "implementation"),
        "successful TUI feedback must match a persisted Core activation"
    );
    wait_until("accepted plan did not settle", || {
        daemon_idle(&daemon.client, &conversation_id)
    });

    // Start a real TUI comment request, retain its authentic daemon response,
    // then deliver it only after opening a different real conversation.
    app.editor = Some(antislop::lean::tui::Editor {
        diff_anchor: None,
        target: format!("plan:{revised_plan}"),
        input: antislop::lean::tui::InputBuffer::with_text(
            "Late response must stay with the originating conversation",
        ),
    });
    app.submit_comment();
    let late_response = receive_comment_result(
        &mut app,
        &updates,
        &conversation_id,
        "Late response must stay with the originating conversation",
    );
    let generation_before_switch = app.generation;
    app.open(rejection_id.clone());
    assert_eq!(app.conversation, rejection_id);
    assert!(app.generation > generation_before_switch);
    app.editor = Some(antislop::lean::tui::Editor {
        diff_anchor: None,
        target: "session".into(),
        input: antislop::lean::tui::InputBuffer::with_text(
            "Current conversation note remains pending",
        ),
    });
    app.submit_comment();
    assert!(app.sending_comment);
    assert_eq!(
        app.pending_comment.as_ref().unwrap().input.text,
        "Current conversation note remains pending"
    );
    let active_notice = Some("active conversation remains untouched".to_owned());
    app.notice = active_notice.clone();
    app.apply_update(late_response);
    assert_eq!(app.conversation, rejection_id);
    assert_eq!(app.notice, active_notice);
    assert!(app.sending_comment);
    assert_eq!(
        app.pending_comment.as_ref().unwrap().input.text,
        "Current conversation note remains pending"
    );
    let active_response = receive_comment_result(
        &mut app,
        &updates,
        &rejection_id,
        "Current conversation note remains pending",
    );
    app.apply_update(active_response);
    assert!(!app.sending_comment);

    let (mut rejected, rejected_updates) = App::test_app_with_client(daemon.client.clone());
    rejected.project = project.to_string_lossy().into_owned();
    rejected.conversation = rejection_id.clone();
    rejected.set_focus(Focus::Chat);
    rejected.navigation.focus = NavigationFocus::Composer;
    rejected.navigation.screen = Screen::Graph;
    pump_until_plan(&mut rejected, &rejected_updates, &rejection_id, |app| {
        !app.view.approvals.is_empty()
    });
    // The same answer on the second conversation: the head is already on screen
    // with its options, and Enter on the chat surface posts the one it raises.
    let second_head = draw(&mut rejected);
    assert!(second_head.contains("Yes, proceed"), "{second_head}");
    let second_request = events(&daemon.client, &rejection_id)
        .into_iter()
        .find(|event| event["kind"] == "approval_requested")
        .unwrap()["payload"]["request"]
        .as_str()
        .unwrap()
        .to_owned();
    let second_raised = rejected.view.approvals[0].options[0].0.clone();
    rejected.key(key(KeyCode::Enter));
    wait_until("second CLI approval answer did not resolve", || {
        events(&daemon.client, &rejection_id)
            .iter()
            .any(|event| event["kind"] == "approval_resolved")
    });
    let second_resolved = events(&daemon.client, &rejection_id)
        .into_iter()
        .find(|event| event["kind"] == "approval_resolved")
        .unwrap();
    assert_eq!(second_resolved["payload"]["request"], second_request);
    assert_eq!(second_resolved["payload"]["choice"], second_raised);
    assert_eq!(second_resolved["payload"]["by"], "user");
    wait_until("second fake CLI did not receive its approval key", || {
        std::fs::read(&key_path).is_ok_and(|keys| keys == b"yy")
    });
    pump_until_plan(&mut rejected, &rejected_updates, &rejection_id, |app| {
        app.view.plan_proposed()
    });
    let rejected_plan = rejected.view.plan.clone().unwrap();
    assert!(
        rejected.view.plan_proposed(),
        "rejection proposal is no longer proposed: {:?}",
        latest_statuses(&state, &rejection_id)
    );
    rejected.key(key(KeyCode::Esc));
    rejected.key(KeyEvent::from(KeyCode::Char('p')));
    let action = rejected
        .plan_view
        .as_mut()
        .unwrap()
        .key(key(KeyCode::Char('x')), &rejected.view);
    assert_eq!(action, PlanAction::Reject);
    rejected.handle_plan_action(action);
    assert!(
        rejected
            .editor
            .as_ref()
            .unwrap()
            .target
            .starts_with("reject:")
    );
    rejected.editor.as_mut().unwrap().input =
        antislop::lean::tui::InputBuffer::with_text("The proposal omits required evidence");
    rejected.submit_comment();
    wait_until("TUI rejection did not reach the daemon", || {
        events(&daemon.client, &rejection_id)
            .iter()
            .any(|event| event["kind"] == "plan_rejected")
    });
    let rejected_event = events(&daemon.client, &rejection_id)
        .into_iter()
        .find(|event| event["kind"] == "plan_rejected")
        .unwrap();
    assert_eq!(rejected_event["payload"]["plan"], rejected_plan);
    assert_eq!(
        rejected_event["payload"]["reason"],
        "The proposal omits required evidence"
    );
    assert!(events(&daemon.client, &rejection_id).iter().all(|event| {
        event["kind"] != "workflow" || event["payload"]["phase"] != "implementation"
    }));

    assert!(run.path().starts_with(PathBuf::from(
        std::env::var_os("ANTISLOP_TEST_ROOT").unwrap()
    )));
}

/// The keys a queued decision may take belong to the chat surface alone. Every
/// other surface keeps its own Enter and its own digits — the workbench pane,
/// the graph, the plan review, its comment editor and the CLI's own terminal —
/// and a key that must not answer is checked twice: on the dock's own dispatch,
/// and on the wire the daemon records. Not in a widget label.
#[test]
fn a_queued_decision_takes_the_chat_keys_and_no_other_surface() {
    let run = RunDir::new();
    let project = run.path().join("project");
    let state = run.path().join("state");
    let registry = run.path().join("config-registry");
    std::fs::create_dir_all(&project).unwrap();
    git(&project, &["init", "--quiet", "--initial-branch=main"]);
    git(
        &project,
        &[
            "-c",
            "user.name=Antislop Test",
            "-c",
            "user.email=antislop-test@example.invalid",
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "initialize test project",
        ],
    );
    let codex = fake_cli(run.path(), "codex");
    let agy = fake_cli(run.path(), "agy");
    let config_text = common::fixture_config_toml(&codex, Some(&agy));
    let config = run.path().join("antislop.toml");
    std::fs::write(&config, config_text).unwrap();
    let core = Core::open(
        &state,
        Config::from_toml(&std::fs::read_to_string(&config).unwrap()).unwrap(),
    )
    .unwrap();
    let conversation_id = support::fixture_conversation(&core, &project)
        .unwrap()
        .id
        .clone();
    drop(core);
    let daemon = Daemon::start(&project, &config, &state, &registry);
    support::continue_held_session(&daemon.client, &conversation_id);
    let (mut app, updates) = App::test_app_with_client(daemon.client.clone());
    app.project = project.to_string_lossy().into_owned();
    app.conversation = conversation_id.clone();
    app.set_focus(Focus::Chat);
    app.navigation.focus = NavigationFocus::Composer;
    app.navigation.screen = Screen::Graph;
    let mut dialog_path = codex.as_os_str().to_owned();
    dialog_path.push(".dialog.turn");
    let mut key_path = codex.as_os_str().to_owned();
    key_path.push(".keys");
    std::fs::write(
        &dialog_path,
        include_str!("fixtures/approvals/codex/command.txt"),
    )
    .unwrap();

    let asked = |daemon: &Client| {
        events(daemon, &conversation_id)
            .iter()
            .any(|event| event["kind"] == "approval_requested")
    };
    let message = |daemon: &Client, text: &str| {
        events(daemon, &conversation_id).iter().any(|event| {
            event["kind"] == "message"
                && event["payload"]["text"]
                    .as_str()
                    .is_some_and(|body| body == text)
        })
    };

    app.input = antislop::lean::tui::InputBuffer::with_text("Review storage and the TUI");
    app.key(key(KeyCode::Enter));
    wait_until("fake CLI approval was not requested", || {
        asked(&daemon.client)
    });
    pump_until_plan(&mut app, &updates, &conversation_id, |app| {
        !app.view.approvals.is_empty()
    });
    let request = events(&daemon.client, &conversation_id)
        .into_iter()
        .find(|event| event["kind"] == "approval_requested")
        .unwrap()["payload"]["request"]
        .as_str()
        .unwrap()
        .to_owned();
    let raised = app.view.approvals[0].options[0].0.clone();
    // Only one thing counts as an answer here: this dialog settled by the user.
    // A dialog the CLI dropped on its own is not the dock answering, so the
    // "did not answer" checks below cannot trip on a daemon-side expiry.
    let answered = |daemon: &Client| {
        events(daemon, &conversation_id).iter().any(|event| {
            event["kind"] == "approval_resolved"
                && event["payload"]["request"] == request
                && event["payload"]["by"] == "user"
        })
    };
    // The fake CLI only proposes its plan once its turn is free, and the plan
    // review needs that proposal, so every key the chat surface keeps is tried
    // against this dialog and every surface with an Enter of its own against
    // the dialog the same CLI shows next.

    // Sending the chat opened this session's workbench. Reach the state where
    // its pane holds the keys the way the composer leaves it — the session
    // composer, then the Esc that hands the keys to the pane — because that is
    // the state where `background_focus` stays on chat while the pane names its
    // tabs with digits, which is what keeps a tab digit from reading as an
    // option of the head.
    assert_eq!(app.navigation.screen, Screen::Workbench);
    // Dismiss the autofocused pending decision so navigation shortcuts reach the workbench.
    app.key(key(KeyCode::Esc));
    app.key(key(KeyCode::Char('w')));
    app.key(key(KeyCode::Char('i')));
    assert_eq!(app.navigation.focus, NavigationFocus::Composer);
    assert_eq!(app.navigation.background_focus, Focus::Chat);
    app.key(key(KeyCode::Esc));
    assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchContent);
    assert_eq!(
        app.navigation.background_focus,
        Focus::Chat,
        "leaving the composer for the pane moved the background surface off chat"
    );
    app.key(key(KeyCode::Esc));
    let tab = app.navigation.presentation().tab;
    app.key(key(KeyCode::Char('2')));
    assert_eq!(
        app.navigation.background_focus,
        Focus::Chat,
        "the pane took the digit with the background surface off chat, where a \
         focus-blind rule would read it as an option"
    );
    assert_ne!(
        app.navigation.presentation().tab,
        tab,
        "the queued decision took a digit the workbench pane names its tab with"
    );
    assert_no_answer_for(&mut app, &updates, &request, "a workbench tab digit");
    app.key(key(KeyCode::Enter));
    assert_no_answer_for(&mut app, &updates, &request, "the workbench pane's Enter");
    assert!(!PathBuf::from(&key_path).exists());

    // The graph's Enter inspects a node rather than answering, and the card it
    // opens is the one it held selected: leaving the dialog queued is only half
    // of what that key does.
    on_graph_surface(&mut app);
    let stage = app.selected.clone();
    assert!(!stage.is_empty(), "no work card is selected to open");
    app.key(key(KeyCode::Enter));
    assert_eq!(
        app.navigation.screen,
        Screen::Workbench,
        "the graph's Enter did not open {stage}'s work card"
    );
    assert_eq!(
        app.details.as_ref().map(|details| details.key.as_str()),
        Some(stage.as_str()),
        "the graph's Enter opened a work card other than the selected one"
    );
    assert_no_answer_for(&mut app, &updates, &request, "the graph's Enter");

    // On the chat surface, Alt+Enter is still the newline its composer gives
    // it, however much the queue wants the plain Enter.
    on_chat_surface(&mut app);
    assert!(app.input.text.is_empty());
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::ALT));
    assert_eq!(
        app.input.text, "\n",
        "Alt+Enter confirmed the queued decision instead of breaking the line"
    );
    assert_no_answer_for(&mut app, &updates, &request, "Alt+Enter");
    app.input.clear();

    // A digit with a draft written is chat text. It also does not move the
    // option the dock has raised, which the answer at the end of this test
    // proves on the wire: had this digit raised the dialog's second option,
    // that choice is the one the daemon would have been told.
    on_chat_surface(&mut app);
    app.input = antislop::lean::tui::InputBuffer::with_text("keep this draft");
    app.key(key(KeyCode::Char('2')));
    assert_eq!(
        app.input.text, "keep this draft2",
        "the head took a digit the draft was still holding"
    );
    assert_no_answer_for(&mut app, &updates, &request, "a digit typed into a draft");
    // And it did not raise the option a confirm would post. The highlight is
    // the state a digit moves, and the dock's own raise mark is where that
    // record shows from outside the frontend crate.
    let painted = draw(&mut app);
    assert!(
        dock_raises(&painted, "Yes, proceed") && !dock_raises(&painted, "don't ask again"),
        "a digit typed into a draft moved the option the dock highlights:\n{painted}"
    );

    // The dock paints no body under an approval head, so the page keys stay
    // the transcript's, whether or not a draft is written.
    let scrolled = app.scroll;
    app.key(key(KeyCode::PageUp));
    assert_eq!(
        app.scroll,
        scrolled + 10,
        "the head paged a body the dock does not paint"
    );
    assert_no_answer_for(&mut app, &updates, &request, "PageUp with a draft written");
    app.input.clear();
    let scrolled = app.scroll;
    app.key(key(KeyCode::PageDown));
    assert_eq!(
        app.scroll,
        scrolled - 10,
        "the head paged a body the dock does not paint"
    );
    assert_no_answer_for(&mut app, &updates, &request, "PageDown");

    // A keyboard that tells Ctrl+Enter from Enter keeps both: the chord sends
    // the draft, and no rigor picker opens to intercept it.
    app.input = antislop::lean::tui::InputBuffer::with_text("send this on the chord");
    app.key(KeyEvent::new(KeyCode::Enter, KeyModifiers::CONTROL));
    assert!(
        app.picker.is_none(),
        "the send chord opened the rigor picker: {:?}",
        app.picker
    );
    assert_no_answer_for(&mut app, &updates, &request, "the send chord");
    // Let that send land, so the next key is not refused as a second send.
    pump_until_plan(&mut app, &updates, &conversation_id, |app| !app.sending);
    assert!(
        message(&daemon.client, "send this on the chord"),
        "the send chord did not put its draft on the wire"
    );

    // `M` opens the rigor picker even with a decision waiting.
    app.key(key(KeyCode::Esc));
    app.key(KeyEvent::new(KeyCode::Char('M'), KeyModifiers::NONE));
    assert!(app.picker.is_some(), "M stopped reaching the rigor picker");
    assert_no_answer_for(&mut app, &updates, &request, "the picker key");
    app.picker = None;

    // A terminal that cannot tell the two chords apart leaves the frontend on
    // the degraded rule — the same field `shell::enhanced_keyboard` sets from
    // its probe, whose question/answer rule is `shell::keyboard_enhancement`,
    // tested there over every asked/answered pair — and there, as everywhere,
    // a plain Enter with a draft written sends it. Back to that surface
    // first: each send opens this session's workbench, whose pane holds its own
    // keys.
    on_chat_surface(&mut app);
    app.enhanced_keyboard = false;
    app.input = antislop::lean::tui::InputBuffer::with_text("send this on the plain key");
    app.key(key(KeyCode::Enter));
    pump_until_plan(&mut app, &updates, &conversation_id, |app| !app.sending);
    assert!(
        message(&daemon.client, "send this on the plain key"),
        "a degraded Enter did not send the draft its composer was holding"
    );
    assert_no_answer_for(
        &mut app,
        &updates,
        &request,
        "a degraded Enter behind a draft",
    );

    // With nothing written, that same plain key is the queue's, and the daemon
    // records the choice the dock raised: that one choice, because no digit or
    // other key left this surface in between to move the highlight.
    on_chat_surface(&mut app);
    app.input.clear();
    let painted = draw(&mut app);
    assert!(
        dock_raises(&painted, "Yes, proceed") && !dock_raises(&painted, "don't ask again"),
        "the surface keys below the answer moved the option the dock highlights:\n{painted}"
    );
    app.key(key(KeyCode::Enter));
    wait_until("a degraded Enter did not answer the dialog", || {
        answered(&daemon.client)
    });
    let resolved = events(&daemon.client, &conversation_id)
        .into_iter()
        .find(|event| {
            event["kind"] == "approval_resolved" && event["payload"]["request"] == request
        })
        .unwrap();
    assert_eq!(resolved["payload"]["request"], request);
    assert_eq!(
        resolved["payload"]["choice"], raised,
        "a degraded Enter answered something other than the choice the dock raised"
    );
    assert_eq!(resolved["payload"]["by"], "user");
    wait_until("the answer did not reach the CLI dialog it was for", || {
        std::fs::read(&key_path).is_ok_and(|keys| keys == b"y")
    });

    // The turn that answer freed is the one that proposes the plan the review
    // reads, and the same CLI shows its next dialog on the way to it. That
    // second dialog is the decision the remaining surfaces must leave alone.
    pump_until_plan(&mut app, &updates, &conversation_id, |app| {
        app.view.plan_proposed()
            && app.view.approvals.len() == 1
            && app.view.approvals[0].request != request
    });
    let second = app.view.approvals[0].request.clone();
    let plan = app.view.plan.clone().unwrap();

    // The plan review owns its Enter: the key acts on the button the review
    // holds, so the comment editor it opens is the whole effect, and the
    // decision queued behind it is untouched.
    on_chat_surface(&mut app);
    app.input.clear();
    app.run_workflow(Command::Plan);
    assert!(
        app.plan_view.is_some(),
        "the plan review did not open by command while a waiting decision keeps `p`"
    );
    for _ in 0..4 {
        if app.plan_view.as_ref().unwrap().button == BottomButton::CommentWholePlan {
            break;
        }
        app.key(key(KeyCode::Tab));
    }
    assert_eq!(
        app.plan_view.as_ref().unwrap().button,
        BottomButton::CommentWholePlan,
        "the review's own button never came round to the comment"
    );
    app.key(key(KeyCode::Enter));
    assert_eq!(
        app.editor.as_ref().map(|editor| editor.target.as_str()),
        Some(format!("plan:{plan}").as_str()),
        "the plan review's Enter went somewhere other than its own comment"
    );
    assert_no_answer_for(&mut app, &updates, &second, "the plan review's Enter");

    // The comment editor keeps its Enter the same way: that key submits the
    // comment, which is all it has ever done, and the dialog stays queued.
    for ch in "Clarify the acceptance evidence".chars() {
        app.key(key(KeyCode::Char(ch)));
    }
    app.key(key(KeyCode::Enter));
    pump_until_plan(&mut app, &updates, &conversation_id, |app| {
        !app.sending_comment
    });
    assert!(
        events(&daemon.client, &conversation_id)
            .iter()
            .any(|event| {
                event["kind"] == "comment"
                    && event["payload"]["target"] == format!("plan:{plan}")
                    && event["payload"]["text"] == "Clarify the acceptance evidence"
            }),
        "the comment editor's Enter did not put its comment on the wire"
    );
    assert_no_answer_for(&mut app, &updates, &second, "the comment editor's Enter");
    for _ in 0..3 {
        app.key(key(KeyCode::Esc));
    }
    assert!(app.editor.is_none() && app.plan_view.is_none());

    // The CLI's own terminal is the last surface the queue must not reach into.
    // Pinned and focused, it keeps the keys the dock would have spent on the
    // head: they arrive at the CLI as bytes instead of going out as an answer
    // the daemon records. A digit is pressed on purpose — it is one of the keys
    // the head takes wherever the chat surface holds the keys.
    on_graph_surface(&mut app);
    app.selected = app
        .view
        .approvals
        .iter()
        .find(|approval| approval.request == second)
        .map(|approval| approval.role.clone())
        .unwrap_or(stage);
    app.key(key(KeyCode::Enter));
    assert_eq!(app.navigation.screen, Screen::Workbench);
    app.key(key(KeyCode::Char('P')));
    assert!(app.navigation.presentation().pinned);
    app.key(key(KeyCode::Char('t')));
    assert_eq!(app.navigation.presentation().tab, WorkbenchTab::Pty);
    assert_eq!(
        app.navigation.focus,
        NavigationFocus::WorkbenchTerminal,
        "the terminal tab never took the keys"
    );
    assert!(app.navigation.presentation().native_input);
    let until = Instant::now() + Duration::from_secs(60);
    while !native_shows(&app, "Yes, proceed") {
        draw_sized(&mut app, 120, 36);
        assert!(
            Instant::now() < until,
            "the CLI terminal did not attach and show its dialog: {:?}",
            app.details.as_ref().map(|details| &details.native)
        );
        if let Ok(update) = updates.recv_timeout(Duration::from_millis(100)) {
            app.apply_update(update);
        }
    }
    if !app.navigation.presentation().native_input {
        app.key(key(KeyCode::Char('t')));
    }
    app.key(key(KeyCode::Char('2')));
    assert_eq!(
        app.navigation.presentation().tab,
        WorkbenchTab::Pty,
        "the terminal's digit switched the workbench tab it sits on"
    );
    assert!(
        app.navigation.presentation().native_input,
        "the key the terminal held moved the focus off it"
    );
    let painted = draw_sized(&mut app, 120, 36);
    assert!(
        dock_raises(&painted, "Yes, proceed") && !dock_raises(&painted, "don't ask again"),
        "the terminal's digit raised the option the dock highlights:\n{painted}"
    );
    assert_no_answer_for(&mut app, &updates, &second, "the focused CLI terminal");
    wait_until(
        "the keystroke did not reach the CLI through its terminal",
        || std::fs::read(&key_path).is_ok_and(|keys| keys == b"y2"),
    );
    // The plain Enter the head takes everywhere else is the terminal's here too:
    // the daemon still has the dialog unanswered.
    app.key(key(KeyCode::Enter));
    assert_no_answer_for(&mut app, &updates, &second, "Enter at the focused terminal");

    assert!(run.path().starts_with(PathBuf::from(
        std::env::var_os("ANTISLOP_TEST_ROOT").unwrap()
    )));
}

/// Leave the decision queued and go back to the chat surface, which is where
/// the head holds its keys: the workbench the last send opened, and any comment
/// or review surface opened since, would keep the key being tested.
fn on_chat_surface(app: &mut App) {
    app.details = None;
    app.graph_expanded = None;
    app.navigation.screen = Screen::Graph;
    app.set_focus(Focus::Chat);
    app.key(key(KeyCode::Char('i')));
    app.navigation.focus = NavigationFocus::Composer;
}

/// The same, on the graph: with a workbench open its pane would take the key,
/// so a graph key is only tested where the graph holds the keyboard.
fn on_graph_surface(app: &mut App) {
    app.details = None;
    app.graph_expanded = None;
    app.navigation.screen = Screen::Graph;
    app.set_focus(Focus::Graph);
}

/// Read, off the app's own dispatch, that a keystroke left `request` alone. The
/// dock answers a head by posting the answer to the daemon and reporting the
/// result back on the channel this app owns, so a keystroke that reached the
/// head would put that report here rather than leave the check to a later
/// frame; every other update is applied as it arrives.
fn assert_no_answer_for(app: &mut App, updates: &UpdateReceiver, request: &str, surface: &str) {
    let deadline = Instant::now() + Duration::from_millis(400);
    loop {
        match updates.recv_timeout(Duration::from_millis(25)) {
            Ok(Update::ApprovalResult {
                request: answered,
                result,
                ..
            }) if answered == request => {
                panic!("{surface} answered the queued decision {request}: {result:?}")
            }
            Ok(update) => app.apply_update(update),
            Err(_) if Instant::now() >= deadline => break,
            Err(_) => {}
        }
    }
    assert!(
        events(&app.client, &app.conversation.clone())
            .iter()
            .all(|event| {
                !(event["kind"] == "approval_resolved"
                    && event["payload"]["request"] == request
                    && event["payload"]["by"] == "user")
            }),
        "{surface} answered the queued decision {request} on the wire"
    );
}

/// Whether the dock highlights `label` as the option a confirm posts. A raise
/// is what a digit moves, and this is the one place an out-of-crate test can
/// read it: `App::raised_options` and `App::submission` belong to the frontend
/// module, so the dispatch check in [`assert_no_answer_for`] and the choice the
/// daemon finally records carry the rest of the claim.
fn dock_raises(painted: &str, label: &str) -> bool {
    (1..=9).any(|number| painted.contains(&format!("> {number}. {label}")))
}

/// Whether one of the terminals this workbench has attached is showing `needle`
/// — which is how a test knows a key it presses is going to a live CLI.
fn native_shows(app: &App, needle: &str) -> bool {
    app.details.as_ref().is_some_and(|details| {
        details.native.values().any(|view| {
            view.error.is_none()
                && view.screen.as_ref().is_some_and(|screen| {
                    let mut cells = screen.cells.iter().collect::<Vec<_>>();
                    cells.sort_by_key(|cell| (cell.y, cell.x));
                    cells
                        .into_iter()
                        .map(|cell| cell.text.as_str())
                        .collect::<String>()
                        .contains(needle)
                })
        })
    })
}

fn fake_cli(root: &Path, name: &str) -> PathBuf {
    let path = root.join(name);
    let is_codex = name == "codex";
    let script = if is_codex {
        r####"#!/usr/bin/env python3
import json, sys
prompt = sys.argv[-1]
if "You are the planner" not in prompt:
    answer = "Assessment complete."
elif "Address the comments supplied for this turn" in prompt:
    answer = "revision checked\n```plan\n{\"tasks\":[{\"id\":\"storage\",\"title\":\"Storage\",\"goal\":\"Assess storage\",\"change_kind\":\"none\",\"kind\":\"analysis\",\"acceptance_criteria\":[{\"id\":\"C1\",\"text\":\"Evidence is recorded\"}]}]}\n```"
else:
    answer = "draft\n```plan\n{\"tasks\":[{\"id\":\"storage\",\"title\":\"Storage\",\"goal\":\"Assess storage\",\"change_kind\":\"none\",\"kind\":\"analysis\",\"acceptance_criteria\":[{\"id\":\"C1\",\"text\":\"Evidence is recorded\"}]}]}\n```"
print(json.dumps({"type":"thread.started","thread_id":"codex-orchestrator"}))
print(json.dumps({"type":"item.completed","item":{"type":"agent_message","text":answer}}))
print(json.dumps({"type":"turn.completed","usage":{}}))
"####
    } else {
        r####"#!/usr/bin/env python3
import json, sys
import re
prompt = sys.argv[-1]
def cover(answer):
    ids = re.findall(r"^- ([A-Za-z0-9_.-]+): ", prompt, re.M)
    if not ids or "```verdict" not in answer:
        return answer
    head, body = answer.rsplit("```verdict", 1)
    data = json.loads(body.split("```")[0])
    data["coverage"] = {task: {"status":"ok", "note":"checked"} for task in ids}
    return head + "```verdict\n" + json.dumps(data) + "\n```"
if "independent plan reviewer" in prompt or "Updated plan:" in prompt or "next plan:" in prompt:
    answer = "```verdict\n{\"approved\":true,\"findings\":[]}\n```"
else:
    answer = "Assessment complete.\n```verdict\n{\"approved\":true,\"findings\":[]}\n```"
answer = cover(answer)
print(json.dumps({"event":"init","conversation_id":"agy-reviewer"}))
print(json.dumps({"event":"result","result":{"conversation_id":"agy-reviewer","status":"SUCCESS","response":answer,"usage":{}}}))
"####
    };
    std::fs::write(&path, script).unwrap();
    support::install_task_protocol(&path);
    common::interactive(&path);
    path.canonicalize().unwrap()
}

fn pump_until_plan(
    app: &mut App,
    updates: &UpdateReceiver,
    conversation: &str,
    mut done: impl FnMut(&App) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while !done(app) {
        assert!(
            Instant::now() < deadline,
            "TUI plan state did not arrive; notice={:?}",
            app.notice
        );
        match updates.recv_timeout(Duration::from_millis(100)) {
            Ok(update) => app.apply_update(update),
            Err(_) => fetch_events(app, conversation),
        }
    }
}

fn receive_comment_result(
    app: &mut App,
    updates: &UpdateReceiver,
    conversation: &str,
    expected_text: &str,
) -> Update {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        assert!(
            Instant::now() < deadline,
            "TUI comment response did not arrive"
        );
        match updates.recv_timeout(Duration::from_millis(100)) {
            Ok(update) => match &update {
                Update::CommentResult {
                    conversation: response_conversation,
                    editor,
                    result,
                    ..
                } if response_conversation.conversation == conversation => {
                    assert!(result.is_ok(), "daemon rejected TUI comment: {result:?}");
                    assert_eq!(editor.input.text, expected_text);
                    assert!(events(&app.client, conversation).iter().any(|event| {
                        event["kind"] == "comment" && event["payload"]["text"] == expected_text
                    }));
                    return update;
                }
                _ => app.apply_update(update),
            },
            Err(_) => fetch_events(app, conversation),
        }
    }
}

fn fetch_events(app: &mut App, conversation: &str) {
    let reply = app
        .client
        .call(&Request::History(HistoryRequest::Events {
            conversation: conversation.into(),
            after: app.view.after,
            wait_ms: 100,
        }))
        .unwrap();
    let events = reply["events"].as_array().cloned().unwrap_or_default();
    app.apply_update(Update::Events {
        conversation: app.conversation_key(conversation),
        generation: app.generation,
        events,
        idle: reply["idle"].as_bool().unwrap_or(false),
        observer: reply["observer"].as_bool().unwrap_or(false),
    });
}

fn events(client: &Client, conversation: &str) -> Vec<Value> {
    let reply = client
        .call(&Request::History(HistoryRequest::Events {
            conversation: conversation.into(),
            after: 0,
            wait_ms: 0,
        }))
        .unwrap();
    reply["events"].as_array().cloned().unwrap_or_default()
}

fn daemon_idle(client: &Client, conversation: &str) -> bool {
    client
        .call(&Request::History(HistoryRequest::Events {
            conversation: conversation.into(),
            after: 0,
            wait_ms: 0,
        }))
        .is_ok_and(|reply| reply["idle"].as_bool().unwrap_or(false))
}

fn latest_statuses(state: &Path, conversation: &str) -> Vec<String> {
    let store = antislop::lean::store::Store::open(&state.join("core.db")).unwrap();
    store
        .latest_plan(conversation)
        .unwrap()
        .into_iter()
        .map(|task| task.status)
        .collect()
}

fn wait_until(message: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(120);
    while !ready() {
        assert!(Instant::now() < deadline, "{message}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn git(project: &Path, args: &[&str]) {
    let output = ProcessCommand::new("git")
        .args(args)
        .current_dir(project)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {} failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn draw(app: &mut App) -> String {
    draw_sized(app, 120, 32)
}

fn draw_sized(app: &mut App, columns: u16, rows: u16) -> String {
    let mut terminal = Terminal::new(TestBackend::new(columns, rows)).unwrap();
    terminal.draw(|frame| app.draw(frame)).unwrap();
    terminal
        .backend()
        .buffer()
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<String>()
}
