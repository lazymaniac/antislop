//! A daemon start that finds parked turns: the records are written as a live
//! park writes them, then the Core is reopened on them.

use super::super::super::recover::Wait;
use super::*;
use crate::lean::agent::{self, PromptOrigin, SubmissionState};
use crate::lean::agent_tools::turn_inputs::ParkedInput;
use crate::lean::core::state::RecoveredResult;
use crate::lean::native::transport::SubmissionRecord;
use crate::lean::store::RunContext;
use crate::lean::store::parked_turns::{
    Attribution, Continuation, LaunchEvidence, ParkPolicy, ParkRequest, ParkedSpec,
};
use crate::lean::tasks::Team;
use crate::lean::{AUDITOR, COMMENT_ORCHESTRATOR, PLAN_REVIEWER, PLANNER, PLANNER_DRAFT, Startup};
use rusqlite::params;

const HOUR: i64 = 3_600_000;

/// What the earlier daemon had recorded when it stopped.
pub(super) struct Parked {
    pub(super) role: String,
    pub(super) provider: ProviderKind,
    pub(super) reset_at_ms: Option<i64>,
    pub(super) state: SubmissionState,
    pub(super) session: Option<String>,
    pub(super) inbox: Vec<u64>,
    pub(super) upto_message: u64,
    pub(super) continuation: Continuation,
    pub(super) policy: ParkPolicy,
    pub(super) cwd: Option<PathBuf>,
    pub(super) inputs: Vec<ParkedInput>,
}

pub(super) fn parked(role: &str) -> Parked {
    Parked {
        role: role.into(),
        provider: ProviderKind::Claude,
        reset_at_ms: Some(store::now_ms() + HOUR),
        state: SubmissionState::PossiblySubmitted,
        session: Some("original-session".into()),
        inbox: vec![],
        upto_message: 0,
        continuation: Continuation::Orchestration,
        policy: ParkPolicy::Role,
        cwd: None,
        inputs: vec![],
    }
}

impl Harness {
    pub(super) fn running(&self, record: &Parked, plan: Option<&str>) -> String {
        let store = &self.core.store;
        let provider = agent::name(record.provider);
        let turn = store
            .start_turn(
                &self.conversation,
                &record.role,
                provider,
                record.upto_message,
                plan,
            )
            .unwrap()
            .id;
        store
            .record_run_context(&RunContext {
                turn_id: turn.clone(),
                conversation: self.conversation.clone(),
                role: record.role.clone(),
                provider: provider.into(),
                profile: "agent".into(),
                cwd: record
                    .cwd
                    .clone()
                    .unwrap_or_else(|| self.directory.path().into()),
                add_dirs: vec![],
                provider_thread_id: None,
                provider_session_id: record.session.clone(),
            })
            .unwrap();
        if let Some(session) = &record.session {
            store.set_session(&turn, session).unwrap();
        }
        store
            .prepare_submission(&turn, "Synthetic assignment")
            .unwrap();
        if record.state != SubmissionState::ProvenUnsubmitted {
            store
                .record_submission(&SubmissionRecord {
                    turn: turn.clone(),
                    origin: PromptOrigin::Original,
                    attempt: 0,
                    state: SubmissionState::PossiblySubmitted,
                    evidence: vec![],
                    completion_receipt: None,
                })
                .unwrap();
        }
        turn
    }

    pub(super) fn park_record(&self, record: &Parked, turn: &str, claim: Option<String>) {
        self.core
            .store
            .park(&ParkRequest {
                turn: turn.into(),
                claim,
                policy: record.policy.clone(),
                session_scope: String::new(),
                spec: ParkedSpec {
                    signature: "signature".into(),
                    binary: self.binary.clone(),
                    args: vec![],
                    model: None,
                    effort: None,
                    resume: None,
                },
                attribution: Attribution {
                    upto_message: record.upto_message,
                    inbox: record.inbox.clone(),
                    ..Attribution::default()
                },
                continuation: record.continuation.clone(),
                inputs: record.inputs.clone(),
                reset_at_ms: record.reset_at_ms,
                raw_line: LIMIT.into(),
                raw_screen: format!("{LIMIT} raw screen"),
            })
            .unwrap();
    }

    /// Parks the worker of `task`, as `base` otherwise describes it.
    pub(super) fn park_worker(&self, task: &store::Task, base: Parked) -> (Parked, String) {
        let mut working = task.clone();
        working.status = "working".into();
        self.core.store.update_task(&working).unwrap();
        let record = Parked {
            role: format!("worker:{}", task.id),
            continuation: Continuation::TaskWorker {
                task: task.id.clone(),
                round: 0,
            },
            ..base
        };
        let turn = self.running(&record, Some(&task.plan_id));
        self.park_record(&record, &turn, None);
        (record, turn)
    }

    pub(super) fn fabricate(&self, record: &Parked) -> String {
        let turn = self.running(record, None);
        self.park_record(record, &turn, None);
        turn
    }

    /// Stops this daemon and starts another on the same state.
    pub(super) fn reopen(&mut self, startup: Startup) {
        let state = self.stop_daemon();
        self.start_daemon(&state, startup);
    }

    /// Returns the state directory the stopped daemon used.
    fn stop_daemon(&mut self) -> PathBuf {
        let other = Core::open(&self.directory.path().join("other"), self.config.clone()).unwrap();
        let old = std::mem::replace(&mut self.core, other);
        let weak = Arc::downgrade(&old);
        let state = old.state.clone();
        drop(old);
        until("the old daemon is gone", || weak.upgrade().is_none());
        state
    }

    fn start_daemon(&mut self, state: &Path, startup: Startup) {
        self.core = Core::open_with(state, self.config.clone(), startup).unwrap();
        *self.core.native.park.timing.lock().unwrap() = Some(ParkTiming::new(
            Duration::from_millis(200),
            Duration::from_millis(300),
        ));
    }

    pub(super) fn advance_to(&self, at_ms: i64) {
        self.core
            .native
            .park
            .skew_ms
            .store(at_ms - store::now_ms(), Ordering::SeqCst);
    }

    fn turn_status(&self, turn: &str) -> store::TurnStatus {
        self.core.store.turn_by_id(turn).unwrap().unwrap().status
    }

    fn settled(&self, turn: &str) -> store::TurnStatus {
        until("the park settles", || {
            self.core.store.park_receipt(turn).unwrap().is_some()
        });
        until("the wait is released", || !self.core.busy());
        self.turn_status(turn)
    }

    /// Long enough for a waiter to have acted if it were going to.
    fn assert_still_parked(&self, turn: &str) {
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(self.turn_status(turn), store::TurnStatus::Parked);
        assert!(self.prompts().is_empty(), "{:?}", self.prompts());
    }

