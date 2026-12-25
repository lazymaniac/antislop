use crate::lean::core::integration::conflicts::conflict_basis;
use crate::lean::core::task::feedback_helpers::land;
use crate::lean::*;

pub(super) struct Integration<'a> {
    core: &'a Arc<Core>,
    conversation: &'a str,
    task: &'a mut Task,
    spec: &'a TaskContract,
    project: &'a Path,
    worktree: &'a Path,
    config: &'a Config,
    cancel: &'a AtomicBool,
}

impl<'a> Integration<'a> {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        core: &'a Arc<Core>,
        conversation: &'a str,
        task: &'a mut Task,
        spec: &'a TaskContract,
        project: &'a Path,
        worktree: &'a Path,
        config: &'a Config,
        cancel: &'a AtomicBool,
    ) -> Self {
        Self {
            core,
            conversation,
            task,
            spec,
            project,
            worktree,
            config,
            cancel,
        }
    }

    pub(super) fn run(mut self, lock: std::sync::MutexGuard<'_, ()>) -> Result<()> {
        // The keyed conversation source scope protects Git; no global lock is held.
        let base = self.task.base.clone().unwrap_or_default();
        let result = git::head(self.worktree)?;
        if result == base {
            return self.finish_no_changes();
        }
        if let Some((landed, commit)) = self.core.task_landing(self.task)?
            && git::tree_identity(self.worktree, &landed).ok()
                == git::tree_identity(self.worktree, &result).ok()
        {
            let outcome = commit.map_or(git::Integration::Applied, git::Integration::Committed);
            self.task.result = Some(landed.clone());
            return self.finish_outcome(&base, &landed, outcome);
        }
        let change = self.create_change(&base)?;
        let outcome = self.apply_change(&base, &change)?;
        let landed = match &outcome {
            git::Integration::Committed(commit) => Some(Some(commit.as_str())),
            git::Integration::Applied => Some(None),
            _ => None,
        };
        if let Some(commit) = landed {
            self.core
                .record_plan_landing_as(self.task, &change, commit)?;
        }
        if let Some((kind, files, onto)) = self.register_conflict_repair(&change, &outcome)? {
            drop(lock);
            return self.core.repair_integration(
                self.conversation,
                self.task,
                self.spec,
                self.worktree,
                &onto,
                &change,
                kind,
                &files,
                self.cancel,
            );
        }
        self.finish_outcome(&base, &change, outcome)
    }

    fn finish_no_changes(self) -> Result<()> {
        self.core.store.assert_task_inputs(self.task)?;
        crate::lean::task_failure::append_integration_report_entry(
            self.task,
            "integration",
            "no file changes",
        );
        land(
            self.task,
            Outcome::NoChanges,
            "run",
            "no file changes",
            None,
            None,
            &[],
        );
        self.core
            .set_status(self.conversation, self.task, status::APPROVED)
    }

    fn create_change(&mut self, base: &str) -> Result<String> {
        let change = git::squash(self.worktree, base, git::CommitPurpose::TaskResult)?;
        self.task.result = Some(change.clone());
        Ok(change)
    }

    fn apply_change(&self, base: &str, change: &str) -> Result<git::Integration> {
        self.core.store.assert_task_inputs(self.task)?;
        self.spec
            .validate_change_paths(&git::changed_files(self.worktree, base, change)?)?;
        if self.spec.delivery == Some(tasks::DeliveryMode::Untracked) {
            return self.core.deliver_artifact_change(
                self.task,
                self.spec,
                self.project,
                base,
                change,
                self.cancel,
            );
        }
        let session_tree = self
            .core
            .session_worktree(self.conversation, self.project)?;
        git::integrate(
            &session_tree,
            base,
            change,
            self.config.policy.local_commits,
        )
    }

    fn register_conflict_repair(
        &self,
        change: &str,
        outcome: &git::Integration,
    ) -> Result<Option<(Outcome, Vec<String>, String)>> {
        if self.spec.delivery == Some(tasks::DeliveryMode::Untracked) {
            return Ok(None);
        }
        let Some((kind, files)) = conflict_with_files(outcome) else {
            return Ok(None);
        };
        let session_tree = self
            .core
            .session_worktree(self.conversation, self.project)?;
        let onto = git::snapshot(&session_tree, git::CommitPurpose::ConflictSnapshot)?;
        let basis = conflict_basis(
            &session_tree,
            self.task.base.as_deref().unwrap_or(change),
            change,
            &onto,
        )?;
        let attempted: bool = self.core.store.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM integration_attempts
             WHERE task_id=?1 AND generation=?2 AND basis=?3)",
            rusqlite::params![self.task.id, self.task.input_generation, basis],
            |row| row.get(0),
        )?;
        if attempted
            && self
                .core
                .store
                .pending_repair_recovery(self.task)?
                .is_none()
        {
            return Ok(None);
        }
        Ok(Some((kind, files.to_vec(), onto)))
    }

    fn finish_outcome(self, base: &str, change: &str, outcome: git::Integration) -> Result<()> {
        let target = if self.spec.delivery == Some(tasks::DeliveryMode::Untracked) {
            self.project.to_path_buf()
        } else {
            self.core
                .session_worktree(self.conversation, self.project)?
        };
        let landed = git::changed_files(&target, base, change)?;
        let landing = super::landing::record(
            self.core,
            self.conversation,
            self.task,
            self.spec,
            &outcome,
            &landed,
            &target,
        )?;
        if landing.status == status::APPROVED {
            self.record_result_documents(&target, change, &landed)?;
        }
        self.complete_landing(landing)
    }

    fn record_result_documents(
        &self,
        target: &Path,
        source_commit: &str,
        landed: &[String],
    ) -> Result<()> {
        let landed = landed.iter().collect::<std::collections::HashSet<_>>();
        for path in &self.spec.outputs {
            if !landed.contains(path) {
                continue;
            }
            let file = git::artifact_file(target, source_commit, path)?;
            let Some(prepared) = self.core.store.spool_text_content(file)? else {
                continue;
            };
            self.core.store.record_spooled_document(
                self.conversation,
                &self.task.id,
                path,
                source_commit,
                prepared,
            )?;
        }
        Ok(())
    }

    fn complete_landing(self, landing: super::landing::Landing) -> Result<()> {
        crate::lean::task_failure::append_integration_report_entry(
            self.task,
            "integration",
            &landing.text,
        );
        if landing.status == status::APPROVED {
            self.core
                .set_status(self.conversation, self.task, landing.status)?;
            let approval_took_effect = self.task.status == status::APPROVED;
            if approval_took_effect && self.spec.integration_batch {
                self.core.forget_task_landing(self.task)?;
            }
            return Ok(());
        }
        self.core.stop(
            self.conversation,
            self.task,
            landing.status,
            Some(&landing.text),
        )
    }
}

