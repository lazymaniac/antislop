//! Worktrees from the project's own repository and integration of a writer's
//! result. Integration never overwrites the user's uncommitted edits and never
//! leaves conflict markers in the project: it is checked in memory first.

mod recovery;
pub(in crate::lean) use read::{
    Blobs, blob_texts, check_text, output_text, project_prefix, require_commit,
};
pub use recovery::recovery_fingerprint;
pub(crate) use recovery::repository_probe;
mod arguments;
mod artifact_update;
mod artifacts;
mod read;
mod registry;
pub(crate) use artifact_update::parent::Parent;
pub(crate) use artifact_update::{artifact_file, prepare_owned_artifacts, require_owned_outputs};
mod changes;
mod common;
mod entries;
#[cfg(test)]
pub(crate) mod hook_fixture;
mod integration;
mod review_snapshot;
mod session_merge;
mod snapshots;
mod stage;
mod untracked;
mod worktree;
pub(crate) use arguments::{ARGUMENT_BUDGET, argument_batches};
pub(crate) use artifacts::{commit_artifacts, commit_artifacts_with_message};
pub use changes::*;
pub(crate) use common::common_directory;
pub use common::worktree_project;
#[cfg(test)]
pub(crate) use entries::observed as worktree_lock;
pub(crate) use entries::{cancelled_by, entries_git, entries_ok, wait_for};
pub use integration::*;
pub(crate) use registry::add_detached;
pub(in crate::lean) use review_snapshot::{
    TreeFile, review_snapshot, tree_files, tree_line_counts, tree_regular_paths, working_files,
};
pub use session_merge::{SessionMergeOutcome, merge_session_into_main};
pub(in crate::lean) use session_merge::{advance_branch, is_ancestor};
pub use snapshots::*;
pub use untracked::deliver_untracked;
pub(crate) use untracked::require_added_files;
pub use worktree::*;

use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

const KEEP_STALE_WORKTREES_THROUGH_AUTO_GC: &str = "gc.worktreePruneExpire=never";

/// Options before the git command that keep it from running any hook. A
/// relative `core.hooksPath` is looked up in the checkout git works on, so a
/// checkout of a reviewed commit would run the hooks of that commit.
const NO_HOOKS: [&str; 2] = ["-c", "core.hooksPath=/dev/null"];

pub(super) fn git(dir: &Path, args: &[&str]) -> Result<std::process::Output> {
    #[cfg(test)]
    test_observation::arguments(args);
    #[cfg(test)]
    entries::observed::command(dir, args);
    Ok(command(dir).args(args).output()?)
}

pub(super) fn command(dir: &Path) -> Command {
    #[cfg(test)]
    test_observation::command();
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .args(["-c", KEEP_STALE_WORKTREES_THROUGH_AUTO_GC])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0");
    command
}

#[cfg(test)]
pub(crate) mod test_observation {
    use std::cell::RefCell;
    #[derive(Default, Debug, PartialEq, Eq)]
    pub struct Counts {
        pub commands: usize,
        pub diffs: usize,
        pub probes: usize,
        pub resolutions: usize,
        pub histories: usize,
    }
    thread_local! {
        static COUNTS: RefCell<Counts> = RefCell::default();
        static DIFF_HOOK: RefCell<Option<Box<dyn FnOnce()>>> = RefCell::default();
    }
    pub fn command() {
        COUNTS.with(|c| c.borrow_mut().commands += 1);
    }
    pub fn arguments(args: &[&str]) {
        COUNTS.with(|c| {
            let mut c = c.borrow_mut();
            c.diffs += usize::from(args.contains(&"diff"));
            c.probes += usize::from(args == ["rev-parse", "--is-inside-work-tree"]);
            c.resolutions += usize::from(args.starts_with(&["rev-parse", "--verify"]));
            c.histories += usize::from(args.contains(&"refs/antislop/view-history/"));
        });
        if args.contains(&"diff") {
            let hook = DIFF_HOOK.with(|h| h.borrow_mut().take());
            if let Some(hook) = hook {
                hook();
            }
        }
    }
    pub fn on_next_diff(hook: impl FnOnce() + 'static) {
        DIFF_HOOK.with(|h| {
            assert!(h.borrow().is_none());
            *h.borrow_mut() = Some(Box::new(hook));
        });
    }
    pub fn take() -> Counts {
        COUNTS.with(|c| std::mem::take(&mut *c.borrow_mut()))
    }
}

/// Look up one literal entry in a tree object without listing its descendants.
/// The caller can follow `object` when `is_tree` is true. NUL framing keeps
/// tabs and newlines in entry names unambiguous.
pub(super) fn tree_entry(dir: &Path, tree: &str, name: &str) -> Result<Option<TreeEntry>> {
    let output = git(
        dir,
        &["--literal-pathspecs", "ls-tree", "-z", tree, "--", name],
    )?;
    crate::require(
        output.status.success(),
        &format!(
            "git ls-tree: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ),
    )?;
    let wanted = name.as_bytes();
    for record in output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
    {
        let Some(tab) = record.iter().position(|byte| *byte == b'\t') else {
            continue;
        };
        if &record[tab + 1..] != wanted {
            continue;
        }
        let header = std::str::from_utf8(&record[..tab])
            .map_err(|_| Error::Invalid("invalid git tree entry header".into()))?;
        let mut fields = header.split_ascii_whitespace();
        let _mode = fields.next();
        let kind = fields.next();
        let object = fields.next();
        if fields.next().is_some() {
            return Err(Error::Invalid("invalid git tree entry header".into()));
        }
        let (Some(kind), Some(object)) = (kind, object) else {
            return Err(Error::Invalid("invalid git tree entry header".into()));
        };
        return Ok(Some(TreeEntry {
            object: object.to_owned(),
            is_tree: kind == "tree",
            stdout_bytes: output.stdout.len(),
        }));
    }
    Ok(None)
}

#[derive(Clone)]
pub(super) struct TreeEntry {
    pub(super) object: String,
    pub(super) is_tree: bool,
    pub(super) stdout_bytes: usize,
}

pub(super) fn ok(dir: &Path, args: &[&str]) -> Result<String> {
    let output = git(dir, args)?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    } else {
        Err(Error::Invalid(format!(
            "git {}: {}",
            args.join(" "),
            crate::lean::agent::clip_tail(String::from_utf8_lossy(&output.stderr).trim(), 8000)
        )))
    }
}

/// Application-owned commit purposes with stable runtime subjects. Task result
/// commits use their separately validated worker-generated subject.
#[derive(Clone, Copy, Debug)]
pub enum CommitPurpose {
    TaskResult,
    Checkpoint,
    ArtifactCheckpoint,
    Integration,
    Repair,
    ManualRecovery,
    WorkspaceSnapshot,
    ConflictSnapshot,
    DependencySnapshot,
    ArtifactInputSnapshot,
    SourceInputSnapshot,
    FinalAuditSnapshot,
    ReviewSnapshot,
    #[cfg(test)]
    TestFixture,
}

