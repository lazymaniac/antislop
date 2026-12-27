use crate::config::{Config, ProviderConfig, ProviderKind, RoleKind, WorkKind};
use crate::lean::agent::{self, SubmissionState};
use crate::lean::native::fixture;
use crate::lean::native::reset_time::ParkTiming;
use crate::lean::store::parked_turns::ParkStage;
use crate::lean::{Core, ORCHESTRATOR, SessionPolicy, TurnSetup, store};
use crate::test_resources::{TestDir, tempdir};
use jiff::{Timestamp, tz::TimeZone};
use serde_json::{Value, json};
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const LIMIT: &str = "You've hit your 5-hour limit";

struct Harness {
    directory: TestDir,
    binary: PathBuf,
    config: Config,
    core: Arc<Core>,
    conversation: String,
}

struct Running {
    cancel: Arc<AtomicBool>,
    thread: JoinHandle<Option<String>>,
}

impl Harness {
    fn new(provider: ProviderKind) -> Self {
        Self::with(provider, false, "")
    }

    /// A CLI double of `provider`; `body` runs before it answers.
    fn with(provider: ProviderKind, single_agent: bool, body: &str) -> Self {
        let directory = tempdir();
        let name = agent::name(provider);
        let binary = directory.path().join(format!("{name}-double"));
        std::fs::write(
            &binary,
            format!(
                r#"#!/usr/bin/env python3
import json, os, sys, time
if "session" in sys.argv[1:] and "list" in sys.argv[1:]:
    print(json.dumps([{{"id": "ses_found", "created": int(time.time() * 1000),
                        "directory": os.getcwd()}}]))
    sys.exit(0)
{body}
print(json.dumps({{"type": "text", "part": {{"text": "double answer"}}}}))
"#
            ),
        )
        .unwrap();
        std::fs::set_permissions(&binary, Permissions::from_mode(0o755)).unwrap();
        fixture::interactive(&binary);
        let binary = binary.canonicalize().unwrap();
        let mut config =
            Config::from_toml(include_str!("../../../../../../../examples/antislop.toml")).unwrap();
        config.policy.single_agent = single_agent;
        config.providers.insert(
            provider,
            ProviderConfig {
                binary: binary.clone(),
                args: vec![],
                command: None,
            },
        );
        let profile = config.profiles.get_mut("agent").unwrap();
        profile.provider = provider;
        profile.binary = Some(binary.clone());
        profile.command = None;
        profile.args.clear();
        profile.model = None;
        let core = Core::open(&directory.path().join("state"), config.clone()).unwrap();
        *core.native.park.timing.lock().unwrap() = Some(ParkTiming::new(
            Duration::from_millis(200),
            Duration::from_millis(300),
        ));
        let conversation = new_conversation(&core, directory.path());
        Self {
            directory,
            binary,
            config,
            core,
            conversation,
        }
    }

    fn file(&self, suffix: &str) -> PathBuf {
        let mut path = self.binary.as_os_str().to_owned();
        path.push(suffix);
        path.into()
    }

    fn put(&self, suffix: &str, text: &str) {
        std::fs::write(self.file(suffix), text).unwrap();
    }

    fn refuse(&self, times: u32, line: &str) {
        self.put(".refusal", &format!("{line}\n"));
        self.put(".refuse_times", &times.to_string());
    }

