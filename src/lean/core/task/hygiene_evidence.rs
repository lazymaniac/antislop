//! Runtime-owned, phase-bound evidence for the scoped H001–H004 review checks.
//! This module only observes Git and the content store. It never edits a worker
//! or reviewer checkout, and it never treats a worker/reviewer report as proof.
use crate::lean::agent_tools::turn_inputs::{ReadFor, TurnInputs};
use crate::lean::store::{MAX_REVIEW_SECTION_BYTES, ReviewCapture, ReviewRow, ReviewSection};
use crate::lean::*;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::Path;

const SECTION_LABELS: [&str; 8] = [
    "diff",
    "uncommitted",
    "paths",
    "context",
    "imports",
    "whitespace",
    "inventory",
    "provenance",
];
const BLOCKING: [&str; 7] = [
    "blocked",
    "error",
    "denied_read",
    "non_utf8",
    "overflow",
    "stale",
    "ambiguous",
];

/// Capture the initial inventory before a worker CLI can change the checkout.
pub(in crate::lean) fn baseline(
    core: &Core,
    task: &Task,
    spec: &TaskContract,
    workdir: &Path,
) -> Result<()> {
    if !applicable(task, spec)? {
        return Ok(());
    }
    capture(
        core, task, spec, workdir, "baseline", None, None, None, false,
    )
    .map(|_| ())
}

/// Conflict repair starts a new round against the snapshot onto which its
/// changes will be transplanted. The original task result remains intact in
/// the live task row; the evidence clone uses a null early result and may have
/// a different HEAD because the repair worktree is already conflicted.
pub(in crate::lean) fn repair_baseline(
    core: &Core,
    task: &Task,
    spec: &TaskContract,
    workdir: &Path,
) -> Result<()> {
    if !applicable(task, spec)? {
        return Ok(());
    }
    capture(
        core, task, spec, workdir, "baseline", None, None, None, true,
    )
    .map(|_| ())
}

/// Manual recovery is not the first worker turn. If no earlier baseline exists
/// and the checkout is dirty, reconstructing one would hide user edits, so
/// stop before snapshot/reviewer setup instead of inventing provenance.
pub(in crate::lean) fn manual_baseline(
    core: &Core,
    task: &Task,
    spec: &TaskContract,
    workdir: &Path,
) -> Result<()> {
    if !applicable(task, spec)? {
        return Ok(());
    }
    let current = core.store.task_review_capture_for_phase(
        &task.id,
        task.input_generation,
        task.round,
        "baseline",
        None,
    )?;
    require(
        current.len() <= 1,
        "review evidence: ambiguous current-round manual baseline",
    )?;
    if let Some(row) = current.first() {
        validate_manual_baseline_row(core, task, workdir, row)?;
        return Ok(());
    }

    // Manual recovery increments the round after the user has edited the
    // checkout. Carry the latest earlier baseline only after verifying its
    // immutable identity and the current task/checkout identity. Never use a
    // dirty checkout as a replacement baseline.
    let source_round = core.store.db().query_row(
        "SELECT max(round) FROM task_review_evidence
             WHERE kind='capture' AND task_id=?1 AND input_generation=?2
               AND round<?3 AND phase='baseline' AND reviewer_turn IS NULL",
        rusqlite::params![task.id, task.input_generation, task.round as i64],
        |row| row.get::<_, Option<u32>>(0),
    )?;
    if let Some(source_round) = source_round {
        let head = git::head(workdir)?;
        if let Err(error) = core
            .store
            .carry_task_review_baseline(task, source_round, &head)
        {
            let capture = blocked_capture(
                task,
                "baseline",
                None,
                None,
                None,
                "blocked",
                &error.to_string(),
            );
            return finish_capture(core, capture, None, None).map(|_| ());
        }
        return Ok(());
    }
    if !git::is_clean(workdir) {
        let error = "review evidence: missing manual baseline provenance; refusing to reconstruct it from a dirty state";
        let capture = blocked_capture(task, "baseline", None, None, None, "blocked", error);
        return finish_capture(core, capture, None, None).map(|_| ());
    }
    baseline(core, task, spec, workdir)
}

fn validate_manual_baseline_row(
    core: &Core,
    task: &Task,
    workdir: &Path,
    row: &ReviewRow,
) -> Result<()> {
    if blocking(&row.status) {
        return Err(Error::Invalid(row.error.clone().unwrap_or_else(|| {
            "review evidence: manual baseline is blocked".into()
        })));
    }
    require(
        row.round == task.round
            && row.base == task.base.clone().unwrap_or_default()
            && row.result.is_none()
            && row.reviewer_turn.is_none()
            && row.bundle_id.is_none(),
        "review evidence: stale or ambiguous current-round manual baseline",
    )?;
    let stored = core
        .store
        .task_by_id(&task.id)?
        .ok_or_else(|| Error::Invalid("review evidence: task disappeared".into()))?;
    require(
        stored.input_generation == task.input_generation
            && (stored.round == task.round || stored.round.checked_add(1) == Some(task.round))
            && stored.base == task.base
            && stored.result == task.result,
        "review evidence: stale task identity during manual baseline validation",
    )?;
    let provenance = core
        .store
        .task_review_section_text(&row.id, "provenance", None)?;
    let baseline_head = provenance
        .lines()
        .find_map(|line| line.strip_prefix("head="))
        .ok_or_else(|| {
            Error::Invalid("review evidence: manual baseline has no checkout identity".into())
        })?;
    let current_head = git::head(workdir)?;
    require(
        current_head == baseline_head
            || task
                .result
                .as_deref()
                .is_some_and(|result| result == current_head),
        "review evidence: checkout identity changed after the manual baseline",
    )?;
    Ok(())
}

/// Capture pending work immediately before the normal final commit. The early
/// row deliberately has no result, even when an earlier checkpoint has one.
pub(in crate::lean) fn pre_commit(
    core: &Core,
    task: &Task,
    spec: &TaskContract,
    workdir: &Path,
) -> Result<()> {
    if !applicable(task, spec)? {
        return Ok(());
    }
    capture(
        core,
        task,
        spec,
        workdir,
        "pre_commit",
        None,
        None,
        None,
        false,
    )
    .map(|_| ())
}

/// Capture the exact committed pair immediately after `task.result` is assigned.
pub(in crate::lean) fn post_commit(
    core: &Core,
    task: &Task,
    spec: &TaskContract,
    workdir: &Path,
) -> Result<()> {
    if !applicable(task, spec)? {
        return Ok(());
    }
    let result = task.result.clone().ok_or_else(|| {
        Error::Invalid("review evidence: post-commit capture has no task.result".into())
    })?;
    capture(
        core,
        task,
        spec,
        workdir,
        "post_commit",
        Some(result),
        None,
        None,
        false,
    )
    .map(|_| ())
}

/// Capture at reviewer prompt preparation and expose only exact turn-input
/// references in the prompt. The manifest and all bodies remain in the content
/// store; no reviewer-writable evidence table is consulted.
pub(in crate::lean) fn remaining(
    core: &Core,
    task: &Task,
    spec: &TaskContract,
    workdir: &Path,
    reviewer_turn: &str,
    inputs: &mut TurnInputs,
) -> Result<String> {
    if !applicable(task, spec)? {
        return Ok(String::new());
    }
    let result = task.result.clone().ok_or_else(|| {
        Error::Invalid("review evidence: remaining capture has no task.result".into())
    })?;
    let existing = core.store.task_review_capture_for_phase(
        &task.id,
        task.input_generation,
        task.round,
        "remaining",
        Some(reviewer_turn),
    )?;
    require(
        existing.len() <= 1,
        "review evidence: ambiguous remaining captures",
    )?;
    let bundle_id = if let Some(old) = existing.first() {
        require(
            old.result.as_deref() == Some(result.as_str())
                && old.base == task.base.clone().unwrap_or_default(),
            "review evidence: stale remaining capture",
        )?;
        old.bundle_id.clone().ok_or_else(|| {
            Error::Invalid("review evidence: remaining capture has no bundle".into())
        })?
    } else {
        crate::id()
    };
    capture(
        core,
        task,
        spec,
        workdir,
        "remaining",
        Some(result),
        Some(reviewer_turn),
        Some(bundle_id.as_str()),
        false,
    )?;
    // Load the authoritative binding, never a dirty checkout or an
    // agent_evidence/task.feedback citation.
    register_bundle(core, &bundle_id, reviewer_turn, inputs)
}

