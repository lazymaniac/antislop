use super::prompt::{PromptContext, orchestrator_prompt_text, scope_section};
use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::core::orchestration::planning_context::planning_scope_context;
use crate::lean::prompt_context::SessionContext;
use crate::lean::*;
use std::cell::RefCell;

#[path = "context/audit.rs"]
mod audit;
#[path = "context/plan_view.rs"]
mod plan_view;
pub(super) use audit::PlanReportContext;

use super::super::handled::{Shown, append_history};
use super::super::request_context::{Origin, RequestContext};
use super::super::unanswered::PendingOrchestration;

pub(super) struct OrchestrationContext<'a> {
    conversation: &'a str,
    role: String,
    /// The parked turn of an earlier daemon whose answer this applies.
    recovered: Option<&'a str>,
    upto: u64,
    request: RequestContext,
    config: Arc<Config>,
    project: PathBuf,
    workflow: store::Workflow,
    interviewing: bool,
    finished_session: bool,
    offers_review_screen: bool,
    graph: Vec<Task>,
    graph_json: String,
    scope_context: Option<String>,
    decision: Option<ExecutionDecision>,
    pending_questions: Vec<serde_json::Value>,
    plan_report: Option<PlanReportContext>,
    recovery_origin: Option<String>,
    assignment: Option<store::WorkflowAssignment>,
    handoff: Option<serde_json::Value>,
}

impl OrchestrationContext<'_> {
    fn pending(&self) -> PendingOrchestration {
        PendingOrchestration {
            role: self.role.clone(),
            upto: self.upto,
            recovery_origin: self.recovery_origin.clone(),
            assignment: self.assignment.clone(),
        }
    }

    fn shown(&self) -> Shown<'_> {
        let summary = &self.workflow.summary;
        let report = self.plan_report.as_ref();
        Shown {
            scope: scope_section(self.interviewing, self.scope_context.as_deref(), summary),
            requirements: summary,
            documents: &self.request.full.comments.documents,
            decision: match &self.decision {
                Some(ExecutionDecision::Answered(answer)) => Some(answer),
                _ => None,
            },
            report: report
                .filter(|report| report.retained_results.is_some())
                .map(|report| report.handoff.message),
        }
    }
}

pub(super) enum ExecutionDecision {
    Open(crate::lean::interview::Question),
    Answered(String),
}

pub(super) fn prepare<'a>(
    core: &Core,
    conversation: &'a str,
    upto: u64,
    recovered: Option<&'a str>,
) -> Result<OrchestrationContext<'a>> {
    prepare_request(
        core,
        conversation,
        PendingOrchestration {
            role: ORCHESTRATOR.into(),
            upto,
            recovery_origin: None,
            assignment: None,
        },
        recovered,
    )
}

pub(super) fn prepare_request<'a>(
    core: &Core,
    conversation: &'a str,
    pending: PendingOrchestration,
    recovered: Option<&'a str>,
) -> Result<OrchestrationContext<'a>> {
    prepare_for(core, conversation, pending, recovered, false)
}

fn prepare_for<'a>(
    core: &Core,
    conversation: &'a str,
    pending: PendingOrchestration,
    recovered: Option<&'a str>,
    lacks_history: bool,
) -> Result<OrchestrationContext<'a>> {
    let upto = pending.upto;
    let reframing = if lacks_history {
        core.store.active_interview_reframing(conversation)?
    } else {
        core.reframing_handoff(conversation)?
    };
    let config = core.config_snapshot();
    let project = PathBuf::from(core.store.conversation(conversation)?.project);
    let view = plan_view::load(core, conversation)?;
    let interviewing = view.workflow.interviewing();
    let plan_id = view.graph.first().map(|task| task.plan_id.as_str());
    let request = RequestContext::load(
        core,
        conversation,
        &pending,
        plan_id,
        Origin {
            reframing: reframing.as_ref(),
            recovered,
        },
    )?;
    let decision = if interviewing {
        None
    } else {
        execution_decision(core, conversation, request.answered, upto)?
    };
    let pending_questions = match view.graph.first() {
        Some(task) if !interviewing => core
            .store
            .pending_plan_questions(conversation, &task.plan_id)?,
        _ => Vec::new(),
    };
    let scope_context =
        planning_scope_context(core, conversation, plan_id, &view.workflow.summary)?;
    let mut plan_report = if interviewing {
        None
    } else {
        core.pending_plan_report(conversation, upto, plan_id)?
    };
    let asked = if lacks_history {
        &request.full
    } else {
        &request.resumed
    };
    if let Some(report) = &mut plan_report
        && !asked
            .messages
            .iter()
            .any(|message| message.seq == report.handoff.message)
    {
        report.retained_results = Some(
            core.store
                .retained_plan_report(conversation, report.handoff.message)?,
        );
    }
    Ok(OrchestrationContext {
        conversation,
        role: pending.role,
        recovered,
        upto,
        request,
        config,
        project,
        interviewing,
        finished_session: core.store.has_finished_goal(conversation)?,
        offers_review_screen: core.offers_review_screen(conversation)?,
        workflow: view.workflow,
        graph: view.graph,
        graph_json: view.graph_json,
        scope_context,
        decision,
        pending_questions,
        plan_report,
        recovery_origin: pending.recovery_origin,
        assignment: pending.assignment,
        handoff: reframing.map(|record| record.payload),
    })
}

