use super::*;
use crate::lean::core::Wanted;

pub(super) fn route(context: &Context<'_>, request: ConversationRequest) -> Result<Value> {
    use ConversationRequest::*;
    let core = context.core;
    Ok(match request {
        AddSource { conversation, text } => {
            context.check_conversation(&conversation)?;
            json!(core.store.register_source(&conversation, &text)?)
        }
        GetSource {
            conversation,
            source_id,
        } => {
            context.check_conversation(&conversation)?;
            json!({"text":core.store.source_text(&conversation,&source_id)?})
        }
        SendToAgent { message } => {
            context.check_conversation(&message.conversation)?;
            if let Some(plan) = &message.plan {
                validate_conversation_plan(core, &message.conversation, plan)?;
            }
            core.send_to_agent(&message)?
        }
        Send {
            conversation,
            text,
            to,
            images,
            ..
        } => {
            context.check_conversation(&conversation)?;
            send(core, &conversation, &text, to.as_deref(), images)?
        }
        CommentStatus {
            conversation,
            id,
            status,
        } => {
            context.check_conversation(&conversation)?;
            json!(core.set_comment(&conversation, id, &status)?)
        }
        Comments {
            conversation,
            plan,
            status,
        } => comments(context, conversation, plan, status)?,
        Comment {
            conversation,
            operation_id,
            plan,
            target,
            text,
            round,
            run,
            diff_revision,
        } => comment_at(
            context,
            conversation,
            operation_id,
            plan,
            target,
            text,
            round,
            run,
            diff_revision,
        )?,
        ReviewComments {
            conversation, plan, ..
        } => {
            context.check_conversation(&conversation)?;
            validate_conversation_plan(core, &conversation, &plan)?;
            json!(core.review_comments(&conversation, &plan)?)
        }
        ChangeTask {
            conversation,
            plan,
            task,
            change,
            text,
            ..
        } => {
            context.check_conversation(&conversation)?;
            validate_conversation_plan(core, &conversation, &plan)?;
            json!(core.change_task(&conversation, &plan, task.as_deref(), change, &text)?)
        }
        // The lease itself changed before routing.
        TakeControl { conversation } => {
            context.check_conversation(&conversation)?;
            Value::Null
        }
        SetApprovalMode { conversation, mode } => {
            context.check_conversation(&conversation)?;
            core.set_approval_mode(&conversation, &mode)?;
            Value::Null
        }
        AnswerApproval {
            conversation,
            request,
            choice,
            ..
        } => {
            context.check_conversation(&conversation)?;
            core.answer_approval(&conversation, &request, &choice)?;
            Value::Null
        }
        ChooseAgents {
            conversation,
            agents,
        } => {
            context.check_conversation(&conversation)?;
            planning::choose_agents(core, &conversation, &agents)?
        }
        RestartOrchestrator { conversation, .. } => {
            context.check_conversation(&conversation)?;
            core.restart_orchestrator(&conversation)?;
            json!("resuming the orchestrator in the same session")
        }
        Cancel {
            conversation,
            revision_token,
            ..
        } => {
            context.check_conversation(&conversation)?;
            planning::check_revision(revision_token.as_deref(), || {
                core.conversation_revision_token(&conversation)
            })?;
            core.cancel(&conversation);
            Value::Null
        }
        Pause {
            conversation,
            paused,
        } => {
            context.check_conversation(&conversation)?;
            core.pause(&conversation, paused)?;
            Value::Null
        }
        Plans {
            conversation,
            offset,
            limit,
        } => {
            context.check_conversation(&conversation)?;
            json!(core.plans(&conversation, offset.unwrap_or(0), limit.unwrap_or(50))?)
        }
        Plan { conversation, plan } => {
            context.check_conversation(&conversation)?;
            validate_conversation_plan(core, &conversation, &plan)?;
            json!(core.plan_history(&conversation, &plan)?)
        }
        RevisePlan {
            conversation,
            operation_id,
            revision,
            request_ai_review,
        } => {
            context.check_conversation(&conversation)?;
            validate_conversation_plan(core, &conversation, &revision.plan)?;
            let key = operation_id
                .filter(|id| !id.is_empty())
                .unwrap_or_else(crate::id);
            core.apply_user_revision(&conversation, &key, *revision, request_ai_review)?
        }
        Reject {
            conversation,
            plan,
            reason,
            revision_token,
            ..
        } => {
            context.check_conversation(&conversation)?;
            planning::check_plan(core, &conversation, &plan, revision_token.as_deref())?;
            core.reject_plan(&conversation, &plan, reason.as_deref())?;
            Value::Null
        }
        Resume {
            conversation,
            plan,
            revision_token,
            ..
        } => {
            context.check_conversation(&conversation)?;
            require(
                core.store.pending_scope_revision(&plan)?.is_none() || revision_token.is_some(),
                "scope amendment acceptance requires its reviewed revision_token",
            )?;
            planning::check_plan(core, &conversation, &plan, revision_token.as_deref())?;
            json!(core.resume_plan(&conversation, &plan)?.len())
        }
        Recover(req) => {
            context.check_task(Some(&req.conversation), &req.plan, &req.task)?;
            json!(core.recover_task(req)?)
        }
        Task {
            conversation,
            plan,
            id,
        } => {
            context.check_task(conversation.as_deref(), &plan, &id)?;
            json!(core.task(&plan, &id)?)
        }
        TaskChecks {
            conversation,
            plan,
            id,
        } => {
            context.check_task(conversation.as_deref(), &plan, &id)?;
            json!(core.task_checks(&plan, &id)?)
        }
        Diff {
            conversation,
            plan,
            id,
        } => {
            context.check_task(Some(&conversation), &plan, &id)?;
            core.diff(&conversation, &plan, &id)?
        }
        Review {
            conversation,
            plan,
            id,
            revision_token,
        } => {
            context.check_conversation(&conversation)?;
            planning::check_revision(revision_token.as_deref(), || {
                core.diff_revision_token(&conversation, &plan, &id)
            })?;
            validate_conversation_plan(core, &conversation, &plan)?;
            validate_plan_task(core, &plan, &id)?;
            core.review_change(&conversation, &plan, &id)?;
            Value::Null
        }
        ResolveReviewScope {
            conversation,
            scope,
            topic,
        } => code_review::preview(context, &conversation, scope, topic)?,
        SuggestReviewScopes {
            conversation,
            offered,
        } => code_review::suggest(context, &conversation, offered)?,
        StartCodeReview {
            conversation,
            scope,
            commit,
            choices,
            ..
        } => code_review::start(context, &conversation, &scope, choices, &commit)?,
        CodeReview { conversation } => code_review::review(context, &conversation)?,
        PreviewFix { conversation } => code_review::preview_fix(context, &conversation)?,
        ReviewSkipped {
            conversation,
            after_path,
            limit,
        } => code_review::skipped(context, &conversation, &after_path, limit)?,
        ReviewFiles {
            conversation,
            after_path,
            limit,
            path,
            states,
            text,
        } => code_review::files(
            context,
            &conversation,
            (&after_path, limit),
            path.as_deref(),
            Wanted::new(states, &text),
        )?,
        ReviewFindings {
            conversation,
            after_revision,
            after_number,
            limit,
        } => code_review::page(
            context,
            &conversation,
            (after_revision, after_number),
            limit,
        )?,
        ReviewFinding {
            conversation,
            finding,
        } => code_review::finding(context, &conversation, &finding)?,
        ReviewAgentFindings { conversation, role } => {
            code_review::agent_findings(context, &conversation, &role)?
        }
        StopCodeReview { conversation, .. } => {
            core.stop_code_review(&code_review::review_id(context, &conversation)?)?;
            Value::Null
        }
        ContinueCodeReview { conversation, .. } => {
            core.continue_code_review(&code_review::review_id(context, &conversation)?)?;
            Value::Null
        }
        RestartReviewAgent {
            conversation, role, ..
        } => {
            context.check_conversation(&conversation)?;
            json!(core.restart_review_agent(&conversation, &role)?)
        }
        ChooseForCodeReview {
            conversation,
            choices,
            ..
        } => {
            core.choose_for_code_review(&code_review::review_id(context, &conversation)?, choices)?;
            Value::Null
        }
        MarkFindings {
            conversation,
            ids,
            marked,
            ..
        } => {
            core.mark_review_findings(
                &code_review::review_id(context, &conversation)?,
                &ids,
                marked,
            )?;
            Value::Null
        }
        FixFindings {
            conversation,
            token,
            agents,
            ..
        } => code_review::fix(context, &conversation, &token, agents)?,
        SetFixRounds {
            conversation,
            rounds,
            ..
        } => {
            context.check_conversation(&conversation)?;
            core.set_fix_rounds(&conversation, rounds.as_ref())?;
            Value::Null
        }
        AnswerReviewOffer {
            conversation,
            accept,
            ..
        } => {
            context.check_conversation(&conversation)?;
            core.answer_review_offer(&conversation, accept)?;
            Value::Null
        }
    })
}