    pub(super) fn task(&self, title: &str) -> Vec<store::Task> {
        self.core
            .store
            .add_plan(
                &self.conversation,
                &[
                    json!({"id":title,"title":title,"acceptance_criteria":[{"id":"C1","text":"Done"}],"goal":"List inputs","change_kind":"none","kind":"analysis"}),
                    json!({"id":"other","title":"Other","acceptance_criteria":[{"id":"C1","text":"Done"}],"goal":"List more","change_kind":"none","kind":"analysis"}),
                ],
            )
            .unwrap()
    }
}

#[test]
fn parked_recovery_lifecycle_keeps_the_original_turn_until_reset_and_grace() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let record = parked(ORCHESTRATOR);
    let reset = record.reset_at_ms.unwrap();
    let turn = harness.fabricate(&record);
    harness.reopen(Startup::Resume);

    let saved = harness.core.store.parked_turn(&turn).unwrap().unwrap();
    assert_eq!(saved.stage, ParkStage::Parked);
    assert_eq!(saved.identity.as_deref(), Some("original-session"));
    assert_eq!(saved.reset_at_ms, Some(reset));
    assert_eq!(harness.count("turn_finished"), 0);
    assert!(harness.core.busy(), "the recovered wait is an operation");
    harness.advance_to(reset - 1_000);
    harness.assert_still_parked(&turn);

    harness.advance_to(reset + 200);
    assert_eq!(harness.settled(&turn), store::TurnStatus::Done);
    assert_eq!(harness.prompts(), [(turn.clone(), true)]);
    assert_eq!(harness.count("turn_waking"), 1);
    assert_eq!(harness.count("turn_finished"), 1);
}

#[test]
fn parked_recovery_lifecycle_settles_an_interrupted_claim_once() {
    for result in [false, true] {
        let mut harness = Harness::new(ProviderKind::Claude);
        let record = parked(ORCHESTRATOR);
        let turn = harness.fabricate(&record);
        harness.core.store.claim_parked(&turn).unwrap().unwrap();
        if result {
            harness
                .core
                .store
                .db()
                .execute(
                    "INSERT INTO agent_results(turn_id,result) VALUES(?1,'{}')",
                    [&turn],
                )
                .unwrap();
        }
        harness.reopen(Startup::Resume);
        if !result {
            assert_eq!(harness.turn_status(&turn), store::TurnStatus::Parked);
            harness.advance_to(record.reset_at_ms.unwrap() + 200);
        }
        assert_eq!(harness.settled(&turn), store::TurnStatus::Done);
        assert_eq!(harness.prompts().len(), usize::from(!result));
        assert_eq!(harness.count("turn_finished"), 1);

        harness.reopen(Startup::Resume);
        assert_eq!(harness.turn_status(&turn), store::TurnStatus::Done);
        assert_eq!(harness.count("turn_finished"), 1);
        assert!(!harness.core.busy());
    }
}

#[test]
fn parked_recovery_lifecycle_reparks_under_the_original_owner() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let record = parked(ORCHESTRATOR);
    let turn = harness.fabricate(&record);
    harness.refuse(1, LIMIT);
    harness.reopen(Startup::Resume);
    harness.advance_to(record.reset_at_ms.unwrap() + 200);
    assert_eq!(harness.settled(&turn), store::TurnStatus::Done);
    let saved = harness.core.store.parked_turn(&turn).unwrap().unwrap();
    assert_eq!((saved.stage, saved.attempts), (ParkStage::Settled, 2));
    assert_eq!(
        harness.prompts(),
        [(turn.clone(), true), (turn.clone(), true)]
    );
    assert_eq!(harness.count("turn_finished"), 1);
}

#[test]
fn parked_recovery_lifecycle_excludes_only_the_exact_scope() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let tasks = harness.task("held");
    for task in &tasks {
        let mut task = task.clone();
        task.status = "working".into();
        harness.core.store.update_task(&task).unwrap();
    }
    let worker = parked(&format!("worker:{}", tasks[0].id));
    let held = harness.running(&worker, Some(&tasks[0].plan_id));
    harness.park_record(&worker, &held, None);
    let other = harness.running(
        &parked(&format!("worker:{}", tasks[1].id)),
        Some(&tasks[1].plan_id),
    );
    let reviewer = harness.running(&parked("second"), None);
    harness.owe_answer();
    harness.reopen(Startup::Resume);
    until("the answer is replayed", || {
        !harness
            .core
            .delivered_answers_pending(&harness.conversation)
            .unwrap()
    });
    assert_eq!(harness.turn(&worker.role).unwrap().id, held);

    assert_eq!(harness.turn_status(&held), store::TurnStatus::Parked);
    for turn in [&other, &reviewer] {
        assert_eq!(harness.turn_status(turn), store::TurnStatus::Interrupted);
    }
    let task = |index: usize| {
        harness
            .core
            .store
            .task_by_id(&tasks[index].id)
            .unwrap()
            .unwrap()
    };
    assert_eq!(task(0).status, "waiting");
    assert_eq!(task(1).status, "queued");
    assert!(harness.core.task_park_recovering(&tasks[0].id));
    assert!(!harness.core.task_park_recovering(&tasks[1].id));
    assert!(harness.core.activity.task_running(&tasks[0].id));
    let conversation = &harness.conversation;
    assert!(harness.core.park_recovering(conversation, &worker.role));
    assert!(
        !harness
            .core
            .recovered_park_holds_orchestration(conversation)
    );
}

/// A recovery is registered shortly before its thread takes the role.
#[test]
fn parked_recovery_lifecycle_goes_before_a_new_turn_of_its_role() {
    let harness = Harness::new(ProviderKind::Claude);
    let turn = harness.fabricate(&parked(ORCHESTRATOR));
    let store = &harness.core.store;
    let record = store.parked_turn(&turn).unwrap().unwrap();
    let _wait = Wait::register(&harness.core, &record).unwrap();

    let next = harness.start(ORCHESTRATOR);
    harness.assert_still_parked(&turn);
    let stopped = store::TurnStatus::Cancelled;
    store.finish_parked(&turn, None, stopped, None).unwrap();
    assert_eq!(next.join().as_deref(), Some("double answer"));
}

#[test]
fn parked_recovery_lifecycle_gates_every_orchestration_wake() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let turn = harness.fabricate(&parked(ORCHESTRATOR));
    harness
        .core
        .store
        .add_message(&harness.conversation, "user", "another request")
        .unwrap();
    let cut_off = harness.running(&parked(COMMENT_ORCHESTRATOR), None);
    harness.queue_mail(ORCHESTRATOR);
    harness.reopen(Startup::Resume);
    assert_eq!(
        harness.turn_status(&cut_off),
        store::TurnStatus::Interrupted
    );
    harness.core.wake(&harness.conversation);
    harness.core.pause(&harness.conversation, false).unwrap();
    harness.assert_still_parked(&turn);
    let last = harness.turn(ORCHESTRATOR).unwrap();
    assert_eq!(last.id, turn, "no second orchestrator turn");
    assert!(harness.core.activity.running.lock().unwrap().is_empty());
}

