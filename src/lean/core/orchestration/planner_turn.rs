use crate::lean::agent_tools::turn_inputs::{ReadFor, TurnInputs};
use crate::lean::core::orchestration::RecoveredReply;
use crate::lean::core::orchestration::planning_context::{plan_snapshot, planning_scope_context};
use crate::lean::core::orchestration::prompt_helpers::{format_messages, format_retained_history};
use crate::lean::core::orchestration::unanswered::PendingOrchestration;
use crate::lean::core::plan::answer::PlanAnswer;
use crate::lean::prompt_context::SessionContext;
use crate::lean::*;
use prompt::{PlannerPrompt, planner_prompt_text};

#[path = "planner_turn/prompt.rs"]
mod prompt;
use super::handled::{Shown, append_history};
use super::request_context::{Origin, RequestContext, SessionRequest};

struct PlannerTurnContext<'a> {
    conversation: &'a str,
    /// The parked turn of an earlier daemon whose answer this applies.
    recovered: Option<&'a str>,
    upto: u64,
    config: Arc<Config>,
    project: PathBuf,
    request: RequestContext,
    requirements: String,
    team_guidance: Option<store::TeamGuidance>,
    scope_context: Option<String>,
    keepable: Option<String>,
    replaced: Option<String>,
    plan_id: Option<String>,
    revision: Option<String>,
    reviewed_draft: bool,
    fix_rules: String,
    recovery_origin: Option<String>,
    assignment: Option<store::WorkflowAssignment>,
}

impl PlannerTurnContext<'_> {
    fn shown(&self) -> Shown<'_> {
        Shown {
            scope: Some(self.scope_context.as_deref().unwrap_or(&self.requirements)),
            requirements: &self.requirements,
            documents: &self.request.full.comments.documents,
            ..Shown::default()
        }
    }
}

impl Core {
    pub(in crate::lean) fn planner_turn_request(
        self: &Arc<Self>,
        conversation: &str,
        request: PendingOrchestration,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let context = self.planner_turn_context_for(conversation, request, None)?;
        let Some(answer) = self.run_planner_turn(&context, cancel)? else {
            return Ok(());
        };
        self.handle_planner_answer(&context, &answer, cancel)?;
        self.store.finish_role_continuations(conversation, PLANNER)
    }

