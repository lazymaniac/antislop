//! Opens a pull request for a finished session from a temporary checkout.

use super::*;
use crate::lean::core::worktree::paths::prune_worktrees;
use std::path::Path;
use std::process::{Command, Output};

/// What the pull request says about the completed session.
struct FinishedSession {
    branch: String,
    summary: String,
}

impl Core {
    pub(super) fn create_session_pr(&self, conversation: &str) -> Result<Value> {
        self.create_session_pr_with(conversation, "gh")
    }

    pub(in crate::lean) fn create_session_pr_with(
        &self,
        conversation: &str,
        gh: &str,
    ) -> Result<Value> {
        let result = match self.operation(conversation) {
            Ok(operation) => self.session_pr(conversation, &operation.cancel, gh)?,
            Err(refused) => failed(refused.to_string()),
        };
        self.store
            .append_event(conversation, None, None, "session_action_result", &result)?;
        Ok(result)
    }

    fn session_pr(&self, conversation: &str, cancel: &Arc<AtomicBool>, gh: &str) -> Result<Value> {
        Ok(match self.finished_session(conversation)? {
            Ok(finished) => {
                let project = self.store.conversation(conversation)?.project;
                git::cancelled_by(cancel, || {
                    // A cancelled removal leaves a record that still holds the branch.
                    let _ = prune_worktrees(&self.store, Path::new(&project));
                    pr_from_checkout(Path::new(&project), &finished, gh)
                })
            }
            Err(missing) => json!({"status":"missing_inputs","inputs":[missing]}),
        })
    }

    /// The completed session, or the name of the input that is missing.
    fn finished_session(
        &self,
        conversation: &str,
    ) -> Result<std::result::Result<FinishedSession, &'static str>> {
        let completion: Option<String> = self.store.db().query_row(
            "SELECT payload FROM events WHERE conversation_id=?1 AND kind='session_completed' ORDER BY seq DESC LIMIT 1",
            [conversation], |row| row.get(0),
        ).optional()?;
        let payload: Value = match completion {
            Some(payload) => serde_json::from_str(&payload)?,
            None => return Ok(Err("completed session branch")),
        };
        let text = |name: &str| {
            let value = payload[name].as_str();
            value
                .filter(|value| !value.trim().is_empty())
                .map(str::to_owned)
        };
        let Some(branch) = text("branch") else {
            return Ok(Err("completed session branch"));
        };
        let branch = self.store.current_session_branch(conversation, &branch)?;
        Ok(match text("summary") {
            Some(summary) => Ok(FinishedSession { branch, summary }),
            None => Err("completed session summary"),
        })
    }
}

fn failed(details: String) -> Value {
    json!({"status":"failed","details":details})
}

fn streams(output: &Output) -> String {
    let stdout = String::from_utf8_lossy(&output.stdout);
    format!("{stdout}{}", String::from_utf8_lossy(&output.stderr))
}

/// Runs `gh` in its own checkout of the branch and removes that again.
fn pr_from_checkout(project: &Path, finished: &FinishedSession, gh: &str) -> Value {
    let checkout = match tempfile::tempdir() {
        Ok(directory) => directory,
        Err(error) => {
            return failed(format!("failed to allocate isolated PR checkout: {error}"));
        }
    };
    let path = checkout.path().join("session");
    if let Err(details) = check_out(project, &path, &finished.branch) {
        return failed(details);
    }
    let result = gh_pr_create(&path, finished, gh);
    remove_checkout(project, &path, result)
}

fn check_out(project: &Path, path: &Path, branch: &str) -> std::result::Result<(), String> {
    let target = path.to_str().unwrap_or_default();
    match git::entries_git(project, &["worktree", "add", "--quiet", target, branch]) {
        Ok(output) if output.status.success() => Ok(()),
        Ok(output) => Err(format!(
            "git worktree add for completed branch {branch} exited {}: {}",
            output.status,
            streams(&output)
        )),
        Err(error) => Err(format!(
            "failed to run git worktree add for completed branch {branch}: {error}"
        )),
    }
}

fn gh_pr_create(checkout: &Path, finished: &FinishedSession, gh: &str) -> Value {
    let FinishedSession { branch, summary } = finished;
    let title = format!("Session changes: {branch}");
    let body = format!(
        "## Session summary\n\n{summary}\n\nCreated from completed session branch `{branch}`."
    );
    let output = Command::new(gh)
        .args([
            "pr", "create", "--head", branch, "--title", &title, "--body", &body,
        ])
        .current_dir(checkout)
        .output();
    match output {
        Ok(output) if output.status.success() => {
            json!({"status":"succeeded","summary":String::from_utf8_lossy(&output.stdout).trim()})
        }
        Ok(output) => failed(format!(
            "gh pr create --head {branch} exited {}: {}",
            output.status,
            streams(&output)
        )),
        Err(error) => failed(format!(
            "failed to run gh pr create --head {branch}: {error}"
        )),
    }
}

/// A removal that fails turns `result` into a failure; a cancelled wait does not.
fn remove_checkout(project: &Path, path: &Path, result: Value) -> Value {
    let target = path.to_str().unwrap_or_default();
    let problem = match git::entries_git(project, &["worktree", "remove", "--force", target]) {
        // The next run prunes the record of the dropped checkout.
        Err(Error::Cancelled) => return result,
        Ok(output) if output.status.success() => return result,
        Ok(output) => format!(
            "git worktree cleanup exited {}: {}",
            output.status,
            streams(&output)
        ),
        Err(error) => format!("failed to clean isolated PR checkout: {error}"),
    };
    let done = result["details"]
        .as_str()
        .or_else(|| result["summary"].as_str())
        .unwrap_or("gh pr create completed");
    failed(format!("{done}; {problem}"))
}
