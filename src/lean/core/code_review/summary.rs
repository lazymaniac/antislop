//! The summary part of a review of a change: one agent writes it once the other
//! parts were tried. It reaches the conversation as an event and never as a
//! message, which the orchestrator would take for a request.

use super::job::{Job, independent_turn};
use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::code_review::brief::{Summarised, summary_prompt};
use crate::lean::code_review::{PartFile, SUMMARY_ROLE, Skipped};
use crate::lean::store::{CodeReview, PartDone, ReviewFinding, ReviewPart};
use crate::lean::turn_result::TurnResult;
use crate::lean::*;
use std::collections::BTreeMap;

const CHECKOUT: &str = "summary";
/// Every row: SQLite takes no larger limit.
const EVERY: usize = i64::MAX as usize;

/// What the agent is told of a review besides the review itself.
struct Found<'a> {
    files: Vec<PartFile>,
    findings: Vec<ReviewFinding>,
    files_left: BTreeMap<&'a str, u64>,
    skipped: Vec<Skipped>,
}

pub(super) fn run(job: &Job, part: &ReviewPart) -> Result<PartDone> {
    let answer = ask(job, part)?;
    let reason = job.record_turn(part.position, SUMMARY_ROLE)?;
    let answer = answer.ok_or(Error::Invalid(reason))?;
    Ok(PartDone {
        text: Some(TurnResult::decode(&answer).text()),
        ..PartDone::default()
    })
}

/// Puts the written summary, or why there is none, into the conversation.
pub(super) fn publish(
    job: &Job,
    written: &std::result::Result<Option<String>, String>,
) -> Result<()> {
    let mut payload = json!({"review": job.review.id, "scope": job.review.scope});
    match written {
        Ok(report) => payload["report"] = json!(report),
        Err(reason) => payload["error"] = json!(reason),
    }
    let store = &job.slot.core.store;
    let conversation = &job.slot.conversation;
    store.append_event(conversation, None, None, "code_review_summary", &payload)?;
    Ok(())
}

/// Runs the agent in the checkout of the reviewed commit; `None` when its turn
/// failed.
fn ask(job: &Job, part: &ReviewPart) -> Result<Option<String>> {
    let core = &job.slot.core;
    // As it is now, with what the other parts found.
    let review = core.stored_code_review(&job.slot.conversation)?;
    let found = found(core, &review)?;
    let cwd = job.at_project_prefix(&job.snapshot_checkout(CHECKOUT)?)?;
    let dir = cwd.to_string_lossy().into_owned();
    let missing = || Error::Invalid("the summary part names no reviewer".into());
    let reviewer = part.reviewer.clone().ok_or_else(missing)?;
    let conversation = &job.slot.conversation;
    let prompt = |inputs: &mut TurnInputs| told(&review, &found, &dir, inputs);
    job.slot.run_role_turn(
        SUMMARY_ROLE,
        |_| {
            independent_turn(
                core,
                conversation,
                SUMMARY_ROLE.into(),
                cwd.clone(),
                reviewer.clone(),
            )
        },
        |_, inputs| Ok(prompt(inputs)),
        || Ok(false),
    )
}

fn found<'a>(core: &Core, review: &'a CodeReview) -> Result<Found<'a>> {
    let store = &core.store;
    let mut findings = store.code_review_findings(&review.id, (0, 0), EVERY)?;
    findings.sort_by_key(|finding| finding.number);
    Ok(Found {
        files: review.files_in_full().cloned().collect(),
        findings,
        files_left: core.review_files_left(review)?,
        skipped: store.code_review_skipped(&review.id, "", EVERY)?,
    })
}

fn told(review: &CodeReview, found: &Found<'_>, dir: &str, inputs: &mut TurnInputs) -> String {
    let summarised = Summarised {
        dir,
        base: review.base.as_deref(),
        commit: &review.snapshot,
        files: &found.files,
        findings: &found.findings,
        checks: &review.inventory,
        results: &review.results,
        files_left: &found.files_left,
        skipped: &found.skipped,
    };
    summary_prompt(&summarised, inputs)
}
