use super::*;

use std::collections::BTreeSet;
use std::io::Write;
use std::process::Stdio;

mod checkout;
use checkout::{left_out, local_candidates, sparse_refusal, tracked};

/// Refs that keep the user's uncommitted files as they were before a merge
/// combined them with the session's changes.
const LOCAL_CHANGES: &str = "refs/antislop/local-changes";

#[derive(Debug, PartialEq, Eq)]
pub enum SessionMergeOutcome {
    Succeeded {
        commit: String,
        /// Files whose uncommitted changes were combined with the merge.
        combined: Vec<String>,
        /// Where those files are kept as they were before.
        backup: Option<String>,
    },
    /// `files` need a decision in `checkout`; `main` has not moved.
    Conflicts {
        checkout: PathBuf,
        files: Vec<String>,
        /// The conflict is with uncommitted edits, not with commits on main.
        local_changes: bool,
    },
    Failed {
        details: String,
    },
    MissingInputs {
        inputs: Vec<String>,
    },
}

/// A merge that is either complete or waiting in the conflict checkout.
enum Merged {
    Tree(String),
    Conflicts(Vec<String>),
}

/// Merge a preserved session branch into the local `main` branch. The result
/// is prepared completely before `main` moves. Uncommitted changes in the
/// checkout of `main` stay: files the merge does not touch are left alone and
/// the others are merged three-way. Conflicts open in `scratch`, a checkout
/// owned by the runtime; the next call continues from what was resolved there.
pub fn merge_session_into_main(
    project: &Path,
    session_branch: &str,
    scratch: &Path,
) -> Result<SessionMergeOutcome> {
    if !project.is_dir() {
        return Ok(SessionMergeOutcome::MissingInputs {
            inputs: vec![format!("project directory {}", project.display())],
        });
    }
    if session_branch.trim().is_empty() {
        return Ok(SessionMergeOutcome::MissingInputs {
            inputs: vec!["preserved session branch".into()],
        });
    }
    let branch_check = git(project, &["check-ref-format", "--branch", session_branch])?;
    if !branch_check.status.success() {
        return Ok(SessionMergeOutcome::Failed {
            details: format!(
                "git check-ref-format --branch {session_branch}: {}",
                stderr(&branch_check)
            ),
        });
    }
    let Some(main) = resolve_ref(project, "refs/heads/main")? else {
        return Ok(SessionMergeOutcome::MissingInputs {
            inputs: vec!["local main branch (refs/heads/main)".into()],
        });
    };
    let Some(source) = resolve_ref(project, &format!("refs/heads/{session_branch}"))? else {
        return Ok(SessionMergeOutcome::MissingInputs {
            inputs: vec![format!("preserved session branch {session_branch}")],
        });
    };
    if is_ancestor(project, &source, &main)? {
        close_scratch(project, scratch)?;
        return Ok(SessionMergeOutcome::Succeeded {
            commit: main,
            combined: Vec::new(),
            backup: None,
        });
    }

    let commit = match merge_commits(project, scratch, &main, &source, session_branch)? {
        Ok(commit) => commit,
        Err(files) => {
            return Ok(SessionMergeOutcome::Conflicts {
                checkout: scratch.to_owned(),
                files,
                local_changes: false,
            });
        }
    };
    let outcome = match checked_out_branches(project)?.remove("refs/heads/main") {
        Some(worktree) => update_checkout(&worktree, scratch, &main, &commit)?,
        None => {
            let update = git(project, &["update-ref", "refs/heads/main", &commit, &main])?;
            if update.status.success() {
                merged(commit)
            } else {
                SessionMergeOutcome::Failed {
                    details: format!(
                        "git update-ref refs/heads/main {commit} {main}: {}",
                        stderr(&update)
                    ),
                }
            }
        }
    };
    if matches!(outcome, SessionMergeOutcome::Succeeded { .. }) {
        close_scratch(project, scratch)?;
    }
    Ok(outcome)
}

fn merged(commit: String) -> SessionMergeOutcome {
    SessionMergeOutcome::Succeeded {
        commit,
        combined: Vec::new(),
        backup: None,
    }
}

