//! Picks the commit of a scope and the files of it that are reviewed.

use super::{Resolved, Scope, ScopeFile, Skipped, symbol};
use crate::lean::code_size::{is_foreign, is_generated};
use crate::lean::git::{self, TreeFile};
use crate::{Result, invalid, require};
use std::collections::{BTreeMap, HashSet};
use std::path::{Component, Path};

/// Blobs read from Git at once, to bound the memory of a large project.
const BATCH: usize = 200;

struct Taken {
    commit: String,
    base: Option<String>,
    unreadable: BTreeMap<String, String>,
}

/// Which paths of the commit a scope asks for.
enum Wanted {
    All,
    Under(Vec<String>),
    Only(HashSet<String>),
}

impl Wanted {
    fn holds(&self, path: &str) -> bool {
        match self {
            Self::All => true,
            Self::Under(roots) => roots.iter().any(|root| overlaps(root, path)),
            Self::Only(paths) => paths.contains(path),
        }
    }
}

pub(super) fn resolve(project: &Path, scope: &Scope) -> Result<Resolved> {
    let taken = take(project, scope)?;
    let entries = git::tree_files(project, &taken.commit)?;
    let wanted = wanted(project, scope, &taken, &entries)?;
    build(project, taken, &entries, &wanted)
}

fn take(project: &Path, scope: &Scope) -> Result<Taken> {
    match scope {
        Scope::Commit(name) => {
            let commit = named(project, name)?;
            let base = first_parent(project, &commit)?;
            Ok(pinned(commit, base))
        }
        Scope::Range { from, to } => {
            let base = named(project, from)?;
            Ok(pinned(named(project, to)?, Some(base)))
        }
        _ => {
            let base = match scope {
                Scope::WorkingDiff => Some(git::head(project)?),
                _ => None,
            };
            let snapshot = git::review_snapshot(project)?;
            Ok(Taken {
                commit: snapshot.commit,
                base,
                unreadable: snapshot.unreadable,
            })
        }
    }
}

/// Read from the commit itself: a shallow clone hides the parents of its
/// boundary from `log`, which would pass for a first commit.
fn first_parent(project: &Path, commit: &str) -> Result<Option<String>> {
    let raw = git::ok(project, &["cat-file", "commit", commit])?;
    let mut header = raw.lines().take_while(|line| !line.is_empty());
    let Some(parent) = header.find_map(|line| line.strip_prefix("parent ")) else {
        return Ok(None);
    };
    let present = named(project, parent).map_err(|error| {
        invalid(format!(
            "parent {parent} of {commit} is missing, as in a shallow clone: {error}"
        ))
    })?;
    Ok(Some(present))
}

fn pinned(commit: String, base: Option<String>) -> Taken {
    Taken {
        commit,
        base,
        unreadable: BTreeMap::new(),
    }
}

fn named(project: &Path, name: &str) -> Result<String> {
    let commit = format!("{name}^{{commit}}");
    git::ok(
        project,
        &["rev-parse", "--verify", "--end-of-options", &commit],
    )
}

fn wanted(project: &Path, scope: &Scope, taken: &Taken, entries: &[TreeFile]) -> Result<Wanted> {
    match scope {
        Scope::Project => Ok(Wanted::All),
        Scope::Paths(paths) => under(paths, taken, entries),
        Scope::Symbol(name) => {
            let readable = entries
                .iter()
                .filter(|entry| !taken.unreadable.contains_key(&entry.path));
            let path = declaring(project, name, readable.collect(), taken)?;
            Ok(Wanted::Only(HashSet::from([path])))
        }
        Scope::Commit(_) | Scope::Range { .. } | Scope::WorkingDiff => changed(project, taken),
    }
}

fn changed(project: &Path, taken: &Taken) -> Result<Wanted> {
    let Some(base) = &taken.base else {
        return Ok(Wanted::All);
    };
    let mut paths: HashSet<String> = git::changed_below(project, base, &taken.commit)?
        .into_iter()
        .collect();
    let possibly_changed = taken.unreadable.keys().cloned();
    paths.extend(possibly_changed);
    require(!paths.is_empty(), "no file is changed")?;
    Ok(Wanted::Only(paths))
}

fn under(paths: &[String], taken: &Taken, entries: &[TreeFile]) -> Result<Wanted> {
    require(!paths.is_empty(), "no path is given")?;
    let mut roots = Vec::new();
    for path in paths {
        let root = inside(path)
            .ok_or_else(|| invalid(format!("path `{path}` is not inside the project")))?;
        let known = entries.iter().map(|entry| &entry.path);
        let mut known = known.chain(taken.unreadable.keys());
        require(
            known.any(|found| overlaps(&root, found)),
            &format!("path `{path}` matches no file"),
        )?;
        roots.push(root);
    }
    Ok(Wanted::Under(roots))
}

