//! What a finished review leaves on its task. The reviewer worked without
//! locks, so the task and the reviewed files are checked again first.
use super::*;
use crate::lean::turn_result::TurnResult;
use serde_json::Value;

pub(super) const DISCARDED: &str =
    "manual recovery review discarded: the task no longer belongs to it";

/// What a review was started on.
pub(super) struct Subject {
    pub(super) generation: i64,
    pub(super) round: u32,
    pub(super) base: String,
    pub(super) snapshot: String,
    /// Restored after a restart, which requeues the task of a settled turn.
    pub(super) restored: bool,
}

impl Subject {
    pub(super) fn new(task: &Task, base: String, snapshot: String) -> Self {
        Self {
            generation: task.input_generation,
            round: task.round,
            base,
            snapshot,
            restored: false,
        }
    }

    /// Keeps the reviewed snapshot on the task, for a review that a restart
    /// restores to tell whether the task's result is still that snapshot.
    pub(super) fn record(&self, task: &mut Task) {
        let feedback = task
            .feedback
            .get_or_insert_with(|| json!({"round": self.round}));
        feedback["manual_review"] = json!({"round": self.round, "result": self.snapshot});
    }

    /// The task's row while it is still this review's: the same generation,
    /// round and result, in a status the review or startup recovery leaves.
    pub(super) fn owned(&self, core: &Core, task: &str) -> Result<Option<Task>> {
        Ok(core.store.task_by_id(task)?.filter(|task| {
            let left = match task.status.as_str() {
                status::REVIEWING | status::FAILED => true,
                status::QUEUED => self.restored,
                _ => false,
            };
            left && task.input_generation == self.generation
                && task.round == self.round
                && task.result.as_deref() == Some(&self.snapshot)
        }))
    }
}

/// What the reviewer's turn left.
pub(super) enum Answer {
    Verdict(Box<Verdict>),
    /// What the reviewer asked, and its checkpoint.
    Question(String, String),
    Failed,
}

impl Answer {
    pub(super) fn decode(answer: Option<&str>) -> Result<Self> {
        let Some(answer) = answer else {
            return Ok(Self::Failed);
        };
        match serde_json::from_str::<TurnResult>(answer)? {
            TurnResult::Review { verdict, .. } => Ok(Self::Verdict(Box::new(verdict))),
            TurnResult::NeedsInput {
                request,
                checkpoint,
            } => Ok(Self::Question(request, checkpoint)),
            _ => Err(Error::Invalid(
                "manual snapshot requires an independent review".into(),
            )),
        }
    }
}

