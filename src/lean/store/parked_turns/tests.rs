use super::*;
use crate::lean::agent_tools::turn_inputs::{ReadFor, TurnInputs};
use crate::lean::native::transport::SubmissionTracker;
use serde_json::json;

struct Fixture {
    directory: tempfile::TempDir,
    store: Store,
    conversation: String,
    tasks: Vec<Task>,
}

impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::open(&directory.path().join("core.db")).unwrap();
        let conversation = store.create_conversation("/project").unwrap().id;
        let tasks = store
            .add_plan(
                &conversation,
                &[
                    json!({"id":"writer"}),
                    json!({"id":"consumer","depends_on":["writer"]}),
                ],
            )
            .unwrap();
        store
            .db()
            .execute(
                "UPDATE tasks SET status='working',round=2 WHERE id=?1",
                [&tasks[0].id],
            )
            .unwrap();
        Self {
            directory,
            store,
            conversation,
            tasks,
        }
    }

    fn reopen(&mut self) {
        let path = self.directory.path().join("core.db");
        self.store = Store::open(&path).unwrap();
    }

    /// What a daemon start does to work left in flight.
    fn restart(&mut self) {
        self.reopen();
        self.store.interrupt_running_turns().unwrap();
        self.store.interrupt_unfinished_tasks().unwrap();
    }

    fn worker(&self) -> String {
        format!("worker:{}", self.tasks[0].id)
    }

    /// A running turn with its run context and prepared prompt.
    fn turn(&self, role: &str) -> String {
        let plan = role
            .starts_with("worker:")
            .then(|| self.tasks[0].plan_id.clone());
        let turn = self
            .store
            .start_turn(&self.conversation, role, "claude", 7, plan.as_deref())
            .unwrap();
        self.store
            .record_run_context(&RunContext {
                turn_id: turn.id.clone(),
                conversation: self.conversation.clone(),
                role: role.into(),
                provider: "claude".into(),
                profile: "strong".into(),
                cwd: "/work".into(),
                add_dirs: vec!["/extra".into()],
                provider_thread_id: None,
                provider_session_id: None,
            })
            .unwrap();
        self.store
            .prepare_submission(&turn.id, "original prompt")
            .unwrap();
        turn.id
    }

    fn task_status(&self, index: usize) -> String {
        self.store
            .db()
            .query_row(
                "SELECT status FROM tasks WHERE id=?1",
                [&self.tasks[index].id],
                |row| row.get(0),
            )
            .unwrap()
    }

    fn turn_status(&self, turn: &str) -> String {
        self.store
            .db()
            .query_row("SELECT status FROM turns WHERE id=?1", [turn], |row| {
                row.get(0)
            })
            .unwrap()
    }

    fn events(&self, kind: &str) -> usize {
        self.store
            .events_since(&self.conversation, 0, 200)
            .unwrap()
            .iter()
            .filter(|event| event.kind == kind)
            .count()
    }
}

fn request(turn: &str, claim: Option<&str>) -> ParkRequest {
    ParkRequest {
        turn: turn.into(),
        claim: claim.map(str::to_owned),
        policy: ParkPolicy::Role,
        session_scope: "scope".into(),
        spec: ParkedSpec {
            signature: "signature".into(),
            binary: "/bin/claude".into(),
            args: vec!["--verbose".into()],
            model: Some("model".into()),
            effort: None,
            runtime: "/state".into(),
            resume: None,
        },
        attribution: Attribution {
            upto_message: 7,
            inbox: vec![3],
            history_mail: vec![3],
            comments: vec![4],
        },
        continuation: Continuation::Orchestration,
        inputs: Vec::new(),
        reset_at_ms: Some(42),
        raw_line: "limit reached".into(),
        raw_screen: "screen".into(),
    }
}

fn submitted(turn: &str, origin: PromptOrigin, state: SubmissionState) -> SubmissionRecord {
    SubmissionRecord {
        turn: turn.into(),
        origin,
        attempt: u32::from(origin == PromptOrigin::Continuation),
        state,
        evidence: vec![format!("{state:?}")],
        completion_receipt: (state == SubmissionState::Completed).then(|| "receipt".into()),
    }
}