    pub(in crate::lean) fn recovered_planner_turn<'a>(
        self: &Arc<Self>,
        conversation: &'a str,
        upto: u64,
        turn: &'a str,
    ) -> Result<RecoveredReply<'a>> {
        let mut context = self.planner_turn_context(conversation, upto, Some(turn))?;
        let core = self.clone();
        Ok(Box::new(move |answer, cancel| {
            context.config = core.config_snapshot();
            core.handle_planner_answer(&context, answer, cancel)
        }))
    }

    pub(in crate::lean) fn apply_planner_receipt(
        self: &Arc<Self>,
        conversation: &str,
        upto: u64,
        answer: &str,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let context = self.planner_turn_context(conversation, upto, None)?;
        self.handle_planner_answer(&context, answer, cancel)
    }

    fn planner_turn_context<'a>(
        &self,
        conversation: &'a str,
        upto: u64,
        recovered: Option<&'a str>,
    ) -> Result<PlannerTurnContext<'a>> {
        self.planner_turn_context_for(
            conversation,
            PendingOrchestration {
                role: PLANNER.into(),
                upto,
                recovery_origin: None,
                assignment: None,
            },
            recovered,
        )
    }

    fn planner_turn_context_for<'a>(
        &self,
        conversation: &'a str,
        request: PendingOrchestration,
        recovered: Option<&'a str>,
    ) -> Result<PlannerTurnContext<'a>> {
        let upto = request.upto;
        let config = self.config_snapshot();
        let project = PathBuf::from(self.store.conversation(conversation)?.project);
        let workflow = self.store.workflow(conversation)?;
        let requirements = workflow.summary.clone();
        let team_guidance = self.store.team_guidance(conversation)?;
        let (plan_id, revision) = {
            let _graph = self.locks.graph();
            let latest = self.store.latest_plan(conversation)?;
            let latest_id = latest.first().map(|task| task.plan_id.as_str());
            let accepted = self.store.accepted_plan(conversation)?.filter(|plan| {
                !workflow.planning()
                    && (Some(plan.as_str()) == latest_id
                        || self.activity.plan_running(conversation))
            });
            if let Some(plan) = accepted {
                let base = self.store.plan_revision(&plan)?;
                let graph = self.store.plan(&plan)?;
                let snapshot = plan_snapshot(self, &graph, Some(base))?;
                self.revisions
                    .views
                    .lock()
                    .expect("revision views mutex")
                    .insert(conversation.into(), Some((plan.clone(), base)));
                (Some(plan), Some(snapshot))
            } else {
                self.revisions
                    .views
                    .lock()
                    .expect("revision views mutex")
                    .insert(conversation.into(), None);
                (latest_id.map(str::to_owned), None)
            }
        };
        let asked = RequestContext::load(
            self,
            conversation,
            &request,
            plan_id.as_deref(),
            Origin {
                recovered,
                ..Origin::default()
            },
        )?;
        let scope_context =
            planning_scope_context(self, conversation, plan_id.as_deref(), &requirements)?;
        let reviewed_draft = revision.is_none()
            && match &plan_id {
                Some(plan) => self.store.plan_review_approved(conversation, plan)?,
                None => false,
            };
        let (keepable, replaced) = if revision.is_some() {
            (None, None)
        } else {
            (
                self.keepable_tasks_note(conversation)?,
                self.replaced_graph(conversation, &asked.full.messages)?,
            )
        };
        Ok(PlannerTurnContext {
            conversation,
            recovered,
            upto,
            config,
            project,
            request: asked,
            requirements,
            team_guidance,
            scope_context,
            keepable,
            replaced,
            plan_id,
            revision,
            reviewed_draft,
            fix_rules: self.fix_planner_rules(conversation)?,
            recovery_origin: request.recovery_origin,
            assignment: request.assignment,
        })
    }

    fn replaced_graph(
        &self,
        conversation: &str,
        asked: &[store::Message],
    ) -> Result<Option<String>> {
        if !asked
            .iter()
            .any(|message| matches!(message.author.as_str(), REPLAN | PLAN_REVIEWER))
            && !self.has_plan_feedback(conversation, asked)?
        {
            return Ok(None);
        }
        let graph = self.store.latest_plan(conversation)?;
        Ok(Some(crate::lean::prompt_context::markdown(&graph.iter().filter(|task| task.spec["quality_gate"] != true && task.spec["options_for"].is_null()).map(|task| json!({"id":task.spec["id"],"summary":task.spec["summary"].as_str().or(task.spec["title"].as_str()),"status":task.status})).collect::<Vec<_>>())))
    }

    fn run_planner_turn(
        self: &Arc<Self>,
        context: &PlannerTurnContext<'_>,
        cancel: &AtomicBool,
    ) -> Result<Option<String>> {
        let setup = planner_setup(context);
        let Some(reports) = self.planning_reports(context, &setup, cancel)? else {
            return Ok(None);
        };
        if context.revision.is_none() && !context.reviewed_draft {
            announce_planner_draft(&self.store, context.conversation)?;
        }
        self.turn(setup, cancel, |session, inputs| {
            let mut prompt = planner_prompt(self, context, session, inputs)?;
            if !reports.is_empty() {
                prompt.push_str(if context.replaced.is_some() {
                    crate::lean::prompts::PLANNER_REREAD_REPORTS
                } else {
                    crate::lean::prompts::PLANNER_READ_REPORTS
                });
                prompt.push_str(&reports);
            }
            Ok(prompt)
        })
    }

    /// The specialist reports the planner reads before it plans, or `None`
    /// when the request ends without a planner turn.
    fn planning_reports(
        self: &Arc<Self>,
        context: &PlannerTurnContext<'_>,
        setup: &TurnSetup<'_>,
        cancel: &AtomicBool,
    ) -> Result<Option<String>> {
        // The runtime runs the planning DAG before the Planner when the active
        // regime uses specialist consultations (`small-change` lets the Planner
        // sketch the plan alone without external consultations).
        let team = context
            .team_guidance
            .as_ref()
            .map_or_else(tasks::Team::default, |guidance| guidance.team);
        if context.revision.is_some() || !team.planning_consultations() {
            return Ok(Some(String::new()));
        }
        match self.collect_planning_reports(context.conversation, context.upto, cancel) {
            Ok(reports) => Ok(Some(reports)),
            // `Ok` would make the orchestration loop select the request again.
            Err(error) if self.fenced() => Err(error),
            Err(_) if cancel.load(Ordering::SeqCst) => Ok(None),
            Err(error) => {
                self.record_preparation_failure(context, setup, &error)?;
                Ok(None)
            }
        }
    }

    /// The failed turn takes the request's place, also that of an interrupted
    /// one, which would otherwise be asked again without end.
    fn record_preparation_failure(
        &self,
        context: &PlannerTurnContext<'_>,
        setup: &TurnSetup<'_>,
        error: &Error,
    ) -> Result<()> {
        let text = format!("Planning preparation failed: {error}");
        let provider = setup
            .profile
            .as_ref()
            .map_or("unconfigured", |chain| agent::name(chain.primary.provider));
        let turn = self.store.start_turn(
            context.conversation,
            PLANNER,
            provider,
            context.upto,
            context.plan_id.as_deref(),
        )?;
        self.store
            .finish_turn(&turn.id, TurnStatus::Failed, Some(&text))?;
        self.store
            .supersede_interruptions(context.conversation, PLANNER, None)?;
        record_planner_result(&self.store, context.conversation, false)?;
        self.store
            .add_message(context.conversation, PLANNER_BLOCKER, &text)?;
        Ok(())
    }

    fn handle_planner_answer(
        self: &Arc<Self>,
        context: &PlannerTurnContext<'_>,
        answer: &str,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let result = turn_result::TurnResult::decode(answer);
        match result {
            turn_result::TurnResult::Question { question } => self
                .store
                .ask_user_decision(context.conversation, &question),
            turn_result::TurnResult::Plan {
                document,
                tasks,
                keep,
                scope,
                addressed,
            } => {
                let plan = self.submitted_graph(context.conversation, tasks, &keep);
                let drafted = match context.recovered {
                    Some(turn) => {
                        self.store
                            .withdraw_unreviewed_drafts(context.conversation, turn)?;
                        self.store
                            .recorded_since_settling(turn, "message", Some(PLANNER_DRAFT))?
                    }
                    None => false,
                };
                if !drafted {
                    record_planner_result(&self.store, context.conversation, plan.is_ok())?;
                    self.store
                        .add_message(context.conversation, PLANNER_DRAFT, &document)?;
                }
                self.handle_plan_answer(
                    PlanAnswer {
                        keep: &keep,
                        scope,
                        conversation: context.conversation,
                        project: &context.project,
                        config: &context.config,
                        text: &document,
                        plan,
                        addressed: addressed.as_deref(),
                    },
                    cancel,
                )
            }
            other => {
                let author = match other {
                    turn_result::TurnResult::Report { blocker: true, .. } => PLANNER_BLOCKER,
                    _ => PLANNER,
                };
                self.emit_comment_reply(
                    context.conversation,
                    &context.request.full.comments.comments,
                    &other,
                )?;
                self.store
                    .add_message(context.conversation, author, &other.text())?;
                Ok(())
            }
        }
    }
}

