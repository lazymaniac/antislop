use super::*;
use crate::lean::daemon::SessionActionResult;
use crate::lean::git::{SessionMergeOutcome, merge_session_into_main};

impl Core {
    pub(super) fn merge_session_with_main_tool(
        &self,
        conversation: &str,
        turn: &str,
    ) -> Result<Value> {
        let merged = self.operation(conversation).and_then(|operation| {
            git::cancelled_by(&operation.cancel, || self.merge_session(conversation))
        });
        let result = match merged {
            Ok(MergeStep::Finished(result)) => result,
            Ok(MergeStep::Resolve(conflicts)) => return Ok(conflicts),
            Err(error) => SessionActionResult::Failed {
                details: error.to_string(),
            },
        };
        let payload = json!({
            "action": crate::lean::daemon::SessionActionKind::MergeWithMain,
            "result": result,
        });
        self.store.append_event(
            conversation,
            Some(turn),
            None,
            "session_action_result",
            &payload,
        )?;
        Ok(payload["result"].clone())
    }

    fn merge_session(&self, conversation: &str) -> Result<MergeStep> {
        let finished = |result| Ok(MergeStep::Finished(result));
        let project = PathBuf::from(self.store.conversation(conversation)?.project);
        let completion = self.store.db().query_row(
            "SELECT payload FROM events WHERE conversation_id=?1 AND kind='session_completed' AND json_extract(payload,'$.cleanup_complete')=1 ORDER BY seq DESC LIMIT 1",
            [conversation],
            |row| row.get::<_, String>(0),
        ).optional()?.map(|payload| serde_json::from_str::<Value>(&payload)).transpose()?;
        let recorded = self.persisted_session_branch(conversation)?;
        let branch = match (&completion, &recorded) {
            (Some(completion), _) => completion["branch"].as_str(),
            (None, recorded) => recorded.as_deref(),
        };
        let Some(branch) = branch else {
            return finished(SessionActionResult::MissingInputs {
                inputs: vec!["session branch with finished work".into()],
            });
        };
        let branch = &self.store.current_session_branch(conversation, branch)?;
        if !self.is_merge_source(conversation, branch, recorded.as_deref())? {
            return finished(SessionActionResult::Failed {
                details: format!(
                    "completed session records unexpected source branch {branch:?}; refusing to merge it into main"
                ),
            });
        }
        if let Some(reason) = self.unfinished_work(conversation, branch, completion.as_ref())? {
            return finished(SessionActionResult::Failed { details: reason });
        }
        let _integration = self.locks.integration();
        self.require_repaired_session_checkout(conversation)?;
        self.preserve_session_result(conversation)?;
        let scratch = self.session_merge_path(conversation)?;
        self.store.require_repaired("merge checkout", &scratch)?;
        let outcome = merge_session_into_main(&project, branch, &scratch)?;
        finished(match outcome {
            SessionMergeOutcome::Succeeded {
                commit,
                combined,
                backup,
            } => {
                let mut summary = format!("Merged {branch} into main at commit {commit}.");
                if let Some(backup) = backup {
                    summary.push_str(&format!(
                        " Uncommitted changes in {} were combined with the merge and are still uncommitted; the versions from before are kept in {backup}.",
                        combined.join(", ")
                    ));
                }
                SessionActionResult::Succeeded { summary }
            }
            SessionMergeOutcome::Conflicts {
                checkout,
                files,
                local_changes,
            } => {
                return Ok(MergeStep::Resolve(json!({
                    "status": "conflicts",
                    "checkout": checkout,
                    "files": files,
                    "with": if local_changes { "uncommitted changes on main" } else { "commits on main" },
                    "next": crate::lean::prompts::RESOLVE_MERGE_CONFLICTS,
                })));
            }
            SessionMergeOutcome::Failed { details } => SessionActionResult::Failed { details },
            SessionMergeOutcome::MissingInputs { inputs } => {
                SessionActionResult::MissingInputs { inputs }
            }
        })
    }

    fn is_merge_source(
        &self,
        conversation: &str,
        branch: &str,
        recorded: Option<&str>,
    ) -> Result<bool> {
        let renamed = self.store.renamed_session_branch(conversation)?;
        let expected = match recorded {
            Some(recorded) => branch == recorded,
            None => {
                renamed.is_some_and(|(_, current)| current == branch)
                    || branch.starts_with("antislop/session/")
                    || crate::lean::turn_result::validate_session_branch_name(branch).is_ok()
            }
        };
        Ok(branch != "main" && expected)
    }

