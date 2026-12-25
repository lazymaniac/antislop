use super::*;
use crate::lean::git::tests::repo;
use crate::lean::git::*;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};
use std::{fs, ptr, thread};

fn linked_repo() -> (tempfile::TempDir, tempfile::TempDir, PathBuf) {
    let project = repo();
    let trees = tempfile::tempdir().unwrap();
    let linked = trees.path().join("linked");
    let base = head(project.path()).unwrap();
    add_worktree(project.path(), &linked, "linked", &base).unwrap();
    (project, trees, linked)
}

fn adds_while_held(held: &Path, project: &Path, path: &Path, patience: Duration) -> bool {
    let base = head(project).unwrap();
    let branch = path.file_name().unwrap().to_str().unwrap();
    let guard = lock_for_one_command(held).unwrap();
    let (done, finished) = mpsc::channel();
    thread::scope(|scope| {
        scope.spawn(move || done.send(add_worktree(project, path, branch, &base)));
        let early = finished.recv_timeout(patience);
        drop(guard);
        match early {
            Ok(result) => result.map(|()| true).unwrap(),
            Err(error) => {
                assert_eq!(error, RecvTimeoutError::Timeout);
                finished.recv().unwrap().unwrap();
                false
            }
        }
    })
}

fn patience(project: &Path, path: &Path) -> Duration {
    let base = head(project).unwrap();
    let started = Instant::now();
    add_worktree(project, path, "unheld", &base).unwrap();
    started.elapsed() * 5 + Duration::from_millis(500)
}

#[test]
fn a_worktree_command_waits_for_one_of_the_same_repository() {
    let (project, trees, linked) = linked_repo();
    let main = project.path();
    let path = |name: &str| trees.path().join(name);
    let shared = repository(main).unwrap();
    assert!(ptr::eq(shared, repository(&linked).unwrap()));
    let patience = patience(main, &path("unheld"));

    assert!(!adds_while_held(main, main, &path("main-main"), patience));
    assert!(!adds_while_held(
        main,
        &linked,
        &path("main-linked"),
        patience
    ));
    assert!(!adds_while_held(
        &linked,
        main,
        &path("linked-main"),
        patience
    ));
}

#[test]
fn a_worktree_command_of_another_repository_does_not_wait() {
    let (held, _trees, _) = linked_repo();
    let (other, trees, _) = linked_repo();
    let path = trees.path().join("other");
    let (one, two) = (repository(held.path()), repository(other.path()));
    assert!(!ptr::eq(one.unwrap(), two.unwrap()));
    let patience = Duration::from_secs(60);

    assert!(adds_while_held(held.path(), other.path(), &path, patience));
}

fn change_worktrees(project: &Path, trees: &Path) {
    let base = head(project).unwrap();
    let add = |name: &str| {
        let path = trees.join(name);
        add_worktree(project, &path, &format!("antislop/{name}"), &base).unwrap();
        path
    };
    remove_worktree(project, &add("removed"), "antislop/removed").unwrap();
    let view = add("view");
    remove_clean_view(project, &view, "antislop/view").unwrap();
    restore_clean_view(project, &view).unwrap();
    remove_worktree_keep_branch(project, &view).unwrap();
    rename_branch(project, "antislop/view", "antislop/renamed").unwrap();
    delete_branch(project, "antislop/renamed").unwrap();
    remove_clean_writer(project, &add("writer"), "antislop/writer", &[]).unwrap();
    prune_worktrees(project).unwrap();
}

fn merge_a_conflict(project: &Path, scratch: &Path) {
    let edit = |dir: &Path, text: &str| {
        fs::write(dir.join("a.txt"), text).unwrap();
        commit_all(dir, CommitPurpose::TestFixture).unwrap();
    };
    ok(project, &["checkout", "--quiet", "-b", "session"]).unwrap();
    edit(project, "session\n");
    ok(project, &["checkout", "--quiet", "main"]).unwrap();
    edit(project, "main\n");
    let merge = || merge_session_into_main(project, "session", scratch).unwrap();
    assert!(matches!(merge(), SessionMergeOutcome::Conflicts { .. }));
    fs::write(scratch.join("a.txt"), "both\n").unwrap();
    ok(scratch, &["add", "a.txt"]).unwrap();
    assert!(matches!(merge(), SessionMergeOutcome::Succeeded { .. }));
    assert!(!scratch.exists());
}

#[test]
fn every_worktree_command_runs_under_the_lock() {
    let project = repo();
    let trees = tempfile::tempdir().unwrap();
    let seen = observed::record(|| {
        change_worktrees(project.path(), trees.path());
        merge_a_conflict(project.path(), &trees.path().join("scratch"));
    });

    let unlocked: Vec<_> = seen.iter().filter(|(_, held)| !held).collect();
    assert!(unlocked.is_empty(), "{unlocked:?}");
    for command in ["add", "remove", "prune", "list"] {
        let command = format!("worktree {command}");
        assert!(seen.iter().any(|(name, _)| *name == command), "{command}");
    }
    for command in ["branch -D", "branch -m"] {
        assert!(seen.iter().any(|(name, _)| name == command), "{command}");
    }
}

fn create_and_remove(project: &Path, trees: &Path, worker: usize) -> Result<()> {
    let base = head(project)?;
    for round in 0..5 {
        let name = format!("w{worker}-{round}");
        let (path, renamed) = (trees.join(&name), format!("{name}-renamed"));
        add_worktree(project, &path, &name, &base)?;
        entries_ok(project, &["worktree", "list", "--porcelain"])?;
        remove_worktree(project, &path, &name)?;
        add_worktree(project, &path, &name, &base)?;
        remove_clean_writer(project, &path, &name, &[])?;
        rename_branch(project, &name, &renamed)?;
        delete_branch(project, &renamed)?;
    }
    Ok(())
}

#[test]
fn threads_changing_worktrees_of_one_repository_all_succeed() {
    let (project, trees, linked) = linked_repo();
    let failures: Vec<String> = thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|worker| {
                let from = [project.path(), &linked][worker % 2];
                let trees = trees.path();
                scope.spawn(move || create_and_remove(from, trees, worker))
            })
            .collect();
        workers
            .into_iter()
            .filter_map(|worker| worker.join().unwrap().err())
            .map(|error| error.to_string())
            .collect()
    });
    assert!(failures.is_empty(), "{failures:#?}");
}
