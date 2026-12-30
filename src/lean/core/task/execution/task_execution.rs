use crate::lean::core::integration::RepairContext;
use crate::lean::core::worktree::cleanup::WorktreeLease;
use crate::lean::mcp::CANCELLED;
use crate::lean::prompts;
use crate::lean::store::parked_turns::{Continuation, ParkedTurn};
use crate::lean::*;
use rusqlite::params;

mod review;
mod rounds;
pub(in crate::lean) mod worker;

pub(super) struct Execution<'a> {
    core: &'a Arc<Core>,
    conversation: &'a str,
    task: &'a mut Task,
    cancel: &'a AtomicBool,
    spec: TaskContract,
    config: Arc<Config>,
    project: PathBuf,
    worktree: Option<PathBuf>,
    _worktree_lease: Option<WorktreeLease<'a>>,
    workdir: PathBuf,
    add_dirs: Vec<PathBuf>,
    upstream: String,
    worker: String,
    reviewer: String,
    integration_repairs: u64,
}

struct RoundState {
    findings: Vec<serde_json::Value>,
    run: crate::lean::progress::Run,
    resumed: bool,
    first_round: u32,
    dependents_invalidated: bool,
}

pub(in crate::lean) enum ContinuationPhase {
    ApprovedIntegration,
    Repair(RepairContext),
    InterruptedRound(InterruptedRound),
    NewRound,
}

pub(in crate::lean) enum InterruptedRound {
    SettleVerdict {
        worker_result: Option<store::TaskTurnResult>,
        review: store::TaskTurnResult,
    },
    ContinueReviewer {
        origin: String,
        worker_result: Option<store::TaskTurnResult>,
    },
    ContinueWorker {
        origin: String,
    },
    FinishWorkerResult(store::TaskTurnResult),
}

impl InterruptedRound {
    fn running_status(&self) -> &'static str {
        match self {
            Self::SettleVerdict { .. } | Self::ContinueReviewer { .. } => status::REVIEWING,
            Self::ContinueWorker { .. } | Self::FinishWorkerResult(_) => status::WORKING,
        }
    }
}

impl Core {
    pub(in crate::lean) fn recover_task_execution(
        self: &Arc<Self>,
        conversation: &str,
        task: &mut Task,
        parked: &ParkedTurn,
        answer: String,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let owner = parked
            .task
            .as_ref()
            .ok_or_else(|| Error::Invalid("parked task turn has no task scope".into()))?;
        require(
            task.id == owner.id
                && task.input_generation == owner.generation
                && task.round == owner.round,
            "the parked task generation or round changed; recover the current task instead",
        )?;
        let reviewer = match parked.continuation {
            Continuation::TaskReview { .. } => true,
            Continuation::TaskWorker { .. } => false,
            _ => {
                return Err(Error::Invalid(
                    "parked task turn has no ordinary worker/reviewer continuation".into(),
                ));
            }
        };
        let lease = self.recovered_lease(task, cancel)?;
        Execution::new(self, conversation, task, cancel, lease)?.recover(
            owner.round,
            answer,
            reviewer,
        )
    }

    fn recovered_lease(
        self: &Arc<Self>,
        task: &Task,
        cancel: &AtomicBool,
    ) -> Result<Option<WorktreeLease<'_>>> {
        let (needs_lease, mut lease) = self.try_task_worktree_lease(task)?;
        if needs_lease && lease.is_none() {
            if let Some(path) = self.task_worktree_path(task)? {
                require(
                    self.wait_for_worktree_available(&[path].into(), cancel),
                    CANCELLED,
                )?;
            }
            lease = self.try_task_worktree_lease(task)?.1;
        }
        Ok(lease)
    }
}

