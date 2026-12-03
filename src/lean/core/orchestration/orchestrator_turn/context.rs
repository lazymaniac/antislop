use super::prompt::{PromptContext, orchestrator_prompt_text};
use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::core::orchestration::planning_context::planning_scope_context;
use crate::lean::core::orchestration::unanswered::includes_comment;
use crate::lean::prompts;
use crate::lean::*;

#[path = "context/plan_view.rs"]
mod plan_view;

#[path = "context/comments.rs"]
mod comments;
pub(super) use comments::CommentContext;
use comments::comment_context;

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
    editable_graph: bool,
    graph_json: String,
    history: Vec<store::Message>,
    scope_context: Option<String>,
    decision: Option<Option<crate::lean::interview::Question>>,
    audit_response: Option<AuditResponse>,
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
    let history = core
        .store
        .recent_messages_through(conversation, request.answered)?;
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
        comments: request.comments,
        interviewing: view.workflow.interviewing(),
        editable_graph: !view.graph.is_empty(),
        workflow: view.workflow,
        graph: view.graph,
        graph_json: view.graph_json,
        history,
        scope_context,
        decision: core.store.open_user_decision(conversation)?,
        audit_response,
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
    comments: CommentContext,
}

fn request_context(core: &Core, conversation: &str, upto: u64) -> Result<RequestContext> {
    let answered = core.store.last_orchestration_answered(conversation)?;
    let asked = core.asked_since(conversation, answered, upto)?;
    let is_comment = includes_comment(&asked);
    let open = open_comments(core, conversation, answered)?;
    let comments = comment_context(core, conversation, upto, is_comment)?;
    Ok(RequestContext {
        answered,
        asked,
        is_comment,
        open,
        comments,
    })
}

fn open_comments(core: &Core, conversation: &str, answered: u64) -> Result<Vec<Comment>> {
    Ok(core
        .store
        .comments(conversation, "open")?
        .into_iter()
        .filter(|comment| comment.message <= answered)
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
            history: &context.history,
            comment_context: &context.comments,
            editable_graph: context.editable_graph,
            graph: &context.graph,
            graph_json: &context.graph_json,
            interviewing: context.interviewing,
            workflow: &context.workflow,
            scope_context: context.scope_context.as_deref(),
            decision: context.decision.as_ref(),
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
    let action_messages: Vec<_> = context
        .asked
        .iter()
        .filter(|message| {
            message.author == "user"
                && crate::lean::daemon::SessionActionKind::from_request_text(&message.text)
                    .is_some()
        })
        .map(|message| message.seq)
        .collect();
    core.turn_inner(setup, cancel, Some(&action_messages), |session, inputs| {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::daemon::SessionActionKind;

    #[test]
    fn queued_turn_records_only_action_messages_in_its_snapshot() {
        let (_directory, core, conversation) = crate::lean::agent_tools::tests::core();
        let append = |text| core.store.add_message(&conversation, "user", text).unwrap();
        let included = append(SessionActionKind::CreatePr.request_text());
        let cutoff = append("Which checks passed?");
        let mut context = prepare(&core, &conversation, cutoff.seq).unwrap();
        append(SessionActionKind::CreatePr.request_text());

        // Force profile resolution to fail after journaling, before launching a CLI.
        Arc::make_mut(&mut context.config).profiles.clear();
        assert!(
            ask(&core, &context, &AtomicBool::new(false))
                .unwrap()
                .is_none()
        );
        let events = core.store.events_since(&conversation, 0, 100).unwrap();
        let queued = events
            .iter()
            .find(|event| event.kind == "turn_queued")
            .unwrap();
        assert_eq!(queued.payload["action_messages"], json!([included.seq]));
    }
}
