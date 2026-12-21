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
    evidence_task: Task,
    repair_changed_files: Vec<String>,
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
        let mut evidence_task = (*parts.task).clone();
        evidence_task.round += 1;
        evidence_task.base = Some(parts.onto.to_owned());
        // Early repair rows never require the original result or the future
        // transplant result. The live task keeps its original result until the
        // repair is successfully transplanted.
        evidence_task.result = None;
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
            evidence_task,
            repair_changed_files: Vec::new(),
        }
    }

    pub(super) fn run(&mut self) -> Result<()> {
        // The scheduler advances the live round when it queues the independent
        // review. Capture that next round here without changing the live round,
        // base, or original result during the repair worker turn. The evidence
        // clone already names the snapshot onto which the repair will transplant;
        // the live base is advanced only by a successful transplant.
        crate::lean::core::task::hygiene_evidence::repair_baseline(
            self.core,
            &self.evidence_task,
            self.spec,
            self.worktree,
        )?;
        let Some(report) = self.request_repair()? else {
            return self.stop_repair();
        };
        self.finish_repair_report(report)
    }

    fn request_repair(&mut self) -> Result<Option<String>> {
        let prompt = self.prompt();
        self.record_attempt();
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
                self.task.result = Some(self.commit_checkpoint()?);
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
        self.task.result = Some(self.commit_checkpoint()?);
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

    fn commit_checkpoint(&mut self) -> Result<String> {
        crate::lean::core::task::hygiene_evidence::pre_commit(
            self.core,
            &self.evidence_task,
            self.spec,
            self.worktree,
        )?;
        let result = git::commit_all(self.worktree, git::CommitPurpose::Checkpoint)?;
        self.evidence_task.result = Some(result.clone());
        crate::lean::core::task::hygiene_evidence::post_commit(
            self.core,
            &self.evidence_task,
            self.spec,
            self.worktree,
        )?;
        Ok(result)
    }

    fn record_attempt(&mut self) {
        self.task
            .feedback
            .get_or_insert_with(|| json!({"round": self.task.round}))["integration_repairs"] =
            json!(self.attempts);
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
        let Some(answer) = self.core.turn(setup, self.cancel, |_, inputs| {
            let spec = inputs.task_contract(
                self.spec,
                crate::lean::agent_tools::turn_inputs::ReadFor::Work,
            );
            self.worker_prompt(prompt, &spec)
        })?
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
                .resolve(self.spec.kind, RoleKind::Executor),
            cwd: self.worktree.to_path_buf(),
            add_dirs: vec![],

            upto_message: 0,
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
        feedback.insert("round".into(), json!(self.task.round));
        feedback.insert("integration_repairs".into(), json!(self.attempts));
        self.task.feedback = Some(serde_json::Value::Object(feedback));
        self.core.store.update_task(self.task)?;
        crate::lean::core::task::hygiene_evidence::pre_commit(
            self.core,
            &self.evidence_task,
            self.spec,
            self.worktree,
        )?;
        let result = git::transplant_repair(
            self.worktree,
            &self.base,
            self.onto,
            git::CommitPurpose::Repair,
        )?;
        // Propagate git errors: defaulting to an empty list would let
        // queue_review resume the batch without independent review.
        self.repair_changed_files = git::changed_files(self.worktree, self.onto, &result)?;
        self.task.base = Some(self.onto.to_owned());
        self.task.result = Some(result.clone());
        self.evidence_task.result = Some(result);
        crate::lean::core::task::hygiene_evidence::post_commit(
            self.core,
            &self.evidence_task,
            self.spec,
            self.worktree,
        )?;
        self.core.store.update_task(self.task)
    }

    fn queue_review(&mut self) -> Result<()> {
        if self.spec.integration_batch {
            // A batch repair that introduces code changes needs independent
            // review before the batch continues; options-related repairs
            // keep their existing path. With no reviewer queued for batch
            // repairs, block instead of landing unreviewed code.
            // Options-related repairs (Options tasks, options-owned tasks,
            // and tasks with an options prerequisite) keep their path.
            let options_related = crate::lean::tasks::is_options_related(self.spec);
            if self.spec.changes_code() && !options_related && !self.repair_changed_files.is_empty()
            {
                return self.core.stop(
                    self.conversation,
                    self.task,
                    status::NEEDS_USER,
                    Some("batch conflict repair introduced code changes; independent review is required before batch integration continues"),
                );
            }
            return self
                .core
                .set_status(self.conversation, self.task, status::WORKING);
        }
        let reviewer = format!("reviewer:{}", self.task.id);
        self.core.store.add_mail(
            self.conversation,
            &reviewer,
            &Mail {
                id: 0,
                sender: RUNTIME.into(),
                recipient: reviewer.clone(),
                kind: "agent_work".into(),
                text: self.review_prompt(),
                created_ms: 0,
                delivered_turn: None,
                delivered_ms: None,
                state: "queued".into(),
            },
        )?;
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
        // The production entry point establishes this baseline in `run`
        // before asking the worker for a report. The direct checkpoint test
        // must set up the same provenance precondition explicitly.
        crate::lean::core::task::hygiene_evidence::repair_baseline(
            &core,
            &repair.evidence_task,
            &spec,
            &worktree,
        )
        .unwrap();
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
