use super::*;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::File;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::process::Output;

pub fn diff_stat(dir: &Path, base: &str, result: &str) -> Result<String> {
    ok(dir, &["diff", "--stat", base, result])
}

/// How much a change touches.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeStat {
    pub files: u64,
    pub added: u64,
    pub removed: u64,
}

impl ChangeStat {
    /// Reads `3 files changed, 12 insertions(+), 4 deletions(-)`, of which git
    /// leaves out what is zero.
    fn parse(short: &str) -> Self {
        let count = |unit: &str| {
            let part = short.split(',').find(|part| part.contains(unit));
            let count = part.and_then(|part| part.split_whitespace().next());
            count.and_then(|count| count.parse().ok()).unwrap_or(0)
        };
        Self {
            files: count("changed"),
            added: count("insertion"),
            removed: count("deletion"),
        }
    }
}

/// How much `rev` changes since `base`, or the working tree with its new files
/// when `rev` is `None`.
pub fn change_stat(dir: &Path, base: &str, rev: Option<&str>) -> Result<ChangeStat> {
    let mut args = vec!["diff", "--shortstat", "--no-ext-diff", "-M", base];
    args.extend(rev);
    let mut stat = ChangeStat::parse(&ok(dir, &args)?);
    if rev.is_none() {
        add_untracked(dir, &mut stat)?;
    }
    Ok(stat)
}

/// Git compares no file it does not know yet.
fn add_untracked(dir: &Path, stat: &mut ChangeStat) -> Result<()> {
    /// Bytes whose lines are counted; beyond them only files are.
    const READ: u64 = 8 << 20;
    let mut left = READ;
    for path in untracked(dir)? {
        let path = dir.join(path);
        stat.files += 1;
        // The agent may move it away at any time.
        let size = path
            .symlink_metadata()
            .map_or(0, |file| if file.is_file() { file.len() } else { 0 });
        if size == 0 || size > left {
            continue;
        }
        left -= size;
        stat.added += std::fs::read(&path).map_or(0, |bytes| lines(&bytes));
    }
    Ok(())
}

/// The files below `dir` that git does not know yet and does not ignore.
fn untracked(dir: &Path) -> Result<Vec<OsString>> {
    listed(dir, &["--others"])
}

/// What git ignores in the checkout `dir`: files, and directories that hold
/// nothing else.
pub(in crate::lean) fn ignored(dir: &Path) -> Result<Vec<PathBuf>> {
    let listed = listed(dir, &["--others", "--ignored", "--directory"])?;
    // Read as components, a path loses the slash that ends a directory.
    let paths = listed.iter().map(|path| Path::new(path).components());
    Ok(paths.map(|path| path.as_path().to_owned()).collect())
}

/// The files of the checkout `dir` that git knows or would add.
pub(in crate::lean) fn not_ignored(dir: &Path) -> Result<Vec<OsString>> {
    listed(dir, &["--cached", "--others"])
}

fn listed(dir: &Path, which: &[&str]) -> Result<Vec<OsString>> {
    let args = [&["ls-files"], which, &["--exclude-standard", "-z", "--"]].concat();
    let listed = super::recovery::raw_git(dir, &args)?;
    let paths = listed.split(|byte| *byte == 0);
    let paths = paths.filter(|path| !path.is_empty());
    Ok(paths.map(|path| OsString::from_vec(path.into())).collect())
}

/// The lines git would count: none in a binary file, and the last one even
/// without its end.
fn lines(bytes: &[u8]) -> u64 {
    const HEAD: usize = 8_000;
    if bytes.is_empty() || bytes[..bytes.len().min(HEAD)].contains(&0) {
        return 0;
    }
    let ends = bytes.iter().filter(|byte| **byte == b'\n').count() as u64;
    ends + u64::from(!bytes.ends_with(b"\n"))
}

/// The change from `base` to `rev`, or to the working tree with its new files
/// when `rev` is `None`, as a unified patch with unquoted UTF-8 paths and
/// renames. The patch of a working tree is only for reading: it names a binary
/// or very large file without its content.
pub fn patch(dir: &Path, base: &str, rev: Option<&str>) -> Result<String> {
    let Some(rev) = rev else {
        return working_patch(dir, base);
    };
    make_patch(dir, base, rev, false)
}

/// `dir` is the top of its checkout.
fn working_patch(dir: &Path, base: &str) -> Result<String> {
    /// Git takes a larger file for a binary one.
    const LARGE: &str = "core.bigFileThreshold=8m";
    super::snapshots::with_scratch_index(dir, |index| {
        announce_untracked(dir, index)?;
        let mut diff = command(dir);
        diff.env("GIT_INDEX_FILE", index).args(["-c", LARGE]);
        patch_text(diff.args(PATCH).arg(base).output()?)
    })
}

