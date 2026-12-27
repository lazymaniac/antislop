//! What a screen asks of the view by file: the files after a path, or the
//! checks of one, both narrowed by state and text.

use super::{ByFile, FileCheck};
use crate::lean::code_review::{CheckStatus, admits, check_title, mentions};
use crate::lean::store::CodeReview;
use crate::lean::*;
use serde::Serialize;
use std::collections::{BTreeSet, HashMap};

/// Which checks are asked for. No state named lets all pass.
pub struct Wanted {
    states: BTreeSet<CheckStatus>,
    text: String,
}

/// How many checks of a file have each result.
#[derive(Debug, PartialEq, Serialize)]
pub struct FileCounts {
    pub path: String,
    pub failed: usize,
    pub passed: usize,
    pub not_applicable: usize,
    pub not_reached: usize,
}

/// What the reviewed checks are called, by id.
pub(super) type Titles<'a> = HashMap<&'a str, String>;

impl Wanted {
    pub fn new(states: Vec<CheckStatus>, text: &str) -> Self {
        Self {
            states: states.into_iter().collect(),
            text: text.to_lowercase(),
        }
    }

    /// The checks of `path` to show; a path that matches the text needs only a
    /// state.
    pub(super) fn keep(
        &self,
        path: &str,
        checks: Vec<FileCheck>,
        titles: &Titles<'_>,
    ) -> Vec<FileCheck> {
        let named = mentions(&[path], &self.text);
        let checks = checks.into_iter();
        let admitted = checks.filter(|found| admits(&self.states, &found.status));
        admitted
            .filter(|found| named || self.describes(found, titles))
            .collect()
    }

    fn describes(&self, found: &FileCheck, titles: &Titles<'_>) -> bool {
        let title = titles.get(found.check.as_str());
        let title = title.map_or("", String::as_str);
        mentions(&[&found.check, title, &found.note], &self.text)
    }

    fn all(&self) -> bool {
        self.states.is_empty() && self.text.is_empty()
    }
}

pub(super) fn titles(review: &CodeReview) -> Titles<'_> {
    let checks = review.inventory.iter();
    let titled = checks.map(|check| {
        let title = check_title(&check.id, Some(check.source), &check.text);
        (check.id.as_str(), title)
    });
    titled.collect()
}

fn counted(path: &str, checks: &[FileCheck]) -> FileCounts {
    let count = |status| checks.iter().filter(|found| found.status == status).count();
    FileCounts {
        path: path.to_owned(),
        failed: count(CheckStatus::Failed),
        passed: count(CheckStatus::Passed),
        not_applicable: count(CheckStatus::NotApplicable),
        not_reached: count(CheckStatus::NotReached),
    }
}

/// Up to `limit` wanted files after `after`, and whether more follow. Only
/// these are counted.
pub(super) fn page(
    by_file: &ByFile<'_>,
    titles: &Titles<'_>,
    (after, limit): (&str, usize),
    wanted: &Wanted,
) -> (Vec<FileCounts>, bool) {
    let mut rows = by_file.paths_after(after).filter_map(|path| {
        let checks = by_file.checks(path);
        let shown = wanted.all() || !wanted.keep(path, checks.clone(), titles).is_empty();
        shown.then(|| counted(path, &checks))
    });
    let files = rows.by_ref().take(limit).collect();
    (files, rows.next().is_some())
}

impl Core {
    pub fn review_file_checks(
        &self,
        review: &CodeReview,
        path: &str,
        wanted: &Wanted,
    ) -> Result<Vec<FileCheck>> {
        let checks = self.review_by_file(review)?.checks(path);
        Ok(wanted.keep(path, checks, &titles(review)))
    }

    pub fn review_files(
        &self,
        review: &CodeReview,
        after: (&str, usize),
        wanted: &Wanted,
    ) -> Result<(Vec<FileCounts>, bool)> {
        let by_file = self.review_by_file(review)?;
        Ok(page(&by_file, &titles(review), after, wanted))
    }
}