fn send(
    core: &Arc<Core>,
    conversation: &str,
    text: &str,
    to: Option<&str>,
    images: Vec<String>,
) -> Result<Value> {
    if images.is_empty() {
        return core.submit_addressed(conversation, text, to);
    }
    require(
        to.is_none(),
        "image attachments can only be sent to the orchestrator",
    )?;
    let paths = images.into_iter().map(PathBuf::from).collect::<Vec<_>>();
    Ok(json!(
        core.send_with_images(conversation, text, &paths)?.seq
    ))
}

fn comments(
    context: &Context<'_>,
    conversation: String,
    plan: Option<String>,
    status: Option<String>,
) -> Result<Value> {
    context.check_conversation(&conversation)?;
    if let Some(plan) = &plan {
        validate_conversation_plan(context.core, &conversation, plan)?;
    }
    let filter = comment_status_filter(status.as_deref());
    let comments = load_comments(context.core, &conversation, plan.as_deref(), filter)?;
    decorate_comment_scopes(context.core, &conversation, comments)
}

fn comment_status_filter(status: Option<&str>) -> Option<&str> {
    match status {
        Some(status) if status.eq_ignore_ascii_case("all") => None,
        Some(status) => Some(status),
        None => Some("open"),
    }
}

fn load_comments(
    core: &Core,
    conversation: &str,
    plan: Option<&str>,
    status: Option<&str>,
) -> Result<Vec<super::super::super::store::Comment>> {
    match plan {
        Some(plan) => core.store.comments_by_plan(conversation, plan, status),
        None => core.store.comments_all(conversation, status),
    }
}

