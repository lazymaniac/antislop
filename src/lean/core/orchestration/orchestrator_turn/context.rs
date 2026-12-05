use super::prompt::{PromptContext, orchestrator_prompt_text};
use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::core::orchestration::planning_context::planning_scope_context;
use crate::lean::core::orchestration::unanswered::includes_comment;
use crate::lean::prompts;
use crate::lean::*;

#[path = "context/plan_view.rs"]
mod plan_view;

use super::super::comment_helpers::{CommentContext, comment_context};

pub(super) struct OrchestrationContext<'a> {
    conversation: &'a str,
    upto: u64,
    answered: u64,
    asked: Vec<store::Message>,
    is_comment: bool,
    config: Arc<Config>,
    project: PathBuf,
    open: Vec<Comment>,
    comments: CommentContext,
    workflow: store::Workflow,
    interviewing: bool,
    graph: Vec<Task>,
    graph_json: String,
    scope_context: Option<String>,
    decision: Option<ExecutionDecision>,
    pending_questions: Vec<serde_json::Value>,
    audit_response: Option<AuditResponse>,
}

pub(super) enum ExecutionDecision {
    Open(crate::lean::interview::Question),
    Answered(String),
}

pub(super) struct AuditResponse {
    pub(super) approved: bool,
    pub(super) findings: Vec<serde_json::Value>,
    pub(super) error: Option<String>,
    pub(super) audit_ref: Option<String>,
    /// Runtime reminders already sent for this report.
    pub(super) reminders: usize,
}

/// Starts every reminder the runtime sends for an unanswered audit report.
pub(super) const AUDIT_REMINDER: &str = prompts::AUDIT_REMINDER;

pub(super) fn prepare<'a>(
    core: &Core,
    conversation: &'a str,
    upto: u64,
) -> Result<OrchestrationContext<'a>> {
    let request = request_context(core, conversation, upto)?;
    let config = core.config_snapshot();
    let project = PathBuf::from(core.store.conversation(conversation)?.project);
    let view = plan_view::load(core, conversation)?;
    let interviewing = view.workflow.interviewing();
    let comments = comment_context(
        core,
        conversation,
        upto,
        request
            .is_comment
            .then_some(prompts::APPEND_COMMENT_INSTRUCTIONS),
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
    let audit_response = audit_response(core, conversation)?;
    Ok(OrchestrationContext {
        conversation,
        upto,
        answered: request.answered,
        asked: request.asked,
        is_comment: request.is_comment,
        config,
        project,
        open: request.open,
        comments,
        interviewing,
        workflow: view.workflow,
        graph: view.graph,
        graph_json: view.graph_json,
        scope_context,
        decision,
        pending_questions,
        audit_response,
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

fn audit_response(core: &Core, conversation: &str) -> Result<Option<AuditResponse>> {
    let reports = core.store.messages_by(conversation, RUNTIME, 0)?;
    let Some(report) = reports
        .iter()
        .rev()
        .find(|message| message.text.contains("## Independent audit"))
    else {
        return Ok(None);
    };
    if core
        .store
        .messages_by(conversation, ORCHESTRATOR, report.seq)?
        .last()
        .is_some()
    {
        return Ok(None);
    }
    let reminders = core
        .store
        .messages_by(conversation, RUNTIME, report.seq)?
        .iter()
        .filter(|message| message.text.starts_with(AUDIT_REMINDER))
        .count();
    let Some(event) = core.store.latest_audit_event(conversation)? else {
        return Ok(Some(AuditResponse {
            approved: false,
            findings: Vec::new(),
            error: Some("the auditor report has no persisted audit verdict".into()),
            audit_ref: None,
            reminders,
        }));
    };
    Ok(Some(AuditResponse {
        approved: event.payload["approved"].as_bool().unwrap_or(false),
        findings: event.payload["findings"]
            .as_array()
            .cloned()
            .unwrap_or_default(),
        error: event.payload["error"].as_str().map(str::to_owned),
        audit_ref: Some(format!("audit:{}", event.seq)),
        reminders,
    }))
}

struct RequestContext {
    answered: u64,
    asked: Vec<store::Message>,
    is_comment: bool,
    open: Vec<Comment>,
}

fn request_context(core: &Core, conversation: &str, upto: u64) -> Result<RequestContext> {
    let answered = core.store.last_orchestration_answered(conversation)?;
    let asked = core.asked_since(conversation, answered, upto)?;
    let is_comment = includes_comment(&asked);
    let open = open_comments(core, conversation, answered)?;
    Ok(RequestContext {
        answered,
        asked,
        is_comment,
        open,
    })
}

fn open_comments(core: &Core, conversation: &str, answered: u64) -> Result<Vec<Comment>> {
    Ok(core
        .store
        .comments(conversation, "open")?
        .into_iter()
        .filter(|comment| {
            comment.message <= answered
                && !super::super::comment_helpers::is_plan_target(&comment.target)
        })
        .collect())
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
    }
}

fn render_prompt(
    context: &OrchestrationContext<'_>,
    session: crate::lean::prompt_context::SessionContext,
    inputs: &mut TurnInputs,
) -> String {
    orchestrator_prompt_text(
        PromptContext {
            project: &context.project,
            session,
            answered: context.answered,
            asked: &context.asked,
            open: &context.open,
            comment_context: &context.comments,
            graph: &context.graph,
            graph_json: &context.graph_json,
            interviewing: context.interviewing,
            workflow: &context.workflow,
            scope_context: context.scope_context.as_deref(),
            decision: context.decision.as_ref(),
            pending_questions: &context.pending_questions,
            audit_response: context.audit_response.as_ref(),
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