/// Manual recovery creates a snapshot before its review worktree is attached.
/// Verify that the normal pre/post provenance exists before that mutation.
pub(in crate::lean) fn ensure_manual_provenance(
    core: &Core,
    task: &Task,
    spec: &TaskContract,
    project: &Path,
) -> Result<()> {
    if !applicable(task, spec)? {
        return Ok(());
    }
    let base = task.base.as_deref().ok_or_else(|| {
        Error::Invalid(
            "review evidence: manual review has no recorded base; refusing to reconstruct provenance from a dirty state"
                .into(),
        )
    })?;
    let result = task.result.as_deref().ok_or_else(|| {
        Error::Invalid("review evidence: manual review has no snapshot result".into())
    })?;
    for (phase, expected_result) in [
        ("baseline", None),
        ("pre_commit", None),
        ("post_commit", Some(result)),
    ] {
        let rows = core.store.task_review_capture_for_phase(
            &task.id,
            task.input_generation,
            task.round,
            phase,
            None,
        )?;
        require(
            rows.len() == 1,
            "review evidence: missing or ambiguous manual provenance",
        )?;
        let row = &rows[0];
        require(
            row.base == base && row.result.as_deref() == expected_result,
            "review evidence: stale manual provenance; refusing review-worktree mutation",
        )?;
        require(
            !blocking(&row.status),
            "review evidence: manual provenance is blocked",
        )?;
    }
    // The snapshot must still name the exact result in the source repository.
    verify_commit(project, result)?;
    Ok(())
}

fn applicable(task: &Task, spec: &TaskContract) -> Result<bool> {
    let role = format!("reviewer:{}", task.id);
    // Reserved authored collisions fail closed before any worker/reviewer CLI.
    tasks::task_review_obligations_for_task(task, spec, &role)?;
    Ok(tasks::task_review_applies_for_task(task, spec, &role))
}

/// A dirty checkout is safe to inventory only for the first worker/reviewer
/// round, or when the caller explicitly supplies a repair snapshot base. A
/// later round without its own baseline may contain another actor's edits;
/// never turn those edits into a fresh baseline. Turn scope is checked as
/// well as the in-memory round/report because restart preparation can clear
/// the report before this function runs.
fn has_prior_worker_activity(core: &Core, task: &Task) -> Result<bool> {
    if task.round > 1 || task.report.is_some() {
        return Ok(true);
    }
    let worker = format!("worker:{}", task.id);
    let reviewer = format!("reviewer:{}", task.id);
    let db = core.store.db();
    // A turn row is sufficient evidence of prior activity even if an
    // interrupted turn never persisted its input rows. Any scoped worker or
    // reviewer turn makes a dirty, baseline-less checkout unsafe to invent.
    Ok(db.query_row(
        "SELECT EXISTS(
           SELECT 1 FROM turns t
           JOIN turn_scopes s ON s.turn_id=t.id
           WHERE s.task_id=?1 AND t.role IN (?2,?3))",
        rusqlite::params![task.id, worker, reviewer],
        |row| row.get(0),
    )?)
}

#[allow(clippy::too_many_arguments)]
fn capture(
    core: &Core,
    task: &Task,
    spec: &TaskContract,
    workdir: &Path,
    phase: &str,
    result: Option<String>,
    reviewer_turn: Option<&str>,
    bundle_id: Option<&str>,
    allow_resumed_head: bool,
) -> Result<String> {
    let existing = core.store.task_review_capture_for_phase(
        &task.id,
        task.input_generation,
        task.round,
        phase,
        reviewer_turn,
    )?;
    require(
        existing.len() <= 1,
        "review evidence: ambiguous capture rows",
    )?;
    if matches!(phase, "post_commit" | "remaining") && result.is_none() {
        return Err(Error::Invalid(
            "review evidence: exact result is required for this phase".into(),
        ));
    }
    if let Some(old) = existing.first() {
        require(
            old.base == task.base.clone().unwrap_or_default()
                && old.result == result
                && old.bundle_id.as_deref() == bundle_id,
            "review evidence: stale or ambiguous existing capture",
        )?;
        require(
            !blocking(&old.status),
            "review evidence: existing capture is blocked",
        )?;
        if phase == "pre_commit" {
            // A clean checkout at the recorded result is the expected
            // recheck path: the pending capture intentionally describes the
            // earlier pre-commit state. Any other repeat must still describe
            // the current pending state, rather than silently reusing it.
            let current_head = git::head(workdir).ok();
            let previous_head = capture_head(core, &old.id, reviewer_turn)?;
            let at_result = task
                .result
                .as_deref()
                .is_some_and(|result| current_head.as_deref() == Some(result));
            let advanced = match (previous_head.as_deref(), current_head.as_deref()) {
                (Some(previous), Some(current)) if previous != current => git::git_bounded(
                    workdir,
                    &["merge-base", "--is-ancestor", previous, current],
                    1024,
                )
                .is_ok_and(|output| {
                    output.status.success() && !output.stdout_overflow && !output.stderr_overflow
                }),
                _ => false,
            };
            let clean_recheck =
                git::is_clean(workdir) && previous_head.is_some() && (at_result || advanced);
            if !clean_recheck {
                existing_capture_current(
                    core,
                    task,
                    spec,
                    workdir,
                    old,
                    phase,
                    result.as_deref(),
                    reviewer_turn,
                    bundle_id,
                )?;
            }
        } else if matches!(phase, "post_commit" | "remaining") {
            existing_capture_current(
                core,
                task,
                spec,
                workdir,
                old,
                phase,
                result.as_deref(),
                reviewer_turn,
                bundle_id,
            )?;
        }
        return Ok(old.id.clone());
    }

    if matches!(phase, "pre_commit" | "post_commit" | "remaining") {
        let baselines = core.store.task_review_capture_for_phase(
            &task.id,
            task.input_generation,
            task.round,
            "baseline",
            None,
        )?;
        require(
            baselines.len() == 1
                && baselines[0].base == task.base.clone().unwrap_or_default()
                && !blocking(&baselines[0].status),
            "review evidence: missing or stale baseline provenance; refusing to reconstruct it",
        )?;
    }
    if phase == "remaining" {
        let stored = core
            .store
            .task_by_id(&task.id)?
            .ok_or_else(|| Error::Invalid("review evidence: task disappeared".into()))?;
        require(
            stored.input_generation == task.input_generation
                && stored.round == task.round
                && stored.base == task.base
                && stored.result == result,
            "review evidence: stale task generation/result at reviewer prompt preparation",
        )?;
        for phase in ["pre_commit", "post_commit"] {
            let rows = core.store.task_review_capture_for_phase(
                &task.id,
                task.input_generation,
                task.round,
                phase,
                None,
            )?;
            require(
                rows.len() == 1
                    && rows[0].base == task.base.clone().unwrap_or_default()
                    && (phase != "post_commit" || rows[0].result == result)
                    && !blocking(&rows[0].status),
                "review evidence: missing or stale pre/post-commit provenance",
            )?;
        }
    }

    let base = task.base.clone().unwrap_or_default();
    if base.is_empty() {
        let error = "review evidence: missing recorded base; refusing to reconstruct provenance from a dirty state";
        let capture = blocked_capture(
            task,
            phase,
            result,
            reviewer_turn,
            bundle_id,
            "blocked",
            error,
        );
        return finish_capture(core, capture, bundle_id, reviewer_turn);
    }
    if matches!(phase, "post_commit" | "remaining") && result.is_none() {
        return Err(Error::Invalid(
            "review evidence: exact result is required for this phase".into(),
        ));
    }
    if phase == "baseline"
        && !allow_resumed_head
        && !git::is_clean(workdir)
        && (task.result.is_some() || has_prior_worker_activity(core, task)?)
    {
        let error = "review evidence: missing baseline provenance; refusing to reconstruct it from a dirty state";
        let capture = blocked_capture(
            task,
            phase,
            result,
            reviewer_turn,
            bundle_id,
            "blocked",
            error,
        );
        return finish_capture(core, capture, bundle_id, reviewer_turn);
    }

    let baseline = if phase == "baseline" {
        BaselineEvidence::default()
    } else {
        read_baseline_evidence(core, task)?
    };
    // The initial baseline describes the actual worktree, including tracked
    // and untracked edits that predate the worker. Later phases compare their
    // pending/committed target with the recorded base.
    let target = match phase {
        "baseline" | "pre_commit" => None,
        "post_commit" | "remaining" => result.clone(),
        _ => return Err(Error::Invalid("review evidence: unknown phase".into())),
    };
    let sections = capture_sections(
        workdir,
        &base,
        target.as_deref(),
        &baseline,
        spec,
        phase,
        result.as_deref(),
        reviewer_turn,
        bundle_id,
        phase == "baseline" && (allow_resumed_head || task.result.is_some()),
        phase == "baseline",
    );
    let (status, error) = aggregate(&sections);
    let capture = ReviewCapture {
        task_id: task.id.clone(),
        input_generation: task.input_generation,
        round: task.round,
        phase: phase.into(),
        base,
        result,
        reviewer_turn: reviewer_turn.map(str::to_owned),
        bundle_id: bundle_id.map(str::to_owned),
        status,
        error,
        sections,
    };
    finish_capture(core, capture, bundle_id, reviewer_turn)
}

#[derive(Default)]
struct BaselineEvidence {
    paths: BTreeSet<Vec<u8>>,
    diff: String,
}

