//! Adds worktrees that check out a commit without a branch.

use super::*;

/// A detached worktree of `commit` at `path`, made without any hook. Forced
/// twice, so that it replaces a registration left there.
pub(crate) fn add_detached(project: &Path, path: &Path, commit: &str) -> Result<()> {
    let target = path.to_string_lossy();
    let add = [
        "worktree", "add", "--quiet", "--detach", "--force", "--force",
    ];
    let args = [&NO_HOOKS[..], &add, &[&target, commit]].concat();
    entries_ok(project, &args).map(drop)
}

#[cfg(test)]
mod tests {
    use super::{add_detached, ok};
    use crate::lean::git::hook_fixture::{HOOKS, HOOKS_PATH, commit_hooks, hooks_run};
    use crate::lean::git::{add_worktree, prune_worktrees, reset_to_commit};
    use std::fs;
    use std::path::Path;
    use std::thread;
    use std::time::Duration;

    fn repository(directory: &Path) {
        let run = |args: &[&str]| ok(directory, args).unwrap();
        run(&["init", "--quiet"]);
        run(&["config", "user.name", "t"]);
        run(&["config", "user.email", "t@t"]);
        run(&["commit", "-qm", "empty", "--allow-empty"]);
    }

    #[test]
    fn adds_and_prunes_that_run_side_by_side_all_succeed() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path();
        repository(project);
        let add = |name: &str| {
            for round in 0..40 {
                let path = directory.path().join(format!("{name}-{round}"));
                add_detached(project, &path, "HEAD").unwrap();
            }
        };
        thread::scope(|scope| {
            scope.spawn(|| add("one"));
            scope.spawn(|| add("other"));
            scope.spawn(|| (0..80).for_each(|_| prune_worktrees(project).unwrap()));
        });
    }

    #[test]
    fn a_checkout_whose_directory_is_gone_is_made_again() {
        let directory = tempfile::tempdir().unwrap();
        let project = directory.path();
        repository(project);
        let checkout = directory.path().join("checkout");
        add_detached(project, &checkout, "HEAD").unwrap();
        fs::remove_dir_all(&checkout).unwrap();

        add_detached(project, &checkout, "HEAD").unwrap();

        assert!(checkout.join(".git").is_file());
    }

    #[test]
    fn a_detached_checkout_is_made_and_reset_without_a_hook_of_its_commit() {
        let (directory, ran) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let project = directory.path().join("project");
        fs::create_dir(&project).unwrap();
        repository(&project);
        let commit = commit_hooks(&project, ran.path());
        let checkout = directory.path().join("checkout");
        let none: [&str; 0] = [];

        add_detached(&project, &checkout, &commit).unwrap();
        assert_eq!(hooks_run(ran.path()), none, "made");
        fs::remove_dir_all(&checkout).unwrap();
        add_detached(&project, &checkout, &commit).unwrap();
        assert_eq!(hooks_run(ran.path()), none, "made again");
        fs::write(checkout.join(".gitignore"), "changed\n").unwrap();
        reset_to_commit(&checkout, &commit).unwrap();
        assert_eq!(hooks_run(ran.path()), none, "reset");

        // The hooks are live where git may run them. It looks for the
        // `post-checkout` of a new worktree in the main one, which has none.
        let writer = directory.path().join("writer");
        add_worktree(&project, &writer, "writer", &commit).unwrap();
        assert_eq!(hooks_run(ran.path()), HOOKS[1..]);
        ok(&writer, &["checkout", "--quiet", "--detach"]).unwrap();
        assert_eq!(hooks_run(ran.path()), HOOKS);
        let configured = ok(&project, &["config", "core.hooksPath"]).unwrap();
        assert_eq!(configured, HOOKS_PATH);
    }

    fn hook(project: &Path, script: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let hooks = project.join(".git/hooks");
        fs::create_dir_all(&hooks).unwrap();
        let hook = hooks.join("post-checkout");
        fs::write(&hook, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
        // The user's own configuration may point elsewhere. Absolute, since a
        // hook of a new worktree is looked up from there.
        let hooks = hooks.to_str().unwrap();
        ok(project, &["config", "core.hooksPath", hooks]).unwrap();
        hooks.to_owned()
    }

    #[test]
    fn a_checkout_hook_gets_no_git_directory_and_holds_up_no_other_repository() {
        let directory = tempfile::tempdir().unwrap();
        let (project, other) = (directory.path(), tempfile::tempdir().unwrap());
        repository(project);
        repository(other.path());
        let (ran, release) = (project.join("ran"), project.join("release"));
        ok(project, &["branch", "held"]).unwrap();
        let hooks = hook(
            project,
            &format!(
                "echo \"$1 $3 ${{GIT_DIR-unset}} ${{GIT_WORK_TREE-unset}}\" > '{}'; \
                 while [ ! -e '{}' ]; do sleep 0.01; done",
                ran.display(),
                release.display()
            ),
        );
        thread::scope(|scope| {
            let held = scope.spawn(|| add_worktree(project, &project.join("held"), "held", "HEAD"));
            let started = || fs::read_to_string(&ran).is_ok_and(|told| told.ends_with('\n'));
            while !started() && !held.is_finished() {
                thread::sleep(Duration::from_millis(10));
            }
            prune_worktrees(other.path()).unwrap();
            fs::write(&release, "").unwrap();
            held.join().unwrap().unwrap();
        });
        let told = fs::read_to_string(ran).unwrap();
        assert_eq!(told, format!("{} 1 unset unset\n", "0".repeat(40)));
        assert_eq!(ok(project, &["config", "core.hooksPath"]).unwrap(), hooks);
    }
}
