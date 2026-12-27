use super::prompt::{PromptContext, orchestrator_prompt_text};
use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::core::orchestration::planning_context::planning_scope_context;
use crate::lean::*;

#[path = "context/audit.rs"]
mod audit;
#[path = "context/plan_view.rs"]
mod plan_view;
pub(super) use audit::PlanReportContext;

use super::super::comment_helpers::{CommentContext, comment_context};

pub(super) struct OrchestrationContext<'a> {
    conversation: &'a str,
    /// The parked turn of an earlier daemon whose answer this applies.
    recovered: Option<&'a str>,
    upto: u64,
    answered: u64,
    asked: Vec<store::Message>,
    config: Arc<Config>,
    project: PathBuf,
    comments: CommentContext,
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
    handoff: Option<serde_json::Value>,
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
    let handoff = core
        .reframing_handoff(conversation)?
        .map(|record| record.payload);
    let request = request_context(core, conversation, upto, handoff.as_ref(), recovered)?;
    let config = core.config_snapshot();
    let project = PathBuf::from(core.store.conversation(conversation)?.project);
    let view = plan_view::load(core, conversation)?;
    let interviewing = view.workflow.interviewing();
    let comments = comment_context(
        core,
        conversation,
        &request.asked,
        view.graph.first().map(|task| task.plan_id.as_str()),
        false,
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
    let scope_context = planning_scope_context(
        core,
        conversation,
        view.graph.first().map(|task| task.plan_id.as_str()),
        &view.workflow.summary,
    )?;
    let mut plan_report = if interviewing {
        None
    } else {
        core.pending_plan_report(
            conversation,
            upto,
            view.graph.first().map(|task| task.plan_id.as_str()),
        )?
    };
    if let Some(report) = &mut plan_report
        && !request
            .asked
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
        recovered,
        upto,
        answered: request.answered,
        asked: request.asked,
        config,
        project,
        comments,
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
        handoff,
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
    asked: Vec<store::Message>,
}

fn request_context(
    core: &Core,
    conversation: &str,
    upto: u64,
    handoff: Option<&serde_json::Value>,
    recovered: Option<&str>,
) -> Result<RequestContext> {
    let answered = match recovered {
        Some(turn) => core.store.delivered_before_turn(conversation, turn)?,
        None => core.store.last_orchestration_answered(conversation)?,
    };
    // A fresh handoff session saw nothing: the record covers everything up to
    // its boundary and every later message is pasted.
    if let Some(boundary) = handoff.and_then(|payload| payload["source_boundary"].as_u64()) {
        return Ok(RequestContext {
            answered,
            asked: core.asked_since(conversation, boundary, upto)?,
        });
    }
    // A resumed orchestration session already saw everything its line of
    // turns delivered; pasting those messages again would duplicate history.
    let delivered = match recovered {
        Some(_) => answered,
        None => answered.max(core.session_delivered_floor(conversation)?),
    };
    let asked = core.asked_since(conversation, delivered, upto)?;
    Ok(RequestContext { answered, asked })
}

fn turn_setup<'a>(
    conversation: &'a str,
    upto: u64,
    project: &Path,
    config: &Config,
) -> TurnSetup<'a> {
    TurnSetup {
        session_policy: SessionPolicy::Role,
        conversation,
        plan_id: None,
        role: ORCHESTRATOR.into(),
        profile: config.resolve(WorkKind::Orchestration, RoleKind::Orchestrator),
        cwd: project.to_path_buf(),
        add_dirs: vec![],

        upto_message: upto,
        review_generation: None,
    }
}

fn render_prompt(
    context: &OrchestrationContext<'_>,
    session: crate::lean::prompt_context::SessionContext,
    inputs: &mut TurnInputs,
    reframing: bool,
) -> String {
    orchestrator_prompt_text(
        PromptContext {
            project: &context.project,
            session,
            answered: context.answered,
            asked: &context.asked,
            comment_context: &context.comments,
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
    )
}

pub(super) fn ask(
    core: &Core,
    context: &OrchestrationContext<'_>,
    cancel: &AtomicBool,
) -> Result<Option<String>> {
    let mut setup = turn_setup(
        context.conversation,
        context.upto,
        &context.project,
        &context.config,
    );
    setup.plan_id = context.graph.first().map(|task| task.plan_id.clone());
    core.turn(setup, cancel, |session, inputs| {
        // A read failure leaves the ordinary instructions; dispatch still
        // enforces the gate and reports the error.
        let reframing = core
            .reframing_eligible(context.conversation)
            .unwrap_or(false);
        render_prompt(context, session, inputs, reframing)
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
