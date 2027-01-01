use super::{stage::stage_source, *};
use std::collections::BTreeMap;
pub fn is_repository(dir: &Path) -> bool {
    git(dir, &["rev-parse", "--is-inside-work-tree"]).is_ok_and(|output| output.status.success())
}

pub fn session_branch(dir: &Path) -> Result<String> {
    ok(dir, &["symbolic-ref", "--quiet", "--short", "HEAD"]).or_else(|_| head(dir))
}

/// Read only a symbolic branch from an actual worktree, never a detached SHA
/// or the branch inherited by Git discovery from a parent directory.
pub fn worktree_branch(path: &Path) -> Result<String> {
    if !path.join(".git").is_file() {
        return Err(Error::Invalid(format!(
            "not a linked worktree: {}",
            path.display()
        )));
    }
    ok(path, &["symbolic-ref", "--quiet", "--short", "HEAD"])
}

fn require_worktree_branch(path: &Path, expected: &str) -> Result<()> {
    let actual = worktree_branch(path)?;
    if actual != expected {
        return Err(Error::Invalid(format!(
            "worktree branch {actual} differs from expected branch {expected}"
        )));
    }
    Ok(())
}

pub fn head(dir: &Path) -> Result<String> {
    ok(dir, &["rev-parse", "HEAD"])
}

pub fn tree_identity(dir: &Path, commit: &str) -> Result<String> {
    ok(dir, &["rev-parse", &format!("{commit}^{{tree}}")])
}

pub fn common_base(dir: &Path, left: &str, right: &str) -> Result<String> {
    ok(dir, &["merge-base", left, right])
}

fn require_same_checkout(project: &Path, path: &Path, branch: &str) -> Result<()> {
    let expected_project = worktree_project(project)?.canonicalize()?;
    let actual_project = worktree_project(path)?.canonicalize()?;
    if actual_project != expected_project {
        return Err(Error::Invalid(format!(
            "worktree {} belongs to a different project",
            path.display()
        )));
    }
    require_worktree_branch(path, branch)
}

