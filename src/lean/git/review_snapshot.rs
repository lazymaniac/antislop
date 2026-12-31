//! The working tree as a commit for a code review, naming what it could not
//! read, and the listings a review reads from such a commit.

use super::changes::nul_paths;
use super::snapshots::{seal_index, with_scratch_index};
use super::stage::{SOURCE, stage_readable};
use super::*;
use crate::require;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::ErrorKind;

const NOT_STAGED: &str = "its current content was not staged";

pub(in crate::lean) struct ReviewSnapshot {
    pub commit: String,
    /// Raw error of each path the commit does not hold as it is now. A path
    /// ending in `/` is a directory that could not be listed.
    pub unreadable: BTreeMap<String, String>,
}

/// Like [`snapshot`], but a file that cannot be read does not fail it. A new
/// one is left out; a tracked one keeps its old content and is reported.
pub(in crate::lean) fn review_snapshot(dir: &Path) -> Result<ReviewSnapshot> {
    with_scratch_index(dir, |index| {
        let Pass { left, errors } = settled_pass(dir, index)?;
        let subject = CommitPurpose::ReviewSnapshot.subject();
        let commit = seal_index(dir, index, subject)?;
        let unreadable = unreadable(dir, &commit, left, &errors)?;
        Ok(ReviewSnapshot { commit, unreadable })
    })
}

/// What one staging left out of the index, and what Git said meanwhile.
struct Pass {
    left: Vec<String>,
    errors: String,
}

/// A second pass takes in what was written during the first, so what it still
/// leaves out is not a late write.
fn settled_pass(dir: &Path, index: &Path) -> Result<Pass> {
    let first = stage_pass(dir, index)?;
    if first.left.is_empty() {
        return Ok(first);
    }
    stage_pass(dir, index)
}

fn stage_pass(dir: &Path, index: &Path) -> Result<Pass> {
    let mut errors = stage_readable(dir, index)?;
    let mut left = Vec::new();
    let changed: &[&str] = &[
        "diff-files",
        "--relative",
        "--ignore-submodules=all",
        "--name-only",
        "-z",
    ];
    let new: &[&str] = &["ls-files", "--others", "--exclude-standard", "-z"];
    for listing in [changed, new] {
        let (paths, warnings) = left_out(dir, index, listing)?;
        left.extend(paths);
        errors.push_str(&warnings);
    }
    Ok(Pass { left, errors })
}

/// Paths whose content `index` does not hold, and what Git said meanwhile.
fn left_out(dir: &Path, index: &Path, listing: &[&str]) -> Result<(Vec<String>, String)> {
    let mut args = listing.to_vec();
    args.extend(SOURCE);
    let output = command(dir)
        .args(&args)
        .env("GIT_INDEX_FILE", index)
        .env("LC_ALL", "C")
        .output()?;
    let errors = String::from_utf8_lossy(&output.stderr).into_owned();
    require(output.status.success(), &errors)?;
    Ok((nul_paths(&output.stdout)?, errors))
}

/// Git names a path from the repository root; `dir` may be below it, so
/// `prefix` leads from the root to `dir`. Every path in `left` is reported,
/// also one Git gave no error for.
fn unreadable(
    dir: &Path,
    commit: &str,
    left: Vec<String>,
    errors: &str,
) -> Result<BTreeMap<String, String>> {
    let prefix = project_prefix(dir)?;
    let files = files_directory(dir, &prefix)?;
    let mut found: BTreeMap<String, String> = unlisted_directories(errors, &prefix).collect();
    found.extend(silently_unreadable(dir, &files, commit)?);
    for path in left {
        let raw = lines_about(errors, &format!("{prefix}{path}"))
            .or_else(|| read_error(&files.join(&path)))
            .unwrap_or_else(|| NOT_STAGED.to_owned());
        found.insert(path, raw);
    }
    Ok(found)
}

/// Where the files of `dir` are, which is not always `dir`: a private
/// repository keeps them elsewhere.
fn files_directory(dir: &Path, prefix: &str) -> Result<PathBuf> {
    let root = ok(dir, &["rev-parse", "--show-toplevel"])?;
    Ok(Path::new(&root).join(prefix))
}

/// The directory of the project's files and the paths Git knows there or does
/// not ignore. A deleted file is among them until it is staged.
pub(in crate::lean) fn working_files(dir: &Path) -> Result<(PathBuf, Vec<String>)> {
    let list: &[&str] = &[
        "ls-files",
        "--cached",
        "--others",
        "--exclude-standard",
        "-z",
    ];
    let output = git(dir, &[list, &SOURCE].concat())?;
    let reason = String::from_utf8_lossy(&output.stderr);
    require(output.status.success(), &format!("git ls-files: {reason}"))?;
    let mut paths = nul_paths(&output.stdout)?;
    paths.sort_unstable();
    // A file in conflict has an entry for each side.
    paths.dedup();
    Ok((files_directory(dir, &project_prefix(dir)?)?, paths))
}

/// Files Git says nothing about because it believes them unchanged.
fn silently_unreadable(dir: &Path, files: &Path, commit: &str) -> Result<Vec<(String, String)>> {
    let listed = tree_files(dir, commit)?.into_iter();
    Ok(listed
        .filter(TreeFile::is_file)
        .filter_map(|file| {
            let error = read_error(&files.join(&file.path))?;
            Some((file.path, error))
        })
        .collect())
}

