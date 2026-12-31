use super::*;
use crate::lean::git::worktree_lock::*;
use crate::lean::git::{self, CommitPurpose};
use std::fs;
use std::thread;

/// A finished session: its branch is kept and its checkout removed.
fn finished() -> (tempfile::TempDir, Arc<Core>, String) {
    let (directory, core, conversation) = Core::example_session();
    let project = directory.path();
    git::ok(project, &["init", "-q", "-b", "main"]).unwrap();
    fs::write(project.join(".gitignore"), "state/\n").unwrap();
    git::commit_all(project, CommitPurpose::TestFixture).unwrap();
    let session = core.session_worktree(&conversation, project).unwrap();
    git::ok(project, &["worktree", "remove", session.to_str().unwrap()]).unwrap();
    let branch = core.persisted_session_branch(&conversation).unwrap();
    let payload = json!({"branch":branch,"summary":"Done"});
    core.store
        .append_event(&conversation, None, None, "session_completed", &payload)
        .unwrap();
    (directory, core, conversation)
}

/// Opens a pull request and cancels the wait to remove its checkout. Returns
/// the directory of the fake `gh`, which from then on ends at once.
fn open_pr_with_cancelled_cleanup(
    project: &Path,
    core: &Arc<Core>,
    conversation: &str,
) -> tempfile::TempDir {
    let signals = tempfile::tempdir().unwrap();
    let gh = signals.path().join("gh");
    let path = gh.to_str().unwrap();
    thread::scope(|scope| {
        let release = waiting_script(&gh, signals.path());
        let opening = scope.spawn(|| core.create_session_pr_with(conversation, path));
        wait_until("gh did not start", || entered(signals.path()) == 1);
        let _held = hold_worktrees(project);
        release.now();
        wait_until("no removal waits", || worktree_waiters(project) == 1);
        core.cancel(conversation);

        let opened = opening.join().unwrap().unwrap();
        assert_eq!(opened["status"], "succeeded", "{opened}");
    });
    signals
}

#[test]
fn a_pull_request_stands_when_only_the_removal_of_its_checkout_was_cancelled() {
    let (directory, core, conversation) = finished();
    let signals = open_pr_with_cancelled_cleanup(directory.path(), &core, &conversation);

    let gh = signals.path().join("gh");
    let again = core
        .create_session_pr_with(&conversation, gh.to_str().unwrap())
        .unwrap();
    assert_eq!(again["status"], "succeeded", "{again}");
}

#[test]
fn the_session_checkout_returns_after_a_cancelled_pull_request_cleanup() {
    let (directory, core, conversation) = finished();
    open_pr_with_cancelled_cleanup(directory.path(), &core, &conversation);

    let session = core.session_worktree(&conversation, directory.path());
    assert!(session.unwrap().is_dir());
}

#[test]
fn a_refused_pull_request_is_recorded_as_failed() {
    let (_directory, core, conversation) = Core::example_session();
    fs::write(core.state.join("stopped"), []).unwrap();

    let refused = core.create_session_pr_with(&conversation, "gh").unwrap();

    assert_eq!(refused["status"], "failed", "{refused}");
    let events = core.store.events_since(&conversation, 0, 100).unwrap();
    assert!(
        events
            .iter()
            .any(|event| event.kind == "session_action_result" && event.payload == refused)
    );
}
