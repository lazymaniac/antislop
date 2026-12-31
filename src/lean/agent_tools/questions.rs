use super::*;
use crate::lean::code_review::{Choices, Scope};
use crate::lean::tasks::{OptionalAgent, SuggestedAgent};

impl Core {
    pub(in crate::lean) fn require_open_agent_turn(
        &self,
        conversation: &str,
        role: &str,
        turn: &str,
    ) -> Result<()> {
        let open: bool = self.store.db().query_value("SELECT EXISTS(SELECT 1 FROM turns WHERE id=?1 AND conversation_id=?2 AND role=?3 AND status='running')",
            rusqlite::params![turn, conversation, role])?;
        require(open, "turn is closed or belongs to another agent")?;
        if let Some((task, _)) = task_role(role) {
            self.require_current_task_generation(turn, task)?;
        }
        Ok(())
    }

    pub(super) fn require_current_task_generation(&self, turn: &str, task: &str) -> Result<()> {
        let current: bool = self.store.db().query_value("SELECT x.generation=coalesce(i.generation,0) FROM turn_inputs x LEFT JOIN task_inputs i ON i.task_id=?2 WHERE x.turn_id=?1",
            rusqlite::params![turn, task]).optional()?.ok_or_else(|| Error::Invalid(format!("turn {turn}: missing task input binding; start a fresh task turn")))?;
        require(current, "task inputs changed; this turn is superseded")
    }

    pub(super) fn question_tool(
        self: &Arc<Self>,
        conversation: &str,
        role: &str,
        turn: &str,
        tool: &str,
        args: &Value,
    ) -> Result<Value> {
        require(
            task_role(role).is_some(),
            "only task agents may ask or wait",
        )?;
        if tool == "ask" {
            return self.ask_agent_tool(conversation, turn, args);
        }
        self.wait_for_answer_tool(conversation, role, turn, args)
    }

    pub(super) fn ask_agent_tool(
        self: &Arc<Self>,
        conversation: &str,
        turn: &str,
        args: &Value,
    ) -> Result<Value> {
        let question = required_text(args, "question")?;
        if let Some(previous) = self
            .store
            .local_questions(turn)?
            .into_iter()
            .find(|q| q["question"] == question && q["state"] == "answered")
        {
            return self.store.agent_question(
                conversation,
                previous["request"].as_str().unwrap_or_default(),
                Some(turn),
            );
        }
        let key = crate::hash(question.as_bytes())[..32].to_owned();
        let request = self
            .store
            .ask_agent_question(conversation, turn, &key, &question)?;
        self.wake(conversation);
        if self.config_snapshot().policy.single_agent {
            return self
                .store
                .agent_question(conversation, &request, Some(turn));
        }
        self.await_agent_answer(conversation, turn, &request)
    }

    pub(super) fn wait_for_answer_tool(
        &self,
        conversation: &str,
        role: &str,
        turn: &str,
        args: &Value,
    ) -> Result<Value> {
        let request = match self.store.open_question_of_turn(turn)? {
            Some(request) => request,
            None => {
                if let Some(answer) = self
                    .store
                    .local_questions(turn)?
                    .into_iter()
                    .find(|q| q["state"] == "answered")
                {
                    let request = answer["request"].as_str().unwrap_or_default();
                    let answer = self
                        .store
                        .agent_question(conversation, request, Some(turn))?;
                    if answer["released"] != false {
                        return Ok(answer);
                    }
                    let mut response = self.record_task_result(
                        conversation,
                        role,
                        turn,
                        TurnResult::NeedsInput {
                            request: request.into(),
                            checkpoint: args["note"]
                                .as_str()
                                .unwrap_or(
                                    "Waiting for the revision or dependency named in the answer.",
                                )
                                .into(),
                        },
                    )?;
                    for key in [
                        "request",
                        "state",
                        "answer",
                        "disposition",
                        "target",
                        "released",
                    ] {
                        response[key] = answer[key].clone();
                    }
                    return Ok(response);
                }
                return Err(Error::Invalid(
                    "no question of this turn is waiting for an answer; ask one with ask".into(),
                ));
            }
        };
        let checkpoint = args["note"]
            .as_str()
            .filter(|note| !note.trim().is_empty())
            .unwrap_or("Waiting for the answer to my question.")
            .to_owned();
        self.record_task_result(
            conversation,
            role,
            turn,
            TurnResult::NeedsInput {
                request,
                checkpoint,
            },
        )
    }

    pub(super) fn finish_tool(
        &self,
        conversation: &str,
        role: &str,
        turn: &str,
        tool: &str,
        args: &Value,
    ) -> Result<Value> {
        if tool == "finish_turn" && role == PLANNER {
            self.require_refused_plan(conversation, args)?;
        }
        let args = self.default_audit_ref(conversation, turn, role, args)?;
        let mut result = turn_result::tool_result(tool, &args)?;
        if let Some(checks) = tasks::fixed_obligations(role) {
            result.validate_checks(&checks)?;
            if let TurnResult::Review { verdict, .. } = &mut result {
                tasks::settle(verdict, &checks);
            }
        }
        if let TurnResult::Report { audit_response, .. } = &result {
            if matches!(role, ORCHESTRATOR | COMMENT_ORCHESTRATOR) {
                let report = self.plan_report_for_turn(conversation, turn)?;
                self.validate_audit_reply(conversation, report.as_ref(), audit_response.as_ref())?;
            } else {
                require(
                    audit_response.is_none(),
                    "audit_response is only for the orchestrator",
                )?;
            }
        }
        self.record_result(turn, result)
    }

