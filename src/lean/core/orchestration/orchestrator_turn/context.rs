use super::prompt::{PromptContext, orchestrator_prompt_text};
use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::core::orchestration::planning_context::planning_scope_context;
use crate::lean::prompt_context::SessionContext;
use crate::lean::*;

#[path = "context/audit.rs"]
mod audit;
#[path = "context/plan_view.rs"]
mod plan_view;
pub(super) use audit::PlanReportContext;

use super::super::comment_helpers::{CommentContext, comment_context};
use super::super::unanswered::PendingOrchestration;

pub(super) struct OrchestrationContext<'a> {
    conversation: &'a str,
    role: String,
    upto: u64,
    answered: u64,
    asked_full: Vec<store::Message>,
    asked_resumed: Vec<store::Message>,
    retained_history: Vec<store::Message>,
    config: Arc<Config>,
    project: PathBuf,
    comments_full: CommentContext,
    comments_resumed: CommentContext,
    workflow: store::Workflow,
    interviewing: bool,
    graph: Vec<Task>,
    graph_json: String,
    scope_context: Option<String>,
    decision: Option<ExecutionDecision>,
    pending_questions: Vec<serde_json::Value>,
    plan_report: Option<PlanReportContext>,
    recovery_origin: Option<String>,
    assignment: Option<store::WorkflowAssignment>,
}

pub(super) enum ExecutionDecision {
    Open(crate::lean::interview::Question),
    Answered(String),
}

pub(super) fn prepare<'a>(
    core: &Core,
    conversation: &'a str,
    upto: u64,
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
    )
}

pub(super) fn prepare_request<'a>(
    core: &Core,
    conversation: &'a str,
    pending: PendingOrchestration,
) -> Result<OrchestrationContext<'a>> {
    let upto = pending.upto;
    let request = request_context(core, conversation, &pending)?;
    let config = core.config_snapshot();
    let project = PathBuf::from(core.store.conversation(conversation)?.project);
    let view = plan_view::load(core, conversation)?;
    let interviewing = view.workflow.interviewing();
    let plan_id = view.graph.first().map(|task| task.plan_id.as_str());
    let comments_full = comment_context(core, conversation, &request.asked_full, plan_id, false)?;
    let comments_resumed =
        comment_context(core, conversation, &request.asked_resumed, plan_id, false)?;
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
    if let Some(report) = &mut plan_report
        && !request
            .asked_resumed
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
        upto,
        answered: request.answered,
        asked_full: request.asked_full,
        asked_resumed: request.asked_resumed,
        retained_history: request.retained_history,
        config,
        project,
        comments_full,
        comments_resumed,
        interviewing,
        workflow: view.workflow,
        graph: view.graph,
        graph_json: view.graph_json,
        scope_context,
        decision,
        pending_questions,
        plan_report,
        recovery_origin: pending.recovery_origin,
        assignment: pending.assignment,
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

struct RequestContext {
    answered: u64,
    asked_full: Vec<store::Message>,
    asked_resumed: Vec<store::Message>,
    retained_history: Vec<store::Message>,
}

fn request_context(
    core: &Core,
    conversation: &str,
    pending: &PendingOrchestration,
) -> Result<RequestContext> {
    let answered = core.store.last_orchestration_answered(conversation)?;
    let asked_full = core.asked_since(conversation, answered, pending.upto)?;
    let asked_resumed = core.asked_of_resumed_session(conversation, answered, pending)?;
    let retained_history = core.retained_history_before(conversation, answered)?;
    Ok(RequestContext {
        answered,
        asked_full,
        asked_resumed,
        retained_history,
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
            .resolve(WorkKind::Orchestration, RoleKind::Orchestrator),
        cwd: context.project.clone(),
        add_dirs: vec![],

        upto_message: context.upto,
        recovery_origin: context.recovery_origin.clone(),
        assignment: context.assignment.clone(),
    }
}

fn render_prompt(
    context: &OrchestrationContext<'_>,
    session: SessionContext,
    inputs: &mut TurnInputs,
) -> String {
    let (asked, comments, retained_history) = if session.fresh() {
        (
            context.asked_full.as_slice(),
            &context.comments_full,
            context.retained_history.as_slice(),
        )
    } else {
        (
            context.asked_resumed.as_slice(),
            &context.comments_resumed,
            &[][..],
        )
    };
    orchestrator_prompt_text(
        PromptContext {
            project: &context.project,
            session,
            answered: context.answered,
            asked,
            retained_history,
            comment_context: comments,
            graph: &context.graph,
            graph_json: &context.graph_json,
            interviewing: context.interviewing,
            workflow: &context.workflow,
            scope_context: context.scope_context.as_deref(),
            decision: context.decision.as_ref(),
            pending_questions: &context.pending_questions,
            plan_report: context.plan_report.as_ref(),
        },
        inputs,
    )
}

pub(super) fn ask(
    core: &Core,
    context: &OrchestrationContext<'_>,
    cancel: &AtomicBool,
) -> Result<Option<String>> {
    let setup = turn_setup(context);
    core.turn(setup, cancel, |session, inputs| {
        render_prompt(context, session, inputs)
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