fn conflict_with_files(outcome: &git::Integration) -> Option<(Outcome, &[String])> {
    match outcome {
        git::Integration::Conflict(files) => Some((Outcome::Conflict, files)),
        git::Integration::UserEdits(files) => Some((Outcome::UserEdits, files)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use tempfile::TempDir;

    #[test]
    fn successful_output_selection_uses_only_landed_declared_text_files() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        let state = directory.path().join("state");
        std::fs::create_dir_all(&project).unwrap();
        assert!(
            Command::new("git")
                .args(["init", "-q"])
                .current_dir(&project)
                .status()
                .unwrap()
                .success()
        );
        std::fs::write(project.join("source.txt"), "base").unwrap();
        let base = git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
        let config =
            Config::from_toml(include_str!("../../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&state, config.clone()).unwrap();
        let conversation = core
            .store
            .create_conversation(project.to_str().unwrap())
            .unwrap();
        let request_text = "Write the declared output";
        let request = core
            .store
            .add_message(&conversation.id, "user", request_text)
            .unwrap();
        core.store
            .interview_summary(&conversation.id, request_text, request.seq)
            .unwrap();
        core.store.confirm_scope_for_test(&conversation.id);
        core.create_session_branch(&conversation.id, &project)
            .unwrap();
        let run = core
            .store
            .create_scope(&conversation.id, request_text)
            .unwrap();
        let mut task = core
            .store
            .add_plan(
                &conversation.id,
                &[json!({
                    "id":"writer",
                    "title":"Write outputs",
                    "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Create the declared text file",
                    "kind":"writing",
                    "change_kind":"artifact",


                    "outputs":["brief.md", "image.md"],
                    "reviewer":{"summary":"Check outputs"}
                })],
            )
            .unwrap()
            .remove(0);
        core.store
            .bind_plan_scope(&conversation.id, &task.plan_id, &run.id)
            .unwrap();
        let spec: TaskContract = serde_json::from_value(task.spec.clone()).unwrap();
        let worktree = directory.path().join("writer");
        git::add_worktree(&project, &worktree, "test-writer", &base).unwrap();
        std::fs::write(worktree.join("brief.md"), "Deliverable café").unwrap();
        std::fs::write(worktree.join("image.md"), b"\0\xff\x01").unwrap();
        std::fs::write(worktree.join("agent-report.txt"), "Internal worker report").unwrap();
        let change = git::commit_paths(
            &worktree,
            &["brief.md".into(), "image.md".into()],
            git::CommitPurpose::TestFixture,
        )
        .unwrap();
        task.status = status::WORKING.into();
        task.base = Some(base.clone());
        task.result = Some(change.clone());
        core.store.update_task(&task).unwrap();

        core.integrate(
            &conversation.id,
            &mut task,
            &spec,
            &project,
            &worktree,
            &config,
            &AtomicBool::new(false),
        )
        .unwrap();

        let documents = core.store.result_documents(&conversation.id).unwrap();
        assert_eq!(documents.len(), 1);
        assert_eq!(task.status, status::APPROVED);
        assert_eq!(documents[0].path, "brief.md");
        assert_eq!(documents[0].source_commit, task.result.clone().unwrap());
        assert_eq!(
            core.store
                .result_document_chunk(&conversation.id, &documents[0].id, 0)
                .unwrap()
                .text,
            "Deliverable café"
        );
    }

    #[test]
    fn changed_files_error_prevents_landing_from_being_approved() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        let state = directory.path().join("state");
        std::fs::create_dir_all(&project).unwrap();
        let config =
            Config::from_toml(include_str!("../../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&state, config.clone()).unwrap();
        let conversation = core
            .store
            .create_conversation(project.to_str().unwrap())
            .unwrap();
        let mut task = core
            .store
            .add_plan(
                &conversation.id,
                &[json!({
                    "id":"writer",
                    "title":"Write output",
                    "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Create the declared text file",
                    "kind":"writing",
                    "change_kind":"artifact",
                    "delivery":"untracked",
                    "outputs":["brief.md"],
                    "reviewer":{"summary":"Check output"}
                })],
            )
            .unwrap()
            .remove(0);
        let spec: TaskContract = serde_json::from_value(task.spec.clone()).unwrap();
        let cancel = AtomicBool::new(false);
        let integration = Integration {
            core: &core,
            conversation: &conversation.id,
            task: &mut task,
            spec: &spec,
            project: &project,
            worktree: &project,
            config: &config,
            cancel: &cancel,
        };

        let result = integration.finish_outcome("base", "change", git::Integration::Applied);

        assert!(result.is_err());
        assert_ne!(task.status, status::APPROVED);
        assert!(
            core.store
                .result_documents(&conversation.id)
                .unwrap()
                .is_empty()
        );
    }

    struct GreetingWriter {
        _directory: TempDir,
        project: PathBuf,
        worktree: PathBuf,
        base: String,
        config: Config,
        core: Arc<Core>,
        conversation: String,
        task: Task,
        spec: TaskContract,
    }

    impl GreetingWriter {
        fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let project = directory.path().join("project");
            let state = directory.path().join("state");
            std::fs::create_dir_all(&project).unwrap();
            assert!(
                Command::new("git")
                    .args(["init", "-q"])
                    .current_dir(&project)
                    .status()
                    .unwrap()
                    .success()
            );
            std::fs::write(project.join("hello.txt"), "base\n").unwrap();
            let base = git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
            let mut config =
                Config::from_toml(include_str!("../../../../../examples/antislop.toml")).unwrap();
            config.policy.local_commits = true;
            let core = Core::open(&state, config.clone()).unwrap();
            let conversation = core
                .store
                .create_conversation(project.to_str().unwrap())
                .unwrap()
                .id;
            core.create_session_branch(&conversation, &project).unwrap();
            let mut task = core
                .store
                .add_plan(
                    &conversation,
                    &[json!({
                        "id":"writer",
                        "title":"Write greeting",
                        "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],
                        "goal":"Create hello.txt",
                        "kind":"implementation",
                        "change_kind":"code",
                        "reviewer":{"summary":"Check greeting"}
                    })],
                )
                .unwrap()
                .remove(0);
            task.base = Some(base.clone());
            let spec = serde_json::from_value(task.spec.clone()).unwrap();
            let worktree = directory.path().join("writer");
            git::add_worktree(&project, &worktree, "test-writer", &base).unwrap();
            Self {
                _directory: directory,
                project,
                worktree,
                base,
                config,
                core,
                conversation,
                task,
                spec,
            }
        }

        fn write_greeting(&mut self, text: &str) {
            std::fs::write(self.worktree.join("hello.txt"), text).unwrap();
            self.task.status = status::WORKING.into();
            self.task.result =
                Some(git::commit_all(&self.worktree, git::CommitPurpose::TestFixture).unwrap());
            self.core.store.update_task(&self.task).unwrap();
        }

        fn commit_in_session(&self, path: &str, text: &str) {
            let session = self
                .core
                .session_worktree(&self.conversation, &self.project)
                .unwrap();
            std::fs::write(session.join(path), text).unwrap();
            git::commit_all(&session, git::CommitPurpose::TestFixture).unwrap();
        }

        fn integrate(&mut self) {
            self.core
                .integrate(
                    &self.conversation,
                    &mut self.task,
                    &self.spec,
                    &self.project,
                    &self.worktree,
                    &self.config,
                    &AtomicBool::new(false),
                )
                .unwrap();
        }
    }

    #[test]
    fn a_repair_stopped_before_its_turn_is_requested_again_and_counted_once() {
        let mut writer = GreetingWriter::new();
        writer.write_greeting("task\n");
        writer.commit_in_session("hello.txt", "concurrent\n");

        // A stop that arrives after landing started, before the repair turn.
        let (cancel, landing) = (AtomicBool::new(true), Mutex::new(()));
        for _ in 0..2 {
            Integration::new(
                &writer.core,
                &writer.conversation,
                &mut writer.task,
                &writer.spec,
                &writer.project,
                &writer.worktree,
                &writer.config,
                &cancel,
            )
            .run(landing.lock().unwrap())
            .unwrap();
            assert_eq!(writer.task.status, status::QUEUED);
            let feedback = writer.task.feedback.as_ref().unwrap();
            assert_eq!(feedback["repair"]["base"], json!(writer.base), "{feedback}");
            assert_eq!(feedback["integration_repairs"], json!(1), "{feedback}");
        }
    }

    #[test]
    fn resumed_landing_reports_its_own_commit_after_a_later_landing() {
        let mut writer = GreetingWriter::new();
        writer.write_greeting("hello");
        writer.integrate();
        let first = writer.task.feedback.as_ref().unwrap()["integration"].clone();
        assert_eq!(first["outcome"], "committed", "{first}");

        // Another task lands, then the stop before APPROVED is resumed.
        writer.commit_in_session("other.txt", "other");
        writer.task.status = status::WORKING.into();
        writer.task.feedback = None;
        writer.core.store.update_task(&writer.task).unwrap();
        writer.integrate();

        assert_eq!(writer.task.feedback.as_ref().unwrap()["integration"], first);
    }
}
