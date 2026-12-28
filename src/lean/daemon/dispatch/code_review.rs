//! The requests of the review screen: preview a scope or a fix, read the review
//! and its findings, start, stop, continue, mark and fix, and answer the offer
//! of a review. A change returns at once, because it runs under the store's one
//! lock for retried operations.

use super::*;
use crate::lean::code_review::{Choices, FixCheck, Preview, Reviewed, Scope, inventory};
use crate::lean::core::Wanted;
use crate::lean::daemon::ConversationRequest as Q;
use crate::lean::store::CodeReview;
use crate::lean::tasks::Team;

mod pages;
mod view;
use pages::{page, page_size, skipped};

pub(super) fn route(context: &Context<'_>, request: Request) -> Result<Route> {
    route_pipeline(
        context,
        request,
        &[scopes, reviews, files, findings, runs, marks, fixes, offers],
    )
}

fn scopes(context: &Context<'_>, request: Request) -> Result<Route> {
    Ok(Route::Handled(match request {
        Request::Conversation(Q::ResolveReviewScope {
            conversation,
            scope,
        }) => preview(context, &conversation, scope)?,
        Request::Conversation(Q::StartCodeReview {
            conversation,
            operation_id: _,
            scope,
            commit,
            choices,
        }) => {
            let choices = choices.unwrap_or_else(|| Choices::for_scope(&scope));
            start(context, &conversation, (&scope, choices), &commit)?
        }
        request => return Ok(Route::Unmatched(request)),
    }))
}

fn reviews(context: &Context<'_>, request: Request) -> Result<Route> {
    Ok(Route::Handled(match request {
        Request::Conversation(Q::CodeReview { conversation }) => review(context, &conversation)?,
        Request::Conversation(Q::PreviewFix { conversation }) => {
            preview_fix(context, &conversation)?
        }
        Request::Conversation(Q::ReviewSkipped {
            conversation,
            after_path,
            limit,
        }) => skipped(context, &conversation, &after_path, limit)?,
        request => return Ok(Route::Unmatched(request)),
    }))
}

/// The checks of the file at `path`, or without one a page of the files.
fn files(context: &Context<'_>, request: Request) -> Result<Route> {
    let Request::Conversation(Q::ReviewFiles {
        conversation,
        after_path,
        limit,
        path,
        states,
        text,
    }) = request
    else {
        return Ok(Route::Unmatched(request));
    };
    let review = held(context, &conversation)?;
    let wanted = Wanted::new(states, &text);
    Ok(Route::Handled(match path {
        Some(path) => {
            let checks = context.core.review_file_checks(&review, &path, &wanted)?;
            json!({"checks": checks})
        }
        None => {
            let page = (after_path.as_str(), page_size(limit));
            let (files, more) = context.core.review_files(&review, page, &wanted)?;
            json!({"files": files, "more": more})
        }
    }))
}

fn findings(context: &Context<'_>, request: Request) -> Result<Route> {
    Ok(Route::Handled(match request {
        Request::Conversation(Q::ReviewFindings {
            conversation,
            after_revision,
            after_number,
            limit,
        }) => page(
            context,
            &conversation,
            (after_revision, after_number),
            limit,
        )?,
        Request::Conversation(Q::ReviewFinding {
            conversation,
            finding,
        }) => {
            let review = review_id(context, &conversation)?;
            view::detail(&context.core.store.code_review_finding(&review, &finding)?)
        }
        Request::Conversation(Q::ReviewAgentFindings { conversation, role }) => {
            let review = review_id(context, &conversation)?;
            let store = &context.core.store;
            let findings = store.code_review_agent_findings(&review, &role)?;
            json!({"findings": findings.iter().map(view::row).collect::<Vec<_>>()})
        }
        request => return Ok(Route::Unmatched(request)),
    }))
}

fn runs(context: &Context<'_>, request: Request) -> Result<Route> {
    match request {
        Request::Conversation(Q::StopCodeReview {
            conversation,
            operation_id: _,
        }) => {
            let review = review_id(context, &conversation)?;
            context.core.stop_code_review(&review)?;
        }
        Request::Conversation(Q::ContinueCodeReview {
            conversation,
            operation_id: _,
        }) => {
            let review = review_id(context, &conversation)?;
            context.core.continue_code_review(&review)?;
        }
        Request::Conversation(Q::ChooseForCodeReview {
            conversation,
            operation_id: _,
            choices,
        }) => {
            let review = review_id(context, &conversation)?;
            context.core.choose_for_code_review(&review, choices)?;
        }
        request => return Ok(Route::Unmatched(request)),
    }
    Ok(Route::Handled(Value::Null))
}

