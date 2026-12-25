use super::*;

impl Core {
    pub(super) fn orchestrator_tool(
        self: &Arc<Self>,
        conversation: &str,
        role: &str,
        turn: &str,
        tool: &str,
        args: &Value,
    ) -> Result<Value> {
        require(
            matches!(role, ORCHESTRATOR | COMMENT_ORCHESTRATOR),
            "only the orchestrator may use this control tool",
        )?;
        match tool {
            "answer_agent" => self.answer_agent_tool(conversation, turn, args),
            "defer_to_user" => self.defer_question_tool(conversation, args),
            "decide_approval" => self.decide_approval_tool(conversation, args),
            "retry_task" => self.retry_failed_task(
                conversation,
                role,
                turn,
                &required_text(args, "task")?,
                &required_text(args, "guidance")?,
            ),
            "resume_task" => {
                let expected: (u32, i64) =
                    serde_json::from_value(json!([args["round"], args["input_generation"]]))
                        .map_err(|error| {
                            Error::Invalid(format!("round/input_generation: {error}"))
                        })?;
                self.resume_coordinating_task(
                    conversation,
                    role,
                    turn,
                    &required_text(args, "task")?,
                    expected,
                    &required_text(args, "resolution")?,
                )
            }
            "create_session_pr" => self.create_session_pr(conversation),
            _ => Err(Error::Invalid(format!("unknown agent tool {tool}"))),
        }
    }

    pub(super) fn answer_agent_tool(
        self: &Arc<Self>,
        conversation: &str,
        turn: &str,
        args: &Value,
    ) -> Result<Value> {
        if args["disposition"] == "escalate_to_user" {
            return self.defer_question_tool(conversation, &json!({"request":required_text(args,"request")?,"explanation":required_text(args,"answer")?}));
        }
        let request = required_text(args, "request")?;
        let answer = required_text(args, "answer")?;
        let disposition = match args.get("disposition").filter(|value| !value.is_null()) {
            None => "continue",
            Some(value) => value.as_str().ok_or_else(|| Error::Invalid("disposition: expected continue, wait_for_revision, wait_for_dependency or escalate_to_user".into()))?,
        };
        if disposition == "escalate_to_user" {
            return self
                .store
                .defer_question_to_user(conversation, &request, &answer);
        }
        let reply = self.store.answer_agent_from_turn(
            conversation,
            &request,
            &answer,
            disposition,
            args["target"].as_str().unwrap_or_default(),
            Some(turn),
            args["supersede_receipt"].as_str(),
        )?;
        self.resume_delivered_answer(conversation);

        Ok(reply)
    }

    pub(in crate::lean) fn replay_delivered_answers(self: &Arc<Self>) -> Result<()> {
        let conversations = {
            let db = self.store.db();
            db.prepare(
                "SELECT DISTINCT conversation FROM agent_answer_receipts WHERE resume_pending=1",
            )?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?
        };
        for conversation in conversations {
            // A paused conversation replays them when the user continues it.
            if !self.store.paused(&conversation)? {
                self.resume_delivered_answer(&conversation);
            }
        }
        Ok(())
    }