/// A worktree on a new branch `branch` at `base`; reused if it exists.
pub fn add_worktree(project: &Path, path: &Path, branch: &str, base: &str) -> Result<()> {
    if path.exists() {
        return require_same_checkout(project, path, branch);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let target = path.to_string_lossy();
    let _held = entries::lock_for_one_command(project)?;
    if branch_exists(project, branch)? {
        // Reattach a preserved branch at its current tip. `git worktree add`
        // enforces that the branch is not already checked out elsewhere.
        ok(project, &["worktree", "add", "--quiet", &target, branch])?;
    } else {
        ok(
            project,
            &["worktree", "add", "--quiet", "-b", branch, &target, base],
        )?;
    }
    Ok(())
}

pub fn remove_worktree(project: &Path, path: &Path, branch: &str) -> Result<()> {
    require_worktree_branch(path, branch)?;
    let target = path.to_string_lossy();
    // One hold, so that a cancelled wait cannot leave the branch behind for
    // the next `add_worktree` to reattach at its old tip.
    let _held = entries::lock_for_one_command(project)?;
    ok(project, &["worktree", "remove", "--force", &target])?;
    let _ = git(project, &["branch", "-D", branch]);
    Ok(())
}

/// Keep an exact, lightweight history reference before deleting a clean view.
/// Normal removal refuses tracked/untracked edits, including changes racing the check;
/// ignored files go with the checkout, so a retired one leaves nothing on disk.
pub(crate) fn remove_clean_view(project: &Path, path: &Path, branch: &str) -> Result<()> {
    require_worktree_branch(path, branch)?;
    crate::require(
        is_clean(path),
        &format!(
            "worktree {} has uncommitted files; preserved",
            path.display()
        ),
    )?;
    let snapshot = view_snapshot_ref(path);
    let commit = head(path)?;
    ok(project, &["update-ref", &snapshot, &commit])?;
    entries_ok(project, &["worktree", "remove", &path.to_string_lossy()])?;
    delete_branch(project, branch)
}

/// Puts a detached checkout back to `commit`, without any hook. Ignored files,
/// such as build output, stay.
pub(crate) fn reset_to_commit(path: &Path, commit: &str) -> Result<()> {
    let checkout = ["checkout", "--quiet", "--force", "--detach", commit];
    ok(path, &[&NO_HOOKS[..], &checkout].concat())?;
    let clean = ["clean", "--quiet", "--force", "-d"];
    ok(path, &[&NO_HOOKS[..], &clean].concat()).map(drop)
}

/// Has Git note the times of the unchanged files of a checkout. Otherwise it
/// writes each file anew when it puts the checkout back, and a build tool takes
/// them all for changed.
pub(crate) fn note_times(path: &Path) -> Result<()> {
    let note = ["update-index", "-q", "--refresh"];
    // It reports a file that is changed as a failure.
    git(path, &[&NO_HOOKS[..], &note].concat()).map(drop)
}

/// Deletes what Git ignores in a checkout, such as build output, once the
/// checkout is larger than `limit` bytes: build tools add output for every
/// commit and never remove any. No hook runs.
pub(crate) fn limit_build_output(path: &Path, limit: u64) -> Result<()> {
    let bytes = size(path).map_err(|error| {
        Error::Invalid(format!("could not measure {}: {error}", path.display()))
    })?;
    if bytes <= limit {
        return Ok(());
    }
    delete_ignored(path)
}

/// Deletes what Git ignores in a checkout once its disk has less than `least`
/// bytes left. No hook runs.
pub(crate) fn keep_room(path: &Path, least: u64) -> Result<()> {
    if free_bytes(path)? >= least {
        return Ok(());
    }
    delete_ignored(path)
}

fn delete_ignored(path: &Path) -> Result<()> {
    let clean = ["clean", "--quiet", "--force", "-d", "-X"];
    ok(path, &[&NO_HOOKS[..], &clean].concat()).map(drop)
}

/// What the user may still write to the disk that holds `path`.
#[allow(clippy::unnecessary_cast, clippy::useless_conversion)]
fn free_bytes(path: &Path) -> Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| Error::Invalid(format!("no such path: {}", path.display())))?;
    // SAFETY: zeroes are a valid value of this structure of numbers.
    let mut disk: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: the name ends with a zero byte, and both outlive the call.
    if unsafe { libc::statvfs(name.as_ptr(), &raw mut disk) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    // The widths of both numbers differ between systems.
    Ok(disk.f_bavail as u64 * disk.f_frsize as u64)
}

/// Bytes of the files below `path`, without following links. Build tools link
/// one file into several directories; each link counts its share.
fn size(path: &Path) -> std::io::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    let mut bytes = 0;
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let metadata = entry.metadata()?;
        bytes += if metadata.is_dir() {
            size(&entry.path())?
        } else {
            metadata.len() / metadata.nlink().max(1)
        };
    }
    Ok(bytes)
}

pub(crate) fn restore_clean_view(project: &Path, path: &Path) -> Result<()> {
    let snapshot = view_snapshot_ref(path);
    let commit = ok(project, &["rev-parse", "--verify", &snapshot])?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| Error::Invalid("invalid view path".into()))?;
    add_worktree(project, path, &format!("antislop/{name}"), &commit)
}

/// Makes a worker's removed checkout again: from its branch, else from the
/// commit that was kept when its session ended and gave its branches up.
pub(crate) fn restore_work(project: &Path, path: &Path, session: &str) -> Result<()> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| Error::Invalid("invalid checkout path".into()))?;
    let branch = format!("antislop/{name}");
    if branch_exists(project, &branch)? {
        return add_worktree(project, path, &branch, &branch);
    }
    let kept = [
        view_snapshot_ref(path),
        session_history_ref(session, &branch),
    ];
    let commit = kept
        .iter()
        .find_map(|kept| ok(project, &["rev-parse", "--verify", "--quiet", kept]).ok())
        .ok_or_else(|| {
            Error::Invalid(
                "the folder this agent worked in was removed, and git no longer has its commit"
                    .into(),
            )
        })?;
    add_worktree(project, path, &branch, &commit)
}

