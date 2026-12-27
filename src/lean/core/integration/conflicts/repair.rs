use crate::lean::agent_tools::turn_inputs::ReadFor;
use crate::lean::core::worktree::paths::worktree_path;
use crate::lean::prompts;
use crate::lean::*;

pub(super) struct Repair<'a> {
    core: &'a Arc<Core>,
    conversation: &'a str,
    task: &'a mut Task,
    spec: &'a TaskContract,
    worktree: &'a Path,
    onto: &'a str,
    change: &'a str,
    files: &'a [String],
    outcome: Outcome,
    cancel: &'a AtomicBool,
    base: String,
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
        let base = parts.task.base.as_deref().unwrap_or_default().to_owned();
        Self {
            core: parts.core,
            conversation: parts.conversation,
            task: parts.task,
            spec: parts.spec,
            worktree: parts.worktree,
            onto: parts.onto,
            change: parts.change,
            files: parts.files,
            outcome: parts.outcome,
            cancel: parts.cancel,
            base,
            attempts,
        }
    }

    pub(super) fn run(&mut self) -> Result<()> {
        let Some(report) = self.request_repair()? else {
            return self.stop_repair();
        };
        self.finish_repair_report(report)
    }

    fn request_repair(&mut self) -> Result<Option<String>> {
        let prompt = self.prompt();
        self.record_attempt()?;
        self.core
            .set_status(self.conversation, self.task, status::WORKING)?;
        self.worker_report(&prompt)
    }

    fn stop_repair(&mut self) -> Result<()> {
        let worker = format!("worker:{}", self.task.id);
        self.core
            .stop_task(self.conversation, self.task, &worker, self.cancel)
    }

    fn finish_repair_report(&mut self, report: String) -> Result<()> {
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
            self.outcome,
            "run",
            &checkpoint,
            None,
            Some(&branch),
            self.files,
        );
        self.task.report = Some(checkpoint);
        self.task.verdict = None;
        self.core
            .wait_for_question(self.conversation, self.task, &request, false)
    }

    fn record_attempt(&mut self) -> Result<()> {
        // Only a turn started from here on can answer this repair.
        let after_turn = self.core.store.newest_turn_position(self.conversation)?;
        let feedback = self
            .task
            .feedback
            .get_or_insert_with(|| json!({"round": self.task.round}));
        feedback["integration_repairs"] = json!(self.attempts);
        feedback["repair_context"] = json!({
            "base": self.base,
            "onto": self.onto,
            "change": self.change,
            "files": self.files,
            "outcome": self.outcome.name(),
            "after_turn": after_turn,
        });
        Ok(())
    }

    fn prompt(&self) -> String {
        repair_prompt(
            self.files,
            &self.base,
            self.change,
            self.onto,
            self.spec.integration_batch,
        )
    }

    fn worker_report(&self, prompt: &str) -> Result<Option<String>> {
        let worker = format!("worker:{}", self.task.id);
        let setup = self.worker_setup(worker.clone());
        let Some(answer) = self.core.turn_as(
            TurnCaller::IntegrationRepair,
            setup,
            self.cancel,
            |_, inputs| {
                let spec = inputs.task_contract(self.spec, ReadFor::Work);
                Ok(self.worker_prompt(prompt, &spec))
            },
        )?
        else {
            return Ok(None);
        };
        Ok(Some(answer))
    }

    fn worker_setup(&self, worker: String) -> TurnSetup<'_> {
        TurnSetup {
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
                .resolve_chain(self.spec.kind, RoleKind::Executor),
            cwd: self.worktree.to_path_buf(),
            add_dirs: vec![],

            upto_message: 0,
            review_generation: None,
        }
    }

    fn worker_prompt(&self, prompt: &str, spec: &TaskContract) -> String {
        tasks::worker_turn_prompt(&self.worktree.to_string_lossy(), spec, Some(prompt), "")
    }

    fn persist_repair(&mut self, report: String) -> Result<()> {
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
        if let Some(context) = self
            .task
            .feedback
            .as_ref()
            .and_then(|previous| previous.get("repair_context"))
        {
            feedback.insert("repair_context".into(), context.clone());
        }
        feedback.insert("round".into(), json!(self.task.round));
        feedback.insert("integration_repairs".into(), json!(self.attempts));
        self.task.feedback = Some(serde_json::Value::Object(feedback));
        self.core.store.update_task(self.task)?;
        if self.transplanted() {
            return Ok(());
        }
        let result = git::transplant_repair(
            self.worktree,
            &self.base,
            self.onto,
            git::CommitPurpose::Repair,
        )?;
        self.task.base = Some(self.onto.to_owned());
        self.task.result = Some(result);
        if let Some(feedback) = &mut self.task.feedback {
            feedback["repair_context"]["transplanted"] = json!(true);
        }
        self.core.store.update_task(self.task)
    }

    fn transplanted(&self) -> bool {
        self.task
            .feedback
            .as_ref()
            .is_some_and(|feedback| feedback["repair_context"]["transplanted"] == true)
    }

    fn queue_review(&mut self) -> Result<()> {
        if self.spec.integration_batch {
            return self
                .core
                .set_status(self.conversation, self.task, status::WORKING);
        }
        let reviewer = format!("reviewer:{}", self.task.id);
        let text = self.review_prompt();
        let queued = self
            .core
            .store
            .pending_mail(self.conversation, &reviewer)?
            .iter()
            .any(|mail| mail.text == text);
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
        self.core
            .set_status(self.conversation, self.task, status::QUEUED)
    }

    fn review_prompt(&self) -> String {
        format!(
            prompts::template!(CONFLICT_REVIEW_PROMPT),
            files = self.files.join(", "),
            base = self.base,
            change = self.change,
            onto = self.onto,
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

impl Core {
    /// Applies the answer of the recovered repair turn `turn`. A stop during a
    /// later repair leaves that repair's context on the task; the answer was
    /// applied before it, so only the rest of a batch is still to do.
    pub(in crate::lean) fn recover_integration_repair(
        self: &Arc<Self>,
        conversation: &str,
        task: &mut Task,
        turn: &str,
        answer: Option<String>,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let spec: TaskContract = serde_json::from_value(task.spec.clone())?;
        let worktree = worktree_path(&self.state, task)?;
        require(
            worktree.exists(),
            "integration repair worktree is missing; recover the task manually",
        )?;
        let context = task
            .feedback
            .as_ref()
            .and_then(|feedback| feedback.get("repair_context"))
            .ok_or_else(|| {
                Error::Invalid(
                    "integration repair context is missing; recover the task manually".into(),
                )
            })?
            .clone();
        let after_turn = context["after_turn"]
            .as_i64()
            .ok_or_else(|| Error::Invalid("integration repair turn order is missing".into()))?;
        if !self.store.turn_started_after(turn, after_turn)? {
            if spec.integration_batch {
                self.set_status(conversation, task, status::WORKING)?;
                self.resume_batch_integration(conversation, task, None, cancel)?;
            }
            return Ok(());
        }
        let commit = |key: &str| {
            context[key].as_str().map(str::to_owned).ok_or_else(|| {
                Error::Invalid(format!("integration repair {key} commit is missing"))
            })
        };
        let (base, onto, change) = (commit("base")?, commit("onto")?, commit("change")?);
        let files: Vec<String> = serde_json::from_value(context["files"].clone())?;
        let outcome = context["outcome"]
            .as_str()
            .and_then(Outcome::named)
            .ok_or_else(|| Error::Invalid("integration repair outcome is missing".into()))?;
        let attempts = repair_count(task).max(1);
        let mut repair = Repair {
            core: self,
            conversation,
            task,
            spec: &spec,
            worktree: &worktree,
            onto: &onto,
            change: &change,
            files: &files,
            outcome,
            cancel,
            base,
            attempts,
        };
        match answer {
            Some(report) => repair.finish_repair_report(report)?,
            None => repair.stop_repair()?,
        }
        if spec.integration_batch && task.status == status::WORKING {
            self.resume_batch_integration(conversation, task, Some(&change), cancel)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn conflict_repair_handles_report_blocker_with_checkpoint() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        let state = directory.path().join("state");
        std::fs::create_dir_all(&project).unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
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
            .unwrap();
        let mut task = core
            .store
            .add_plan(
                &conversation.id,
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
        let spec: TaskContract = serde_json::from_value(task.spec.clone()).unwrap();
        let worktree = directory.path().join("writer");
        git::add_worktree(&project, &worktree, "test-writer", &base).unwrap();
        std::fs::write(worktree.join("hello.txt"), "user draft\nfrom worker\n").unwrap();
        let cancel = AtomicBool::new(false);
        let files = vec!["hello.txt".to_string()];
        let mut repair = Repair::new(RepairParts {
            core: &core,
            conversation: &conversation.id,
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
}
