//! Splits a review into parts small enough for one turn of an agent. A part is
//! some of the files, judged by some of the checks. The parts with the same
//! files are the lists of checks that one reviewer goes through for them.

use super::{Check, Part, PartFile, ScopeFile, Source, is_document};
use crate::Result;
use crate::config::{Config, ResolvedProfile, RoleKind, WorkKind};
use std::collections::BTreeMap;
use std::mem;

#[cfg(test)]
mod tests;

/// Largest size of the files of one part; only a single longer line exceeds it.
pub const PART_BYTES: usize = 64 * 1024;
/// Most checks of one part.
pub const PART_CHECKS: usize = 30;

/// One list of checks over all files, in parts of a few files each. How many
/// parts are judged at the same time does not depend on the lanes, but on how
/// many reviewers the user wants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lane {
    /// Who judges the checks. Lanes of one profile share it, so its work kind
    /// is that of the profile's first check.
    pub reviewer: ResolvedProfile,
    pub parts: Vec<Part>,
}

/// The judged checks of one profile, one block for each source.
struct Group<'a> {
    reviewer: ResolvedProfile,
    blocks: Vec<Vec<&'a str>>,
}

/// The lanes of a review of `files`, those of documents last. Switched off
/// checks and checks that no agent judges are in none; without a check or a
/// line there is no lane.
pub fn lanes(config: &Config, checks: &[Check], files: &[ScopeFile]) -> Result<Vec<Lane>> {
    let (documents, others): (Vec<_>, Vec<_>) =
        files.iter().partition(|file| is_document(&file.path));
    let mut lanes = Vec::new();
    for (of_documents, files) in [(false, others), (true, documents)] {
        let fitting = checks
            .iter()
            .filter(|check| check.used.concerns(of_documents));
        lanes.extend(lanes_of(config, fitting, &files)?);
    }
    Ok(lanes)
}

fn lanes_of<'a>(
    config: &Config,
    checks: impl Iterator<Item = &'a Check>,
    files: &[&ScopeFile],
) -> Result<Vec<Lane>> {
    let files = file_parts(files);
    if files.is_empty() {
        return Ok(Vec::new());
    }
    let mut lanes = Vec::new();
    for group in profile_groups(config, checks)? {
        let lists = check_lists(&group.blocks);
        let group_lanes = lists
            .iter()
            .map(|checks| lane(&group.reviewer, checks, &files));
        lanes.extend(group_lanes);
    }
    Ok(lanes)
}

fn lane(reviewer: &ResolvedProfile, checks: &[&str], files: &[Vec<PartFile>]) -> Lane {
    let part = |files: &Vec<PartFile>| Part {
        checks: checks.iter().map(|id| (*id).to_owned()).collect(),
        files: files.clone(),
        ..Part::default()
    };
    Lane {
        reviewer: reviewer.clone(),
        parts: files.iter().map(part).collect(),
    }
}

/// Profiles and their checks in the order the inventory first names them.
fn profile_groups<'a>(
    config: &Config,
    checks: impl Iterator<Item = &'a Check>,
) -> Result<Vec<Group<'a>>> {
    let enabled = checks.filter(|check| check.enabled);
    let judged: Vec<(WorkKind, &Check)> = enabled
        .filter_map(|check| Some((judging_kind(check.source)?, check)))
        .collect();
    let mut groups: Vec<Group<'a>> = Vec::new();
    for block in judged.chunk_by(|a, b| a.1.source == b.1.source) {
        let reviewer = config.resolve(block[0].0, RoleKind::Reviewer)?;
        let ids = block.iter().map(|(_, check)| check.id.as_str()).collect();
        let mut known = groups.iter_mut();
        match known.find(|group| group.reviewer.profile == reviewer.profile) {
            Some(group) => group.blocks.push(ids),
            None => groups.push(Group {
                reviewer,
                blocks: vec![ids],
            }),
        }
    }
    Ok(groups)
}