/// The merge commit of `main` and `source`, or the files left to resolve.
fn merge_commits(
    project: &Path,
    scratch: &Path,
    main: &str,
    source: &str,
    branch: &str,
) -> Result<std::result::Result<String, Vec<String>>> {
    // While uncommitted edits are being resolved, the checkout already holds
    // the finished merge of exactly these commits.
    if scratch.exists() {
        let parents = ok(scratch, &["rev-parse", "HEAD^@"]).unwrap_or_default();
        if parents.lines().eq([main, source]) {
            return head(scratch).map(Ok);
        }
    }
    let tree = match merge_trees(project, scratch, main, source)? {
        Merged::Tree(tree) => tree,
        Merged::Conflicts(files) => return Ok(Err(files)),
    };
    let message = format!("Merge branch '{branch}'");
    ok(
        project,
        &[
            "commit-tree",
            &tree,
            "-p",
            main,
            "-p",
            source,
            "-m",
            &message,
        ],
    )
    .map(Ok)
}

/// Merge two commits without a checkout. A conflict opens `scratch`; a
/// checkout already holding the same merge supplies its resolution.
fn merge_trees(project: &Path, scratch: &Path, ours: &str, theirs: &str) -> Result<Merged> {
    if holds_merge(scratch, ours, theirs)? {
        return resolution(scratch);
    }
    let output = git(project, &["merge-tree", "--write-tree", ours, theirs])?;
    if output.status.success() {
        let text = String::from_utf8_lossy(&output.stdout);
        return Ok(Merged::Tree(
            text.lines().next().unwrap_or_default().to_owned(),
        ));
    }
    crate::require(
        output.status.code() == Some(1),
        &format!(
            "git merge-tree --write-tree {ours} {theirs}: {}",
            git_output(&output)
        ),
    )?;
    close_scratch(project, scratch)?;
    if let Some(parent) = scratch.parent() {
        std::fs::create_dir_all(parent)?;
    }
    ok(
        project,
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            &scratch.to_string_lossy(),
            ours,
        ],
    )?;
    let merge = git(scratch, &["merge", "--no-ff", "--no-commit", theirs])?;
    let files = unmerged(scratch)?;
    crate::require(
        !files.is_empty() || merge.status.success(),
        &format!("git merge {theirs}: {}", git_output(&merge)),
    )?;
    if files.is_empty() {
        return resolution(scratch);
    }
    Ok(Merged::Conflicts(files))
}

fn holds_merge(scratch: &Path, ours: &str, theirs: &str) -> Result<bool> {
    if !scratch.exists() {
        return Ok(false);
    }
    let merging = git(scratch, &["rev-parse", "--verify", "-q", "MERGE_HEAD"])?;
    let merging = String::from_utf8_lossy(&merging.stdout).trim().to_owned();
    // A snapshot of the same uncommitted files is a new commit every time.
    Ok(!merging.is_empty()
        && head(scratch)? == ours
        && (merging == theirs
            || tree_identity(scratch, &merging)? == tree_identity(scratch, theirs)?
                && ok(scratch, &["rev-parse", &format!("{merging}^1")])?
                    == ok(scratch, &["rev-parse", &format!("{theirs}^1")])?))
}

fn resolution(scratch: &Path) -> Result<Merged> {
    let mut open: BTreeSet<String> = unmerged(scratch)?.into_iter().collect();
    if open.is_empty() {
        ok(scratch, &["add", "--update"])?;
        for path in resolved_paths(scratch)? {
            if has_conflict_markers(&scratch.join(&path)) {
                open.insert(path);
            }
        }
    }
    if open.is_empty() {
        ok(scratch, &["write-tree"]).map(Merged::Tree)
    } else {
        Ok(Merged::Conflicts(open.into_iter().collect()))
    }
}

fn unmerged(dir: &Path) -> Result<Vec<String>> {
    names(dir, &["diff", "--name-only", "--diff-filter=U", "-z"])
}

/// Files that were in conflict in this checkout and have been staged since.
fn resolved_paths(dir: &Path) -> Result<BTreeSet<String>> {
    Ok(names(dir, &["ls-files", "--resolve-undo", "-z"])?
        .into_iter()
        .filter_map(|entry| entry.split_once('\t').map(|(_, path)| path.to_owned()))
        .collect())
}

fn has_conflict_markers(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|bytes| {
        bytes
            .split(|byte| *byte == b'\n')
            .any(|line| line.starts_with(b"<<<<<<< ") || line.starts_with(b">>>>>>> "))
    })
}

fn close_scratch(project: &Path, scratch: &Path) -> Result<()> {
    if is_registered_worktree(project, scratch)? {
        ok(
            project,
            &["worktree", "remove", "--force", &scratch.to_string_lossy()],
        )?;
    }
    Ok(())
}

