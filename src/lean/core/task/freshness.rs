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
        self.attach_obligations(&mut task)?;
        Ok(task)
    }

    /// Read-only inspector data needs no filesystem or Git freshness work.
    pub fn task_checks(&self, plan: &str, id: &str) -> Result<Task> {
        let mut task = self.task_unscoped(plan, id)?;
        task.checks = Some(serde_json::to_value(
            self.store.checks(&task.id, task.round)?,
        )?);
        self.attach_obligations(&mut task)?;
        Ok(task)
    }

    /// The selection the active project `Config` would pin for `spec`.
    pub(in crate::lean) fn review_risk_candidate(
        &self,
        spec: &crate::lean::tasks::TaskContract,
    ) -> Result<Vec<crate::lean::store::ReviewRiskSelection>> {
        Ok(
            crate::lean::risks::try_effective_for_task(&self.config_snapshot(), spec)?
                .into_iter()
                .map(Into::into)
                .collect(),
        )
    }

    /// Pin the reviewer's risk selection for `task`'s current input
    /// generation from the active project `Config`, or return the
    /// selection already pinned for that generation. First insertion
    /// wins; legacy-reviewed generations pin their shipped defaults.
    /// The pin is durable before any reviewer launch.
    pub(in crate::lean) fn pin_review_risks(
        &self,
        task: &Task,
        spec: &crate::lean::tasks::TaskContract,
    ) -> Result<Vec<(String, String)>> {
        let candidate = self.review_risk_candidate(spec)?;
        Ok(self
            .store
            .get_or_pin_review_risks(
                &task.id,
                task.input_generation,
                task.input_generation,
                &candidate,
            )?
            .into_iter()
            .map(Into::into)
            .collect())
    }

    /// Attach the generation-scoped obligation projection for the task's
    /// current input generation. Genuinely unreviewed tasks preview the
    /// effective selection from the active project `Config`; pinned and
    /// legacy generations use their retained/default selection. A missing
    /// required pin or corrupt metadata is an error. Specs that do not
    /// parse as a contract carry no projection, preserving read access
    /// for minimal fixtures.
    fn attach_obligations(&self, task: &mut Task) -> Result<()> {
        let Ok(contract) =
            serde_json::from_value::<crate::lean::tasks::TaskContract>(task.spec.clone())
        else {
            return Ok(());
        };
        task.obligations = Some(self.store.obligation_projection_with_preview(
            &task.id,
            task.input_generation,
            &contract,
            || crate::lean::risks::try_effective_for_task(&self.config_snapshot(), &contract),
        )?);
        Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::store::{ReviewRiskSelection, ReviewTurnRequest};

    fn spec(id: &str) -> serde_json::Value {
        json!({
            "id": id, "title": id, "acceptance_criteria": [{"id": "C1", "text": "verified"}],
            "goal": format!("Inspect {id}"), "change_kind": "none", "kind": "analysis"
        })
    }

    fn obligation_ids(task: &Task) -> Vec<String> {
        task.obligations
            .as_ref()
            .and_then(|value| value.as_array())
            .map(|entries| {
                entries
                    .iter()
                    .map(|entry| entry["id"].as_str().unwrap_or_default().to_owned())
                    .collect()
            })
            .unwrap_or_default()
    }

    #[test]
    fn current_projection_uses_pinned_selection_and_effective_preview() {
        let dir = tempfile::tempdir().unwrap();
        // The unreviewed preview uses the active project catalog.
        let config = crate::config::Config::from_toml(&format!(
            "{}\n[[review_risks.analysis]]\nid = \"R999\"\nproblem = \"Config B risk\"\ndetect = \"Config B check\"\n",
            include_str!("../../../../examples/antislop.toml")
        ))
        .unwrap();
        let core = Core::open(&dir.path().join("state"), config).unwrap();
        let conversation = core
            .store
            .create_conversation(dir.path().to_str().unwrap())
            .unwrap()
            .id;
        let plan = core
            .store
            .add_plan(&conversation, &[spec("proj"), spec("empty")])
            .unwrap();
        let (proj, empty) = (&plan[0], &plan[1]);

        // Genuinely unreviewed: the effective project selection, R999.
        let preview = core.task_checks(&plan[0].plan_id, "proj").unwrap();
        assert!(obligation_ids(&preview).contains(&"R999".to_owned()));
        let contract: crate::lean::tasks::TaskContract =
            serde_json::from_value(preview.spec.clone()).unwrap();
        assert_eq!(
            obligation_ids(&preview),
            crate::lean::tasks::review_obligations(
                &contract,
                &crate::lean::risks::effective_for_task(&core.config_snapshot(), &contract)
            )
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>()
        );
        assert_eq!(
            obligation_ids(&core.task(&plan[0].plan_id, "proj").unwrap()),
            obligation_ids(&preview)
        );
        let round = core
            .store
            .task_round_with_config(&proj.id, proj.round, true, Some(&core.config_snapshot()))
            .unwrap();
        assert_eq!(round["obligations"], *preview.obligations.as_ref().unwrap());

        // Pinned custom/edited risks replace the defaults exactly.
        let pinned = vec![
            ReviewRiskSelection::new("R900", "Custom edited risk. How to check: inspect"),
            ReviewRiskSelection::new("R901", "Pinned risk. How to check: read"),
        ];
        core.store
            .get_or_pin_review_risks(&proj.id, 0, 0, &pinned)
            .unwrap();
        let shown = core.task_checks(&plan[0].plan_id, "proj").unwrap();
        assert_eq!(
            obligation_ids(&shown),
            ["goal", "C1", "R900", "R901", "H011"]
        );
        let entries = shown.obligations.as_ref().unwrap().as_array().unwrap();
        assert_eq!(
            entries[2]["text"],
            "Custom edited risk. How to check: inspect"
        );
        assert_eq!(entries[3]["text"], "Pinned risk. How to check: read");
        let round = core
            .store
            .task_round_with_config(&proj.id, proj.round, true, Some(&core.config_snapshot()))
            .unwrap();
        assert_eq!(round["obligations"], *shown.obligations.as_ref().unwrap());

        // Explicit empty pin composes only goal and criteria.
        core.store
            .get_or_pin_review_risks(&empty.id, 0, 0, &[])
            .unwrap();
        assert_eq!(
            obligation_ids(&core.task_checks(&plan[0].plan_id, "empty").unwrap()),
            ["goal", "C1", "H011"]
        );

        // A missing required pin (marker survives, payload deleted)
        // surfaces an error instead of rebuilding from defaults or Config B.
        core.store
            .db()
            .execute(
                "DELETE FROM task_review_risks WHERE task_id=?1 AND generation=0",
                [&proj.id],
            )
            .unwrap();
        assert!(core.task_checks(&plan[0].plan_id, "proj").is_err());
        assert!(core.task(&plan[0].plan_id, "proj").is_err());
    }

    #[test]
    fn marked_generation_with_missing_pin_rejects_turn_registration_and_results() {
        let dir = tempfile::tempdir().unwrap();
        let config =
            crate::config::Config::from_toml(include_str!("../../../../examples/antislop.toml"))
                .unwrap();
        let core = Core::open(&dir.path().join("state"), config).unwrap();
        let conversation = core
            .store
            .create_conversation(dir.path().to_str().unwrap())
            .unwrap()
            .id;
        let plan = core
            .store
            .add_plan(&conversation, &[spec("marked")])
            .unwrap();
        let task = &plan[0];
        let pinned = vec![ReviewRiskSelection::new(
            "R9001",
            "Custom. How to check: inspect",
        )];
        core.store
            .get_or_pin_review_risks(&task.id, 0, 0, &pinned)
            .unwrap();
        let turn = core
            .store
            .start_review_turn_marked(ReviewTurnRequest {
                conversation: &conversation,
                task: &task.id,
                provider: "fixture",
                upto_message: 0,
                plan_id: Some(&task.plan_id),
                expected_generation: 0,
            })
            .unwrap();
        // Remove only the pin payload; the generation and turn markers
        // survive, so every consumer must error, never rebuild.
        core.store
            .db()
            .execute(
                "DELETE FROM task_review_risks WHERE task_id=?1 AND generation=0",
                [&task.id],
            )
            .unwrap();
        assert!(
            core.store
                .review_risk_binding_for_turn(&turn.id)
                .unwrap_err()
                .to_string()
                .contains("pin is missing")
        );
        assert!(
            core.store
                .start_review_turn_marked(ReviewTurnRequest {
                    conversation: &conversation,
                    task: &task.id,
                    provider: "fixture",
                    upto_message: 0,
                    plan_id: Some(&task.plan_id),
                    expected_generation: 0
                })
                .is_err()
        );
        assert!(core.task_checks(&task.plan_id, "marked").is_err());
        // A genuine legacy unmarked generation still derives defaults.
        let legacy = core
            .store
            .add_plan(&conversation, &[spec("legacy")])
            .unwrap()
            .remove(0);
        let legacy_turn = core
            .store
            .start_turn(
                &conversation,
                &format!("reviewer:{}", legacy.id),
                "fixture",
                0,
                Some(&legacy.plan_id),
            )
            .unwrap();
        let binding = core
            .store
            .review_risk_binding_for_turn(&legacy_turn.id)
            .unwrap();
        assert!(!matches!(
            binding,
            crate::lean::store::ReviewRiskBinding::Unreviewed
        ));

        // Invalidation between pinning and turn registration must not pin
        // the next generation with the previous generation's selection.
        let fresh = core
            .store
            .add_plan(&conversation, &[spec("fresh")])
            .unwrap()
            .remove(0);
        let contract = serde_json::from_value(fresh.spec.clone()).unwrap();
        core.pin_review_risks(&fresh, &contract).unwrap();
        core.store
            .db()
            .execute(
                "UPDATE task_inputs SET generation=1 WHERE task_id=?1",
                [&fresh.id],
            )
            .unwrap();
        let setup = TurnSetup {
            session_policy: SessionPolicy::Independent,
            conversation: &conversation,
            plan_id: Some(fresh.plan_id.clone()),
            role: format!("reviewer:{}", fresh.id),
            profile: Err(Error::Invalid("fixture must not launch".into())),
            cwd: dir.path().to_path_buf(),
            add_dirs: vec![],
            upto_message: 0,
            recovery_origin: None,
            assignment: None,
            review_generation: Some(fresh.input_generation),
        };
        let error = core
            .turn_inner(setup, &AtomicBool::new(false), |_, _| unreachable!())
            .unwrap_err();
        assert!(
            error.to_string().contains("expected generation 0"),
            "{error}"
        );
        assert_eq!(
            core.store.review_risk_binding(&fresh.id, 1).unwrap(),
            store::ReviewRiskBinding::Unreviewed
        );
    }
}
