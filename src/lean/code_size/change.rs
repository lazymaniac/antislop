//! Reads both sides of a change from Git.

use super::{Limits, files};
use crate::lean::git;
use crate::{Error, Result};
use std::path::Path;

const SPACE_RULES: &str = "core.whitespace=blank-at-eol,-blank-at-eof,-space-before-tab,cr-at-eol";

#[derive(Debug, Default)]
pub(super) struct Side {
    pub path: String,
    pub text: Option<String>,
}

#[derive(Debug, Default)]
pub(super) struct FileChange {
    pub before: Option<Side>,
    pub after: Option<Side>,
}

fn paths(limits: &Limits) -> Vec<String> {
    let excluded = limits.exclude.iter();
    std::iter::once(".".to_owned())
        .chain(excluded.map(|glob| format!(":(top,exclude,glob){glob}")))
        .collect()
}

fn raw_diff(dir: &Path, sides: [&str; 2], limits: &Limits) -> Result<String> {
    let paths = paths(limits);
    let mut args = vec!["diff", "--raw", "-z", "--no-abbrev", "-M"];
    args.extend(sides);
    args.push("--");
    args.extend(paths.iter().map(String::as_str));
    git::output_text(dir, &args)
}

/// Hands the changed files to `found` one at a time, so that only the two
/// sides of one change are held.
pub(super) fn read(
    dir: &Path,
    base: &str,
    result: &str,
    limits: &Limits,
    mut found: impl FnMut(FileChange),
) -> Result<()> {
    let raw = raw_diff(dir, [base, result], limits)?;
    let mut blobs = git::Blobs::open(dir)?;
    for [before, after] in entries(&raw)? {
        found(FileChange {
            before: side(&mut blobs, before)?,
            after: side(&mut blobs, after)?,
        });
    }
    blobs.close()
}

fn side(blobs: &mut git::Blobs, entry: Entry<'_>) -> Result<Option<Side>> {
    if !entry.is_file() {
        return Ok(None);
    }
    Ok(Some(Side {
        path: entry.path.to_owned(),
        text: blobs.text(entry.id)?,
    }))
}

/// One side of a line of `git diff --raw`.
struct Entry<'a> {
    mode: &'a str,
    id: &'a str,
    path: &'a str,
}

impl Entry<'_> {
    fn is_file(&self) -> bool {
        self.mode.starts_with("100")
    }
}

fn entries(raw: &str) -> Result<Vec<[Entry<'_>; 2]>> {
    let mut fields = raw.split('\0');
    let mut entries = Vec::new();
    while let Some(entry) = fields.next().and_then(|field| field.strip_prefix(':')) {
        let columns: Vec<&str> = entry.split(' ').collect();
        let [old_mode, mode, old_id, id, status] = columns[..] else {
            return Err(Error::Invalid("git diff: unexpected raw entry".into()));
        };
        let old_path = fields.next().unwrap_or_default();
        let moved = status.starts_with(['R', 'C']);
        let new_path = moved.then(|| fields.next()).flatten();
        let old = Entry {
            mode: old_mode,
            id: old_id,
            path: old_path,
        };
        let new = Entry {
            mode,
            id,
            path: new_path.unwrap_or(old_path),
        };
        entries.push([old, new]);
    }
    Ok(entries)
}

/// Added lines that end with spaces or tabs, as path and line number.
pub(super) fn trailing_spaces(
    dir: &Path,
    base: &str,
    result: &str,
    limits: &Limits,
) -> Result<Vec<(String, usize)>> {
    let paths = paths(limits);
    let quoting = "core.quotePath=false";
    let mut args = vec![
        "-c",
        SPACE_RULES,
        "-c",
        quoting,
        "diff",
        "--check",
        base,
        result,
        "--",
    ];
    args.extend(paths.iter().map(String::as_str));
    let report = git::check_text(dir, &args)?;
    Ok(report.lines().filter_map(space_place).collect())
}

fn space_place(line: &str) -> Option<(String, usize)> {
    let place = line.strip_suffix(": trailing whitespace.")?;
    let (path, line) = place.rsplit_once(':')?;
    // The added line itself follows, after a `+`.
    let counts = !path.starts_with('+') && !files::keeps_spaces(path);
    counts.then_some((path.to_owned(), line.parse().ok()?))
}
