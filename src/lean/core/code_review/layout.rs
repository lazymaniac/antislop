//! What a new review stores: its scope, inventory, limits and initial part
//! layout. Reviewer profiles are resolved again from live configuration when
//! each part runs so model or provider updates take effect on continuation.

use crate::config::{Config, RoleKind, WorkKind};
use crate::lean::code_review::{
    Check, Choices, PartFile, Resolved, Reviewed, Scope, ScopeFile, Source,
};
use crate::lean::code_review::{inventory, lanes, manifest_groups};
use crate::lean::store::{NewCodeReview, NewReviewPart, PartKind};
use crate::lean::*;
use std::collections::HashSet;

pub(super) fn new_review(
    config: &Config,
    scope: &Scope,
    resolved: &Resolved,
    choices: Choices,
) -> Result<NewCodeReview> {
    let reviewed = Reviewed::new(scope, &resolved.files).about(choices.topic);
    let inventory = inventory(config, reviewed)?;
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

/// The size part, one part for each command and gate, those that ask about the
/// dependencies, then the judged parts in the order of their lanes. A review of a change ends with its summary.
fn parts(config: &Config, checks: &[Check], files: &[ScopeFile]) -> Result<Vec<NewReviewPart>> {
    let single = checks.iter().filter_map(|check| single_part(config, check));
    let mut parts = single.collect::<Result<Vec<_>>>()?;
    parts.extend(dependency_parts(config, checks, files)?);
    parts.extend(judged_parts(config, checks, files)?);
    parts.insert(0, size_part(checks, &parts, files));
    Ok(parts)
}

/// They run like gates, because they need tools and the network, but over the
/// manifests of one package manager at a time. Each check has parts of its own,
/// so that one whose tools fail does not hold up the others.
fn dependency_parts(
    config: &Config,
    checks: &[Check],
    files: &[ScopeFile],
) -> Result<Vec<NewReviewPart>> {
    let asked = checks.iter().filter(|check| check.enabled);
    let asked: Vec<&Check> = asked
        .filter(|check| check.source == Source::Dependency)
        .collect();
    if asked.is_empty() {
        return Ok(Vec::new());
    }
    let reviewer = config.resolve(WorkKind::SecurityPerformance, RoleKind::Reviewer)?;
    let groups = manifest_groups(files.iter().map(|file| file.path.as_str()));
    let parts = groups.iter().flat_map(|group| {
        let held = files.iter().filter(|file| group.contains(&&*file.path));
        let held: Vec<PartFile> = held.map(whole).collect();
        let reviewer = &reviewer;
        asked.iter().map(move |check| NewReviewPart {
            kind: PartKind::Gate,
            files: held.clone(),
            checks: vec![check.id.clone()],
            reviewer: Some(reviewer.clone()),
        })
    });
    Ok(parts.collect())
}

fn whole(file: &ScopeFile) -> PartFile {
    PartFile {
        path: file.path.clone(),
        first_line: 1,
        last_line: file.lines,
    }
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
        Source::Size
        | Source::Risk(_)
        | Source::Hygiene
        | Source::Security
        | Source::Dependency => return None,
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
    NewReviewPart {
        kind: PartKind::Size,
        files: files.iter().map(whole).collect(),
        checks: unlisted.map(|check| check.id.clone()).collect(),
        reviewer: None,
    }
}