#[test]
fn parked_recovery_cancel_settles_once_after_reopen_and_hold() {
    for startup in [Startup::Resume, Startup::Hold] {
        let mut harness = Harness::new(ProviderKind::Claude);
        let tasks = harness.task("held");
        let mut task = tasks[0].clone();
        task.status = "working".into();
        harness.core.store.update_task(&task).unwrap();
        let record = parked(&format!("worker:{}", task.id));
        let turn = harness.running(&record, Some(&task.plan_id));
        harness.park_record(&record, &turn, None);
        harness.reopen(startup);
        assert!(!harness.core.store.paused(&harness.conversation).unwrap());
        harness.core.cancel(&harness.conversation);
        harness.core.cancel(&harness.conversation);
        assert_eq!(harness.settled(&turn), store::TurnStatus::Cancelled);
        let task = harness.core.store.task_by_id(&task.id).unwrap().unwrap();
        assert_eq!(task.status, "cancelled");
        assert_eq!(harness.count("turn_finished"), 1);
        assert_eq!(harness.count("turn_waking"), 0);
        assert!(!harness.core.activity.task_running(&task.id));
        assert!(
            harness
                .core
                .store
                .unsettled_parks(None, None, None)
                .unwrap()
                .is_empty()
        );
        assert!(harness.prompts().is_empty());
    }
}

#[test]
fn parked_recovery_cancel_and_pause_during_slot_contention() {
    for cancel in [true, false] {
        let mut harness = Harness::new(ProviderKind::Claude);
        harness.config.policy.single_agent = true;
        let record = parked(ORCHESTRATOR);
        let turn = harness.fabricate(&record);
        harness.reopen(Startup::Resume);
        let slot = harness
            .core
            .execution
            .enter("occupant", "elsewhere", "worker", &AtomicBool::new(false))
            .unwrap();
        harness.advance_to(record.reset_at_ms.unwrap() + 200);
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(harness.turn_status(&turn), store::TurnStatus::Parked);
        if cancel {
            harness.core.cancel(&harness.conversation);
            assert_eq!(harness.settled(&turn), store::TurnStatus::Cancelled);
            drop(slot);
        } else {
            harness
                .core
                .store
                .set_paused(&harness.conversation, true)
                .unwrap();
            drop(slot);
            harness.assert_still_parked(&turn);
            harness.core.pause(&harness.conversation, false).unwrap();
            assert_eq!(harness.settled(&turn), store::TurnStatus::Done);
        }
        assert_eq!(harness.prompts().len(), usize::from(!cancel));
    }
}

#[test]
fn parked_recovery_identity_delivers_an_unsubmitted_original_once() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let record = Parked {
        state: SubmissionState::ProvenUnsubmitted,
        session: None,
        ..parked(ORCHESTRATOR)
    };
    let turn = harness.fabricate(&record);
    harness.reopen(Startup::Resume);
    harness.advance_to(record.reset_at_ms.unwrap() + 200);
    assert_eq!(harness.settled(&turn), store::TurnStatus::Done);
    assert_eq!(harness.prompts(), [(turn.clone(), false)]);
    assert!(harness.turn(ORCHESTRATOR).unwrap().session_id.is_some());
}

#[test]
fn parked_recovery_identity_recovers_only_an_unambiguous_recorded_session() {
    for (candidates, recovered) in [
        (vec!["late"], true),
        (vec!["one", "two"], false),
        (vec![], false),
    ] {
        let mut harness = Harness::new(ProviderKind::Claude);
        let record = Parked {
            session: None,
            ..parked(ORCHESTRATOR)
        };
        let turn = harness.running(&record, None);
        for (index, candidate) in candidates.iter().enumerate() {
            let found = LaunchEvidence {
                invocation: index.to_string(),
                metadata: vec![format!("session:{candidate}")],
                ..LaunchEvidence::default()
            };
            insert_launch(&harness, &turn, &found);
        }
        harness.park_record(&record, &turn, None);
        harness.reopen(Startup::Resume);
        harness.advance_to(record.reset_at_ms.unwrap() + 200);
        if recovered {
            assert_eq!(harness.settled(&turn), store::TurnStatus::Done);
            assert_eq!(harness.prompts(), [(turn.clone(), true)]);
            let session = harness.turn(ORCHESTRATOR).unwrap().session_id;
            assert_eq!(session.as_deref(), Some("late"));
            continue;
        }
        until("the diagnostic is shown", || {
            harness
                .core
                .store
                .events_since(&harness.conversation, 0, 500)
                .unwrap()
                .iter()
                .any(|event| {
                    let text = event.payload.to_string();
                    text.contains("could not be identified") && text.contains("raw screen")
                })
        });
        harness.assert_still_parked(&turn);
        assert_eq!(
            harness.core.store.launches(&turn).unwrap().len(),
            candidates.len()
        );
        assert_eq!(
            harness.start("second").join().as_deref(),
            Some("double answer")
        );
        harness.core.cancel(&harness.conversation);
        assert_eq!(harness.settled(&turn), store::TurnStatus::Cancelled);
        assert_eq!(harness.prompts().len(), 1);
    }
}

impl Harness {
    fn owe_answer(&self) {
        self.core
            .store
            .db()
            .execute_batch(&format!(
                "PRAGMA foreign_keys=OFF;
                 INSERT INTO agent_answer_receipts VALUES('request','{}','signature','{{}}',1);
                 PRAGMA foreign_keys=ON;",
                self.conversation
            ))
            .unwrap();
    }

    pub(super) fn queue_mail(&self, role: &str) -> u64 {
        let mail = store::Mail {
            id: 0,
            created_ms: 0,
            delivered_turn: None,
            delivered_ms: None,
            sender: "user".into(),
            recipient: role.into(),
            kind: "guidance".into(),
            text: "Look again".into(),
            state: "queued".into(),
        };
        self.core
            .store
            .add_mail(&self.conversation, role, &mail)
            .unwrap();
        self.core
            .store
            .pending_mail(&self.conversation, role)
            .unwrap()[0]
            .id
    }
}

#[test]
fn parked_recovery_lifecycle_finishes_the_cleanup_after_a_receipt() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let mail = harness.queue_mail(ORCHESTRATOR);
    let record = Parked {
        inbox: vec![mail],
        ..parked(ORCHESTRATOR)
    };
    let turn = harness.fabricate(&record);
    let claim = harness.core.store.claim_parked(&turn).unwrap().unwrap();
    harness
        .core
        .store
        .finish_parked(&turn, Some(&claim.token), store::TurnStatus::Done, None)
        .unwrap();
    for _ in 0..2 {
        harness.reopen(Startup::Resume);
        assert!(
            harness
                .core
                .store
                .pending_mail(&harness.conversation, ORCHESTRATOR)
                .unwrap()
                .is_empty()
        );
        assert_eq!(harness.turn_status(&turn), store::TurnStatus::Done);
        assert_eq!(harness.count("turn_finished"), 1);
        assert_eq!(harness.count("mail_delivered"), 1);
    }
    assert!(harness.prompts().is_empty());
}