fn execution_decision(
    core: &Core,
    conversation: &str,
    answered: u64,
    upto: u64,
) -> Result<Option<ExecutionDecision>> {
    let Some(question) = core.store.latest_user_decision(conversation)? else {
        return Ok(None);
    };
    if question.id.starts_with(PLANNER_DECISION_PREFIX)
        || question.id.starts_with("scope-confirmation-")
    {
        return Ok(None);
    }
    let prefix = format!("Interview answer ({})\n", question.id);
    let response = core
        .store
        .messages_by(conversation, "user", 0)?
        .into_iter()
        .rev()
        .find(|message| message.seq <= upto && message.text.starts_with(&prefix));
    Ok(match response {
        Some(message) if message.seq <= answered => Some(ExecutionDecision::Answered(message.text)),
        Some(_) => None,
        None => Some(ExecutionDecision::Open(question)),
    })
}

fn turn_setup<'a>(context: &OrchestrationContext<'a>) -> TurnSetup<'a> {
    TurnSetup {
        session_policy: SessionPolicy::Role,
        conversation: context.conversation,
        plan_id: context.graph.first().map(|task| task.plan_id.clone()),
        role: context.role.clone(),
        profile: context
            .config
            .resolve_chain(WorkKind::Orchestration, RoleKind::Orchestrator),
        cwd: context.project.clone(),
        add_dirs: vec![],

        upto_message: context.upto,
        recovery_origin: context.recovery_origin.clone(),
        assignment: context.assignment.clone(),
        review_generation: None,
    }
}

fn render_prompt(
    core: &Core,
    context: &OrchestrationContext<'_>,
    session: SessionContext,
    inputs: &mut TurnInputs,
    reframing: bool,
) -> Result<String> {
    let request = context
        .request
        .for_session(core, context.conversation, session)?;
    let mut prompt = orchestrator_prompt_text(
        PromptContext {
            project: &context.project,
            session,
            answered: context.request.answered,
            asked: request.asked,
            retained_history: &request.retained_history,
            comment_context: request.comments,
            graph: &context.graph,
            graph_json: &context.graph_json,
            interviewing: context.interviewing,
            finished_session: context.finished_session,
            offers_review_screen: context.offers_review_screen,
            workflow: &context.workflow,
            scope_context: context.scope_context.as_deref(),
            decision: context.decision.as_ref(),
            pending_questions: &context.pending_questions,
            plan_report: context.plan_report.as_ref(),
            reframing,
            handoff: context.handoff.as_ref(),
        },
        inputs,
    );
    append_history(&request.handled, &context.shown(), &mut prompt, inputs);
    Ok(prompt)
}

pub(super) fn ask(
    core: &Core,
    answering: &RefCell<OrchestrationContext<'_>>,
    cancel: &AtomicBool,
) -> Result<Option<String>> {
    let setup = turn_setup(&answering.borrow());
    let conversation = setup.conversation;
    core.turn(setup, cancel, |session, inputs| {
        let pending = answering.borrow().pending();
        if core.has_no_earlier_context(conversation, &pending.role, session)? {
            *answering.borrow_mut() = prepare_for(core, conversation, pending, None, true)?;
        }
        // A read failure leaves the ordinary instructions; dispatch still
        // enforces the gate and reports the error.
        let reframing = core.reframing_eligible(conversation).unwrap_or(false);
        render_prompt(core, &answering.borrow(), session, inputs, reframing)
    })
}

#[path = "context/answer.rs"]
mod answer;
pub(super) fn finish(
    core: &Arc<Core>,
    context: &OrchestrationContext<'_>,
    answer: &str,
    cancel: &AtomicBool,
) -> Result<()> {
    answer::finish(core, context, answer, cancel)
}
