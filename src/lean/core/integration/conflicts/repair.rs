use crate::lean::prompts;
use crate::lean::*;
use rusqlite::params;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(in crate::lean) struct RepairContext {
    pub(in crate::lean) onto: String,
    pub(in crate::lean) change: String,
    pub(in crate::lean) files: Vec<String>,
    pub(in crate::lean) outcome: Outcome,
    base: String,
    after: i64,
    repaired: Option<String>,
}

impl RepairContext {
    pub(in crate::lean) fn of(task: &Task) -> Option<Self> {
        serde_json::from_value(task.feedback.as_ref()?.get("repair")?.clone()).ok()
    }
}

pub(in crate::lean) fn conflict_basis(
    tree: &Path,
    base: &str,
    change: &str,
    onto: &str,
) -> Result<String> {
    Ok(crate::hash(serde_json::to_vec(&(
        git::tree_identity(tree, base)?,
        git::tree_identity(tree, change)?,
        git::tree_identity(tree, onto)?,
    ))?))
}

pub(super) struct Repair<'a> {
    core: &'a Arc<Core>,
    conversation: &'a str,
    task: &'a mut Task,
    spec: &'a TaskContract,
    worktree: &'a Path,
    cancel: &'a AtomicBool,
    context: RepairContext,
    attempts: u64,
}

pub(super) struct RepairParts<'a> {
    pub(super) core: &'a Arc<Core>,
    pub(super) conversation: &'a str,
    pub(super) task: &'a mut Task,
    pub(super) spec: &'a TaskContract,
    pub(super) worktree: &'a Path,
    pub(super) onto: &'a str,
    pub(super) change: &'a str,
    pub(super) files: &'a [String],
    pub(super) outcome: Outcome,
    pub(super) cancel: &'a AtomicBool,
}

impl<'a> Repair<'a> {
    pub(super) fn new(parts: RepairParts<'a>) -> Self {
        let attempts = repair_count(parts.task) + 1;
        let context = RepairContext {
            onto: parts.onto.to_owned(),
            change: parts.change.to_owned(),
            files: parts.files.to_vec(),
            outcome: parts.outcome,
            base: parts.task.base.clone().unwrap_or_default(),
            after: 0,
            repaired: None,
        };
        Self {
            core: parts.core,
            conversation: parts.conversation,
            task: parts.task,
            spec: parts.spec,
            worktree: parts.worktree,
            cancel: parts.cancel,
            context,
            attempts,
        }
    }

    pub(super) fn run(&mut self) -> Result<()> {
        let pending = self.core.store.pending_repair_recovery(self.task)?;
        let recovery = match (RepairContext::of(self.task), pending) {
            (Some(saved), Some(claim)) => {
                self.context = saved;
                self.attempts = repair_count(self.task).max(1);
                Some(claim)
            }
            (saved, _) => {
                if let Some(saved) = saved
                    && !self.has_repair_turn_since(saved.after)?
                {
                    self.attempts = repair_count(self.task).max(1);
                }
                self.core
                    .store
                    .settle_workflow_interruption("repair", &self.task.id)?;
                self.context.after = self.core.store.db().query_row(
                    "SELECT coalesce(max(rowid),0) FROM turns",
                    [],
                    |row| row.get(0),
                )?;
                None
            }
        };
        let (report, origin) = match recovery {
            Some(store::RepairRecovery {
                origin_turn_id,
                result: Some(report),
            }) => (report, Some(origin_turn_id)),
            recovery => {
                let origin = recovery.map(|claim| claim.origin_turn_id);
                let Some(report) = self.request_repair(origin)? else {
                    return self.stop_repair();
                };
                (report, None)
            }
        };
        self.finish_repair_report(report)?;
        if self.core.fenced() {
            return Ok(());
        }
        self.record_answered_conflict()?;
        if let Some(origin) = origin {
            self.core.store.complete_committed_turn(&origin, true)?;
        }
        self.core
            .store
            .settle_workflow_interruption("repair", &self.task.id)?;
        Ok(())
    }