#[test]
fn parked_recovery_lifecycle_pending_mail_starts_no_duplicate_review() {
    for startup in [Startup::Resume, Startup::Hold] {
        let mut harness = Harness::new(ProviderKind::Claude);
        let turn = harness.fabricate(&parked(PLAN_REVIEWER));
        harness.queue_mail(PLAN_REVIEWER);
        harness.reopen(startup);
        harness.core.pause(&harness.conversation, false).unwrap();
        harness
            .core
            .resume_agent_reviews(&harness.conversation)
            .unwrap();
        harness.assert_still_parked(&turn);
        assert_eq!(harness.turn(PLAN_REVIEWER).unwrap().id, turn);
        assert_eq!(
            harness.count("notice"),
            usize::from(startup == Startup::Hold)
        );
        harness.core.cancel(&harness.conversation);
        assert_eq!(harness.settled(&turn), store::TurnStatus::Cancelled);
    }
}

#[test]
fn parked_recovery_cancel_is_available_while_the_daemon_accepts_no_work() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let turn = harness.fabricate(&parked(ORCHESTRATOR));
    std::fs::write(harness.directory.path().join("state/stopped"), []).unwrap();
    harness.reopen(Startup::Resume);
    assert!(!harness.core.busy(), "nothing waits in a stopped runtime");
    harness.core.restore_parks().unwrap();
    assert_eq!(harness.turn_status(&turn), store::TurnStatus::Parked);
    let error = harness
        .core
        .turn(
            TurnSetup {
                session_policy: SessionPolicy::Role,
                conversation: &harness.conversation,
                plan_id: None,
                role: ORCHESTRATOR.into(),
                profile: harness
                    .config
                    .resolve_chain(WorkKind::Orchestration, RoleKind::Orchestrator),
                cwd: harness.directory.path().into(),
                add_dirs: vec![],
                upto_message: 0,
                recovery_origin: None,
                assignment: None,
                review_generation: None,
            },
            &AtomicBool::new(false),
            |_, _| Ok("Synthetic assignment".into()),
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("parked"), "{error}");
    harness.core.cancel(&harness.conversation);
    assert_eq!(harness.turn_status(&turn), store::TurnStatus::Cancelled);
    assert_eq!(harness.count("turn_finished"), 1);
}

#[test]
fn parked_recovery_lifecycle_requeues_the_task_of_a_finished_worker() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let tasks = harness.task("held");
    let mut task = tasks[0].clone();
    task.status = "working".into();
    harness.core.store.update_task(&task).unwrap();
    let record = parked(&format!("worker:{}", task.id));
    let turn = harness.running(&record, Some(&task.plan_id));
    harness.park_record(&record, &turn, None);
    harness.reopen(Startup::Resume);
    harness.advance_to(record.reset_at_ms.unwrap() + 200);
    assert_eq!(harness.settled(&turn), store::TurnStatus::Done);
    let status = || {
        harness
            .core
            .store
            .task_by_id(&task.id)
            .unwrap()
            .unwrap()
            .status
    };
    until("the finished task is queued", || status() == "queued");
    assert_eq!(harness.prompts(), [(turn.clone(), true)]);
}

/// A parked Codex orchestrator turn whose session was not learned.
fn park_unlearned_codex(harness: &Harness, cwd: Option<PathBuf>) -> String {
    let record = Parked {
        provider: ProviderKind::Codex,
        session: None,
        cwd,
        ..parked(ORCHESTRATOR)
    };
    let turn = harness.running(&record, None);
    record_earlier_launch(harness, &turn);
    harness.park_record(&record, &turn, None);
    turn
}

/// A launch by an earlier daemon that learned no session.
fn record_earlier_launch(harness: &Harness, turn: &str) {
    harness
        .core
        .store
        .record_launch(turn, &LaunchEvidence::default())
        .unwrap_err();
    let earlier = LaunchEvidence {
        invocation: "earlier".into(),
        ..LaunchEvidence::default()
    };
    insert_launch(harness, turn, &earlier);
}

/// Writes a launch as an earlier daemon recorded it.
fn insert_launch(harness: &Harness, turn: &str, evidence: &LaunchEvidence) {
    harness
        .core
        .store
        .db()
        .execute(
            "INSERT INTO turn_launches(turn_id,evidence,recorded_ms) VALUES(?1,?2,0)",
            [turn, &serde_json::to_string(evidence).unwrap()],
        )
        .unwrap();
}

/// The file Codex keeps below `home` for session `id`, run in `cwd`.
fn write_rollout(home: &Path, id: &str, cwd: &Path, prompt: &str) {
    let sessions = home.join("sessions/2026/01/02");
    std::fs::create_dir_all(&sessions).unwrap();
    let meta = json!({"type":"session_meta","payload":{"id":id,"cwd":cwd}});
    std::fs::write(
        sessions.join(format!("rollout-{id}.jsonl")),
        format!("{meta}\n{prompt}\n"),
    )
    .unwrap();
}

#[test]
fn parked_recovery_identity_finds_the_codex_rollout_holding_the_turn() {
    let mut harness = Harness::new(ProviderKind::Codex);
    let turn = park_unlearned_codex(&harness, None);
    let home = harness.directory.path().join("codex-home");
    let cwd = harness.directory.path().canonicalize().unwrap();
    write_rollout(&home, "rollout-session", &cwd, &turn);
    harness.reopen(Startup::Resume);
    *harness.core.native.park.codex_home.lock().unwrap() = Some(home);
    until("the rollout identity is bound", || {
        harness.turn(ORCHESTRATOR).unwrap().session_id.as_deref() == Some("rollout-session")
    });
    harness.assert_still_parked(&turn);
    harness.core.cancel(&harness.conversation);
    assert_eq!(harness.settled(&turn), store::TurnStatus::Cancelled);
}

#[test]
fn parked_recovery_lifecycle_delivers_orchestrator_reply_and_retained_result() {
    for retained in [false, true] {
        let mut harness = Harness::new(ProviderKind::Claude);
        let seq = harness
            .core
            .store
            .add_message(&harness.conversation, "user", "please answer me")
            .unwrap()
            .seq;
        let record = Parked {
            upto_message: seq,
            ..parked(ORCHESTRATOR)
        };
        let turn = harness.fabricate(&record);
        if retained {
            harness.core.store.claim_parked(&turn).unwrap().unwrap();
            harness
                .core
                .store
                .db()
                .execute(
                    "INSERT INTO agent_results(turn_id,result) VALUES(?1,?2)",
                    params![
                        &turn,
                        json!({"type":"report","text":"retained answer"}).to_string()
                    ],
                )
                .unwrap();
        }
        harness.reopen(Startup::Resume);
        if !retained {
            harness.advance_to(record.reset_at_ms.unwrap() + 200);
        }
        assert_eq!(harness.settled(&turn), store::TurnStatus::Done);
        let messages = harness
            .core
            .store
            .messages_by(&harness.conversation, ORCHESTRATOR, 0)
            .unwrap();
        let expected = if retained {
            "retained answer"
        } else {
            "double answer"
        };
        assert!(
            messages.iter().any(|message| message.text == expected),
            "messages={messages:?}"
        );
        assert!(
            harness
                .core
                .unanswered(&harness.conversation)
                .unwrap()
                .is_none()
        );
        assert_eq!(harness.prompts().len(), usize::from(!retained));
    }
}

