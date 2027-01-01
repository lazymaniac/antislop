//! Whether the code of a marked finding is still where a fix starts, the local
//! `main` or the session's branch: there, only in the working tree, or nowhere.

use super::rounds::{fixable, rounds};
use super::{Check, NewFinding, Origin, Recommendation, recommend};
use crate::hash;
use crate::lean::store::ReviewFinding;
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;

const REPEATED: &str = "its lines occur more than once in the file and cannot be matched";
const DELETED: &str = "the file was deleted since the review";
const CHANGED: &str = "the code changed since the review";

/// What a fix would do with a marked finding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "group", rename_all = "snake_case")]
pub enum Freshness {
    /// Where the fix starts, though the line may have moved.
    Ready {
        line: Option<usize>,
    },
    /// Only in uncommitted changes or on another branch; a fix leaves it out.
    /// Named after `main`, where a fix starts in most sessions.
    NotOnMain,
    Outdated {
        reason: &'static str,
    },
}

impl Freshness {
    /// Whether a fix takes such a finding.
    pub(in crate::lean) fn fixable(self) -> bool {
        self != Self::NotOnMain
    }
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct PreviewedFinding {
    pub id: String,
    pub number: u32,
    #[serde(flatten)]
    pub freshness: Freshness,
}

/// What a fix of the marked findings would take, as the user is shown it.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct FixPreview {
    pub findings: Vec<PreviewedFinding>,
    /// How many of the findings go into the fix.
    pub fixes: usize,
    /// In how many rounds they can be fixed one after another.
    pub rounds: usize,
    pub recommendation: Option<Recommendation>,
    /// The branch the fix starts from.
    pub start: String,
    /// Whether the plan of the fix takes the place of an unfinished one.
    pub replaces_plan: bool,
    /// Changes when a mark, a marked finding or the start does.
    pub token: String,
}

/// Where a fix starts and what it finds in its session.
pub struct FixStart<'a> {
    pub branch: &'a str,
    pub commit: &'a str,
    pub replaces_plan: bool,
}

/// The answer to a request for a preview.
#[derive(Debug)]
pub enum FixCheck {
    /// Why no fix can start in the repository as it is.
    Blocked(String),
    Shown(Arc<FixPreview>),
}

/// A file as one commit holds it.
pub struct File {
    pub blob: String,
    /// `None` for a binary file.
    pub text: Option<String>,
}

/// One commit, as far as the findings look at it.
#[derive(Default)]
pub struct Version {
    /// The files of the findings, by path.
    pub files: HashMap<String, File>,
    /// What the size rules report in those that changed since the review.
    pub sizes: Vec<NewFinding>,
}

/// The reviewed snapshot, the commit a fix starts from and the working tree.
pub struct Versions {
    pub reviewed: Version,
    /// Where the session branch left `main`, when a fix starts from its work.
    pub fork: Option<Version>,
    pub start: Version,
    pub work: Version,
}

/// Where the code of a finding is in one version.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Found {
    At(Option<usize>),
    Repeated,
    Nowhere,
}

/// Judges the marked findings of a review against where their fix starts.
pub fn fix_preview(
    marked: &[ReviewFinding],
    inventory: &[Check],
    versions: &Versions,
    start: &FixStart<'_>,
) -> FixPreview {
    let judge = |finding: &ReviewFinding| PreviewedFinding {
        id: finding.id.clone(),
        number: finding.number,
        freshness: versions.freshness(finding),
    };
    let findings: Vec<PreviewedFinding> = marked.iter().map(judge).collect();
    let taken = fixable(marked, &findings);
    FixPreview {
        fixes: taken.len(),
        rounds: rounds(&taken).len(),
        findings,
        recommendation: recommendation(marked, inventory),
        start: start.branch.to_owned(),
        replaces_plan: start.replaces_plan,
        token: fix_token(marked, start.commit),
    }
}

/// The agents a fix of these findings needs.
pub(in crate::lean) fn recommendation<'a>(
    findings: impl IntoIterator<Item = &'a ReviewFinding>,
    inventory: &[Check],
) -> Option<Recommendation> {
    let sourced = findings.into_iter().filter_map(|finding| {
        let check = inventory.iter().find(|check| check.id == finding.check)?;
        Some((check.source, finding.path.as_deref()))
    });
    recommend(&sourced.collect::<Vec<_>>())
}