    fn has_repair_turn_since(&self, after: i64) -> Result<bool> {
        Ok(self.core.store.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM turn_assignments a JOIN turns t ON t.id=a.turn_id
             WHERE a.owner_kind='repair' AND a.owner_id=?1 AND t.rowid>?2)",
            params![self.task.id, after],
            |row| row.get(0),
        )?)
    }

    fn record_answered_conflict(&self) -> Result<()> {
        let basis = conflict_basis(
            self.worktree,
            &self.context.base,
            &self.context.change,
            &self.context.onto,
        )?;
        self.core.store.db().execute(
            "INSERT OR IGNORE INTO integration_attempts(task_id,generation,basis) VALUES(?1,?2,?3)",
            params![self.task.id, self.task.input_generation, basis],
        )?;
        Ok(())
    }

    fn request_repair(&mut self, recovery_origin: Option<String>) -> Result<Option<String>> {
        let prompt = self.prompt();
        self.record_attempt();
        self.core
            .set_status(self.conversation, self.task, status::WORKING)?;
        self.worker_report(&prompt, recovery_origin)
    }

    fn stop_repair(&mut self) -> Result<()> {
        let worker = format!("worker:{}", self.task.id);
        self.core
            .stop_task(self.conversation, self.task, &worker, self.cancel)
    }

    fn finish_repair_report(&mut self, report: String) -> Result<()> {
        if self.core.fenced() {
            return Ok(());
        }
        let result: turn_result::TurnResult = serde_json::from_str(&report)?;
        match result {
            turn_result::TurnResult::Completed { report, .. } => self.apply_repair_report(report),
            turn_result::TurnResult::NeedsInput {
                request,
                checkpoint,
            } => self.wait_for_repair_input(request, checkpoint),
            // The worker tool surface advertises report_blocker, so honour
            // it here the same way a regular worker completion does
            // (task/execution/task_execution/worker/completion.rs).
            turn_result::TurnResult::Blocked {
                report,
                resume_condition,
            } => {
                self.task.result = Some(git::commit_all(
                    self.worktree,
                    git::CommitPurpose::Checkpoint,
                )?);
                self.task.report = Some(format!("{report}\n\nResume when: {resume_condition}"));
                self.task.verdict = None;
                self.task.remove_feedback("repair");
                self.core.stop(
                    self.conversation,
                    self.task,
                    status::COORDINATING,
                    Some(&resume_condition),
                )
            }
            _ => Err(Error::Invalid(
                "integration repair requires a worker completion".into(),
            )),
        }
    }

    fn apply_repair_report(&mut self, report: String) -> Result<()> {
        self.persist_repair(report)?;
        self.queue_review()
    }

    fn wait_for_repair_input(&mut self, request: String, checkpoint: String) -> Result<()> {
        self.task.result = Some(git::commit_all(
            self.worktree,
            git::CommitPurpose::Checkpoint,
        )?);
        let branch =
            crate::lean::core::worktree::paths::worktree_branch(&self.core.state, self.task)?;
        crate::lean::core::task::feedback_helpers::land(
            self.task,
            self.context.outcome,
            "run",
            &checkpoint,
            None,
            Some(&branch),
            &self.context.files,
        );
        self.task.report = Some(checkpoint);
        self.task.verdict = None;
        self.task.remove_feedback("repair");
        self.core
            .wait_for_question(self.conversation, self.task, &request, false)
    }

    fn record_attempt(&mut self) {
        let round = self.task.round;
        let feedback = self
            .task
            .feedback
            .get_or_insert_with(|| json!({"round": round}));
        feedback["integration_repairs"] = json!(self.attempts);
        feedback["repair"] = json!(self.context);
    }

    fn set_status_without_context(&mut self, status: &str) -> Result<()> {
        self.task.remove_feedback("repair");
        self.core.set_status(self.conversation, self.task, status)
    }

    fn prompt(&self) -> String {
        repair_prompt(
            &self.context.files,
            &self.context.base,
            &self.context.change,
            &self.context.onto,
            self.spec.integration_batch,
        )
    }

    fn worker_report(
        &self,
        prompt: &str,
        recovery_origin: Option<String>,
    ) -> Result<Option<String>> {
        let worker = format!("worker:{}", self.task.id);
        let setup = self.worker_setup(worker, recovery_origin)?;
        let Some(answer) = self.core.turn(setup, self.cancel, |_, inputs| {
            let spec = inputs.task_contract(
                self.spec,
                crate::lean::agent_tools::turn_inputs::ReadFor::Work,
            );
            Ok(self.worker_prompt(prompt, &spec))
        })?
        else {
            return Ok(None);
        };
        Ok(Some(answer))
    }

    fn worker_setup(
        &self,
        worker: String,
        recovery_origin: Option<String>,
    ) -> Result<TurnSetup<'_>> {
        Ok(TurnSetup {
            session_policy: SessionPolicy::TaskRound {
                task: self.task.id.clone(),
                round: self.task.round,
            },
            conversation: self.conversation,
            plan_id: Some(self.task.plan_id.clone()),
            role: worker,
            profile: self
                .core
                .config_snapshot()
                .resolve(self.spec.kind, RoleKind::Executor),
            cwd: self.worktree.to_path_buf(),
            add_dirs: vec![],

            upto_message: 0,
            recovery_origin,
            assignment: Some(store::WorkflowAssignment::for_task(
                "repair",
                &self.task.id,
                &serde_json::to_value(self.spec)?,
            )),
        })
    }

    fn worker_prompt(&self, prompt: &str, spec: &TaskContract) -> String {
        tasks::worker_turn_prompt(&self.worktree.to_string_lossy(), spec, Some(prompt), "")
    }

    fn persist_repair(&mut self, report: String) -> Result<()> {
        if self.core.fenced() {
            return Ok(());
        }
        self.core.store.assert_task_inputs(self.task)?;
        self.task.report = Some(report);
        self.task.verdict = None;
        let mut feedback = if self.spec.integration_batch {
            self.task
                .feedback
                .take()
                .and_then(|value| value.as_object().cloned())
                .unwrap_or_default()
        } else {
            serde_json::Map::new()
        };
        feedback.insert("round".into(), json!(self.task.round));
        feedback.insert("integration_repairs".into(), json!(self.attempts));
        self.task.feedback = Some(serde_json::Value::Object(feedback));
        match &self.context.repaired {
            Some(commit) => {
                git::ok(self.worktree, &["reset", "--quiet", "--hard", commit])?;
            }
            None => {
                self.context.repaired =
                    Some(git::commit_all(self.worktree, git::CommitPurpose::Repair)?);
            }
        }
        self.record_attempt();
        self.core.store.update_task(self.task)?;
        let result = git::transplant_repair(
            self.worktree,
            &self.context.base,
            &self.context.onto,
            git::CommitPurpose::Repair,
        )?;
        self.task.base = Some(self.context.onto.clone());
        self.task.result = Some(result);
        self.core.store.update_task(self.task)
    }

    fn queue_review(&mut self) -> Result<()> {
        if self.core.fenced() {
            return Ok(());
        }
        if self.spec.integration_batch {
            return self.set_status_without_context(status::WORKING);
        }
        let reviewer = format!("reviewer:{}", self.task.id);
        let text = self.review_prompt();
        let queued = self
            .core
            .store
            .pending_mail(self.conversation, &reviewer)?
            .iter()
            .any(|mail| mail.kind == "agent_work" && mail.text == text);
        if !queued {
            self.core.store.add_mail(
                self.conversation,
                &reviewer,
                &Mail {
                    id: 0,
                    sender: RUNTIME.into(),
                    recipient: reviewer.clone(),
                    kind: "agent_work".into(),
                    text,
                    created_ms: 0,
                    delivered_turn: None,
                    delivered_ms: None,
                    state: "queued".into(),
                },
            )?;
        }
        self.set_status_without_context(status::QUEUED)
    }

    fn review_prompt(&self) -> String {
        format!(
            prompts::template!(CONFLICT_REVIEW_PROMPT),
            files = self.context.files.join(", "),
            base = self.context.base,
            change = self.context.change,
            onto = self.context.onto,
        )
    }
}

