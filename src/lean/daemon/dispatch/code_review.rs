//! The requests of the review screen: preview a scope or a fix, read the review
//! and its findings, start, stop, continue, mark and fix, and answer the offer
//! of a review. A change returns at once, because it runs under the store's one
//! lock for retried operations.

use super::*;
use crate::lean::code_review::{
    Choices, FixCheck, Offered, Preview, Reviewed, Scope, Topic, inventory,
};
use crate::lean::core::Wanted;
use crate::lean::tasks::AgentSet;

mod pages;
mod view;
use pages::page_size;
pub(super) use pages::{page, skipped};

/// The checks for one file, or a page of files when no path is selected.
pub(super) fn files(
    context: &Context<'_>,
    conversation: &str,
    (after_path, limit): (&str, Option<usize>),
    path: Option<&str>,
    wanted: Wanted,
) -> Result<Value> {
    context.check_conversation(conversation)?;
    let review = context.core.stored_code_review(conversation)?;
    Ok(match path {
        Some(path) => {
            let checks = context.core.review_file_checks(&review, path, &wanted)?;
            json!({"checks": checks})
        }
        None => {
            let page = (after_path, page_size(limit));
            let (files, more) = context.core.review_files(&review, page, &wanted)?;
            json!({"files": files, "more": more})
        }
    })
}

pub(super) fn finding(context: &Context<'_>, conversation: &str, finding: &str) -> Result<Value> {
    let review = review_id(context, conversation)?;
    Ok(view::detail(
        &context.core.store.code_review_finding(&review, finding)?,
    ))
}

pub(super) fn agent_findings(
    context: &Context<'_>,
    conversation: &str,
    role: &str,
) -> Result<Value> {
    let review = review_id(context, conversation)?;
    let findings = context
        .core
        .store
        .code_review_agent_findings(&review, role)?;
    Ok(json!({"findings": findings.iter().map(view::row).collect::<Vec<_>>()}))
}

/// What a scope preview is kept by: the repository of its commit, which a
/// project without Git has one of per session.
fn shown_in(context: &Context<'_>, conversation: &str, commit: &str) -> Result<String> {
    context.check_conversation(conversation)?;
    let repository = context.core.snapshot_repository(conversation, commit)?;
    Ok(repository.to_string_lossy().into_owned())
}

pub(super) fn review_id(context: &Context<'_>, conversation: &str) -> Result<String> {
    context.check_conversation(conversation)?;
    context.core.stored_code_review_id(conversation)
}

pub(super) fn preview(
    context: &Context<'_>,
    conversation: &str,
    scope: Scope,
    topic: Topic,
) -> Result<Value> {
    context.check_conversation(conversation)?;
    let resolved = context.core.resolve_review_scope(conversation, &scope)?;
    let pending = context
        .core
        .pending_review_changes(conversation, &scope, &resolved)?;
    let repository = shown_in(context, conversation, &resolved.commit)?;
    let reviewed = Reviewed::new(&scope, &resolved.files).about(topic);
    let checks = inventory(&context.core.config_snapshot(), reviewed)?;
    let reply = view::preview(context.core, &resolved, pending, (topic, &checks));
    let shown = Preview { scope, resolved };
    context
        .core
        .previews
        .keep(context.client, &repository, shown);
    Ok(reply)
}

pub(super) fn suggest(
    context: &Context<'_>,
    conversation: &str,
    offered: Offered,
) -> Result<Value> {
    context.check_conversation(conversation)?;
    let found = context.core.suggest_review_scopes(conversation, offered)?;
    Ok(serde_json::to_value(found)?)
}

pub(super) fn start(
    context: &Context<'_>,
    conversation: &str,
    scope: &Scope,
    choices: Option<Choices>,
    commit: &str,
) -> Result<Value> {
    let choices = choices.unwrap_or_else(|| Choices::for_scope(scope));
    let repository = shown_in(context, conversation, commit)?;
    let previews = &context.core.previews;
    let shown = previews.shown(context.client, &repository, scope, commit)?;
    let core = context.core;
    let review = core.start_code_review(conversation, scope, &shown.resolved, choices)?;
    Ok(json!({"review": review}))
}

pub(super) fn preview_fix(context: &Context<'_>, conversation: &str) -> Result<Value> {
    context.check_conversation(conversation)?;
    Ok(match context.core.preview_fix(conversation)? {
        FixCheck::Blocked(reason) => json!({"blocked": reason}),
        FixCheck::Shown(preview) => serde_json::to_value(&*preview)?,
    })
}

/// Replies with the session that plans the fix.
pub(super) fn fix(
    context: &Context<'_>,
    conversation: &str,
    token: &str,
    agents: AgentSet,
) -> Result<Value> {
    context.check_conversation(conversation)?;
    let session = context.core.fix_findings(conversation, token, agents)?;
    Ok(json!({"conversation": session}))
}

pub(super) fn review(context: &Context<'_>, conversation: &str) -> Result<Value> {
    context.check_conversation(conversation)?;
    let found = context.core.store.code_review(conversation)?;
    match found {
        Some(review) => view::review(context.core, &review),
        None => Ok(Value::Null),
    }
}
