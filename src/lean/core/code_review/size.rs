//! The size part, which the runtime measures itself. It also answers for the
//! checks that no other part runs.

use super::job::Job;
use crate::lean::code_review::{CheckResult, CheckStatus, PartFile, Resolved};
use crate::lean::code_review::{ScopeFile, size_review};
use crate::lean::store::{CodeReview, PartDone, ReviewPart};
use crate::lean::*;

pub(super) fn run(job: &Job, part: &ReviewPart) -> Result<PartDone> {
    let review = &job.review;
    let mut sizes = size_review(&job.repository, &measured_scope(review), job.sizes()?)?;
    // A review started by an older version does not hold every rule.
    sizes
        .findings
        .retain(|finding| part.checks.contains(&finding.check));
    let results = part.checks.iter().map(|check| {
        let mut measured = sizes.checks.iter();
        let measured = measured.find(|result| result.check == *check).cloned();
        measured.unwrap_or_else(|| unrun(review, check))
    });
    Ok(PartDone {
        results: results.collect(),
        findings: sizes.findings,
        text: None,
    })
}

/// The stored scope, as far as measuring reads it: the commit, what it is
/// compared with and the paths, which the size part lists in full.
pub(super) fn measured_scope(review: &CodeReview) -> Resolved {
    let files: Vec<&PartFile> = review.files_in_full().collect();
    let file = |range: &PartFile| ScopeFile {
        path: range.path.clone(),
        bytes: 0,
        lines: range.last_line,
        line_bytes: Vec::new(),
    };
    Resolved {
        commit: review.snapshot.clone(),
        base: review.base.clone(),
        files: files.iter().map(|range| file(range)).collect(),
        skipped: Vec::new(),
        lines: files.iter().map(|range| range.last_line).sum(),
    }
}

/// A check that is switched off, or that found no line to be judged on.
fn unrun(review: &CodeReview, check: &str) -> CheckResult {
    let mut inventory = review.inventory.iter();
    let enabled = inventory.any(|known| known.id == check && known.enabled);
    let (status, note) = match enabled {
        true => (
            CheckStatus::NotApplicable,
            "The scope has no line to check.",
        ),
        false => (CheckStatus::SwitchedOff, ""),
    };
    CheckResult {
        check: check.to_owned(),
        status,
        note: note.into(),
    }
}
