use crate::lean::core::orchestration::comment_helpers::{comment_label, is_plan_target};
use crate::lean::prompts;
use crate::lean::*;

impl Core {
    pub fn comment_at(
        self: &Arc<Self>,
        conversation: &str,
        plan_id: Option<&str>,
        target: &str,
        text: &str,
        round: Option<u32>,
        run: Option<&str>,
    ) -> Result<Comment> {
        self.comment_at_with_operation(conversation, None, plan_id, target, text, round, run)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn comment_at_with_operation(
        self: &Arc<Self>,
        conversation: &str,
        operation_id: Option<&str>,
        plan_id: Option<&str>,
        target: &str,
        text: &str,
        round: Option<u32>,
        run: Option<&str>,
    ) -> Result<Comment> {
        self.comment_at_with_diff_revision(
            conversation,
            operation_id,
            plan_id,
            target,
            text,
            round,
            run,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::lean) fn comment_at_with_diff_revision(
        self: &Arc<Self>,
        conversation: &str,
        operation_id: Option<&str>,
        plan_id: Option<&str>,
        target: &str,
        text: &str,
        round: Option<u32>,
        run: Option<&str>,
        diff_revision: Option<&str>,
    ) -> Result<Comment> {
        self.store.conversation(conversation)?;
        let text = text.trim();
        require(!text.is_empty(), "the comment is empty")?;
        require(!target.trim().is_empty(), "the comment has no element")?;
        if let Some(plan) = plan_id {
            require(
                self.store
                    .plan_belongs_to_conversation(conversation, plan)?,
                "comment plan is outside the conversation",
            )?;
        }
        let (plan, resolved_plan_id) = self.comment_plan(conversation, plan_id)?;
        let diff_author = diff_author(&plan, target)?;
        require(
            diff_revision.is_none_or(|revision| {
                diff_author.is_some()
                    && revision.len() == 64
                    && revision.bytes().all(|byte| byte.is_ascii_hexdigit())
            }),
            "invalid diff comment revision",
        )?;
        let round = round.or_else(|| diff_author.map(|task| task.round));
        let historical = if let Some(task) = diff_author {
            let inactive_plan = self
                .store
                .accepted_plan(conversation)?
                .is_some_and(|active| active != task.plan_id);
            if round != Some(task.round)
                || matches!(task.status.as_str(), "superseded" | "stale")
                || inactive_plan
            {
                true
            } else if let Some(revision) = diff_revision {
                !self
                    .current_diff_comment_revision(conversation, task)
                    .is_ok_and(|current| current == revision)
            } else if let Some(run) = run {
                self.store
                    .last_turn(conversation, &format!("worker:{}", task.id))?
                    .is_none_or(|current| current.id != run)
            } else {
                false
            }
        } else {
            false
        };
        let mut label = contextual_comment_label(target, &plan, round, run);
        if historical {
            label.push_str(" · historical diff");
        }
        let operation_id = operation_id.map(str::to_owned).unwrap_or_else(crate::id);
        let comment = self.persist_comment(
            conversation,
            &operation_id,
            CommentDraft {
                target,
                text,
                label,
                plan_id: resolved_plan_id,
                anchor: store::CommentAnchor {
                    round,
                    run,
                    diff_revision,
                },
            },
            diff_author.is_none(),
        )?;
        if let Some(task) =
            diff_author.filter(|_| !historical && !comment.label.ends_with(" · historical diff"))
        {
            let recipient = format!("worker:{}", task.id);
            let message = store::AgentMessage {
                conversation: conversation.into(),
                plan: Some(task.plan_id.clone()),
                recipient,
                operation_id,
                expected_round: round,
                expected_run: run.map(str::to_owned),
                delivery: Default::default(),
                text: format!(
                    prompts::template!(COMMENT_AT_WITH_OPERATION),
                    comment.id,
                    target,
                    task.round,
                    crate::lean::prompt_context::untrusted("User comment", &comment.text)
                ),
            };
            self.send_to_agent(&message)?;
        }
        Ok(comment)
    }

    fn comment_plan(
        &self,
        conversation: &str,
        plan_id: Option<&str>,
    ) -> Result<(Vec<Task>, Option<String>)> {
        let plan = match plan_id {
            Some(id) => self.store.plan(id)?,
            None => self.store.latest_plan(conversation)?,
        };
        let resolved_id = plan_id
            .map(str::to_owned)
            .or_else(|| plan.first().map(|task| task.plan_id.clone()));
        Ok((plan, resolved_id))
    }

    fn persist_comment(
        self: &Arc<Self>,
        conversation: &str,
        operation_id: &str,
        draft: CommentDraft<'_>,
        notify_orchestrator: bool,
    ) -> Result<Comment> {
        let new = Comment {
            id: 0,
            plan_id: draft.plan_id,
            target: draft.target.into(),
            label: draft.label.clone(),
            text: draft.text.into(),
            status: "open".into(),
            message: 0,
        };
        if is_plan_target(draft.target) {
            return self.store.add_draft_comment(conversation, &new);
        }
        let comment = self.store.add_anchored_comment(
            conversation,
            operation_id,
            &new,
            draft.anchor,
            |id| format!("{COMMENT_PREFIX}{id} on {}] {}", draft.label, draft.text),
        )?;
        if notify_orchestrator {
            self.wake(conversation);
        }
        Ok(comment)
    }

    /// Sends the draft comments together to the role responsible for the plan.
    pub fn review_comments(self: &Arc<Self>, conversation: &str, plan_id: &str) -> Result<usize> {
        self.store.conversation(conversation)?;
        let sent = self.store.send_draft_comments(conversation, plan_id)?;
        self.wake(conversation);
        Ok(sent.len())
    }

    /// Paginated read of all stored plans for a conversation.
    pub fn plans(&self, conversation: &str, offset: usize, limit: usize) -> Result<PlansPage> {
        self.store.plans_page(conversation, offset, limit)
    }

    /// Read detailed history of a single plan.
    pub fn plan_history(&self, conversation: &str, plan_id: &str) -> Result<PlanHistory> {
        self.store.plan_history(conversation, plan_id)
    }

    /// Resolves, reopens or deletes a comment; only the user does this.
    pub fn set_comment(
        self: &Arc<Self>,
        conversation: &str,
        id: u64,
        status: &str,
    ) -> Result<Comment> {
        require(
            matches!(status, "open" | "resolved" | "deleted"),
            "a comment is open, resolved or deleted",
        )?;
        let comment = self.store.set_comment_status(conversation, id, status)?;
        if status == "open" {
            self.wake(conversation);
        }
        Ok(comment)
    }

    /// Pauses starting new work; running turns can finish and drafts remain intact.
    /// Continuing starts the work the pause held back, such as the work a
    /// daemon restart left paused, with the current configuration.
    pub fn pause(self: &Arc<Self>, conversation: &str, paused: bool) -> Result<()> {
        self.store.conversation(conversation)?;
        self.store.set_paused(conversation, paused)?;
        if !paused {
            self.resume_held_work(conversation)?;
        }
        Ok(())
    }

    /// Cancels only orchestration; task workers keep their own cancellation flags.
    pub fn restart_orchestrator(self: &Arc<Self>, conversation: &str) -> Result<()> {
        self.store.conversation(conversation)?;
        let running = self.activity.running.lock().expect("running mutex");
        self.store.add_message(
            conversation,
            RUNTIME,
            prompts::ORCHESTRATOR_RESTART_GUIDANCE,
        )?;
        if let Some(cancel) = running.get(conversation) {
            cancel.store(true, Ordering::SeqCst);
        }
        for role in ORCHESTRATION_ROLES {
            self.native.retire_role(conversation, role)?;
        }
        drop(running);
        self.wake(conversation);
        Ok(())
    }

    pub fn cancel(&self, conversation: &str) {
        let recorded = {
            let _plans = self.activity.plans.lock().expect("plans mutex");
            let retired = self.retire_unfinished_audit(conversation);
            self.store
                .record_explicit_cancellation(conversation)
                .and(retired)
        };
        if let Err(error) = recorded {
            self.notice(
                conversation,
                &format!("could not persist cancellation: {error}"),
            );
        }
        self.cancel_for_shutdown(conversation);
    }

    pub(in crate::lean) fn cancel_for_shutdown(&self, conversation: &str) {
        if self
            .activity
            .finishing
            .lock()
            .expect("session finish mutex")
            .contains(conversation)
            && let Err(error) = self.store.set_paused(conversation, true)
        {
            self.notice(
                conversation,
                &format!("could not stop session cleanup: {error}"),
            );
        }
        for (owner, flag) in self
            .activity
            .task_cancels
            .lock()
            .expect("task cancellations")
            .values()
        {
            if owner == conversation {
                flag.store(true, Ordering::SeqCst);
            }
        }
        for operation in self
            .activity
            .operations
            .lock()
            .expect("operation leases")
            .values()
        {
            if operation.conversation == conversation {
                operation.cancel.store(true, Ordering::SeqCst);
            }
        }
        for flags in [
            &self.activity.plans,
            &self.activity.running,
            &self.activity.reviews,
            &self.revisions.jobs,
            &self.activity.agent_reviews,
        ] {
            if let Some(flag) = flags.lock().expect("flags mutex").get(conversation) {
                flag.store(true, Ordering::SeqCst);
            }
        }
        if let Err(error) = crate::lean::daemon::activation::cancel_conversation(self, conversation)
        {
            self.notice(
                conversation,
                &format!("could not cancel pending runtime activation: {error}"),
            );
        }
    }

    pub fn is_idle(&self, conversation: &str) -> bool {
        // A plan hands its report to the orchestrator while holding plans.
        // Read those two slots in the same order to observe that handoff atomically.
        let plans = self.activity.plans.lock().expect("plans mutex");
        self.is_idle_with_plans(conversation, &plans)
    }

    /// Delete only while no in-memory worker is active, excluding a concurrent wake.
    pub fn delete_session(&self, conversation: &str) -> Result<()> {
        // Keep the established plan-to-running lock order used by idle checks.
        let plans = self.activity.plans.lock().expect("plans mutex");
        let _lifecycle = self
            .locks
            .session_lifecycle
            .lock()
            .expect("session lifecycle mutex");
        require(
            self.is_idle_with_plans(conversation, &plans),
            "stop this session's work before deleting it",
        )?;
        self.store.delete_session(conversation)
    }

    pub(in crate::lean::core) fn is_idle_with_plans(
        &self,
        conversation: &str,
        plans: &HashMap<String, Arc<AtomicBool>>,
    ) -> bool {
        let running = self.activity.running.lock().expect("running mutex");
        !self
            .activity
            .finishing
            .lock()
            .expect("session finish mutex")
            .contains(conversation)
            && !self
                .activity
                .operations
                .lock()
                .expect("operation leases")
                .values()
                .any(|operation| operation.conversation == conversation)
            && !self.activity.agent_review_running(conversation)
            && !self
                .revisions
                .jobs
                .lock()
                .expect("revision jobs mutex")
                .contains_key(conversation)
            && !plans.contains_key(conversation)
            && !running.contains_key(conversation)
            && !self.activity.review_running(conversation)
    }

    /// Whether any conversation has an agent or a plan running.
    pub fn busy(&self) -> bool {
        !self
            .activity
            .finishing
            .lock()
            .expect("session finish mutex")
            .is_empty()
            || !self
                .activity
                .operations
                .lock()
                .expect("operation leases")
                .is_empty()
            || !self
                .runtime_activation_cancels
                .lock()
                .expect("activation cancellations")
                .is_empty()
            || !self
                .activity
                .agent_reviews
                .lock()
                .expect("agent reviews mutex")
                .is_empty()
            || !self
                .revisions
                .jobs
                .lock()
                .expect("revision jobs mutex")
                .is_empty()
            || !self
                .activity
                .running
                .lock()
                .expect("running mutex")
                .is_empty()
            || !self.activity.plans.lock().expect("plans mutex").is_empty()
            || !self
                .activity
                .reviews
                .lock()
                .expect("reviews mutex")
                .is_empty()
    }

    pub fn task_freshness_token(
        &self,
        conversation: &str,
        plan_id: &str,
        task_id: &str,
    ) -> Result<String> {
        let task = self.task_unscoped(plan_id, task_id)?;
        self.freshness_for_task(conversation, plan_id, &task)
    }
}

fn diff_author<'a>(plan: &'a [Task], target: &str) -> Result<Option<&'a Task>> {
    let Some(rest) = target.strip_prefix("diff:") else {
        return Ok(None);
    };
    let Some((task_ref, location)) = rest.split_once(':') else {
        return Err(Error::Invalid("diff comment has no file location".into()));
    };
    require(
        !location.trim().is_empty(),
        "diff comment has no file location",
    )?;
    plan.iter()
        .find(|task| task.id == task_ref || task.spec["id"].as_str() == Some(task_ref))
        .map(Some)
        .ok_or_else(|| Error::Invalid(format!("diff comment task {task_ref} is unavailable")))
}