/// Build the complete section set in one place. In particular, import evidence
/// inherits a blocking diff/path state instead of becoming a misleading empty
/// section when its input could not be inspected.
#[allow(clippy::too_many_arguments)]
fn capture_sections(
    dir: &Path,
    base: &str,
    target: Option<&str>,
    baseline: &BaselineEvidence,
    spec: &TaskContract,
    phase: &str,
    result: Option<&str>,
    reviewer_turn: Option<&str>,
    bundle_id: Option<&str>,
    allow_resumed_head: bool,
    initial: bool,
) -> Vec<ReviewSection> {
    let diff = patch_section(dir, base, target, 3, true);
    let uncommitted = patch_section(dir, "HEAD", None, 3, true);
    let paths = paths_section(dir, base, target, &baseline.paths, spec, initial);
    let context = patch_section(dir, base, target, 12, true);
    let imports = imports_for_capture(dir, target, &diff, &uncommitted, &paths);
    let baseline_diff = if initial {
        diff.body.as_str()
    } else {
        baseline.diff.as_str()
    };
    let whitespace = whitespace_section(&diff, &paths, Some(baseline_diff));
    let inventory = inventory_section(dir, base, &baseline.paths, spec, initial);
    let provenance = provenance_section(
        dir,
        base,
        result,
        phase,
        reviewer_turn,
        bundle_id,
        allow_resumed_head,
    );
    vec![
        diff,
        uncommitted,
        paths,
        context,
        imports,
        whitespace,
        inventory,
        provenance,
    ]
    .into_iter()
    .map(|section| {
        if section.body.len() > MAX_REVIEW_SECTION_BYTES {
            error_section(
                &section.label,
                "overflow",
                format!(
                    "section body exceeds {MAX_REVIEW_SECTION_BYTES} bytes; no prefix was accepted"
                ),
            )
        } else {
            section
        }
    })
    .collect()
}

fn imports_for_capture(
    dir: &Path,
    target: Option<&str>,
    diff: &ReviewSection,
    uncommitted: &ReviewSection,
    paths: &ReviewSection,
) -> ReviewSection {
    for section in [diff, uncommitted, paths] {
        if blocking(&section.status) {
            return error_section(
                "imports",
                &section.status,
                section.error.clone().unwrap_or_else(|| {
                    format!(
                        "{} evidence is unavailable: {}",
                        section.label, section.status
                    )
                }),
            );
        }
    }
    imports_section(dir, target, paths)
}

fn capture_head(core: &Core, capture: &str, reviewer_turn: Option<&str>) -> Result<Option<String>> {
    let provenance = core
        .store
        .task_review_section_text(capture, "provenance", reviewer_turn)?;
    Ok(provenance
        .lines()
        .find_map(|line| line.strip_prefix("head=").map(str::to_owned)))
}

#[allow(clippy::too_many_arguments)]
fn existing_capture_current(
    core: &Core,
    task: &Task,
    spec: &TaskContract,
    workdir: &Path,
    old: &ReviewRow,
    phase: &str,
    result: Option<&str>,
    reviewer_turn: Option<&str>,
    bundle_id: Option<&str>,
) -> Result<()> {
    let base = task.base.clone().unwrap_or_default();
    let baseline = read_baseline_evidence(core, task)?;
    let target = if phase == "pre_commit" { None } else { result };
    let current = capture_sections(
        workdir,
        &base,
        target,
        &baseline,
        spec,
        phase,
        result,
        reviewer_turn,
        bundle_id,
        false,
        false,
    );
    for section in current {
        let label = section.label.clone();
        let previous = core
            .store
            .task_review_section_text(&old.id, &label, reviewer_turn)?;
        require(
            previous == section.body,
            &format!(
                "review evidence: existing {phase} capture is stale; {label} changed: {}",
                section
                    .error
                    .clone()
                    .unwrap_or_else(|| format!("status={}", section.status))
            ),
        )?;
    }
    Ok(())
}

fn finish_capture(
    core: &Core,
    capture: ReviewCapture,
    bundle_id: Option<&str>,
    reviewer_turn: Option<&str>,
) -> Result<String> {
    let binding = bundle_id
        .zip(reviewer_turn)
        .zip(capture.result.as_deref())
        .map(|((bundle, turn), result)| (bundle, result, turn));
    let id = core.store.record_task_review_capture(&capture, binding)?;
    if blocking(&capture.status) {
        return Err(Error::Invalid(
            capture
                .error
                .unwrap_or_else(|| "review evidence: capture is blocked".into()),
        ));
    }
    Ok(id)
}

fn bound_error(error: String) -> String {
    const MAX_ERROR_BYTES: usize = 8192;
    if error.len() <= MAX_ERROR_BYTES {
        return error;
    }
    let suffix = "…";
    let mut end = MAX_ERROR_BYTES - suffix.len();
    while !error.is_char_boundary(end) {
        end -= 1;
    }
    let mut bounded = error[..end].to_owned();
    bounded.push_str(suffix);
    bounded
}

fn blocked_capture(
    task: &Task,
    phase: &str,
    result: Option<String>,
    reviewer_turn: Option<&str>,
    bundle_id: Option<&str>,
    status: &str,
    error: &str,
) -> ReviewCapture {
    let error = bound_error(error.to_owned());
    let error = if error.trim().is_empty() {
        "runtime evidence is blocked without a diagnostic".into()
    } else {
        error
    };
    let sections = SECTION_LABELS
        .iter()
        .map(|label| ReviewSection {
            label: (*label).into(),
            status: status.into(),
            error: Some(error.clone()),
            body: format!("{status}: {error}\n"),
        })
        .collect();
    ReviewCapture {
        task_id: task.id.clone(),
        input_generation: task.input_generation,
        round: task.round,
        phase: phase.into(),
        base: task.base.clone().unwrap_or_default(),
        result,
        reviewer_turn: reviewer_turn.map(str::to_owned),
        bundle_id: bundle_id.map(str::to_owned),
        status: status.into(),
        error: Some(error),
        sections,
    }
}

fn aggregate(sections: &[ReviewSection]) -> (String, Option<String>) {
    let errors = sections
        .iter()
        .filter(|section| blocking(&section.status))
        .filter_map(|section| {
            section
                .error
                .clone()
                .or_else(|| Some(section.status.clone()))
        })
        .collect::<BTreeSet<_>>();
    if errors.is_empty() {
        return ("ok".into(), None);
    }
    let status = if sections.iter().any(|section| section.status == "error") {
        "error"
    } else {
        "blocked"
    };
    let error = errors.into_iter().collect::<Vec<_>>().join("; ");
    let error = if error.trim().is_empty() {
        "runtime evidence is blocked without a diagnostic".into()
    } else {
        error
    };
    (status.into(), Some(bound_error(error)))
}

fn blocking(status: &str) -> bool {
    BLOCKING.contains(&status)
}

fn error_status(raw: &str) -> &'static str {
    let raw = raw.to_ascii_lowercase();
    if raw.contains("permission") || raw.contains("denied") {
        "denied_read"
    } else if raw.contains("overflow") || raw.contains("exceeds") || raw.contains("too large") {
        "overflow"
    } else if raw.contains("non-utf-8") || raw.contains("non_utf8") {
        "non_utf8"
    } else if raw.contains("stale") {
        "stale"
    } else if raw.contains("ambiguous") {
        "ambiguous"
    } else if raw.contains("blocked") {
        "blocked"
    } else {
        "error"
    }
}

fn error_section(label: &str, status: &str, error: impl Into<String>) -> ReviewSection {
    let error = bound_error(error.into());
    let error = if error.trim().is_empty() {
        "runtime evidence error without a diagnostic".into()
    } else {
        error
    };
    ReviewSection {
        label: label.into(),
        status: status.into(),
        error: Some(error.clone()),
        body: format!("{status}: {error}\n"),
    }
}

fn output_section(label: &str, output: git::BoundedOutput) -> ReviewSection {
    if output.stdout_overflow {
        return error_section(
            label,
            "overflow",
            format!("Git output exceeds {MAX_REVIEW_SECTION_BYTES} bytes; no prefix was accepted"),
        );
    }
    if output.stderr_overflow {
        return error_section(
            label,
            "overflow",
            "Git stderr exceeded the bounded diagnostic buffer; no diagnostic prefix was accepted",
        );
    }
    if !output.status.success() {
        let raw = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let raw = if raw.is_empty() {
            format!("git exited with {}", output.status)
        } else {
            raw
        };
        return error_section(label, error_status(&raw), raw);
    }
    if output.stdout.is_empty() {
        return ReviewSection {
            label: label.into(),
            status: "empty".into(),
            error: None,
            body: "empty\n".into(),
        };
    }
    match String::from_utf8(output.stdout) {
        Ok(body) => ReviewSection {
            label: label.into(),
            status: "ok".into(),
            error: None,
            body,
        },
        Err(error) => {
            let bytes = error.into_bytes();
            error_section(
                label,
                "non_utf8",
                format!(
                    "non-UTF-8 Git output: {} bytes, sha256={}",
                    bytes.len(),
                    crate::hash(&bytes)
                ),
            )
        }
    }
}

