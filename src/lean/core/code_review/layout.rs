//! What a new review stores: its scope, inventory, limits and initial part
//! layout. Reviewer profiles are resolved again from live configuration when
//! each part runs so model or provider updates take effect on continuation.

use crate::config::{Config, RoleKind, WorkKind};
use crate::lean::code_review::{
    Check, Choices, PartFile, Resolved, Reviewed, Scope, ScopeFile, Source,
};
use crate::lean::code_review::{inventory, lanes};
use crate::lean::store::{NewCodeReview, NewReviewPart, PartKind};
use crate::lean::*;
use std::collections::HashSet;

pub(super) fn new_review(
    config: &Config,
    scope: &Scope,
    resolved: &Resolved,
    choices: Choices,
) -> Result<NewCodeReview> {
    let inventory = inventory(config, Reviewed::new(scope, &resolved.files))?;
    let mut parts = parts(config, &inventory, &resolved.files)?;
    if scope.is_change() {
        parts.push(summary_part(config)?);
    }
    Ok(NewCodeReview {
        id: crate::id(),
        scope: scope.clone(),
        snapshot: resolved.commit.clone(),
        base: resolved.base.clone(),
        inventory,
        limits: config.code_size.clone(),
        choices,
        parts,
        skipped: resolved.skipped.clone(),
    })
}

/// The size part, one part for each command and gate, then the judged parts in
/// the order of their lanes. A review of a change ends with its summary.
fn parts(config: &Config, checks: &[Check], files: &[ScopeFile]) -> Result<Vec<NewReviewPart>> {
    let single = checks.iter().filter_map(|check| single_part(config, check));
    let mut parts = single.collect::<Result<Vec<_>>>()?;
    parts.extend(judged_parts(config, checks, files)?);
    parts.insert(0, size_part(checks, &parts, files));
    Ok(parts)
}

fn judged_parts(
    config: &Config,
    checks: &[Check],
    files: &[ScopeFile],
) -> Result<Vec<NewReviewPart>> {
    let lanes = lanes(config, checks, files)?.into_iter();
    let parts = lanes.flat_map(|lane| {
        let reviewer = lane.reviewer;
        lane.parts.into_iter().map(move |part| NewReviewPart {
            kind: PartKind::Judged,
            files: part.files,
            checks: part.checks,
            reviewer: Some(reviewer.clone()),
        })
    });
    Ok(parts.collect())
}

/// Written by a reviewer of code quality once the other parts were tried.
fn summary_part(config: &Config) -> Result<NewReviewPart> {
    let reviewer = config.resolve(WorkKind::CodeQuality, RoleKind::Reviewer)?;
    Ok(NewReviewPart {
        kind: PartKind::Summary,
        files: Vec::new(),
        checks: Vec::new(),
        reviewer: Some(reviewer),
    })
}

/// A command or a gate runs on its own, over the project as a whole.
fn single_part(config: &Config, check: &Check) -> Option<Result<NewReviewPart>> {
    let (kind, judge) = match check.source {
        Source::Command => (PartKind::Command, None),
        Source::Gate(work) => (PartKind::Gate, Some(work)),
        Source::Size | Source::Risk(_) | Source::Hygiene => return None,
    };
    check.enabled.then(|| {
        let reviewer = judge.map(|work| config.resolve(work, RoleKind::Reviewer));
        Ok(NewReviewPart {
            kind,
            files: Vec::new(),
            checks: vec![check.id.clone()],
            reviewer: reviewer.transpose()?,
        })
    })
}

/// Lists every file of the scope and every check no other part has, so that
/// each check of the inventory gets a result.
fn size_part(checks: &[Check], others: &[NewReviewPart], files: &[ScopeFile]) -> NewReviewPart {
    let listed = others.iter().flat_map(|part| &part.checks);
    let listed: HashSet<&String> = listed.collect();
    let unlisted = checks.iter().filter(|check| !listed.contains(&check.id));
    let whole = |file: &ScopeFile| PartFile {
        path: file.path.clone(),
        first_line: 1,
        last_line: file.lines,
    };
    NewReviewPart {
        kind: PartKind::Size,
        files: files.iter().map(whole).collect(),
        checks: unlisted.map(|check| check.id.clone()).collect(),
        reviewer: None,
    }
}
