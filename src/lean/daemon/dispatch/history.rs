use super::*;

pub(super) fn route(context: &Context<'_>, request: HistoryRequest) -> Result<Value> {
    use HistoryRequest::*;
    let core = context.core;
    Ok(match request {
        TaskRounds {
            conversation,
            plan,
            id,
        } => {
            check_task_history(context, &conversation, &plan, &id)?;
            json!(core.store.task_rounds(&id)?)
        }
        TaskRound {
            conversation,
            plan,
            id,
            round,
            references,
        } => {
            check_task_history(context, &conversation, &plan, &id)?;
            core.store.task_round_with_config(
                &id,
                round,
                references.unwrap_or(false),
                Some(&core.config_snapshot()),
            )?
        }
        HistoryContent {
            conversation,
            owner,
            offset,
        } => {
            context.check_conversation(&conversation)?;
            json!(core.store.history_content(&conversation, &owner, offset)?)
        }
        HistoryMessages {
            conversation,
            scope,
            after,
            limit,
        } => {
            context.check_conversation(&conversation)?;
            core.store
                .history_messages(&conversation, &scope, after, limit.unwrap_or(100))?
        }
        History {
            conversation,
            after,
            limit,
        } => {
            context.check_conversation(&conversation)?;
            json!(core.history(&conversation, after, limit)?)
        }
        Mail { conversation } => {
            context.check_conversation(&conversation)?;
            json!(core.store.mail(&conversation)?)
        }
        Events {
            conversation,
            after,
            wait_ms,
        } => handle_events(context, &conversation, after, wait_ms, None)?,
        EventsPaged {
            conversation,
            after,
            wait_ms,
            limit,
        } => handle_events(context, &conversation, after, wait_ms, limit)?,
    })
}

fn check_task_history(
    context: &Context<'_>,
    conversation: &str,
    plan: &str,
    id: &str,
) -> Result<()> {
    context.check_conversation(conversation)?;
    validate_conversation_plan(context.core, conversation, plan)?;
    require(
        uuid::Uuid::parse_str(id).is_ok(),
        "task history requires a task UUID",
    )?;
    validate_plan_task(context.core, plan, id)
}

pub(super) fn session(context: &Context<'_>, request: SessionRequest) -> Result<Value> {
    use SessionRequest::*;
    let core = context.core;
    Ok(match request {
        CompletionAction {
            conversation,
            completion,
            action,
            operation_id,
        } => {
            context.check_conversation(&conversation)?;
            let receipt = core.store.queue_completion_action(
                &conversation,
                completion,
                action,
                &operation_id,
            )?;
            // A previous daemon can stop after committing the receipt but
            // before waking the orchestrator.
            core.wake(&conversation);
            json!(receipt)
        }
        SessionAction {
            conversation,
            action,
        } => session_action(context, &conversation, action).unwrap_or_else(|error| {
            json!(SessionActionResult::Failed {
                details: error.to_string()
            })
        }),
        ResultDocuments { conversation } => {
            context.check_conversation(&conversation)?;
            json!(core.store.result_documents(&conversation)?)
        }
        ResultDocumentContent {
            conversation,
            id,
            offset,
        } => {
            context.check_conversation(&conversation)?;
            json!(
                core.store
                    .result_document_chunk(&conversation, &id, offset)?
            )
        }
        RunContext { conversation, turn } => {
            context.check_conversation(&conversation)?;
            json!(core.store.run_context(&conversation, &turn)?)
        }
        SessionEvents {
            conversation,
            turn,
            after,
            limit,
            include_messages,
        } => {
            context.check_conversation(&conversation)?;
            let mut page = core.store.session_events_with_messages(
                &conversation,
                &turn,
                after,
                limit.unwrap_or(100),
                include_messages.unwrap_or(true),
            )?;
            if after == 0 {
                page["questions"] = json!(core.store.turn_question_history(&conversation, &turn)?);
            }
            page
        }
        SessionContent {
            conversation,
            event,
            field,
            offset,
        } => {
            context.check_conversation(&conversation)?;
            json!(
                core.store
                    .session_content(&conversation, event, &field, offset)?
            )
        }
        Sessions { conversation } => {
            context.check_conversation(&conversation)?;
            json!(core.sessions(&conversation)?)
        }
        DeleteSession {
            conversation,
            discard,
        } => {
            context.check_conversation(&conversation)?;
            json!({"kept_branch": core.delete_session(&conversation, discard)?})
        }
    })
}

fn session_action(
    context: &Context<'_>,
    conversation: &str,
    action: SessionActionKind,
) -> Result<Value> {
    let core = context.core;
    context.check_conversation(conversation)?;
    let completed: bool = core.store.db().query_row(
                "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id=?1 AND kind='session_completed' AND json_extract(payload,'$.cleanup_complete')=1)",
                [conversation],
                |row| row.get(0),
            )?;
    require(completed, "session actions require a completed session")?;
    let message = core
        .store
        .add_message(conversation, "user", action.request_text())?;
    core.wake(conversation);
    Ok(json!(SessionActionResult::Queued {
        message: message.seq,
    }))
}

fn handle_events(
    context: &Context<'_>,
    conversation: &str,
    after: u64,
    wait_ms: u64,
    limit: Option<usize>,
) -> Result<Value> {
    context.check_conversation(conversation)?;
    let events = wait_for_events(context.core, conversation, after, wait_ms, limit)?;
    events_result(context.core, conversation, after, events)
}

fn wait_for_events(
    core: &Arc<Core>,
    conversation: &str,
    after: u64,
    wait_ms: u64,
    limit: Option<usize>,
) -> Result<Vec<super::super::super::store::Event>> {
    let limit = limit.unwrap_or(EVENTS_PER_REPLY).min(EVENTS_PER_REPLY);
    let deadline = Instant::now() + Duration::from_millis(wait_ms).min(LONGEST_WAIT);
    loop {
        let events = core
            .store
            .events_since_budget(conversation, after, limit, REPLY_BYTES)?;
        if !events.is_empty() || Instant::now() >= deadline {
            let take = reply_event_count(&events, REPLY_BYTES);
            return Ok(events.into_iter().take(take).collect());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn events_result(
    core: &Arc<Core>,
    conversation: &str,
    after: u64,
    events: Vec<super::super::super::store::Event>,
) -> Result<Value> {
    let (oldest_seq, latest_seq, total) = core.store.event_bounds(conversation)?;
    let next_after = events.last().map(|event| event.seq);
    let has_more = next_after.is_some_and(|last_seq| last_seq < latest_seq);
    let history_unavailable = total > 0
        && (after > latest_seq || (oldest_seq > 1 && after < oldest_seq.saturating_sub(1)));
    let activity = core.native.activity(conversation);
    Ok(json!({
        "events": events,
        "execution_queue": core.execution.queued_role_ranks(conversation),
        "doing": activity.doing,
        "quiet_since": activity.quiet_since,
        "changes": core.change_stats(conversation),
        "idle": core.frontend_idle(conversation, after)?,
        "has_more": has_more,
        "history_unavailable": history_unavailable,
        "oldest_seq": oldest_seq,
        "latest_seq": latest_seq,
        "total": total,
    }))
}