impl<'a> Execution<'a> {
    pub(super) fn new(
        core: &'a Arc<Core>,
        conversation: &'a str,
        task: &'a mut Task,
        cancel: &'a AtomicBool,
        worktree_lease: Option<WorktreeLease<'a>>,
    ) -> Result<Self> {
        let spec = Self::load_spec(core, task)?;
        let project = PathBuf::from(core.store.conversation(conversation)?.project);
        let worktree = worker::writer_worktree(core, task, &spec, &project)?;
        let (workdir, add_dirs) = worker::task_directories(core, task, &spec, &project, &worktree)?;
        if git::is_repository(&workdir) {
            core.store.db().execute("INSERT OR IGNORE INTO task_source_revisions(task_id,generation,revision) VALUES(?1,?2,?3)",params![task.id,task.input_generation,git::head(&workdir)?])?;
        }
        let mut upstream = core.upstream(&task.plan_id, &spec)?;
        if let Some(owner_id) = spec.options_for.as_deref()
            && let Some(owner) = core.store.task_in_plan_by_id(&task.plan_id, owner_id)?
            && let Some(base) = owner.base.as_deref()
        {
            let head = git::head(&workdir)?;
            upstream.push_str(&format!(
                prompts::template!(OPTIONS_REVIEW_CHECKOUT),
                owner_id = owner_id,
                base = base,
                head = head
            ));
        }
        if let Some(conflict) = task
            .feedback
            .as_ref()
            .and_then(|f| f.get("checkpoint_merge"))
        {
            upstream.push_str(&format!(
                prompts::template!(CHECKPOINT_REVIEW_CONTEXT),
                conflict = conflict
            ));
        }
        Ok(Self {
            core,
            conversation,
            cancel,
            _worktree_lease: worktree_lease,
            spec,
            config: core.config_snapshot(),
            project,
            worktree,
            workdir,
            add_dirs,
            upstream,
            worker: format!("worker:{}", task.id),
            reviewer: format!("reviewer:{}", task.id),
            integration_repairs: task
                .feedback
                .as_ref()
                .and_then(|f| f["integration_repairs"].as_u64())
                .unwrap_or(0),
            task,
        })
    }

    fn load_spec(core: &Core, task: &Task) -> Result<TaskContract> {
        let spec: TaskContract = serde_json::from_value(task.spec.clone())?;
        spec.require_not_deferred()?;
        core.store.assert_task_inputs(task)?;
        Ok(spec)
    }

    pub(super) fn run(mut self) -> Result<()> {
        let interrupted = match continuation_phase(self.core, self.conversation, self.task)? {
            ContinuationPhase::ApprovedIntegration => {
                self.drop_superseded_resume_hints()?;
                return self.approve_round();
            }
            ContinuationPhase::Repair(context) => {
                self.drop_superseded_resume_hints()?;
                return self.resume_repair(&context);
            }
            ContinuationPhase::InterruptedRound(interrupted) => Some(interrupted),
            ContinuationPhase::NewRound => None,
        };
        let mut state = self.round_state()?;
        if let Some(interrupted) = interrupted
            && !self.continue_round(interrupted, &mut state)?
        {
            return Ok(());
        }
        self.run_rounds(state.first_round, &mut state)
    }

    fn drop_superseded_resume_hints(&mut self) -> Result<()> {
        self.task.remove_feedback("interrupted_result");
        self.task.remove_feedback("resume_role");
        self.core.store.update_task(self.task)
    }

    fn resume_repair(&mut self, context: &RepairContext) -> Result<()> {
        let worktree = self
            .worktree
            .clone()
            .ok_or_else(|| Error::Invalid("conflict repair has no writer worktree".into()))?;
        self.core.repair_integration(
            self.conversation,
            self.task,
            &self.spec,
            &worktree,
            &context.onto,
            &context.change,
            context.outcome,
            &context.files,
            self.cancel,
        )
    }

    fn round_state(&self) -> Result<RoundState> {
        let verdict = self
            .task
            .verdict
            .as_ref()
            .and_then(|v| serde_json::from_value::<Verdict>(v.clone()).ok());
        let mut findings = verdict.map(|v| v.findings).unwrap_or_default();
        let dependents_invalidated = self.dependents_invalidated()?;
        let run = self.resumed_progress()?;
        if findings.is_empty() {
            findings = run.findings.clone();
        }
        Ok(RoundState {
            findings,
            run,
            resumed: self.task.round > 0,
            first_round: self.task.round + 1,
            dependents_invalidated,
        })
    }