    /// Why the session branch does not hold a finished result yet.
    fn unfinished_work(
        &self,
        conversation: &str,
        branch: &str,
        completion: Option<&Value>,
    ) -> Result<Option<String>> {
        if self.activity.plan_running(conversation) {
            return Ok(Some(
                "The plan is still running. Merge after it finishes and its results are reported."
                    .into(),
            ));
        }
        let tasks = self.store.latest_plan(conversation)?;
        let project = self.store.conversation(conversation)?.project;
        // Nothing was added since the last completed goal, so a plan that was
        // only drafted, or stopped before it delivered, does not matter.
        if let Some(completed) = completion.and_then(|payload| payload["commit"].as_str()) {
            let tip = git::ok(
                Path::new(&project),
                &["rev-parse", &format!("refs/heads/{branch}")],
            );
            if tip.is_ok_and(|tip| tip == completed) {
                return Ok(None);
            }
        }
        if tasks.is_empty() {
            return Ok(completion
                .is_none()
                .then(|| "This session has no finished work to merge.".into()));
        }
        let open: Vec<_> = tasks
            .iter()
            .filter(|task| task.status != status::APPROVED)
            .map(|task| {
                let id = task.spec["id"].as_str().unwrap_or(&task.id);
                format!("{id} ({})", task.status)
            })
            .collect();
        if !open.is_empty() {
            return Ok(Some(format!(
                "The accepted plan is not finished. Open tasks: {}.",
                open.join(", ")
            )));
        }
        let rejected = self
            .store
            .latest_audit_event(conversation)?
            .is_some_and(|audit| {
                audit.payload["plan"] == tasks[0].plan_id && audit.payload["approved"] != true
            });
        Ok(rejected.then(|| {
            "The final audit did not approve this result. Settle its findings before merging."
                .into()
        }))
    }
}

/// A finished merge, or conflicts the orchestrator resolves before calling again.
enum MergeStep {
    Finished(SessionActionResult),
    Resolve(Value),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use std::process::Command;

