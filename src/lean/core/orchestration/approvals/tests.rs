use super::*;
use crate::config::{Config, ProviderKind};

const COMMAND: &str = include_str!("../../../../../tests/fixtures/approvals/claude/command.txt");
const TRUST: &str = include_str!("../../../../../tests/fixtures/approvals/claude/trust.txt");
const TRUST_LIVE: &str =
    include_str!("../../../../../tests/fixtures/approvals/claude/trust_live.txt");
const BASH_LIVE: &str =
    include_str!("../../../../../tests/fixtures/approvals/claude/bash_live.txt");
const MCP_LIVE: &str = include_str!("../../../../../tests/fixtures/approvals/claude/mcp_live.txt");
const WRITE_LIVE: &str =
    include_str!("../../../../../tests/fixtures/approvals/claude/write_live.txt");
const READ_LIVE: &str =
    include_str!("../../../../../tests/fixtures/approvals/claude/read_live.txt");

const TRUST_WRAPPED_LIVE: &str =
    include_str!("../../../../../tests/fixtures/approvals/claude/trust_wrapped_live.txt");

#[path = "repository_tests.rs"]
mod repository;

fn dialog(fixture: &str) -> Approval {
    approvals::detect(ProviderKind::Claude, fixture.split_once('\n').unwrap().1).unwrap()
}

fn setup() -> (tempfile::TempDir, Arc<Core>, String) {
    let directory = tempfile::tempdir().unwrap();
    let config = Config::from_toml(include_str!("../../../../../examples/antislop.toml")).unwrap();
    let core = Core::open(&directory.path().join("state"), config).unwrap();
    let conversation = core
        .store
        .create_conversation(directory.path().to_str().unwrap())
        .unwrap();
    (directory, core, conversation.id)
}

fn seat(core: &Core, conversation: &str, role: &str) -> ApprovalSeat {
    let turn = core
        .store
        .start_turn(conversation, role, "claude", 0, None)
        .unwrap();
    ApprovalSeat {
        conversation: conversation.into(),
        role: role.into(),
        turn: turn.id,
        provider: "claude".into(),
        directories: vec![],
    }
}

/// Settles `approval` on another thread, as a session's wait loop would.
fn settle(
    core: &Arc<Core>,
    seat: &ApprovalSeat,
    approval: Approval,
    shown: bool,
) -> std::sync::mpsc::Receiver<(Result<Verdict>, Arc<AtomicBool>)> {
    let (send, receive) = std::sync::mpsc::channel();
    let (core, seat) = (core.clone(), seat.clone());
    let cancel = Arc::new(AtomicBool::new(false));
    std::thread::spawn(move || {
        let verdict = core.settle_approval(&seat, &approval, &cancel, &|| shown);
        let _ = send.send((verdict, cancel));
    });
    receive
}