pub(super) enum Stored {
    /// The task waits for the user: consent, findings or a new review.
    Concluded,
    /// The task was updated for a reviewer that gave no verdict, and why.
    NoVerdict(&'static str),
    /// Other work owns the task; its row was left untouched.
    Discarded,
}

/// Stores the outcome if the task is still the review's own. The caller holds
/// the conversation's source lock and the project's primary-tree lock.
pub(super) fn store(
    core: &Arc<Core>,
    work: &mut RecoveryWork,
    subject: &Subject,
    answer: Answer,
) -> Result<Stored> {
    // A task that moved on may no longer have the commits to compare.
    if subject.owned(core, &work.task.id)?.is_none() {
        return discard(core, work);
    }
    let fixed = git::changed_files(&work.project, &subject.base, &subject.snapshot)?;
    let unchanged = keeps_content(&work.project, &subject.snapshot, &fixed)?;
    let _graph = core.locks.graph();
    let _integration = core.locks.integration();
    let owned = subject.owned(core, &work.task.id)?;
    let Some(task) = owned.filter(|_| !core.fenced()) else {
        return discard(core, work);
    };
    work.task = task;
    ensure_current(core, work)?;
    if !unchanged {
        return changed(core, work, &subject.snapshot);
    }
    match answer {
        Answer::Verdict(verdict) => conclude(core, work, subject, *verdict, &fixed),
        Answer::Question(request, checkpoint) => ask(core, work, &request, checkpoint),
        Answer::Failed => fail(core, work),
    }
}

fn discard(core: &Core, work: &RecoveryWork) -> Result<Stored> {
    // A forced stop takes the task from the review, which the next start resumes.
    if core.fenced() {
        return Ok(Stored::Discarded);
    }
    let status = core
        .store
        .task_by_id(&work.task.id)?
        .map(|task| task.status);
    let payload = json!({ "actor": work.actor, "task": work.task.id,
        "action": tasks::action::REVIEW_MANUAL_SNAPSHOT, "status": status,
        "detail": DISCARDED });
    events::append(core, work, &payload)?;
    Ok(Stored::Discarded)
}

fn changed(core: &Core, work: &mut RecoveryWork, snapshot: &str) -> Result<Stored> {
    work.task.status = status::NEEDS_USER.into();
    work.task.verdict = None;
    note(&mut work.task, CHANGED_AFTER_REVIEW);
    persist_manual(core, work, CHANGED_AFTER_REVIEW, snapshot, None)?;
    work.notice = Some(CHANGED_AFTER_REVIEW.into());
    Ok(Stored::Concluded)
}

fn conclude(
    core: &Arc<Core>,
    work: &mut RecoveryWork,
    subject: &Subject,
    mut verdict: Verdict,
    fixed: &[String],
) -> Result<Stored> {
    let selected_risks = core.pin_review_risks(&work.task, &work.spec)?;
    let obligations = tasks::review_obligations(&work.spec, &selected_risks);
    tasks::settle(&mut verdict, &obligations);
    let review = ManualReview {
        stat: git::diff_stat(&work.project, &subject.base, &subject.snapshot)?,
        snapshot: subject.snapshot.clone(),
        verdict,
        selected_risks,
    };
    update_review_state(work, &review)?;
    work.task.feedback = Some(feedback(&review, &work.spec, fixed, work.task.round));
    if review.verdict.approved {
        finish::approve(core, work, &review, fixed)?;
    } else {
        finish::reject(core, work, &review, fixed)?;
    }
    Ok(Stored::Concluded)
}

fn ask(core: &Core, work: &mut RecoveryWork, request: &str, checkpoint: String) -> Result<Stored> {
    work.task.report = Some(checkpoint);
    core.wait_for_question(&work.req.conversation, &mut work.task, request, true)?;
    Ok(Stored::NoVerdict(
        "manual snapshot awaits orchestrator answer",
    ))
}

fn fail(core: &Core, work: &mut RecoveryWork) -> Result<Stored> {
    let reviewer = format!("reviewer:{}", work.task.id);
    core.stop_task(
        &work.req.conversation,
        &mut work.task,
        &reviewer,
        &work.cancel,
    )?;
    Ok(Stored::NoVerdict(
        "manual snapshot reviewer failed; inspect its raw turn error",
    ))
}

/// A settled verdict on a snapshot.
pub(super) struct ManualReview {
    pub(super) snapshot: String,
    pub(super) stat: String,
    pub(super) verdict: Verdict,
    pub(super) selected_risks: Vec<(String, String)>,
}

pub(super) fn await_consent(
    core: &Core,
    work: &mut RecoveryWork,
    review: &ManualReview,
    fixed: &[String],
) -> Result<()> {
    work.spec.validate_change_paths(fixed)?;
    work.task.result = Some(review.snapshot.clone());
    work.task.status = status::NEEDS_USER.into();
    let notice = format!(
        "manual fix review approved snapshot {}; choose files to integrate",
        review.snapshot
    );
    note(&mut work.task, notice.clone());
    persist_manual(core, work, &notice, &review.snapshot, None)?;
    work.notice = Some(notice);
    Ok(())
}

/// Saves the concluded task; the caller holds the graph and integration locks.
pub(super) fn persist_manual(
    core: &Core,
    work: &RecoveryWork,
    notice: &str,
    snapshot: &str,
    findings: Option<&str>,
) -> Result<()> {
    core.publish_task(&work.req.conversation, &work.task, findings)?;
    manual_event(core, work, notice, snapshot, findings)
}

fn manual_event(
    core: &Core,
    work: &RecoveryWork,
    notice: &str,
    snapshot: &str,
    findings: Option<&str>,
) -> Result<()> {
    let mut payload = json!({ "actor": work.actor, "task": work.task.id,
        "action": tasks::action::REVIEW_MANUAL_SNAPSHOT, "status": work.task.status,
        "detail": tasks::bound(notice, tasks::DETAIL_LIMIT) });
    if findings.is_some() {
        payload["findings"] = json!(work.task.verdict.as_ref().map(|v| &v["findings"]));
    } else {
        payload["result"] = json!(snapshot);
    }
    events::append(core, work, &payload)
}

fn update_review_state(work: &mut RecoveryWork, review: &ManualReview) -> Result<()> {
    let mut value = serde_json::to_value(&review.verdict)?;
    if let Some(object) = value.as_object_mut() {
        object.insert("round".into(), json!(work.task.round));
        object.insert("result".into(), json!(review.snapshot));
    }
    work.task.verdict = Some(value);
    Ok(())
}

fn feedback(review: &ManualReview, spec: &TaskContract, fixed: &[String], round: u32) -> Value {
    let (effect, effect_cut) = tasks::effect(&review.stat, fixed);
    let obligations = tasks::review_obligations(spec, &review.selected_risks);
    json!({ "round": round, "effect": effect, "effect_cut": effect_cut,
        "coverage": tasks::coverage(&review.verdict, &obligations),
        "manual_snapshot": { "result": review.snapshot, "round": round } })
}