/// Covers only what a fix depends on. The revision of the review is left out,
/// because it rises while other checks still run.
pub(in crate::lean) fn fix_token(marked: &[ReviewFinding], commit: &str) -> String {
    let rows = marked.iter();
    let rows: Vec<(&str, u64)> = rows.map(|row| (row.id.as_str(), row.revision)).collect();
    hash(json!([commit, rows]).to_string())
}

impl Versions {
    /// A finding without a path names no code that could have changed.
    fn freshness(&self, finding: &ReviewFinding) -> Freshness {
        let Some(path) = finding.path.as_deref() else {
            return Freshness::Ready { line: None };
        };
        let start = self.find(&self.start, finding, path);
        if let Found::At(line) = start {
            return Freshness::Ready { line };
        }
        let work = self.find(&self.work, finding, path);
        let in_work = matches!(work, Found::At(_));
        if start != Found::Repeated && in_work && !self.changed_by_session(finding, path) {
            return Freshness::NotOnMain;
        }
        let gone = !self.start.files.contains_key(path) && !self.work.files.contains_key(path);
        let reason = match [start, work].contains(&Found::Repeated) {
            true => REPEATED,
            false if gone => DELETED,
            false => CHANGED,
        };
        Freshness::Outdated { reason }
    }

    /// Whether code that is not at the start was there before the work of the
    /// session, such as that of an earlier fix.
    fn changed_by_session(&self, finding: &ReviewFinding, path: &str) -> bool {
        let fork = self.fork.as_ref();
        fork.is_some_and(|fork| self.find(fork, finding, path) != Found::Nowhere)
    }

    fn find(&self, version: &Version, finding: &ReviewFinding, path: &str) -> Found {
        let Some(file) = version.files.get(path) else {
            return Found::Nowhere;
        };
        if self.reviewed.blob(path) == Some(&file.blob) {
            return Found::At(finding.line);
        }
        if finding.origin == Origin::Measured {
            return version.measured(finding);
        }
        let text = file.text.as_deref().unwrap_or_default();
        found_once(&excerpt(self.reviewed.files.get(path), finding), text)
    }
}

impl Version {
    pub(in crate::lean) fn blob(&self, path: &str) -> Option<&str> {
        self.files.get(path).map(|file| file.blob.as_str())
    }

    fn measured(&self, finding: &ReviewFinding) -> Found {
        let line = closest_size_line(&self.sizes, finding);
        line.map_or(Found::Nowhere, |line| Found::At(Some(line)))
    }
}

/// The line of the size finding of the same rule, file and function; of
/// several, the one closest to the reviewed line.
pub fn closest_size_line(sizes: &[NewFinding], finding: &ReviewFinding) -> Option<usize> {
    let same = sizes.iter().filter(|size| {
        size.check == finding.check
            && size.path == finding.path
            && size.function == finding.function
    });
    let reviewed = finding.line.unwrap_or_default();
    let lines = same.filter_map(|size| size.line);
    lines.min_by_key(|line| line.abs_diff(reviewed))
}

/// The lines of the finding in the reviewed file.
fn excerpt<'a>(reviewed: Option<&'a File>, finding: &ReviewFinding) -> Vec<&'a str> {
    let text = reviewed.and_then(|file| file.text.as_deref());
    let Some((text, first)) = text.zip(finding.line) else {
        return Vec::new();
    };
    let lines = text.lines().take(finding.end_line.unwrap_or(first));
    lines.skip(first.saturating_sub(1)).collect()
}

fn found_once(excerpt: &[&str], text: &str) -> Found {
    if excerpt.is_empty() {
        return Found::Nowhere;
    }
    let lines: Vec<&str> = text.lines().collect();
    let windows = lines.windows(excerpt.len()).enumerate();
    let mut matches = windows.filter(|(_, window)| *window == excerpt);
    match (matches.next(), matches.next()) {
        (Some((at, _)), None) => Found::At(Some(at + 1)),
        (Some(_), Some(_)) => Found::Repeated,
        (None, _) => Found::Nowhere,
    }
}

#[cfg(test)]
mod tests;
