use super::stage::stage_source;
use super::*;
use std::fs;
pub fn snapshot(dir: &Path, purpose: CommitPurpose) -> Result<String> {
    snapshot_with_artifacts(dir, &[], purpose)
}

/// Include explicit artifact outputs in a scratch index, keeping the user's
/// real index untouched even when those documents are ignored.
pub(crate) fn snapshot_with_artifacts(
    dir: &Path,
    outputs: &[String],
    purpose: CommitPurpose,
) -> Result<String> {
    let files = super::artifacts::artifact_files(dir, outputs, false)?;
    let subject = purpose.subject();
    with_scratch_index(dir, |scratch| write_snapshot(dir, scratch, subject, &files))
}

/// Runs `work` on a copy of the index, so the user's own stays untouched.
pub(super) fn with_scratch_index<T>(
    dir: &Path,
    work: impl FnOnce(&Path) -> Result<T>,
) -> Result<T> {
    let index = PathBuf::from(ok(dir, &["rev-parse", "--git-path", "index"])?);
    let index = absolute_index(dir, index);
    let scratch = snapshot_index(&index);
    let result = copy_index(&index, &scratch).and_then(|()| work(&scratch));
    let _ = std::fs::remove_file(scratch);
    result
}

fn copy_index(index: &Path, scratch: &Path) -> Result<()> {
    if index.exists() {
        fs::copy(index, scratch)?;
        // Git compares the time of the index with that of a file to notice an
        // edit made just after the index was written. A copy with a new time,
        // as on Linux, would hide such an edit.
        let written = fs::metadata(index)?.modified()?;
        fs::File::options()
            .write(true)
            .open(scratch)?
            .set_modified(written)?;
    }
    Ok(())
}

/// A commit on top of HEAD holding what `index` holds.
pub(super) fn seal_index(dir: &Path, index: &Path, message: &str) -> Result<String> {
    let tree = with_index(dir, index, &["write-tree"])?;
    ok(dir, &["commit-tree", &tree, "-p", "HEAD", "-m", message])
}

fn absolute_index(dir: &Path, index: PathBuf) -> PathBuf {
    if index.is_absolute() {
        index
    } else {
        dir.join(index)
    }
}

fn snapshot_index(index: &Path) -> PathBuf {
    index.with_file_name(format!(
        "antislop-snapshot-{}-{}.index",
        std::process::id(),
        crate::id()
    ))
}

fn write_snapshot(dir: &Path, scratch: &Path, message: &str, outputs: &[String]) -> Result<String> {
    stage_source(dir, Some(scratch))?;
    if !outputs.is_empty() {
        let mut args = vec!["--literal-pathspecs", "add", "--force", "--"];
        args.extend(outputs.iter().map(String::as_str));
        with_index(dir, scratch, &args)?;
    }
    seal_index(dir, scratch, message)
}

