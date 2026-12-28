//! Starts a review, in a session of its own when the asked one cannot take it.

use super::{act, read};
use crate::lean::code_review::{CHECK_SCOPE_AGAIN, Choices, Scope, another_session_can};
use crate::lean::daemon::{Client, ControlRequest, ConversationRequest, Request, SessionRequest};
use crate::lean::tui::review::{Failure, Started};
use crate::lean::tui::workspace::new_session;
use std::path::PathBuf;

/// What a review is started with.
#[derive(Clone)]
pub struct Start {
    pub scope: Scope,
    /// The commit that the check of the scope named.
    pub commit: String,
    pub choices: Choices,
}

/// Starts in `conversation`, or in a new session when that one cannot take a
/// review.
pub fn start(client: &Client, conversation: &str, wanted: Start) -> Result<Started, Failure> {
    match start_in(client, conversation, wanted.clone()) {
        Ok(()) => Ok(read_back(client, None, conversation.to_owned(), None)),
        Err(failure) if another_session_can(&failure.reason) => {
            let project = project_of(client, conversation).map_err(Failure::refused)?;
            start_elsewhere(client, project, wanted)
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
fn start_elsewhere(client: &Client, project: PathBuf, wanted: Start) -> Result<Started, Failure> {
    let conversation = new_session(client, &project).map_err(Failure::refused)?;
    let failed = match start_in(client, &conversation, wanted) {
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

fn start_in(client: &Client, conversation: &str, wanted: Start) -> Result<(), Failure> {
    let request = ConversationRequest::StartCodeReview {
        conversation: conversation.into(),
        operation_id: Some(crate::id()),
        scope: wanted.scope,
        commit: wanted.commit,
        choices: Some(wanted.choices),
    };
    act(client, request).map(drop)
}