fn patch_section(
    dir: &Path,
    base: &str,
    rev: Option<&str>,
    unified: u32,
    include_untracked: bool,
) -> ReviewSection {
    let label = if unified == 12 {
        "context"
    } else if base == "HEAD" {
        "uncommitted"
    } else {
        "diff"
    };
    let unified = format!("--unified={unified}");
    let mut args = vec![
        "-c",
        "core.quotePath=false",
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--full-index",
        "-M",
        "-C",
        unified.as_str(),
        base,
    ];
    if let Some(rev) = rev {
        args.push(rev);
    }
    args.push("--");
    let mut output = match git::git_bounded(dir, &args, MAX_REVIEW_SECTION_BYTES) {
        Ok(output) => output,
        Err(error) => {
            let raw = error.to_string();
            return error_section(label, error_status(&raw), raw);
        }
    };
    if output.stdout_overflow || !output.status.success() || output.stderr_overflow {
        return output_section(label, output);
    }
    if include_untracked {
        let untracked = match git::git_bounded(
            dir,
            &["ls-files", "--others", "--exclude-standard", "-z"],
            MAX_REVIEW_SECTION_BYTES,
        ) {
            Ok(output) => output,
            Err(error) => return error_section(label, "error", error.to_string()),
        };
        if untracked.stdout_overflow || untracked.stderr_overflow || !untracked.status.success() {
            return output_section(label, untracked);
        }
        for path in untracked
            .stdout
            .split(|byte| *byte == 0)
            .filter(|p| !p.is_empty())
        {
            let Ok(path) = std::str::from_utf8(path) else {
                return error_section(
                    label,
                    "non_utf8",
                    "non-UTF-8 untracked path in pending diff",
                );
            };
            let extra = match git::git_bounded(
                dir,
                &[
                    "diff",
                    "--no-index",
                    "--no-color",
                    "--unified=3",
                    "--",
                    "/dev/null",
                    path,
                ],
                MAX_REVIEW_SECTION_BYTES,
            ) {
                Ok(output) => output,
                Err(error) => return error_section(label, "error", error.to_string()),
            };
            if extra.stdout_overflow || extra.stderr_overflow {
                return output_section(label, extra);
            }
            // --no-index uses 1 for an ordinary difference.
            if !extra.status.success() && extra.status.code() != Some(1) {
                return output_section(label, extra);
            }
            if output.stdout.len().saturating_add(extra.stdout.len()) > MAX_REVIEW_SECTION_BYTES {
                return error_section(label, "overflow", "combined pending diff exceeds 256 KiB");
            }
            output.stdout.extend_from_slice(&extra.stdout);
        }
    }
    output_section(label, output)
}

#[derive(Debug, Clone)]
struct PathFact {
    path: Vec<u8>,
    status: String,
    /// `old` and `new` disambiguate the two NUL-delimited names of a
    /// rename/copy; ordinary paths use `single`.
    side: &'static str,
    added: Option<String>,
    deleted: Option<String>,
    binary: bool,
}

fn paths_section(
    dir: &Path,
    base: &str,
    rev: Option<&str>,
    baseline: &BTreeSet<Vec<u8>>,
    spec: &TaskContract,
    initial: bool,
) -> ReviewSection {
    let label = "paths";
    let name = git_diff_bytes(dir, base, rev, "--name-status");
    let num = git_diff_bytes(dir, base, rev, "--numstat");
    let (name, num) = match (name, num) {
        (Ok(name), Ok(num)) => (name, num),
        (Err(error), _) | (_, Err(error)) => {
            let status = error_status(&error);
            return error_section(label, status, error);
        }
    };
    if name.stdout_overflow || num.stdout_overflow || name.stderr_overflow || num.stderr_overflow {
        return error_section(
            label,
            "overflow",
            "changed-path output/diagnostic exceeds its bound",
        );
    }
    if !name.status.success() || !num.status.success() {
        let raw = if !name.status.success() {
            String::from_utf8_lossy(&name.stderr).to_string()
        } else {
            String::from_utf8_lossy(&num.stderr).to_string()
        };
        return error_section(label, error_status(&raw), raw.trim());
    }
    let mut facts = match parse_name_status(&name.stdout) {
        Ok(facts) => facts,
        Err(error) => {
            let status = if error.contains("non-UTF-8") {
                "non_utf8"
            } else {
                "ambiguous"
            };
            return error_section(label, status, error);
        }
    };
    let numstat = match parse_numstat(&num.stdout) {
        Ok(facts) => facts,
        Err(error) => {
            let status = if error.contains("non-UTF-8") {
                "non_utf8"
            } else {
                "ambiguous"
            };
            return error_section(label, status, error);
        }
    };
    // name-status and numstat describe the same paths. Merge their facts so a
    // rename retains both NUL-delimited names without duplicate/incomplete
    // path records, and so binary numstat flags are not lost.
    for fact in numstat {
        if let Some(existing) = facts
            .iter_mut()
            .find(|old| old.path == fact.path && old.side == fact.side)
        {
            existing.added = fact.added;
            existing.deleted = fact.deleted;
            existing.binary |= fact.binary;
        } else {
            facts.push(fact);
        }
    }
    // Pending files are not present in a committed `rev` diff. Include them
    // for every phase so remaining/post-commit evidence cannot omit scratch
    // or imports that still exist only in the worker worktree.
    let untracked = match git::git_bounded(
        dir,
        &["ls-files", "--others", "--exclude-standard", "-z"],
        MAX_REVIEW_SECTION_BYTES,
    ) {
        Ok(output) => output,
        Err(error) => return error_section(label, "error", error.to_string()),
    };
    if untracked.stdout_overflow || untracked.stderr_overflow || !untracked.status.success() {
        return output_section(label, untracked);
    }
    for path in untracked
        .stdout
        .split(|b| *b == 0)
        .filter(|p| !p.is_empty())
    {
        let binary = match untracked_file_is_binary(dir, path) {
            Ok(binary) => binary,
            Err(error) => {
                let status = if error.starts_with("denied-read") {
                    "denied_read"
                } else if error.starts_with("overflow") {
                    "overflow"
                } else {
                    "error"
                };
                return error_section(label, status, error);
            }
        };
        facts.push(PathFact {
            path: path.to_vec(),
            status: "A".into(),
            side: "single",
            added: Some("?".into()),
            deleted: Some("0".into()),
            binary,
        });
    }
    let mut body = String::new();
    let mut non_utf8 = false;
    let mut binary = false;
    for fact in facts {
        binary |= fact.binary;
        non_utf8 |= std::str::from_utf8(&fact.path).is_err();
        let mut effective_baseline = baseline.clone();
        if initial {
            effective_baseline.insert(fact.path.clone());
        }
        let origin = classify_path(
            &fact.path,
            &fact.status,
            &effective_baseline,
            spec,
            dir,
            base,
        );
        body.push_str(&format!(
            "status={} side={} path={} path_hex={} origin={} added={} deleted={} binary={}\n",
            fact.status,
            fact.side,
            display_path(&fact.path),
            hex(&fact.path),
            origin,
            fact.added.as_deref().unwrap_or("?"),
            fact.deleted.as_deref().unwrap_or("?"),
            fact.binary
        ));
    }
    if body.is_empty() {
        body.push_str("empty: no changed paths\n");
    }
    ReviewSection {
        label: label.into(),
        status: if non_utf8 {
            "non_utf8".into()
        } else if binary {
            "binary".into()
        } else if body.starts_with("empty:") {
            "empty".into()
        } else {
            "ok".into()
        },
        error: non_utf8.then(|| "non-UTF-8 changed path; hex provenance is retained".into()),
        body,
    }
}

fn untracked_file_is_binary(dir: &Path, path: &[u8]) -> std::result::Result<bool, String> {
    let Ok(path) = std::str::from_utf8(path) else {
        // The path is already represented by its hex provenance. Treat an
        // unreadable/non-UTF-8 name as binary rather than silently scanning it.
        return Ok(true);
    };
    // Let Git classify the complete file, rather than looking for a NUL only
    // in an arbitrary prefix. --no-index reports binary numstat fields as '-'.
    let output = git::git_bounded(
        dir,
        &[
            "diff",
            "--no-index",
            "--numstat",
            "-z",
            "--",
            "/dev/null",
            path,
        ],
        1024,
    )
    .map_err(|error| format!("error {}: {error}", dir.join(path).display()))?;
    if output.stdout_overflow || output.stderr_overflow {
        return Err(format!("overflow: binary probe for {}", path));
    }
    if !output.status.success() && output.status.code() != Some(1) {
        let raw = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(
            if raw.to_ascii_lowercase().contains("permission")
                || raw.to_ascii_lowercase().contains("denied")
            {
                format!("denied-read {path}: {raw}")
            } else {
                format!(
                    "error {path}: {}",
                    if raw.is_empty() {
                        "git diff failed"
                    } else {
                        &raw
                    }
                )
            },
        );
    }
    let record = output
        .stdout
        .split(|byte| *byte == 0)
        .find(|record| !record.is_empty())
        .ok_or_else(|| format!("ambiguous: empty binary probe for {path}"))?;
    let mut fields = record.split(|byte| *byte == b'\t');
    let added = fields.next().unwrap_or_default();
    let deleted = fields.next().unwrap_or_default();
    if fields.next().is_some_and(|field| !field.is_empty())
        || added.is_empty()
        || deleted.is_empty()
    {
        return Err(format!("ambiguous: malformed binary probe for {path}"));
    }
    Ok(added == b"-" || deleted == b"-")
}

