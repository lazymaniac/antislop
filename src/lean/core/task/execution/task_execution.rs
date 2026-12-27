use crate::lean::core::integration::RepairContext;
use crate::lean::core::worktree::cleanup::WorktreeLease;
use crate::lean::mcp::CANCELLED;
use crate::lean::prompts;
use crate::lean::store::parked_turns::{Continuation, ParkedTurn};
use crate::lean::*;
use rusqlite::params;
use std::collections::BTreeSet;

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
    project_text: String,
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

struct Prepared {
    spec: TaskContract,
    config: Arc<Config>,
    project: PathBuf,
    worktree: Option<PathBuf>,
    workdir: PathBuf,
    add_dirs: Vec<PathBuf>,
    upstream: String,
    worker: String,
    reviewer: String,
    integration_repairs: u64,
}

impl Prepared {
    fn load(core: &Core, conversation: &str, task: &mut Task) -> Result<Self> {
        let spec = Execution::load_spec(core, task)?;
        let project = PathBuf::from(core.store.conversation(conversation)?.project);
        let worktree = worker::writer_worktree(core, task, &spec, &project)?;
        let (workdir, add_dirs) = worker::task_directories(core, task, &spec, &project, &worktree)?;
        if git::is_repository(&workdir) {
            core.store.db().execute("INSERT OR IGNORE INTO task_source_revisions(task_id,generation,revision) VALUES(?1,?2,?3)",params![task.id,task.input_generation,git::head(&workdir)?])?;
        }
        let mut upstream = if spec.integration_batch {
            String::new()
        } else {
            core.upstream(&task.plan_id, &spec)?
        };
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
        })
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

    /// Goes on with the final integration after a recovered repair. `repaired`
    /// is the change that repair resolved, when its answer was applied just now.
    pub(in crate::lean) fn resume_batch_integration(
        self: &Arc<Self>,
        conversation: &str,
        task: &mut Task,
        repaired: Option<&str>,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let lease = self.recovered_lease(task, cancel)?;
        Execution::new(self, conversation, task, cancel, lease)?.resume_batch(repaired)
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
        let prepared = Prepared::load(core, conversation, task)?;
        Ok(Self {
            core,
            conversation,
            task,
            cancel,
            spec: prepared.spec,
            config: prepared.config,
            project: prepared.project,
            worktree: prepared.worktree,
            _worktree_lease: worktree_lease,
            project_text: prepared.workdir.to_string_lossy().into_owned(),
            workdir: prepared.workdir,
            add_dirs: prepared.add_dirs,
            upstream: prepared.upstream,
            worker: prepared.worker,
            reviewer: prepared.reviewer,
            integration_repairs: prepared.integration_repairs,
        })
    }

    fn load_spec(core: &Core, task: &Task) -> Result<TaskContract> {
        let spec: TaskContract = serde_json::from_value(task.spec.clone())?;
        spec.require_not_deferred()?;
        core.store.assert_task_inputs(task)?;
        Ok(spec)
    }

    pub(super) fn run(mut self) -> Result<()> {
        if self.spec.integration_batch {
            return self.run_batch_integration();
        }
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

    fn run_batch_integration(&mut self) -> Result<()> {
        let worktree = self.batch_worktree()?;
        let base = self.batch_anchor()?;
        if !self.assemble_batch(&worktree, &base)? {
            return Ok(());
        }
        self.task.base = Some(base);
        self.task.report = Some(
            "Integrated all accepted code task results after their producers completed.".into(),
        );
        self.core.store.update_task(self.task)?;
        self.land_batch(&worktree)
    }

    /// A producer's repair assembles the rest, which skips what is already
    /// batched and then lands. Without one, a complete batch has only the final
    /// landing left and keeps the report it has.
    fn resume_batch(&mut self, repaired: Option<&str>) -> Result<()> {
        if let Some(change) = repaired
            && self.mark_repaired_producer(change)?
        {
            return self.run_batch_integration();
        }
        if self.batch_assembled(&self.batched_producers())? {
            return self.land_batch(&self.batch_worktree()?);
        }
        self.run_batch_integration()
    }

    fn batch_assembled(&self, completed: &BTreeSet<String>) -> Result<bool> {
        for id in &self.spec.depends_on {
            if completed.contains(id) {
                continue;
            }
            let spec: TaskContract = serde_json::from_value(self.producer(id)?.spec)?;
            if spec.change_kind() == tasks::ChangeKind::Code {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn producer(&self, id: &str) -> Result<Task> {
        self.core
            .store
            .task_in_plan_by_id(&self.task.plan_id, id)?
            .ok_or_else(|| Error::Invalid(format!("missing producer {id}")))
    }

    fn land_batch(&mut self, worktree: &Path) -> Result<()> {
        loop {
            self.core.integrate(
                self.conversation,
                self.task,
                &self.spec,
                &self.project,
                worktree,
                &self.config,
                self.cancel,
            )?;
            if self.task.status != status::WORKING {
                return Ok(());
            }
        }
    }

    fn batch_worktree(&self) -> Result<PathBuf> {
        self.worktree
            .clone()
            .ok_or_else(|| Error::Invalid("final integration task has no writer worktree".into()))
    }

    fn batch_anchor(&self) -> Result<String> {
        self.core
            .initial_plan_anchor(&self.task.plan_id, &self.project)
    }

    fn batched_producers(&self) -> BTreeSet<String> {
        self.task
            .feedback
            .as_ref()
            .and_then(|feedback| feedback["batch_completed"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|value| value.as_str().map(str::to_owned))
            .collect()
    }

    fn record_batched(&mut self, base: &str, completed: &BTreeSet<String>) -> Result<()> {
        self.task.base = Some(base.to_owned());
        self.task.feedback.get_or_insert_with(|| json!({}))["batch_completed"] = json!(completed);
        self.core.store.update_task(self.task)
    }

    /// Marks the producer whose result is `change` as batched. False when the
    /// change is no producer's: the final landing conflicted.
    fn mark_repaired_producer(&mut self, change: &str) -> Result<bool> {
        let mut completed = self.batched_producers();
        let mut found = false;
        for id in &self.spec.depends_on {
            if self.producer(id)?.result.as_deref() != Some(change) {
                continue;
            }
            found = true;
            if completed.insert(id.clone()) {
                let base = self.batch_anchor()?;
                self.record_batched(&base, &completed)?;
                break;
            }
        }
        Ok(found)
    }

    fn assemble_batch(&mut self, worktree: &Path, base: &str) -> Result<bool> {
        let mut next_completed = self.batched_producers();
        let producer_ids = self.spec.depends_on.clone();
        for producer_id in &producer_ids {
            if next_completed.contains(producer_id) {
                continue;
            }
            require(
                !self.cancel.load(Ordering::SeqCst),
                "final integration cancelled",
            )?;
            let producer = self.producer(producer_id)?;
            require(
                producer.status == status::APPROVED,
                &format!("producer {producer_id} is not accepted"),
            )?;
            let producer_spec: TaskContract = serde_json::from_value(producer.spec.clone())?;
            if producer_spec.change_kind() != tasks::ChangeKind::Code {
                continue;
            }
            let Some(producer_base) = producer.base else {
                return Err(Error::Invalid(format!(
                    "accepted code producer {producer_id} has no recorded base for final integration"
                )));
            };
            if let Some(result) = producer.result {
                let onto = git::snapshot(worktree, git::CommitPurpose::WorkspaceSnapshot)?;
                match apply_batch_delta(worktree, &producer_base, &result)? {
                    BatchDelta::Conflict(outcome, files) => {
                        self.repair_batch_conflict(
                            worktree,
                            &producer_base,
                            &result,
                            &onto,
                            outcome,
                            &files,
                        )?;
                        // A forced stop leaves the status alone, with this delta unrepaired.
                        if self.core.fenced() || self.task.status != status::WORKING {
                            return Ok(false);
                        }
                    }
                    BatchDelta::Applied => {
                        if !git::uncommitted(worktree)?.is_empty() {
                            self.task.result =
                                Some(git::commit_all(worktree, git::CommitPurpose::TaskResult)?);
                        }
                    }
                }
            } else if producer
                .feedback
                .as_ref()
                .and_then(|feedback| feedback["integration"]["outcome"].as_str())
                != Some("no_changes")
            {
                return Err(Error::Invalid(format!(
                    "accepted code producer {producer_id} has no recorded result and was not accepted with no changes"
                )));
            }
            next_completed.insert(producer_id.clone());
            self.record_batched(base, &next_completed)?;
        }
        Ok(true)
    }

    fn repair_batch_conflict(
        &mut self,
        worktree: &Path,
        producer_base: &str,
        result: &str,
        onto: &str,
        outcome: Outcome,
        files: &[String],
    ) -> Result<()> {
        self.task.base = Some(producer_base.to_owned());
        self.core.store.update_task(self.task)?;
        self.core.repair_integration(
            self.conversation,
            self.task,
            &self.spec,
            worktree,
            onto,
            result,
            outcome,
            files,
            self.cancel,
        )?;
        Ok(())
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

enum BatchDelta {
    Applied,
    Conflict(Outcome, Vec<String>),
}

fn apply_batch_delta(worktree: &Path, base: &str, result: &str) -> Result<BatchDelta> {
    match git::integrate(worktree, base, result, false)? {
        git::Integration::Conflict(files) => Ok(BatchDelta::Conflict(Outcome::Conflict, files)),
        git::Integration::UserEdits(files) => Ok(BatchDelta::Conflict(Outcome::UserEdits, files)),
        git::Integration::Applied | git::Integration::Committed(_) => Ok(BatchDelta::Applied),
    }
}

#[cfg(test)]
mod integration_batch_tests {
    use super::*;
    use serde_json::Map;
    use std::process::Command;

    #[test]
    fn generated_batch_task_lands_the_accepted_producer_after_its_dependency() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        std::fs::create_dir(&project).unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q", "-b", "main"])
                .current_dir(&project)
                .status()
                .unwrap()
                .success()
        );
        std::fs::write(project.join("base.txt"), "base\n").unwrap();
        let base = git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
        let config =
            Config::from_toml(include_str!("../../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&directory.path().join("state"), config.clone()).unwrap();
        let conversation = core
            .store
            .create_conversation(project.to_str().unwrap())
            .unwrap();
        core.store
            .select_team(
                &conversation.id,
                tasks::Team::NoQualityGates,
                "No quality gates",
            )
            .unwrap();
        let request = core
            .store
            .add_message(&conversation.id, "user", "Add one file")
            .unwrap();
        core.store
            .interview_summary(&conversation.id, "Add one file", request.seq)
            .unwrap();
        core.store.confirm_scope_for_test(&conversation.id);
        core.create_session_branch(&conversation.id, &project)
            .unwrap();
        let run = core
            .store
            .create_scope(&conversation.id, "Add one file")
            .unwrap();
        let producer = serde_json::from_value::<TaskContract>(json!({
            "id":"writer", "title":"Write file", "goal":"Add delivered file",
            "kind":"implementation", "change_kind":"code",
            "acceptance_criteria":[{"id":"C1","text":"The file exists"}]
        }))
        .unwrap();
        let mut second_producer = producer.clone();
        second_producer.id = "writer-two".into();
        second_producer.title = "Write another file".into();
        let mut no_change_producer = producer.clone();
        no_change_producer.id = "writer-no-change".into();
        no_change_producer.title = "Confirm existing file".into();
        let mut finalizer = producer.clone();
        finalizer.id = "final-integration".into();
        finalizer.title = "Integrate delivered changes".into();
        finalizer.kind = WorkKind::Implementation;
        finalizer.integration_batch = true;
        finalizer.depends_on = vec![
            "writer".into(),
            "writer-two".into(),
            "writer-no-change".into(),
        ];
        let mut late_producer = producer.clone();
        late_producer.id = "writer-late".into();
        late_producer.title = "Write a later file".into();
        let mut rows = core
            .store
            .add_plan(
                &conversation.id,
                &[
                    serde_json::to_value(&producer).unwrap(),
                    serde_json::to_value(&second_producer).unwrap(),
                    serde_json::to_value(&no_change_producer).unwrap(),
                    serde_json::to_value(&finalizer).unwrap(),
                    serde_json::to_value(&late_producer).unwrap(),
                ],
            )
            .unwrap();
        core.store
            .bind_plan_scope(&conversation.id, &rows[0].plan_id, &run.id)
            .unwrap();
        let prepare_writer = |mut writer: Task, path: &str| {
            let spec: TaskContract = serde_json::from_value(writer.spec.clone()).unwrap();
            let worktree = worker::writer_worktree(&core, &mut writer, &spec, &project)
                .unwrap()
                .unwrap();
            std::fs::write(worktree.join(path), format!("{path}\n")).unwrap();
            writer.result =
                Some(git::commit_all(&worktree, git::CommitPurpose::TestFixture).unwrap());
            writer.status = status::APPROVED.into();
            core.store.update_task(&writer).unwrap();
        };
        prepare_writer(rows.remove(0), "delivered.txt");
        prepare_writer(rows.remove(0), "also-delivered.txt");
        let mut no_change_producer = rows.remove(0);
        no_change_producer.base = Some(base.clone());
        no_change_producer.feedback = Some(json!({
            "round": no_change_producer.round,
            "integration": {"outcome": "no_changes", "detail": "no file changes"}
        }));
        no_change_producer.status = status::APPROVED.into();
        core.store.update_task(&no_change_producer).unwrap();

        let mut finalizer = rows.remove(0);
        finalizer.status = status::WORKING.into();
        core.store.update_task(&finalizer).unwrap();
        core.run_task(&conversation.id, &mut finalizer, &AtomicBool::new(false))
            .unwrap();

        assert_eq!(finalizer.status, status::APPROVED);
        let session = core.session_worktree(&conversation.id, &project).unwrap();
        assert_eq!(
            std::fs::read_to_string(session.join("delivered.txt")).unwrap(),
            "delivered.txt\n"
        );
        assert_eq!(
            std::fs::read_to_string(session.join("also-delivered.txt")).unwrap(),
            "also-delivered.txt\n"
        );
        assert_eq!(git::head(&project).unwrap(), base);
        assert_eq!(
            core.store
                .task_in_plan_by_id(&finalizer.plan_id, "writer")
                .unwrap()
                .unwrap()
                .status,
            status::APPROVED,
            "producer acceptance remains available while final integration lands its result"
        );

        // Running the approved batch again writes what the user discarded.
        std::fs::remove_file(session.join("delivered.txt")).unwrap();
        let mut repeated = finalizer.clone();
        repeated.status = status::WORKING.into();
        core.store.update_task(&repeated).unwrap();
        core.run_task(&conversation.id, &mut repeated, &AtomicBool::new(false))
            .unwrap();
        assert_eq!(repeated.status, status::APPROVED);
        assert!(session.join("delivered.txt").exists());

        // A revision adds a producer to the landed batch: the same writes as
        // its task reset, which keeps the earlier landing in the feedback.
        prepare_writer(rows.remove(0), "late.txt");
        let mut reopened = finalizer.clone();
        reopened.spec["depends_on"]
            .as_array_mut()
            .unwrap()
            .push(json!("writer-late"));
        core.store
            .db()
            .execute(
                "UPDATE tasks SET spec=?2,status='queued',verdict=NULL WHERE id=?1",
                params![reopened.id, reopened.spec.to_string()],
            )
            .unwrap();
        core.store
            .db()
            .execute(
                "UPDATE task_inputs SET generation=generation+1 WHERE task_id=?1",
                [&reopened.id],
            )
            .unwrap();
        let mut reopened = core
            .store
            .task_in_plan_by_id(&finalizer.plan_id, "final-integration")
            .unwrap()
            .unwrap();
        assert!(reopened.feedback.is_some());
        core.run_task(&conversation.id, &mut reopened, &AtomicBool::new(false))
            .unwrap();

        assert_eq!(reopened.status, status::APPROVED);
        assert_eq!(
            std::fs::read_to_string(session.join("late.txt")).unwrap(),
            "late.txt\n"
        );
        let landings = core
            .store
            .events_since(&conversation.id, 0, 10_000)
            .unwrap()
            .into_iter()
            .filter(|event| event.kind == "integration")
            .count();
        assert_eq!(landings, 3, "each landing that wrote is reported once");
    }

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
        let config =
            Config::from_toml(include_str!("../../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&directory.join("state"), config).unwrap();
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
            assert!(
                Command::new("git")
                    .args(["init", "-q", "-b", "main"])
                    .current_dir(&project)
                    .status()
                    .unwrap()
                    .success()
            );
            std::fs::write(project.join("hello.txt"), "base\n").unwrap();
            let base = git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
            let config =
                Config::from_toml(include_str!("../../../../../examples/antislop.toml")).unwrap();
            let core = Core::open(&directory.path().join("state"), config).unwrap();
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

    #[test]
    fn batch_merge_surfaces_conflicts_and_git_failures_without_mutating_the_project() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        std::fs::create_dir(&project).unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q", "-b", "main"])
                .current_dir(&project)
                .status()
                .unwrap()
                .success()
        );
        std::fs::write(project.join("shared.txt"), "base\n").unwrap();
        let base = git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
        let first_tree = directory.path().join("first");
        let second_tree = directory.path().join("second");
        let batch_tree = directory.path().join("batch");
        git::add_worktree(&project, &first_tree, "test-first", &base).unwrap();
        git::add_worktree(&project, &second_tree, "test-second", &base).unwrap();
        git::add_worktree(&project, &batch_tree, "test-batch", &base).unwrap();
        std::fs::write(first_tree.join("shared.txt"), "first producer\n").unwrap();
        let first = git::commit_all(&first_tree, git::CommitPurpose::TestFixture).unwrap();
        std::fs::write(second_tree.join("shared.txt"), "second producer\n").unwrap();
        let second = git::commit_all(&second_tree, git::CommitPurpose::TestFixture).unwrap();
        assert!(matches!(
            apply_batch_delta(&batch_tree, &base, &first).unwrap(),
            BatchDelta::Applied
        ));
        git::commit_all(&batch_tree, git::CommitPurpose::TestFixture).unwrap();
        match apply_batch_delta(&batch_tree, &base, &second).unwrap() {
            BatchDelta::Conflict(Outcome::Conflict, files) => assert_eq!(files, ["shared.txt"]),
            _ => panic!("overlapping producer results must enter conflict repair"),
        }
        assert_eq!(
            std::fs::read_to_string(batch_tree.join("shared.txt")).unwrap(),
            "first producer\n"
        );
        assert_eq!(
            std::fs::read_to_string(project.join("shared.txt")).unwrap(),
            "base\n"
        );
        assert!(apply_batch_delta(&batch_tree, &base, "missing-commit").is_err());
        assert_eq!(
            std::fs::read_to_string(project.join("shared.txt")).unwrap(),
            "base\n"
        );
    }
}