/// Move the checked-out `main` from `main` to `commit`, keeping every
/// uncommitted change.
fn update_checkout(
    worktree: &Path,
    scratch: &Path,
    main: &str,
    commit: &str,
) -> Result<SessionMergeOutcome> {
    if let Some(details) = unfinished_merge(worktree)? {
        return Ok(SessionMergeOutcome::Failed { details });
    }
    let arguments = ["diff", "--name-only", "--no-renames", "-z", main, commit];
    let incoming = names(worktree, &arguments)?;
    let local = LocalFiles::read(worktree, main, &incoming)?;
    if let Some(details) = sparse_refusal(worktree, main, &incoming)? {
        return Ok(SessionMergeOutcome::Failed { details });
    }
    if local.paths.is_empty() {
        let update = fast_forward(worktree, commit)?.map(|()| merged(commit.to_owned()));
        return Ok(update.unwrap_or_else(|details| SessionMergeOutcome::Failed { details }));
    }
    match merge_trees(worktree, scratch, commit, &local.commit)? {
        Merged::Tree(tree) => update_around(worktree, main, commit, local, &tree),
        Merged::Conflicts(files) => Ok(SessionMergeOutcome::Conflicts {
            checkout: scratch.to_owned(),
            files,
            local_changes: true,
        }),
    }
}

fn unfinished_merge(worktree: &Path) -> Result<Option<String>> {
    Ok((!unmerged(worktree)?.is_empty()).then(|| {
        format!(
            "The checkout of main at {} has an unfinished merge with conflicts; finish or abort it first.",
            worktree.display()
        )
    }))
}

/// Set the `local` files aside, move `main` to `commit` and put them back as
/// they are in the `combined` tree.
fn update_around(
    worktree: &Path,
    main: &str,
    commit: &str,
    local: LocalFiles,
    combined: &str,
) -> Result<SessionMergeOutcome> {
    let backup = format!("{LOCAL_CHANGES}/{}", &commit[..12]);
    ok(worktree, &["update-ref", &backup, &local.commit])?;
    local.place(worktree, main, true)?;
    if let Err(details) = fast_forward(worktree, commit)? {
        local.restore(worktree)?;
        ok(worktree, &["update-ref", "-d", &backup])?;
        return Ok(SessionMergeOutcome::Failed { details });
    }
    local.place(worktree, combined, false).map_err(|error| {
        Error::Invalid(format!(
            "main is merged at {commit}, but your uncommitted changes could not be put back: {error}. They are kept in {backup}"
        ))
    })?;
    Ok(SessionMergeOutcome::Succeeded {
        commit: commit.to_owned(),
        combined: local.paths,
        backup: Some(backup),
    })
}

fn fast_forward(worktree: &Path, commit: &str) -> Result<std::result::Result<(), String>> {
    // A clean status does not show ignored files, which Git would overwrite.
    let arguments = [
        "merge",
        "--ff-only",
        "--no-overwrite-ignore",
        "--quiet",
        commit,
    ];
    let output = git(worktree, &arguments)?;
    Ok(if output.status.success() {
        Ok(())
    } else {
        Err(format!(
            "git {}: {}",
            arguments.join(" "),
            git_output(&output)
        ))
    })
}

/// The incoming paths that also hold uncommitted changes, with a commit of
/// their current content on top of `main`. Its second parent is the index.
struct LocalFiles {
    paths: Vec<String>,
    /// Files the sparse checkout keeps off the disk.
    left_out: BTreeSet<String>,
    commit: String,
    index: String,
}

impl LocalFiles {
    fn read(worktree: &Path, main: &str, incoming: &[String]) -> Result<Self> {
        let left_out = left_out(worktree)?;
        let tree = working_tree(worktree, main, incoming, &left_out)?;
        let staged = ok(worktree, &["write-tree"])?;
        let paths = changed_paths(worktree, main, [&tree, &staged], incoming)?;
        let message = "Uncommitted changes before a merge into main";
        let index = ok(
            worktree,
            &["commit-tree", &staged, "-p", main, "-m", message],
        )?;
        let commit = ok(
            worktree,
            &[
                "commit-tree",
                &tree,
                "-p",
                main,
                "-p",
                &index,
                "-m",
                message,
            ],
        )?;
        Ok(Self {
            paths,
            left_out,
            commit,
            index,
        })
    }

    /// Put the files and their staged versions back as they were read.
    fn restore(&self, worktree: &Path) -> Result<()> {
        self.place(worktree, &self.index, true)?;
        self.place(worktree, &self.commit, false)
    }

