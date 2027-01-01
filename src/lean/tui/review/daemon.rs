//! The requests of the review screen. Each blocks, so it runs off the draw
//! loop.

use super::reply::{FileChecks, FilesPage, SkippedPage};
use super::{Asked, Failure, FindingText, Page, Preview, Read, SkippedFile};
use super::{FileCheck, FileRow, FixCheck};
use crate::lean::code_review::{Choices, FixRounds, Offered, Scope, Suggestions, Topic};
use crate::lean::daemon::{Client, ControlRequest, ConversationRequest, Request};
use crate::lean::tasks::AgentSet;
use crate::lean::tui::details::AgentFinding;
use serde::de::DeserializeOwned;
use serde_json::Value;

mod start;
pub use start::{Start, start};

/// Findings in one reply.
const PAGE: usize = 500;

const NO_LISTS: &str = "this daemon offers nothing to choose from; restart the daemon";

const UNSUPPORTED: &str =
    "this daemon does not offer code review (it lacks code_review_v1); restart the daemon";

const NO_TOPICS: &str = "this daemon does not offer security reviews; restart the daemon";

pub fn read(client: &Client, conversation: &str) -> Read {
    supported(client)?;
    let request = ConversationRequest::CodeReview {
        conversation: conversation.into(),
    };
    parsed(call(client, request)?)
}

/// An older daemon does not read the topic and would review everything.
pub fn check(
    client: &Client,
    conversation: &str,
    scope: Scope,
    topic: Topic,
) -> Result<Preview, String> {
    supported(client)?;
    let request = ConversationRequest::ResolveReviewScope {
        conversation: conversation.into(),
        scope,
        topic,
    };
    let preview: Preview = parsed(call(client, request)?)?;
    match preview.topic == topic {
        true => Ok(preview),
        false => Err(NO_TOPICS.into()),
    }
}

/// What a field of the scope can be chosen from.
pub fn suggest(
    client: &Client,
    conversation: &str,
    offered: Offered,
) -> Result<Suggestions, String> {
    require_offered(client, "review_suggestions_v1", NO_LISTS)?;
    let request = ConversationRequest::SuggestReviewScopes {
        conversation: conversation.into(),
        offered,
    };
    parsed(call(client, request)?)
}

/// The next page of the findings that changed after `after`, the last listed
/// pair of revision and number.
pub fn findings(client: &Client, conversation: &str, after: (u64, u32)) -> Result<Page, String> {
    let request = ConversationRequest::ReviewFindings {
        conversation: conversation.into(),
        after_revision: after.0,
        after_number: after.1,
        limit: Some(PAGE),
    };
    parsed(call(client, request)?)
}

/// Every listed finding of one agent of the review.
pub fn agent_findings(
    client: &Client,
    conversation: &str,
    role: &str,
) -> Result<Vec<AgentFinding>, String> {
    let request = ConversationRequest::ReviewAgentFindings {
        conversation: conversation.into(),
        role: role.into(),
    };
    parsed(call(client, request)?["findings"].take())
}

pub fn finding(client: &Client, conversation: &str, id: &str) -> Result<FindingText, String> {
    let request = ConversationRequest::ReviewFinding {
        conversation: conversation.into(),
        finding: id.into(),
    };
    parsed(call(client, request)?)
}

pub fn mark(
    client: &Client,
    conversation: &str,
    ids: Vec<String>,
    marked: bool,
) -> Result<(), String> {
    let request = ConversationRequest::MarkFindings {
        conversation: conversation.into(),
        operation_id: Some(crate::id()),
        ids,
        marked,
    };
    call(client, request).map(drop)
}

/// What a fix of the marked findings would take.
pub fn preview_fix(client: &Client, conversation: &str) -> Result<FixCheck, String> {
    let request = ConversationRequest::PreviewFix {
        conversation: conversation.into(),
    };
    parsed(call(client, request)?)
}

/// Starts the fix previewed under `token` and returns its session.
pub fn start_fix(
    client: &Client,
    conversation: &str,
    token: String,
    agents: AgentSet,
) -> Result<String, Failure> {
    let request = ConversationRequest::FixFindings {
        conversation: conversation.into(),
        operation_id: Some(crate::id()),
        token,
        agents,
    };
    let reply = act(client, request)?;
    let session = reply["conversation"].as_str().map(str::to_owned);
    session.ok_or_else(|| Failure {
        reason: "the daemon did not name the fix session".into(),
        uncertain: true,
    })
}