#[test]
fn parked_recovery_cancel_starts_no_turn_for_queued_message() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let turn = harness.fabricate(&parked(ORCHESTRATOR));
    harness
        .core
        .store
        .add_message(&harness.conversation, "user", "queued while parked")
        .unwrap();
    harness.reopen(Startup::Resume);
    harness.core.cancel(&harness.conversation);
    assert_eq!(harness.settled(&turn), store::TurnStatus::Cancelled);
    std::thread::sleep(Duration::from_millis(700));
    assert!(harness.prompts().is_empty(), "{:?}", harness.prompts());
    assert_eq!(harness.turn(ORCHESTRATOR).unwrap().id, turn);
    assert!(harness.core.activity.running.lock().unwrap().is_empty());
}

#[test]
fn parked_recovery_lifecycle_reuses_recovered_task_reviewer_verdict() {
    for receipt in [false, true] {
        reuses_recovered_task_reviewer_verdict(receipt);
    }
}

fn reuses_recovered_task_reviewer_verdict(receipt: bool) {
    let verdict = json!({
        "type": "review",
        "report": "verified",
        "verdict": {
            "approved": true,
            "findings": [],
            "coverage": {
                "goal": {"status": "ok", "note": "checked"},
                "C1": {"status": "ok", "note": "checked"},
                "R086": {"status": "ok", "note": "checked"},
                "R087": {"status": "ok", "note": "checked"},
                "R241": {"status": "ok", "note": "checked"},
                "R243": {"status": "ok", "note": "checked"},
                "R244": {"status": "ok", "note": "checked"},
                "H011": {"status": "ok", "note": "checked"}
            }
        }
    })
    .to_string();
    let mut harness = Harness::new(ProviderKind::Claude);
    let mut task = harness.accepted_task();
    let worker_role = format!("worker:{}", task.id);
    let worker_turn = harness
        .core
        .store
        .start_turn(
            &harness.conversation,
            &worker_role,
            "claude",
            0,
            Some(&task.plan_id),
        )
        .unwrap()
        .id;
    harness
        .core
        .store
        .db()
        .execute(
            "UPDATE turn_scopes SET round=1 WHERE turn_id=?1",
            [&worker_turn],
        )
        .unwrap();
    harness
        .core
        .store
        .db()
        .execute(
            "INSERT OR REPLACE INTO turn_inputs(turn_id,generation) VALUES(?1,0)",
            [&worker_turn],
        )
        .unwrap();
    let completed = json!({
        "type": "completed",
        "report": "worker report",
        "summary": "done"
    })
    .to_string();
    harness
        .core
        .store
        .db()
        .execute(
            "INSERT INTO agent_results(turn_id,result) VALUES(?1,?2)",
            params![&worker_turn, &completed],
        )
        .unwrap();
    harness
        .core
        .store
        .finish_turn(&worker_turn, store::TurnStatus::Done, None)
        .unwrap();
    task.status = "reviewing".into();
    task.round = 1;
    task.report = Some("worker report".into());
    harness.core.store.update_task(&task).unwrap();

    let reviewer_role = format!("reviewer:{}", task.id);
    let record = Parked {
        continuation: Continuation::TaskReview {
            task: task.id.clone(),
            round: 1,
        },
        ..parked(&reviewer_role)
    };
    let turn = harness.running(&record, Some(&task.plan_id));
    harness.park_record(&record, &turn, None);
    let claim = harness.core.store.claim_parked(&turn).unwrap().unwrap();
    harness
        .core
        .store
        .db()
        .execute(
            "INSERT INTO agent_results(turn_id,result) VALUES(?1,?2)",
            params![&turn, &verdict],
        )
        .unwrap();
    if receipt {
        harness
            .core
            .store
            .finish_parked(&turn, Some(&claim.token), store::TurnStatus::Done, None)
            .unwrap();
    }
    harness.reopen(Startup::Resume);
    until("the reviewed task is approved", || {
        harness
            .core
            .store
            .task_by_id(&task.id)
            .unwrap()
            .unwrap()
            .status
            == "approved"
    });
    assert_eq!(harness.turn_status(&turn), store::TurnStatus::Done);
    assert_eq!(harness.turn(&reviewer_role).unwrap().id, turn);
    assert_eq!(harness.turn(&worker_role).unwrap().id, worker_turn);
    until("the applied verdict is recorded", || harness.owed() == 0);
    harness.core.cancel(&harness.conversation);
    harness.idle();
}

#[test]
fn parked_recovery_lifecycle_ignores_failed_park_for_stale_generation() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let tasks = harness.task("held");
    let mut task = tasks[0].clone();
    task.status = "working".into();
    harness.core.store.update_task(&task).unwrap();
    let record = Parked {
        continuation: Continuation::TaskWorker {
            task: task.id.clone(),
            round: 1,
        },
        ..parked(&format!("worker:{}", task.id))
    };
    let turn = harness.running(&record, Some(&task.plan_id));
    harness.park_record(&record, &turn, None);
    harness
        .core
        .store
        .db()
        .execute(
            "INSERT INTO task_inputs(task_id,generation) VALUES(?1,1)
             ON CONFLICT(task_id) DO UPDATE SET generation=1",
            [&task.id],
        )
        .unwrap();
    harness
        .core
        .store
        .db()
        .execute("UPDATE tasks SET status='queued' WHERE id=?1", [&task.id])
        .unwrap();
    harness.reopen(Startup::Resume);
    harness.advance_to(record.reset_at_ms.unwrap() + 200);
    assert_eq!(harness.settled(&turn), store::TurnStatus::Failed);
    let latest = harness.core.store.task_by_id(&task.id).unwrap().unwrap();
    assert_eq!(latest.input_generation, 1);
    assert_eq!(latest.status, "queued");
}

/// What a daemon left that stopped right after `record` settled as done with
/// `result`, before its caller stored anything.
fn stop_after_receipt(harness: &Harness, record: &Parked, result: &Value) -> String {
    let turn = harness.fabricate(record);
    settle_with(harness, &turn, result);
    turn
}

pub(super) fn settle_with(harness: &Harness, turn: &str, result: &Value) {
    let store = &harness.core.store;
    let claim = store.claim_parked(turn).unwrap().unwrap();
    store
        .db()
        .execute(
            "INSERT INTO agent_results(turn_id,result) VALUES(?1,?2)",
            [turn, &result.to_string()],
        )
        .unwrap();
    store
        .finish_parked(turn, Some(&claim.token), store::TurnStatus::Done, None)
        .unwrap();
}