#[test]
fn context_round_trips_for_role_independent_and_task_round_sessions() {
    let mut fixture = Fixture::new();
    let mut inputs = TurnInputs::default();
    let body = "x".repeat(20_000);
    inputs.offload("Contract", &body, ReadFor::Work);
    inputs.read("t", &json!({"input":"next"})).unwrap();
    let task = fixture.tasks[0].id.clone();
    let cases = [
        ("orchestrator".to_string(), ParkPolicy::Role),
        ("plan-reviewer".to_string(), ParkPolicy::Independent),
        (
            fixture.worker(),
            ParkPolicy::TaskRound {
                task: task.clone(),
                round: 2,
            },
        ),
    ];
    let mut parked = Vec::new();
    for (role, policy) in cases {
        let turn = fixture.turn(&role);
        let mut park = request(&turn, None);
        park.policy = policy.clone();
        park.inputs = inputs.snapshot();
        park.continuation = Continuation::TaskWorker {
            task: task.clone(),
            round: 2,
        };
        fixture.store.park(&park).unwrap();
        parked.push((turn, role, policy, park));
    }
    fixture.reopen();
    for (turn, role, policy, park) in parked {
        let saved = fixture.store.parked_turn(&turn).unwrap().unwrap();
        assert_eq!(saved.context.role, role);
        assert_eq!(saved.context.conversation, fixture.conversation);
        assert_eq!(saved.context.cwd, PathBuf::from("/work"));
        assert_eq!(saved.context.add_dirs, [PathBuf::from("/extra")]);
        assert_eq!(saved.policy, policy);
        assert_eq!(saved.spec, park.spec);
        assert_eq!(saved.session_scope, "scope");
        assert_eq!(saved.attribution, park.attribution);
        assert_eq!(saved.continuation, park.continuation);
        assert_eq!((saved.reset_at_ms, saved.attempts), (Some(42), 1));
        assert_eq!(saved.identity, None);
        let content = &fixture.store.content;
        assert_eq!(content.read(&saved.raw_screen).unwrap(), "screen");
        assert_eq!(
            content.read(&saved.original.prompt).unwrap(),
            "original prompt"
        );
        let restored = TurnInputs::restore(
            saved
                .inputs
                .iter()
                .map(|input| ParkedInput {
                    id: input.id.clone(),
                    label: input.label.clone(),
                    body: content.read(&input.body).unwrap(),
                    required: input.required,
                    next: input.next.clone(),
                    served: input.served.clone(),
                    complete: input.complete,
                })
                .collect(),
        );
        assert_eq!(restored.snapshot(), inputs.snapshot());
        assert!(restored.require_reads("complete").is_err());
        if role.starts_with("worker:") {
            assert_eq!(saved.plan_id.as_ref(), Some(&fixture.tasks[0].plan_id));
            let bound = saved.task.unwrap();
            assert_eq!(
                (bound.id, bound.round, bound.generation),
                (task.clone(), 2, 0)
            );
            assert_eq!(bound.prior_status, "working");
        } else {
            assert_eq!(saved.task, None);
        }
    }
}

#[test]
fn legacy_database_gains_park_tables_and_keeps_its_rows() {
    let mut fixture = Fixture::new();
    fixture
        .store
        .db()
        .execute_batch(
            "DROP TABLE parked_turns; DROP TABLE turn_submissions; DROP TABLE turn_launches;",
        )
        .unwrap();
    fixture.reopen();
    assert_eq!(fixture.task_status(0), "working");
    let turn = fixture.turn("orchestrator");
    fixture.store.park(&request(&turn, None)).unwrap();
    assert_eq!(fixture.turn_status(&turn), "parked");
}