/// Fixes the marked findings in rounds from now on, or ends that.
pub fn set_rounds(
    client: &Client,
    conversation: &str,
    rounds: Option<FixRounds>,
) -> Result<(), String> {
    let request = ConversationRequest::SetFixRounds {
        conversation: conversation.into(),
        operation_id: Some(crate::id()),
        rounds,
    };
    call(client, request).map(drop)
}

/// Every skipped and unreadable file of the session's review.
pub fn skipped(client: &Client, conversation: &str) -> Result<Vec<SkippedFile>, String> {
    every_page(|last: Option<&SkippedFile>| {
        let request = ConversationRequest::ReviewSkipped {
            conversation: conversation.into(),
            after_path: last.map(|file| file.path.clone()).unwrap_or_default(),
            limit: Some(PAGE),
        };
        let page: SkippedPage = parsed(call(client, request)?)?;
        Ok((page.skipped, page.more))
    })
}

/// The rows of all pages. `page` reads the one after the last row so far and
/// says whether more follow.
fn every_page<T>(
    page: impl Fn(Option<&T>) -> Result<(Vec<T>, bool), String>,
) -> Result<Vec<T>, String> {
    let mut rows = Vec::new();
    loop {
        let (found, more) = page(rows.last())?;
        let more = more && !found.is_empty();
        rows.extend(found);
        if !more {
            return Ok(rows);
        }
    }
}

/// Every reviewed file the filter wants.
pub fn files(client: &Client, conversation: &str, asked: &Asked) -> Result<Vec<FileRow>, String> {
    every_page(|last: Option<&FileRow>| {
        let after = last.map(|file| file.path.clone()).unwrap_or_default();
        let request = review_files(conversation, None, after, asked);
        let page: FilesPage = parsed(call(client, request)?)?;
        Ok((page.files, page.more))
    })
}

pub fn file_checks(
    client: &Client,
    conversation: &str,
    path: String,
    asked: &Asked,
) -> Result<Vec<FileCheck>, String> {
    let request = review_files(conversation, Some(path), String::new(), asked);
    let reply: FileChecks = parsed(call(client, request)?)?;
    Ok(reply.checks)
}

fn review_files(
    conversation: &str,
    path: Option<String>,
    after_path: String,
    asked: &Asked,
) -> ConversationRequest {
    ConversationRequest::ReviewFiles {
        conversation: conversation.into(),
        after_path,
        limit: Some(PAGE),
        path,
        states: asked.states.clone(),
        text: asked.text.clone(),
    }
}

pub fn stop(client: &Client, conversation: &str) -> Result<(), String> {
    let request = ConversationRequest::StopCodeReview {
        conversation: conversation.into(),
        operation_id: Some(crate::id()),
    };
    call(client, request).map(drop)
}

/// Runs what the review is missing; in a paused session it also lifts the pause
/// when nothing else would start with it.
pub fn resume(client: &Client, conversation: &str) -> Result<(), String> {
    let request = ConversationRequest::ContinueCodeReview {
        conversation: conversation.into(),
        operation_id: Some(crate::id()),
    };
    call(client, request).map(drop)
}

/// Changes how the session's review goes on.
pub fn choose(client: &Client, conversation: &str, choices: Choices) -> Result<(), String> {
    let request = ConversationRequest::ChooseForCodeReview {
        conversation: conversation.into(),
        operation_id: Some(crate::id()),
        choices,
    };
    call(client, request).map(drop)
}

fn supported(client: &Client) -> Result<(), String> {
    require_offered(client, "code_review_v1", UNSUPPORTED)
}

/// Fails with `missing` when the daemon does not name `capability`.
fn require_offered(client: &Client, capability: &str, missing: &str) -> Result<(), String> {
    let request = Request::Control(ControlRequest::Identity);
    let identity = client.call(&request).map_err(|error| error.to_string())?;
    let offered = identity["capabilities"].as_array();
    let offered = offered.is_some_and(|all| all.iter().any(|name| name == capability));
    offered.then_some(()).ok_or_else(|| missing.to_owned())
}

/// A request that starts work, which a lost reply leaves uncertain.
fn act(client: &Client, request: ConversationRequest) -> Result<Value, Failure> {
    let reply = client.call_reporting_loss(&Request::Conversation(request));
    reply.map_err(|(reason, uncertain)| Failure { reason, uncertain })
}

fn call(client: &Client, request: ConversationRequest) -> Result<Value, String> {
    let reply = client.call(&Request::Conversation(request));
    reply.map_err(|error| error.to_string())
}

fn parsed<T: DeserializeOwned>(reply: Value) -> Result<T, String> {
    serde_json::from_value(reply).map_err(|error| format!("unreadable daemon reply: {error}"))
}