/// The contracts as `submit_plan` accepts them: only tasks the planner authors, only the
/// fields it may write. Options, quality gates and runtime-resolved links are generated and
/// would be rejected as unknown fields if copied back.
#[cfg(test)]
fn authored_contracts<'a>(
    specs: impl Iterator<Item = &'a serde_json::Value>,
) -> Vec<serde_json::Value> {
    const FIELDS: [&str; 13] = [
        "id",
        "title",
        "goal",
        "kind",
        "depends_on",
        "result_inputs",
        "deferred",
        "change_kind",
        "outputs",
        "delivery",
        "acceptance_criteria",
        "section",
        "summary",
    ];
    let specs: Vec<_> = specs
        .filter(|spec| spec["quality_gate"] != true && spec["options_for"].as_str().is_none())
        .collect();
    let ids: Vec<&str> = specs
        .iter()
        .filter_map(|spec| spec["id"].as_str())
        .collect();
    specs
        .iter()
        .map(|spec| {
            let mut object = serde_json::Map::new();
            for field in FIELDS {
                if let Some(value) = spec.get(field).filter(|value| !value.is_null()) {
                    object.insert(field.into(), value.clone());
                }
            }
            if let Some(depends) = object.get_mut("depends_on").and_then(|v| v.as_array_mut()) {
                depends.retain(|id| id.as_str().is_some_and(|id| ids.contains(&id)));
            }
            serde_json::Value::Object(object)
        })
        .collect()
}

fn planner_setup<'a>(context: &PlannerTurnContext<'a>) -> TurnSetup<'a> {
    TurnSetup {
        session_policy: SessionPolicy::Role,
        conversation: context.conversation,
        plan_id: context.plan_id.clone(),
        role: PLANNER.into(),
        profile: context
            .config
            .resolve_chain(WorkKind::Planning, RoleKind::Planner),
        cwd: context.project.clone(),
        add_dirs: vec![],

        upto_message: context.upto,
        recovery_origin: context.recovery_origin.clone(),
        assignment: context.assignment.clone(),
        review_generation: None,
    }
}

fn planner_prompt(
    core: &Core,
    context: &PlannerTurnContext<'_>,
    session: SessionContext,
    inputs: &mut TurnInputs,
) -> Result<String> {
    let request = context
        .request
        .for_session(core, context.conversation, session)?;
    let mut prompt = planner_assignment(context, &request, inputs);
    prompt.push_str(&context.fix_rules);
    prompt.push_str(&request.comments.render(inputs));
    append_history(&request.handled, &context.shown(), &mut prompt, inputs);
    Ok(prompt)
}

fn planner_assignment(
    context: &PlannerTurnContext<'_>,
    request: &SessionRequest<'_>,
    inputs: &mut TurnInputs,
) -> String {
    let asked = request.comments.other_messages(request.asked);
    if let Some(revision) = &context.revision {
        let scope = context
            .scope_context
            .as_deref()
            .unwrap_or(&context.requirements);
        let scope = inputs.block("Accepted scope and sources", scope, ReadFor::ScopeChange);
        let plan = inputs.block("Accepted plan snapshot", revision, ReadFor::Plan);
        let mut messages = format_retained_history(&request.retained_history, inputs);
        let current = format_messages(&asked, inputs);
        if !messages.is_empty() && !current.is_empty() {
            messages.push_str("\n\n");
        }
        messages.push_str(&current);
        return format!(
            prompts::template!(PLANNER_REVISION_ASSIGNMENT),
            messages = messages,
            rigor = context
                .team_guidance
                .as_ref()
                .map_or("not selected", |guidance| guidance.team.name()),
            rules = prompts::PLANNER_REVISION_RULES,
            plan = plan,
            scope = scope,
        );
    }
    let mut prompt = planner_prompt_text(
        PlannerPrompt {
            project: &context.project,
            requirements: &context.requirements,
            team_guidance: context.team_guidance.as_ref(),
            asked: &asked,
            retained_history: &request.retained_history,
            replaced: context.replaced.as_deref(),
            keepable: context.keepable.as_deref(),
            scope_context: context.scope_context.as_deref(),
            single_agent: context.config.policy.single_agent,
        },
        inputs,
    );
    if context.reviewed_draft {
        prompt.push_str(prompts::PLANNER_REVIEWED_DRAFT);
    }
    prompt
}

fn announce_planner_draft(store: &Store, conversation: &str) -> Result<()> {
    store.append_event(
        conversation,
        None,
        None,
        "planning_progress",
        &json!({"text":"The planner is drafting the plan"}),
    )?;
    Ok(())
}

fn record_planner_result(store: &Store, conversation: &str, valid: bool) -> Result<()> {
    let text = if valid {
        "Plan draft ready"
    } else {
        "Plan draft requires correction"
    };
    store.append_event(
        conversation,
        None,
        None,
        "planning_progress",
        &json!({"text":text}),
    )?;
    Ok(())
}