/// Enters the new files into `index` as empty ones, so that git compares them
/// with the working tree. An agent may remove one at any time, which is why
/// they are not added from there.
fn announce_untracked(dir: &Path, index: &Path) -> Result<()> {
    let mut new = untracked(dir)?;
    new.retain(|path| comparable(&dir.join(path)));
    if new.is_empty() {
        return Ok(());
    }
    let entry = format!("100644 {}\t", ok(dir, &["hash-object", "/dev/null"])?);
    let entries: Vec<_> = new
        .iter()
        .map(|path| [entry.as_bytes(), path.as_bytes()].concat())
        .collect();
    let args = ["update-index", "--replace", "-z", "--index-info"];
    super::session_merge::run_git(dir, Some(index), &args, &entries).map(drop)
}

/// Git fails on a file it cannot read, and a folder here is a repository of
/// its own.
fn comparable(path: &Path) -> bool {
    let kind = path.symlink_metadata().map(|file| file.file_type());
    kind.is_ok_and(|kind| kind.is_symlink() || kind.is_file() && File::open(path).is_ok())
}

// Explicit artifact inputs are overlaid separately; composing source views
// must not replay runtime files accidentally captured by older workers.
pub(super) fn source_patch(dir: &Path, base: &str, rev: &str) -> Result<String> {
    make_patch(dir, base, rev, true)
}

const PATCH: [&str; 7] = [
    "-c",
    "core.quotePath=false",
    "diff",
    "--no-color",
    "--no-ext-diff",
    "--full-index",
    "-M",
];

fn make_patch(dir: &Path, base: &str, rev: &str, source_only: bool) -> Result<String> {
    let mut args = [&PATCH[..], &["--binary", base, rev]].concat();
    if source_only {
        args.extend(["--", ".", ":(top,exclude).antislop"]);
    }
    patch_text(git(dir, &args)?)
}

fn patch_text(output: Output) -> Result<String> {
    crate::require(
        output.status.success(),
        &format!(
            "git diff: {}",
            crate::lean::agent::clip_tail(&String::from_utf8_lossy(&output.stderr), 8000)
        ),
    )?;
    // Binary patches require their trailing empty line; ok() trims it away.
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

pub fn changed_files(dir: &Path, base: &str, result: &str) -> Result<Vec<String>> {
    changed_paths(dir, base, result, false, None)
}

/// Paths below `dir` that differ between two commits, relative to it.
pub(in crate::lean) fn changed_below(dir: &Path, base: &str, commit: &str) -> Result<Vec<String>> {
    changed_paths(dir, base, commit, true, None)
}

/// Paths with identical content, type and mode in two snapshots. Compare
/// snapshots rather than the live tree, so a task's starting protection is
/// stable across its turns and resumes. Literal pathspecs keep filenames
/// containing glob characters from widening the comparison.
pub fn matching_paths(
    dir: &Path,
    left: &str,
    right: &str,
    paths: &[String],
) -> Result<Vec<String>> {
    if paths.is_empty() {
        return Ok(vec![]);
    }
    let changed = changed_paths(dir, left, right, false, Some(paths))?;
    let changed: HashSet<String> = changed.into_iter().collect();
    Ok(paths
        .iter()
        .filter(|path| !changed.contains(*path))
        .cloned()
        .collect())
}

fn changed_paths(
    dir: &Path,
    left: &str,
    right: &str,
    relative: bool,
    paths: Option<&[String]>,
) -> Result<Vec<String>> {
    let mut args = vec![
        "--literal-pathspecs",
        "diff",
        "--no-renames",
        "--name-only",
        "-z",
    ];
    args.extend(relative.then_some("--relative"));
    args.extend([left, right, "--"]);
    if let Some(paths) = paths {
        args.extend(paths.iter().map(String::as_str));
    }
    let output = git(dir, &args)?;
    parse_changed_paths(output)
}

fn parse_changed_paths(output: std::process::Output) -> Result<Vec<String>> {
    crate::require(
        output.status.success(),
        &format!(
            "git diff: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ),
    )?;
    nul_paths(&output.stdout)
}

/// The entries of a NUL list; one that is not UTF-8 is an error, not a guess.
pub(super) fn nul_paths(listing: &[u8]) -> Result<Vec<String>> {
    Ok(str::from_utf8(listing)
        .map_err(|error| Error::Invalid(format!("git paths: {error}")))?
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect())
}

/// One commit holding everything from `base` to HEAD, titled with the task's
/// own commit subject, or the fixed subject of `purpose` when it has none.
pub fn squash(worktree: &Path, base: &str, purpose: CommitPurpose) -> Result<String> {
    let subject = task_subject(worktree, base, "HEAD")?;
    let message = subject.as_deref().unwrap_or(commit_subject(purpose));
    let tree = ok(worktree, &["rev-parse", "HEAD^{tree}"])?;
    ok(worktree, &["commit-tree", &tree, "-p", base, "-m", message])
}