fn git_diff_bytes(
    dir: &Path,
    base: &str,
    rev: Option<&str>,
    kind: &str,
) -> std::result::Result<git::BoundedOutput, String> {
    let mut args = vec![
        "diff",
        "--no-color",
        "--no-ext-diff",
        "-M",
        "-C",
        kind,
        "-z",
        base,
    ];
    if let Some(rev) = rev {
        args.push(rev);
    }
    args.push("--");
    git::git_bounded(dir, &args, MAX_REVIEW_SECTION_BYTES).map_err(|error| error.to_string())
}

fn parse_name_status(bytes: &[u8]) -> std::result::Result<Vec<PathFact>, String> {
    let records = bytes
        .split(|b| *b == 0)
        .filter(|r| !r.is_empty())
        .collect::<Vec<_>>();
    let mut result = Vec::new();
    let mut index = 0;
    while index < records.len() {
        let status = std::str::from_utf8(records[index])
            .map_err(|_| "non-UTF-8 name-status record".to_owned())?
            .to_owned();
        index += 1;
        if index >= records.len() {
            return Err(format!("name-status record {status} has no path"));
        }
        let first = records[index].to_vec();
        index += 1;
        if status.starts_with('R') || status.starts_with('C') {
            if index >= records.len() {
                return Err(format!("rename/copy record {status} has no destination"));
            }
            let second = records[index].to_vec();
            index += 1;
            // Both names are provenance: the old name is baseline/user state,
            // while the new name is the implementation path to inspect.
            result.push(PathFact {
                path: first,
                status: status.clone(),
                side: "old",
                added: None,
                deleted: None,
                binary: false,
            });
            result.push(PathFact {
                path: second,
                status,
                side: "new",
                added: None,
                deleted: None,
                binary: false,
            });
        } else {
            result.push(PathFact {
                path: first,
                status,
                side: "single",
                added: None,
                deleted: None,
                binary: false,
            });
        }
    }
    Ok(result)
}

fn parse_numstat(bytes: &[u8]) -> std::result::Result<Vec<PathFact>, String> {
    let records = bytes
        .split(|b| *b == 0)
        .filter(|r| !r.is_empty())
        .collect::<Vec<_>>();
    let mut result = Vec::new();
    let mut index = 0;
    while index < records.len() {
        let record = records[index];
        index += 1;
        let first = record
            .iter()
            .position(|b| *b == b'\t')
            .ok_or_else(|| "numstat record has no added/deleted separator".to_owned())?;
        let second = record[first + 1..]
            .iter()
            .position(|b| *b == b'\t')
            .map(|offset| offset + first + 1)
            .ok_or_else(|| "numstat record has no path separator".to_owned())?;
        let added = std::str::from_utf8(&record[..first])
            .map_err(|_| "non-UTF-8 numstat added count".to_owned())?
            .to_owned();
        let deleted = std::str::from_utf8(&record[first + 1..second])
            .map_err(|_| "non-UTF-8 numstat deleted count".to_owned())?
            .to_owned();
        let binary = added == "-" || deleted == "-";
        let path = &record[second + 1..];
        if !path.is_empty() {
            result.push(PathFact {
                binary,
                path: path.to_vec(),
                status: "M".into(),
                side: "single",
                added: Some(added),
                deleted: Some(deleted),
            });
            continue;
        }
        // With -z, a rename/copy numstat record is `added\\tdeleted\\t\\0old\\0new`.
        if index + 1 >= records.len() {
            return Err("rename/copy numstat record is missing old/new paths".into());
        }
        let old = records[index].to_vec();
        let new = records[index + 1].to_vec();
        index += 2;
        for (path, side) in [(old, "old"), (new, "new")] {
            result.push(PathFact {
                binary,
                path,
                status: "R".into(),
                side,
                added: Some(added.clone()),
                deleted: Some(deleted.clone()),
            });
        }
    }
    Ok(result)
}

/// The hex field is metadata, not part of the display filename. Parse it from
/// the right so a filename containing the literal text ` path_hex=` remains
/// intact and cannot bypass baseline provenance.
fn path_hex_field(line: &str) -> Option<&str> {
    line.rsplit(" path_hex=").next()?.split(' ').next()
}