fn with_index(dir: &Path, index: &Path, args: &[&str]) -> Result<String> {
    let output = super::command(dir)
        .args(args)
        .env("GIT_INDEX_FILE", index)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned());
    }
    Err(Error::Invalid(format!(
        "git {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

/// Commits exactly `files` as they are in the working tree, whatever else
/// the user has staged or changed.
///
/// A path already in that state adds nothing. A deletion the caller staged is
/// in neither the index nor the worktree, so `add` would reject it and only
/// HEAD can still record the removal; a path HEAD does not hold either is
/// absent on both sides, so `commit --only` would reject it as well.
pub fn commit_paths(dir: &Path, files: &[String], purpose: CommitPurpose) -> Result<String> {
    commit_paths_with_message(dir, files, purpose.subject())
}

pub(crate) fn commit_paths_with_message(
    dir: &Path,
    files: &[String],
    message: &str,
) -> Result<String> {
    let names = files.iter().map(String::as_str).collect::<Vec<_>>();
    let indexed = listed_paths(dir, &["ls-files", "--cached"], &names)?;
    let (mut tracked, mut untracked, mut absent) = (Vec::new(), Vec::new(), Vec::new());
    for name in &names {
        if indexed.contains(name.as_bytes()) {
            tracked.push(*name);
        } else if dir.join(name).symlink_metadata().is_ok() {
            untracked.push(*name);
        } else {
            absent.push(*name);
        }
    }
    // Updating index paths respects ignore rules for new files without
    // rejecting tracked files beneath ignored directories; `--all` takes the
    // files the worktree holds alone, so an ignored one still errors.
    add_paths(dir, "--update", &tracked)?;
    add_paths(dir, "--all", &untracked)?;
    // Of the paths neither the index nor the worktree holds, HEAD records the
    // ones it still has; the rest already match it.
    let mut known = tracked;
    known.extend(untracked);
    let held = listed_paths(dir, &["ls-tree", "--name-only", "-r", "HEAD"], &absent)?;
    known.extend(
        absent
            .into_iter()
            .filter(|name| held.contains(name.as_bytes())),
    );
    commit_staged_paths(dir, &known, message)
}

/// Names git lists for `paths`, as raw bytes so names it does not decode as
/// UTF-8 still compare exactly. `listing` is the listing command with its own
/// flags; `-z` and the pathspec separator are added here.
fn listed_paths(
    dir: &Path,
    listing: &[&str],
    paths: &[&str],
) -> Result<std::collections::HashSet<Vec<u8>>> {
    if paths.is_empty() {
        // Without a pathspec git would list every entry it holds.
        return Ok(std::collections::HashSet::new());
    }
    let mut args = vec!["--literal-pathspecs"];
    args.extend(listing);
    args.extend(["-z", "--"]);
    args.extend(paths.iter().copied());
    let listed = git(dir, &args)?;
    crate::require(
        listed.status.success(),
        &String::from_utf8_lossy(&listed.stderr),
    )?;
    Ok(listed
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(<[u8]>::to_vec)
        .collect())
}

fn add_paths(dir: &Path, flag: &str, paths: &[&str]) -> Result<()> {
    if paths.is_empty() {
        return Ok(());
    }
    let mut add = vec!["--literal-pathspecs", "add", flag, "--"];
    add.extend(paths.iter().copied());
    ok(dir, &add)?;
    Ok(())
}

/// Commits `known`, the paths git still has a file, index entry or HEAD entry
/// for. When none of them differs from HEAD there is nothing to record, and a
/// `git commit --only` without a path would be an error rather than a no-op.
fn commit_staged_paths(dir: &Path, known: &[&str], message: &str) -> Result<String> {
    if known.is_empty() || staged_paths_clean(dir, known)? {
        return head(dir);
    }
    commit_only_paths(dir, known, message)?;
    head(dir)
}

fn staged_paths_clean(dir: &Path, files: &[&str]) -> Result<bool> {
    let mut staged = vec![
        "--literal-pathspecs",
        "diff",
        "--cached",
        "--quiet",
        "HEAD",
        "--",
    ];
    staged.extend(files.iter().copied());
    Ok(git(dir, &staged)?.status.success())
}

fn commit_only_paths(dir: &Path, files: &[&str], message: &str) -> Result<()> {
    let mut commit = vec![
        "--literal-pathspecs",
        "commit",
        "--quiet",
        "--only",
        "-m",
        message,
        "--",
    ];
    commit.extend(files.iter().copied());
    ok(dir, &commit)?;
    Ok(())
}

/// Paths with uncommitted changes, untracked ones included. A directory with
/// nothing but untracked files is one entry that ends in `/`.
pub fn uncommitted(dir: &Path) -> Result<Vec<String>> {
    // Not `ok()`: trimming would eat the leading space of " M path".
    let status = git(dir, &["status", "--porcelain=v1", "-z", "--no-renames"])?;
    crate::require(
        status.status.success(),
        &format!(
            "git status: {}",
            String::from_utf8_lossy(&status.stderr).trim()
        ),
    )?;
    Ok(String::from_utf8_lossy(&status.stdout)
        .split('\0')
        .filter(|entry| entry.len() > 3)
        .map(|entry| entry[3..].to_owned())
        .collect())
}

/// Stable identity of the integrated files, including uncommitted content.
/// Git's copied index reuses unchanged objects; no repository text enters SQLite.
pub fn integrated_fingerprint(project: &Path) -> Result<String> {
    let snapshot = snapshot(project, CommitPurpose::FinalAuditSnapshot)?;
    ok(project, &["rev-parse", &format!("{snapshot}^{{tree}}")])
}

/// Overlay only proven artifact inputs onto an isolated starting tree. Never
/// touch the primary index/HEAD or pull unrelated changes from a producer.
pub(crate) fn base_with_artifacts(
    dir: &Path,
    base: &str,
    artifacts: &std::collections::BTreeMap<String, String>,
) -> Result<String> {
    if artifacts.is_empty() {
        return Ok(base.into());
    }
    let index = absolute_index(
        dir,
        PathBuf::from(ok(dir, &["rev-parse", "--git-path", "index"])?),
    );
    let scratch = snapshot_index(&index);
    let result = (|| {
        with_index(dir, &scratch, &["read-tree", base])?;
        for (path, commit) in artifacts {
            crate::lean::tasks::validate_artifact_output(path)?;
            let entry = ok(dir, &["--literal-pathspecs", "ls-tree", commit, "--", path])?;
            let (info, _) = entry
                .split_once('\t')
                .ok_or_else(|| Error::Invalid("missing artifact tree entry".into()))?;
            let fields = info.split_whitespace().collect::<Vec<_>>();
            crate::require(
                fields.len() == 3 && matches!(fields[0], "100644" | "100755"),
                "artifact input must be a regular blob",
            )?;
            with_index(
                dir,
                &scratch,
                &[
                    "update-index",
                    "--add",
                    "--cacheinfo",
                    fields[0],
                    fields[2],
                    path,
                ],
            )?;
        }
        let tree = with_index(dir, &scratch, &["write-tree"])?;
        ok(
            dir,
            &[
                "commit-tree",
                &tree,
                "-p",
                base,
                "-m",
                "chore: prepare artifact inputs",
            ],
        )
    })();
    let _ = std::fs::remove_file(scratch);
    result
}
