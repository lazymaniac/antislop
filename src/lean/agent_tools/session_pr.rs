//! The pull request for the branch of a completed session.

use super::*;
use std::path::Path;
use std::process::{Command, Output};

/// What a completed session left for its pull request.
struct Completed {
    branch: String,
    summary: String,
}

impl Core {
    pub(super) fn create_session_pr(&self, conversation: &str) -> Result<Value> {
        self.create_session_pr_with(conversation, "gh")
    }

    pub(super) fn create_session_pr_with(&self, conversation: &str, gh: &str) -> Result<Value> {
        let result = match self.completed_session(conversation)? {
            Ok(completed) => {
                let project = self.store.conversation(conversation)?.project;
                open_pull_request(Path::new(&project), &completed, gh)
            }
            Err(missing) => json!({"status":"missing_inputs","inputs":[missing]}),
        };
        self.store
            .append_event(conversation, None, None, "session_action_result", &result)?;
        Ok(result)
    }

    /// The inner error names what the session has yet to provide.
    fn completed_session(
        &self,
        conversation: &str,
    ) -> Result<std::result::Result<Completed, &'static str>> {
        let completion: Option<String> = self.store.db().query_row(
            "SELECT payload FROM events WHERE conversation_id=?1 AND kind='session_completed' ORDER BY seq DESC LIMIT 1",
            [conversation], |row| row.get(0),
        ).optional()?;
        let Some(payload) = completion else {
            return Ok(Err("completed session branch"));
        };
        Ok(completed(&serde_json::from_str(&payload)?))
    }
}

fn completed(payload: &Value) -> std::result::Result<Completed, &'static str> {
    let text = |key: &str| {
        let value = payload[key].as_str();
        value
            .filter(|text| !text.trim().is_empty())
            .map(str::to_owned)
    };
    Ok(Completed {
        branch: text("branch").ok_or("completed session branch")?,
        summary: text("summary").ok_or("completed session summary")?,
    })
}

/// Runs `gh` in a checkout of the branch of its own, never in the user's.
fn open_pull_request(project: &Path, completed: &Completed, gh: &str) -> Value {
    let checkout = match tempfile::tempdir() {
        Ok(directory) => directory,
        Err(error) => return failed(format!("failed to allocate isolated PR checkout: {error}")),
    };
    let path = checkout.path().join("session");
    let branch = &completed.branch;
    if let Err(error) = git::add_branch_checkout(project, &path, branch) {
        return failed(format!(
            "git worktree add for completed branch {branch}: {error}"
        ));
    }
    let result = gh_result(branch, pull_request(&path, completed, gh));
    remove_checkout(project, &path, result)
}

fn pull_request(path: &Path, completed: &Completed, gh: &str) -> std::io::Result<Output> {
    let Completed { branch, summary } = completed;
    let title = format!("Session changes: {branch}");
    let body = format!(
        "## Session summary\n\n{summary}\n\nCreated from completed session branch `{branch}`."
    );
    Command::new(gh)
        .args([
            "pr", "create", "--head", branch, "--title", &title, "--body", &body,
        ])
        .current_dir(path)
        .output()
}

fn gh_result(branch: &str, output: std::io::Result<Output>) -> Value {
    match output {
        Ok(output) if output.status.success() => {
            json!({"status":"succeeded","summary":String::from_utf8_lossy(&output.stdout).trim()})
        }
        Ok(output) => failed(format!(
            "gh pr create --head {branch} {}",
            exit_text(&output)
        )),
        Err(error) => failed(format!(
            "failed to run gh pr create --head {branch}: {error}"
        )),
    }
}

/// `result`, turned into a failure when the checkout cannot be removed.
fn remove_checkout(project: &Path, path: &Path, result: Value) -> Value {
    let cleanup = Command::new("git")
        .args(["worktree", "remove", "--force"])
        .arg(path)
        .current_dir(project)
        .output();
    let so_far = result["details"]
        .as_str()
        .or_else(|| result["summary"].as_str())
        .unwrap_or("gh pr create completed");
    match cleanup {
        Ok(output) if output.status.success() => result,
        Ok(output) => failed(format!(
            "{so_far}; git worktree cleanup {}",
            exit_text(&output)
        )),
        Err(error) => failed(format!(
            "{so_far}; failed to clean isolated PR checkout: {error}"
        )),
    }
}

fn exit_text(output: &Output) -> String {
    format!(
        "exited {}: {}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

fn failed(details: String) -> Value {
    json!({"status":"failed","details":details})
}