fn display_path(path: &[u8]) -> String {
    match std::str::from_utf8(path) {
        Ok(path) => serde_json::to_string(path).unwrap_or_else(|_| "\"?\"".into()),
        Err(_) => format!("hex:{}", hex(path)),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn classify_path(
    path: &[u8],
    status: &str,
    baseline: &BTreeSet<Vec<u8>>,
    spec: &TaskContract,
    dir: &Path,
    base: &str,
) -> String {
    let text = String::from_utf8_lossy(path).to_ascii_lowercase();
    if spec.outputs.iter().any(|output| output.as_bytes() == path) {
        return "declared-output".into();
    }
    let in_base = std::str::from_utf8(path)
        .ok()
        .and_then(|path| {
            git::git(dir, &["cat-file", "-e", &format!("{base}:{path}")])
                .ok()
                .map(|output| output.status.success())
        })
        .unwrap_or(false);
    if baseline.contains(path) || in_base {
        return "user-baseline".into();
    }
    if ["tests", "test", "fixtures", "fixture"]
        .iter()
        .any(|part| text.split('/').any(|p| p == *part))
        || text.ends_with("_test.rs")
        || text.contains(".test.")
    {
        return "intentional-test-or-fixture".into();
    }
    if [
        ".gitignore",
        "cargo.toml",
        "cargo.lock",
        "package.json",
        "package-lock.json",
        "readme.md",
        "makefile",
        "dockerfile",
        "pyproject.toml",
        "tsconfig.json",
    ]
    .iter()
    .any(|name| text.ends_with(name))
    {
        return "required-project-file".into();
    }
    let created = status.starts_with('?')
        || status.contains('?')
        || status.contains('!')
        || status == "A"
        || status == "M"
        || status.starts_with('R')
        || status.starts_with('C');
    let file_name = text.rsplit('/').next().unwrap_or(text.as_str());
    let stem = file_name.split('.').next().unwrap_or(file_name);
    let scratch = matches!(stem, "scratch" | "tmp" | "temp" | "debug" | "cache")
        || text
            .split('/')
            .any(|part| matches!(part, "scratch" | "tmp" | "temp" | "debug" | "cache"))
        || [".log", ".tmp", ".bak", ".cache"]
            .iter()
            .any(|suffix| file_name.ends_with(suffix))
        || ["scratch", "one-off", "debug", "tmp", "temp"]
            .iter()
            .any(|needle| {
                file_name.starts_with(&format!("{needle}-"))
                    || file_name.starts_with(&format!("{needle}_"))
            });
    if created && scratch {
        return "task-created-scratch-candidate".into();
    }
    if [
        "rs", "py", "js", "ts", "tsx", "go", "java", "c", "h", "cpp", "hpp", "rb", "php", "cs",
        "swift", "kt", "scala",
    ]
    .iter()
    .any(|extension| text.ends_with(&format!(".{extension}")))
        || text.starts_with("src/")
    {
        return "intentional-source".into();
    }
    if created {
        return "task-created-unclassified".into();
    }
    "modified-baseline-or-unknown".into()
}

fn imports_section(dir: &Path, rev: Option<&str>, paths: &ReviewSection) -> ReviewSection {
    if blocking(&paths.status) {
        return error_section(
            "imports",
            &paths.status,
            paths.error.clone().unwrap_or_else(|| paths.status.clone()),
        );
    }
    let mut body = String::new();
    let mut found = false;
    let mut binary = false;
    let mut failed = None;
    let mut seen = BTreeSet::new();
    let untracked = match git::git_bounded(
        dir,
        &["ls-files", "--others", "--exclude-standard", "-z"],
        MAX_REVIEW_SECTION_BYTES,
    ) {
        Ok(output) => output,
        Err(error) => {
            let raw = error.to_string();
            return error_section("imports", error_status(&raw), raw);
        }
    };
    if untracked.stdout_overflow || untracked.stderr_overflow {
        return error_section(
            "imports",
            "overflow",
            "untracked path inventory/diagnostic overflow",
        );
    }
    if !untracked.status.success() {
        return output_section("imports", untracked);
    }
    let untracked_paths = untracked
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(<[u8]>::to_vec)
        .collect::<BTreeSet<_>>();
    let binary_paths = paths
        .body
        .lines()
        .filter(|line| line.contains(" binary=true"))
        .filter_map(|line| path_hex_field(line).and_then(|hex| decode_hex(hex).ok()))
        .collect::<BTreeSet<_>>();
    for line in paths
        .body
        .lines()
        .filter(|line| line.starts_with("status="))
    {
        let Some(path_hex) = path_hex_field(line) else {
            return error_section(
                "imports",
                "ambiguous",
                "changed-path record has no unambiguous hex path",
            );
        };
        let Ok(path_bytes) = decode_hex(path_hex) else {
            return error_section(
                "imports",
                "ambiguous",
                "changed-path record has malformed hex path provenance",
            );
        };
        if !seen.insert(path_bytes.clone()) {
            continue;
        }
        let status = line
            .strip_prefix("status=")
            .and_then(|rest| rest.split(' ').next())
            .unwrap_or_default();
        let old_name = line
            .split(" side=")
            .nth(1)
            .and_then(|rest| rest.split(' ').next())
            == Some("old");
        if old_name || (rev.is_some() && status.starts_with('D')) {
            // A deleted implementation file has no result-side imports to
            // inspect; its deletion is already represented in paths/diff.
            continue;
        }
        if binary_paths.contains(&path_bytes) {
            binary = true;
            continue;
        }
        let Ok(path) = std::str::from_utf8(&path_bytes) else {
            failed = Some("non-UTF-8 implementation path".to_owned());
            continue;
        };
        if !implementation_path(path) {
            continue;
        }
        let content = if let Some(rev) = rev
            && !untracked_paths.contains(&path_bytes)
        {
            let object = format!("{rev}:{path}");
            match git::git_bounded(dir, &["show", &object], MAX_REVIEW_SECTION_BYTES) {
                Ok(output)
                    if output.status.success()
                        && !output.stdout_overflow
                        && !output.stderr_overflow =>
                {
                    output.stdout
                }
                Ok(output) if output.stdout_overflow => {
                    failed = Some(format!("overflow: import context overflow for {path}"));
                    continue;
                }
                Ok(output) if output.stderr_overflow => {
                    failed = Some(format!(
                        "overflow: Git stderr exceeded the bounded diagnostic buffer for {path}"
                    ));
                    continue;
                }
                Ok(output) => {
                    let raw = String::from_utf8_lossy(&output.stderr).trim().to_owned();
                    let raw = if raw.is_empty() {
                        "git show failed without a diagnostic".to_owned()
                    } else {
                        raw
                    };
                    let missing = (status.starts_with('R') || status.starts_with('C'))
                        && (raw.to_ascii_lowercase().contains("does not exist")
                            || raw.to_ascii_lowercase().contains("bad object")
                            || raw.to_ascii_lowercase().contains("unknown revision"));
                    if missing {
                        // The old name of a rename is not present in the result.
                        continue;
                    }
                    failed = Some(if output.stderr_overflow {
                        format!(
                            "overflow: Git stderr exceeded the bounded diagnostic buffer for {path}"
                        )
                    } else {
                        raw
                    });
                    continue;
                }
                Err(error) => {
                    failed = Some(error.to_string());
                    continue;
                }
            }
        } else {
            let path = dir.join(path);
            match std::fs::File::open(&path) {
                Ok(file) => {
                    let mut bytes = Vec::new();
                    match file
                        .take(MAX_REVIEW_SECTION_BYTES as u64 + 1)
                        .read_to_end(&mut bytes)
                    {
                        Ok(_) if bytes.len() > MAX_REVIEW_SECTION_BYTES => {
                            failed = Some(format!(
                                "overflow: import context overflow for {}",
                                path.display()
                            ));
                            continue;
                        }
                        Ok(_) => bytes,
                        Err(error) => {
                            failed = Some(format!("denied-read {}: {error}", path.display()));
                            continue;
                        }
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => {
                    failed = Some(format!("denied-read {}: {error}", path.display()));
                    continue;
                }
            }
        };
        match import_context(&content, path) {
            Ok(Some(context)) => {
                found = true;
                body.push_str(&context);
            }
            Ok(None) => {}
            Err(error) => failed = Some(error),
        }
        if body.len() > MAX_REVIEW_SECTION_BYTES {
            return error_section(
                "imports",
                "overflow",
                "combined import context exceeds 256 KiB",
            );
        }
    }
    if let Some(error) = failed {
        return error_section(
            "imports",
            if error.starts_with("denied-read") {
                "denied_read"
            } else if error.starts_with("overflow") {
                "overflow"
            } else if error.contains("non-UTF-8") {
                "non_utf8"
            } else {
                error_status(&error)
            },
            error,
        );
    }
    if !found && binary {
        body.push_str("binary: binary implementation paths excluded from import context\n");
    } else if !found {
        body.push_str("empty: no import declarations in changed implementation files\n");
    } else if binary {
        body.push_str("binary: binary implementation paths excluded from import context\n");
    }
    ReviewSection {
        label: "imports".into(),
        status: if found {
            "ok".into()
        } else if binary {
            "binary".into()
        } else {
            "empty".into()
        },
        error: None,
        body,
    }
}

fn implementation_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [
        "rs", "py", "js", "ts", "tsx", "go", "java", "c", "h", "cpp", "hpp", "rb", "php", "cs",
        "swift", "kt", "scala",
    ]
    .iter()
    .any(|extension| lower.ends_with(&format!(".{extension}")))
}

fn import_context(bytes: &[u8], path: &str) -> std::result::Result<Option<String>, String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|error| format!("non-UTF-8 implementation file {path}: {error}"))?;
    let lines = text.lines().collect::<Vec<_>>();
    let mut output = String::new();
    for (index, line) in lines.iter().enumerate() {
        if !is_import_line(line) {
            continue;
        }
        let start = index.saturating_sub(2);
        let end = (index + 3).min(lines.len());
        output.push_str(&format!(
            "file={}\n",
            serde_json::to_string(path).unwrap_or_default()
        ));
        for (number, line) in lines[start..end].iter().enumerate() {
            output.push_str(&format!("{}:{}\n", start + number + 1, line));
        }
    }
    Ok((!output.is_empty()).then_some(output))
}

fn is_import_line(line: &str) -> bool {
    let line = line.trim_start();
    let first = line.split_whitespace().next().unwrap_or_default();
    [
        "import",
        "from",
        "use",
        "package",
        "using",
        "require",
        "require_relative",
        "extern",
        "include",
        "load",
    ]
    .contains(&first)
        || line.starts_with("#include")
        || line.starts_with("#import")
        || line.starts_with("import(")
        || (line.starts_with("pub") && line.split_whitespace().any(|word| word == "use"))
        || (line.starts_with("export ") && line.contains(" from "))
        || (line.starts_with("const ") && line.contains("require("))
}

fn diff_path(text: &str) -> String {
    let text = text.trim();
    let decoded = serde_json::from_str::<String>(text).unwrap_or_else(|_| text.to_owned());
    decoded.strip_prefix("b/").unwrap_or(&decoded).to_owned()
}

#[derive(Default)]
struct PreexistingLines {
    /// Whitespace-bearing added lines in the baseline diff, keyed by path and
    /// text. Counts preserve duplicate lines and allow later line shifts.
    whitespace: BTreeMap<String, BTreeMap<String, usize>>,
    untracked: BTreeSet<String>,
}

fn preexisting_lines(diff: Option<&str>, paths: &ReviewSection) -> PreexistingLines {
    let mut result = PreexistingLines::default();
    for line in paths
        .body
        .lines()
        .filter(|line| line.starts_with("status="))
    {
        let added = line
            .strip_prefix("status=")
            .and_then(|rest| rest.split(' ').next())
            == Some("A");
        if added
            && line.contains(" origin=user-baseline ")
            && let Some(path) = path_hex_field(line)
                .and_then(|hex| decode_hex(hex).ok())
                .and_then(|bytes| String::from_utf8(bytes).ok())
        {
            result.untracked.insert(path);
        }
    }
    if let Some(diff) = diff {
        let mut path = String::new();
        for line in diff.lines() {
            if let Some(rest) = line.strip_prefix("+++ ") {
                path = diff_path(rest);
                continue;
            }
            if let Some(rest) = line.strip_prefix('+') {
                let trailing = rest.ends_with(' ') || rest.ends_with('\t');
                let blank = !rest.is_empty() && rest.chars().all(|c| c == ' ' || c == '\t');
                if trailing || blank {
                    *result
                        .whitespace
                        .entry(path.clone())
                        .or_default()
                        .entry(rest.to_owned())
                        .or_default() += 1;
                }
            }
        }
    }
    result
}

fn consume_preexisting(lines: &mut PreexistingLines, path: &str, text: &str) -> bool {
    let Some(count) = lines
        .whitespace
        .get_mut(path)
        .and_then(|paths| paths.get_mut(text))
    else {
        return false;
    };
    if *count == 0 {
        return false;
    }
    *count -= 1;
    true
}

fn whitespace_section(
    diff: &ReviewSection,
    paths: &ReviewSection,
    baseline_diff: Option<&str>,
) -> ReviewSection {
    let binary = paths.body.lines().any(|line| line.contains(" binary=true"))
        || diff
            .body
            .lines()
            .any(|line| line.starts_with("Binary files ") || line.starts_with("GIT binary patch"));
    if blocking(&diff.status) {
        return error_section(
            "whitespace",
            &diff.status,
            diff.error.clone().unwrap_or_else(|| diff.status.clone()),
        );
    }
    if blocking(&paths.status) {
        return error_section(
            "whitespace",
            &paths.status,
            paths.error.clone().unwrap_or_else(|| paths.status.clone()),
        );
    }
    if diff.status == "empty" {
        return ReviewSection {
            label: "whitespace".into(),
            status: if binary {
                "binary".into()
            } else {
                "empty".into()
            },
            error: None,
            body: if binary {
                "binary: binary changed paths excluded from whitespace scan\n".into()
            } else {
                "empty: no added/changed text lines\n".into()
            },
        };
    }
    let mut added = 0usize;
    let mut violations = Vec::new();
    let mut path = String::new();
    let mut new_line = 0usize;
    let mut removed = BTreeSet::new();
    let mut preexisting = preexisting_lines(baseline_diff, paths);
    let mut excluded_preexisting = 0usize;
    let mut excluded_untracked = 0usize;
    for line in diff.body.lines() {
        if let Some(rest) = line.strip_prefix("+++ ") {
            path = diff_path(rest);
            continue;
        }
        if line.starts_with("@@") {
            new_line = line
                .split("+")
                .nth(1)
                .and_then(|rest| rest.split([',', ' ']).next())
                .and_then(|number| number.parse().ok())
                .unwrap_or(0);
            removed.clear();
            continue;
        }
        if line.starts_with("--- ") {
            continue;
        }
        if let Some(rest) = line.strip_prefix('-') {
            removed.insert(rest.to_owned());
            continue;
        }
        if let Some(rest) = line.strip_prefix('+') {
            added += 1;
            let trailing = rest.ends_with(' ') || rest.ends_with('\t');
            let blank = !rest.is_empty() && rest.chars().all(|c| c == ' ' || c == '\t');
            if trailing || blank {
                let untracked = preexisting.untracked.contains(&path);
                if consume_preexisting(&mut preexisting, &path, rest) {
                    excluded_preexisting += 1;
                    if untracked {
                        excluded_untracked += 1;
                    }
                    new_line += 1;
                    continue;
                }
                if !removed.contains(rest) {
                    violations.push(format!(
                        "{}:{}: added/changed whitespace (trailing={} blank={})",
                        path, new_line, trailing, blank
                    ));
                }
            }
            new_line += 1;
            continue;
        }
        if line.starts_with(' ') {
            new_line += 1;
        }
    }
    let mut body = format!("added_changed_lines={added}\n");
    if excluded_untracked > 0 {
        body.push_str(&format!(
            "preexisting_untracked_lines_excluded={excluded_untracked}\n"
        ));
    }
    let excluded_tracked = excluded_preexisting - excluded_untracked;
    if excluded_tracked > 0 {
        body.push_str(&format!(
            "preexisting_tracked_lines_excluded={excluded_tracked}\n"
        ));
    }
    if violations.is_empty() {
        body.push_str("whitespace=clean; binary and pre-existing lines excluded\n");
    } else {
        body.push_str(&violations.join("\n"));
        body.push('\n');
    }
    if binary {
        body.push_str("binary: binary changed paths excluded from whitespace scan\n");
    }
    ReviewSection {
        label: "whitespace".into(),
        status: if added == 0 && binary {
            "binary".into()
        } else if added == 0 {
            "empty".into()
        } else {
            "ok".into()
        },
        error: None,
        body,
    }
}

fn inventory_section(
    dir: &Path,
    base: &str,
    baseline: &BTreeSet<Vec<u8>>,
    spec: &TaskContract,
    initial: bool,
) -> ReviewSection {
    let status = git::git_bounded(
        dir,
        &[
            "status",
            "--porcelain=v1",
            "-z",
            "--ignored=matching",
            "--untracked-files=all",
        ],
        MAX_REVIEW_SECTION_BYTES,
    );
    let ignored = git::git_bounded(
        dir,
        &[
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "-z",
        ],
        MAX_REVIEW_SECTION_BYTES,
    );
    let (status, ignored) = match (status, ignored) {
        (Ok(status), Ok(ignored)) => (status, ignored),
        (Err(error), _) | (_, Err(error)) => {
            let raw = error.to_string();
            return error_section("inventory", error_status(&raw), raw);
        }
    };
    if status.stdout_overflow
        || ignored.stdout_overflow
        || status.stderr_overflow
        || ignored.stderr_overflow
    {
        return error_section(
            "inventory",
            "overflow",
            "inventory/diagnostic exceeds its bound",
        );
    }
    if !status.status.success() || !ignored.status.success() {
        let raw = if !status.status.success() {
            String::from_utf8_lossy(&status.stderr)
        } else {
            String::from_utf8_lossy(&ignored.stderr)
        };
        return error_section("inventory", error_status(&raw), raw.trim());
    }
    let mut body = String::new();
    let mut non_utf8 = false;
    let mut seen = BTreeSet::new();
    let records = status
        .stdout
        .split(|b| *b == 0)
        .filter(|r| !r.is_empty())
        .collect::<Vec<_>>();
    let mut index = 0;
    while index < records.len() {
        let record = records[index];
        index += 1;
        if record.len() < 4 || record[2] != b' ' {
            return error_section(
                "inventory",
                "ambiguous",
                "malformed NUL-delimited git status record",
            );
        }
        let xy = match std::str::from_utf8(&record[..2]) {
            Ok(xy) => xy.to_owned(),
            Err(_) => {
                return error_section("inventory", "non_utf8", "non-UTF-8 status code");
            }
        };
        let mut paths = vec![record[3..].to_vec()];
        if xy.contains('R') || xy.contains('C') {
            if index >= records.len() {
                return error_section(
                    "inventory",
                    "ambiguous",
                    "rename/copy status record is missing its old path",
                );
            }
            paths.push(records[index].to_vec());
            index += 1;
        }
        for path in paths {
            non_utf8 |= std::str::from_utf8(&path).is_err();
            if !seen.insert(path.clone()) {
                continue;
            }
            let mut effective_baseline = baseline.clone();
            if initial {
                effective_baseline.insert(path.clone());
            }
            let origin = classify_path(&path, &xy, &effective_baseline, spec, dir, base);
            body.push_str(&format!(
                "status={} path={} path_hex={} origin={} ignored={} baseline={}\n",
                xy,
                display_path(&path),
                hex(&path),
                origin,
                xy.contains('!'),
                effective_baseline.contains(&path)
            ));
        }
    }
    for path in ignored.stdout.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        if !seen.insert(path.to_vec()) {
            continue;
        }
        non_utf8 |= std::str::from_utf8(path).is_err();
        let mut effective_baseline = baseline.clone();
        if initial {
            effective_baseline.insert(path.to_vec());
        }
        let origin = classify_path(path, "!!", &effective_baseline, spec, dir, base);
        body.push_str(&format!(
            "status=!! path={} path_hex={} origin={} ignored=true baseline={}\n",
            display_path(path),
            hex(path),
            origin,
            effective_baseline.contains(path)
        ));
    }
    if body.is_empty() {
        body.push_str("empty: no untracked, ignored, or uncommitted paths\n");
    }
    ReviewSection {
        label: "inventory".into(),
        status: if non_utf8 {
            "non_utf8".into()
        } else if body.starts_with("empty:") {
            "empty".into()
        } else {
            "ok".into()
        },
        error: non_utf8.then(|| "non-UTF-8 inventory path; hex provenance is retained".into()),
        body,
    }
}