fn repair_prompt(
    files: &[String],
    base: &str,
    change: &str,
    onto: &str,
    integration_batch: bool,
) -> String {
    // `format!` needs its format string as a literal, so the batch choice
    // picks the template at expansion time instead of storing one.
    macro_rules! render_with_step {
        ($step:ident) => {
            format!(
                prompts::template!(CONFLICT_REPAIR_PROMPT),
                files.join(", "),
                onto,
                files.join(", "),
                base,
                change,
                onto,
                base,
                change,
                base,
                onto,
                format!(prompts::template!($step), onto),
            )
        };
    }
    if integration_batch {
        render_with_step!(CONFLICT_REPAIR_BATCH_NEXT_STEP)
    } else {
        render_with_step!(CONFLICT_REPAIR_NEXT_STEP)
    }
}

fn repair_count(task: &Task) -> u64 {
    task.feedback
        .as_ref()
        .and_then(|feedback| feedback["integration_repairs"].as_u64())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::core::task::execution::task_execution::{
        ContinuationPhase, continuation_phase,
    };
    use std::process::Command;
    use tempfile::TempDir;

    #[test]
    fn conflict_repair_prompt_states_contract_boundary_and_batch_next_step() {
        let files = vec!["hello.txt".to_string()];
        let normal = repair_prompt(&files, "base111", "change222", "onto333", false);
        assert!(normal.starts_with("Integration conflict repair."));
        assert!(normal.contains(
            "Goal: Resolve the integration conflict in hello.txt so both this task's change and the concurrent changes in onto333 survive without conflict markers."
        ));
        assert!(normal.contains("- Conflicting files: hello.txt"));
        assert!(normal.contains("- Original base: base111"));
        assert!(normal.contains("- Task result (current checkout): change222"));
        assert!(normal.contains("- Current target snapshot: onto333"));
        assert!(normal.contains(
            "Compare both sides with `git diff base111 change222` and `git diff base111 onto333`."
        ));
        assert!(normal.contains(
            "Edit only files inside this task's contract in this checkout; never edit the primary working tree."
        ));
        assert!(normal.contains(
            "Do not silently drop either side, leave conflict markers, or revert unrelated edits."
        ));
        assert!(normal.contains(
            "ask the orchestrator with `ask` and end with `wait_for_answer` if the answer is pending."
        ));
        assert!(normal.contains("end with `report_blocker` and name the resume condition."));
        assert!(normal.contains("record evidence with `record_evidence`."));
        assert!(normal.contains(
            "End with `complete`, reporting how each conflicting file was reconciled and citing the check evidence."
        ));
        assert!(normal.contains(
            "The runtime transplants your changed files onto onto333 and queues independent conflict review."
        ));
        assert!(!normal.contains("continues batch integration"));

        let batch = repair_prompt(&files, "base111", "change222", "onto333", true);
        assert!(batch.contains(
            "The runtime transplants your changed files onto onto333 and continues batch integration."
        ));
        assert!(!batch.contains("queues independent conflict review"));
    }

    /// A planned greeting task whose writer worktree holds `text`, uncommitted.
    struct Greeting {
        _directory: TempDir,
        project: PathBuf,
        base: String,
        core: Arc<Core>,
        conversation: String,
        task: Task,
        worktree: PathBuf,
    }

    impl Greeting {
        fn new(text: &str) -> Self {
            let directory = tempfile::tempdir().unwrap();
            let project = directory.path().join("project");
            let state = directory.path().join("state");
            std::fs::create_dir_all(&project).unwrap();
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
            let core = Core::open(&state, config).unwrap();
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
                        "id": "t1",
                        "title": "Add greeting",
                        "acceptance_criteria": [{"id": "C1", "text": "The task goal is verified"}],
                        "goal": "Create hello.txt",
                        "kind": "implementation",
                        "change_kind": "code",
                        "reviewer": {"summary": "file content"},
                    })],
                )
                .unwrap()
                .remove(0);
            task.base = Some(base.clone());
            core.store.update_task(&task).unwrap();
            let worktree = directory.path().join("writer");
            git::add_worktree(&project, &worktree, "test-writer", &base).unwrap();
            std::fs::write(worktree.join("hello.txt"), text).unwrap();
            Self {
                _directory: directory,
                project,
                base,
                core,
                conversation,
                task,
                worktree,
            }
        }
    }

    #[test]
    fn conflict_repair_handles_report_blocker_with_checkpoint() {
        let Greeting {
            _directory,
            base,
            core,
            conversation,
            mut task,
            worktree,
            ..
        } = Greeting::new("user draft\nfrom worker\n");
        let spec: TaskContract = serde_json::from_value(task.spec.clone()).unwrap();
        let cancel = AtomicBool::new(false);
        let files = vec!["hello.txt".to_string()];
        let mut repair = Repair::new(RepairParts {
            core: &core,
            conversation: &conversation,
            task: &mut task,
            spec: &spec,
            worktree: &worktree,
            onto: &base,
            change: &base,
            files: &files,
            outcome: Outcome::Conflict,
            cancel: &cancel,
        });
        let blocked = json!({
            "type": "blocked",
            "report": "Cannot decide which greeting wins.",
            "resume_condition": "The orchestrator must answer which greeting to keep.",
        })
        .to_string();
        repair.finish_repair_report(blocked).unwrap();

        assert_eq!(task.status, status::COORDINATING);
        let report = task
            .report
            .as_deref()
            .expect("the blocked report is persisted");
        assert!(report.contains("Cannot decide which greeting wins."));
        assert!(
            report.contains("Resume when: The orchestrator must answer which greeting to keep.")
        );
        let result = task
            .result
            .clone()
            .expect("the checkpoint commit is recorded");
        assert_ne!(result, base);
        assert!(
            git::is_clean(&worktree),
            "the repair checkpoint is committed"
        );
        assert_eq!(
            std::fs::read_to_string(worktree.join("hello.txt")).unwrap(),
            "user draft\nfrom worker\n"
        );
    }

    #[test]
    fn interrupted_repair_reconciles_durable_result_without_replaying_worker() {
        let Greeting {
            _directory,
            project,
            base,
            core,
            conversation,
            mut task,
            worktree,
        } = Greeting::new("reconciled\n");
        // The repair turn is scoped to the round it runs in.
        task.round = 1;
        core.store.update_task(&task).unwrap();
        let task_spec = task.spec.clone();
        let repair_turn = core
            .store
            .start_turn_with_assignment(
                &conversation,
                &format!("worker:{}", task.id),
                "codex",
                0,
                Some(&task.plan_id),
                Some(store::WorkflowAssignment::for_task(
                    "repair", &task.id, &task.spec,
                )),
                None,
            )
            .unwrap();
        let result = turn_result::TurnResult::Completed {
            summary: "Reconciled conflict".into(),
            report: "Merged both sides cleanly".into(),
            commit_message: "fix: reconcile hello.txt conflict".into(),
            selection: None,
        };
        core.store
            .save_turn_result(&repair_turn.id, &result)
            .unwrap();
        core.store
            .finish_turn(&repair_turn.id, TurnStatus::Done, None)
            .unwrap();

        // The stop falls after the first write of the apply step: the report
        // is recorded, the change is not transplanted, and `onto` cannot be
        // checked out yet.
        let missing = "0".repeat(40);
        let context = |onto: &str| {
            json!({"onto": onto, "change": base, "files": ["hello.txt"],
                   "outcome": "conflict", "base": base, "after": 0, "repaired": null})
        };
        task.status = status::WORKING.into();
        task.report = Some(result.encode().unwrap());
        task.feedback =
            Some(json!({"round": 1, "integration_repairs": 1, "repair": context(&missing)}));
        core.store.update_task(&task).unwrap();
        core.store.interrupt_running_turns().unwrap();
        let pending = core
            .store
            .pending_repair_recovery(&task)
            .unwrap()
            .expect("pending repair recovery claim");
        assert_eq!(pending.origin_turn_id, repair_turn.id);
        assert!(pending.result.is_some());
        let phase = continuation_phase(&core, &conversation, &task).unwrap();
        assert!(matches!(phase, ContinuationPhase::Repair(_)));

        let cancel = AtomicBool::new(false);
        let files = vec!["hello.txt".to_string()];
        let run = |task: &mut Task| {
            Repair::new(RepairParts {
                core: &core,
                conversation: &conversation,
                task,
                spec: &serde_json::from_value(task_spec.clone()).unwrap(),
                worktree: &worktree,
                onto: &base,
                change: &base,
                files: &files,
                outcome: Outcome::Conflict,
                cancel: &cancel,
            })
            .run()
        };
        run(&mut task).unwrap_err();
        core.store.interrupt_running_turns().unwrap();
        core.store.interrupt_unfinished_tasks().unwrap();
        assert!(
            core.store.pending_repair_recovery(&task).unwrap().is_some(),
            "a repair that is not applied keeps its claim"
        );
        let mut task = core
            .store
            .task_in_plan_by_id(&task.plan_id, "t1")
            .unwrap()
            .unwrap();
        let resolved = task.feedback.as_ref().unwrap()["repair"]["repaired"].clone();
        assert!(resolved.is_string(), "the resolver's commit is kept");
        task.feedback.as_mut().unwrap()["repair"]["onto"] = json!(base);
        core.store.update_task(&task).unwrap();

        run(&mut task).unwrap();
        assert_eq!(task.status, status::QUEUED);
        assert!(task.verdict.is_none());
        assert_eq!(
            task.feedback.as_ref().unwrap()["integration_repairs"],
            json!(1),
            "reconciling a durable repair result must not double-increment attempts"
        );
        assert!(task.feedback.as_ref().unwrap().get("repair").is_none());
        assert!(
            core.store.pending_repair_recovery(&task).unwrap().is_none(),
            "repair claim settled after reconciliation"
        );
        let attempted: i64 = core
            .store
            .db()
            .query_row("SELECT count(*) FROM integration_attempts", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(attempted, 1, "an applied repair counts as attempted");
        let applied = git::tree_identity(&project, task.result.as_ref().unwrap()).unwrap();

        // The stop falls inside the transplant, or before the claim is
        // settled: repeating it keeps the resolver's work and one review.
        git::ok(&worktree, &["reset", "--quiet", "--hard", &base]).unwrap();
        let mut saved = context(&base);
        saved["repaired"] = resolved;
        task.feedback.as_mut().unwrap()["repair"] = saved;
        core.store.update_task(&task).unwrap();
        core.store
            .db()
            .execute(
                "UPDATE interruption_claims SET disposition='pending',settled_ms=NULL",
                [],
            )
            .unwrap();
        run(&mut task).unwrap();
        assert_eq!(
            git::tree_identity(&project, task.result.as_ref().unwrap()).unwrap(),
            applied
        );
        assert_eq!(
            std::fs::read_to_string(worktree.join("hello.txt")).unwrap(),
            "reconciled\n"
        );
        assert_eq!(
            core.store
                .pending_mail(&conversation, &format!("reviewer:{}", task.id))
                .unwrap()
                .len(),
            1,
            "independent conflict review queued once"
        );
    }
}