impl CommitPurpose {
    pub(super) fn subject(self) -> &'static str {
        match self {
            Self::TaskResult => "chore: record task result",
            Self::Checkpoint => "chore: save task checkpoint",
            Self::ArtifactCheckpoint => "chore: save artifact checkpoint",
            Self::Integration => "chore: integrate task changes",
            Self::Repair => "chore: repair integration changes",
            Self::ManualRecovery => "chore: apply reviewed recovery fixes",
            Self::WorkspaceSnapshot => "chore: snapshot workspace changes",
            Self::ConflictSnapshot => "chore: snapshot integration conflict state",
            Self::DependencySnapshot => "chore: snapshot dependency changes",
            Self::ArtifactInputSnapshot => "chore: snapshot artifact inputs",
            Self::SourceInputSnapshot => "chore: snapshot source inputs",
            Self::FinalAuditSnapshot => "chore: snapshot integrated result for audit",
            Self::ReviewSnapshot => "chore: snapshot workspace for code review",
            #[cfg(test)]
            Self::TestFixture => "chore: update test fixture",
        }
    }
}

/// Whether `subject` is one of the runtime's own fixed commit subjects.
fn is_runtime_subject(subject: &str) -> bool {
    use CommitPurpose::*;
    [
        TaskResult,
        Checkpoint,
        ArtifactCheckpoint,
        Integration,
        Repair,
        ManualRecovery,
        WorkspaceSnapshot,
        ConflictSnapshot,
        DependencySnapshot,
        ArtifactInputSnapshot,
        SourceInputSnapshot,
        FinalAuditSnapshot,
        ReviewSnapshot,
        #[cfg(test)]
        TestFixture,
    ]
    .iter()
    .any(|purpose| purpose.subject() == subject)
}

fn is_task_subject(subject: &str) -> bool {
    !is_runtime_subject(subject)
        && crate::lean::turn_result::validate_worker_commit_subject(subject).is_ok()
}

/// The subject a task's work is known by: the first worker-written commit
/// subject in `base..rev` (later rounds only correct it), or `None` when the
/// range holds runtime commits only.
pub(super) fn task_subject(dir: &Path, base: &str, rev: &str) -> Result<Option<String>> {
    let range = format!("{base}..{rev}");
    let subjects = ok(dir, &["log", "--reverse", "--format=%s", &range])?;
    Ok(subjects
        .lines()
        .find(|subject| is_task_subject(subject))
        .map(str::to_owned))
}

/// The subject of commit `rev` when a worker wrote it, else `None`.
pub(super) fn own_subject(dir: &Path, rev: &str) -> Result<Option<String>> {
    let subject = ok(dir, &["log", "-1", "--format=%s", rev])?;
    Ok(is_task_subject(&subject).then_some(subject))
}

/// The working tree as it is now (tracked and untracked files, ignored ones
/// left out) recorded as a commit on top of HEAD, without touching the user's
/// index, files or branch. A copy of the index keeps git from re-reading
/// files that did not change, so the cost follows the changes, not the repo.
#[derive(Debug, PartialEq)]
pub enum Integration {
    Committed(String),
    /// Applied to the working tree, left for the user to commit.
    Applied,
    Conflict(Vec<String>),
    /// The result conflicts with uncommitted edits.
    UserEdits(Vec<String>),
}

