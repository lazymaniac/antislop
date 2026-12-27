//! The requests of the review screen. Each blocks, so it runs off the draw
//! loop.

use super::reply::{FileChecks, FilesPage, SkippedPage};
use super::{Asked, Failure, FindingText, Page, Preview, Read, SkippedFile, Started};
use super::{FileCheck, FileRow, FixCheck};
use crate::lean::code_review::{CHECK_SCOPE_AGAIN, Scope, another_session_can};
use crate::lean::daemon::{Client, ControlRequest, ConversationRequest, Request, SessionRequest};
use crate::lean::tasks::Team;
use crate::lean::tui::workspace::new_session;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::path::PathBuf;

/// Findings in one reply.
const PAGE: usize = 500;

const UNSUPPORTED: &str =
    "this daemon does not offer code review (it lacks code_review_v1); restart the daemon";

pub fn read(client: &Client, conversation: &str) -> Read {
    supported(client)?;
    let request = ConversationRequest::CodeReview {
        conversation: conversation.into(),
    };
    parsed(call(client, request)?)
}

pub fn check(client: &Client, conversation: &str, scope: Scope) -> Result<Preview, String> {
    supported(client)?;
    let request = ConversationRequest::ResolveReviewScope {
        conversation: conversation.into(),
        scope,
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
    team: Team,
) -> Result<String, Failure> {
    let request = ConversationRequest::FixFindings {
        conversation: conversation.into(),
        operation_id: Some(crate::id()),
        token,
        team: team.name().into(),
    };
    let reply = act(client, request)?;
    let session = reply["conversation"].as_str().map(str::to_owned);
    session.ok_or_else(|| Failure {
        reason: "the daemon did not name the fix session".into(),
        uncertain: true,
    })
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

/// Starts in `conversation`, or in a new session when that one cannot take a
/// review.
pub fn start(
    client: &Client,
    conversation: &str,
    scope: Scope,
    commit: String,
) -> Result<Started, Failure> {
    match start_in(client, conversation, scope.clone(), &commit) {
        Ok(()) => Ok(read_back(client, None, conversation.to_owned(), None)),
        Err(failure) if another_session_can(&failure.reason) => {
            let project = project_of(client, conversation).map_err(Failure::refused)?;
            start_elsewhere(client, project, scope, commit)
        }
        Err(failure) => Err(failure),
    }
}

/// The project the daemon lists for a session, which may be another linked
/// worktree than the one on screen.
fn project_of(client: &Client, conversation: &str) -> Result<PathBuf, String> {
    let request = Request::Control(ControlRequest::Conversations);
    let list = client.call(&request).map_err(|error| error.to_string())?;
    let mut sessions = list.as_array().into_iter().flatten();
    let asked = sessions.find(|session| session["id"] == conversation);
    let project = asked.and_then(|session| session["project"].as_str());
    let unlisted = || "the daemon does not list this session".to_owned();
    project.map(PathBuf::from).ok_or_else(unlisted)
}

/// Starts in a session made for it. A refusal removes that session again. It
/// is kept after a lost reply, because the review may run there, and when it has
/// to check the scope itself: without Git only the session that previewed can
/// start.
fn start_elsewhere(
    client: &Client,
    project: PathBuf,
    scope: Scope,
    commit: String,
) -> Result<Started, Failure> {
    let conversation = new_session(client, &project).map_err(Failure::refused)?;
    let failed = match start_in(client, &conversation, scope, &commit) {
        Ok(()) => None,
        Err(failure) if failure.uncertain || failure.reason == CHECK_SCOPE_AGAIN => Some(failure),
        Err(failure) => {
            discard(client, conversation);
            return Err(failure);
        }
    };
    Ok(read_back(client, Some(project), conversation, failed))
}

fn read_back(
    client: &Client,
    moved_to: Option<PathBuf>,
    conversation: String,
    failed: Option<Failure>,
) -> Started {
    let review = read(client, &conversation);
    Started {
        moved_to,
        conversation,
        review,
        failed,
    }
}

fn discard(client: &Client, conversation: String) {
    let request = SessionRequest::DeleteSession {
        conversation,
        discard: false,
    };
    // An empty session that stays is harmless, and the refusal of the start is
    // what the user has to see.
    let _ = client.call(&Request::Session(request));
}

fn start_in(
    client: &Client,
    conversation: &str,
    scope: Scope,
    commit: &str,
) -> Result<(), Failure> {
    let request = ConversationRequest::StartCodeReview {
        conversation: conversation.into(),
        operation_id: Some(crate::id()),
        scope,
        commit: commit.into(),
    };
    act(client, request).map(drop)
}

fn supported(client: &Client) -> Result<(), String> {
    let request = Request::Control(ControlRequest::Identity);
    let identity = client.call(&request).map_err(|error| error.to_string())?;
    let offered = identity["capabilities"].as_array();
    let offered = offered.is_some_and(|all| all.iter().any(|name| name == "code_review_v1"));
    offered.then_some(()).ok_or_else(|| UNSUPPORTED.to_owned())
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
