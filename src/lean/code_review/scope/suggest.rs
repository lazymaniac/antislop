//! What can be chosen for a scope instead of being typed: the project's paths,
//! the names its files declare, its commits, branches and tags. The best to
//! show before anything is typed comes first.

use super::symbol;
use crate::Result;
use crate::lean::code_size::{is_foreign, is_generated};
use crate::lean::git;
use crate::transport::MAX_FRAME;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::thread;

/// Bytes of one answer, which has to fit into a frame.
const ROOM: usize = MAX_FRAME / 2;
/// What JSON adds to each entry.
const ENTRY: usize = r#"{"value":"","note":""},"#.len();
const COMMITS: &str = "--max-count=2000";
/// Threads that read the source files.
const READERS: usize = 8;

/// What a field of the scope takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Offered {
    /// Files and directories.
    Paths,
    /// Functions, types and other names that the files declare.
    Symbols,
    Commits,
    /// Whatever names a commit: branches and tags too.
    Revisions,
}

impl Offered {
    /// Whether only a repository's history can tell.
    pub(in crate::lean) fn is_history(self) -> bool {
        matches!(self, Self::Commits | Self::Revisions)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestion {
    /// What the scope is given.
    pub value: String,
    /// What tells it from the others.
    #[serde(default)]
    pub note: String,
}

impl Suggestion {
    fn new(value: impl Into<String>, note: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            note: note.into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestions {
    pub entries: Vec<Suggestion>,
    /// There are others, which did not fit.
    #[serde(default)]
    pub more: bool,
}

/// Reads what `repository` offers; nothing in it changes.
pub fn suggest(repository: &Path, offered: Offered) -> Result<Suggestions> {
    let entries = match offered {
        Offered::Paths => paths(&source_files(repository)?.1),
        Offered::Symbols => symbols(repository)?,
        Offered::Commits => commits(repository)?,
        Offered::Revisions => {
            let mut entries = vec![Suggestion::new("HEAD", "the commit checked out now")];
            entries.extend(references(repository)?);
            entries.extend(commits(repository)?);
            entries
        }
    };
    Ok(bounded(entries, ROOM))
}

pub(super) fn bounded(mut entries: Vec<Suggestion>, room: usize) -> Suggestions {
    let mut used = 0;
    let fitting = entries.iter().take_while(|entry| {
        used += entry.value.len() + entry.note.len() + ENTRY;
        used <= room
    });
    let fitting = fitting.count();
    let more = fitting < entries.len();
    entries.truncate(fitting);
    Suggestions { entries, more }
}

/// The directory that holds the files, and those of them a review can cover.
fn source_files(repository: &Path) -> Result<(PathBuf, Vec<String>)> {
    let (root, paths) = git::working_files(repository)?;
    let covered = |path: &String| {
        let found = root.join(path).symlink_metadata();
        !is_foreign(path) && found.is_ok_and(|found| found.is_file())
    };
    let paths = paths.into_iter().filter(covered).collect();
    Ok((root, paths))
}

/// The files and the directories that hold them, the upper ones first.
fn paths(files: &[String]) -> Vec<Suggestion> {
    let mut held: BTreeMap<&str, usize> = BTreeMap::new();
    for file in files {
        for (at, _) in file.match_indices('/') {
            *held.entry(&file[..=at]).or_default() += 1;
        }
    }
    let directories = held.into_iter().map(|(path, files)| {
        let plural = if files == 1 { "" } else { "s" };
        Suggestion::new(path, format!("{files} file{plural}"))
    });
    let mut entries: Vec<Suggestion> = directories.collect();
    entries.extend(files.iter().map(|file| Suggestion::new(file, "")));
    entries.sort_by_cached_key(|entry| {
        let inner = entry.value.trim_end_matches('/');
        let depth = inner.matches('/').count();
        let is_file = inner.len() == entry.value.len();
        (depth, is_file, entry.value.clone())
    });
    entries
}

/// Every name with the file that declares it. A name that several files
/// declare is offered once for each, with the file before it.
fn symbols(repository: &Path) -> Result<Vec<Suggestion>> {
    let (root, files) = source_files(repository)?;
    let mut names = symbol::Names::default();
    for (path, declared) in read_declared(&root, &files) {
        names.add(path, declared);
    }
    let entries = names.entries().into_iter();
    Ok(entries
        .map(|(value, note)| Suggestion::new(value, note))
        .collect())
}

fn read_declared<'a>(root: &Path, files: &'a [String]) -> Vec<(&'a str, symbol::Declared)> {
    let share = files.len().div_ceil(READERS).max(1);
    thread::scope(|scope| {
        let readers = files.chunks(share).map(|files| {
            scope.spawn(move || {
                let read = files.iter().filter_map(|path| {
                    let text = fs::read_to_string(root.join(path)).ok()?;
                    let declared = (!is_generated(&text)).then(|| symbol::declared(path, &text));
                    Some((path.as_str(), declared??))
                });
                read.collect::<Vec<_>>()
            })
        });
        let readers: Vec<_> = readers.collect();
        let read = readers.into_iter();
        read.flat_map(|reader| reader.join().expect("source reader"))
            .collect()
    })
}

/// The newest first.
fn commits(repository: &Path) -> Result<Vec<Suggestion>> {
    let args = ["log", COMMITS, "--format=%h%x1f%s%x1f%cr"];
    let listed = git::ok(repository, &args)?;
    let commits = listed.lines().filter_map(|line| {
        let mut fields = line.split('\x1f');
        let commit = fields.next()?;
        Some(Suggestion::new(commit, joined(fields)))
    });
    Ok(commits.collect())
}

/// Branches, then tags, then the branches of remotes, each the newest first.
fn references(repository: &Path) -> Result<Vec<Suggestion>> {
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    for (below, kind) in [
        ("refs/heads", "branch"),
        ("refs/tags", "tag"),
        ("refs/remotes", "remote branch"),
    ] {
        let format = "--format=%(refname:short)%1f%(symref)%1f%(contents:subject)\
                      %1f%(creatordate:relative)";
        let args = ["for-each-ref", "--sort=-creatordate", format, below];
        for line in git::ok(repository, &args)?.lines() {
            let mut fields = line.split('\x1f');
            let (Some(name), Some("")) = (fields.next(), fields.next()) else {
                // It only points to another one.
                continue;
            };
            if seen.insert(name.to_owned()) {
                let note = joined([kind].into_iter().chain(fields));
                entries.push(Suggestion::new(name, note));
            }
        }
    }
    Ok(entries)
}

fn joined<'a>(parts: impl Iterator<Item = &'a str>) -> String {
    let parts: Vec<&str> = parts.filter(|part| !part.is_empty()).collect();
    parts.join(" · ")
}
