use super::WriterIntegration;
use crate::lean::core::task::feedback_helpers::{land, land_applied};
use crate::lean::core::worktree::paths::worktree_branch;
use crate::lean::*;
use serde_json::Value;

pub(super) struct Landing {
    pub(super) status: &'static str,
    pub(super) text: String,
}

impl WriterIntegration<'_> {
    pub(super) fn publish_landing(
        &mut self,
        outcome: &git::Integration,
        files: &[String],
        target: &Path,
    ) -> Result<Landing> {
        let landing = record_outcome(self.core, self.task, outcome, files)?;
        if let git::Integration::Committed(commit) = outcome {
            let message = git::ok(target, &["log", "-1", "--format=%B", commit])?;
            self.task.feedback.as_mut().expect("landing feedback")["integration"]["commit_message"] =
                json!(tasks::bound(&message, tasks::DETAIL_LIMIT));
        }
        self.append_event(&landing);
        Ok(landing)
    }

    fn append_event(&self, landing: &Landing) {
        let store = &self.core.store;
        if landing.status == status::APPROVED
            && store
                .landing_reported(self.conversation, self.task, &self.spec.id)
                .unwrap_or(false)
        {
            return;
        }
        let _ = store.append_event(
            self.conversation,
            None,
            Some(&self.task.plan_id),
            "integration",
            &integration_payload(self.task, self.spec, landing),
        );
    }
}

fn record_outcome(
    core: &Core,
    task: &mut Task,
    outcome: &git::Integration,
    files: &[String],
) -> Result<Landing> {
    let mut approve = |commit| {
        Ok(Landing {
            status: status::APPROVED,
            text: land_applied(task, "run", commit, files, None),
        })
    };
    let (kind, reason, paths) = match outcome {
        git::Integration::Committed(commit) => return approve(Some(commit.as_str())),
        git::Integration::Applied => return approve(None),
        git::Integration::Conflict(paths) => (
            Outcome::Conflict,
            "conflicts with the current branch",
            paths,
        ),
        git::Integration::UserEdits(paths) => {
            (Outcome::UserEdits, "you have uncommitted edits", paths)
        }
    };
    let branch = worktree_branch(&core.state, task)?;
    let text = format!(
        "{reason} in {}; the change is on branch {branch}",
        paths.join(", ")
    );
    land(task, kind, "run", &text, None, Some(&branch), paths);
    Ok(Landing {
        status: status::NEEDS_USER,
        text,
    })
}

fn integration_payload(task: &Task, spec: &TaskContract, landing: &Landing) -> Value {
    json!({
        "id": spec.id,
        "title": spec.title,
        "status": landing.status,
        "result": task.result,
        "detail": tasks::bound(&landing.text, tasks::DETAIL_LIMIT),
        "commit_message": task.feedback.as_ref().map(|feedback| &feedback["integration"]["commit_message"])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn core() -> (crate::test_resources::TestDir, Arc<Core>) {
        let project = crate::test_resources::tempdir();
        let state = project.path().join(".antislop");
        let core = Core::open_example(&state);
        (project, core)
    }

    fn task() -> Task {
        serde_json::from_value(json!({
            "id": "writer",
            "plan_id": "plan",
            "spec": {},
            "status": "running",
            "round": 2,
            "report": null,
            "verdict": null,
            "base": null,
            "result": null
        }))
        .unwrap()
    }

    #[test]
    fn committed_landing_records_commit_and_approves_task() {
        let (_project, core) = core();
        let mut task = task();
        let landing = record_outcome(
            &core,
            &mut task,
            &git::Integration::Committed("abc123".to_owned()),
            &["src/lib.rs".to_owned()],
        )
        .unwrap();

        assert_eq!(landing.status, status::APPROVED);
        assert_eq!(landing.text, "committed as abc123");
        assert_eq!(
            task.feedback.as_ref().unwrap()["integration"]["outcome"],
            "committed"
        );
        assert_eq!(
            task.feedback.as_ref().unwrap()["integration"]["commit"],
            "abc123"
        );
    }

    #[test]
    fn applied_landing_records_uncommitted_result_and_approves_task() {
        let (_project, core) = core();
        let mut task = task();
        let landing = record_outcome(&core, &mut task, &git::Integration::Applied, &[]).unwrap();

        assert_eq!(landing.status, status::APPROVED);
        assert_eq!(landing.text, "applied to the working tree, not committed");
        assert_eq!(
            task.feedback.as_ref().unwrap()["integration"]["outcome"],
            "applied"
        );
        assert!(task.feedback.as_ref().unwrap()["integration"]["commit"].is_null());
    }
}
