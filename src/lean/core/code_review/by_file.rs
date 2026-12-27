//! A review seen from its files: what each check found in one file, and how
//! many files a check has not reached yet.

use crate::lean::code_review::{CheckResult, CheckStatus, Source, fold};
use crate::lean::prompts;
use crate::lean::store::{CodeReview, FailingPlace, PartResults, ReviewPart, not_reached};
use crate::lean::*;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashSet};

mod listing;
#[cfg(test)]
mod tests;

pub use listing::Wanted;

/// The result of a check in one file.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileCheck {
    pub check: String,
    pub status: CheckStatus,
    pub note: String,
    /// How many of the check's findings in the file no fix removed.
    pub places: u64,
    /// How many of them a fix removed.
    pub fixed: u64,
}

/// The findings of one check in one file.
#[derive(Debug, Clone, Copy, Default)]
struct Places {
    open: u64,
    fixed: u64,
}

/// The failing findings, by where they were reported.
#[derive(Default)]
struct Failing {
    /// Those of each check in each file.
    in_files: BTreeMap<String, BTreeMap<String, Places>>,
    /// The checks and parts with one that names a file, and with one that
    /// names none.
    placed: HashSet<(String, u32)>,
    unplaced: HashSet<(String, u32)>,
}

impl Failing {
    fn of(found: Vec<FailingPlace>) -> Self {
        let mut failing = Self::default();
        for found in found {
            let FailingPlace {
                check,
                part,
                path,
                fixed,
            } = found;
            let Some(path) = path else {
                failing.unplaced.insert((check, part));
                continue;
            };
            let in_file = failing.in_files.entry(path).or_default();
            let places = in_file.entry(check.clone()).or_default();
            match fixed {
                true => places.fixed += 1,
                false => places.open += 1,
            }
            failing.placed.insert((check, part));
        }
        failing
    }

    fn in_file(&self, path: &str, check: &str) -> bool {
        let found = self.in_files.get(path);
        found.is_some_and(|checks| checks.contains_key(check))
    }
}

pub(super) struct ByFile<'a> {
    /// The reviewed files in path order, each with the parts that hold it.
    files: BTreeMap<&'a str, Vec<&'a ReviewPart>>,
    parts: &'a [ReviewPart],
    /// The checks that judge files: switched on, and no command or gate.
    judging: BTreeSet<&'a str>,
    saved: PartResults,
    failing: Failing,
}

impl<'a> ByFile<'a> {
    fn new(review: &'a CodeReview, saved: PartResults, found: Vec<FailingPlace>) -> Self {
        let mut files: BTreeMap<&str, Vec<&ReviewPart>> = BTreeMap::new();
        for file in review.files_in_full() {
            files.entry(&file.path).or_default();
        }
        for part in &review.parts {
            // A file split inside one part is listed once for it.
            let held: BTreeSet<&str> = part.files.iter().map(|file| &*file.path).collect();
            for path in held {
                files.entry(path).or_default().push(part);
            }
        }
        let judging = review.inventory.iter().filter(|check| {
            let whole = matches!(check.source, Source::Command | Source::Gate(_));
            check.enabled && !whole
        });
        Self {
            files,
            parts: &review.parts,
            judging: judging.map(|check| &*check.id).collect(),
            saved,
            failing: Failing::of(found),
        }
    }

    /// The reviewed paths that sort after `after`; start with "".
    pub fn paths_after<'s>(&'s self, after: &'s str) -> impl Iterator<Item = &'a str> + 's {
        let paths = self.files.keys().copied();
        paths.skip_while(move |path| !after.is_empty() && *path <= after)
    }

    /// Every check that judged the file or has a finding in it.
    pub fn checks(&self, path: &str) -> Vec<FileCheck> {
        let mut checks = self.judged(path);
        for (check, places) in self.failing.in_files.get(path).into_iter().flatten() {
            let found = checks.entry(check.clone()).or_insert_with(|| FileCheck {
                check: check.clone(),
                status: CheckStatus::Failed,
                note: String::new(),
                places: 0,
                fixed: 0,
            });
            if found.status != CheckStatus::Failed {
                (found.status, found.note) = (CheckStatus::Failed, String::new());
            }
            (found.places, found.fixed) = (places.open, places.fixed);
        }
        checks.into_values().collect()
    }

    /// The results of the parts that hold the file, joined by check.
    fn judged(&self, path: &str) -> BTreeMap<String, FileCheck> {
        let mut results: BTreeMap<&str, Vec<CheckResult>> = BTreeMap::new();
        for part in self.files.get(path).into_iter().flatten() {
            let checks = part.checks.iter().map(String::as_str);
            for check in checks.filter(|check| self.judging.contains(check)) {
                let result = self.result_in(path, part, check);
                results.entry(check).or_default().push(result);
            }
        }
        let folded = results.values().filter_map(|results| fold(results));
        folded
            .map(|result| {
                let found = FileCheck {
                    check: result.check.clone(),
                    status: result.status,
                    note: result.note,
                    places: 0,
                    fixed: 0,
                };
                (result.check, found)
            })
            .collect()
    }

    /// What one part says about one of its files. A failure that names only
    /// other files passed this one.
    fn result_in(&self, path: &str, part: &ReviewPart, check: &str) -> CheckResult {
        let key = (check.to_owned(), part.position);
        let Some(saved) = self.saved.get(&key) else {
            return not_reached(check, part.reason.as_deref());
        };
        let mut result = saved.clone();
        if result.status != CheckStatus::Failed || self.failing.in_file(path, check) {
            return result;
        }
        if self.failing.placed.contains(&key) && !self.failing.unplaced.contains(&key) {
            result.status = CheckStatus::Passed;
        } else {
            result.note = prompts::FAILURE_NAMES_NO_PLACE.into();
        }
        result
    }

    /// For each check the number of files it has still to reach.
    pub fn files_left(&self) -> BTreeMap<&'a str, u64> {
        let mut left: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        for part in self.parts {
            let checks = part.checks.iter().map(String::as_str);
            for check in checks.filter(|check| self.unreached(check, part.position)) {
                let files = part.files.iter().map(|file| &*file.path);
                left.entry(check).or_default().extend(files);
            }
        }
        let counted = left.into_iter();
        counted
            .map(|(check, files)| (check, files.len() as u64))
            .collect()
    }

    fn unreached(&self, check: &str, part: u32) -> bool {
        let saved = self.saved.get(&(check.to_owned(), part));
        let missing = saved.is_none_or(|result| result.status == CheckStatus::NotReached);
        missing && self.judging.contains(check)
    }
}

impl Core {
    /// Reads once what a view of the review by file needs.
    pub(super) fn review_by_file<'a>(&self, review: &'a CodeReview) -> Result<ByFile<'a>> {
        let saved = self.store.code_review_part_results(&review.id)?;
        let found = self.store.code_review_failing_places(&review.id)?;
        Ok(ByFile::new(review, saved, found))
    }

    /// For each check the number of reviewed files it has still to reach.
    pub fn review_files_left<'a>(&self, review: &'a CodeReview) -> Result<BTreeMap<&'a str, u64>> {
        Ok(self.review_by_file(review)?.files_left())
    }
}
