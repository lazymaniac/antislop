//! What the checkout of main holds at the paths a fast-forward writes.
use super::*;
use std::fs;

/// Every file in `tree` with a UTF-8 name, as all the incoming paths have.
pub(super) fn tracked(worktree: &Path, tree: &str) -> Result<BTreeSet<String>> {
    let arguments = ["ls-tree", "-r", "-z", "--name-only", "--full-tree", tree];
    Ok(utf8_names(worktree, &arguments)?.into_iter().collect())
}

/// The paths where `tree` has a submodule.
fn submodules(worktree: &Path, tree: &str) -> Result<BTreeSet<String>> {
    let arguments = ["ls-tree", "-r", "-z", "--full-tree", tree];
    Ok(utf8_names(worktree, &arguments)?
        .into_iter()
        .filter(|entry| entry.starts_with("160000 "))
        .filter_map(|entry| Some(entry.split_once('\t')?.1.to_owned()))
        .collect())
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

/// Why the checkout cannot take the `incoming` paths of `commit`: Git would
/// drop files of the user that are not set aside with the `local` ones.
pub(super) fn overwrite_refusal(
    worktree: &Path,
    main: &str,
    commit: &str,
    incoming: &[String],
    local: &LocalFiles,
) -> Result<Option<String>> {
    let on_main = tracked(worktree, main)?;
    let staged = tracked(worktree, &local.index)?;
    let ignore_case = is_enabled(worktree, "core.ignoreCase")?;
    let mut found = files_replaced_by_main(worktree, main, local)?;
    found.extend(displaced(staged, incoming, ignore_case));
    found.retain(|path| !incoming.contains(path));
    // In a sparse checkout Git overwrites untracked and ignored files, even
    // with `--no-overwrite-ignore`.
    if is_enabled(worktree, "core.sparseCheckout")? {
        let added = incoming.iter().filter(|path| !on_main.contains(*path));
        found.extend(files_for_directories(worktree, incoming));
        found.extend(files_in_directories(worktree, added)?);
    }
    found.retain(|path| !on_main.contains(path));
    found.extend(replaced_submodules(worktree, main, commit)?);
    Ok((!found.is_empty()).then(|| {
        let files = found.into_iter().collect::<Vec<_>>().join(", ");
        format!("The merge would overwrite local files in the checkout of main; first move or remove them, and unstage those that are staged: {files}")
    }))
}

fn is_enabled(worktree: &Path, setting: &str) -> Result<bool> {
    let value = git(worktree, &["config", "--type=bool", setting])?;
    Ok(value.stdout.trim_ascii() == b"true")
}

/// Files on disk that Git drops when it writes files of `main` back to set the
/// `local` ones aside.
fn files_replaced_by_main(
    worktree: &Path,
    main: &str,
    local: &LocalFiles,
) -> Result<BTreeSet<String>> {
    let (mut written, _) = split(worktree, main, &local.paths)?;
    written.retain(|path| !local.left_out.contains(path));
    let mut found = files_for_directories(worktree, &written);
    // Restoring a submodule does not touch its directory.
    let submodules = submodules(worktree, main)?;
    written.retain(|path| !submodules.contains(path));
    found.extend(files_in_directories(worktree, &written)?);
    Ok(found)
}

/// Those of the `staged` files that cannot be in one checkout with `paths`: a
/// file where one of them needs a directory, or the reverse. Git drops a staged
/// file without refusing if it is the same on disk.
fn displaced(
    staged: BTreeSet<String>,
    paths: &[String],
    ignore_case: bool,
) -> impl Iterator<Item = String> {
    let on_disk = move |path: &str| {
        if ignore_case {
            path.to_ascii_lowercase()
        } else {
            path.to_owned()
        }
    };
    let directories: BTreeSet<_> = directories_of(paths).map(on_disk).collect();
    let files: BTreeSet<_> = paths.iter().map(|path| on_disk(path)).collect();
    staged.into_iter().filter(move |path| {
        let path = on_disk(path);
        directories.contains(&path) || is_below(&path, &files)
    })
}

/// Whether `path` needs a directory where one of the `files` is.
fn is_below(path: &String, files: &BTreeSet<String>) -> bool {
    directories_of([path]).any(|directory| files.contains(directory))
}

/// Submodules of `main` that hold work of the user and are at or below a file
/// of `commit`. Git deletes their directories without refusing.
fn replaced_submodules(worktree: &Path, main: &str, commit: &str) -> Result<Vec<String>> {
    let files = &tracked(worktree, commit)? - &submodules(worktree, commit)?;
    Ok(submodules(worktree, main)?
        .into_iter()
        .filter(|path| files.contains(path) || is_below(path, &files))
        .filter(|path| is_directory(worktree, path) && holds_work(&worktree.join(path)))
        .map(|path| format!("{path}/"))
        .collect())
}

/// Whether the directory of a submodule has more in it than a checkout Git can
/// create again, or cannot be read.
fn holds_work(submodule: &Path) -> bool {
    // `.git` is a file if Git keeps the repository outside the directory.
    if !submodule.join(".git").is_file() {
        return fs::read_dir(submodule).map_or(true, |mut entries| entries.next().is_some());
    }
    let mut arguments = vec!["status", "--porcelain", "--ignored"];
    arguments.extend(["--untracked-files=normal", "--ignore-submodules=none"]);
    let status = git(submodule, &arguments);
    !status.is_ok_and(|status| status.status.success() && status.stdout.is_empty())
}

/// Every directory above one of the `paths`.
fn directories_of<'a>(
    paths: impl IntoIterator<Item = &'a String>,
) -> impl Iterator<Item = &'a str> {
    let parents = |path| Path::new(path).ancestors().skip(1);
    let directories = paths.into_iter().flat_map(parents).filter_map(Path::to_str);
    directories.filter(|directory| !directory.is_empty())
}

/// Files and links on disk where the `paths` need a directory.
fn files_for_directories(worktree: &Path, paths: &[String]) -> BTreeSet<String> {
    directories_of(paths)
        .filter(|parent| {
            let found = worktree.join(parent).symlink_metadata();
            found.is_ok_and(|found| !found.is_dir())
        })
        .map(str::to_owned)
        .collect()
}

/// Files, ignored ones included, in directories that stand where `paths` have
/// a file or a link. A repository of its own is named as a whole.
fn files_in_directories<'a>(
    worktree: &Path,
    paths: impl IntoIterator<Item = &'a String>,
) -> Result<Vec<String>> {
    let mut files = Vec::new();
    for path in paths
        .into_iter()
        .filter(|path| is_directory(worktree, path))
    {
        let directory = worktree.join(path);
        if directory.join(".git").exists() {
            files.push(format!("{path}/"));
            continue;
        }
        // Asked from the top, Git misses a directory whose name differs in case.
        let arguments = ["ls-files", "-z", "--cached", "--others", "--full-name"];
        files.extend(names(&directory, &arguments)?);
    }
    Ok(files)
}