    fn lines(&self, suffix: &str) -> Vec<String> {
        std::fs::read_to_string(self.file(suffix))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// Every prompt the CLI received, with whether it was a continuation.
    fn prompts(&self) -> Vec<(String, bool)> {
        self.lines(".prompts")
            .iter()
            .map(|line| {
                let record: Value = serde_json::from_str(line).unwrap();
                let prompt = record["prompt"].as_str().unwrap();
                (
                    record["turn"].as_str().unwrap_or_default().to_owned(),
                    prompt.contains("provider usage limit interrupted"),
                )
            })
            .collect()
    }

    fn start(&self, role: &str) -> Running {
        self.start_with(role, SessionPolicy::Role)
    }

    fn start_with(&self, role: &str, session_policy: SessionPolicy) -> Running {
        self.start_in(&self.conversation, role, session_policy)
    }

    fn start_in(&self, conversation: &str, role: &str, session_policy: SessionPolicy) -> Running {
        let cancel = Arc::new(AtomicBool::new(false));
        let (core, conversation, role) =
            (self.core.clone(), conversation.to_owned(), role.to_owned());
        let profile = self
            .config
            .resolve_chain(WorkKind::Orchestration, RoleKind::Orchestrator);
        let cwd = self.directory.path().to_path_buf();
        let flag = cancel.clone();
        let thread = std::thread::spawn(move || {
            let setup = TurnSetup {
                session_policy,
                conversation: &conversation,
                plan_id: None,
                role,
                profile,
                cwd,
                add_dirs: vec![],
                upto_message: 0,
                recovery_origin: None,
                assignment: None,
                review_generation: None,
            };
            core.turn(setup, &flag, |_, _| Ok("Synthetic assignment".into()))
                .unwrap()
        });
        Running { cancel, thread }
    }

    fn turn(&self, role: &str) -> Option<store::Turn> {
        self.turn_in(&self.conversation, role)
    }

    fn turn_in(&self, conversation: &str, role: &str) -> Option<store::Turn> {
        self.core.store.last_turn(conversation, role).unwrap()
    }

    fn count(&self, kind: &str) -> usize {
        self.core
            .store
            .events_since(&self.conversation, 0, 500)
            .unwrap()
            .iter()
            .filter(|event| event.kind == kind)
            .count()
    }

    fn loss_reported(&self) -> bool {
        self.core
            .store
            .events_since(&self.conversation, 0, 500)
            .unwrap()
            .iter()
            .any(|event| {
                let text = event.payload.to_string();
                text.contains("could not be identified")
            })
    }

    fn status(&self, role: &str) -> String {
        self.turn(role).map_or_else(String::new, |turn| {
            serde_json::to_value(turn.status)
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned()
        })
    }

    fn wait_parked(&self, role: &str) -> String {
        until(&format!("{role} parks"), || self.status(role) == "parked");
        self.turn(role).unwrap().id
    }

    /// The terminal state shared by every successful wake.
    fn assert_done(&self, role: &str, turn: &str, parks: u32) {
        let finished = self.turn(role).unwrap();
        assert_eq!(finished.id, turn, "the parked turn itself finishes");
        assert_eq!(self.status(role), "done", "{:?}", finished.error);
        let parked = self.core.store.parked_turn(turn).unwrap().unwrap();
        assert_eq!((parked.stage, parked.attempts), (ParkStage::Settled, parks));
        assert!(self.core.store.park_receipt(turn).unwrap().is_some());
        assert_eq!(self.count("turn_parked"), parks as usize);
        assert_eq!(self.count("turn_waking"), parks as usize);
        assert!(
            self.core
                .store
                .unsettled_parks(None, None, None)
                .unwrap()
                .is_empty()
        );
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = self.core.native.shutdown();
    }
}

impl Running {
    fn join(self) -> Option<String> {
        until("the turn ends", || self.thread.is_finished());
        self.thread.join().unwrap()
    }