impl Harness {
    /// The only task of an accepted plan in execution.
    pub(super) fn accepted_task(&self) -> store::Task {
        let store = &self.core.store;
        let task = store
            .add_plan(
                &self.conversation,
                &[json!({
                    "id": "only",
                    "title": "Only",
                    "acceptance_criteria": [{"id": "C1", "text": "Done"}],
                    "goal": "List inputs",
                    "change_kind": "none",
                    "kind": "analysis"
                })],
            )
            .unwrap()
            .remove(0);
        self.accept(&task.plan_id);
        task
    }

    /// Puts `plan` of this conversation into execution.
    pub(super) fn accept(&self, plan: &str) {
        let store = &self.core.store;
        store
            .interview_summary(&self.conversation, "summary", 0)
            .unwrap();
        store
            .db()
            .execute(
                "UPDATE session_workflow SET phase='execution' WHERE conversation_id=?1",
                [&self.conversation],
            )
            .unwrap();
        let scope = store.create_scope(&self.conversation, "scope").unwrap();
        store
            .bind_plan_scope(&self.conversation, plan, &scope.id)
            .unwrap();
        store.queue_plan(&self.conversation, plan).unwrap();
    }

    /// An audit of an approved plan that settled before anyone applied it.
    fn settled_audit(&self) -> String {
        let mut task = self.accepted_task();
        task.status = "approved".into();
        task.report = Some("worker report".into());
        self.core.store.update_task(&task).unwrap();
        let record = Parked {
            continuation: Continuation::Audit {
                plan: task.plan_id.clone(),
            },
            ..parked(AUDITOR)
        };
        let turn = self.running(&record, Some(&task.plan_id));
        self.park_record(&record, &turn, None);
        settle_with(
            self,
            &turn,
            &json!({"type":"review","approved":true,"findings":[],"coverage":{},"report":"audited"}),
        );
        turn
    }

    /// Waits for the plan runner to own the audit; the caller blocks its
    /// next step through the source lock.
    fn until_audit_taken(&self) {
        until("the plan runner took the audit", || {
            let activity = &self.core.activity;
            activity.plan_running(&self.conversation)
                && activity.operations.lock().unwrap().is_empty()
                && activity.recovered_results.lock().unwrap().is_empty()
        });
    }

    fn asked(&self, text: &str) -> u64 {
        self.core
            .store
            .add_message(&self.conversation, "user", text)
            .unwrap()
            .seq
    }

    fn said(&self, author: &str) -> Vec<String> {
        self.core
            .store
            .messages_by(&self.conversation, author, 0)
            .unwrap()
            .into_iter()
            .map(|message| message.text)
            .collect()
    }

    fn fail_publication(&mut self) {
        self.core
            .store
            .db()
            .execute_batch(
                "CREATE TRIGGER refuse BEFORE INSERT ON events WHEN NEW.kind='plan_report_published'
                 BEGIN SELECT RAISE(ABORT,'injected store failure'); END;",
            )
            .unwrap();
        self.reopen(Startup::Resume);
        self.until_store_failure_shown();
        self.idle();
    }

    fn allow_publication(&self) {
        let db = self.core.store.db();
        db.execute_batch("DROP TRIGGER refuse").unwrap();
    }

    fn until_store_failure_shown(&self) {
        until("the failure is shown", || {
            let events = self
                .core
                .store
                .events_since(&self.conversation, 0, 500)
                .unwrap();
            events.iter().any(|event| {
                event.kind == "notice"
                    && event.payload.to_string().contains("injected store failure")
            })
        });
    }

    pub(super) fn owed(&self) -> i64 {
        self.core
            .store
            .db()
            .query_row("SELECT count(*) FROM parked_continuations", [], |row| {
                row.get(0)
            })
            .unwrap()
    }

    fn idle(&self) {
        until("the recovered work ends", || {
            !self.core.busy() && self.core.is_idle(&self.conversation)
        });
    }
}

#[test]
fn parked_recovery_lifecycle_applies_a_retained_reply_after_its_receipt() {
    for startup in [Startup::Resume, Startup::Hold] {
        let mut harness = Harness::new(ProviderKind::Claude);
        let mail = harness.queue_mail(ORCHESTRATOR);
        let record = Parked {
            inbox: vec![mail],
            upto_message: harness.asked("please answer me"),
            ..parked(ORCHESTRATOR)
        };
        let reply = json!({"type":"report","text":"retained answer"});
        let turn = stop_after_receipt(&harness, &record, &reply);
        assert_eq!(harness.owed(), 1);
        harness.reopen(startup);
        if startup == Startup::Hold {
            std::thread::sleep(Duration::from_millis(300));
            assert!(harness.said(ORCHESTRATOR).is_empty(), "paused");
            harness.core.pause(&harness.conversation, false).unwrap();
        }
        until("the reply is delivered", || harness.owed() == 0);
        harness.idle();
        for _ in 0..2 {
            assert_eq!(harness.said(ORCHESTRATOR), ["retained answer"]);
            assert_eq!(harness.turn(ORCHESTRATOR).unwrap().id, turn);
            assert_eq!(harness.turn_status(&turn), store::TurnStatus::Done);
            assert_eq!(harness.count("turn_finished"), 1);
            assert_eq!(harness.count("mail_delivered"), 1);
            harness.reopen(Startup::Resume);
            harness.idle();
        }
        assert!(harness.prompts().is_empty());
    }
}

#[test]
fn parked_recovery_lifecycle_never_applies_a_stored_reply_twice() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let record = Parked {
        upto_message: harness.asked("please answer me"),
        ..parked(ORCHESTRATOR)
    };
    let reply = json!({"type":"report","text":"retained answer"});
    stop_after_receipt(&harness, &record, &reply);
    harness
        .core
        .store
        .add_message(&harness.conversation, ORCHESTRATOR, "retained answer")
        .unwrap();
    harness.reopen(Startup::Resume);
    harness.idle();
    assert_eq!(harness.said(ORCHESTRATOR), ["retained answer"]);
    assert_eq!(harness.owed(), 0);

    let question = json!({"id":"q1","context":"Scope","question":"Which one?",
        "options":[{"label":"A"},{"label":"B"}]});
    let mut harness = Harness::new(ProviderKind::Claude);
    let record = Parked {
        upto_message: harness.asked("please ask me"),
        ..parked(ORCHESTRATOR)
    };
    stop_after_receipt(
        &harness,
        &record,
        &json!({"type":"question","question":question}),
    );
    harness
        .core
        .store
        .ask_interview_question(
            &harness.conversation,
            &serde_json::from_value(question).unwrap(),
        )
        .unwrap();
    harness.reopen(Startup::Resume);
    until("the reply is delivered", || harness.owed() == 0);
    harness.idle();
    assert_eq!(harness.count("interview_question"), 1);
    assert_eq!(harness.said(ORCHESTRATOR).len(), 1);
    assert!(harness.prompts().is_empty());
}

