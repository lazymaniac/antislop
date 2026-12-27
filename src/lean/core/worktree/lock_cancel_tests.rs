//! Work that waits for the worktree lock ends when it is cancelled or the
//! daemon stops.

use crate::lean::core::worktree::paths::{branch, worktree_path};
use crate::lean::git::worktree_lock::*;
use crate::lean::native::fixture;
use crate::lean::*;
use serde_json::Value;
use std::fs;
use std::thread;

/// A worker that writes `hello.txt` and a reviewer that approves it.
const AGENT: &str = r#"#!/usr/bin/env python3
import json, sys, uuid
prompt = sys.argv[-1]
if "independent Task Reviewer" in prompt:
    verdict = {"approved": True, "findings": []}
    answer = "```verdict\n" + json.dumps(verdict) + "\n```"
else:
    with open("hello.txt", "w") as file:
        file.write("from worker\n")
    answer = "wrote hello.txt"
print(json.dumps({"type": "thread.started", "thread_id": str(uuid.uuid4())}))
print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": answer}}))
print(json.dumps({"type": "turn.completed", "usage": {}}))
"#;

fn config(directory: &Path) -> Config {
    let script = directory.join("fake-codex");
    fs::write(&script, AGENT).unwrap();
    fixture::interactive(&script);
    let text = include_str!("../../../../examples/antislop.toml")
        .replace("binary = \"codex\"", &format!("binary = {script:?}"))
        .replace("provider = \"agy\"", "provider = \"codex\"");
    Config::from_toml(&text).unwrap()
}

struct Fixture {
    directory: tempfile::TempDir,
    project: PathBuf,
    core: Arc<Core>,
    conversation: String,
}

/// A conversation on a repository with `main`; its session checkout exists.
fn fixture() -> Fixture {
    let directory = tempfile::tempdir().unwrap();
    let project = directory.path().join("project");
    fs::create_dir(&project).unwrap();
    git::ok(&project, &["init", "-q", "-b", "main"]).unwrap();
    fs::write(project.join("a.txt"), "base\n").unwrap();
    git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
    let project = project.canonicalize().unwrap();
    let config = config(directory.path());
    let core = Core::open(&directory.path().join("state"), config).unwrap();
    let conversation = core.start(&project).unwrap().id;
    core.session_worktree(&conversation, &project).unwrap();
    Fixture {
        directory,
        project,
        core,
        conversation,
    }
}

fn wait_for_waiters(f: &Fixture, count: usize) {
    wait_until("the expected work does not wait", || {
        worktree_waiters(&f.project) == count
    });
}

fn writer_task(f: &Fixture, status: &str) -> Task {
    let spec = json!({"id":"write","title":"Write","goal":"Create hello.txt","kind":"implementation",
        "change_kind":"code","acceptance_criteria":[{"id":"C1","text":"The file exists"}]});
    let mut tasks = f.core.store.add_plan(&f.conversation, &[spec]).unwrap();
    let mut task = tasks.remove(0);
    task.status = status.into();
    f.core.store.update_task(&task).unwrap();
    task
}

fn status_of(f: &Fixture, task: &Task) -> String {
    f.core.store.task_by_id(&task.id).unwrap().unwrap().status
}

#[test]
fn a_task_cancelled_while_it_is_prepared_is_queued_and_completes_later() {
    let f = fixture();
    let task = writer_task(&f, status::QUEUED);
    let checkout = worktree_path(&f.core.state, &task).unwrap();
    let cancel = AtomicBool::new(false);

    thread::scope(|scope| {
        let _held = hold_worktrees(&f.project);
        let run = scope.spawn(|| f.core.run_plan(&f.conversation, &task.plan_id, &cancel));
        wait_for_waiters(&f, 1);
        cancel.store(true, Ordering::SeqCst);
        f.core.cancel(&f.conversation);
        run.join().unwrap();

        assert_eq!(worktree_waiters(&f.project), 0);
        assert!(!checkout.exists());
        let branches = git::branches(&f.project, &branch(&task).unwrap()).unwrap();
        assert!(branches.is_empty(), "{branches:?}");
    });
    assert_eq!(status_of(&f, &task), status::QUEUED);

    let again = AtomicBool::new(false);
    f.core.run_plan(&f.conversation, &task.plan_id, &again);
    let task = f.core.store.task_by_id(&task.id).unwrap().unwrap();
    assert_eq!(task.status, status::APPROVED, "{:?}", task.report);
}

/// Finished session work that conflicts with `main`, the conflict resolved in
/// the merge's scratch checkout, ready to be merged by the next call.
fn resolved_merge(f: &Fixture) -> String {
    let session = f
        .core
        .session_worktree(&f.conversation, &f.project)
        .unwrap();
    for (tree, text) in [(&session, "session\n"), (&f.project, "main\n")] {
        fs::write(tree.join("a.txt"), text).unwrap();
        git::commit_all(tree, git::CommitPurpose::TestFixture).unwrap();
    }
    let branch = f.core.persisted_session_branch(&f.conversation).unwrap();
    let payload = json!({"cleanup_complete":true,"branch":branch,"summary":"Done"});
    f.core
        .store
        .append_event(&f.conversation, None, None, "session_completed", &payload)
        .unwrap();
    let turn = f
        .core
        .store
        .start_turn(&f.conversation, ORCHESTRATOR, "codex", 1, None)
        .unwrap()
        .id;
    assert_eq!(merge(f, &turn)["status"], "conflicts");
    let scratch = f.core.session_merge_path(&f.conversation).unwrap();
    fs::write(scratch.join("a.txt"), "both\n").unwrap();
    git::ok(&scratch, &["add", "a.txt"]).unwrap();
    turn
}