impl Core {
    /// A planner ends its turn without a plan only by reporting a real
    /// blocker with its resume condition; plain prose or a fabricated
    /// submission would stop the session until the user writes again.
    pub(in crate::lean) fn require_refused_plan(
        &self,
        conversation: &str,
        args: &serde_json::Value,
    ) -> Result<()> {
        if !self.store.latest_plan(conversation)?.is_empty() {
            return Ok(());
        }
        let blocker = args["blocker"] == true
            && args["resume_condition"]
                .as_str()
                .is_some_and(|condition| !condition.trim().is_empty());
        require(
            blocker,
            "submit the first draft with submit_plan, use ask_user for a decision, or report a concrete blocker with finish_turn using blocker and resume_condition",
        )
    }

    /// Queues a planning request for the Planner and deduplicates pending handoffs.
    pub(in crate::lean) fn request_replan(
        &self,
        conversation: &str,
        reason: &str,
    ) -> Result<serde_json::Value> {
        self.queue_replan(
            conversation,
            reason,
            None,
            store::ReplanReferences {
                comments: &[],
                audit: None,
            },
        )
    }

    pub(in crate::lean) fn queue_replan(
        &self,
        conversation: &str,
        reason: &str,
        turn: Option<&str>,
        references: store::ReplanReferences<'_>,
    ) -> Result<serde_json::Value> {
        let _graph = self.locks.graph();
        let latest = self.store.latest_plan(conversation)?;
        require(
            !latest.is_empty(),
            "there is no plan to replace; the planner drafts the first one itself",
        )?;
        let answered = self.store.last_orchestration_answered(conversation)?;
        if references.comments.is_empty()
            && references.audit.is_none()
            && !self
                .store
                .messages_by(conversation, REPLAN, answered)?
                .is_empty()
        {
            return Ok(json!({"state":"requested"}));
        }
        let user_message: i64 = self.store.db().query_row(
            "SELECT coalesce(max(seq),0) FROM messages WHERE conversation_id=?1 AND author='user'",
            [conversation],
            |r| r.get(0),
        )?;
        let target = self
            .store
            .accepted_plan(conversation)?
            .or_else(|| latest.first().map(|task| task.plan_id.clone()));
        let version = target
            .as_deref()
            .map(|plan| self.store.plan_revision(plan))
            .transpose()?;
        let reason_key = reason
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let request = (user_message, target, version, reason_key);
        let basis = crate::hash(if references.comments.is_empty() {
            serde_json::to_vec(&request)?
        } else {
            serde_json::to_vec(&(request, references.comments))?
        });
        if !self
            .store
            .record_replan(conversation, reason, &basis, turn, references, answered)?
        {
            return Ok(json!({"state":"blocked","resume_condition":REPLAN_RESUME_CONDITION}));
        }
        Ok(json!({"state": "requested"}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::lean::prompt_context::SessionStart;

    fn task() -> serde_json::Value {
        json!({"id":"t1","title":"T","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"g","change_kind": "none", "kind":"analysis","reviewer":{"summary": "f"}})
    }

    #[test]
    fn a_planner_reports_a_blocker_only_after_its_plan_was_refused() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&dir.path().join("state"), config).unwrap();
        let id = core
            .store
            .create_conversation(dir.path().to_str().unwrap())
            .unwrap()
            .id;
        let turn = core
            .store
            .start_turn(&id, PLANNER, "codex", 0, None)
            .unwrap();
        let blocker = json!({
            "text": "keep refuses the task the instructions say to keep",
            "blocker": true,
            "resume_condition": "The runtime accepts the keep list of the current instructions.",
        });
        // Plain prose on the first draft is still refused without a real blocker.
        let error = core
            .agent_tool(
                &id,
                PLANNER,
                &turn.id,
                "finish_turn",
                &json!({"text": "I cannot plan this yet."}),
            )
            .unwrap_err();
        assert!(error.to_string().contains("submit_plan"), "{error}");
        // A blocker without its resume condition is not a real blocker either.
        let error = core
            .agent_tool(
                &id,
                PLANNER,
                &turn.id,
                "finish_turn",
                &json!({"text": "keep refuses the task", "blocker": true}),
            )
            .unwrap_err();
        assert!(error.to_string().contains("resume_condition"), "{error}");
        // A real blocker is accepted on the first draft.
        core.agent_tool(&id, PLANNER, &turn.id, "finish_turn", &blocker)
            .unwrap();
    }

    #[test]
    fn requested_replan_can_return_a_capability_blocker_without_faking_a_submission() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&dir.path().join("state"), config).unwrap();
        let conversation = core
            .store
            .create_conversation(dir.path().to_str().unwrap())
            .unwrap()
            .id;
        let tasks = core.store.add_plan(&conversation, &[task()]).unwrap();
        let request = core
            .store
            .add_message(
                &conversation,
                REPLAN,
                "Incrementally revise the existing plan with revise_plan",
            )
            .unwrap();
        let turn = core
            .store
            .start_turn(&conversation, PLANNER, "fixture", request.seq, None)
            .unwrap();
        let context = core
            .planner_turn_context(&conversation, request.seq, None)
            .unwrap();
        let result = core
            .agent_tool(
                &conversation,
                PLANNER,
                &turn.id,
                "finish_turn",
                &json!({
                    "text":"I need the exact target before I can write the correction.",
                    "blocker": true,
                    "resume_condition":"The user supplies the exact target of the correction.",
                }),
            )
            .unwrap();
        core.store
            .finish_turn(&turn.id, TurnStatus::Done, None)
            .unwrap();
        assert_eq!(
            core.store.latest_plan(&conversation).unwrap()[0].id,
            tasks[0].id
        );
        assert!(
            core.store
                .latest_role_result(&conversation, PLANNER)
                .unwrap()
                .is_some()
        );

        let answer = serde_json::to_string(&result["result"]).unwrap();
        core.handle_planner_answer(&context, &answer, &AtomicBool::new(false))
            .unwrap();
        let stops = core.attention().unwrap().items;
        assert_eq!(stops.len(), 1, "{stops:?}");
        assert_eq!(stops[0].kind, AttentionKind::SessionStop);
        assert_eq!(stops[0].role.as_deref(), Some(PLANNER));
        assert_eq!(stops[0].status, "blocked");
        assert_eq!(
            stops[0].reason.as_deref(),
            Some("I need the exact target before I can write the correction.")
        );
    }

    #[test]
    fn reviewer_findings_and_user_decisions_return_to_the_planner() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&dir.path().join("state"), config).unwrap();
        let id = core
            .store
            .create_conversation(dir.path().to_str().unwrap())
            .unwrap()
            .id;
        let request = core.store.add_message(&id, "user", "Inspect").unwrap();
        core.store
            .interview_summary(&id, "Inspect", request.seq)
            .unwrap();
        core.store.confirm_scope_for_test(&id);
        let plan = core.store.add_plan(&id, &[task()]).unwrap()[0]
            .plan_id
            .clone();
        core.store
            .set_plan_status(&plan, status::PROPOSED, status::REVISED)
            .unwrap();
        let draft = core
            .store
            .start_turn(&id, PLANNER, "codex", request.seq, None)
            .unwrap();
        core.store
            .finish_turn(&draft.id, TurnStatus::Done, None)
            .unwrap();
        let findings = core
            .store
            .add_message(&id, PLAN_REVIEWER, "The correction needs a user decision")
            .unwrap();
        let upto = core.unanswered(&id).unwrap().unwrap();
        assert_eq!(upto, findings.seq);
        assert!(core.planner_owns_turn(&id, upto).unwrap());
        let comment = core
            .store
            .add_message(&id, "user", &format!("{COMMENT_PREFIX}1] Add detail"))
            .unwrap();
        assert_eq!(
            core.unanswered(&id).unwrap(),
            Some(findings.seq),
            "a queued comment must not consume reviewer findings"
        );
        assert!(core.planner_owns_turn(&id, comment.seq).unwrap());
        let context = core.planner_turn_context(&id, upto, None).unwrap();
        let prompt = planner_prompt(
            &core,
            &context,
            SessionContext {
                start: SessionStart::Initial,
                restarted: false,
                switched: false,
            },
            &mut Default::default(),
        )
        .unwrap();
        assert!(prompt.contains("The correction needs a user decision"));
        assert!(prompt.contains("task index") && prompt.contains("read_task_contract"));
        assert!(context.replaced.as_ref().unwrap().contains("t1"));
        let turn = core
            .store
            .start_turn(&id, PLANNER, "codex", upto, None)
            .unwrap();
        let result = core
            .agent_tool(
                &id,
                PLANNER,
                &turn.id,
                "ask_user",
                &json!({
                    "context": "The target determines the required tests.",
                    "question": "Which target should the plan cover?",
                    "options": ["Production", "Development"],
                }),
            )
            .unwrap();
        core.store
            .finish_turn(&turn.id, TurnStatus::Done, None)
            .unwrap();
        let answer = serde_json::to_string(&result["result"]).unwrap();
        core.handle_planner_answer(&context, &answer, &AtomicBool::new(false))
            .unwrap();
        let question = core
            .store
            .open_user_decision(&id)
            .unwrap()
            .flatten()
            .unwrap();
        assert!(question.id.starts_with(PLANNER_DECISION_PREFIX));
        let reply = core
            .store
            .add_message(
                &id,
                "user",
                &format!("Interview answer ({})\nAnswer: Production", question.id),
            )
            .unwrap();
        // Exercise the same question handoff while implementation is active.
        core.store
            .db()
            .execute(
                "UPDATE session_workflow SET phase='implementation' WHERE conversation_id=?1",
                [&id],
            )
            .unwrap();
        assert!(core.planner_owns_turn(&id, reply.seq).unwrap());
        // A pending mockup decision survives a restart: the reopened runtime
        // still shows it as the open decision of this conversation.
        let mockup_turn = core
            .store
            .start_turn(&id, PLANNER, "codex", reply.seq, None)
            .unwrap();
        let asked = core
            .agent_tool(
                &id,
                PLANNER,
                &mockup_turn.id,
                "ask_user",
                &json!({
                    "context": "The UI design sketch:\n+--------------------+\n|  Settings          |\n|  [ Save ] [ Close ] |\n+--------------------+",
                    "question": "Accept this layout, or revise it?",
                    "options": ["Accept", "Revise"],
                }),
            )
            .unwrap();
        let answer = serde_json::to_string(&asked["result"]).unwrap();
        core.handle_planner_answer(&context, &answer, &AtomicBool::new(false))
            .unwrap();
        drop(core);
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let restored = Core::open(&dir.path().join("state"), config).unwrap();
        let pending = restored
            .store
            .open_user_decision(&id)
            .unwrap()
            .flatten()
            .expect("the mockup decision is still unanswered after the restart");
        assert!(pending.id.starts_with(PLANNER_DECISION_PREFIX));
    }

    #[test]
    fn planner_blocks_on_mockup_decision_until_answered() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&dir.path().join("state"), config).unwrap();
        let id = core
            .store
            .create_conversation(dir.path().to_str().unwrap())
            .unwrap()
            .id;
        let request = core
            .store
            .add_message(&id, "user", "Redesign the settings screen")
            .unwrap();
        core.store
            .interview_summary(&id, "Redesign the settings screen", request.seq)
            .unwrap();
        core.store.confirm_scope_for_test(&id);
        let context = core.planner_turn_context(&id, request.seq, None).unwrap();
        let turn = core
            .store
            .start_turn(&id, PLANNER, "fixture", request.seq, None)
            .unwrap();
        // The planner presents the specialist's sketch and waits for the user.
        let asked = core
            .agent_tool(
                &id,
                PLANNER,
                &turn.id,
                "ask_user",
                &json!({
                    "context": "The UI design sketch:\n+--------------------+\n|  Settings          |\n|  [ Save ] [ Close ] |\n+--------------------+",
                    "question": "Accept this layout, or revise it?",
                    "options": ["Accept", "Revise"],
                }),
            )
            .unwrap();
        let answer = serde_json::to_string(&asked["result"]).unwrap();
        core.handle_planner_answer(&context, &answer, &AtomicBool::new(false))
            .unwrap();
        let decision = core
            .store
            .open_user_decision(&id)
            .unwrap()
            .flatten()
            .unwrap();
        assert!(decision.id.starts_with(PLANNER_DECISION_PREFIX));
        // While the decision is open the plan cannot proceed.
        let submission = json!({
            "document": "# Settings screen\nOne contained task.",
            "team": "small-change",
            "team_reason": "Single contained UI change.",
            "tasks": [{
                "id": "restyle",
                "title": "Restyle the settings screen",
                "goal": "Apply the accepted layout to the settings screen.",
                "kind": "implementation",
                "change_kind": "code",
                "depends_on": [],
                "acceptance_criteria": [{"id":"C1","text":"The settings screen renders the accepted layout"}]
            }]
        });
        let error = core
            .agent_tool(&id, PLANNER, &turn.id, "submit_plan", &submission)
            .unwrap_err();
        assert!(error.to_string().contains("user's answer"), "{error}");
        // The user accepts: the plan is unblocked and the submission lands.
        core.store
            .add_message(
                &id,
                "user",
                &format!("Interview answer ({})\nAnswer: Accept", decision.id),
            )
            .unwrap();
        assert!(
            matches!(core.store.open_user_decision(&id).unwrap(), Some(None)),
            "the accept answer closes the decision"
        );
        // The next planner turn proceeds: the accept answer unblocks submit_plan.
        core.store
            .finish_turn(&turn.id, TurnStatus::Done, None)
            .unwrap();
        let resumed = core
            .store
            .start_turn(&id, PLANNER, "fixture", request.seq, None)
            .unwrap();
        let submitted = core
            .agent_tool(&id, PLANNER, &resumed.id, "submit_plan", &submission)
            .expect("the accept answer unblocks submit_plan");
        assert_eq!(submitted["recorded"], true);
    }

    /// The decision gate fails open for everything except the planner's own
    /// still-current question: a decision another author raised, and a
    /// planner question the user has moved on from, never wedge the plan.
    #[test]
    fn submit_plan_ignores_foreign_and_superseded_open_decisions() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&dir.path().join("state"), config).unwrap();
        let id = core
            .store
            .create_conversation(dir.path().to_str().unwrap())
            .unwrap()
            .id;
        let request = core
            .store
            .add_message(&id, "user", "Redesign the settings screen")
            .unwrap();
        core.store
            .interview_summary(&id, "Redesign the settings screen", request.seq)
            .unwrap();
        core.store.confirm_scope_for_test(&id);
        let context = core.planner_turn_context(&id, request.seq, None).unwrap();
        let submission = json!({
            "document": "# Settings screen\nOne contained task.",
            "team": "small-change",
            "team_reason": "Single contained UI change.",
            "tasks": [{
                "id": "restyle",
                "title": "Restyle the settings screen",
                "goal": "Apply the accepted layout to the settings screen.",
                "kind": "implementation",
                "change_kind": "code",
                "depends_on": [],
                "acceptance_criteria": [{"id":"C1","text":"The settings screen renders the accepted layout"}]
            }]
        });
        // An open decision raised by another author is not the planner's to
        // wait on: the submission proceeds.
        let first = core
            .store
            .start_turn(&id, PLANNER, "fixture", request.seq, None)
            .unwrap();
        core.store
            .ask_user_decision(
                &id,
                &crate::lean::interview::Question {
                    id: "orchestrator-question-1".to_owned(),
                    context: "Which backend should serve the settings?".to_owned(),
                    question: "Which backend?".to_owned(),
                    options: vec![
                        crate::lean::interview::Choice {
                            label: "Local".to_owned(),
                            description: String::new(),
                        },
                        crate::lean::interview::Choice {
                            label: "Remote".to_owned(),
                            description: String::new(),
                        },
                    ],
                },
            )
            .unwrap();
        core.agent_tool(&id, PLANNER, &first.id, "submit_plan", &submission)
            .expect("a foreign open decision does not block the plan");
        // The planner's own open question blocks the plan...
        let asking = core
            .store
            .start_turn(&id, PLANNER, "fixture", request.seq, None)
            .unwrap();
        let asked = core
            .agent_tool(
                &id,
                PLANNER,
                &asking.id,
                "ask_user",
                &json!({
                    "context": "The UI design sketch:\n+--------------------+\n|  Settings          |\n+--------------------+",
                    "question": "Accept this layout, or revise it?",
                    "options": ["Accept", "Revise"],
                }),
            )
            .unwrap();
        let answer = serde_json::to_string(&asked["result"]).unwrap();
        core.handle_planner_answer(&context, &answer, &AtomicBool::new(false))
            .unwrap();
        let error = core
            .agent_tool(&id, PLANNER, &asking.id, "submit_plan", &submission)
            .unwrap_err();
        assert!(error.to_string().contains("user's answer"), "{error}");
        // ...until a newer user message shows the user moved on without
        // answering it.
        core.store
            .add_message(&id, "user", "skip the mockup and go ahead")
            .unwrap();
        let resumed = core
            .store
            .start_turn(&id, PLANNER, "fixture", request.seq, None)
            .unwrap();
        core.agent_tool(&id, PLANNER, &resumed.id, "submit_plan", &submission)
            .expect("the user's newer message supersedes the stale question");
    }

    /// Waits for a background planning consultation to finish and returns
    /// its finished report.
    fn wait_for_consultation(
        core: &Arc<Core>,
        conversation: &str,
        turn: &str,
        reference: &str,
    ) -> serde_json::Value {
        for _ in 0..600 {
            let result = core
                .agent_tool(
                    conversation,
                    PLANNER,
                    turn,
                    "read_planning_result",
                    &json!({"reference": reference}),
                )
                .unwrap();
            match result["state"].as_str() {
                Some("done") => return result,
                Some("running") | None => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Some(other) => panic!("consultation ended as {other}: {result}"),
            }
        }
        panic!("the consultation never finished");
    }

    #[test]
    fn revise_answer_triggers_ui_design_reconsult() {
        let directory = tempfile::tempdir().unwrap();
        let core = crate::lean::agent_tools::tests::fake_cli_core(&directory, false);
        let id = core
            .store
            .create_conversation(directory.path().to_str().unwrap())
            .unwrap()
            .id;
        let request = core
            .store
            .add_message(&id, "user", "Redesign the settings surface")
            .unwrap();
        core.store
            .interview_summary(&id, "Redesign the settings surface", request.seq)
            .unwrap();
        core.store.confirm_scope_for_test(&id);
        let mut references: Vec<String> = Vec::new();
        let mut upto = request.seq;
        // Three revise rounds: every answer is accepted and every re-consult
        // produces a fresh report; the loop has no retry budget.
        for round in 1..=3u32 {
            let context = core.planner_turn_context(&id, upto, None).unwrap();
            let turn = core
                .store
                .start_turn(&id, PLANNER, "fixture", upto, None)
                .unwrap();
            let mut consult = json!({
                "kind": "ui_design",
                "question": if round == 1 {
                    "Sketch the settings surface".to_owned()
                } else {
                    "Move the action bar to the top".to_owned()
                },
            });
            if round > 1 {
                consult["refresh"] = json!(true);
            }
            // The on-demand consult runs beside the planner outside
            // single-agent mode: the tool returns a running reference and
            // the fresh report follows once the specialist finishes.
            let consulted = core
                .agent_tool(&id, PLANNER, &turn.id, "consult_planning", &consult)
                .unwrap();
            assert_eq!(consulted["state"], "running", "{consulted}");
            let reference = consulted["reference"].as_str().unwrap().to_owned();
            let finished = wait_for_consultation(&core, &id, &turn.id, &reference);
            assert_eq!(finished["state"], "done", "{finished}");
            assert!(
                !references.contains(&reference),
                "every revise round must reconsult into a fresh report"
            );
            references.push(reference);
            // The planner presents the sketch and waits for the user.
            let asked = core
                .agent_tool(
                    &id,
                    PLANNER,
                    &turn.id,
                    "ask_user",
                    &json!({
                        "context": "Sketch:\n+------------------+\n|  Settings        |\n|  [ Save ]        |\n+------------------+",
                        "question": "Accept this layout, or revise it?",
                        "options": ["Accept", "Revise"],
                    }),
                )
                .unwrap();
            let answer = serde_json::to_string(&asked["result"]).unwrap();
            core.handle_planner_answer(&context, &answer, &AtomicBool::new(false))
                .unwrap();
            core.store
                .finish_turn(&turn.id, TurnStatus::Done, None)
                .unwrap();
            let decision = core
                .store
                .open_user_decision(&id)
                .unwrap()
                .flatten()
                .unwrap();
            assert!(decision.id.starts_with(PLANNER_DECISION_PREFIX));
            // The user asks for a revision and the answer reaches the
            // planner's next prompt together with the loop guidance.
            let reply = core
                .store
                .add_message(
                    &id,
                    "user",
                    &format!(
                        "Interview answer ({})\nAnswer: Revise — move the action bar to the top",
                        decision.id
                    ),
                )
                .unwrap();
            upto = reply.seq;
            let next = core.planner_turn_context(&id, upto, None).unwrap();
            let prompt = planner_prompt(
                &core,
                &next,
                SessionContext {
                    start: SessionStart::Initial,
                    restarted: false,
                    switched: false,
                },
                &mut Default::default(),
            )
            .unwrap();
            assert!(
                prompt.contains("move the action bar to the top"),
                "the revise answer must reach the planner"
            );
            assert!(prompt.contains(crate::lean::prompts::PLANNER_MOCKUP_DECISION));
        }
        assert_eq!(references.len(), 3, "all revise rounds were accepted");
        // The freshest report is current; the earlier ones stay readable as
        // historical results.
        let read_turn = core
            .store
            .start_turn(&id, PLANNER, "fixture", upto, None)
            .unwrap();
        let latest = core
            .agent_tool(
                &id,
                PLANNER,
                &read_turn.id,
                "read_planning_result",
                &json!({"reference": references[2]}),
            )
            .unwrap();
        assert_eq!(latest["state"], "done");
        assert_eq!(latest["historical"], false);
        let oldest = core
            .agent_tool(
                &id,
                PLANNER,
                &read_turn.id,
                "read_planning_result",
                &json!({"reference": references[0]}),
            )
            .unwrap();
        assert_eq!(oldest["state"], "done");
        assert_eq!(oldest["historical"], true);
    }

    #[test]
    fn a_replan_request_hands_the_next_turn_to_the_planner() {
        let dir = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&dir.path().join("state"), config).unwrap();
        let id = core
            .store
            .create_conversation(dir.path().to_str().unwrap())
            .unwrap()
            .id;
        let request = core.store.add_message(&id, "user", "Inspect").unwrap();
        core.store
            .interview_summary(&id, "Inspect", request.seq)
            .unwrap();
        core.store.confirm_scope_for_test(&id);
        let reason = json!({"reason": "the plan splits the work along the wrong seam"});
        let turn = core
            .store
            .start_turn(&id, ORCHESTRATOR, "codex", request.seq, None)
            .unwrap();

        // Nothing to replace yet: the planner drafts the first plan itself.
        let error = core
            .agent_tool(&id, ORCHESTRATOR, &turn.id, "request_replan", &reason)
            .unwrap_err();
        assert!(error.to_string().contains("no plan to replace"), "{error}");
        std::thread::sleep(std::time::Duration::from_millis(3));
        core.store.add_plan(&id, &[task()]).unwrap();
        let tweak = core.store.add_message(&id, "user", "tweak it").unwrap();
        assert!(core.planner_owns_turn(&id, tweak.seq).unwrap());

        // Only the orchestrator asks, and one request stays open.
        let auditor = core
            .store
            .start_turn(&id, AUDITOR, "codex", 0, None)
            .unwrap();
        assert!(
            core.agent_tool(&id, AUDITOR, &auditor.id, "request_replan", &reason)
                .is_err()
        );
        for _ in 0..2 {
            let reply = core
                .agent_tool(&id, ORCHESTRATOR, &turn.id, "request_replan", &reason)
                .unwrap();
            assert_eq!(reply["state"], "requested");
        }
        assert_eq!(core.store.messages_by(&id, REPLAN, 0).unwrap().len(), 1);

        // The orchestrator's turn ends; the request is the next thing asked.
        core.store
            .finish_turn(&turn.id, crate::lean::store::TurnStatus::Done, None)
            .unwrap();
        let upto = core
            .unanswered(&id)
            .unwrap()
            .expect("the request is pending");
        assert!(core.planner_owns_turn(&id, upto).unwrap());
    }
}