/// The work kind whose reviewer judges a check; `None` when no agent does.
fn judging_kind(source: Source) -> Option<WorkKind> {
    match source {
        Source::Risk(kind) => Some(kind),
        Source::Hygiene => Some(WorkKind::CodeQuality),
        Source::Security => Some(WorkKind::SecurityPerformance),
        Source::Size | Source::Command | Source::Gate(_) | Source::Dependency => None,
    }
}

/// The line ranges of each part, the files of one directory next to each other.
fn file_parts(files: &[&ScopeFile]) -> Vec<Vec<PartFile>> {
    let mut directories: BTreeMap<&str, Vec<&ScopeFile>> = BTreeMap::new();
    for &file in files {
        let parent = file.path.rsplit_once('/').map_or("", |(parent, _)| parent);
        directories.entry(parent).or_default().push(file);
    }
    let blocks = directories.into_values().map(directory_ranges);
    let parts = pack(blocks, PART_BYTES, |(_, bytes)| *bytes);
    let ranges = |part: Vec<(PartFile, usize)>| part.into_iter().map(|(range, _)| range);
    parts
        .into_iter()
        .map(|part| ranges(part).collect())
        .collect()
}

fn directory_ranges(mut files: Vec<&ScopeFile>) -> Vec<(PartFile, usize)> {
    files.sort_by(|a, b| a.path.cmp(&b.path));
    files.into_iter().flat_map(file_ranges).collect()
}

/// A file as ranges of whole lines with their sizes. Each range fits a part,
/// except a longer line, which is a range of its own.
fn file_ranges(file: &ScopeFile) -> impl Iterator<Item = (PartFile, usize)> {
    let lines = file.line_bytes.iter().copied().zip(1..);
    let ranges = pack(lines.map(|line| [line]), PART_BYTES, |(bytes, _)| *bytes);
    ranges.into_iter().map(|range| {
        let part = PartFile {
            path: file.path.clone(),
            first_line: range[0].1,
            last_line: range[range.len() - 1].1,
        };
        (part, range.iter().map(|(bytes, _)| bytes).sum())
    })
}

/// Lists of at most `PART_CHECKS`. A block that fits one list is not split and
/// goes into the last list with room for it, since each list is one more agent
/// that reads all files.
fn check_lists<'a>(blocks: &[Vec<&'a str>]) -> Vec<Vec<&'a str>> {
    let mut lists: Vec<Vec<&str>> = Vec::new();
    for piece in blocks.iter().flat_map(|block| block.chunks(PART_CHECKS)) {
        let mut open = lists.iter_mut().rev();
        match open.find(|list| list.len() + piece.len() <= PART_CHECKS) {
            Some(list) => list.extend(piece),
            None => lists.push(piece.to_vec()),
        }
    }
    lists
}

/// Fills groups up to `limit` in order. A block that fits a group is not
/// split; the items of a larger one are placed one by one.
fn pack<T, B>(
    blocks: impl IntoIterator<Item = B>,
    limit: usize,
    size: impl Fn(&T) -> usize,
) -> Vec<Vec<T>>
where
    B: IntoIterator<Item = T> + AsRef<[T]>,
{
    let mut packer = Packer::new(limit);
    for block in blocks {
        let total = block.as_ref().iter().map(&size).sum();
        if total <= limit {
            packer.add(block, total);
            continue;
        }
        for item in block {
            let alone = size(&item);
            packer.add([item], alone);
        }
    }
    packer.finish()
}

struct Packer<T> {
    groups: Vec<Vec<T>>,
    open: Vec<T>,
    used: usize,
    limit: usize,
}

impl<T> Packer<T> {
    fn new(limit: usize) -> Self {
        Self {
            groups: Vec::new(),
            open: Vec::new(),
            used: 0,
            limit,
        }
    }

    /// Adds items that stay together, in a new group when the open one is full.
    fn add(&mut self, items: impl IntoIterator<Item = T>, size: usize) {
        if !self.open.is_empty() && self.used + size > self.limit {
            self.groups.push(mem::take(&mut self.open));
            self.used = 0;
        }
        self.open.extend(items);
        self.used += size;
    }

    fn finish(mut self) -> Vec<Vec<T>> {
        if !self.open.is_empty() {
            self.groups.push(self.open);
        }
        self.groups
    }
}