fn marks(context: &Context<'_>, request: Request) -> Result<Route> {
    match request {
        Request::Conversation(Q::MarkFindings {
            conversation,
            operation_id: _,
            ids,
            marked,
        }) => {
            let review = review_id(context, &conversation)?;
            context.core.mark_review_findings(&review, &ids, marked)?;
        }
        request => return Ok(Route::Unmatched(request)),
    }
    Ok(Route::Handled(Value::Null))
}

fn fixes(context: &Context<'_>, request: Request) -> Result<Route> {
    Ok(Route::Handled(match request {
        Request::Conversation(Q::FixFindings {
            conversation,
            operation_id: _,
            token,
            team,
        }) => fix(context, &conversation, &token, &team)?,
        request => return Ok(Route::Unmatched(request)),
    }))
}

fn offers(context: &Context<'_>, request: Request) -> Result<Route> {
    match request {
        Request::Conversation(Q::AnswerReviewOffer {
            conversation,
            operation_id: _,
            accept,
        }) => {
            validate_project_conversation(context.core, context.project, &conversation)?;
            context.core.answer_review_offer(&conversation, accept)?;
        }
        request => return Ok(Route::Unmatched(request)),
    }
    Ok(Route::Handled(Value::Null))
}

/// What a scope preview is kept by: the repository of its commit, which a
/// project without Git has one of per session.
fn shown_in(context: &Context<'_>, conversation: &str, commit: &str) -> Result<String> {
    validate_project_conversation(context.core, context.project, conversation)?;
    let repository = context.core.snapshot_repository(conversation, commit)?;
    Ok(repository.to_string_lossy().into_owned())
}

fn held(context: &Context<'_>, conversation: &str) -> Result<CodeReview> {
    validate_project_conversation(context.core, context.project, conversation)?;
    context.core.stored_code_review(conversation)
}

fn review_id(context: &Context<'_>, conversation: &str) -> Result<String> {
    validate_project_conversation(context.core, context.project, conversation)?;
    context.core.stored_code_review_id(conversation)
}

fn preview(context: &Context<'_>, conversation: &str, scope: Scope) -> Result<Value> {
    validate_project_conversation(context.core, context.project, conversation)?;
    let resolved = context.core.resolve_review_scope(conversation, &scope)?;
    let pending = context
        .core
        .pending_review_changes(conversation, &scope, &resolved)?;
    let repository = shown_in(context, conversation, &resolved.commit)?;
    let reviewed = Reviewed::new(&scope, &resolved.files);
    let checks = inventory(&context.core.config_snapshot(), reviewed)?;
    let reply = view::preview(context.core, &resolved, pending, &checks);
    let shown = Preview { scope, resolved };
    context
        .core
        .previews
        .keep(context.client, &repository, shown);
    Ok(reply)
}

fn start(
    context: &Context<'_>,
    conversation: &str,
    (scope, choices): (&Scope, Choices),
    commit: &str,
) -> Result<Value> {
    let repository = shown_in(context, conversation, commit)?;
    let previews = &context.core.previews;
    let shown = previews.shown(context.client, &repository, scope, commit)?;
    let core = context.core;
    let review = core.start_code_review(conversation, scope, &shown.resolved, choices)?;
    Ok(json!({"review": review}))
}

fn preview_fix(context: &Context<'_>, conversation: &str) -> Result<Value> {
    validate_project_conversation(context.core, context.project, conversation)?;
    Ok(match context.core.preview_fix(conversation)? {
        FixCheck::Blocked(reason) => json!({"blocked": reason}),
        FixCheck::Shown(preview) => serde_json::to_value(&*preview)?,
    })
}

/// Replies with the session that plans the fix.
fn fix(context: &Context<'_>, conversation: &str, token: &str, team: &str) -> Result<Value> {
    validate_project_conversation(context.core, context.project, conversation)?;
    let team = Team::parse(team)?;
    let session = context.core.fix_findings(conversation, token, team)?;
    Ok(json!({"conversation": session}))
}

fn review(context: &Context<'_>, conversation: &str) -> Result<Value> {
    validate_project_conversation(context.core, context.project, conversation)?;
    let found = context.core.store.code_review(conversation)?;
    match found {
        Some(review) => view::review(context.core, &review),
        None => Ok(Value::Null),
    }
}