/// Deletes the branch of a checkout that was opened again after its session
/// had given the branch up. The kept commit stays; a branch with newer work too.
pub(crate) fn delete_released_branch(project: &Path, session: &str, branch: &str) -> Result<()> {
    let commit = |name: &str| ok(project, &["rev-parse", "--verify", "--quiet", name]).ok();
    let kept = commit(&session_history_ref(session, branch));
    if kept.is_some() && kept == commit(&format!("refs/heads/{branch}")) {
        delete_branch(project, branch)?;
    }
    Ok(())
}

pub(crate) fn session_history_ref(session: &str, branch: &str) -> String {
    format!(
        "refs/antislop/session-history/{}/{}",
        crate::hash(session.as_bytes()),
        crate::hash(branch.as_bytes())
    )
}

pub(crate) fn view_history_commits(project: &Path) -> Result<BTreeMap<String, String>> {
    Ok(ok(
        project,
        &[
            "for-each-ref",
            "--format=%(refname) %(objectname)",
            "refs/antislop/view-history/",
        ],
    )?
    .lines()
    .filter_map(|line| line.split_once(' '))
    .map(|(reference, commit)| (reference.to_owned(), commit.to_owned()))
    .collect())
}

pub(crate) fn keep_view_history(project: &Path, path: &Path, commit: &str) -> Result<()> {
    ok(project, &["update-ref", &view_snapshot_ref(path), commit]).map(|_| ())
}

pub(crate) fn checked_out_branches(project: &Path) -> Result<BTreeMap<String, PathBuf>> {
    let list = entries_ok(project, &["worktree", "list", "--porcelain"])?;
    Ok(list
        .split("\n\n")
        .filter_map(|entry| {
            let field = |prefix| entry.lines().find_map(|line| line.strip_prefix(prefix));
            Some((
                field("branch ")?.to_owned(),
                PathBuf::from(field("worktree ")?),
            ))
        })
        .collect())
}

pub(crate) fn move_worktree(project: &Path, from: &Path, to: &Path) -> Result<()> {
    let (from, to) = (from.to_string_lossy(), to.to_string_lossy());
    entries_ok(project, &["worktree", "move", &from, &to]).map(|_| ())
}

pub(crate) fn view_snapshot_ref(path: &Path) -> String {
    format!(
        "refs/antislop/view-history/{}",
        crate::hash(path.as_os_str().as_encoded_bytes())
    )
}

/// Remove only the checkout of retired writer work; its branch retains all commits.
/// Declared outputs must be committed; ignored files go with the checkout.
pub(crate) fn remove_clean_writer(
    project: &Path,
    path: &Path,
    branch: &str,
    outputs: &[String],
) -> Result<()> {
    require_worktree_branch(path, branch)?;
    for output in outputs {
        crate::require(
            Parent::is_below(output),
            "invalid artifact path; writer worktree preserved",
        )?;
        match path.join(output).symlink_metadata() {
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        }
        if ok(path, &["--literal-pathspecs", "ls-files", "--", output])?.is_empty() {
            return Err(Error::Invalid(format!(
                "uncommitted artifact {output} (possibly ignored); writer worktree preserved"
            )));
        }
    }
    entries_ok(project, &["worktree", "remove", &path.to_string_lossy()]).map(|_| ())
}

/// Forgets worktrees whose directories are gone.
pub fn prune_worktrees(project: &Path) -> Result<()> {
    entries_ok(project, &["worktree", "prune"]).map(|_| ())
}

pub(crate) fn is_registered_worktree(project: &Path, path: &Path) -> Result<bool> {
    let resolved = match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => parent.canonicalize().ok().map(|parent| parent.join(name)),
        _ => None,
    };
    let list = entries_ok(project, &["worktree", "list", "--porcelain"])?;
    Ok(list
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(Path::new)
        .any(|listed| listed == path || resolved.as_deref() == Some(listed)))
}

/// Whether a checkout has no uncommitted change, ignored files aside.
pub fn is_clean(path: &Path) -> bool {
    ok(path, &["status", "--porcelain"]).is_ok_and(|status| status.is_empty())
}

/// Local branches whose names start with `prefix`.
pub fn branches(project: &Path, prefix: &str) -> Result<Vec<String>> {
    let pattern = format!("refs/heads/{prefix}");
    Ok(ok(
        project,
        &["for-each-ref", "--format=%(refname:lstrip=2)", &pattern],
    )?
    .lines()
    .map(str::to_owned)
    .collect())
}