    /// Make the files in the checkout match `tree`, and with `staged` also the
    /// index. Files left out of the sparse checkout are never written.
    fn place(&self, worktree: &Path, tree: &str, staged: bool) -> Result<()> {
        let known = tracked(worktree, tree)?;
        let (present, absent): (Vec<_>, Vec<_>) = self
            .paths
            .iter()
            .cloned()
            .partition(|path| known.contains(path));
        if staged && !absent.is_empty() {
            let arguments = ["update-index", "--force-remove", "-z", "--stdin"];
            run_git(worktree, None, &arguments, &absent)?;
        }
        Parent::remove_files(worktree, &absent)?;
        let (unwritten, written): (Vec<_>, Vec<_>) = present
            .into_iter()
            .partition(|path| self.left_out.contains(path));
        if !staged {
            return restore_paths(worktree, tree, &["--worktree"], &written);
        }
        restore_paths(worktree, tree, &["--worktree", "--staged"], &written)?;
        restore_paths(worktree, tree, &["--staged"], &unwritten)?;
        // Staging an entry drops its mark.
        let arguments = ["update-index", "--skip-worktree", "-z", "--stdin"];
        run_git(worktree, None, &arguments, &unwritten).map(drop)
    }
}

/// The tree of `main` with the `incoming` files as they are in the checkout.
fn working_tree(
    worktree: &Path,
    main: &str,
    incoming: &[String],
    left_out: &BTreeSet<String>,
) -> Result<String> {
    let directory = tempfile::tempdir()?;
    let index = directory.path().join("index");
    run_git(worktree, Some(&index), &["read-tree", main], &[])?;
    // Unlike `git add`, this also takes ignored files the merge would
    // overwrite, and records files that are missing as deleted.
    run_git(
        worktree,
        Some(&index),
        &["update-index", "--add", "--remove", "-z", "--stdin"],
        &local_candidates(worktree, main, incoming, left_out)?,
    )?;
    run_git(worktree, Some(&index), &["write-tree"], &[])
}

/// The `incoming` paths that differ from `main` in one of the `trees`.
fn changed_paths(
    worktree: &Path,
    main: &str,
    trees: [&str; 2],
    incoming: &[String],
) -> Result<Vec<String>> {
    let incoming: BTreeSet<_> = incoming.iter().collect();
    let mut paths = BTreeSet::new();
    for tree in trees {
        let arguments = ["diff", "--name-only", "--no-renames", "-z", main, tree];
        paths.extend(
            names(worktree, &arguments)?
                .into_iter()
                .filter(|path| incoming.contains(path)),
        );
    }
    Ok(paths.into_iter().collect())
}

/// Restore `paths` from `tree` into the `targets`: the checkout, the index or
/// both.
fn restore_paths(worktree: &Path, tree: &str, targets: &[&str], paths: &[String]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let source = format!("--source={tree}");
    let mut arguments = vec!["--literal-pathspecs", "restore", &source];
    arguments.extend(targets);
    arguments.extend(["--pathspec-from-file=-", "--pathspec-file-nul"]);
    run_git(worktree, None, &arguments, paths).map(drop)
}

/// Run Git with NUL-separated paths on stdin and, optionally, another index.
fn run_git(dir: &Path, index: Option<&Path>, args: &[&str], paths: &[String]) -> Result<String> {
    let mut command = command(dir);
    command
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    let mut child = command.spawn()?;
    let mut input = child.stdin.take().expect("piped stdin");
    let written = paths.iter().try_for_each(|path| write!(input, "{path}\0"));
    drop(input);
    let output = child.wait_with_output()?;
    crate::require(
        output.status.success(),
        &format!("git {}: {}", args.join(" "), git_output(&output)),
    )?;
    written?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// NUL-separated names printed by a Git command.
fn names(dir: &Path, args: &[&str]) -> Result<Vec<String>> {
    name_bytes(dir, args)?
        .into_iter()
        .map(|name| {
            String::from_utf8(name)
                .map_err(|_| Error::Invalid("a changed file name is not valid UTF-8".into()))
        })
        .collect()
}

/// The printed names that are UTF-8, for listings that also hold files the
/// merge does not change.
fn utf8_names(dir: &Path, args: &[&str]) -> Result<Vec<String>> {
    Ok(name_bytes(dir, args)?
        .into_iter()
        .filter_map(|name| String::from_utf8(name).ok())
        .collect())
}

fn name_bytes(dir: &Path, args: &[&str]) -> Result<Vec<Vec<u8>>> {
    let output = git(dir, args)?;
    crate::require(
        output.status.success(),
        &format!("git {}: {}", args.join(" "), git_output(&output)),
    )?;
    Ok(output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
        .map(<[u8]>::to_vec)
        .collect())
}

fn resolve_ref(project: &Path, reference: &str) -> Result<Option<String>> {
    let output = git(
        project,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{reference}^{{commit}}"),
        ],
    )?;
    if output.status.success() {
        return Ok(Some(
            String::from_utf8_lossy(&output.stdout).trim().to_owned(),
        ));
    }
    if output.status.code() == Some(1) {
        return Ok(None);
    }
    Err(Error::Invalid(format!(
        "git rev-parse --verify {reference}: {}",
        stderr(&output)
    )))
}