#[test]
fn repeated_park_keeps_one_owner_and_only_one_claim_wakes_it() {
    let fixture = Fixture::new();
    let turn = fixture.turn(&fixture.worker());
    fixture.store.park(&request(&turn, None)).unwrap();
    let mut again = request(&turn, None);
    again.reset_at_ms = Some(99);
    fixture.store.park(&again).unwrap();
    assert_eq!(fixture.events("turn_parked"), 1);
    let saved = fixture.store.parked_turn(&turn).unwrap().unwrap();
    assert_eq!((saved.reset_at_ms, saved.attempts), (Some(99), 1));
    assert_eq!(saved.task.unwrap().prior_status, "working");

    let claims = std::thread::scope(|scope| {
        let threads = (0..4)
            .map(|_| scope.spawn(|| fixture.store.claim_parked(&turn).unwrap()))
            .collect::<Vec<_>>();
        threads
            .into_iter()
            .filter_map(|thread| thread.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(claims.len(), 1);
    assert_eq!(claims[0].parked.stage, ParkStage::Claimed);
    assert_eq!(fixture.task_status(0), "working");
    assert_eq!(fixture.turn_status(&turn), "running");
    assert!(fixture.store.park(&request(&turn, None)).is_err());
    assert!(fixture.store.park(&request(&turn, Some("stale"))).is_err());

    fixture
        .store
        .park(&request(&turn, Some(&claims[0].token)))
        .unwrap();
    assert_eq!(fixture.task_status(0), "waiting");
    assert_eq!(
        fixture.store.parked_turn(&turn).unwrap().unwrap().attempts,
        2
    );
    let other = fixture.turn(&fixture.worker());
    assert!(fixture.store.park(&request(&other, None)).is_err());
}

#[test]
fn a_crash_at_each_stage_keeps_the_owner_or_the_receipt() {
    let mut fixture = Fixture::new();
    let turn = fixture.turn(&fixture.worker());
    fixture.store.park(&request(&turn, None)).unwrap();
    for _ in 0..2 {
        // Crash while parked, then while claimed.
        fixture.restart();
        assert_eq!(fixture.turn_status(&turn), "parked");
        assert_eq!(fixture.task_status(0), "waiting");
        assert!(fixture.store.claim_parked(&turn).unwrap().is_some());
    }
    fixture.restart();
    let claim = fixture.store.claim_parked(&turn).unwrap().unwrap();
    assert!(
        fixture
            .store
            .finish_turn(&turn, TurnStatus::Done, None)
            .is_err()
    );
    let receipt = fixture
        .store
        .finish_parked(&turn, Some(&claim.token), TurnStatus::Done, None)
        .unwrap();
    fixture.restart();
    assert_eq!(
        fixture.store.park_receipt(&turn).unwrap(),
        Some(receipt.clone())
    );
    for outcome in [TurnStatus::Done, TurnStatus::Cancelled] {
        let repeat = fixture.store.finish_parked(&turn, None, outcome, None);
        assert_eq!(repeat.unwrap(), receipt);
    }
    fixture
        .store
        .finish_turn(&turn, TurnStatus::Failed, None)
        .unwrap();
    assert_eq!(fixture.turn_status(&turn), "done");
    assert_eq!(fixture.events("turn_finished"), 1);
    assert!(fixture.store.claim_parked(&turn).unwrap().is_none());
    assert!(fixture.store.park(&request(&turn, None)).is_err());
    assert!(
        fixture
            .store
            .unsettled_parks(None, None, None)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn parked_work_stays_scoped_and_gated_until_claimed_or_cancelled() {
    let mut fixture = Fixture::new();
    let (conversation, plan) = (
        fixture.conversation.clone(),
        fixture.tasks[0].plan_id.clone(),
    );
    let turn = fixture.turn(&fixture.worker());
    fixture.store.park(&request(&turn, None)).unwrap();
    let orchestrator = fixture.turn("orchestrator");
    fixture.store.park(&request(&orchestrator, None)).unwrap();

    let store = &fixture.store;
    let task = fixture.tasks[0].id.as_str();
    assert_eq!(
        store.unsettled_parks(None, None, Some(task)).unwrap(),
        std::slice::from_ref(&turn)
    );
    assert_eq!(
        store
            .unsettled_parks(Some(&conversation), Some(&plan), None)
            .unwrap(),
        std::slice::from_ref(&turn)
    );
    assert!(
        store
            .unsettled_parks(Some("other"), None, None)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store.park_owner(&conversation, &fixture.worker()).unwrap(),
        Some(turn.clone())
    );
    let consumer = format!("worker:{}", fixture.tasks[1].id);
    assert_eq!(store.park_owner(&conversation, &consumer).unwrap(), None);

    // Neither a restart nor resuming the plan wakes a parked task.
    fixture.restart();
    fixture
        .store
        .requeue_after_restart(&conversation, &plan)
        .unwrap();
    fixture.store.requeue_plan(&conversation, &plan).unwrap();
    assert_eq!(fixture.task_status(0), "waiting");
    assert!(fixture.store.delete_session(&conversation).is_err());

    assert!(
        fixture
            .store
            .finish_parked(&turn, None, TurnStatus::Done, None)
            .is_err()
    );
    fixture
        .store
        .finish_parked(&turn, None, TurnStatus::Cancelled, Some("stopped"))
        .unwrap();
    assert_eq!(fixture.task_status(0), "cancelled");
    assert_ne!(fixture.task_status(1), "approved");
    assert_eq!(fixture.turn_status(&orchestrator), "parked");
    fixture
        .store
        .finish_parked(&orchestrator, None, TurnStatus::Cancelled, None)
        .unwrap();
    fixture.store.delete_session(&conversation).unwrap();
}

#[test]
fn a_claim_is_refused_once_the_task_moved_on() {
    let fixture = Fixture::new();
    let turn = fixture.turn(&fixture.worker());
    fixture.store.park(&request(&turn, None)).unwrap();
    fixture
        .store
        .db()
        .execute(
            "UPDATE tasks SET status='stale' WHERE id=?1",
            [&fixture.tasks[0].id],
        )
        .unwrap();
    assert!(fixture.store.claim_parked(&turn).is_err());
    assert_eq!(fixture.turn_status(&turn), "parked");
}

#[test]
fn parked_submission_state_survives_restart_between_write_ahead_and_write() {
    use SubmissionState::{Accepted, Completed, PossiblySubmitted, ProvenUnsubmitted};
    let mut fixture = Fixture::new();
    let turn = fixture.turn("orchestrator");
    let fresh = LaunchEvidence {
        invocation: "first".into(),
        pid: Some(11),
        started_ms: 5,
        ..Default::default()
    };
    fixture.store.record_launch(&turn, &fresh).unwrap();
    fixture.store.park(&request(&turn, None)).unwrap();
    let saved = fixture.store.parked_turn(&turn).unwrap().unwrap();
    assert_eq!(saved.original.state, ProvenUnsubmitted);
    assert_eq!(saved.identity, None);
    let claim = fixture.store.claim_parked(&turn).unwrap().unwrap();
    assert_eq!(
        claim.authority,
        LaunchAuthority::OriginalPrompt { identity: None }
    );
    let original = |state| submitted(&turn, PromptOrigin::Original, state);
    assert!(
        fixture
            .store
            .record_submission(&original(Accepted))
            .is_err()
    );
    fixture
        .store
        .record_submission(&original(PossiblySubmitted))
        .unwrap();

    // The daemon dies before the PTY write.
    fixture.restart();
    let saved = fixture.store.parked_turn(&turn).unwrap().unwrap();
    assert_eq!(saved.original.state, PossiblySubmitted);
    assert_eq!(saved.launches, std::slice::from_ref(&fresh));
    assert_eq!(
        fixture.store.content.read(&saved.original.prompt).unwrap(),
        "original prompt"
    );
    let claim = fixture.store.claim_parked(&turn).unwrap().unwrap();
    assert_eq!(claim.authority, LaunchAuthority::Blocked);
    let relaunch = LaunchEvidence {
        invocation: "second".into(),
        ..Default::default()
    };
    assert!(fixture.store.record_launch(&turn, &relaunch).is_err());
    assert_eq!(
        fixture.store.launches(&turn).unwrap(),
        std::slice::from_ref(&fresh)
    );
    assert!(fixture.store.prepare_submission(&turn, "again").is_err());
    assert!(
        fixture
            .store
            .record_submission(&original(ProvenUnsubmitted))
            .is_err()
    );

    // Candidate metadata never binds; verified identity binds once.
    let candidate = LaunchEvidence {
        metadata: vec!["candidate-session".into()],
        ..fresh.clone()
    };
    for other in [
        LaunchEvidence {
            pid: Some(12),
            ..candidate.clone()
        },
        LaunchEvidence {
            pid: None,
            ..candidate.clone()
        },
        LaunchEvidence {
            started_ms: 6,
            ..candidate.clone()
        },
        LaunchEvidence {
            resume: Some("elsewhere".into()),
            ..candidate.clone()
        },
    ] {
        assert!(fixture.store.record_launch_metadata(&turn, &other).is_err());
    }
    fixture
        .store
        .record_launch_metadata(&turn, &candidate)
        .unwrap();
    assert_eq!(
        fixture.store.launches(&turn).unwrap(),
        std::slice::from_ref(&candidate)
    );
    assert!(
        fixture
            .store
            .record_launch_metadata(&turn, &relaunch)
            .is_err()
    );
    assert_eq!(
        fixture.store.launch_authority(&turn).unwrap(),
        LaunchAuthority::Blocked
    );
    fixture.store.bind_turn_identity(&turn, "session").unwrap();
    fixture.store.bind_turn_identity(&turn, "session").unwrap();
    assert!(fixture.store.bind_turn_identity(&turn, "other").is_err());
    assert!(fixture.store.set_session(&turn, "other").is_err());
    assert_eq!(
        fixture.store.launch_authority(&turn).unwrap(),
        LaunchAuthority::ResumeOnly {
            identity: "session".into()
        }
    );
    assert!(fixture.store.record_launch(&turn, &relaunch).is_err());
    let resume = LaunchEvidence {
        resume: Some("session".into()),
        ..relaunch
    };
    fixture.store.record_launch(&turn, &resume).unwrap();
    assert!(fixture.store.record_launch(&turn, &resume).is_err());
    // The pid is learned after the spawn, and fixed from then on.
    let spawned = LaunchEvidence {
        pid: Some(21),
        ..resume.clone()
    };
    fixture
        .store
        .record_launch_metadata(&turn, &spawned)
        .unwrap();
    assert!(
        fixture
            .store
            .record_launch_metadata(&turn, &resume)
            .is_err()
    );
    assert_eq!(fixture.store.launches(&turn).unwrap(), [candidate, spawned]);

    let attempt = fixture.store.prepare_continuation(&turn, "go on").unwrap();
    assert_eq!(attempt, 1);
    assert_eq!(
        fixture
            .store
            .prepare_continuation(&turn, "continue")
            .unwrap(),
        1
    );
    let resumed = |state| submitted(&turn, PromptOrigin::Continuation, state);
    fixture
        .store
        .record_submission(&resumed(PossiblySubmitted))
        .unwrap();
    assert_eq!(
        fixture.store.prepare_continuation(&turn, "next").unwrap(),
        2
    );

    for state in [Accepted, Completed] {
        fixture.store.record_submission(&original(state)).unwrap();
        fixture.restart();
        let saved = fixture.store.submission(&turn, true).unwrap().unwrap();
        assert_eq!(saved.state, state);
    }
    let saved = fixture.store.parked_turn(&turn).unwrap().unwrap();
    assert_eq!(saved.original.receipt.as_deref(), Some("receipt"));
    assert_eq!(saved.identity.as_deref(), Some("session"));
    assert_eq!(saved.resumed.unwrap().attempt, 2);
    assert_eq!(
        fixture.store.launch_authority(&turn).unwrap(),
        LaunchAuthority::Settled
    );
}

#[test]
fn parked_submission_state_is_kept_for_turns_that_never_parked() {
    let mut fixture = Fixture::new();
    let turn = fixture.turn("orchestrator");
    fixture
        .store
        .record_submission(&submitted(
            &turn,
            PromptOrigin::Original,
            SubmissionState::PossiblySubmitted,
        ))
        .unwrap();
    fixture.restart();
    assert_eq!(fixture.turn_status(&turn), "interrupted");
    assert_eq!(
        fixture.store.launch_authority(&turn).unwrap(),
        LaunchAuthority::Blocked
    );
}

#[test]
fn parked_submission_state_refuses_a_second_write_of_the_original_prompt() {
    let fixture = Fixture::new();
    let turn = fixture.turn("orchestrator");
    let tracker = || {
        // Each tracker gets a fresh Store connection, as after a daemon crash.
        let store =
            std::sync::Arc::new(Store::open(&fixture.directory.path().join("core.db")).unwrap());
        let mut tracker = SubmissionTracker::new(&turn, PromptOrigin::Original);
        tracker.set_durable_hook(Some(std::sync::Arc::new(move |record| {
            store.record_submission(&record)
        })));
        tracker
    };
    let mut typed = 0;
    let mut write = |tracker: &mut SubmissionTracker| {
        tracker.write("paste", || {
            typed += 1;
            Ok(())
        })
    };
    let mut first = tracker();
    write(&mut first).unwrap();
    write(&mut first).unwrap();
    // A later process starts over at ProvenUnsubmitted. The durable
    // PossiblySubmitted phase must refuse to authorize another PTY write.
    assert!(write(&mut tracker()).is_err());
    assert_eq!(typed, 2);
    assert_eq!(
        fixture
            .store
            .submission(&turn, true)
            .unwrap()
            .unwrap()
            .state,
        SubmissionState::PossiblySubmitted
    );
}

#[test]
fn parked_submission_state_allows_only_a_resume_of_the_bound_session() {
    let fixture = Fixture::new();
    let turn = fixture.turn("orchestrator");
    fixture.store.set_session(&turn, "old").unwrap();
    fixture.store.park(&request(&turn, None)).unwrap();
    fixture.store.claim_parked(&turn).unwrap().unwrap();
    assert_eq!(
        fixture.store.launch_authority(&turn).unwrap(),
        LaunchAuthority::OriginalPrompt {
            identity: Some("old".into())
        }
    );
    let mut launch = LaunchEvidence {
        invocation: "relaunch".into(),
        ..Default::default()
    };
    assert!(fixture.store.record_launch(&turn, &launch).is_err());
    launch.resume = Some("other".into());
    assert!(fixture.store.record_launch(&turn, &launch).is_err());
    assert!(fixture.store.launches(&turn).unwrap().is_empty());
    launch.resume = Some("old".into());
    fixture.store.record_launch(&turn, &launch).unwrap();
    // The fresh process was refused, so its identity can never replace the
    // bound one. A prompt written to the authorized resume has matching authority.
    assert!(fixture.store.bind_turn_identity(&turn, "new").is_err());
    fixture
        .store
        .record_submission(&submitted(
            &turn,
            PromptOrigin::Original,
            SubmissionState::PossiblySubmitted,
        ))
        .unwrap();
    assert_eq!(
        fixture.store.launch_authority(&turn).unwrap(),
        LaunchAuthority::ResumeOnly {
            identity: "old".into()
        }
    );
}

#[test]
fn stale_park_cannot_settle_a_newer_waiting_task() {
    for outcome in [TurnStatus::Cancelled, TurnStatus::Failed] {
        let fixture = Fixture::new();
        let turn = fixture.turn(&fixture.worker());
        fixture.store.park(&request(&turn, None)).unwrap();
        fixture
            .store
            .db()
            .execute(
                "INSERT INTO task_inputs(task_id,generation) VALUES(?1,1)
                 ON CONFLICT(task_id) DO UPDATE SET generation=generation+1",
                [&fixture.tasks[0].id],
            )
            .unwrap();
        // A wake cannot restore the old status, but settling the stale turn
        // must not cancel or fail the task owned by the newer generation.
        assert!(fixture.store.claim_parked(&turn).is_err());
        let before = fixture.task_status(0);
        let receipt = fixture
            .store
            .finish_parked(&turn, None, outcome, None)
            .unwrap();
        assert_eq!(receipt.status, outcome);
        assert_eq!(fixture.task_status(0), before);
        assert_eq!(fixture.turn_status(&turn), outcome.as_str());
        assert_eq!(fixture.events("turn_finished"), 1);
    }
}

#[test]
fn parked_cancellation_ends_the_claimed_task_but_not_a_newer_generation() {
    for claimed in [false, true] {
        for newer in [false, true] {
            let fixture = Fixture::new();
            let turn = fixture.turn(&fixture.worker());
            fixture.store.park(&request(&turn, None)).unwrap();
            if claimed {
                fixture.store.claim_parked(&turn).unwrap().unwrap();
            }
            if newer {
                fixture
                    .store
                    .db()
                    .execute(
                        "INSERT INTO task_inputs(task_id,generation) VALUES(?1,1)
                         ON CONFLICT(task_id) DO UPDATE SET generation=generation+1",
                        [&fixture.tasks[0].id],
                    )
                    .unwrap();
            }
            let before = fixture.task_status(0);
            fixture
                .store
                .finish_parked(&turn, None, TurnStatus::Cancelled, None)
                .unwrap();
            let expected = if newer { &before } else { "cancelled" };
            assert_eq!(fixture.task_status(0), expected, "claimed={claimed}");
        }
    }
}

#[test]
fn parked_submission_state_is_recorded_per_continuation_attempt() {
    use SubmissionState::{Accepted, PossiblySubmitted};
    let fixture = Fixture::new();
    let turn = fixture.turn("orchestrator");
    let record = |attempt, state| SubmissionRecord {
        attempt,
        ..submitted(&turn, PromptOrigin::Continuation, state)
    };
    fixture
        .store
        .record_submission(&submitted(&turn, PromptOrigin::Original, PossiblySubmitted))
        .unwrap();
    for attempt in [1, 2] {
        assert_eq!(
            fixture.store.prepare_continuation(&turn, "go on").unwrap(),
            attempt
        );
        fixture
            .store
            .record_submission(&record(attempt, PossiblySubmitted))
            .unwrap();
    }
    // A late acknowledgement of the first continuation lands on it alone.
    fixture
        .store
        .record_submission(&record(1, Accepted))
        .unwrap();
    let phases: Vec<u8> = fixture
        .store
        .db()
        .prepare("SELECT phase FROM turn_submissions WHERE turn_id=?1 ORDER BY attempt")
        .unwrap()
        .query_map([&turn], |row| row.get(0))
        .unwrap()
        .collect::<std::result::Result<_, _>>()
        .unwrap();
    assert_eq!(phases, [1, 2, 1]);
    // An unnamed continuation or an unknown attempt records nothing.
    for attempt in [0, 3] {
        assert!(
            fixture
                .store
                .record_submission(&record(attempt, Accepted))
                .is_err()
        );
    }
    let mut tracker = SubmissionTracker::new(&turn, PromptOrigin::Continuation);
    tracker.set_attempt(2);
    assert_eq!(tracker.record().attempt, 2);
}

#[test]
fn parked_submission_state_authorizes_writes_and_launches_only_while_running() {
    use PromptOrigin::{Continuation, Original};
    use SubmissionState::{Accepted, Completed, PossiblySubmitted};
    let launch = LaunchEvidence {
        invocation: "late".into(),
        ..Default::default()
    };
    // A turn stopped while its prompts were prepared, but not yet written.
    for stop in ["parked", "park cancelled", "turn cancelled"] {
        for origin in [Original, Continuation] {
            let fixture = Fixture::new();
            let turn = fixture.turn("orchestrator");
            if origin == Continuation {
                fixture
                    .store
                    .record_submission(&submitted(&turn, Original, PossiblySubmitted))
                    .unwrap();
                fixture.store.prepare_continuation(&turn, "go on").unwrap();
                fixture.store.set_session(&turn, "session").unwrap();
            }
            match stop {
                "turn cancelled" => fixture
                    .store
                    .finish_turn(&turn, TurnStatus::Cancelled, None)
                    .unwrap(),
                _ => {
                    fixture.store.park(&request(&turn, None)).unwrap();
                    if stop == "park cancelled" {
                        fixture.store.claim_parked(&turn).unwrap().unwrap();
                        fixture
                            .store
                            .finish_parked(&turn, None, TurnStatus::Cancelled, None)
                            .unwrap();
                    }
                }
            }
            assert!(
                fixture
                    .store
                    .record_submission(&submitted(&turn, origin, PossiblySubmitted))
                    .is_err(),
                "{stop} {origin:?}"
            );
            let launch = LaunchEvidence {
                resume: (origin == Continuation).then(|| "session".into()),
                ..launch.clone()
            };
            assert!(
                fixture.store.record_launch(&turn, &launch).is_err(),
                "{stop} {origin:?}"
            );
            assert!(fixture.store.launches(&turn).unwrap().is_empty());
        }
    }
    // What happened to a prompt written before the cancellation is still kept.
    let fixture = Fixture::new();
    let turn = fixture.turn("orchestrator");
    fixture
        .store
        .record_submission(&submitted(&turn, Original, PossiblySubmitted))
        .unwrap();
    fixture
        .store
        .finish_turn(&turn, TurnStatus::Cancelled, None)
        .unwrap();
    for state in [Accepted, Completed] {
        fixture
            .store
            .record_submission(&submitted(&turn, Original, state))
            .unwrap();
    }
}

#[test]
fn parked_final_audit_keeps_the_completed_goal_open() {
    let fixture = Fixture::new();
    fixture
        .store
        .db()
        .execute_batch(
            "UPDATE tasks SET status='approved';
             INSERT OR REPLACE INTO session_workflow(conversation_id,phase)
             SELECT id,'implementation' FROM conversations",
        )
        .unwrap();
    let turn = fixture.turn("auditor");
    fixture.store.park(&request(&turn, None)).unwrap();
    fixture
        .store
        .add_message(&fixture.conversation, "user", "How is it going?")
        .unwrap();
    let phase: String = fixture
        .store
        .db()
        .query_row("SELECT phase FROM session_workflow", [], |row| row.get(0))
        .unwrap();
    assert_eq!(phase, "implementation");
}