    fn dependents_invalidated(&self) -> Result<bool> {
        Ok(self
            .core
            .store
            .pending_mail(self.conversation, &self.worker)?
            .iter()
            .any(|mail| mail.kind == "agent_work"))
    }

    fn resumed_progress(&self) -> Result<crate::lean::progress::Run> {
        Ok(crate::lean::progress::Run::resume(
            self.core
                .store
                .task_progress(self.conversation, &self.task.id)?,
            &self.task.spec,
            self.task.input_generation,
        ))
    }

    fn exhausted(&mut self) -> Result<()> {
        self.core.stop(
            self.conversation,
            self.task,
            status::NEEDS_USER,
            Some("task attempt counter exhausted"),
        )
    }
}

pub(in crate::lean) fn continuation_phase(
    core: &Core,
    conversation: &str,
    task: &Task,
) -> Result<ContinuationPhase> {
    if let Some(context) = RepairContext::of(task)
        && core.store.pending_repair_recovery(task)?.is_some()
    {
        return Ok(ContinuationPhase::Repair(context));
    }
    let verdict = task
        .verdict
        .as_ref()
        .and_then(|v| serde_json::from_value::<Verdict>(v.clone()).ok());
    let verdict_round = task
        .verdict
        .as_ref()
        .and_then(|v| v["round"].as_u64())
        .map(|r| r as u32);
    if verdict.as_ref().is_some_and(|v| v.approved) {
        return Ok(ContinuationPhase::ApprovedIntegration);
    }
    if task.round == 0 || (verdict.is_some() && verdict_round == Some(task.round)) {
        return Ok(ContinuationPhase::NewRound);
    }
    let recovery = core.store.load_attempt_recovery(task)?;
    let worker_mail_empty = core
        .store
        .pending_mail(conversation, &format!("worker:{}", task.id))?
        .is_empty();
    if worker_mail_empty {
        if let Some(review) = recovery.reviewer_result {
            return Ok(ContinuationPhase::InterruptedRound(
                InterruptedRound::SettleVerdict {
                    worker_result: recovery.worker_result,
                    review,
                },
            ));
        }
        if let Some(origin) = recovery.reviewer_origin {
            return Ok(ContinuationPhase::InterruptedRound(
                InterruptedRound::ContinueReviewer {
                    origin,
                    worker_result: recovery.worker_result,
                },
            ));
        }
    }
    if let Some(origin) = recovery.worker_origin {
        return Ok(ContinuationPhase::InterruptedRound(
            InterruptedRound::ContinueWorker { origin },
        ));
    }
    let interrupted = task
        .feedback
        .as_ref()
        .and_then(|feedback| feedback["interrupted_result"].as_str());
    if worker_mail_empty
        && let Some(worker_result) = recovery.worker_result
        && interrupted == Some(worker_result.turn_id.as_str())
    {
        return Ok(ContinuationPhase::InterruptedRound(
            InterruptedRound::FinishWorkerResult(worker_result),
        ));
    }
    Ok(ContinuationPhase::NewRound)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Map;

    #[test]
    fn a_second_stop_before_review_finishes_the_interrupted_round() {
        let directory = tempfile::tempdir().unwrap();
        let (core, conversation, mut task) = reader_task(directory.path());
        task.round = 1;
        task.status = status::WORKING.into();
        core.store.update_task(&task).unwrap();
        finished_turn(&core, &conversation, &task, "worker", "task", |_| {
            completed_work()
        });
        let stop = || {
            core.store.interrupt_unfinished_tasks().unwrap();
            core.store
                .task_in_plan_by_id(&task.plan_id, "reader")
                .unwrap()
                .unwrap()
        };
        let cancel = AtomicBool::new(false);

        let mut held = stop();
        assert_eq!(held.round, 1);
        let ContinuationPhase::InterruptedRound(
            interrupted @ InterruptedRound::FinishWorkerResult(_),
        ) = continuation_phase(&core, &conversation, &held).unwrap()
        else {
            panic!("the stopped round does not finish its worker result");
        };
        Execution::new(&core, &conversation, &mut held, &cancel, None)
            .unwrap()
            .consume_interruption_marker_as(interrupted.running_status())
            .unwrap();

        let held = stop();
        assert_eq!(held.round, 1);
        assert!(matches!(
            continuation_phase(&core, &conversation, &held).unwrap(),
            ContinuationPhase::InterruptedRound(InterruptedRound::FinishWorkerResult(_))
        ));
    }

    fn reader_task(directory: &Path) -> (Arc<Core>, String, Task) {
        let project = directory.join("project");
        std::fs::create_dir(&project).unwrap();
        let core = Core::open_example(&directory.join("state"));
        let conversation = core
            .store
            .create_conversation(project.to_str().unwrap())
            .unwrap()
            .id;
        let task = core
            .store
            .add_plan(
                &conversation,
                &[json!({
                    "id":"reader", "title":"Read files", "goal":"Report the layout",
                    "kind":"analysis", "change_kind":"none",
                    "acceptance_criteria":[{"id":"C1","text":"The layout is reported"}]
                })],
            )
            .unwrap()
            .remove(0);
        (core, conversation, task)
    }

    fn finished_turn(
        core: &Core,
        conversation: &str,
        task: &Task,
        role: &str,
        kind: &str,
        result: impl FnOnce(&str) -> turn_result::TurnResult,
    ) -> String {
        let turn = core
            .store
            .start_turn_with_assignment(
                conversation,
                &format!("{role}:{}", task.id),
                "codex",
                0,
                Some(&task.plan_id),
                Some(store::WorkflowAssignment::for_task(kind, &task.id)),
                None,
            )
            .unwrap();
        core.store
            .save_turn_result(&turn.id, &result(&turn.id))
            .unwrap();
        core.store
            .finish_turn(&turn.id, TurnStatus::Done, None)
            .unwrap();
        turn.id
    }

    fn completed_work() -> turn_result::TurnResult {
        turn_result::TurnResult::Completed {
            summary: "Wrote greeting".into(),
            report: "Original report".into(),
            commit_message: "feat: greet".into(),
            selection: None,
        }
    }

    #[test]
    fn a_stopped_repair_that_parks_the_task_does_not_replay_the_earlier_worker_result() {
        for asks in [true, false] {
            let directory = tempfile::tempdir().unwrap();
            let project = directory.path().join("project");
            std::fs::create_dir(&project).unwrap();
            crate::test_resources::git_output(&project, &["init", "-q", "-b", "main"]);
            std::fs::write(project.join("hello.txt"), "base\n").unwrap();
            let base = git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
            let core = Core::open_example(&directory.path().join("state"));
            let conversation = core
                .store
                .create_conversation(project.to_str().unwrap())
                .unwrap()
                .id;
            let mut task = core
                .store
                .add_plan(
                    &conversation,
                    &[json!({
                        "id":"writer", "title":"Add greeting", "goal":"Create hello.txt",
                        "kind":"implementation", "change_kind":"code",
                        "acceptance_criteria":[{"id":"C1","text":"The file exists"}]
                    })],
                )
                .unwrap()
                .remove(0);
            let spec: TaskContract = serde_json::from_value(task.spec.clone()).unwrap();
            let worktree = worker::writer_worktree(&core, &mut task, &spec, &project)
                .unwrap()
                .unwrap();
            std::fs::write(worktree.join("hello.txt"), "greeting\n").unwrap();
            task.round = 1;
            task.status = status::WORKING.into();
            core.store.update_task(&task).unwrap();
            finished_turn(&core, &conversation, &task, "worker", "task", |_| {
                completed_work()
            });
            finished_turn(&core, &conversation, &task, "worker", "repair", |turn| {
                if asks {
                    turn_result::TurnResult::NeedsInput {
                        request: core
                            .store
                            .ask_agent_question(&conversation, turn, "greeting", "Which wins?")
                            .unwrap(),
                        checkpoint: "Both sides differ".into(),
                    }
                } else {
                    turn_result::TurnResult::Blocked {
                        report: "Both sides differ".into(),
                        resume_condition: "choose a greeting".into(),
                    }
                }
            });
            task.verdict =
                Some(json!({"approved": true, "findings": [], "coverage": {}, "round": 1}));
            task.feedback = Some(json!({"round": 1, "integration_repairs": 1, "repair": {
                "onto": base, "change": base, "files": ["hello.txt"],
                "outcome": "conflict", "base": base, "after": 0, "repaired": null
            }}));
            core.store.update_task(&task).unwrap();
            core.store.interrupt_running_turns().unwrap();
            core.store.interrupt_unfinished_tasks().unwrap();
            let load = || {
                core.store
                    .task_in_plan_by_id(&task.plan_id, "writer")
                    .unwrap()
                    .unwrap()
            };

            let mut held = load();
            assert!(held.feedback.as_ref().unwrap()["interrupted_result"].is_string());
            Execution::new(
                &core,
                &conversation,
                &mut held,
                &AtomicBool::new(false),
                None,
            )
            .unwrap()
            .run()
            .unwrap();
            if asks {
                assert_eq!(held.status, status::WAITING);
                let request = held.feedback.as_ref().unwrap()["waiting_request"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                core.store
                    .answer_agent_question(&conversation, &request, "Keep both")
                    .unwrap();
            } else {
                assert_eq!(held.status, status::COORDINATING);
                core.store
                    .requeue_plan(&conversation, &task.plan_id)
                    .unwrap();
            }

            let requeued = load();
            assert_eq!(requeued.status, status::QUEUED);
            assert!(matches!(
                continuation_phase(&core, &conversation, &requeued).unwrap(),
                ContinuationPhase::NewRound
            ));
            assert!(
                !worker::is_recheck(
                    &core,
                    &conversation,
                    &requeued,
                    &format!("worker:{}", requeued.id),
                    &format!("reviewer:{}", requeued.id),
                )
                .unwrap(),
                "asks={asks}: the next round must run the worker"
            );
        }
    }

    #[test]
    fn a_rejected_continued_round_does_not_repeat_its_dependent_invalidation() {
        for worker_round in [2, 1] {
            let directory = tempfile::tempdir().unwrap();
            let (core, conversation, mut task) = reader_task(directory.path());
            let spec: TaskContract = serde_json::from_value(task.spec.clone()).unwrap();
            let risks = core.pin_review_risks(&task, &spec).unwrap();
            let coverage = tasks::review_obligations(&spec, &risks)
                .into_iter()
                .map(|(id, _)| (id, json!({"status": "ok", "note": "verified"})))
                .collect::<Map<_, _>>();
            task.status = status::REVIEWING.into();
            task.round = worker_round;
            core.store.update_task(&task).unwrap();
            finished_turn(&core, &conversation, &task, "worker", "task", |_| {
                completed_work()
            });
            task.round = 2;
            core.store.update_task(&task).unwrap();
            finished_turn(&core, &conversation, &task, "reviewer", "task", |_| {
                serde_json::from_value(json!({
                    "type": "review", "report": "Rejected",
                    "verdict": {"approved": false, "findings": [], "coverage": coverage}
                }))
                .unwrap()
            });
            core.store.interrupt_unfinished_tasks().unwrap();
            let mut held = core
                .store
                .task_in_plan_by_id(&task.plan_id, "reader")
                .unwrap()
                .unwrap();
            assert_eq!(held.round, 2);
            let ContinuationPhase::InterruptedRound(
                interrupted @ InterruptedRound::SettleVerdict { .. },
            ) = continuation_phase(&core, &conversation, &held).unwrap()
            else {
                panic!("the recorded verdict is not settled");
            };
            let cancel = AtomicBool::new(false);
            let mut execution =
                Execution::new(&core, &conversation, &mut held, &cancel, None).unwrap();
            let mut state = execution.round_state().unwrap();

            assert!(execution.continue_round(interrupted, &mut state).unwrap());
            assert_eq!(
                state.dependents_invalidated,
                worker_round == 2,
                "only a round with its own worker turn has invalidated already"
            );
        }
    }
}