#[test]
fn parked_recovery_lifecycle_keeps_a_failed_continuation_for_the_next_start() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let record = Parked {
        upto_message: harness.asked("please answer me"),
        ..parked(ORCHESTRATOR)
    };
    let reply = json!({"type":"report","text":"retained answer"});
    stop_after_receipt(&harness, &record, &reply);
    harness
        .core
        .store
        .db()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE INSERT ON messages WHEN NEW.author='orchestrator'
             BEGIN SELECT RAISE(ABORT,'injected store failure'); END;",
        )
        .unwrap();
    harness.reopen(Startup::Resume);
    harness.until_store_failure_shown();
    harness.idle();
    assert_eq!(harness.owed(), 1);
    harness
        .core
        .store
        .db()
        .execute_batch("DROP TRIGGER refuse")
        .unwrap();
    harness.reopen(Startup::Resume);
    until("the reply is delivered", || harness.owed() == 0);
    harness.idle();
    assert_eq!(harness.said(ORCHESTRATOR), ["retained answer"]);
    assert!(harness.prompts().is_empty());
}

#[test]
fn parked_recovery_cancel_after_the_receipt_drops_the_reply_for_good() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let record = Parked {
        upto_message: harness.asked("please answer me"),
        ..parked(ORCHESTRATOR)
    };
    let reply = json!({"type":"report","text":"retained answer"});
    let turn = stop_after_receipt(&harness, &record, &reply);
    harness.asked("queued while parked");
    harness.reopen(Startup::Hold);
    assert!(harness.core.busy());
    harness.core.cancel(&harness.conversation);
    harness.idle();
    assert_eq!(harness.owed(), 0);
    for _ in 0..2 {
        assert!(harness.said(ORCHESTRATOR).is_empty());
        assert_eq!(harness.turn(ORCHESTRATOR).unwrap().id, turn);
        assert_eq!(harness.count("turn_finished"), 1);
        assert!(harness.prompts().is_empty());
        harness.reopen(Startup::Hold);
        harness.idle();
    }
}

#[test]
fn parked_recovery_cancel_before_a_follow_up_registers_starts_nothing() {
    let harness = Harness::new(ProviderKind::Claude);
    harness.asked("queued");
    let cancelled = AtomicBool::new(true);
    harness.core.wake_unless(&harness.conversation, &cancelled);
    assert!(harness.core.activity.running.lock().unwrap().is_empty());
    std::thread::sleep(Duration::from_millis(300));
    assert!(harness.turn(ORCHESTRATOR).is_none());
    assert!(harness.prompts().is_empty());
}

#[test]
fn parked_recovery_cancel_after_the_receipt_ends_the_owned_task() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let tasks = harness.task("held");
    let mut task = tasks[0].clone();
    task.status = "working".into();
    harness.core.store.update_task(&task).unwrap();
    let record = Parked {
        continuation: Continuation::TaskWorker {
            task: task.id.clone(),
            round: 0,
        },
        ..parked(&format!("worker:{}", task.id))
    };
    let turn = harness.running(&record, Some(&task.plan_id));
    harness.park_record(&record, &turn, None);
    let claim = harness.core.store.claim_parked(&turn).unwrap().unwrap();
    harness
        .core
        .store
        .finish_parked(&turn, Some(&claim.token), store::TurnStatus::Done, None)
        .unwrap();
    harness.reopen(Startup::Hold);
    harness.core.cancel(&harness.conversation);
    harness.idle();
    let task = harness.core.store.task_by_id(&task.id).unwrap().unwrap();
    assert_eq!(task.status, "cancelled");
    assert_eq!(harness.owed(), 0);
    assert_eq!(harness.count("turn_finished"), 1);
    assert!(harness.prompts().is_empty());
}

#[test]
fn parked_recovery_lifecycle_proposes_a_retained_plan_once_after_its_receipt() {
    for drafted in [false, true] {
        let mut harness = Harness::new(ProviderKind::Claude);
        harness
            .core
            .store
            .interview_summary(&harness.conversation, "summary", 0)
            .unwrap();
        harness
            .core
            .store
            .db()
            .execute(
                "UPDATE session_workflow SET phase='planning' WHERE conversation_id=?1",
                [&harness.conversation],
            )
            .unwrap();
        harness
            .core
            .store
            .select_team(&harness.conversation, Team::NoQualityGates, "Report only")
            .unwrap();
        let record = Parked {
            upto_message: harness.asked("plan this"),
            continuation: Continuation::Planning,
            ..parked(PLANNER)
        };
        let task = json!({"id":"only","title":"Only","goal":"List inputs","kind":"analysis",
            "change_kind":"none","acceptance_criteria":[{"id":"C1","text":"Done"}]});
        stop_after_receipt(
            &harness,
            &record,
            &json!({"type":"plan","document":"# Retained plan","tasks":[task]}),
        );
        let draft = drafted.then(|| {
            let store = &harness.core.store;
            store
                .add_message(&harness.conversation, PLANNER_DRAFT, "# Retained plan")
                .unwrap();
            store.add_plan(&harness.conversation, &[task]).unwrap()
        });
        harness.reopen(Startup::Resume);
        until("the plan is proposed", || harness.owed() == 0);
        harness.idle();
        harness.reopen(Startup::Resume);
        harness.idle();
        assert_eq!(harness.count("plan_review"), 1);
        assert_eq!(harness.said(PLAN_REVIEWER).len(), 1);
        assert_eq!(harness.said(PLANNER_DRAFT), ["# Retained plan"]);
        if let Some(draft) = draft {
            let old = harness.core.store.plan(&draft[0].plan_id).unwrap();
            assert_eq!(old[0].status, "cancelled");
        }
    }
}

#[test]
fn parked_recovery_cancel_after_the_receipt_ends_the_reviewed_draft() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let plan = harness.task("draft")[0].plan_id.clone();
    let record = Parked {
        continuation: Continuation::PlanReview { plan: plan.clone() },
        ..parked(PLAN_REVIEWER)
    };
    let turn = harness.running(&record, Some(&plan));
    harness.park_record(&record, &turn, None);
    let claim = harness.core.store.claim_parked(&turn).unwrap().unwrap();
    harness
        .core
        .store
        .finish_parked(&turn, Some(&claim.token), store::TurnStatus::Done, None)
        .unwrap();
    harness.reopen(Startup::Hold);
    harness.core.cancel(&harness.conversation);
    harness.idle();
    let tasks = harness.core.store.plan(&plan).unwrap();
    assert!(tasks.iter().all(|task| task.status == "cancelled"));
    assert_eq!(harness.owed(), 0);
    assert_eq!(harness.count("plan_proposed"), 0);
    assert!(harness.prompts().is_empty());
}

