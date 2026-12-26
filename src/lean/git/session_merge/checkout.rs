//! What the checkout of main holds at the paths a fast-forward writes.
use super::*;

/// Every file in `tree` with a UTF-8 name, as all the incoming paths have.
pub(super) fn tracked(worktree: &Path, tree: &str) -> Result<BTreeSet<String>> {
    let arguments = ["ls-tree", "-r", "-z", "--name-only", "--full-tree", tree];
    Ok(utf8_names(worktree, &arguments)?.into_iter().collect())
}

/// The files that the checkout's index marks as left out of a sparse checkout
/// and that are absent, so their absence is not a deletion.
pub(super) fn left_out(worktree: &Path) -> Result<BTreeSet<String>> {
    Ok(utf8_names(worktree, &["ls-files", "-t", "-z"])?
        .into_iter()
        .filter_map(|entry| entry.strip_prefix("S ").map(str::to_owned))
        .filter(|path| worktree.join(path).symlink_metadata().is_err())
        .filter(|path| !is_behind_link(worktree, path))
        .collect())
}

/// Whether a link stands where `path` needs a directory. It is the user's, so
/// a file missing behind it is not one the sparse checkout left out.
fn is_behind_link(worktree: &Path, path: &str) -> bool {
    let mut parents = Path::new(path).ancestors().skip(1);
    parents.any(|parent| worktree.join(parent).is_symlink())
}

/// Whether `path` in the checkout is a directory itself, not a link to one.
fn is_directory(worktree: &Path, path: &str) -> bool {
    let found = worktree.join(path).symlink_metadata();
    found.is_ok_and(|found| found.is_dir())
}

/// The `incoming` paths whose content in the checkout can differ from `main`.
pub(super) fn local_candidates(
    worktree: &Path,
    main: &str,
    incoming: &[String],
    left_out: &BTreeSet<String>,
) -> Result<Vec<String>> {
    let tracked = tracked(worktree, main)?;
    // A directory where `main` has no file holds none of this path's content:
    // the files in it are incoming paths of their own.
    Ok(incoming
        .iter()
        .filter(|path| !left_out.contains(*path))
        .filter(|path| tracked.contains(*path) || !is_directory(worktree, path))
        .cloned()
        .collect())
}

/// Why a sparse checkout cannot take the `incoming` paths. There Git overwrites
/// untracked and ignored files, even with `--no-overwrite-ignore`.
pub(super) fn sparse_refusal(
    worktree: &Path,
    main: &str,
    incoming: &[String],
) -> Result<Option<String>> {
    let sparse = git(worktree, &["config", "--type=bool", "core.sparseCheckout"])?;
    if sparse.stdout.trim_ascii() != b"true" {
        return Ok(None);
    }
    let tracked = tracked(worktree, main)?;
    let mut found = files_for_directories(worktree, &tracked, incoming);
    found.extend(files_in_replaced_directories(worktree, &tracked, incoming)?);
    Ok((!found.is_empty()).then(|| {
        let files = found.into_iter().collect::<Vec<_>>().join(", ");
        format!("The merge would overwrite local files in the sparse checkout of main; move or remove them first: {files}")
    }))
}

/// Local files and links where the `incoming` paths need a directory.
fn files_for_directories(
    worktree: &Path,
    tracked: &BTreeSet<String>,
    incoming: &[String],
) -> BTreeSet<String> {
    incoming
        .iter()
        .flat_map(|path| Path::new(path).ancestors().skip(1))
        .filter_map(Path::to_str)
        .filter(|parent| !parent.is_empty() && !tracked.contains(*parent))
        .filter(|parent| {
            let found = worktree.join(parent).symlink_metadata();
            found.is_ok_and(|found| !found.is_dir())
        })
        .map(str::to_owned)
        .collect()
}

/// Files that `main` does not track, ignored ones included, in directories
/// that stand where `incoming` has a file or a link.
fn files_in_replaced_directories(
    worktree: &Path,
    tracked: &BTreeSet<String>,
    incoming: &[String],
) -> Result<Vec<String>> {
    let directories: Vec<_> = incoming
        .iter()
        .filter(|path| !tracked.contains(*path) && is_directory(worktree, path))
        .map(String::as_str)
        .collect();
    if directories.is_empty() {
        return Ok(Vec::new());
    }
    let mut arguments = vec!["--literal-pathspecs", "ls-files", "-z"];
    arguments.extend(["--cached", "--others", "--"]);
    arguments.extend(directories);
    let mut files = names(worktree, &arguments)?;
    files.retain(|file| !tracked.contains(file));
    Ok(files)
}