    pub(in crate::lean) fn delivered_answers_pending(&self, conversation: &str) -> Result<bool> {
        Ok(self.store.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM agent_answer_receipts WHERE conversation=?1 AND resume_pending=1)",
            [conversation],
            |r| r.get(0),
        )?)
    }

    pub(in crate::lean) fn resume_delivered_answer(self: &Arc<Self>, conversation: &str) {
        let core = self.clone();
        let conversation = conversation.to_owned();
        std::thread::spawn(move || {
            let result = (|| -> Result<()> {
                let upto: i64=core.store.db().query_row("SELECT coalesce(max(rowid),0) FROM agent_answer_receipts WHERE conversation=?1",[&conversation],|r|r.get(0))?;
                if let Some(plan) = core.store.accepted_plan(&conversation)? {
                    core.maybe_continue_plan(&conversation, &plan)?;
                }
                core.store.db().execute(
                    "UPDATE agent_answer_receipts SET resume_pending=0 WHERE conversation=?1 AND rowid<=?2",
                    rusqlite::params![conversation,upto],
                )?;
                Ok(())
            })();
            if let Err(error) = result {
                core.notice(
                    &conversation,
                    &format!("answer delivered; scheduler resume pending: {error}"),
                );
            }
        });
    }

    pub(super) fn defer_question_tool(&self, conversation: &str, args: &Value) -> Result<Value> {
        let _graph = self.locks.graph();
        let _integration = self.locks.integration();
        let request = required_text(args, "request")?;
        let explanation = required_text(args, "explanation")?;
        let already =
            self.store.agent_question(conversation, &request, None)?["state"] == "awaiting_user";
        let reply = self
            .store
            .defer_question_to_user(conversation, &request, &explanation)?;
        if !already {
            self.notice(conversation, &format!(
                "A task is waiting for your decision (request {request}): {} Answer in the chat; the orchestrator passes your answer on.",
                tasks::bound(&explanation, 600)
            ));
        }
        Ok(reply)
    }

    pub(super) fn submit_plan_tool(
        &self,
        conversation: &str,
        role: &str,
        turn: &str,
        args: &Value,
    ) -> Result<Value> {
        require(role == PLANNER, "only the Planner can submit a plan")?;
        require(
            !self.store.workflow(conversation)?.interviewing(),
            "the requirements interview is still open; finish it with the requirements summary before submitting a plan",
        )?;
        // A decision the planner put to the user (for example the mockup
        // accept/revise question) blocks the plan until the user answers it.
        // Questions of other authors, and ones the user has moved on from,
        // never block the plan.
        require(
            self.store
                .blocking_planner_decision(conversation)?
                .is_none(),
            "a decision is waiting for the user's answer; the plan does not proceed until it is answered",
        )?;
        let tasks = planned_tasks(&args["tasks"])?;
        let result = turn_result::tool_result("submit_plan", args)?;
        let keep = match &result {
            TurnResult::Plan { keep, .. } => keep.clone(),
            _ => Vec::new(),
        };
        if let Some(ids) = result.addressed() {
            self.store.comment_claims(conversation, turn, ids, true)?;
        }
        let _graph = self.locks.graph();
        self.ensure_replacement_plan_allowed(conversation)?;
        let selected_by_user = self.store.user_selected_team(conversation)?;
        let saved_origin = self.store.team_origin(conversation)?;
        let (submitted_team, explicit_team) = match args["team"].as_str() {
            Some(name) => (Some(crate::lean::tasks::Team::parse(name)?), true),
            None => (None, false),
        };
        if let (Some(selected), Some(submitted)) = (selected_by_user, submitted_team) {
            require(
                selected == submitted,
                &format!(
                    "the user selected rigor `{}`; keep that team in submit_plan or ask the user to change it",
                    selected.name()
                ),
            )?;
        }
        // A recommendation is selected once per conversation. Redrafting a
        // plan cannot silently turn it into a different rigor team.
        let team = if saved_origin.is_some() {
            self.store.team(conversation)?
        } else {
            submitted_team.unwrap_or_default()
        };
        let reason = args["team_reason"].as_str().unwrap_or_default().trim();
        if explicit_team && saved_origin.is_none() {
            require(
                team == crate::lean::tasks::Team::default() || !reason.is_empty(),
                "team_reason is required with a team other than `feature`: say why this work needs no more gates",
            )?;
        }
        self.check_submitted_plan(conversation, tasks, &keep, team)?;
        if team.planning_consultations() {
            self.require_planning_inputs(conversation, turn)?;
        }
        if saved_origin.is_none() {
            self.store.select_planned_team(conversation, team, reason)?;
        }
        self.record_result(turn, result)
    }

    pub(super) fn revision_tool(
        self: &Arc<Self>,
        conversation: &str,
        role: &str,
        turn: &str,
        tool: &str,
        args: &Value,
    ) -> Result<Value> {
        if tool == "request_replan" {
            require(
                matches!(role, ORCHESTRATOR | COMMENT_ORCHESTRATOR),
                "only the orchestrator can hand off a planning request",
            )?;
        } else {
            require(role == PLANNER, "only the Planner can revise the plan")?;
        }
        if tool == "preview_plan_revision" {
            let (_, revision) = self.prepare_plan_revision(conversation, args)?;
            let baseline = self.store.plan(&revision.plan)?;
            let candidate = self.revised_specs(&revision, &baseline)?;
            return Ok(super::revision_patches::preview_graph(
                &revision, &baseline, &candidate,
            ));
        }
        let audit_ref = args
            .get("audit_ref")
            .filter(|value| !value.is_null())
            .map(|_| required_text(args, "audit_ref"))
            .transpose()?;
        // An omitted audit_ref comes from the turn's single rejected audit;
        // an explicit one is still verified below.
        let audit_ref = match audit_ref {
            Some(reference) => Some(reference),
            None => self
                .plan_report_for_turn(conversation, turn)?
                .filter(|report| report.needs_dispositions())
                .and_then(|report| report.audit_ref()),
        };
        let mut finding_ids = args
            .get("finding_ids")
            .map(|value| {
                serde_json::from_value::<Vec<u64>>(value.clone())
                    .map_err(|error| crate::invalid(format!("finding_ids: {error}")))
            })
            .transpose()?
            .unwrap_or_default();
        finding_ids.sort_unstable();
        let receipt = if tool == "request_replan" {
            self.validate_audit_handoff(conversation, turn, audit_ref.as_deref(), &finding_ids)?;
            let ids = args
                .get("comment_ids")
                .map(|value| serde_json::from_value::<Vec<u64>>(value.clone()))
                .transpose()?
                .unwrap_or_default();
            let claims = self.store.comment_claims(conversation, turn, &ids, false)?;
            let reason = required_text(args, "reason")?;
            let reason = if let Some(reference) = &audit_ref {
                let numbers = finding_ids
                    .iter()
                    .map(u64::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!(
                    "Audit {reference}, findings [{numbers}]. Read the audit with read_audit.\n{reason}"
                )
            } else {
                reason
            };
            self.queue_replan(
                conversation,
                &reason,
                Some(turn),
                store::ReplanReferences {
                    comments: &claims,
                    audit: audit_ref
                        .as_deref()
                        .map(|reference| (reference, finding_ids.as_slice())),
                },
            )?
        } else {
            self.revise_plan_tool(conversation, turn, args)?
        };
        if matches!(
            receipt["state"].as_str().or(receipt["status"].as_str()),
            Some("requested" | "reviewing" | "awaiting_acceptance" | "applied")
        ) {
            self.store.append_event(
                conversation,
                Some(turn),
                None,
                "plan_remediation_requested",
                &json!({"operation":tool,"receipt":receipt,"audit_ref":audit_ref,"finding_ids":finding_ids}),
            )?;
        }
        Ok(receipt)
    }

    pub(super) fn revise_plan_tool(
        self: &Arc<Self>,
        conversation: &str,
        turn: &str,
        args: &Value,
    ) -> Result<Value> {
        let (request_key, revision) = self.prepare_plan_revision(conversation, args)?;
        let ids = turn_result::addressed(args)?.unwrap_or_default();
        let claims = self.store.comment_claims(conversation, turn, &ids, true)?;
        self.submit_revision(conversation, &request_key, revision, &claims, true)
    }

    fn prepare_plan_revision(
        &self,
        conversation: &str,
        args: &Value,
    ) -> Result<(String, super::store::PlanRevision)> {
        let (plan, base_revision) = self.revision_view(conversation)?;
        let request_key = revision_request_key(args)?;
        let tasks = self.revision_task_changes(&plan, base_revision, args)?;
        let finding_actions = self.revision_finding_actions(conversation, &plan, args)?;
        let mut reason = required_text(args, "reason")?;
        let checks = self.check_revision_witnesses(conversation, &args["witnesses"])?;
        if !checks.is_empty() {
            reason.push_str("\nRuntime witness preflight:\n");
            reason.push_str(&crate::lean::prompt_context::markdown(&checks));
        }
        Ok((
            request_key,
            super::store::PlanRevision {
                scope: if args["scope"].is_null() {
                    None
                } else {
                    Some(required_text(args, "scope")?)
                },
                plan,
                base_revision,
                reason,
                tasks,
                retire: serde_json::from_value(args["retire"].clone())
                    .map_err(|error| Error::Invalid(format!("retire: {error}")))?,
                replacements: serde_json::from_value(
                    args.get("replacements").cloned().unwrap_or(json!({})),
                )
                .map_err(|error| Error::Invalid(format!("replacements: {error}")))?,
                finding_actions,
                redo: serde_json::from_value(args.get("redo").cloned().unwrap_or(json!([])))
                    .map_err(|error| Error::Invalid(format!("redo: {error}")))?,
            },
        ))
    }

    fn revision_view(&self, conversation: &str) -> Result<(String, i64)> {
        let Some((plan, base_revision)) = self.revisions.view(conversation) else {
            return Err(Error::Invalid(
                "there is no accepted plan bound to this turn; draft a plan with submit_plan"
                    .into(),
            ));
        };
        require(
            self.store.accepted_plan(conversation)?.as_deref() == Some(&plan)
                && self.store.plan_revision(&plan)? == base_revision,
            "the accepted plan changed since this turn was prepared",
        )?;
        Ok((plan, base_revision))
    }

    fn create_session_pr(&self, conversation: &str) -> Result<Value> {
        self.create_session_pr_with(conversation, "gh")
    }

    pub(in crate::lean) fn create_session_pr_with(
        &self,
        conversation: &str,
        gh: &str,
    ) -> Result<Value> {
        let Some((payload, branch)) = self.completed_session(conversation)? else {
            return self.session_pr_result(conversation, serde_json::json!({"status":"missing_inputs","inputs":["completed session branch"]}));
        };
        let branch = branch.as_str();
        let summary = payload["summary"]
            .as_str()
            .filter(|summary| !summary.trim().is_empty());
        let Some(summary) = summary else {
            return self.session_pr_result(conversation, serde_json::json!({"status":"missing_inputs","inputs":["completed session summary"]}));
        };
        let title = format!("Session changes: {branch}");
        let body = format!(
            "## Session summary\n\n{summary}\n\nCreated from completed session branch `{branch}`."
        );
        let project: String = self.store.db().query_row(
            "SELECT project FROM conversations WHERE id=?1",
            [conversation],
            |row| row.get(0),
        )?;
        let project = std::path::PathBuf::from(project);
        let checkout = match tempfile::tempdir() {
            Ok(directory) => directory,
            Err(error) => return self.session_pr_result(conversation, serde_json::json!({"status":"failed","details":format!("failed to allocate isolated PR checkout: {error}")})),
        };
        let checkout_path = checkout.path().join("session");
        let prepare = std::process::Command::new("git")
            .args([
                "worktree",
                "add",
                "--quiet",
                checkout_path.to_str().unwrap_or_default(),
                branch,
            ])
            .current_dir(&project)
            .output();
        match prepare {
            Ok(output) if output.status.success() => {}
            Ok(output) => return self.session_pr_result(conversation, serde_json::json!({"status":"failed","details":format!("git worktree add for completed branch {branch} exited {}: {}{}", output.status, String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))})),
            Err(error) => return self.session_pr_result(conversation, serde_json::json!({"status":"failed","details":format!("failed to run git worktree add for completed branch {branch}: {error}")})),
        }
        let output = std::process::Command::new(gh)
            .args([
                "pr", "create", "--head", branch, "--title", &title, "--body", &body,
            ])
            .current_dir(&checkout_path)
            .output();
        let result = match output {
            Ok(output) if output.status.success() => {
                serde_json::json!({"status":"succeeded","summary":String::from_utf8_lossy(&output.stdout).trim()})
            }
            Ok(output) => {
                serde_json::json!({"status":"failed","details":format!("gh pr create --head {branch} exited {}: {}{}", output.status, String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))})
            }
            Err(error) => {
                serde_json::json!({"status":"failed","details":format!("failed to run gh pr create --head {branch}: {error}")})
            }
        };
        let cleanup = std::process::Command::new("git")
            .args([
                "worktree",
                "remove",
                "--force",
                checkout_path.to_str().unwrap_or_default(),
            ])
            .current_dir(&project)
            .output();
        let result = match cleanup {
            Ok(output) if output.status.success() => result,
            Ok(output) => {
                serde_json::json!({"status":"failed","details":format!("{}; git worktree cleanup exited {}: {}{}", result["details"].as_str().or_else(|| result["summary"].as_str()).unwrap_or("gh pr create completed"), output.status, String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr))})
            }
            Err(error) => {
                serde_json::json!({"status":"failed","details":format!("{}; failed to clean isolated PR checkout: {error}", result["details"].as_str().or_else(|| result["summary"].as_str()).unwrap_or("gh pr create completed"))})
            }
        };
        drop(checkout);
        self.session_pr_result(conversation, result)
    }

    fn completed_session(&self, conversation: &str) -> Result<Option<(Value, String)>> {
        let completion: Option<String> = self.store.db().query_row(
            "SELECT payload FROM events WHERE conversation_id=?1 AND kind='session_completed' ORDER BY seq DESC LIMIT 1",
            [conversation], |row| row.get(0),
        ).optional()?;
        let Some(payload) = completion else {
            return Ok(None);
        };
        let payload: Value = serde_json::from_str(&payload)?;
        let Some(branch) = payload["branch"]
            .as_str()
            .filter(|branch| !branch.trim().is_empty())
        else {
            return Ok(None);
        };
        let branch = self.store.current_session_branch(conversation, branch)?;
        Ok(Some((payload, branch)))
    }

    fn session_pr_result(&self, conversation: &str, result: Value) -> Result<Value> {
        self.store
            .append_event(conversation, None, None, "session_action_result", &result)?;
        Ok(result)
    }
}