    /// Fills `audit_response.audit_ref` when the turn has exactly one
    /// associated rejected audit; explicit values still go through the
    /// regular verification.
    fn default_audit_ref(
        &self,
        conversation: &str,
        turn: &str,
        role: &str,
        args: &Value,
    ) -> Result<Value> {
        if !matches!(role, ORCHESTRATOR | COMMENT_ORCHESTRATOR)
            || !args["audit_response"].is_object()
            || !args["audit_response"]["audit_ref"].is_null()
        {
            return Ok(args.clone());
        }
        let Some(reference) = self
            .plan_report_for_turn(conversation, turn)?
            .filter(|report| report.needs_dispositions())
            .and_then(|report| report.audit_ref())
        else {
            return Ok(args.clone());
        };
        let mut filled = args.clone();
        filled["audit_response"]["audit_ref"] = json!(reference);
        Ok(filled)
    }

    /// Terminal `submit_reframing`: role/phase are checked here and the
    /// entry, source boundary and origin are derived from trusted store
    /// state inside `record_interview_reframing`, never from agent claims.
    pub(super) fn reframing_tool(
        &self,
        conversation: &str,
        role: &str,
        turn: &str,
        args: &Value,
    ) -> Result<Value> {
        require(
            matches!(role, ORCHESTRATOR | COMMENT_ORCHESTRATOR),
            "only the orchestrator may submit a reframing",
        )?;
        require(
            self.store.workflow(conversation)?.interviewing(),
            "submit_reframing is only available during an open interview",
        )?;
        // A later turn continues from the record; it never reframes again.
        require(
            self.reframing_handoff(conversation)?
                .is_none_or(|record| record.origin_turn == turn),
            "this request is already reframed; continue the interview from the record",
        )?;
        let result = turn_result::tool_result("submit_reframing", args)?;
        self.store
            .record_interview_reframing(conversation, turn, &result)?;
        Ok(json!({"recorded": true, "result": result}))
    }

    pub(super) fn interview_tool(
        self: &Arc<Self>,
        conversation: &str,
        role: &str,
        turn: &str,
        tool: &str,
        args: &Value,
    ) -> Result<Value> {
        self.require_interview_tool(conversation, role, turn, tool)?;
        let mut result = turn_result::tool_result(tool, args)?;
        if role == PLANNER
            && let TurnResult::Question { question } = &mut result
        {
            question.id = format!("{PLANNER_DECISION_PREFIX}{turn}-{}", question.id);
        }
        match &result {
            TurnResult::CodeReviewRequest {
                scope,
                wishes,
                note,
            } => {
                let asked = (scope, wishes.choices(scope), note.as_str());
                return self.review_tool(conversation, turn, asked, &result);
            }
            TurnResult::Requirements { agents, .. } => self.require_known_agents(agents)?,
            _ => {}
        }
        self.record_result(turn, result)
    }

    /// Refuses an agent that neither antislop nor the user has.
    fn require_known_agents(&self, suggested: &[SuggestedAgent]) -> Result<()> {
        let own = &self.config_snapshot().agents;
        let mut agents = suggested.iter().map(|suggested| &suggested.agent);
        let Some(unknown) = agents.find(|agent| !agent.is_known(own)) else {
            return Ok(());
        };
        let shipped = OptionalAgent::SHIPPED.iter().map(OptionalAgent::name);
        let names: Vec<_> = shipped.chain(own.keys().map(String::as_str)).collect();
        Err(Error::Invalid(format!(
            "agents: unknown agent `{}`; choose from: {}",
            unknown.name(),
            names.join(", ")
        )))
    }

    fn require_interview_tool(
        &self,
        conversation: &str,
        role: &str,
        turn: &str,
        tool: &str,
    ) -> Result<()> {
        let interviewing = self.store.workflow(conversation)?.interviewing();
        let orchestrator = matches!(role, ORCHESTRATOR | COMMENT_ORCHESTRATOR);
        let allowed = match tool {
            "ask_user" => (role == PLANNER && !interviewing) || orchestrator,
            _ => orchestrator && interviewing,
        };
        require(allowed, "the tool is unavailable for this role or phase")?;
        // The user said what to review; there is no work to deepen first.
        if orchestrator && interviewing && tool != "start_code_review" {
            require(
                !self.reframing_eligible_turn(conversation, turn)?,
                "a work request is reframed first: call submit_reframing, start_code_review for a review of code, or finish_turn for an information-only answer",
            )?;
        }
        Ok(())
    }

    /// Starts the review within the turn, so that the agent can ask the user
    /// about a refused scope. A repeated call starts no second one.
    fn review_tool(
        self: &Arc<Self>,
        conversation: &str,
        turn: &str,
        (scope, choices, note): (&Scope, Choices, &str),
        result: &TurnResult,
    ) -> Result<Value> {
        let lock = self.locks.turn(conversation, "start-code-review");
        let _one = lock.lock().expect("start code review mutex");
        if self.store.turn_result(turn)?.is_some() {
            return self.record_result(turn, result.clone());
        }
        let started = self.start_asked_review(conversation, scope, choices)?;
        let moved = started.conversation != conversation;
        let holder = self.store.conversation(&started.conversation)?;
        self.store.append_event(
            conversation,
            Some(turn),
            None,
            "code_review_started",
            &json!({
                "scope": scope,
                "note": note,
                "review": started.review,
                "moved_to": moved.then(|| json!({"conversation": holder.id, "project": holder.project})),
            }),
        )?;
        self.record_result(turn, result.clone())
    }
}