/// Whether the branch exists; an unreadable repository is an error.
pub fn branch_exists(project: &Path, branch: &str) -> Result<bool> {
    branch_exists_as(project, branch, format_args!("branch {branch}"))
}

pub(in crate::lean) fn branch_exists_as(
    project: &Path,
    branch: &str,
    description: impl std::fmt::Display,
) -> Result<bool> {
    let reference = format!("refs/heads/{branch}");
    let found = git(project, &["show-ref", "--verify", "--quiet", &reference])?;
    match found.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => Err(Error::Invalid(format!(
            "cannot inspect {description}: {}",
            String::from_utf8_lossy(&found.stderr).trim()
        ))),
    }
}

/// Deletes a branch no worktree has checked out.
pub fn delete_branch(project: &Path, branch: &str) -> Result<()> {
    entries_ok(project, &["branch", "-D", branch]).map(|_| ())
}

/// Renames a branch, so the work on it is kept when its name is needed again.
pub fn rename_branch(project: &Path, from: &str, to: &str) -> Result<()> {
    entries_ok(project, &["branch", "-m", from, to]).map(|_| ())
}

pub fn remove_worktree_keep_branch(project: &Path, path: &Path) -> Result<()> {
    let target = path.to_string_lossy();
    let _ = entries_git(project, &["worktree", "remove", "--force", &target]);
    Ok(())
}

/// Commits everything the worker changed. Returns the new HEAD (unchanged if
/// the worker changed nothing).
pub fn commit_all(worktree: &Path, purpose: CommitPurpose) -> Result<String> {
    stage_source(worktree, None)?;
    commit_staged(worktree, purpose.subject())
}

pub(crate) fn commit_all_with_message(worktree: &Path, message: &str) -> Result<String> {
    stage_source(worktree, None)?;
    commit_staged(worktree, message)
}

pub(super) fn commit_staged(worktree: &Path, message: &str) -> Result<String> {
    if !git(worktree, &["diff", "--cached", "--quiet"])?
        .status
        .success()
    {
        ok(
            worktree,
            &["commit", "--quiet", "--no-verify", "-m", message],
        )?;
    }
    head(worktree)
}

/// A commit with the changes `(base, result)` of several writers laid on
/// `onto`, made in a scratch worktree. A change already contained in `onto`
/// (it was integrated and committed) is skipped; one that does not apply is
/// an error saying which.
pub enum CombineResult {
    Applied(String),
    Conflicted(String),
}

pub fn combine(
    project: &Path,
    scratch: &Path,
    onto: &str,
    changes: &[(String, String)],
) -> Result<String> {
    match combine_or_conflict(project, scratch, onto, changes)? {
        CombineResult::Applied(commit) => Ok(commit),
        CombineResult::Conflicted(detail) => Err(Error::Invalid(detail)),
    }
}

/// A content conflict is recoverable input; other Git failures remain errors.
pub fn combine_or_conflict(
    project: &Path,
    scratch: &Path,
    onto: &str,
    changes: &[(String, String)],
) -> Result<CombineResult> {
    combine_or_conflict_with_outputs(project, scratch, onto, changes, &[])
}

pub(crate) fn combine_checkpoint_or_conflict(
    project: &Path,
    scratch: &Path,
    onto: &str,
    base: &str,
    result: &str,
    outputs: &[String],
) -> Result<CombineResult> {
    combine_or_conflict_with_outputs(
        project,
        scratch,
        onto,
        &[(base.to_owned(), result.to_owned())],
        outputs,
    )
}