    fn git(path: &std::path::Path, args: &[&str]) {
        let output = Command::new("git")
            .arg("-C")
            .arg(path)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn orchestrator_merge_tool_records_confirmed_result_in_same_conversation() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        let state = directory.path().join("state");
        std::fs::create_dir_all(&project).unwrap();
        git(&project, &["init", "--initial-branch=main"]);
        git(&project, &["config", "user.name", "Test User"]);
        git(&project, &["config", "user.email", "test@example.test"]);
        std::fs::write(project.join("base.txt"), "base\n").unwrap();
        git(&project, &["add", "base.txt"]);
        git(&project, &["commit", "-m", "base"]);
        git(&project, &["branch", "antislop/session/tool-test"]);
        git(&project, &["checkout", "antislop/session/tool-test"]);
        std::fs::write(project.join("session.txt"), "result\n").unwrap();
        git(&project, &["add", "session.txt"]);
        git(&project, &["commit", "-m", "session result"]);
        git(&project, &["checkout", "main"]);

        let config = Config::from_toml(include_str!("../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&state, config).unwrap();
        let conversation = core
            .store
            .create_conversation(project.to_str().unwrap())
            .unwrap();
        core.store
            .append_event(
                &conversation.id,
                None,
                None,
                "session_completed",
                &json!({"cleanup_complete":true,"branch":"antislop/session/tool-test"}),
            )
            .unwrap();
        let turn = core
            .store
            .start_turn(&conversation.id, ORCHESTRATOR, "codex", 1, None)
            .unwrap();

        let result = core
            .agent_tool(
                &conversation.id,
                ORCHESTRATOR,
                &turn.id,
                "merge_session_with_main",
                &json!({}),
            )
            .unwrap();
        assert_eq!(result["status"], "succeeded");
        assert!(result["summary"].as_str().unwrap().contains("into main"));
        assert_eq!(core.store.conversations().unwrap().len(), 1);
        let event: String = core.store.db().query_row(
            "SELECT payload FROM events WHERE conversation_id=?1 AND kind='session_action_result' ORDER BY seq DESC LIMIT 1",
            [&conversation.id],
            |row| row.get(0),
        ).unwrap();
        let event: Value = serde_json::from_str(&event).unwrap();
        assert_eq!(event["action"], "merge_with_main");
        assert_eq!(event["result"], result);
        assert_eq!(
            String::from_utf8_lossy(
                &Command::new("git")
                    .arg("-C")
                    .arg(&project)
                    .args(["show", "HEAD:session.txt"])
                    .output()
                    .unwrap()
                    .stdout
            ),
            "result\n"
        );
    }

    const BRANCH: &str = "antislop/session/merge";

    /// A session that finished `file.txt` on its branch while main changed the
    /// same line, or another file when `diverging` is false.
    struct MergeFixture {
        _directory: tempfile::TempDir,
        project: PathBuf,
        core: std::sync::Arc<Core>,
        conversation: String,
        turn: String,
    }

    impl MergeFixture {
        fn new(diverging: bool) -> Self {
            let directory = tempfile::tempdir().unwrap();
            let project = directory.path().join("project");
            std::fs::create_dir_all(&project).unwrap();
            git(&project, &["init", "--initial-branch=main"]);
            git(&project, &["config", "user.name", "Test User"]);
            git(&project, &["config", "user.email", "test@example.test"]);
            let commit = |file: &str, text: &str| {
                std::fs::write(project.join(file), text).unwrap();
                git(&project, &["add", file]);
                git(&project, &["commit", "-m", text.trim()]);
            };
            commit("file.txt", "base\n");
            commit("notes.txt", "notes\n");
            git(&project, &["checkout", "-b", BRANCH]);
            commit("file.txt", "session edit\n");
            git(&project, &["checkout", "main"]);
            commit(
                if diverging { "file.txt" } else { "other.txt" },
                "main edit\n",
            );
            let config =
                Config::from_toml(include_str!("../../../examples/antislop.toml")).unwrap();
            let core = Core::open(&directory.path().join("state"), config).unwrap();
            let conversation = core
                .store
                .create_conversation(project.to_str().unwrap())
                .unwrap()
                .id;
            core.store
                .append_event(
                    &conversation,
                    None,
                    None,
                    "session_completed",
                    &json!({"cleanup_complete":true,"branch":BRANCH}),
                )
                .unwrap();
            let turn = core
                .store
                .start_turn(&conversation, ORCHESTRATOR, "codex", 1, None)
                .unwrap()
                .id;
            Self {
                _directory: directory,
                project,
                core,
                conversation,
                turn,
            }
        }

        fn merge(&self) -> Value {
            self.core
                .agent_tool(
                    &self.conversation,
                    ORCHESTRATOR,
                    &self.turn,
                    "merge_session_with_main",
                    &json!({}),
                )
                .unwrap()
        }

        fn recorded(&self) -> Vec<Value> {
            self.core
                .store
                .events_since(&self.conversation, 0, 1000)
                .unwrap()
                .into_iter()
                .filter(|event| event.kind == "session_action_result")
                .map(|event| event.payload["result"].clone())
                .collect()
        }

        fn main(&self) -> String {
            crate::lean::git::ok(&self.project, &["rev-parse", "main"]).unwrap()
        }

        fn read(&self, file: &str) -> String {
            std::fs::read_to_string(self.project.join(file)).unwrap()
        }
    }

    #[test]
    fn the_orchestrator_resolves_a_conflict_and_finishes_the_merge_itself() {
        let fixture = MergeFixture::new(true);
        let before = fixture.main();

        let conflicts = fixture.merge();
        assert_eq!(conflicts["status"], "conflicts");
        assert_eq!(conflicts["files"], json!(["file.txt"]));
        assert_eq!(fixture.main(), before);
        assert_eq!(fixture.read("file.txt"), "main edit\n");
        assert!(
            fixture.recorded().is_empty(),
            "an open conflict is not a result for the user yet"
        );

        let checkout = PathBuf::from(conflicts["checkout"].as_str().unwrap());
        assert!(!checkout.starts_with(&fixture.project));
        std::fs::write(checkout.join("file.txt"), "both edits\n").unwrap();
        git(&checkout, &["add", "file.txt"]);
        let result = fixture.merge();
        assert_eq!(result["status"], "succeeded", "{result}");
        assert_eq!(fixture.read("file.txt"), "both edits\n");
        assert_eq!(fixture.recorded(), [result]);
        assert!(!checkout.exists());
    }

    #[test]
    fn local_changes_do_not_stop_the_merge_and_survive_it() {
        let fixture = MergeFixture::new(false);
        std::fs::write(fixture.project.join("notes.txt"), "unsaved work\n").unwrap();
        std::fs::write(fixture.project.join("draft.txt"), "untracked\n").unwrap();

        let result = fixture.merge();
        assert_eq!(result["status"], "succeeded", "{result}");
        assert_eq!(fixture.read("file.txt"), "session edit\n");
        assert_eq!(fixture.read("notes.txt"), "unsaved work\n");
        assert_eq!(fixture.read("draft.txt"), "untracked\n");
        assert_eq!(
            crate::lean::git::ok(&fixture.project, &["show", "HEAD:notes.txt"]).unwrap(),
            "notes"
        );
    }

    #[test]
    fn an_unfinished_plan_is_not_merged() {
        let fixture = MergeFixture::new(false);
        let before = fixture.main();
        fixture
            .core
            .store
            .add_plan(
                &fixture.conversation,
                &[json!({"id":"t1","title":"Open","goal":"g","kind":"analysis","change_kind":"none"})],
            )
            .unwrap();

        let result = fixture.merge();
        assert_eq!(result["status"], "failed");
        assert!(
            result["details"].as_str().unwrap().contains("t1"),
            "{result}"
        );
        assert_eq!(fixture.main(), before);
    }

    #[test]
    fn orchestrator_merge_tool_merges_conventional_session_branch_and_rejects_main() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path().join("project");
        let state = directory.path().join("state");
        std::fs::create_dir_all(&project).unwrap();
        git(&project, &["init", "--initial-branch=main"]);
        git(&project, &["config", "user.name", "Test User"]);
        git(&project, &["config", "user.email", "test@example.test"]);
        std::fs::write(project.join("base.txt"), "base\n").unwrap();
        git(&project, &["add", "base.txt"]);
        git(&project, &["commit", "-m", "base"]);

        let config = Config::from_toml(include_str!("../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&state, config).unwrap();
        let conversation = core.start(&project).unwrap();
        core.store
            .set_session_branch_name(&conversation.id, "feat/dedicated-branch")
            .unwrap();
        let worktree = core.session_worktree(&conversation.id, &project).unwrap();
        std::fs::write(worktree.join("feature.txt"), "dedicated\n").unwrap();
        git(&worktree, &["add", "feature.txt"]);
        git(&worktree, &["commit", "-m", "feat: add feature"]);

        core.store
            .append_event(
                &conversation.id,
                None,
                None,
                "session_completed",
                &json!({"cleanup_complete":true,"branch":"feat/dedicated-branch"}),
            )
            .unwrap();
        let turn = core
            .store
            .start_turn(&conversation.id, ORCHESTRATOR, "codex", 1, None)
            .unwrap();

        let result = core
            .agent_tool(
                &conversation.id,
                ORCHESTRATOR,
                &turn.id,
                "merge_session_with_main",
                &json!({}),
            )
            .unwrap();
        assert_eq!(result["status"], "succeeded");
        assert_eq!(
            String::from_utf8_lossy(
                &Command::new("git")
                    .arg("-C")
                    .arg(&project)
                    .args(["show", "HEAD:feature.txt"])
                    .output()
                    .unwrap()
                    .stdout
            ),
            "dedicated\n"
        );

        let rejected = core.start(&project).unwrap();
        core.store
            .append_event(
                &rejected.id,
                None,
                None,
                "session_completed",
                &json!({"cleanup_complete":true,"branch":"main"}),
            )
            .unwrap();
        let rejected_turn = core
            .store
            .start_turn(&rejected.id, ORCHESTRATOR, "codex", 1, None)
            .unwrap();
        let refused = core
            .agent_tool(
                &rejected.id,
                ORCHESTRATOR,
                &rejected_turn.id,
                "merge_session_with_main",
                &json!({}),
            )
            .unwrap();
        assert_eq!(refused["status"], "failed");
        assert!(
            refused["details"]
                .as_str()
                .unwrap()
                .contains("refusing to merge")
        );
    }
}