/// The path from the project root without `.` and `..`; `None` when it is
/// empty or leaves the project.
fn inside(path: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in Path::new(path).components() {
        match part {
            Component::Normal(name) => parts.push(name.to_str()?),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    (!path.is_empty()).then(|| parts.join("/"))
}

/// Whether `path` is `root` or below it, or is a directory holding `root`.
fn overlaps(root: &str, path: &str) -> bool {
    let below = |path: &str, root: &str| {
        let rest = path.strip_prefix(root);
        root.is_empty() || rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let directory = path.strip_suffix('/');
    below(path, root) || directory.is_some_and(|directory| below(root, directory))
}

fn declaring(project: &Path, name: &str, entries: Vec<&TreeFile>, taken: &Taken) -> Result<String> {
    let mut search = symbol::Search::new(name)?;
    classify(project, &entries, |found| {
        if let Ok((file, text)) = found {
            search.read(&file.path, text);
        }
    })?;
    search.file().map_err(|error| {
        let unread = listed(&unreadable(&taken.unreadable, &Wanted::All));
        invalid(format!("{error}{unread}"))
    })
}

fn build(project: &Path, taken: Taken, entries: &[TreeFile], wanted: &Wanted) -> Result<Resolved> {
    let mut skipped = unreadable(&taken.unreadable, wanted);
    let readable: Vec<&TreeFile> = entries
        .iter()
        .filter(|entry| wanted.holds(&entry.path))
        .filter(|entry| !taken.unreadable.contains_key(&entry.path))
        .collect();
    let mut files = Vec::new();
    classify(project, &readable, |found| match found {
        Ok((file, _)) => files.push(file),
        Err(skip) => skipped.push(skip),
    })?;
    require(
        !files.is_empty(),
        &format!("it holds no text file to review{}", listed(&skipped)),
    )?;
    Ok(Resolved {
        commit: taken.commit,
        base: taken.base,
        lines: files.iter().map(|file| file.lines).sum(),
        files,
        skipped,
    })
}

/// The raw read errors of a snapshot that concern `paths`, listed.
pub(in crate::lean) fn unread(
    held: &BTreeMap<String, String>,
    paths: Vec<String>,
) -> Option<String> {
    let found = listed(&unreadable(held, &Wanted::Under(paths)));
    (!found.is_empty()).then_some(found)
}

fn unreadable(held: &BTreeMap<String, String>, wanted: &Wanted) -> Vec<Skipped> {
    let held = held.iter();
    held.filter(|(path, _)| wanted.holds(path))
        .map(|(path, reason)| Skipped {
            path: path.clone(),
            reason: reason.clone(),
            unreadable: true,
        })
        .collect()
}

fn listed(skipped: &[Skipped]) -> String {
    skipped
        .iter()
        .map(|skip| format!("\n  {}: {}", skip.path, skip.reason))
        .collect()
}

/// Hands each entry to `found`: a text file with its content, or why not.
fn classify(
    project: &Path,
    entries: &[&TreeFile],
    mut found: impl FnMut(std::result::Result<(ScopeFile, &str), Skipped>),
) -> Result<()> {
    for batch in entries.chunks(BATCH) {
        let files = batch.iter().filter(|entry| entry.is_file());
        let ids: Vec<&str> = files.map(|entry| entry.id.as_str()).collect();
        let mut texts = git::blob_texts(project, &ids)?.into_iter();
        for entry in batch {
            let text = entry.is_file().then(|| texts.next().flatten()).flatten();
            match text_or_reason(entry, text.as_deref()) {
                Ok(text) => {
                    let file = ScopeFile::new(&entry.path, entry.bytes, text);
                    found(Ok((file, text)));
                }
                Err(reason) => found(Err(Skipped {
                    path: entry.path.clone(),
                    reason: reason.into(),
                    unreadable: false,
                })),
            }
        }
    }
    Ok(())
}

fn text_or_reason<'a>(
    entry: &TreeFile,
    text: Option<&'a str>,
) -> std::result::Result<&'a str, &'static str> {
    match entry.mode.as_str() {
        "120000" => return Err("symlink"),
        "160000" => return Err("submodule"),
        _ => {}
    }
    if is_foreign(&entry.path) {
        return Err("vendored file");
    }
    let text = text.ok_or("binary file")?;
    if is_generated(text) {
        return Err("generated file");
    }
    Ok(text)
}