fn merge(f: &Fixture, turn: &str) -> Value {
    let tool = "merge_session_with_main";
    f.core
        .agent_tool(&f.conversation, ORCHESTRATOR, turn, tool, &json!({}))
        .unwrap()
}

/// An approved task whose writer checkout the clean-up still has to remove.
fn settled_checkout(f: &Fixture) -> (Task, PathBuf) {
    let task = writer_task(f, status::APPROVED);
    let checkout = worktree_path(&f.core.state, &task).unwrap();
    let base = git::head(&f.project).unwrap();
    git::add_worktree(&f.project, &checkout, &branch(&task).unwrap(), &base).unwrap();
    (task, checkout)
}

/// Opens the state again, once the last reference to the old core is gone.
fn reopen(directory: &Path, core: Arc<Core>) -> Arc<Core> {
    drop(core);
    let mut opened = None;
    wait_until("the state stays locked", || {
        opened = Core::open(&directory.join("state"), config(directory)).ok();
        opened.is_some()
    });
    opened.unwrap()
}

#[test]
fn a_stopping_daemon_ends_the_waits_of_a_merge_and_of_the_cleanup() {
    let f = fixture();
    let (task, checkout) = settled_checkout(&f);
    let turn = resolved_merge(&f);
    let scratch = f.core.session_merge_path(&f.conversation).unwrap();
    let signals = tempfile::tempdir().unwrap();

    thread::scope(|scope| {
        let release = waiting_hook(&f.project, "post-merge", signals.path());
        let merging = scope.spawn(|| merge(&f, &turn));
        wait_until("main was not moved", || entered(signals.path()) == 1);
        let _held = hold_worktrees(&f.project);
        release.now();
        wait_for_waiters(&f, 1);
        f.core.queue_worktree_cleanup(&task.id);
        let cleaning = scope.spawn(|| f.core.drain_worktree_cleanup());
        wait_for_waiters(&f, 2);
        f.core.cancel_operations();

        let merged = merging.join().unwrap();
        assert_eq!(merged["status"], "succeeded", "{merged}");
        cleaning.join().unwrap();
        wait_for_waiters(&f, 0);
        assert!(checkout.exists());
        assert!(scratch.exists());
    });
    let both = fs::read_to_string(f.project.join("a.txt")).unwrap();
    assert_eq!(both, "both\n");
    let _core = reopen(f.directory.path(), f.core);
    assert!(!checkout.exists());
}

#[test]
fn a_stopping_daemon_ends_the_wait_of_a_session_deletion() {
    let f = fixture();

    thread::scope(|scope| {
        let _held = hold_worktrees(&f.project);
        let deleting = scope.spawn(|| f.core.delete_session(&f.conversation, true));
        wait_for_waiters(&f, 1);
        f.core.cancel_operations();
        let error = deleting.join().unwrap().unwrap_err();
        assert!(matches!(error, Error::Cancelled), "{error}");
    });

    assert!(f.core.store.conversation(&f.conversation).is_ok());
    f.core.delete_session(&f.conversation, true).unwrap();
    assert!(f.core.store.conversation(&f.conversation).is_err());
}

#[test]
fn a_cancelled_wait_to_remove_the_result_branch_keeps_the_session() {
    let f = fixture();
    let result = f.core.persisted_session_branch(&f.conversation).unwrap();
    let result = result.unwrap();
    let session = crate::hash(f.conversation.as_bytes());
    let history = format!("refs/antislop/session-history/{session}/task");
    git::ok(&f.project, &["update-ref", &history, "HEAD"]).unwrap();
    let signals = tempfile::tempdir().unwrap();

    thread::scope(|scope| {
        // Deleting the history references is the last step before the branch.
        let release = waiting_hook(&f.project, "reference-transaction", signals.path());
        let deleting = scope.spawn(|| f.core.delete_session(&f.conversation, true));
        wait_until("no reference is removed", || entered(signals.path()) > 0);
        let _held = hold_worktrees(&f.project);
        release.now();
        wait_for_waiters(&f, 1);
        f.core.cancel_operations();
        let error = deleting.join().unwrap().unwrap_err();
        assert!(matches!(error, Error::Cancelled), "{error}");
    });

    assert!(f.core.store.conversation(&f.conversation).is_ok());
    assert!(!git::branches(&f.project, &result).unwrap().is_empty());
    let kept = f.core.delete_session(&f.conversation, true).unwrap();
    assert_eq!(kept, None);
    assert!(git::branches(&f.project, &result).unwrap().is_empty());
}
