//! The shapes of the replies about a code review.

use crate::Result;
use crate::lean::Core;
use crate::lean::code_review::{Check, CheckResult, Pending, Resolved, Skipped, Source, Topic};
use crate::lean::store::{CodeReview, FindingCounts, FindingDetail, ReviewFinding, ReviewPart};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// The first reviewed paths in a preview; `files` counts all of them.
const SHOWN_PATHS: usize = 50;

/// What a review of a resolved scope would cover.
pub(super) fn preview(
    core: &Core,
    resolved: &Resolved,
    pending: Option<Pending>,
    (topic, checks): (Topic, &[Check]),
) -> Value {
    let switched_off: Vec<&Check> = checks.iter().filter(|check| !check.enabled).collect();
    json!({
        "topic": topic,
        "commit": resolved.commit,
        "base": resolved.base,
        "files": resolved.files.len(),
        "lines": resolved.lines,
        "paths": paths(resolved),
        "uncommitted": pending.map(|pending| pending.uncommitted),
        "new": pending.map(|pending| pending.new),
        "skipped": skipped(&resolved.skipped),
        "checks": per_source(checks),
        "switched_off": switched_off,
        "one_at_a_time": one_at_a_time(core),
    })
}

/// Whether the project lets one agent work at a time, whatever was chosen.
fn one_at_a_time(core: &Core) -> bool {
    core.config_snapshot().policy.single_agent
}

fn paths(resolved: &Resolved) -> Vec<&str> {
    let files = resolved.files.iter().take(SHOWN_PATHS);
    files.map(|file| file.path.as_str()).collect()
}

/// How many checks of each source are switched on.
fn per_source(checks: &[Check]) -> BTreeMap<&'static str, usize> {
    let mut counts = BTreeMap::from(Source::NAMES.map(|source| (source, 0)));
    for check in checks.iter().filter(|check| check.enabled) {
        *counts.entry(check.source.name()).or_default() += 1;
    }
    counts
}

pub(super) fn skipped(files: &[Skipped]) -> Vec<Value> {
    let files = files.iter().map(
        |file| json!({"path": file.path, "reason": file.reason, "unreadable": file.unreadable}),
    );
    files.collect()
}

/// The review without its findings and the list of skipped files; it is read
/// again after every change.
pub(super) fn review(core: &Core, review: &CodeReview) -> Result<Value> {
    let counts = core.store.code_review_finding_counts(&review.id)?;
    let (skipped, unreadable) = core.store.code_review_skipped_counts(&review.id)?;
    let marked = core.store.code_review_marked_count(&review.id)?;
    let parts: Vec<Value> = review.parts.iter().map(part).collect();
    let left = core.review_files_left(review)?;
    Ok(json!({
        "review": review.id,
        "state": review.state,
        "paused": review.paused,
        "reason": review.reason,
        "scope": review.scope,
        "commit": review.snapshot,
        "base": review.base,
        "choices": review.choices,
        "one_at_a_time": one_at_a_time(core),
        "parts": parts,
        "results": results(review, &counts, &left),
        "files": review.files_in_full().count(),
        "missing": core.missing_review_work(review),
        "skipped": skipped,
        "unreadable": unreadable,
        "marked": marked,
        "rounds": core.store.fix_rounds(&review.id)?,
        "revision": review.revision,
    }))
}

fn part(part: &ReviewPart) -> Value {
    json!({
        "position": part.position,
        "kind": part.kind,
        "state": part.state,
        "turn": part.turn,
        "reason": part.reason,
        "files": part.files.len(),
        "checks": part.checks.len(),
    })
}

/// The folded result of each check with what it is, its findings by state and
/// the files it has still to reach.
fn results(review: &CodeReview, counts: &FindingCounts, left: &BTreeMap<&str, u64>) -> Vec<Value> {
    let checks = review.inventory.iter();
    let checks: BTreeMap<&str, &Check> = checks.map(|check| (check.id.as_str(), check)).collect();
    let result = |result: &CheckResult| {
        let check = checks.get(result.check.as_str());
        json!({
            "check": result.check,
            "source": check.map(|check| check.source),
            "text": check.map(|check| &check.text),
            "status": result.status,
            "note": result.note,
            "findings": counts.get(&result.check).cloned().unwrap_or_default(),
            "files_left": left.get(result.check.as_str()).copied().unwrap_or_default(),
        })
    };
    review.results.iter().map(result).collect()
}

/// A finding without its long texts.
pub(super) fn row(finding: &ReviewFinding) -> Value {
    json!({
        "id": finding.id,
        "number": finding.number,
        "check": finding.check,
        "origin": finding.origin,
        "severity": finding.severity,
        "state": finding.state,
        "path": finding.path,
        "line": finding.line,
        "function": finding.function,
        "problem": finding.problem,
        "marked": finding.marked,
        "outcome": finding.outcome,
        "outcome_note": finding.outcome_note,
        "fix": finding.fix,
        "unchecked": finding.unchecked,
        "also": finding.also,
        "revision": finding.revision,
    })
}

/// A finding with its whole texts.
pub(super) fn detail(detail: &FindingDetail) -> Value {
    let mut reply = row(&detail.finding);
    reply["end_line"] = json!(detail.finding.end_line);
    reply["problem"] = json!(detail.text.problem);
    reply["evidence"] = json!(detail.text.evidence);
    reply["suggestion"] = json!(detail.text.suggestion);
    reply["outcome_note"] = json!(detail.outcome_note);
    reply
}