#[test]
fn parked_recovery_cancel_drops_a_kept_result_while_its_waiter_ends() {
    let harness = Harness::new(ProviderKind::Claude);
    let record = Parked {
        continuation: Continuation::Audit {
            plan: "plan".into(),
        },
        ..parked(AUDITOR)
    };
    let turn = stop_after_receipt(&harness, &record, &json!({"type":"report","text":"kept"}));
    let core = &harness.core;
    let kept = Arc::new(AtomicBool::new(false));
    core.activity.recovered_results.lock().unwrap().insert(
        (harness.conversation.clone(), AUDITOR.into()),
        RecoveredResult {
            plan: None,
            generation: None,
            answer: Some("kept".into()),
            cancel: kept.clone(),
            turn: turn.clone(),
        },
    );
    let parked = core.store.parked_turn(&turn).unwrap().unwrap();
    let wait = Wait::register(core, &parked).unwrap();
    core.cancel(&harness.conversation);
    assert!(kept.load(Ordering::SeqCst));
    assert_eq!(harness.owed(), 0);
    drop(wait);
}

fn planner_reply(harness: &Harness) -> String {
    let record = Parked {
        upto_message: harness.asked("plan this"),
        continuation: Continuation::Planning,
        ..parked(PLANNER)
    };
    stop_after_receipt(
        harness,
        &record,
        &json!({"type":"report","text":"retained planner reply"}),
    )
}

#[test]
fn parked_recovery_lifecycle_applies_a_planner_reply_despite_an_unrelated_park() {
    let mut harness = Harness::new(ProviderKind::Claude);
    planner_reply(&harness);
    let unrelated = harness.fabricate(&parked("second"));
    harness.reopen(Startup::Resume);
    until("the reply is delivered", || harness.owed() == 0);
    assert_eq!(harness.said(PLANNER), ["retained planner reply"]);
    harness.assert_still_parked(&unrelated);
}

#[test]
fn parked_recovery_lifecycle_counts_only_the_review_of_a_newer_draft() {
    let harness = Harness::new(ProviderKind::Claude);
    let store = &harness.core.store;
    let review = |plan: &str, inbox: Vec<u64>| {
        let record = Parked {
            inbox,
            continuation: Continuation::PlanReview { plan: plan.into() },
            ..parked(PLAN_REVIEWER)
        };
        let turn = harness.running(&record, Some(plan));
        harness.park_record(&record, &turn, None);
        turn
    };
    let end = |turn: &str| {
        store
            .finish_parked(turn, None, store::TurnStatus::Failed, Some("ended"))
            .unwrap();
    };
    let older = harness.task("older")[0].plan_id.clone();
    std::thread::sleep(Duration::from_millis(5));
    let planner = planner_reply(&harness);
    assert!(!store.continuation_superseded(&planner).unwrap());
    end(&review(&older, vec![]));
    assert!(!store.continuation_superseded(&planner).unwrap());
    let newer = harness.task("newer")[0].plan_id.clone();
    let mail = harness.queue_mail(PLAN_REVIEWER);
    end(&review(&newer, vec![mail]));
    assert!(!store.continuation_superseded(&planner).unwrap());
    review(&newer, vec![]);
    assert!(store.continuation_superseded(&planner).unwrap());
}

#[test]
fn parked_recovery_cancel_ends_an_audit_the_plan_runner_took() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let turn = harness.settled_audit();
    harness.reopen(Startup::Hold);
    let source = harness.core.locks.source(&harness.conversation);
    let blocked = source.lock().unwrap();
    harness.core.pause(&harness.conversation, false).unwrap();
    harness.until_audit_taken();
    assert_eq!(harness.owed(), 1);
    harness.core.cancel(&harness.conversation);
    drop(blocked);
    harness.idle();
    for _ in 0..2 {
        assert_eq!(harness.owed(), 0);
        assert_eq!(harness.count("plan_report_published"), 0);
        assert_eq!(harness.turn(AUDITOR).unwrap().id, turn);
        assert!(harness.prompts().is_empty());
        harness.reopen(Startup::Resume);
        std::thread::sleep(Duration::from_millis(700));
        harness.idle();
    }
}

#[test]
fn parked_recovery_cancel_reaches_an_audit_of_a_stopped_plan_runner() {
    let mut harness = Harness::new(ProviderKind::Claude);
    harness.settled_audit();
    harness.reopen(Startup::Hold);
    let rename = |from: &str, to: &str| {
        let sql = format!("ALTER TABLE {from} RENAME TO {to}");
        harness.core.store.db().execute_batch(&sql).unwrap();
    };
    let source = harness.core.locks.source(&harness.conversation);
    let blocked = source.lock().unwrap();
    harness.core.pause(&harness.conversation, false).unwrap();
    harness.until_audit_taken();
    rename("plan_heads", "missing_heads");
    drop(blocked);
    until("the plan runner stopped", || {
        !harness.core.activity.plan_running(&harness.conversation)
    });
    harness.idle();
    rename("missing_heads", "plan_heads");
    assert_eq!(harness.owed(), 1);
    harness.core.cancel(&harness.conversation);
    assert_eq!(harness.owed(), 0);
    harness.reopen(Startup::Resume);
    std::thread::sleep(Duration::from_millis(700));
    harness.idle();
    assert_eq!(harness.count("plan_report_published"), 0);
    assert!(harness.prompts().is_empty());
}

#[test]
fn parked_recovery_cancel_reaches_an_audit_that_could_not_be_published() {
    for cancelled in [false, true] {
        let mut harness = Harness::new(ProviderKind::Claude);
        harness.settled_audit();
        harness.fail_publication();
        assert_eq!(harness.owed(), 1);
        if cancelled {
            harness.core.cancel(&harness.conversation);
            assert_eq!(harness.owed(), 0);
        }
        harness.allow_publication();
        harness.reopen(Startup::Resume);
        until("nothing is owed", || harness.owed() == 0);
        std::thread::sleep(Duration::from_millis(700));
        harness.idle();
        assert_eq!(
            harness.count("plan_report_published"),
            usize::from(!cancelled)
        );
        assert_eq!(harness.prompts().is_empty(), cancelled);
    }
}

#[test]
fn parked_recovery_cancel_reaches_a_reply_that_could_not_be_stored() {
    let mut harness = Harness::new(ProviderKind::Claude);
    let record = Parked {
        upto_message: harness.asked("please answer me"),
        ..parked(ORCHESTRATOR)
    };
    let reply = json!({"type":"report","text":"retained answer"});
    stop_after_receipt(&harness, &record, &reply);
    harness
        .core
        .store
        .db()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE INSERT ON messages WHEN NEW.author='orchestrator'
             BEGIN SELECT RAISE(ABORT,'injected store failure'); END;",
        )
        .unwrap();
    harness.reopen(Startup::Resume);
    harness.until_store_failure_shown();
    harness.idle();
    harness.core.cancel(&harness.conversation);
    assert_eq!(harness.owed(), 0);
    assert!(harness.said(ORCHESTRATOR).is_empty());
    assert!(harness.prompts().is_empty());
}

#[path = "recovery/lock_wait.rs"]
mod lock_wait;
#[path = "recovery/published.rs"]
mod published;
#[path = "recovery/refused.rs"]
mod refused;
#[path = "recovery/renamed.rs"]
mod renamed;
#[path = "recovery/restart.rs"]
mod restart;