fn combine_or_conflict_with_outputs(
    project: &Path,
    scratch: &Path,
    onto: &str,
    changes: &[(String, String)],
    outputs: &[String],
) -> Result<CombineResult> {
    let branch = format!(
        "antislop/combine-{}",
        scratch
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
    );
    if scratch.exists()
        && let Err(Error::Cancelled) = remove_worktree(project, scratch, &branch)
    {
        // `add_worktree` would reuse the leftover checkout.
        return Err(Error::Cancelled);
    }
    if branch_exists(project, &branch)? {
        delete_branch(project, &branch)?;
    }
    add_worktree(project, scratch, &branch, onto)?;
    let file = scratch.with_extension("patch");
    let result = apply_changes(project, scratch, onto, changes, outputs, &file);
    let conflicted = result.is_err()
        && ok(scratch, &["diff", "--name-only", "--diff-filter=U"])
            .is_ok_and(|files| !files.trim().is_empty());
    let result = match result {
        Ok(commit) => Ok(CombineResult::Applied(commit)),
        Err(error) if conflicted => Ok(CombineResult::Conflicted(error.to_string())),
        Err(error) => Err(error),
    };
    let _ = std::fs::remove_file(&file);
    let cleanup = remove_worktree(project, scratch, &branch);
    if result.is_ok() {
        entries::unless_cancelled(cleanup)?;
    }

    result
}

fn apply_changes(
    project: &Path,
    scratch: &Path,
    onto: &str,
    changes: &[(String, String)],
    outputs: &[String],
    file: &Path,
) -> Result<String> {
    for (base, change) in changes {
        apply_change(project, scratch, onto, base, change, outputs, file)?;
    }
    stage_source(scratch, None)?;
    // `stage_source` already staged an output this change removed, so git keeps
    // neither a file nor an index entry for it and would reject it as a
    // pathspec; `--force` is here for the outputs the worktree still holds.
    let held = outputs
        .iter()
        .filter(|output| scratch.join(output).symlink_metadata().is_ok())
        .map(String::as_str)
        .collect::<Vec<_>>();
    if !held.is_empty() {
        let mut stage_outputs = vec!["--literal-pathspecs", "add", "--all", "--force", "--"];
        stage_outputs.extend(held);
        ok(scratch, &stage_outputs)?;
    }
    commit_staged(scratch, CommitPurpose::DependencySnapshot.subject())
}

fn apply_change(
    project: &Path,
    scratch: &Path,
    onto: &str,
    base: &str,
    change: &str,
    outputs: &[String],
    file: &Path,
) -> Result<()> {
    if git(scratch, &["merge-base", "--is-ancestor", change, "HEAD"])?
        .status
        .success()
    {
        return Ok(());
    }
    let patch = source_and_artifact_patch(project, base, change, outputs)?;
    if patch.trim().is_empty() {
        return Ok(());
    }
    std::fs::write(file, format!("{patch}\n"))?;
    let path = file.to_string_lossy();
    apply_patch(scratch, onto, base, change, &path)
}

// Explicit artifact inputs are overlaid separately; composing source views
// must not replay runtime files accidentally captured by older workers.
fn source_and_artifact_patch(
    dir: &Path,
    base: &str,
    rev: &str,
    outputs: &[String],
) -> Result<String> {
    let mut patch = super::changes::source_patch(dir, base, rev)?;
    let ignored_outputs = outputs
        .iter()
        .filter(|path| path.starts_with(".antislop/"))
        .collect::<Vec<_>>();
    if ignored_outputs.is_empty() {
        return Ok(patch);
    }
    let mut args = vec![
        "--literal-pathspecs",
        "-c",
        "core.quotePath=false",
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--binary",
        "--full-index",
        "-M",
        base,
        rev,
        "--",
    ];
    args.extend(ignored_outputs.into_iter().map(String::as_str));
    let output = git(dir, &args)?;
    crate::require(
        output.status.success(),
        &format!(
            "git diff: {}",
            crate::lean::agent::clip_tail(&String::from_utf8_lossy(&output.stderr), 8000)
        ),
    )?;
    let artifact_patch = String::from_utf8_lossy(&output.stdout);
    if !patch.is_empty() && !artifact_patch.is_empty() && !patch.ends_with('\n') {
        patch.push('\n');
    }
    patch.push_str(&artifact_patch);
    Ok(patch)
}

fn apply_patch(scratch: &Path, onto: &str, base: &str, change: &str, path: &str) -> Result<()> {
    if git(scratch, &["apply", "--check", "-R", path])?
        .status
        .success()
    {
        return Ok(());
    }
    ok(scratch, &["apply", "--3way", "--index", path]).map_err(|error| {
        Error::Invalid(format!(
            "the change {base}..{change} does not apply to {onto}: {error}"
        ))
    })?;
    Ok(())
}