fn unlisted_directories<'a>(
    errors: &'a str,
    prefix: &'a str,
) -> impl Iterator<Item = (String, String)> + 'a {
    errors.lines().filter_map(move |line| {
        let rest = line.strip_prefix("warning: could not open directory '")?;
        let (path, _) = rest.rsplit_once("': ")?;
        let below = path.strip_prefix(prefix)?;
        Some((below.to_owned(), line.to_owned()))
    })
}

fn lines_about(errors: &str, path: &str) -> Option<String> {
    let named = [format!("\"{path}\""), format!("'{path}'")];
    let start = format!("{path}: ");
    let lines: Vec<&str> = errors
        .lines()
        .filter(|line| line.starts_with(&start) || named.iter().any(|name| line.contains(name)))
        .collect();
    (!lines.is_empty()).then(|| lines.join("; "))
}

/// Why the current content of a regular file cannot be opened.
fn read_error(path: &Path) -> Option<String> {
    let opened = path.symlink_metadata().and_then(|found| {
        let opening_may_block = !found.is_file();
        if opening_may_block {
            Ok(())
        } else {
            File::open(path).map(drop)
        }
    });
    let error = opened.err()?;
    let gone = matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory);
    (!gone).then(|| error.to_string())
}

/// The paths of the regular files of `commit` below `dir`, relative to it.
pub(in crate::lean) fn tree_regular_paths(dir: &Path, commit: &str) -> Result<HashSet<String>> {
    let files = tree_files(dir, commit)?.into_iter();
    let files = files.filter(TreeFile::is_file);
    Ok(files.map(|file| file.path).collect())
}

/// The number of lines of each regular file of `commit` below `dir`, by its
/// path relative to it. A file without lines, empty or binary, counts as one,
/// so that it can still be named.
pub(in crate::lean) fn tree_line_counts(
    dir: &Path,
    commit: &str,
) -> Result<HashMap<String, usize>> {
    let mut files = tree_files(dir, commit)?;
    files.retain(TreeFile::is_file);
    let mut blobs = Blobs::open(dir)?;
    let mut counts = HashMap::new();
    for file in files {
        let text = blobs.text(&file.id)?;
        let lines = text.map_or(1, |text| text.lines().count().max(1));
        counts.insert(file.path, lines);
    }
    blobs.close()?;
    Ok(counts)
}

/// One entry of a commit's tree, directories expanded.
pub(in crate::lean) struct TreeFile {
    pub mode: String,
    pub id: String,
    pub bytes: u64,
    pub path: String,
}

impl TreeFile {
    /// A regular file, not a symlink or a submodule.
    pub(in crate::lean) fn is_file(&self) -> bool {
        self.mode.starts_with("100")
    }
}

/// The files of `commit` below `dir`, with paths relative to it.
pub(in crate::lean) fn tree_files(dir: &Path, commit: &str) -> Result<Vec<TreeFile>> {
    let output = git(dir, &["ls-tree", "-r", "-l", "-z", commit])?;
    require(
        output.status.success(),
        &format!("git ls-tree: {}", String::from_utf8_lossy(&output.stderr)),
    )?;
    nul_paths(&output.stdout)?
        .iter()
        .map(|record| tree_file(record))
        .collect()
}

fn tree_file(record: &str) -> Result<TreeFile> {
    let invalid = || Error::Invalid("git ls-tree: unexpected entry".into());
    let (header, path) = record.split_once('\t').ok_or_else(invalid)?;
    let fields: Vec<&str> = header.split_whitespace().collect();
    let [mode, _, id, size] = fields[..] else {
        return Err(invalid());
    };
    Ok(TreeFile {
        mode: mode.to_owned(),
        id: id.to_owned(),
        bytes: size.parse().unwrap_or(0),
        path: path.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::{NOT_STAGED, ReviewSnapshot, ok, review_snapshot};
    use std::fs;

    /// A snapshot while `write` changes `late.rs` as Git reads it.
    fn written_while_staged(write: &str) -> (ReviewSnapshot, String) {
        let dir = tempfile::tempdir().unwrap();
        let run = |args: &[&str]| ok(dir.path(), args).unwrap();
        run(&["init", "--quiet"]);
        run(&["config", "user.name", "t"]);
        run(&["config", "user.email", "t@t"]);
        run(&["commit", "-qm", "empty", "--allow-empty"]);
        run(&["config", "filter.late.clean", &format!("cat; {write}")]);
        fs::write(dir.path().join(".gitattributes"), "*.rs filter=late\n").unwrap();
        fs::write(dir.path().join("late.rs"), "fn late() {}\n").unwrap();
        let snapshot = review_snapshot(dir.path()).unwrap();
        let held = run(&["show", &format!("{}:late.rs", snapshot.commit)]);
        (snapshot, held)
    }

    #[test]
    fn a_file_written_once_while_staged_is_taken_in() {
        let once = "test -e .git/once || { touch .git/once; echo more >> late.rs; }";
        let (snapshot, held) = written_while_staged(once);
        assert_eq!(held, "fn late() {}\nmore");
        assert!(snapshot.unreadable.is_empty(), "{:?}", snapshot.unreadable);
    }

    #[test]
    fn a_file_that_still_differs_after_staging_is_reported() {
        let (snapshot, _) = written_while_staged("echo more >> late.rs");
        assert_eq!(snapshot.unreadable["late.rs"], NOT_STAGED);
    }
}