fn provenance_section(
    dir: &Path,
    base: &str,
    result: Option<&str>,
    phase: &str,
    reviewer_turn: Option<&str>,
    bundle_id: Option<&str>,
    allow_resumed_head: bool,
) -> ReviewSection {
    let mut body = format!(
        "phase={phase}\nbase={base}\nresult={}\nreviewer_turn={}\nbundle={}\n",
        result.unwrap_or("absent"),
        reviewer_turn.unwrap_or("absent"),
        bundle_id.unwrap_or("absent")
    );
    let mut status = "ok";
    let mut error = None;
    match verify_commit(dir, base) {
        Ok(()) => body.push_str("base_verified=true\n"),
        Err(raw) => {
            status = "stale";
            error = Some(format!("base provenance: {raw}"));
            body.push_str(&format!("base_verified=false error={raw}\n"));
        }
    }
    if let Some(result) = result {
        match verify_commit(dir, result) {
            Ok(()) => body.push_str("result_verified=true\n"),
            Err(raw) => {
                status = "stale";
                error = Some(format!("result provenance: {raw}"));
                body.push_str(&format!("result_verified=false error={raw}\n"));
            }
        }
    }
    match git::head(dir) {
        Ok(head) => body.push_str(&format!("head={head}\n")),
        Err(raw) => {
            status = "error";
            error = Some(raw.to_string());
        }
    }
    if phase == "baseline" && !allow_resumed_head {
        match git::head(dir) {
            Ok(head) if head == base => body.push_str("initial_head_matches_base=true\n"),
            _ => {
                status = "stale";
                error = Some("initial HEAD does not match the recorded base".into());
            }
        }
    }
    if phase == "post_commit" {
        let head_matches = git::head(dir).is_ok_and(|head| Some(head.as_str()) == result);
        let tree_matches = result.is_some_and(|result| worktree_matches_result(dir, result));
        if head_matches || tree_matches {
            body.push_str("post_commit_tree_matches_result=true\n");
        } else {
            status = "stale";
            error = Some("post-commit tree does not match task.result".into());
        }
    }
    if phase == "remaining" {
        if result.is_some_and(|result| worktree_matches_result(dir, result)) {
            body.push_str("reviewer_tree_matches_result=true\n");
        } else {
            status = "stale";
            error = Some("reviewer worktree has tracked edits different from task.result".into());
            body.push_str("reviewer_tree_matches_result=false\n");
        }
    }
    let error = error.map(bound_error);
    if body.len() > MAX_REVIEW_SECTION_BYTES {
        return error_section(
            "provenance",
            "overflow",
            "provenance diagnostic exceeds 256 KiB",
        );
    }
    ReviewSection {
        label: "provenance".into(),
        status: status.into(),
        error,
        body,
    }
}

