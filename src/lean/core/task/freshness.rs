use crate::lean::core::worktree::paths::worktree_path;
use crate::lean::*;

impl Core {
    pub(in crate::lean) fn freshness_for_task(
        &self,
        conversation: &str,
        plan_id: &str,
        task: &Task,
    ) -> Result<String> {
        let conv = self.store.conversation(conversation)?;
        let project = PathBuf::from(conv.project);
        let head = git::head(&project).unwrap_or_default();
        let fingerprint = git::recovery_fingerprint(&project, &[".".into()])?;
        let mut data = freshness_seed(conversation, plan_id, task, &head, &fingerprint);
        self.append_run_revision(conversation, plan_id, &mut data)?;
        Ok(crate::hash(data.as_bytes()))
    }

    fn append_run_revision(
        &self,
        _conversation: &str,
        plan_id: &str,
        data: &mut String,
    ) -> Result<()> {
        data.push_str(&self.store.plan_revision(plan_id)?.to_string());
        if let Some(id) = self.store.plan_scope_id(plan_id)? {
            data.push_str(&id);
        }
        Ok(())
    }

    pub fn task_unscoped(&self, plan: &str, id: &str) -> Result<Task> {
        self.store
            .task_in_plan_by_id(plan, id)?
            .ok_or_else(|| crate::Error::Invalid(format!("no task {id} in plan {plan}")))
    }

    /// One task of a plan, by the id the orchestrator gave it or its UUID.
    /// Populates freshness_token when the plan belongs to a conversation.
    pub fn task(&self, plan: &str, id: &str) -> Result<Task> {
        let mut task = self.task_unscoped(plan, id)?;
        if let Ok(conv) = self.store.plan_conversation(plan) {
            task.freshness_token = self.freshness_for_task(&conv, plan, &task).ok();
        }
        task.checks = self
            .store
            .checks(&task.id, task.round)
            .ok()
            .map(serde_json::Value::from);
        Ok(task)
    }

    /// Read-only inspector data needs no filesystem or Git freshness work.
    pub fn task_checks(&self, plan: &str, id: &str) -> Result<Task> {
        let mut task = self.task_unscoped(plan, id)?;
        task.checks = Some(serde_json::to_value(
            self.store.checks(&task.id, task.round)?,
        )?);
        Ok(task)
    }

    /// Where a writer's change can be read: its worktree while it works (the
    /// working tree against its base), else the project's repository between
    /// its base and result commits.
    pub(in crate::lean) fn change(
        &self,
        conversation: &str,
        task: &Task,
    ) -> Result<(PathBuf, String, Option<String>)> {
        let id = task.spec["id"].as_str().unwrap_or_default();
        let base = task.base.clone().ok_or_else(|| {
            crate::Error::Invalid(format!(
                "task {id} has no change: it does not write files or has not started"
            ))
        })?;
        let reviewed_result = task.result.as_deref().filter(|result| {
            task.status == status::NEEDS_USER
                && task.verdict.as_ref().is_some_and(|verdict| {
                    verdict["approved"] == true
                        && verdict["result"].as_str() == Some(*result)
                        && verdict["round"] == task.round
                })
        });
        if let Some(result) = reviewed_result {
            let project = PathBuf::from(self.store.conversation(conversation)?.project);
            return Ok((project, base, Some(result.to_owned())));
        }
        let worktree = worktree_path(&self.state, task)?;
        if worktree.exists() {
            return Ok((worktree, base, None));
        }
        let result = task.result.clone().ok_or_else(|| {
            crate::Error::Invalid(format!("task {id} has no committed change yet"))
        })?;
        let project = PathBuf::from(self.store.conversation(conversation)?.project);
        Ok((project, base, Some(result)))
    }

    /// A writer's change as files with per-file counts and numbered lines.
    pub fn diff(&self, conversation: &str, plan: &str, id: &str) -> Result<serde_json::Value> {
        let config = self.config_snapshot();
        let task = self.task_unscoped(plan, id)?;
        let (dir, base, result) = self.change(conversation, &task)?;
        let patch = git::patch(&dir, &base, result.as_deref())?;
        let changed_files = result
            .as_deref()
            .map(|result| git::changed_files(&dir, &base, result))
            .transpose()?
            .unwrap_or_default();
        let comment_revision = comment_revision(plan, &task, &base, result.as_deref(), &patch)?;
        let (patch, truncated) = truncate_patch(patch);
        let revision_token = diff_revision_token(conversation, plan, id, &base, result.as_deref());
        let reviewer = reviewer_profile(&config, &task.spec);
        Ok(json!({
            "task": id,
            "plan": plan,
            "round": task.round,
            "comment_revision": comment_revision,
            "base": base,
            "head": result,
            "files": diff::parse(&patch),
            "changed_files": changed_files,
            "truncated": truncated,
            "revision_token": revision_token,
            "reviewer": reviewer,
        }))
    }
    pub(in crate::lean) fn current_diff_comment_revision(
        &self,
        conversation: &str,
        task: &Task,
    ) -> Result<String> {
        let (directory, base, result) = self.change(conversation, task)?;
        let patch = git::patch(&directory, &base, result.as_deref())?;
        comment_revision(&task.plan_id, task, &base, result.as_deref(), &patch)
    }
}

fn comment_revision(
    plan: &str,
    task: &Task,
    base: &str,
    head: Option<&str>,
    patch: &str,
) -> Result<String> {
    Ok(crate::hash(serde_json::to_vec(&(
        plan,
        &task.id,
        task.round,
        base,
        head,
        crate::hash(patch.as_bytes()),
    ))?))
}

fn freshness_seed(
    conversation: &str,
    plan_id: &str,
    task: &Task,
    head: &str,
    fingerprint: &str,
) -> String {
    let mut data = String::new();
    data.push_str(conversation);
    data.push('\0');
    data.push_str(plan_id);
    data.push('\0');
    data.push_str(&task.id);
    data.push('\0');
    data.push_str(&task.input_generation.to_string());
    data.push_str(&task.round.to_string());
    data.push('\0');
    data.push_str(&task.status);
    data.push('\0');
    data.push_str(task.base.as_deref().unwrap_or(""));
    data.push('\0');
    data.push_str(task.result.as_deref().unwrap_or(""));
    data.push('\0');
    if let Some(feedback) = task.feedback.as_ref() {
        data.push_str(&feedback["manual_snapshot"].to_string());
    }
    data.push('\0');
    if let Some(verdict) = task.verdict.as_ref() {
        data.push_str(&verdict["approved"].to_string());
        data.push_str(&verdict["round"].to_string());
        data.push_str(verdict["result"].as_str().unwrap_or_default());
    }
    data.push('\0');
    data.push_str(head);
    data.push('\0');
    data.push_str(fingerprint);
    data.push_str(&task.input_generation.to_string());
    data
}

fn truncate_patch(mut patch: String) -> (String, bool) {
    if patch.len() <= DIFF_LIMIT {
        return (patch, false);
    }
    let mut end = DIFF_LIMIT;
    while !patch.is_char_boundary(end) {
        end -= 1;
    }
    patch.truncate(end);
    (patch, true)
}

fn reviewer_profile(config: &Config, value: &serde_json::Value) -> Option<serde_json::Value> {
    let spec = serde_json::from_value::<TaskContract>(value.clone()).ok()?;
    let profile = config.resolve(spec.kind, RoleKind::Reviewer).ok()?;
    Some(json!({
        "provider": profile.provider,
        "model": profile.model,
        "effort": profile.effort,
    }))
}