fn contextual_comment_label(
    target: &str,
    plan: &[Task],
    round: Option<u32>,
    run: Option<&str>,
) -> String {
    let mut label = comment_label(target, plan);
    if let Some(round) = round {
        label.push_str(&format!(" · round {round}"));
    }
    if let Some(run) = run {
        label.push_str(&format!(" · run {run}"));
    }
    label
}

struct CommentDraft<'a> {
    target: &'a str,
    text: &'a str,
    label: String,
    plan_id: Option<String>,
    anchor: store::CommentAnchor<'a>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::core::worktree::paths::worktree_path;

    #[test]
    fn changing_the_patch_in_the_same_round_preserves_the_original_diff_comment_in_history() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path();
        let git = |args: &[&str]| {
            let output = git::git(project, args).unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
        };
        git(&["init", "-q", "-b", "main"]);
        std::fs::write(project.join("example.txt"), "base\n").unwrap();
        git(&["add", "example.txt"]);
        git(&[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@localhost",
            "commit",
            "-qm",
            "base",
        ]);
        let state = project.join("state");
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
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
                    "id": "change", "title": "Change file", "goal": "Change the example",
                    "kind": "implementation", "change_kind": "code",
                    "acceptance_criteria": [{"id":"C1","text":"Example is updated"}],
                })],
            )
            .unwrap()
            .remove(0);
        task.base = Some(git::head(project).unwrap());
        core.store.update_task(&task).unwrap();
        let checkout = worktree_path(&state, &task).unwrap();
        git(&[
            "worktree",
            "add",
            "--detach",
            checkout.to_str().unwrap(),
            "HEAD",
        ]);
        std::fs::write(checkout.join("example.txt"), "first version\n").unwrap();
        let diff = core.diff(&conversation, &task.plan_id, "change").unwrap();
        let revision = diff["comment_revision"].as_str().unwrap();
        std::fs::write(checkout.join("example.txt"), "second version\n").unwrap();
        let latest = core.diff(&conversation, &task.plan_id, "change").unwrap();
        assert_eq!(diff["round"], latest["round"]);
        assert_ne!(diff["comment_revision"], latest["comment_revision"]);

        let comment = core
            .comment_at_with_diff_revision(
                &conversation,
                None,
                Some(&task.plan_id),
                "diff:change:example.txt:1",
                "Keep the original wording",
                Some(task.round),
                None,
                Some(revision),
            )
            .unwrap();
        assert!(comment.label.ends_with(" · historical diff"));
        assert_eq!(core.unanswered(&conversation).unwrap(), None);
        assert!(
            core.store
                .pending_mail(&conversation, &format!("worker:{}", task.id))
                .unwrap()
                .is_empty()
        );
        assert!(
            core.store
                .events_since(&conversation, 0, 1000)
                .unwrap()
                .iter()
                .any(|event| {
                    event.kind == "comment"
                        && event.payload["id"] == comment.id
                        && event.payload["round"] == task.round
                        && event.payload["diff_revision"] == revision
                })
        );
    }
}