fn decorate_comment_scopes(
    core: &Core,
    conversation: &str,
    comments: Vec<impl serde::Serialize>,
) -> Result<Value> {
    let mut values = serde_json::to_value(comments)?;
    if let Some(values) = values.as_array_mut() {
        for comment in values {
            let scope = core
                .store
                .comment_scope(conversation, comment["id"].as_u64().unwrap_or(0))?;
            comment["round"] = scope["round"].clone();
            comment["run"] = scope["run"].clone();
        }
    }
    Ok(values)
}

#[allow(clippy::too_many_arguments)]
fn comment_at(
    context: &Context<'_>,
    conversation: String,
    operation_id: Option<String>,
    plan: Option<String>,
    target: String,
    text: String,
    round: Option<u32>,
    run: Option<String>,
    diff_revision: Option<String>,
) -> Result<Value> {
    context.check_conversation(&conversation)?;
    if let Some(plan) = &plan {
        validate_conversation_plan(context.core, &conversation, plan)?;
    }
    if let Some(run) = &run {
        context
            .core
            .store
            .assert_comment_run(&conversation, plan.as_deref(), &target, run)?;
    }
    if diff_revision.is_none() {
        validate_round_comment(context.core, plan.as_deref(), &target, round)?;
    } else {
        require(
            target.starts_with("diff:") && plan.is_some() && round.is_some(),
            "a diff revision requires a diff target, plan, and round",
        )?;
    }
    Ok(json!(context.core.comment_at_with_diff_revision(
        &conversation,
        operation_id.as_deref(),
        plan.as_deref(),
        &target,
        &text,
        round,
        run.as_deref(),
        diff_revision.as_deref()
    )?))
}

fn validate_round_comment(
    core: &Core,
    plan: Option<&str>,
    target: &str,
    round: Option<u32>,
) -> Result<()> {
    let Some(round) = round else { return Ok(()) };
    let plan = plan.ok_or_else(|| Error::Invalid("round comment requires a plan".into()))?;
    let (role, id) = target
        .split_once(':')
        .ok_or_else(|| Error::Invalid("round comment requires a task".into()))?;
    require(
        matches!(role, "worker" | "reviewer" | "check" | "diff"),
        "round comment requires a task",
    )?;
    let id = id.split(':').next().unwrap_or(id);
    let task = core
        .store
        .task_in_plan_by_id(plan, id)?
        .ok_or_else(|| Error::Invalid("comment task is outside this plan".into()))?;
    core.store
        .task_round_with_references(&task.id, round, true)?;
    Ok(())
}