#[cfg(test)]
mod replan_blocker_tests {
    use super::*;
    #[test]
    fn identical_replans_leave_one_blocker_until_new_user_input() {
        let directory = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&directory.path().join("state"), config).unwrap();
        let conversation = core
            .store
            .create_conversation(directory.path().to_str().unwrap())
            .unwrap()
            .id;
        core.store
            .add_plan(
                &conversation,
                &[json!({"id":"analysis","title":"Analysis","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Report","change_kind": "none", "kind":"analysis"})],
            )
            .unwrap();
        assert_eq!(
            core.request_replan(&conversation, "Missing evidence")
                .unwrap()["state"],
            "requested"
        );
        let request = core
            .store
            .messages_by(&conversation, REPLAN, 0)
            .unwrap()
            .pop()
            .unwrap();
        let turn = core
            .store
            .start_turn(&conversation, PLANNER, "fixture", request.seq, None)
            .unwrap();
        core.store
            .finish_turn(&turn.id, TurnStatus::Done, None)
            .unwrap();
        let blocked = core
            .request_replan(&conversation, "Missing  evidence")
            .unwrap();
        assert_eq!(blocked["state"], "blocked");
        assert!(blocked["resume_condition"].is_string());
        assert_eq!(
            core.store
                .messages_by(&conversation, REPLAN, 0)
                .unwrap()
                .len(),
            1
        );
        core.store
            .add_message(&conversation, "user", "Here is the missing evidence")
            .unwrap();
        assert_eq!(
            core.request_replan(&conversation, "Missing evidence")
                .unwrap()["state"],
            "requested"
        );
    }
}

#[cfg(test)]
mod authored_contract_tests {
    use super::authored_contracts;
    use serde_json::json;

    #[test]
    fn the_planner_sees_only_authored_tasks_and_fields_it_may_submit() {
        let specs = [
            json!({"id":"a","title":"A","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"g","kind":"implementation","change_kind":"code",
                "quality_gate":false,"options_for":null,
                "reviewer":{"summary":"x"},"depends_on":["a-options","b"]}),
            json!({"id":"b","title":"B","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"g","kind":"analysis","change_kind":"none","depends_on":[]}),
            json!({"id":"a-options","options_for":"a","quality_gate":false,"depends_on":[]}),
            json!({"id":"gate","quality_gate":true,"depends_on":["a"]}),
        ];
        let shown = authored_contracts(specs.iter());
        assert_eq!(shown.len(), 2);
        assert_eq!(shown[0]["depends_on"], json!(["b"]));
        for task in &shown {
            for field in ["quality_gate", "options_for", "requirement_ids", "reviewer"] {
                assert!(task.get(field).is_none(), "{field} leaked: {task}");
            }
            serde_json::from_value::<crate::lean::tasks::PlannedTask>(task.clone())
                .expect("every shown task is valid submit_plan input");
        }
    }
}