fn open_request(core: &Core, conversation: &str) -> (String, String) {
    for _ in 0..200 {
        let found = core
            .store
            .db()
            .query_row(
                "SELECT id,decider FROM approvals WHERE conversation_id=?1 AND state='open'",
                [conversation],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok();
        if let Some(found) = found {
            return found;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("no approval was opened");
}

#[test]
fn a_supervised_approval_waits_for_the_user_and_presses_their_choice() {
    let (_directory, core, conversation) = setup();
    let seat = seat(&core, &conversation, "worker:t1");
    let done = settle(&core, &seat, dialog(COMMAND), true);
    let (request, decider) = open_request(&core, &conversation);
    assert_eq!(decider, "user");
    assert!(done.try_recv().is_err(), "nobody answered yet");
    let error = core
        .answer_approval(&conversation, &request, "9")
        .unwrap_err()
        .to_string();
    assert!(error.contains("choice ids"), "{error}");
    core.answer_approval(&conversation, &request, "2").unwrap();
    // The same answer twice is accepted, another one is not.
    core.answer_approval(&conversation, &request, "2").unwrap();
    assert!(core.answer_approval(&conversation, &request, "1").is_err());
    let (verdict, _) = done.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(verdict.unwrap(), Verdict::Choose("2".into()));
}

#[test]
fn an_autonomous_approval_goes_to_the_orchestrator_who_may_escalate() {
    let (_directory, core, conversation) = setup();
    // This test supplies the orchestrator's decisions directly. Reserve its
    // activity so wake() cannot also launch an unrelated provider process.
    assert!(core.activity.start_orchestrator(&conversation).is_some());
    core.store
        .interview_summary(&conversation, "Inspect", 0)
        .unwrap();
    core.store.confirm_scope_for_test(&conversation);
    core.set_approval_mode(&conversation, "autonomous").unwrap();
    let seat = seat(&core, &conversation, "worker:t1");
    let worker = core
        .execution
        .enter(&seat.turn, "test", &seat.turn, &AtomicBool::new(false))
        .unwrap();
    let done = settle(&core, &seat, dialog(COMMAND), true);
    let (request, decider) = open_request(&core, &conversation);
    assert_eq!(decider, "orchestrator");
    // Coordination yields while the approval is decided.
    let coordinator = core
        .execution
        .enter(
            "approval-decider",
            "test",
            "approval-decider",
            &AtomicBool::new(false),
        )
        .unwrap();
    let mut told = None;
    for _ in 0..200 {
        told = core
            .store
            .messages_after(&conversation, 0)
            .unwrap()
            .into_iter()
            .find(|message| message.text.contains(&request));
        if told.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let message = told.expect("the orchestrator is told");
    assert_eq!(message.author, crate::lean::ORCHESTRATOR_EVENT);
    assert!(
        message
            .text
            .contains(&format!("Approval request {request}")),
        "{}",
        message.text
    );
    assert!(!core.planner_owns_turn(&conversation, message.seq).unwrap());
    core.decide_approval_tool(
        &conversation,
        &json!({"request":request,"choice":"escalate_to_user","explanation":"writes outside the project"}),
    )
    .unwrap();
    assert_eq!(core.store.approval_state(&request).unwrap().2, "user");
    let stale = core
        .decide_approval_tool(&conversation, &json!({"request":request,"choice":"1"}))
        .unwrap_err()
        .to_string();
    assert!(stale.contains("owned by another decider"), "{stale}");
    let stale_at_store = core
        .store
        .answer_approval(&conversation, &request, "1", "orchestrator")
        .unwrap_err()
        .to_string();
    assert!(
        stale_at_store.contains("owned by another decider"),
        "{stale_at_store}"
    );
    core.answer_approval(&conversation, &request, "4").unwrap();
    drop(coordinator);
    let (verdict, _) = done.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(verdict.unwrap(), Verdict::Choose("4".into()));
    drop(worker);

    // The orchestrator's own decision answers the agent.
    let seat = self::seat(&core, &conversation, "worker:t2");
    let done = settle(&core, &seat, dialog(COMMAND), true);
    let (request, _) = open_request(&core, &conversation);
    core.decide_approval_tool(&conversation, &json!({"request":request,"choice":"1"}))
        .unwrap();
    let (verdict, _) = done.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(verdict.unwrap(), Verdict::Choose("1".into()));
    core.activity.running.lock().unwrap().remove(&conversation);
}

#[test]
fn automatic_approvals_choose_once_even_when_mode_changes_during_a_dialog() {
    for (single_agent, mode) in [
        (true, "autonomous"),
        (false, "automatic"),
        (true, "automatic"),
    ] {
        let (_directory, core, conversation) = setup();
        let mut config = (*core.config_snapshot()).clone();
        config.policy.single_agent = single_agent;
        core.replace_config(config);
        let seat = seat(&core, &conversation, "worker:t1");
        let done = settle(&core, &seat, dialog(COMMAND), true);
        let (request, decider) = open_request(&core, &conversation);
        assert_eq!(decider, "user");
        assert!(done.try_recv().is_err());

        core.set_approval_mode(&conversation, mode).unwrap();
        let (verdict, _) = done.recv_timeout(Duration::from_secs(120)).unwrap();
        assert_eq!(verdict.unwrap(), Verdict::Choose("1".into()));
        let state = core.store.approval_state(&request).unwrap();
        assert_eq!(state.0, "answered");
        assert_eq!(state.1.as_deref(), Some("1"));
        let resolved = core.store.events_since(&conversation, 0, 100).unwrap();
        assert!(
            resolved
                .iter()
                .any(|event| event.kind == "approval_resolved" && event.payload["by"] == "runtime")
        );

        let seat = self::seat(&core, &conversation, "orchestrator");
        let done = settle(&core, &seat, dialog(COMMAND), true);
        let (verdict, _) = done.recv_timeout(Duration::from_secs(120)).unwrap();
        assert_eq!(verdict.unwrap(), Verdict::Choose("1".into()));
        let asked = core.store.events_since(&conversation, 0, 100).unwrap();
        assert_eq!(
            asked
                .iter()
                .filter(|event| event.kind == "approval_requested")
                .count(),
            1
        );
        assert!(asked.iter().any(|event| event.kind == "approval_auto"));

        // Neither session-wide nor persistent permission is a one-time choice.
        let mut persistent_only = dialog(COMMAND);
        persistent_only.choices.remove(0);
        persistent_only.choices[0].label = "Allow for this session".into();
        persistent_only.choices[0].decision = Decision::Allow;
        assert!(one_time_choice(&dialog(TRUST)).is_none());
        let done = settle(&core, &seat, persistent_only, true);
        let (request, decider) = open_request(&core, &conversation);
        assert_eq!(decider, "user");
        core.answer_approval(&conversation, &request, "4").unwrap();
        assert_eq!(
            done.recv_timeout(Duration::from_secs(120))
                .unwrap()
                .0
                .unwrap(),
            Verdict::Choose("4".into())
        );
    }
}

#[test]
fn planning_dependencies_and_the_deciding_roles_ask_the_user() {
    for role in [
        crate::lean::PLANNER,
        "planning-research:consultation",
        crate::lean::PLAN_REVIEWER,
    ] {
        let (_directory, core, conversation) = setup();
        core.store
            .interview_summary(&conversation, "Inspect", 0)
            .unwrap();
        core.store.confirm_scope_for_test(&conversation);
        core.set_approval_mode(&conversation, "autonomous").unwrap();
        let seat = seat(&core, &conversation, role);
        let done = settle(&core, &seat, dialog(COMMAND), true);
        let (request, decider) = open_request(&core, &conversation);
        assert_eq!(decider, "user", "{role}");
        core.answer_approval(&conversation, &request, "4").unwrap();
        assert_eq!(
            done.recv_timeout(Duration::from_secs(120))
                .unwrap()
                .0
                .unwrap(),
            Verdict::Choose("4".into())
        );
    }
}

#[test]
fn a_dialog_that_left_the_screen_closes_the_approval_without_keys() {
    let (_directory, core, conversation) = setup();
    let seat = seat(&core, &conversation, "worker:t1");
    let done = settle(&core, &seat, dialog(COMMAND), false);
    let (verdict, _) = done.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(verdict.unwrap(), Verdict::AnsweredInTerminal);
    let states: Vec<String> = core
        .store
        .db()
        .prepare("SELECT state FROM approvals")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<std::result::Result<_, _>>()
        .unwrap();
    assert_eq!(states, ["closed"]);
}

#[test]
fn cancelling_the_turn_stops_the_wait_and_closes_the_approval() {
    let (_directory, core, conversation) = setup();
    let seat = seat(&core, &conversation, "worker:t1");
    let cancel = Arc::new(AtomicBool::new(false));
    let (worker_core, worker_cancel) = (core.clone(), cancel.clone());
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let verdict =
            worker_core.settle_approval(&seat, &dialog(COMMAND), &worker_cancel, &|| true);
        let _ = send.send(verdict);
    });
    let (request, _) = open_request(&core, &conversation);
    cancel.store(true, Ordering::SeqCst);
    // Nothing is pressed; the session's wait loop then sees the cancel.
    let verdict = receive.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(verdict.unwrap(), Verdict::AnsweredInTerminal);
    assert_eq!(core.store.approval_state(&request).unwrap().0, "closed");
}

#[test]
fn trusting_a_directory_the_runtime_allocated_is_answered_without_asking() {
    let (_directory, core, conversation) = setup();
    let mut seat = seat(&core, &conversation, "worker:t1");
    let approval = dialog(TRUST);
    assert_eq!(approval.kind, Kind::Trust);
    // The dialog wraps the long path at the terminal width.
    seat.directories = vec![PathBuf::from(
        "/private/tmp/claude-501/-Users-sebastian-workspace-architect/e7c1fb6e-229f-4b4d-a487-d28e922fb074/scratchpad/work/claude",
    )];
    let verdict = core
        .settle_approval(&seat, &approval, &AtomicBool::new(false), &|| true)
        .unwrap();
    let trust = approval
        .choices
        .iter()
        .find(|choice| choice.decision == Decision::Allow)
        .unwrap();
    assert_eq!(verdict, Verdict::Choose(trust.id.clone()));
    let asked: i64 = core
        .store
        .db()
        .query_row("SELECT count(*) FROM approvals", [], |row| row.get(0))
        .unwrap();
    assert_eq!(asked, 0);

    let codex = include_str!("../../../../../tests/fixtures/approvals/codex/trust.txt");
    let codex = approvals::detect(ProviderKind::Codex, codex.split_once('\n').unwrap().1).unwrap();
    seat.directories = vec![seat.directories[0].with_file_name("codex")];
    assert_eq!(automatic_choice(&seat, &codex).as_deref(), Some("1"));

    // Any other directory is a decision for the user.
    seat.directories = vec![PathBuf::from("/somewhere/else")];
    let done = settle(&core, &seat, approval, true);
    open_request(&core, &conversation);
    drop(done);
}

#[test]
fn trust_approval_does_not_match_a_sibling_prefix_or_ambiguous_target() {
    let (_directory, core, conversation) = setup();
    let mut seat = seat(&core, &conversation, "worker:t1");
    let mut approval = dialog(TRUST);
    let allocated = PathBuf::from("/runtime/work/project");
    seat.directories = vec![allocated.clone()];

    approval.summary = "/runtime/work/project-evil".into();
    assert!(automatic_choice(&seat, &approval).is_none());
    let done = settle(&core, &seat, approval.clone(), true);
    let (request, decider) = open_request(&core, &conversation);
    assert_eq!(decider, "user");
    core.answer_approval(&conversation, &request, "1").unwrap();
    let (verdict, _) = done.recv_timeout(Duration::from_secs(120)).unwrap();
    assert_eq!(verdict.unwrap(), Verdict::Choose("1".into()));

    approval.summary = format!("{}\n/runtime/work/project-evil", allocated.display());
    assert!(automatic_choice(&seat, &approval).is_none());

    approval.summary = allocated.to_string_lossy().into_owned();
    assert!(automatic_choice(&seat, &approval).is_some());
}

#[test]
fn claude_2_1_353_trust_live_matches_only_the_exact_allocated_directory() {
    let (_directory, core, conversation) = setup();
    let mut seat = seat(&core, &conversation, "worker:t1");
    let approval = dialog(TRUST_LIVE);
    assert_eq!(approval.kind, Kind::Trust);
    seat.directories = vec![PathBuf::from("/private/tmp/claude353/trustproj")];
    let verdict = core
        .settle_approval(&seat, &approval, &AtomicBool::new(false), &|| true)
        .unwrap();
    assert_eq!(verdict, Verdict::Choose("2".into()));
    let asked: i64 = core
        .store
        .db()
        .query_row("SELECT count(*) FROM approvals", [], |row| row.get(0))
        .unwrap();
    assert_eq!(asked, 0);
    let mut sibling = dialog(TRUST_LIVE);
    sibling.summary = "/private/tmp/claude353/trustproj-evil".into();
    assert!(automatic_choice(&seat, &sibling).is_none());
    let done = settle(&core, &seat, sibling, true);
    let (request, decider) = open_request(&core, &conversation);
    assert_eq!(decider, "user");
    core.answer_approval(&conversation, &request, "1").unwrap();
    assert_eq!(
        done.recv_timeout(Duration::from_secs(120))
            .unwrap()
            .0
            .unwrap(),
        Verdict::Choose("1".into())
    );
}

#[test]
fn claude_2_1_353_own_mcp_is_automatic_but_foreign_mcp_is_delegated() {
    let (_directory, core, conversation) = setup();
    let seat = seat(&core, &conversation, "worker:t1");
    let own_text = MCP_LIVE.replace("probe", "antislop");
    let own =
        approvals::detect(ProviderKind::Claude, own_text.split_once('\n').unwrap().1).unwrap();
    assert_eq!(own.mcp_server(), Some("antislop"));
    let verdict = core
        .settle_approval(&seat, &own, &AtomicBool::new(false), &|| true)
        .unwrap();
    assert_eq!(verdict, Verdict::Choose("1".into()));
    let foreign = dialog(MCP_LIVE);
    assert_eq!(foreign.mcp_server(), Some("probe"));
    assert!(automatic_choice(&seat, &foreign).is_none());
    let done = settle(&core, &seat, foreign, true);
    let (request, decider) = open_request(&core, &conversation);
    assert_eq!(decider, "user");
    core.answer_approval(&conversation, &request, "3").unwrap();
    assert_eq!(
        done.recv_timeout(Duration::from_secs(120))
            .unwrap()
            .0
            .unwrap(),
        Verdict::Choose("3".into())
    );
}

#[test]
fn claude_2_1_353_automatic_mode_picks_only_the_one_time_yes() {
    for fixture in [BASH_LIVE, MCP_LIVE, WRITE_LIVE, READ_LIVE] {
        let (_directory, core, conversation) = setup();
        core.set_approval_mode(&conversation, "automatic").unwrap();
        let seat = seat(&core, &conversation, "worker:t1");
        let approval = dialog(fixture);
        assert_eq!(one_time_choice(&approval).as_deref(), Some("1"));
        let verdict = core
            .settle_approval(&seat, &approval, &AtomicBool::new(false), &|| true)
            .unwrap();
        assert_eq!(verdict, Verdict::Choose("1".into()));
        let asked: i64 = core
            .store
            .db()
            .query_row("SELECT count(*) FROM approvals", [], |row| row.get(0))
            .unwrap();
        assert_eq!(asked, 0);
    }
    let (_directory, core, conversation) = setup();
    core.set_approval_mode(&conversation, "automatic").unwrap();
    let seat = seat(&core, &conversation, "worker:t1");
    let mut persistent = dialog(BASH_LIVE);
    persistent.choices.remove(0);
    persistent.choices[0].label = "Yes, and always allow access".into();
    persistent.choices[0].decision = Decision::AllowAlways;
    assert!(one_time_choice(&persistent).is_none());
    let done = settle(&core, &seat, persistent, true);
    let (request, decider) = open_request(&core, &conversation);
    assert_eq!(decider, "user");
    core.answer_approval(&conversation, &request, "3").unwrap();
    assert_eq!(
        done.recv_timeout(Duration::from_secs(120))
            .unwrap()
            .0
            .unwrap(),
        Verdict::Choose("3".into())
    );
}

#[test]
fn claude_trust_of_a_wrapped_path_is_automatic_only_for_the_allocated_directory() {
    let (_directory, core, conversation) = setup();
    let mut seat = seat(&core, &conversation, "worker:t1");
    let assert_user_decides = |seat: &ApprovalSeat, approval: Approval| {
        let done = settle(&core, seat, approval, true);
        let (request, decider) = open_request(&core, &conversation);
        assert_eq!(decider, "user");
        assert!(done.try_recv().is_err(), "nobody answered yet");
        core.answer_approval(&conversation, &request, "1").unwrap();
        let (verdict, _) = done.recv_timeout(Duration::from_secs(120)).unwrap();
        assert_eq!(verdict.unwrap(), Verdict::Choose("1".into()));
    };
    seat.directories = vec![PathBuf::from(format!(
        "/private/tmp/claude357/{}",
        "m".repeat(130)
    ))];
    let verdict = core
        .settle_approval(
            &seat,
            &dialog(TRUST_WRAPPED_LIVE),
            &AtomicBool::new(false),
            &|| true,
        )
        .unwrap();
    assert_eq!(verdict, Verdict::Choose("2".into()));
    seat.directories = vec![PathBuf::from("/tmp/myproject")];
    let legacy = TRUST.replace(
        "/private/tmp/claude-501/-Users-sebastian-workspace-architect/e7c1fb6e-229f-4b4d-a487-d28e922fb074/scratchpad/work/clau\n de",
        "/tmp/my\n project",
    );
    let current = TRUST_LIVE.replace("/private/tmp/claude353/trustproj", "│ /tmp/my\n │ project");
    for screen in [legacy, current] {
        let approval = dialog(&screen);
        assert_eq!(approval.summary, "/tmp/my project");
        assert_user_decides(&seat, approval);
    }
    let rule = "─".repeat(120);
    for (fixture, allocated) in [
        (
            TRUST_WRAPPED_LIVE,
            format!("/private/tmp/claude357/{}", "m".repeat(130)),
        ),
        (
            TRUST,
            "/private/tmp/claude-501/-Users-sebastian-workspace-architect/e7c1fb6e-229f-4b4d-a487-d28e922fb074/scratchpad/work/claude"
                .to_owned(),
        ),
    ] {
        seat.directories = vec![PathBuf::from(allocated)];
        let unruled = fixture.replace(&rule, "");
        let approval = dialog(&unruled);
        assert!(approval.summary.contains('\n'), "{}", approval.summary);
        assert!(automatic_choice(&seat, &approval).is_none());
        assert_user_decides(&seat, approval);
    }
}

#[test]
fn claude_sibling_trust_and_foreign_mcp_go_to_the_orchestrator_in_autonomous_mode() {
    let mut sibling = dialog(TRUST_LIVE);
    sibling.summary = "/private/tmp/claude353/trustproj-evil".into();
    for (approval, choice) in [(sibling, "1"), (dialog(MCP_LIVE), "3")] {
        let (_directory, core, conversation) = setup();
        assert!(core.activity.start_orchestrator(&conversation).is_some());
        core.store
            .interview_summary(&conversation, "Inspect", 0)
            .unwrap();
        core.store.confirm_scope_for_test(&conversation);
        core.set_approval_mode(&conversation, "autonomous").unwrap();
        let mut seat = seat(&core, &conversation, "worker:t1");
        seat.directories = vec![PathBuf::from("/private/tmp/claude353/trustproj")];
        let done = settle(&core, &seat, approval, true);
        let (request, decider) = open_request(&core, &conversation);
        assert_eq!(decider, "orchestrator");
        assert!(done.try_recv().is_err(), "nobody answered yet");
        core.decide_approval_tool(&conversation, &json!({"request":request,"choice":choice}))
            .unwrap();
        let (verdict, _) = done.recv_timeout(Duration::from_secs(120)).unwrap();
        assert_eq!(verdict.unwrap(), Verdict::Choose(choice.into()));
        core.activity.running.lock().unwrap().remove(&conversation);
    }
}

#[test]
fn a_restart_closes_the_approvals_nobody_waits_for_any_more() {
    let (_directory, core, conversation) = setup();
    let seat = seat(&core, &conversation, "worker:t1");
    let _done = settle(&core, &seat, dialog(COMMAND), true);
    let (request, _) = open_request(&core, &conversation);
    core.store.interrupt_running_turns().unwrap();
    assert_eq!(core.store.approval_state(&request).unwrap().0, "closed");
    let resolved = core
        .store
        .events_since(&conversation, 0, 100)
        .unwrap()
        .into_iter()
        .filter(|event| event.kind == "approval_resolved")
        .count();
    assert_eq!(resolved, 1);
}
