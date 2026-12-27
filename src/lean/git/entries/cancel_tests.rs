use super::cancelled_by;
use super::observed::*;
use crate::Error;
use crate::lean::git::tests::repo;
use crate::lean::git::*;
use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

#[test]
fn a_cancelled_wait_leaves_the_running_command_and_its_hook_alone() {
    let project = repo();
    let (trees, signals) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let main = project.path();
    let base = head(main).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let add = |name: &str| add_worktree(main, &trees.path().join(name), name, &base);

    thread::scope(|scope| {
        let release = waiting_hook(main, "post-checkout", signals.path());
        let running = scope.spawn(|| add("running"));
        wait_until("no hook started", || entered(signals.path()) == 1);
        let queued = scope.spawn(|| add("queued"));
        let cancelled = scope.spawn(|| cancelled_by(&cancel, || add("cancelled")));
        wait_until("two commands wait", || worktree_waiters(main) == 2);
        cancel.store(true, Ordering::SeqCst);

        assert!(matches!(cancelled.join().unwrap(), Err(Error::Cancelled)));
        assert_eq!(worktree_waiters(main), 1);
        assert_eq!(entered(signals.path()), 1);
        assert!(!running.is_finished());
        assert!(!trees.path().join("queued").exists());
        release.now();
        running.join().unwrap().unwrap();
        queued.join().unwrap().unwrap();
    });
    assert!(!trees.path().join("cancelled").exists());
    let left = branches(main, "").unwrap();
    assert!(!left.contains(&"cancelled".to_owned()), "{left:?}");
}

#[test]
fn a_combination_stands_when_only_the_removal_of_its_scratch_was_cancelled() {
    let project = repo();
    let (trees, signals) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let main = project.path();
    let base = head(main).unwrap();
    let writer = trees.path().join("writer");
    add_worktree(main, &writer, "writer", &base).unwrap();
    fs::write(writer.join("new.txt"), "new\n").unwrap();
    let result = commit_all(&writer, CommitPurpose::TestFixture).unwrap();
    let scratch = trees.path().join("scratch");
    let changes = [(base.clone(), result)];
    let cancel = Arc::new(AtomicBool::new(false));
    let run = || combine(main, &scratch, &base, &changes);

    thread::scope(|scope| {
        let release = waiting_hook(main, "post-commit", signals.path());
        let combining = scope.spawn(|| cancelled_by(&cancel, run));
        wait_until("nothing was committed", || entered(signals.path()) == 1);
        let _held = hold_worktrees(main);
        release.now();
        wait_until("no removal waits", || worktree_waiters(main) == 1);
        cancel.store(true, Ordering::SeqCst);

        combining.join().unwrap().unwrap();
        assert!(scratch.exists());
    });
    run().unwrap();
    assert!(!scratch.exists());
}