/// Compare the current checkout with a committed result without mistaking
/// new, not-yet-indexed files for tracked deletions. Untracked files are
/// evidence of pending work; if the result already contains one, its blob must
/// still match. This is needed for manual snapshots, whose scratch index does
/// not update the user's real index.
fn worktree_matches_result(dir: &Path, result: &str) -> bool {
    let untracked = match git::git_bounded(
        dir,
        &["ls-files", "--others", "--exclude-standard", "-z"],
        MAX_REVIEW_SECTION_BYTES,
    ) {
        Ok(output)
            if output.status.success() && !output.stdout_overflow && !output.stderr_overflow =>
        {
            output.stdout
        }
        _ => return false,
    };
    let untracked = untracked
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
        .map(<[u8]>::to_vec)
        .collect::<BTreeSet<_>>();
    let changed = match git::git_bounded(
        dir,
        &["diff", "--name-only", "-z", result, "--"],
        MAX_REVIEW_SECTION_BYTES,
    ) {
        Ok(output)
            if output.status.success() && !output.stdout_overflow && !output.stderr_overflow =>
        {
            output.stdout
        }
        _ => return false,
    };
    for path in changed
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
    {
        if !untracked.contains(path) {
            return false;
        }
    }
    for path in &untracked {
        let Ok(path) = std::str::from_utf8(path) else {
            return false;
        };
        let object = format!("{result}:{path}");
        let expected = match git::git_bounded(dir, &["rev-parse", "--verify", &object], 1024) {
            Ok(output)
                if output.status.success()
                    && !output.stdout_overflow
                    && !output.stderr_overflow =>
            {
                output.stdout
            }
            _ => continue, // a new pending path is not a stale tracked edit
        };
        let actual = match git::git_bounded(dir, &["hash-object", "--", path], 1024) {
            Ok(output)
                if output.status.success()
                    && !output.stdout_overflow
                    && !output.stderr_overflow =>
            {
                output.stdout
            }
            _ => return false,
        };
        if String::from_utf8_lossy(&actual).trim() != String::from_utf8_lossy(&expected).trim() {
            return false;
        }
    }
    true
}

fn verify_commit(dir: &Path, rev: &str) -> Result<()> {
    let output = git::git_bounded(
        dir,
        &["rev-parse", "--verify", &format!("{rev}^{{commit}}")],
        1024,
    )?;
    require(
        output.status.success() && !output.stdout_overflow && !output.stderr_overflow,
        "commit does not resolve within the bounded diagnostic buffer",
    )?;
    let actual = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    require(actual == rev, "ambiguous or non-exact commit id")?;
    Ok(())
}

fn read_baseline_evidence(core: &Core, task: &Task) -> Result<BaselineEvidence> {
    let rows = core.store.task_review_capture_for_phase(
        &task.id,
        task.input_generation,
        task.round,
        "baseline",
        None,
    )?;
    require(
        rows.len() == 1,
        "review evidence: baseline inventory is missing or ambiguous",
    )?;
    let inventory = core
        .store
        .task_review_section_text(&rows[0].id, "inventory", None)?;
    let diff = core
        .store
        .task_review_section_text(&rows[0].id, "diff", None)?;
    let mut paths = BTreeSet::new();
    for line in inventory.lines().filter(|line| line.starts_with("status=")) {
        let value = path_hex_field(line).ok_or_else(|| {
            Error::Invalid("review evidence: baseline inventory path is ambiguous".into())
        })?;
        let path = decode_hex(value).map_err(|error| {
            Error::Invalid(format!(
                "review evidence: baseline inventory path is malformed: {error}"
            ))
        })?;
        paths.insert(path);
    }
    Ok(BaselineEvidence { paths, diff })
}

fn decode_hex(text: &str) -> std::result::Result<Vec<u8>, String> {
    if text.is_empty() {
        return Err("empty hex path".into());
    }
    if !text.len().is_multiple_of(2) {
        return Err("odd hex path".into());
    }
    (0..text.len())
        .step_by(2)
        .map(|index| {
            u8::from_str_radix(&text[index..index + 2], 16).map_err(|error| error.to_string())
        })
        .collect()
}

fn register_bundle(
    core: &Core,
    bundle_id: &str,
    reviewer_turn: &str,
    inputs: &mut TurnInputs,
) -> Result<String> {
    let bundle = core
        .store
        .task_review_bundle_for_turn(reviewer_turn)?
        .ok_or_else(|| Error::Invalid("review evidence: remaining bundle is missing".into()))?;
    require(
        bundle.id == bundle_id,
        "review evidence: reviewer turn bundle mismatch",
    )?;
    let mut prompt = format!(
        "Runtime-owned task-review hygiene bundle={} task={} generation={} round={} base={} result={} reviewer_turn={}. Read the exact turn inputs below; agent_evidence and task.feedback are not authoritative.\n",
        bundle.id,
        bundle.task_id,
        bundle.input_generation,
        bundle.round,
        bundle.base,
        bundle.result,
        bundle.reviewer_turn
    );
    for row in bundle.captures.iter().chain(bundle.sections.iter()) {
        let body = review_row_text(core, row, reviewer_turn)?;
        let label = format!("task review hygiene {} {} {}", row.phase, row.label, row.id);
        // Every bundle section is a required review input: `review` is
        // refused until each page has been read, so a verdict can never be
        // based on an unread diff, context, imports, whitespace or inventory.
        let (rendered, input) = inputs.runtime_reference(&label, &body, ReadFor::Review);
        require(!input.is_empty(), "review evidence: missing exact input id")?;
        core.store
            .record_task_review_input(reviewer_turn, &bundle.id, &input, &row.id, &label)?;
        prompt.push_str(&rendered);
        prompt.push('\n');
    }
    prompt.push_str("H001–H004 require citations to this runtime bundle or its exact review-input IDs; stale, missing, unreadable, or blocked evidence must be reported blocked, and binary-only evidence must be explicitly identified rather than silently ok.\n");
    Ok(prompt)
}

fn review_row_text(core: &Core, row: &ReviewRow, reviewer_turn: &str) -> Result<String> {
    if row.kind == "capture" {
        let stored = core.store.task_review_capture(&row.id)?.ok_or_else(|| {
            Error::Invalid("review evidence: capture manifest disappeared".into())
        })?;
        require(
            stored.content_id == row.content_id && stored.sha256 == row.sha256,
            "review evidence: capture manifest changed",
        )?;
    }
    if row.reviewer_turn.as_deref() != Some(reviewer_turn) {
        let bound = core.store.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM task_review_evidence_bundles b
               JOIN task_review_evidence p ON p.id=b.capture_id
              WHERE b.reviewer_turn=?1 AND (b.capture_id=?2 OR p.id=?2))",
            rusqlite::params![reviewer_turn, row.parent_id.as_deref().unwrap_or(&row.id)],
            |r| r.get::<_, bool>(0),
        )?;
        require(
            bound,
            "review evidence: row is not bound to this reviewer turn",
        )?;
    }
    let text = core.store.content.read(&crate::lean::content::Reference {
        id: row.content_id.clone(),
        bytes: row.content_bytes,
    })?;
    require(
        text.len() as u64 == row.bytes,
        "review evidence: content size changed",
    )?;
    require(
        crate::hash(text.as_bytes()) == row.sha256,
        "review evidence: content checksum changed",
    )?;
    Ok(text)
}

#[cfg(test)]
mod tests;