    fn cancel(self) -> Option<String> {
        self.cancel.store(true, Ordering::SeqCst);
        self.join()
    }
}

#[path = "tests/manual_review.rs"]
mod manual_review;
#[path = "tests/recovery.rs"]
mod recovery;
#[path = "tests/role_recovery.rs"]
mod role_recovery;

fn new_conversation(core: &Core, directory: &Path) -> String {
    core.store
        .create_conversation(directory.to_str().unwrap())
        .unwrap()
        .id
}

fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A reset two hours ahead, in a zone where it is about noon now.
fn reset_line() -> String {
    let now = Timestamp::now().to_zoned(TimeZone::UTC);
    let offset = 12 - i32::from(now.hour());
    // POSIX-style `Etc` names invert the sign of the offset.
    let zone = format!("Etc/GMT{:+}", -offset);
    format!("{LIMIT} · resets 2pm ({zone})")
}

#[test]
fn provider_limit_parks_and_wakes_at_reset_resuming_same_session() {
    let harness = Harness::new(ProviderKind::Claude);
    harness.refuse(1, &reset_line());
    let running = harness.start(ORCHESTRATOR);
    let turn = harness.wait_parked(ORCHESTRATOR);
    let parked = harness.core.store.parked_turn(&turn).unwrap().unwrap();
    let reset = parked.reset_at_ms.expect("a parsed reset");
    let session = parked.identity.clone().expect("a bound session");
    assert!(harness.turn(ORCHESTRATOR).unwrap().error.is_none());
    // Far past the poll interval: a known reset is waited for, not polled.
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(harness.prompts().len(), 1);

    let lead = 1_500;
    let due = reset + 200;
    harness
        .core
        .native
        .park
        .skew_ms
        .store(due - lead - store::now_ms(), Ordering::SeqCst);
    let moved = Instant::now();
    assert_eq!(running.join().as_deref(), Some("double answer"));
    assert!(
        moved.elapsed() >= Duration::from_millis(lead as u64 - 50),
        "woke before reset plus grace"
    );
    harness.assert_done(ORCHESTRATOR, &turn, 1);
    assert_eq!(
        harness.turn(ORCHESTRATOR).unwrap().session_id.as_deref(),
        Some(session.as_str())
    );
    assert_eq!(
        harness.prompts(),
        [(turn.clone(), false), (turn.clone(), true)]
    );
    assert_eq!(harness.core.store.launches(&turn).unwrap().len(), 1);
    assert_eq!(harness.count("turn_finished"), 1);
}

#[test]
fn provider_limit_without_reset_polls_until_accepted() {
    let harness = Harness::new(ProviderKind::Claude);
    harness.put(".effect", "");
    harness.refuse(3, LIMIT);
    let running = harness.start(ORCHESTRATOR);
    let turn = harness.wait_parked(ORCHESTRATOR);
    assert_eq!(running.join().as_deref(), Some("double answer"));
    harness.assert_done(ORCHESTRATOR, &turn, 3);
    assert_eq!(harness.lines(".effects"), std::slice::from_ref(&turn));
    let continued = harness
        .prompts()
        .into_iter()
        .map(|(id, continuation)| {
            assert_eq!(id, turn);
            continuation
        })
        .collect::<Vec<_>>();
    assert_eq!(continued, [false, true, true, true]);
    assert_eq!(harness.count("turn_finished"), 1);
}

#[test]
fn parked_turn_holds_through_pause_and_cancel_types_nothing_more() {
    let harness = Harness::new(ProviderKind::Claude);
    harness.refuse(1, LIMIT);
    harness
        .core
        .store
        .set_paused(&harness.conversation, false)
        .unwrap();
    let running = harness.start(ORCHESTRATOR);
    let turn = harness.wait_parked(ORCHESTRATOR);
    harness
        .core
        .store
        .set_paused(&harness.conversation, true)
        .unwrap();
    // The orchestrator is not held by pause when it starts, but its wake is.
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!(harness.status(ORCHESTRATOR), "parked");
    assert_eq!(harness.prompts().len(), 1);
    harness
        .core
        .store
        .set_paused(&harness.conversation, false)
        .unwrap();
    running.join();
    harness.assert_done(ORCHESTRATOR, &turn, 1);

    harness.refuse(1, LIMIT);
    harness
        .core
        .store
        .set_paused(&harness.conversation, false)
        .unwrap();
    *harness.core.native.park.timing.lock().unwrap() = Some(ParkTiming::new(
        Duration::from_millis(200),
        Duration::from_secs(30),
    ));
    let running = harness.start("second");
    let cancelled = harness.wait_parked("second");
    assert_eq!(running.cancel(), None);
    assert_eq!(harness.status("second"), "cancelled");
    let receipt = harness
        .core
        .store
        .park_receipt(&cancelled)
        .unwrap()
        .unwrap();
    assert_eq!(receipt.status, store::TurnStatus::Cancelled);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(harness.prompts().len(), 3);
    assert_eq!(harness.count("turn_waking"), 1);
}

#[test]
fn parked_task_waits_blocks_dependents_and_restores_its_status() {
    let harness = Harness::new(ProviderKind::Claude);
    let tasks = harness
        .core
        .store
        .add_plan(
            &harness.conversation,
            &[
                json!({"id":"inventory","title":"Inventory","acceptance_criteria":[{"id":"C1","text":"Done"}],"goal":"List inputs","change_kind":"none","kind":"analysis"}),
                json!({"id":"consumer","title":"Consumer","acceptance_criteria":[{"id":"C1","text":"Done"}],"goal":"Use inventory","change_kind":"none","kind":"analysis","depends_on":["inventory"]}),
            ],
        )
        .unwrap();
    let status = |id: &str| harness.core.store.task_by_id(id).unwrap().unwrap().status;
    for (kind, prior) in [("worker", "working"), ("reviewer", "reviewing")] {
        let mut task = tasks[0].clone();
        task.status = prior.into();
        harness.core.store.update_task(&task).unwrap();
        let consumer = status(&tasks[1].id);
        let role = format!("{kind}:{}", task.id);
        harness.refuse(1, LIMIT);
        harness
            .core
            .store
            .set_paused(&harness.conversation, false)
            .unwrap();
        *harness.core.native.park.timing.lock().unwrap() = Some(ParkTiming::new(
            Duration::from_millis(200),
            Duration::from_secs(2),
        ));
        let running = harness.start(&role);
        let turn = harness.wait_parked(&role);
        assert_eq!(status(&task.id), "waiting");
        assert_eq!(
            status(&tasks[1].id),
            consumer,
            "the dependent stays blocked"
        );
        let lock = harness.core.turn_lock(&harness.conversation, &role);
        assert!(lock.try_lock().is_err(), "no second launch of this role");
        until("the wake restores the status", || status(&task.id) == prior);
        running.join();
        assert_eq!(harness.status(&role), "done", "{:?}", harness.turn(&role));
        assert_eq!(status(&task.id), prior);
        let parked = harness.core.store.parked_turn(&turn).unwrap().unwrap();
        assert_eq!(parked.task.unwrap().prior_status, prior);
    }
}

#[test]
fn parked_turn_releases_its_slot_to_other_agents() {
    for single_agent in [true, false] {
        let harness = Harness::with(ProviderKind::Claude, single_agent, "");
        harness.refuse(1, LIMIT);
        *harness.core.native.park.timing.lock().unwrap() = Some(ParkTiming::new(
            Duration::from_millis(200),
            Duration::from_secs(8),
        ));
        let first = harness.start(ORCHESTRATOR);
        let turn = harness.wait_parked(ORCHESTRATOR);
        let second = harness.start("second");
        assert_eq!(second.join().as_deref(), Some("double answer"));
        assert_eq!(harness.status(ORCHESTRATOR), "parked", "{single_agent}");
        assert_eq!(first.join().as_deref(), Some("double answer"));
        harness.assert_done(ORCHESTRATOR, &turn, 1);
        // In serial mode the bound session made room and was resumed.
        assert_eq!(
            harness.core.store.launches(&turn).unwrap().len(),
            if single_agent { 2 } else { 1 },
        );
    }
}

#[test]
fn parked_startup_quota_sends_the_original_prompt_once_and_binds_later() {
    let harness = Harness::with(ProviderKind::Opencode, true, "");
    harness.put(".startup_limit", "error: quota exceeded\n");
    harness.put(".effect", "");
    harness.refuse(1, "error: rate limit exceeded");
    let first = harness.start(ORCHESTRATOR);
    let turn = harness.wait_parked(ORCHESTRATOR);
    let parked = harness.core.store.parked_turn(&turn).unwrap().unwrap();
    assert_eq!(parked.identity, None);
    assert_eq!(parked.original.state, SubmissionState::ProvenUnsubmitted);
    assert!(harness.prompts().is_empty());

    // Another agent runs in serial mode without ending the unbound session.
    let other = Harness::new(ProviderKind::Claude);
    let session = harness
        .core
        .native
        .get(&harness.conversation, ORCHESTRATOR)
        .unwrap()
        .unwrap();
    let spec = agent::Spec {
        provider: ProviderKind::Claude,
        binary: other.binary.clone(),
        args: vec![],
        model: None,
        effort: None,
        cwd: harness.directory.path().into(),
        runtime: harness.core.state.clone(),
        add_dirs: vec![],
        resume: None,
    };
    harness
        .core
        .native
        .prepare_scoped(&harness.core, &harness.conversation, "other", &spec, "")
        .unwrap();
    assert!(!session.exited(), "an unbound parked CLI is never ended");
    drop(session);
    harness
        .core
        .native
        .retire_role(&harness.conversation, "other")
        .unwrap();

    harness.put(".release", "");
    assert_eq!(first.join().as_deref(), Some("double answer"));
    harness.assert_done(ORCHESTRATOR, &turn, 2);
    assert_eq!(
        harness.prompts(),
        [(turn.clone(), false), (turn.clone(), true)]
    );
    assert_eq!(harness.lines(".effects"), std::slice::from_ref(&turn));
    assert_eq!(
        harness.turn(ORCHESTRATOR).unwrap().session_id.as_deref(),
        Some("ses_found")
    );
    assert_eq!(harness.core.store.launches(&turn).unwrap().len(), 1);
}

#[test]
fn parked_startup_quota_of_a_known_session_resumes_it_past_replayed_history() {
    let harness = Harness::new(ProviderKind::Claude);
    harness.start(ORCHESTRATOR).join();
    let session = harness.turn(ORCHESTRATOR).unwrap().session_id.unwrap();
    harness
        .core
        .native
        .retire_role(&harness.conversation, ORCHESTRATOR)
        .unwrap();
    harness.put(".history", &format!("> earlier prompt\n{LIMIT}\n"));
    harness.put(".startup_limit", "❯ 1. Stop and wait for limit to reset\n");
    let running = harness.start(ORCHESTRATOR);
    let turn = harness.wait_parked(ORCHESTRATOR);
    assert_eq!(harness.prompts().len(), 1);
    harness.put(".release", "");
    running.join();
    harness.assert_done(ORCHESTRATOR, &turn, 1);
    assert_eq!(harness.prompts()[1], (turn.clone(), false));
    assert_eq!(
        harness.turn(ORCHESTRATOR).unwrap().session_id,
        Some(session)
    );
}

fn codex(rollouts: &str) -> Harness {
    let harness = Harness::new(ProviderKind::Codex);
    let home = harness.directory.path().join("codex-home");
    *harness.core.native.park.codex_home.lock().unwrap() = Some(home.clone());
    harness.put(".codex_home", home.to_str().unwrap());
    harness.put(".rollouts", rollouts);
    harness.put(".effect", "");
    harness.refuse(1, "You've hit your usage limit");
    *harness.core.native.park.timing.lock().unwrap() = Some(ParkTiming::new(
        Duration::from_millis(200),
        Duration::from_secs(3),
    ));
    harness
}

#[test]
fn parked_identity_late_binds_the_session_holding_this_turn() {
    let harness = codex("late-session");
    let running = harness.start(ORCHESTRATOR);
    let turn = harness.wait_parked(ORCHESTRATOR);
    until("the identity is found", || {
        harness.turn(ORCHESTRATOR).unwrap().session_id.as_deref() == Some("late-session")
    });
    running.join();
    harness.assert_done(ORCHESTRATOR, &turn, 1);
    assert_eq!(
        harness.prompts(),
        [(turn.clone(), false), (turn.clone(), true)]
    );
    assert_eq!(harness.lines(".effects"), std::slice::from_ref(&turn));
    assert_eq!(harness.core.store.launches(&turn).unwrap().len(), 1);
}

#[test]
fn parked_identity_late_ambiguity_never_resumes_and_keeps_the_lost_turn() {
    let harness = codex("one two");
    let running = harness.start(ORCHESTRATOR);
    let turn = harness.wait_parked(ORCHESTRATOR);
    let session = harness
        .core
        .native
        .get(&harness.conversation, ORCHESTRATOR)
        .unwrap()
        .unwrap();
    session.terminal.lock().unwrap().terminate().unwrap();
    until("the loss is reported", || harness.loss_reported());
    assert_eq!(harness.status(ORCHESTRATOR), "parked");
    assert_eq!(harness.turn(ORCHESTRATOR).unwrap().session_id, None);
    assert_eq!(harness.prompts().len(), 1);
    assert_eq!(harness.core.store.launches(&turn).unwrap().len(), 1);
    drop(session);
    running.cancel();
    assert_eq!(harness.status(ORCHESTRATOR), "cancelled");
}

#[test]
fn parked_startup_fresh_claude_never_resumes_an_unused_session_id() {
    let harness = Harness::new(ProviderKind::Claude);
    harness.put(".require_used_resume", "");
    harness.put(
        ".startup_limit",
        &format!("{LIMIT}\n❯ 1. Stop and wait for limit to reset\n"),
    );
    harness.refuse(1, LIMIT);
    let running = harness.start(ORCHESTRATOR);
    let turn = harness.wait_parked(ORCHESTRATOR);
    let parked = harness.core.store.parked_turn(&turn).unwrap().unwrap();
    assert_eq!(parked.identity, None);
    assert_eq!(parked.original.state, SubmissionState::ProvenUnsubmitted);
    assert!(harness.prompts().is_empty());

    harness.put(".release", "");
    assert_eq!(running.join().as_deref(), Some("double answer"));
    harness.assert_done(ORCHESTRATOR, &turn, 2);
    assert_eq!(
        harness.prompts(),
        [(turn.clone(), false), (turn.clone(), true)]
    );
    assert!(harness.turn(ORCHESTRATOR).unwrap().session_id.is_some());
}

#[test]
fn parked_turn_pausing_during_wake_startup_holds_before_typing() {
    let harness = Harness::new(ProviderKind::Claude);
    harness.refuse(
        1,
        &format!("{LIMIT}\n❯ 1. Stop and wait for limit to reset"),
    );
    harness
        .core
        .store
        .set_paused(&harness.conversation, false)
        .unwrap();
    *harness.core.native.park.timing.lock().unwrap() = Some(ParkTiming::new(
        Duration::from_millis(200),
        Duration::from_secs(2),
    ));
    let running = harness.start(ORCHESTRATOR);
    let turn = harness.wait_parked(ORCHESTRATOR);
    // Hold the relaunched CLI before it connects so we can pause mid-startup.
    harness.put(".hold_connect", "");
    until("the relaunched CLI starts connecting", || {
        harness.file(".connecting").exists()
    });
    harness
        .core
        .store
        .set_paused(&harness.conversation, true)
        .unwrap();
    harness.put(".allow_connect", "");
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(
        harness.prompts().len(),
        1,
        "pause during wake startup must hold before typing"
    );
    harness
        .core
        .store
        .set_paused(&harness.conversation, false)
        .unwrap();
    assert_eq!(running.join().as_deref(), Some("double answer"));
    harness.assert_done(ORCHESTRATOR, &turn, 1);
    assert_eq!(
        harness.prompts(),
        [(turn.clone(), false), (turn.clone(), true)]
    );
}

#[test]
fn parked_turn_keeps_its_session_while_queued_after_a_pause_hold() {
    let harness = Harness::with(
        ProviderKind::Claude,
        true,
        r#"while os.path.exists(sys.argv[0] + ".hold_answer"):
    open(sys.argv[0] + ".holding_answer", "w").close()
    time.sleep(0.01)"#,
    );
    harness.refuse(
        1,
        &format!("{LIMIT}\n❯ 1. Stop and wait for limit to reset"),
    );
    *harness.core.native.park.timing.lock().unwrap() = Some(ParkTiming::new(
        Duration::from_millis(200),
        Duration::from_secs(2),
    ));
    let pause = |paused| {
        harness
            .core
            .store
            .set_paused(&harness.conversation, paused)
            .unwrap();
    };
    let other = new_conversation(&harness.core, harness.directory.path());
    let first = harness.start(ORCHESTRATOR);
    let turn = harness.wait_parked(ORCHESTRATOR);
    harness.put(".hold_connect", "");
    until("the relaunched CLI starts connecting", || {
        harness.file(".connecting").exists()
    });
    pause(true);
    harness.put(".allow_connect", "");

    // B takes the yielded slot and stays busy while C queues behind it.
    harness.put(".hold_answer", "");
    let busy = harness.start_in(&other, "b", SessionPolicy::Role);
    until("B holds the slot", || {
        harness.file(".holding_answer").exists()
    });
    let queued = harness.start_in(&other, "c", SessionPolicy::Role);
    until("C queues", || harness.turn_in(&other, "c").is_some());
    std::thread::sleep(Duration::from_millis(500));
    pause(false);
    std::thread::sleep(Duration::from_millis(500));
    std::fs::remove_file(harness.file(".hold_answer")).unwrap();

    assert_eq!(busy.join().as_deref(), Some("double answer"));
    assert_eq!(queued.join().as_deref(), Some("double answer"));
    assert_eq!(first.join().as_deref(), Some("double answer"));
    harness.assert_done(ORCHESTRATOR, &turn, 1);
}

#[test]
fn context_overflow_is_not_parked() {
    let harness = Harness::with(
        ProviderKind::Claude,
        false,
        "sys.stderr.write('API Error: context_length_exceeded\\n'); sys.exit(1)",
    );
    assert_eq!(harness.start(ORCHESTRATOR).join(), None);
    let turn = harness.turn(ORCHESTRATOR).unwrap();
    assert_eq!(harness.status(ORCHESTRATOR), "failed");
    assert!(harness.core.store.parked_turn(&turn.id).unwrap().is_none());
    assert_eq!(harness.count("turn_parked"), 0);
}