/// Applies the squashed commit `change` (made on `base`) to the project's
/// current branch, optionally restricted to `allowed_files`.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_history_uses_the_configured_git_identity() {
        for user_edit in [false, true] {
            let project = repo();
            let path = project.path();
            ok(path, &["config", "user.name", "Configured Author"]).unwrap();
            ok(path, &["config", "user.email", "author@example.test"]).unwrap();
            let base = head(path).unwrap();
            let trees = tempfile::tempdir().unwrap();
            let worker = trees.path().join("worker");
            add_worktree(path, &worker, "antislop/identity", &base).unwrap();

            std::fs::write(worker.join("a.txt"), "checkpoint\n").unwrap();
            let checkpoint = commit_all(&worker, CommitPurpose::Checkpoint).unwrap();
            std::fs::write(worker.join("a.txt"), "result\n").unwrap();
            let scoped =
                commit_paths(&worker, &["a.txt".into()], CommitPurpose::TaskResult).unwrap();
            std::fs::write(worker.join("report.md"), "artifact input\n").unwrap();
            let result = commit_all_with_message(&worker, "feat: deliver task result").unwrap();
            let snapshot = snapshot(&worker, CommitPurpose::WorkspaceSnapshot).unwrap();
            let change = squash(&worker, &base, CommitPurpose::TaskResult).unwrap();
            let inputs = base_with_artifacts(
                path,
                &base,
                &std::collections::BTreeMap::from([("report.md".into(), result.clone())]),
            )
            .unwrap();
            if user_edit {
                std::fs::write(path.join("b.txt"), "user edit\n").unwrap();
            }
            let Integration::Committed(landed) = integrate(path, &base, &change, true).unwrap()
            else {
                panic!("expected the task to be committed");
            };

            for (kind, revision) in [
                ("checkpoint", checkpoint),
                ("scoped result", scoped),
                ("worker result", result),
                ("snapshot", snapshot),
                ("squashed result", change),
                ("artifact inputs", inputs),
                ("integration", landed),
            ] {
                assert_eq!(
                    ok(
                        path,
                        &["show", "-s", "--format=%an%n%ae%n%cn%n%ce", &revision]
                    )
                    .unwrap(),
                    "Configured Author\nauthor@example.test\nConfigured Author\nauthor@example.test",
                    "{kind}, user_edit={user_edit}"
                );
            }
        }
    }

    #[test]
    fn generated_commit_subjects_are_fixed_english() {
        let repo = repo();
        let path = repo.path();
        let base = head(path).unwrap();
        std::fs::write(path.join("a.txt"), "changed").unwrap();
        let commit = commit_paths(path, &["a.txt".into()], CommitPurpose::TaskResult).unwrap();
        assert_eq!(
            ok(path, &["show", "-s", "--format=%B", &commit]).unwrap(),
            "chore: record task result"
        );
        assert_eq!(
            CommitPurpose::TaskResult.subject(),
            "chore: record task result"
        );
        let snapshot = snapshot(path, CommitPurpose::TestFixture).unwrap();
        assert_eq!(
            ok(path, &["show", "-s", "--format=%B", &snapshot]).unwrap(),
            "chore: update test fixture"
        );
        let squashed = squash(path, &base, CommitPurpose::TestFixture).unwrap();
        assert_eq!(
            ok(path, &["show", "-s", "--format=%B", &squashed]).unwrap(),
            "chore: update test fixture"
        );
    }

    pub(super) fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        ok(path, &["init", "--quiet", "-b", "main"]).unwrap();
        std::fs::write(path.join("a.txt"), "one\n").unwrap();
        std::fs::write(path.join("b.txt"), "two\n").unwrap();
        commit_all(path, CommitPurpose::TestFixture).unwrap();
        dir
    }

    fn worker_change(
        project: &Path,
        file: &str,
        text: &str,
    ) -> (tempfile::TempDir, String, String) {
        worker_change_as(project, "t1", file, text)
    }

    fn worker_change_as(
        project: &Path,
        task: &str,
        file: &str,
        text: &str,
    ) -> (tempfile::TempDir, String, String) {
        let trees = tempfile::tempdir().unwrap();
        let worktree = trees.path().join(task);
        let base = head(project).unwrap();
        add_worktree(project, &worktree, &format!("antislop/{task}"), &base).unwrap();
        std::fs::write(worktree.join(file), text).unwrap();
        commit_all(&worktree, CommitPurpose::TestFixture).unwrap();
        let change = squash(&worktree, &base, CommitPurpose::TestFixture).unwrap();
        (trees, base, change)
    }

    fn worker_rounds(project: &Path, subjects: &[&str]) -> (tempfile::TempDir, String, String) {
        let trees = tempfile::tempdir().unwrap();
        let worktree = trees.path().join("t1");
        let base = head(project).unwrap();
        add_worktree(project, &worktree, "antislop/t1", &base).unwrap();
        for (round, subject) in subjects.iter().enumerate() {
            std::fs::write(worktree.join("a.txt"), format!("round {round}\n")).unwrap();
            commit_all_with_message(&worktree, subject).unwrap();
        }
        let change = squash(&worktree, &base, CommitPurpose::TaskResult).unwrap();
        (trees, base, change)
    }

    #[test]
    fn a_landed_task_keeps_the_subject_its_worker_wrote_first() {
        for user_edit in [false, true] {
            let project = repo();
            let (_trees, base, change) = worker_rounds(
                project.path(),
                &[
                    "feat(a): rewrite a",
                    "chore: save task checkpoint",
                    "fix: address review",
                ],
            );
            assert_eq!(
                ok(project.path(), &["log", "-1", "--format=%s", &change]).unwrap(),
                "feat(a): rewrite a"
            );
            if user_edit {
                std::fs::write(project.path().join("b.txt"), "user edit\n").unwrap();
            }
            let result = integrate(project.path(), &base, &change, true).unwrap();
            assert!(matches!(result, Integration::Committed(_)));
            assert_eq!(
                ok(project.path(), &["log", "-1", "--format=%s"]).unwrap(),
                "feat(a): rewrite a",
                "user_edit={user_edit}"
            );
        }
    }

    #[test]
    fn a_task_without_a_worker_subject_lands_under_the_fixed_subject() {
        let project = repo();
        let (_trees, base, change) = worker_rounds(
            project.path(),
            &["chore: save task checkpoint", "not a conventional subject"],
        );
        assert_eq!(
            ok(project.path(), &["log", "-1", "--format=%s", &change]).unwrap(),
            "chore: record task result"
        );
        integrate(project.path(), &base, &change, true).unwrap();
        assert_eq!(
            ok(project.path(), &["log", "-1", "--format=%s"]).unwrap(),
            "chore: integrate task changes"
        );
    }

    #[test]
    fn a_repaired_task_keeps_its_worker_subject() {
        let project = repo();
        let trees = tempfile::tempdir().unwrap();
        let worktree = trees.path().join("t1");
        let base = head(project.path()).unwrap();
        add_worktree(project.path(), &worktree, "antislop/t1", &base).unwrap();
        std::fs::write(worktree.join("a.txt"), "worker\n").unwrap();
        commit_all_with_message(&worktree, "feat: worker change").unwrap();
        std::fs::write(project.path().join("b.txt"), "moved on\n").unwrap();
        let onto = commit_all(project.path(), CommitPurpose::TestFixture).unwrap();
        std::fs::write(worktree.join("a.txt"), "repaired\n").unwrap();
        let repaired = transplant_repair(&worktree, &base, &onto, CommitPurpose::Repair).unwrap();
        assert_eq!(
            ok(&worktree, &["log", "-1", "--format=%s", &repaired]).unwrap(),
            "feat: worker change"
        );
    }

    #[test]
    fn a_cut_up_writer_keeps_its_work_on_a_renamed_branch_and_starts_again() {
        let project = repo();
        let trees = tempfile::tempdir().unwrap();
        let worktree = trees.path().join("t1");
        let base = head(project.path()).unwrap();
        add_worktree(project.path(), &worktree, "antislop/t1", &base).unwrap();
        std::fs::write(worktree.join("partial.txt"), "half done\n").unwrap();
        let partial = commit_all(&worktree, CommitPurpose::TestFixture).unwrap();

        remove_worktree_keep_branch(project.path(), &worktree).unwrap();
        rename_branch(project.path(), "antislop/t1", "antislop/t1-before-split").unwrap();

        assert!(!worktree.exists());
        let kept = ok(project.path(), &["rev-parse", "antislop/t1-before-split"]).unwrap();
        assert_eq!(kept, partial, "the partial work is still reachable");
        // The name is free for a fresh start from another base.
        std::fs::write(project.path().join("parts.txt"), "from the parts\n").unwrap();
        ok(project.path(), &["add", "-A"]).unwrap();
        ok(project.path(), &["commit", "-q", "-m", "parts"]).unwrap();
        let again = head(project.path()).unwrap();
        add_worktree(project.path(), &worktree, "antislop/t1", &again).unwrap();
        assert!(worktree.join("parts.txt").exists());
        assert!(!worktree.join("partial.txt").exists());
    }

    #[test]
    fn results_of_several_writers_are_laid_on_one_base() {
        let project = repo();
        let (_t1, base1, change1) = worker_change(project.path(), "a.txt", "from first\n");
        let (_t2, base2, change2) =
            worker_change_as(project.path(), "t2", "b.txt", "from second\n");
        let scratch = tempfile::tempdir().unwrap();
        let onto = head(project.path()).unwrap();
        let combined = combine(
            project.path(),
            &scratch.path().join("base-t3"),
            &onto,
            &[(base1.clone(), change1.clone()), (base2, change2)],
        )
        .unwrap();
        let show =
            |file: &str| ok(project.path(), &["show", &format!("{combined}:{file}")]).unwrap();
        assert_eq!(show("a.txt"), "from first");
        assert_eq!(show("b.txt"), "from second");
        // The user's working tree and branch are untouched.
        assert_eq!(head(project.path()).unwrap(), onto);
        assert_eq!(
            std::fs::read_to_string(project.path().join("a.txt")).unwrap(),
            "one\n"
        );
        // A change that is already part of the base is skipped, not an error.
        let again = combine(
            project.path(),
            &scratch.path().join("base-t4"),
            &combined,
            &[(base1, change1)],
        )
        .unwrap();
        assert_eq!(
            ok(project.path(), &["show", &format!("{again}:a.txt")]).unwrap(),
            "from first"
        );
    }

    #[test]
    fn a_deletion_the_project_already_made_does_not_stop_the_landing() {
        let project = repo();
        let trees = tempfile::tempdir().unwrap();
        let worktree = trees.path().join("t1");
        let base = head(project.path()).unwrap();
        add_worktree(project.path(), &worktree, "antislop/t1", &base).unwrap();
        std::fs::write(worktree.join("a.txt"), "worker\n").unwrap();
        std::fs::remove_file(worktree.join("b.txt")).unwrap();
        commit_all(&worktree, CommitPurpose::TaskResult).unwrap();
        let change = squash(&worktree, &base, CommitPurpose::TaskResult).unwrap();
        // An earlier landing deleted the same file, so the change's deletion
        // matches HEAD and git knows the path from neither side.
        std::fs::remove_file(project.path().join("b.txt")).unwrap();
        commit_all(project.path(), CommitPurpose::TestFixture).unwrap();

        let result = integrate(project.path(), &base, &change, true).unwrap();

        let Integration::Committed(landed) = result else {
            panic!("the landing commits, got {result:?}");
        };
        assert_eq!(head(project.path()).unwrap(), landed);
        assert_eq!(
            ok(project.path(), &["ls-tree", "--name-only", "-r", "HEAD"]).unwrap(),
            "a.txt"
        );
        assert_eq!(
            ok(project.path(), &["show", "HEAD:a.txt"]).unwrap(),
            "worker"
        );
        assert_eq!(ok(project.path(), &["status", "--porcelain"]).unwrap(), "");
    }

    #[test]
    fn a_checkpoint_that_dropped_an_output_combines_the_remaining_outputs() {
        let project = repo();
        std::fs::write(project.path().join("brief.md"), "first draft\n").unwrap();
        std::fs::write(project.path().join("notes.md"), "side notes\n").unwrap();
        commit_all(project.path(), CommitPurpose::TestFixture).unwrap();
        let base = head(project.path()).unwrap();
        let trees = tempfile::tempdir().unwrap();
        let worktree = trees.path().join("t1");
        add_worktree(project.path(), &worktree, "antislop/t1", &base).unwrap();
        std::fs::write(worktree.join("brief.md"), "final report\n").unwrap();
        std::fs::remove_file(worktree.join("notes.md")).unwrap();
        let outputs = ["brief.md".to_owned(), "notes.md".to_owned()];
        // A checkpoint may hold only some declared outputs, so this one is
        // valid even though `notes.md` is gone.
        let result =
            commit_artifacts(&worktree, &outputs, CommitPurpose::Checkpoint, false).unwrap();

        let CombineResult::Applied(combined) = combine_checkpoint_or_conflict(
            project.path(),
            &trees.path().join("scratch"),
            &base,
            &base,
            &result,
            &outputs,
        )
        .unwrap() else {
            panic!("the checkpoint combines without a conflict");
        };

        let mut files = changed_files(project.path(), &base, &combined).unwrap();
        files.sort();
        assert_eq!(files, ["brief.md", "notes.md"]);
        assert_eq!(
            ok(project.path(), &["show", &format!("{combined}:brief.md")]).unwrap(),
            "final report"
        );
        assert_eq!(
            ok(project.path(), &["ls-tree", "--name-only", "-r", &combined]).unwrap(),
            "a.txt\nb.txt\nbrief.md",
            "the combined tree keeps the rest and drops the output"
        );
    }

    #[test]
    fn a_change_that_does_not_apply_is_named_in_the_error() {
        let project = repo();
        let (_t1, base1, change1) = worker_change(project.path(), "a.txt", "from first\n");
        // The user changed the same line differently and committed.
        std::fs::write(project.path().join("a.txt"), "user\n").unwrap();
        commit_all(project.path(), CommitPurpose::TestFixture).unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let onto = head(project.path()).unwrap();
        let error = combine(
            project.path(),
            &scratch.path().join("base-t3"),
            &onto,
            &[(base1.clone(), change1.clone())],
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("does not apply"), "{error}");
        assert!(!scratch.path().join("base-t3").exists(), "scratch removed");
        let conflict = combine_or_conflict(
            project.path(),
            &scratch.path().join("base-t3"),
            &onto,
            &[(base1, change1)],
        )
        .unwrap();
        assert!(
            matches!(conflict, CombineResult::Conflicted(detail) if detail.contains("does not apply"))
        );
        assert!(
            !scratch.path().join("base-t3").exists(),
            "conflicted scratch removed"
        );
        assert!(
            combine_or_conflict(
                project.path(),
                &scratch.path().join("base-t3"),
                &onto,
                &[(onto.clone(), "missing-commit".into())]
            )
            .is_err()
        );
    }

    #[test]
    fn a_clean_result_becomes_one_commit_and_keeps_other_user_edits() {
        let project = repo();
        let trees = tempfile::tempdir().unwrap();
        let worktree = trees.path().join("worker");
        let base = head(project.path()).unwrap();
        add_worktree(project.path(), &worktree, "antislop/polish-task", &base).unwrap();
        std::fs::write(worktree.join("a.txt"), "changed\n").unwrap();
        ok(&worktree, &["add", "a.txt"]).unwrap();
        ok(
            &worktree,
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.test",
                "commit",
                "-m",
                "Popraw błędną obsługę plików",
            ],
        )
        .unwrap();
        let change = head(&worktree).unwrap();
        std::fs::write(project.path().join("b.txt"), "user edit\n").unwrap();
        let result = integrate(project.path(), &base, &change, true).unwrap();
        assert!(matches!(result, Integration::Committed(_)));
        assert_eq!(
            std::fs::read_to_string(project.path().join("a.txt")).unwrap(),
            "changed\n"
        );
        assert_eq!(
            std::fs::read_to_string(project.path().join("b.txt")).unwrap(),
            "user edit\n"
        );
        assert_eq!(
            ok(project.path(), &["log", "-1", "--format=%s"]).unwrap(),
            "chore: integrate task changes"
        );
    }

    #[test]
    fn a_change_that_already_landed_is_not_landed_again() {
        let project = repo();
        let (_trees, base, change) = worker_change(project.path(), "a.txt", "changed\n");
        let Integration::Committed(first) =
            integrate(project.path(), &base, &change, true).unwrap()
        else {
            panic!("not committed");
        };
        assert_eq!(
            integrate(project.path(), &base, &change, true).unwrap(),
            Integration::Committed(first.clone())
        );
        assert_eq!(head(project.path()).unwrap(), first, "no second commit");

        let project = repo();
        let (_trees, base, change) = worker_change(project.path(), "a.txt", "changed\n");
        for _ in 0..2 {
            assert_eq!(
                integrate(project.path(), &base, &change, false).unwrap(),
                Integration::Applied
            );
        }
        assert_eq!(head(project.path()).unwrap(), base);
        assert_eq!(
            std::fs::read_to_string(project.path().join("a.txt")).unwrap(),
            "changed\n"
        );
    }

    #[test]
    fn inherited_local_edits_are_a_merge_base_in_both_commit_modes() {
        for commit in [false, true] {
            let project = repo();
            std::fs::write(project.path().join("a.txt"), "user draft\n").unwrap();
            std::fs::write(project.path().join("b.txt"), "unrelated draft\n").unwrap();
            ok(project.path(), &["add", "b.txt"]).unwrap();
            let index_before = ok(project.path(), &["ls-files", "--stage", "b.txt"]).unwrap();
            let base = snapshot(project.path(), CommitPurpose::TestFixture).unwrap();
            let trees = tempfile::tempdir().unwrap();
            let worktree = trees.path().join("worker");
            add_worktree(project.path(), &worktree, "antislop/local", &base).unwrap();
            std::fs::write(worktree.join("a.txt"), "user draft\nworker addition\n").unwrap();
            commit_all(&worktree, CommitPurpose::TestFixture).unwrap();
            let change = squash(&worktree, &base, CommitPurpose::TestFixture).unwrap();
            let outcome = integrate(project.path(), &base, &change, commit).unwrap();
            assert!(matches!(
                outcome,
                Integration::Applied | Integration::Committed(_)
            ));
            assert_eq!(
                std::fs::read_to_string(project.path().join("a.txt")).unwrap(),
                "user draft\nworker addition\n"
            );
            assert_eq!(
                std::fs::read_to_string(project.path().join("b.txt")).unwrap(),
                "unrelated draft\n"
            );
            assert_eq!(
                ok(project.path(), &["ls-files", "--stage", "b.txt"]).unwrap(),
                index_before
            );
        }
    }

    #[test]
    fn concurrent_disjoint_edits_in_one_dirty_file_merge() {
        let project = repo();
        std::fs::write(project.path().join("a.txt"), "first\n2\n3\n4\nlast\n").unwrap();
        commit_all(project.path(), CommitPurpose::TestFixture).unwrap();
        let (_trees, base, change) =
            worker_change(project.path(), "a.txt", "worker\n2\n3\n4\nlast\n");
        std::fs::write(project.path().join("a.txt"), "first\n2\n3\n4\nuser\n").unwrap();
        assert_eq!(
            integrate(project.path(), &base, &change, false).unwrap(),
            Integration::Applied
        );
        assert_eq!(
            std::fs::read_to_string(project.path().join("a.txt")).unwrap(),
            "worker\n2\n3\n4\nuser\n"
        );
    }

    #[test]
    fn a_conflict_is_found_in_a_file_whose_name_git_quotes() {
        let project = repo();
        let name = "zażółć \"1\".txt";
        std::fs::write(project.path().join(name), "one\n").unwrap();
        commit_all(project.path(), CommitPurpose::TestFixture).unwrap();
        let (_trees, base, change) = worker_change(project.path(), name, "worker\n");
        std::fs::write(project.path().join(name), "user\n").unwrap();
        commit_all(project.path(), CommitPurpose::TestFixture).unwrap();
        let before = head(project.path()).unwrap();
        for commit in [false, true] {
            assert_eq!(
                integrate(project.path(), &base, &change, commit).unwrap(),
                Integration::Conflict(vec![name.into()])
            );
        }
        assert_eq!(head(project.path()).unwrap(), before);
        let kept = std::fs::read_to_string(project.path().join(name)).unwrap();
        assert_eq!(kept, "user\n");
    }

    #[test]
    fn a_file_in_a_new_directory_of_the_user_counts_as_an_edit() {
        let project = repo();
        let trees = tempfile::tempdir().unwrap();
        let worker = trees.path().join("worker");
        let base = head(project.path()).unwrap();
        add_worktree(project.path(), &worker, "antislop/new", &base).unwrap();
        for (root, text) in [(worker.as_path(), "worker\n"), (project.path(), "user\n")] {
            std::fs::create_dir(root.join("new")).unwrap();
            std::fs::write(root.join("new/file.txt"), text).unwrap();
        }
        commit_all(&worker, CommitPurpose::TestFixture).unwrap();
        let change = squash(&worker, &base, CommitPurpose::TestFixture).unwrap();
        assert_eq!(
            integrate(project.path(), &base, &change, true).unwrap(),
            Integration::UserEdits(vec!["new/file.txt".into()])
        );
    }

    #[test]
    fn user_edits_and_conflicts_leave_the_project_untouched() {
        let project = repo();
        let (_trees, base, change) = worker_change(project.path(), "a.txt", "worker\n");
        std::fs::write(project.path().join("a.txt"), "user\n").unwrap();
        assert_eq!(
            integrate(project.path(), &base, &change, true).unwrap(),
            Integration::UserEdits(vec!["a.txt".into()])
        );
        commit_all(project.path(), CommitPurpose::TestFixture).unwrap();
        let before = head(project.path()).unwrap();
        assert_eq!(
            integrate(project.path(), &base, &change, true).unwrap(),
            Integration::Conflict(vec!["a.txt".into()])
        );
        assert_eq!(head(project.path()).unwrap(), before);
        assert_eq!(
            std::fs::read_to_string(project.path().join("a.txt")).unwrap(),
            "user\n"
        );
    }

    #[test]
    fn without_commit_permission_the_change_is_left_unstaged() {
        let project = repo();
        let (_trees, base, change) = worker_change(project.path(), "a.txt", "changed\n");
        assert_eq!(
            integrate(project.path(), &base, &change, false).unwrap(),
            Integration::Applied
        );
        assert_eq!(head(project.path()).unwrap(), base);
        assert_eq!(
            ok(project.path(), &["status", "--porcelain"]).unwrap(),
            "M a.txt"
        );
    }

    #[test]
    fn a_dependent_result_applies_over_an_earlier_uncommitted_one() {
        let project = repo();
        let (trees, base, first) = worker_change(project.path(), "a.txt", "first\n");
        assert_eq!(
            integrate(project.path(), &base, &first, false).unwrap(),
            Integration::Applied
        );
        let worktree = trees.path().join("t2");
        add_worktree(project.path(), &worktree, "antislop/t2", &first).unwrap();
        std::fs::write(worktree.join("a.txt"), "second\n").unwrap();
        std::fs::write(worktree.join("c.txt"), "new\n").unwrap();
        std::fs::remove_file(worktree.join("b.txt")).unwrap();
        commit_all(&worktree, CommitPurpose::TestFixture).unwrap();
        let second = squash(&worktree, &first, CommitPurpose::TestFixture).unwrap();
        assert_eq!(
            integrate(project.path(), &first, &second, false).unwrap(),
            Integration::Applied
        );
        let read = |file: &str| std::fs::read_to_string(project.path().join(file)).unwrap();
        assert_eq!(
            (read("a.txt"), read("c.txt")),
            ("second\n".into(), "new\n".into())
        );
        assert!(!project.path().join("b.txt").exists());
        assert_eq!(head(project.path()).unwrap(), base);
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;

    #[test]
    fn a_change_counts_new_files_like_the_commit_it_becomes() {
        let project = repo();
        let path = project.path();
        let base = head(path).unwrap();
        let stat = |rev: Option<&str>| {
            let stat = change_stat(path, &base, rev).unwrap();
            (stat.files, stat.added, stat.removed)
        };
        assert_eq!(stat(None), (0, 0, 0));
        std::fs::write(path.join("a.txt"), "a\nmore\n").unwrap();
        std::fs::remove_file(path.join("b.txt")).unwrap();
        assert_eq!(stat(None), (2, 1, 1));
        std::fs::write(path.join("zażółć new.txt"), "1\n2\nno end").unwrap();
        std::fs::write(path.join("picture.bin"), b"\x89PNG\0\n\n\n").unwrap();
        std::fs::write(path.join("empty.txt"), "").unwrap();
        std::os::unix::fs::symlink("a.txt", path.join("link")).unwrap();
        std::fs::create_dir(path.join("target")).unwrap();
        std::fs::write(path.join("target/built.txt"), "ignored\n").unwrap();
        let growing = stat(None);
        assert_eq!(growing.0, 6, "{growing:?}");
        let result = commit_all(path, CommitPurpose::TestFixture).unwrap();
        // A link is one line to git; its target is none of the change.
        let (files, added, removed) = stat(Some(&result));
        assert_eq!((files, added - 1, removed), growing);
        assert_eq!(growing, (6, 4, 1));
    }

    #[test]
    fn the_text_of_a_growing_change_shows_new_files_like_the_commit_it_becomes() {
        let project = repo();
        let path = project.path();
        let base = head(path).unwrap();
        let shown = |rev: Option<&str>| {
            let files = crate::lean::diff::parse(&patch(path, &base, rev).unwrap());
            let file = |file: crate::lean::diff::FileDiff| {
                (file.path, file.status, file.added, file.binary)
            };
            files.into_iter().map(file).collect::<Vec<_>>()
        };
        assert_eq!(shown(None), []);
        std::fs::write(path.join("zażółć new.txt"), "1\n2\nno end").unwrap();
        assert_eq!(shown(None).len(), 1, "a change of new files only");

        std::fs::write(path.join("a.txt"), "a\nmore\n").unwrap();
        std::fs::remove_file(path.join("b.txt")).unwrap();
        std::fs::create_dir(path.join("b.txt")).unwrap();
        std::fs::write(path.join("b.txt/inside.txt"), "in place of a file\n").unwrap();
        std::fs::write(path.join("picture.bin"), b"\x89PNG\0\n\n\n").unwrap();
        std::fs::write(path.join("empty.txt"), "").unwrap();
        std::os::unix::fs::symlink("a.txt", path.join("link")).unwrap();
        std::fs::create_dir(path.join("target")).unwrap();
        std::fs::write(path.join("target/built.txt"), "ignored\n").unwrap();
        ok(path, &["init", "--quiet", "nested"]).unwrap();
        let index = std::fs::read(path.join(".git/index")).unwrap();
        let growing = shown(None);
        assert_eq!(std::fs::read(path.join(".git/index")).unwrap(), index);
        assert_eq!(growing.len(), 7, "{growing:?}");
        assert!(growing.contains(&("picture.bin".into(), "added".into(), 0, true)));

        std::fs::remove_dir_all(path.join("nested")).unwrap();
        let result = commit_all(path, CommitPurpose::TestFixture).unwrap();
        assert_eq!(shown(Some(&result)), growing);
    }

    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path();
        ok(path, &["init", "--quiet", "-b", "main"]).unwrap();
        std::fs::write(path.join("a.txt"), "a\n").unwrap();
        std::fs::write(path.join("b.txt"), "b\n").unwrap();
        std::fs::write(path.join(".gitignore"), "target/\n").unwrap();
        ok(path, &["add", "."]).unwrap();
        ok(
            path,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "base",
            ],
        )
        .unwrap();
        dir
    }

    #[test]
    fn a_snapshot_holds_an_edit_made_just_after_the_index_was_written() {
        let dir = repo();
        let path = dir.path();
        // Everything happens at one time, and only the content tells the edit.
        ok(path, &["config", "core.trustctime", "false"]).unwrap();
        let moment = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        let set_time = |file: &str| {
            let file = std::fs::File::options().write(true).open(path.join(file));
            file.unwrap().set_modified(moment).unwrap();
        };
        set_time("a.txt");
        ok(path, &["add", "a.txt"]).unwrap();
        set_time(".git/index");
        std::fs::write(path.join("a.txt"), "c\n").unwrap();
        set_time("a.txt");

        let snapshot = snapshot(path, CommitPurpose::TestFixture).unwrap();

        let held = ok(path, &["show", &format!("{snapshot}:a.txt")]).unwrap();
        assert_eq!(held, "c");
    }

    #[test]
    fn snapshot_path_comparisons_preserve_modes_deletions_and_literal_names() {
        use std::os::unix::fs::PermissionsExt;
        let dir = repo();
        let path = dir.path();
        ok(path, &["config", "core.filemode", "true"]).unwrap();
        std::fs::write(path.join(" file[1].txt"), "literal\n").unwrap();
        std::fs::write(path.join(" file1.txt"), "glob neighbour\n").unwrap();
        let before = snapshot(path, CommitPurpose::TestFixture).unwrap();
        std::fs::rename(path.join("a.txt"), path.join("renamed.txt")).unwrap();
        std::fs::set_permissions(path.join("b.txt"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        std::fs::write(path.join(" file1.txt"), "changed neighbour\n").unwrap();
        let after = snapshot(path, CommitPurpose::TestFixture).unwrap();
        let paths = [
            " file[1].txt",
            " file1.txt",
            "a.txt",
            "b.txt",
            "renamed.txt",
            "absent.txt",
        ]
        .map(str::to_owned);
        assert_eq!(
            matching_paths(path, &before, &after, &paths).unwrap(),
            [" file[1].txt", "absent.txt"]
        );
        let mut changed = changed_files(path, &before, &after).unwrap();
        changed.sort();
        assert_eq!(changed, [" file1.txt", "a.txt", "b.txt", "renamed.txt"]);
    }

    #[test]
    fn source_staging_updates_tracked_ignored_files_without_adding_ignored_outputs() {
        let dir = repo();
        let path = dir.path();
        std::fs::create_dir(path.join("target")).unwrap();
        let tracked = "target/tracked[1]\n.txt";
        let deleted = "target/deleted.txt";
        std::fs::write(path.join(tracked), "before\n").unwrap();
        std::fs::write(path.join(deleted), "delete me\n").unwrap();
        ok(
            path,
            &[
                "--literal-pathspecs",
                "add",
                "--force",
                "--",
                tracked,
                deleted,
            ],
        )
        .unwrap();
        super::worktree::commit_staged(path, "chore: prepare tracked ignored files").unwrap();
        let base = head(path).unwrap();

        std::fs::write(path.join(tracked), "after\n").unwrap();
        std::fs::remove_file(path.join(deleted)).unwrap();
        std::fs::write(path.join("target/cache.log"), "ignored build output\n").unwrap();
        std::fs::write(path.join("new.txt"), "new source\n").unwrap();
        let index = std::fs::read(path.join(".git/index")).unwrap();

        let snapshot = snapshot(path, CommitPurpose::TestFixture).unwrap();
        assert_eq!(std::fs::read(path.join(".git/index")).unwrap(), index);
        let mut files = changed_files(path, &base, &snapshot).unwrap();
        files.sort();
        assert_eq!(files, ["new.txt", deleted, tracked]);
        assert_eq!(
            ok(path, &["show", &format!("{snapshot}:{tracked}")]).unwrap(),
            "after"
        );

        let checkpoint = commit_all(path, CommitPurpose::Checkpoint).unwrap();
        assert_eq!(
            tree_identity(path, &checkpoint).unwrap(),
            tree_identity(path, &snapshot).unwrap()
        );
        assert!(path.join("target/cache.log").exists());
        assert!(ok(path, &["status", "--porcelain"]).unwrap().is_empty());

        std::fs::write(path.join(tracked), "landed\n").unwrap();
        std::fs::write(path.join("b.txt"), "user staged edit\n").unwrap();
        ok(path, &["add", "b.txt"]).unwrap();
        let landed = commit_paths(path, &[tracked.into()], CommitPurpose::Integration).unwrap();
        assert_eq!(
            changed_files(path, &checkpoint, &landed).unwrap(),
            [tracked]
        );
        assert_eq!(ok(path, &["status", "--porcelain"]).unwrap(), "M  b.txt");
        let ignored = commit_paths(
            path,
            &["target/cache.log".into()],
            CommitPurpose::Integration,
        )
        .unwrap_err()
        .to_string();
        assert!(ignored.contains("paths are ignored"), "{ignored}");
        assert_eq!(head(path).unwrap(), landed);
        assert_eq!(ok(path, &["status", "--porcelain"]).unwrap(), "M  b.txt");
    }

    #[test]
    fn a_snapshot_records_the_working_tree_and_leaves_it_alone() {
        let dir = repo();
        let path = dir.path();
        std::fs::write(path.join("a.txt"), "edited\n").unwrap();
        std::fs::write(path.join("new.txt"), "new\n").unwrap();
        std::fs::remove_file(path.join("b.txt")).unwrap();
        std::fs::create_dir(path.join("target")).unwrap();
        std::fs::write(path.join("target/out"), "ignored\n").unwrap();
        std::fs::create_dir(path.join(".antislop")).unwrap();
        std::fs::write(path.join(".antislop/build.bin"), b"runtime\0bytes").unwrap();
        ok(path, &["add", "a.txt"]).unwrap();
        ok(path, &["add", "--force", ".antislop/build.bin"]).unwrap();
        let index = std::fs::read(path.join(".git/index")).unwrap();
        let status = |path: &Path| {
            String::from_utf8(git(path, &["status", "--porcelain"]).unwrap().stdout).unwrap()
        };
        let before = status(path);

        let snapshot = snapshot(path, CommitPurpose::TestFixture).unwrap();
        assert_eq!(status(path), before, "index and files untouched");
        assert_eq!(std::fs::read(path.join(".git/index")).unwrap(), index);
        assert_eq!(
            ok(path, &["rev-parse", &format!("{snapshot}^")]).unwrap(),
            head(path).unwrap()
        );
        let mut files = changed_files(path, "HEAD", &snapshot).unwrap();
        files.sort();
        assert_eq!(files, ["a.txt", "b.txt", "new.txt"]);
        assert_eq!(
            ok(path, &["show", &format!("{snapshot}:a.txt")]).unwrap(),
            "edited"
        );
        assert!(
            !path.join(".git").read_dir().unwrap().any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("antislop")),
            "no scratch index left behind"
        );
    }

    #[test]
    fn source_continuation_replays_binary_code_but_not_legacy_runtime_files() {
        let dir = repo();
        let project = dir.path();
        ok(project, &["config", "core.abbrev", "4"]).unwrap();
        let base = head(project).unwrap();
        let views = tempfile::tempdir().unwrap();
        let writer = views.path().join("writer");
        add_worktree(project, &writer, "worker", &base).unwrap();
        std::fs::write(writer.join("image.bin"), b"source\0binary").unwrap();
        std::fs::create_dir(writer.join(".antislop")).unwrap();
        std::fs::write(writer.join(".antislop/build.bin"), b"runtime\0binary").unwrap();
        // Reproduce a checkpoint from a version that captured its own runtime.
        ok(&writer, &["add", "--all"]).unwrap();
        ok(
            &writer,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-qm",
                "legacy",
            ],
        )
        .unwrap();
        let legacy = head(&writer).unwrap();
        let source = combine(
            project,
            &views.path().join("view"),
            &base,
            &[(base.clone(), legacy)],
        )
        .unwrap();
        assert_eq!(
            changed_files(project, &base, &source).unwrap(),
            ["image.bin"]
        );
        assert_eq!(
            git(project, &["show", &format!("{source}:image.bin")])
                .unwrap()
                .stdout,
            b"source\0binary"
        );
        // New worker checkpoints exclude runtime even without a .gitignore.
        let clean = views.path().join("clean");
        add_worktree(project, &clean, "clean", &base).unwrap();
        std::fs::create_dir(clean.join(".antislop")).unwrap();
        std::fs::write(clean.join(".antislop/runtime"), "leave on disk").unwrap();
        std::fs::write(clean.join("new.txt"), "source").unwrap();
        ok(&clean, &["add", "--force", ".antislop/runtime"]).unwrap();
        let saved = commit_all(&clean, CommitPurpose::TestFixture).unwrap();
        assert_eq!(changed_files(project, &base, &saved).unwrap(), ["new.txt"]);
        assert!(clean.join(".antislop/runtime").exists());
    }

    #[test]
    fn committing_paths_leaves_the_users_other_changes_alone() {
        let dir = repo();
        let path = dir.path();
        std::fs::write(path.join("a.txt"), "task\n").unwrap();
        std::fs::write(path.join("c.txt"), "task new\n").unwrap();
        std::fs::remove_file(path.join(".gitignore")).unwrap();
        std::fs::write(path.join("b.txt"), "user\n").unwrap();
        ok(path, &["add", "b.txt"]).unwrap();

        let commit = commit_paths(
            path,
            &["a.txt".into(), "c.txt".into(), ".gitignore".into()],
            CommitPurpose::TestFixture,
        )
        .unwrap();
        let mut files = changed_files(path, &format!("{commit}^"), &commit).unwrap();
        files.sort();
        assert_eq!(files, [".gitignore", "a.txt", "c.txt"]);
        let status =
            String::from_utf8(git(path, &["status", "--porcelain"]).unwrap().stdout).unwrap();
        assert_eq!(status, "M  b.txt\n", "the user's staged edit stays staged");
        let again = commit_paths(
            path,
            &["a.txt".into(), "c.txt".into()],
            CommitPurpose::TestFixture,
        )
        .unwrap();
        assert_eq!(again, commit, "nothing committed twice");
    }

    #[test]
    fn committing_paths_records_a_deletion_the_landing_already_staged() {
        let dir = repo();
        let path = dir.path();
        std::fs::write(path.join("a.txt"), "task edit\n").unwrap();
        std::fs::remove_file(path.join("b.txt")).unwrap();
        let change = commit_all(path, CommitPurpose::TaskResult).unwrap();
        let base = ok(path, &["rev-parse", &format!("{change}^")]).unwrap();
        // The landing works from the base the writer branched from: the
        // cherry-pick it takes stages the deletion, which leaves the path out
        // of the index as well as out of the worktree.
        ok(path, &["checkout", "-q", "-b", "landing", &base]).unwrap();
        ok(
            path,
            &["cherry-pick", "--no-commit", "--allow-empty", &change],
        )
        .unwrap();
        assert_eq!(
            ok(
                path,
                &["--literal-pathspecs", "ls-files", "--cached", "--", "b.txt"]
            )
            .unwrap(),
            ""
        );
        assert!(!path.join("b.txt").exists());
        std::fs::write(path.join("c.txt"), "user staged\n").unwrap();
        ok(path, &["add", "c.txt"]).unwrap();

        let landed = commit_paths(
            path,
            &["a.txt".into(), "b.txt".into()],
            CommitPurpose::Integration,
        )
        .unwrap();

        assert_ne!(landed, base, "the deletion became a commit");
        assert_eq!(
            ok(path, &["rev-parse", &format!("{landed}^")]).unwrap(),
            base
        );
        assert_eq!(
            ok(path, &["ls-tree", "--name-only", "-r", &landed]).unwrap(),
            ".gitignore\na.txt",
            "the landed tree omits the deleted path"
        );
        assert_eq!(
            ok(path, &["show", &format!("{landed}:a.txt")]).unwrap(),
            "task edit"
        );
        assert_eq!(
            ok(path, &["status", "--porcelain"]).unwrap(),
            "A  c.txt",
            "the user's own staged file is untouched"
        );
    }

    #[test]
    fn committing_paths_records_a_change_that_only_deletes_files() {
        let dir = repo();
        let path = dir.path();
        std::fs::remove_file(path.join("b.txt")).unwrap();
        let change = commit_all(path, CommitPurpose::TaskResult).unwrap();
        let base = ok(path, &["rev-parse", &format!("{change}^")]).unwrap();
        ok(path, &["checkout", "-q", "-b", "landing", &base]).unwrap();
        ok(
            path,
            &["cherry-pick", "--no-commit", "--allow-empty", &change],
        )
        .unwrap();

        let landed = commit_paths(path, &["b.txt".into()], CommitPurpose::Integration).unwrap();

        assert_ne!(landed, base);
        assert_eq!(
            ok(path, &["ls-tree", "--name-only", "-r", &landed]).unwrap(),
            ".gitignore\na.txt"
        );
        assert_eq!(ok(path, &["status", "--porcelain"]).unwrap(), "");
        assert_eq!(
            commit_paths(path, &["b.txt".into()], CommitPurpose::Integration).unwrap(),
            landed,
            "a repeat landing adds nothing"
        );
    }

    #[test]
    fn a_path_no_tree_holds_lands_without_blocking_the_other_paths() {
        let dir = repo();
        let path = dir.path();
        std::fs::write(path.join("a.txt"), "task edit\n").unwrap();
        std::fs::remove_file(path.join("b.txt")).unwrap();
        let change = commit_all(path, CommitPurpose::TaskResult).unwrap();
        let base = ok(path, &["rev-parse", &format!("{change}^")]).unwrap();
        // An earlier landing removed the same file, so after the cherry-pick
        // this path is in no tree at all while a.txt still waits to be landed.
        ok(path, &["checkout", "-q", "-b", "landing", &base]).unwrap();
        ok(path, &["rm", "-q", "b.txt"]).unwrap();
        super::worktree::commit_staged(path, "chore: remove b earlier").unwrap();
        ok(
            path,
            &["cherry-pick", "--no-commit", "--allow-empty", &change],
        )
        .unwrap();

        let landed = commit_paths(
            path,
            &["a.txt".into(), "b.txt".into()],
            CommitPurpose::Integration,
        )
        .unwrap();

        assert_eq!(
            ok(path, &["show", &format!("{landed}:a.txt")]).unwrap(),
            "task edit",
            "the path git still knows landed"
        );
        assert_eq!(
            ok(path, &["ls-tree", "--name-only", "-r", &landed]).unwrap(),
            ".gitignore\na.txt"
        );
        assert_eq!(ok(path, &["status", "--porcelain"]).unwrap(), "");
        let unchanged = commit_paths(
            path,
            &["never-known.txt".into()],
            CommitPurpose::Integration,
        )
        .unwrap();
        assert_eq!(
            unchanged, landed,
            "a path git never knew adds no commit instead of an error"
        );
    }
}