fn is_ancestor(project: &Path, ancestor: &str, descendant: &str) -> Result<bool> {
    let output = git(
        project,
        &["merge-base", "--is-ancestor", ancestor, descendant],
    )?;
    match output.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(Error::Invalid(format!(
            "git merge-base --is-ancestor {ancestor} {descendant}: {}",
            stderr(&output)
        ))),
    }
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).trim().to_owned()
}

fn git_output(output: &std::process::Output) -> String {
    let stdout_text = String::from_utf8_lossy(&output.stdout);
    let stdout = stdout_text.trim();
    let stderr = stderr(output);
    match (stdout.is_empty(), stderr.is_empty()) {
        (false, false) => format!("{stdout}\n{stderr}"),
        (false, true) => stdout.to_owned(),
        (true, false) => stderr,
        (true, true) => format!("git exited with {}", output.status),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    mod outside;
    mod sparse;

    fn repo() -> tempfile::TempDir {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path();
        run(path, &["init", "--initial-branch=main"]);
        run(path, &["config", "user.name", "Session Merge Test"]);
        run(
            path,
            &["config", "user.email", "session-merge@example.test"],
        );
        std::fs::write(path.join("base.txt"), "base\n").unwrap();
        run(path, &["add", "base.txt"]);
        run(path, &["commit", "-m", "base"]);
        directory
    }

    fn run(path: &Path, args: &[&str]) -> String {
        ok(path, args).unwrap()
    }

    #[test]
    fn merge_updates_main_ref_when_main_is_not_checked_out() {
        let directory = repo();
        let path = directory.path();
        let base = run(path, &["rev-parse", "HEAD"]);
        run(path, &["branch", "antislop/session/test", &base]);
        run(path, &["checkout", "antislop/session/test"]);
        std::fs::write(path.join("session.txt"), "session result\n").unwrap();
        run(path, &["add", "session.txt"]);
        run(path, &["commit", "-m", "session result"]);
        run(path, &["checkout", "-b", "user-work"]);

        let outcome = merge(path, "antislop/session/test").unwrap();
        let SessionMergeOutcome::Succeeded { commit, .. } = outcome else {
            panic!("expected merge success, got {outcome:?}");
        };
        assert_eq!(run(path, &["rev-parse", "refs/heads/main"]), commit);
        assert_eq!(
            run(path, &["rev-parse", "HEAD"]),
            run(path, &["rev-parse", "refs/heads/user-work"])
        );
        assert_eq!(
            run(path, &["show", "refs/heads/main:session.txt"]),
            "session result"
        );
        assert_eq!(run(path, &["rev-parse", &format!("{commit}^1")]), base);
    }

    #[test]
    fn checked_out_main_merges_session_and_preserves_conflict_state() {
        let directory = repo();
        let path = directory.path();
        let base = run(path, &["rev-parse", "HEAD"]);
        run(path, &["branch", "antislop/session/test", &base]);
        run(path, &["checkout", "antislop/session/test"]);
        std::fs::write(path.join("session.txt"), "session result\n").unwrap();
        run(path, &["add", "session.txt"]);
        run(path, &["commit", "-m", "session result"]);
        run(path, &["checkout", "main"]);
        let outcome = merge(path, "antislop/session/test").unwrap();
        let SessionMergeOutcome::Succeeded { commit, .. } = outcome else {
            panic!("expected merge success, got {outcome:?}");
        };
        assert_eq!(run(path, &["rev-parse", "HEAD"]), commit);
        assert_eq!(run(path, &["show", "HEAD:session.txt"]), "session result");

        let conflict_repo = repo();
        let conflict = conflict_repo.path();
        let base = run(conflict, &["rev-parse", "HEAD"]);
        run(conflict, &["branch", "antislop/session/conflict", &base]);
        run(conflict, &["checkout", "antislop/session/conflict"]);
        std::fs::write(conflict.join("base.txt"), "session edit\n").unwrap();
        run(conflict, &["add", "base.txt"]);
        run(conflict, &["commit", "-m", "session edit"]);
        run(conflict, &["checkout", "main"]);
        std::fs::write(conflict.join("base.txt"), "main edit\n").unwrap();
        run(conflict, &["add", "base.txt"]);
        run(conflict, &["commit", "-m", "main edit"]);
        let main_before = run(conflict, &["rev-parse", "HEAD"]);

        let outcome = merge(conflict, "antislop/session/conflict").unwrap();
        assert_eq!(
            outcome,
            SessionMergeOutcome::Conflicts {
                checkout: scratch(conflict),
                files: vec!["base.txt".into()],
                local_changes: false,
            }
        );
        assert_eq!(run(conflict, &["rev-parse", "HEAD"]), main_before);
        assert_eq!(
            std::fs::read_to_string(conflict.join("base.txt")).unwrap(),
            "main edit\n"
        );
        assert!(run(conflict, &["status", "--porcelain"]).is_empty());
    }

    #[test]
    fn missing_main_and_session_refs_are_reported() {
        let directory = tempfile::tempdir().unwrap();
        run(directory.path(), &["init", "--initial-branch=other"]);
        let outcome = merge(directory.path(), "antislop/session/missing").unwrap();
        assert_eq!(
            outcome,
            SessionMergeOutcome::MissingInputs {
                inputs: vec!["local main branch (refs/heads/main)".into()],
            }
        );
    }

    #[test]
    fn missing_project_directory_is_reported_as_missing_input() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing-project");
        assert_eq!(
            merge(&missing, "antislop/session/missing").unwrap(),
            SessionMergeOutcome::MissingInputs {
                inputs: vec![format!("project directory {}", missing.display())],
            }
        );
    }

    /// A session branch and a checkout of main that both start from ten lines.
    fn diverged(session: impl FnOnce(&Path), local: impl FnOnce(&Path)) -> tempfile::TempDir {
        let directory = repo();
        let path = directory.path();
        std::fs::write(path.join("lines.txt"), lines(&[])).unwrap();
        std::fs::write(path.join("other.txt"), "other\n").unwrap();
        run(path, &["add", "."]);
        run(path, &["commit", "-m", "lines"]);
        branch_off(path, session, local);
        directory
    }

    /// Commit `session` on its own branch, then apply `local` on main.
    fn branch_off(path: &Path, session: impl FnOnce(&Path), local: impl FnOnce(&Path)) {
        run(path, &["checkout", "-b", BRANCH]);
        session(path);
        run(path, &["add", "--all"]);
        run(path, &["commit", "-m", "session"]);
        run(path, &["checkout", "main"]);
        local(path);
    }

    const BRANCH: &str = "feat/session";

    fn lines(changes: &[(usize, &str)]) -> String {
        (1..=10)
            .map(|line| {
                changes
                    .iter()
                    .find(|(changed, _)| *changed == line)
                    .map_or(format!("line {line}\n"), |(_, text)| format!("{text}\n"))
            })
            .collect()
    }

    fn read(path: &Path, name: &str) -> String {
        std::fs::read_to_string(path.join(name)).unwrap()
    }

    /// Have the checkout ignore files matching `pattern`.
    fn exclude(path: &Path, pattern: &str) {
        std::fs::create_dir_all(path.join(".git/info")).unwrap();
        std::fs::write(path.join(".git/info/exclude"), format!("{pattern}\n")).unwrap();
    }

    fn scratch(project: &Path) -> PathBuf {
        project.join(".git/session-merge")
    }

    fn merge(project: &Path, branch: &str) -> Result<SessionMergeOutcome> {
        merge_session_into_main(project, branch, &scratch(project))
    }

    #[test]
    fn a_merge_removes_only_its_own_merge_checkout() {
        let directory = diverged(
            |path| std::fs::write(path.join("lines.txt"), lines(&[(1, "session")])).unwrap(),
            |path| std::fs::write(path.join("lines.txt"), lines(&[(1, "main")])).unwrap(),
        );
        let path = directory.path();
        run(path, &["commit", "-am", "main"]);
        let other = path.join(".git/other-checkout");
        run(
            path,
            &["worktree", "add", "--detach", &other.to_string_lossy()],
        );
        std::fs::remove_dir_all(&other).unwrap();
        let scratch = scratch(path);
        let other_is_kept = || assert!(is_registered_worktree(path, &other).unwrap());
        let conflicts = || {
            let outcome = merge(path, BRANCH).unwrap();
            assert!(
                matches!(outcome, SessionMergeOutcome::Conflicts { .. }),
                "{outcome:?}"
            );
        };

        conflicts();
        std::fs::remove_dir_all(&scratch).unwrap();
        assert!(is_registered_worktree(path, &scratch).unwrap());
        conflicts();
        other_is_kept();

        std::fs::write(scratch.join("lines.txt"), lines(&[(1, "both")])).unwrap();
        run(&scratch, &["add", "lines.txt"]);
        let outcome = merge(path, BRANCH).unwrap();

        assert_eq!(outcome, merged(run(path, &["rev-parse", "main"])));
        assert_eq!(read(path, "lines.txt"), lines(&[(1, "both")]));
        assert!(!scratch.exists());
        assert!(!is_registered_worktree(path, &scratch).unwrap());
        other_is_kept();
        assert!(matches!(
            merge(path, BRANCH).unwrap(),
            SessionMergeOutcome::Succeeded { .. }
        ));
        other_is_kept();
    }

    #[test]
    fn changes_in_other_files_stay_exactly_as_they_are() {
        let directory = diverged(
            |path| std::fs::write(path.join("lines.txt"), lines(&[(1, "session")])).unwrap(),
            |path| {
                std::fs::write(path.join("base.txt"), "staged\n").unwrap();
                run(path, &["add", "base.txt"]);
                std::fs::write(path.join("other.txt"), "unstaged\n").unwrap();
                std::fs::write(path.join("new.txt"), "untracked\n").unwrap();
            },
        );
        let path = directory.path();
        let before = run(path, &["status", "--porcelain"]);

        let outcome = merge(path, BRANCH).unwrap();
        assert_eq!(outcome, merged(run(path, &["rev-parse", "main"])));
        assert_eq!(run(path, &["status", "--porcelain"]), before);
        assert_eq!(read(path, "lines.txt"), lines(&[(1, "session")]));
        assert_eq!(read(path, "other.txt"), "unstaged\n");
        assert_eq!(
            run(path, &["rev-parse", "main^2"]),
            run(path, &["rev-parse", BRANCH])
        );
    }

    #[test]
    fn changes_in_the_same_files_are_combined_and_backed_up() {
        let directory = diverged(
            |path| {
                std::fs::write(path.join("lines.txt"), lines(&[(1, "session")])).unwrap();
                std::fs::write(path.join("other.txt"), "other\nsession\n").unwrap();
                std::fs::write(path.join("same.txt"), "same\n").unwrap();
            },
            |path| {
                std::fs::write(path.join("lines.txt"), lines(&[(9, "staged")])).unwrap();
                run(path, &["add", "lines.txt"]);
                std::fs::write(path.join("lines.txt"), lines(&[(9, "local")])).unwrap();
                std::fs::write(path.join("same.txt"), "same\n").unwrap();
                // Git itself would overwrite an ignored file silently.
                std::fs::create_dir_all(path.join(".git/info")).unwrap();
                std::fs::write(path.join(".git/info/exclude"), "same.txt\n").unwrap();
            },
        );
        let path = directory.path();

        let outcome = merge(path, BRANCH).unwrap();
        let SessionMergeOutcome::Succeeded {
            commit,
            combined,
            backup: Some(backup),
        } = outcome
        else {
            panic!("expected combined changes, got {outcome:?}");
        };
        assert_eq!(run(path, &["rev-parse", "HEAD"]), commit);
        assert_eq!(combined, ["lines.txt", "same.txt"]);
        assert_eq!(
            read(path, "lines.txt"),
            lines(&[(1, "session"), (9, "local")])
        );
        assert_eq!(read(path, "other.txt"), "other\nsession\n");
        assert_eq!(run(path, &["status", "--porcelain"]), "M lines.txt");
        // Both the working copy and the staged version can be recovered.
        let kept = |revision: &str| run(path, &["show", &format!("{revision}:lines.txt")]);
        assert_eq!(kept(&backup), lines(&[(9, "local")]).trim());
        assert_eq!(kept(&format!("{backup}^2")), lines(&[(9, "staged")]).trim());
        assert!(!scratch(path).exists());
    }

    #[test]
    fn a_locally_deleted_file_stays_deleted_or_becomes_a_conflict() {
        for (session, conflict) in [("line 1\n", false), ("session\n", true)] {
            let directory = diverged(
                |path| {
                    std::fs::write(path.join("base.txt"), "session\n").unwrap();
                    std::fs::write(path.join("added.txt"), session).unwrap();
                    if conflict {
                        std::fs::write(path.join("lines.txt"), session).unwrap();
                    }
                },
                |path| std::fs::remove_file(path.join("lines.txt")).unwrap(),
            );
            let path = directory.path();
            let outcome = merge(path, BRANCH).unwrap();
            assert_eq!(
                matches!(outcome, SessionMergeOutcome::Conflicts { .. }),
                conflict,
                "{outcome:?}"
            );
            assert!(!path.join("lines.txt").exists());
        }
    }

    #[test]
    fn conflicting_local_changes_leave_main_alone_until_they_are_resolved() {
        let directory = diverged(
            |path| std::fs::write(path.join("lines.txt"), lines(&[(5, "session")])).unwrap(),
            |path| std::fs::write(path.join("lines.txt"), lines(&[(5, "local")])).unwrap(),
        );
        let path = directory.path();
        let main = run(path, &["rev-parse", "main"]);
        let conflict = SessionMergeOutcome::Conflicts {
            checkout: scratch(path),
            files: vec!["lines.txt".into()],
            local_changes: true,
        };

        assert_eq!(merge(path, BRANCH).unwrap(), conflict);
        assert_eq!(run(path, &["rev-parse", "main"]), main);
        assert_eq!(read(path, "lines.txt"), lines(&[(5, "local")]));
        // Staging a file that still has markers does not count as resolved.
        run(&scratch(path), &["add", "lines.txt"]);
        assert_eq!(merge(path, BRANCH).unwrap(), conflict);

        let resolved = lines(&[(5, "session and local")]);
        std::fs::write(scratch(path).join("lines.txt"), &resolved).unwrap();
        run(&scratch(path), &["add", "lines.txt"]);
        let outcome = merge(path, BRANCH).unwrap();
        assert!(
            matches!(&outcome, SessionMergeOutcome::Succeeded { combined, .. } if combined == &["lines.txt"]),
            "{outcome:?}"
        );
        assert_eq!(read(path, "lines.txt"), resolved);
        assert_eq!(
            run(path, &["show", "main:lines.txt"]),
            lines(&[(5, "session")]).trim()
        );
        assert!(!scratch(path).exists());
    }

    #[test]
    fn a_conflict_between_commits_and_then_with_local_changes_is_resolved_in_turn() {
        let directory = diverged(
            |path| std::fs::write(path.join("lines.txt"), lines(&[(5, "session")])).unwrap(),
            |path| {
                std::fs::write(path.join("lines.txt"), lines(&[(5, "main")])).unwrap();
                run(path, &["commit", "-am", "main"]);
                std::fs::write(path.join("lines.txt"), lines(&[(5, "local")])).unwrap();
            },
        );
        let path = directory.path();
        for (step, text) in [(false, "both"), (true, "both and local")] {
            let outcome = merge(path, BRANCH).unwrap();
            assert!(
                matches!(outcome, SessionMergeOutcome::Conflicts { local_changes, .. } if local_changes == step),
                "{outcome:?}"
            );
            std::fs::write(scratch(path).join("lines.txt"), lines(&[(5, text)])).unwrap();
            run(&scratch(path), &["add", "lines.txt"]);
        }
        let outcome = merge(path, BRANCH).unwrap();
        assert!(
            matches!(outcome, SessionMergeOutcome::Succeeded { .. }),
            "{outcome:?}"
        );
        assert_eq!(read(path, "lines.txt"), lines(&[(5, "both and local")]));
        assert_eq!(
            run(path, &["show", "main:lines.txt"]),
            lines(&[(5, "both")]).trim()
        );
    }

    #[test]
    fn a_refused_update_puts_local_changes_back() {
        let directory = diverged(
            |path| {
                std::fs::write(path.join("lines.txt"), lines(&[(1, "session")])).unwrap();
                std::fs::create_dir(path.join("blocked")).unwrap();
                std::fs::write(path.join("blocked/file.txt"), "session\n").unwrap();
            },
            |path| {
                std::fs::write(path.join("lines.txt"), lines(&[(9, "staged")])).unwrap();
                run(path, &["add", "lines.txt"]);
                std::fs::write(path.join("lines.txt"), lines(&[(9, "local")])).unwrap();
                // An untracked file where the session adds a directory.
                std::fs::write(path.join("blocked"), "mine\n").unwrap();
            },
        );
        let path = directory.path();
        let state = || {
            (
                run(path, &["rev-parse", "main"]),
                run(path, &["status", "--porcelain"]),
                run(path, &["diff", "--cached"]),
                read(path, "lines.txt"),
                read(path, "blocked"),
            )
        };
        let before = state();

        let outcome = merge(path, BRANCH).unwrap();
        assert!(
            matches!(&outcome, SessionMergeOutcome::Failed { details } if details.contains("blocked")),
            "{outcome:?}"
        );
        assert_eq!(state(), before);
        assert!(run(path, &["for-each-ref", LOCAL_CHANGES]).is_empty());
    }
}
