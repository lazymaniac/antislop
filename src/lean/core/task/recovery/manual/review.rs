//! A manual snapshot review in this process. The locks cover the preparation
//! and the storing of the outcome, never the reviewer's turn: that turn can be
//! parked on a provider limit for days.
use super::outcome::{Answer, Stored, Subject};
use super::*;
use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::core::worktree::paths;
use crate::lean::prompt_context::SessionContext;
use crate::lean::prompts;

pub(in super::super) fn apply(
    core: &Arc<Core>,
    work: &mut RecoveryWork,
    operation: &OperationLease<'_>,
    held: scope::Held<'_>,
) -> Result<()> {
    let prepared = match prepare(core, work) {
        Ok(prepared) => prepared,
        Err(error) => {
            if !core.fenced() && work.cancel.load(Ordering::SeqCst) {
                stop_cancelled(core, work, &error)?;
            }
            return Err(error);
        }
    };
    operation.claim_review(&work.task.id);
    drop(held);
    let outcome = review(core, work, &prepared);
    if let Err(error) = &outcome
        && !core.fenced()
        && work.cancel.load(Ordering::SeqCst)
    {
        stop_owned(core, work, &prepared.subject, error)?;
    }
    outcome
}

struct Prepared {
    subject: Subject,
    reviewdir: PathBuf,
    /// What an interrupted review must still find unchanged to be continued.
    binding: String,
    continuation: ReviewContinuation,
}

/// Takes the snapshot, marks the task `reviewing` and prepares its checkout.
fn prepare(core: &Core, work: &mut RecoveryWork) -> Result<Prepared> {
    let snapshot = git::snapshot(&work.project, git::CommitPurpose::ConflictSnapshot)?;
    let base = work
        .task
        .base
        .clone()
        .unwrap_or_else(|| git::head(&work.project).unwrap_or_default());
    let binding = crate::hash(&serde_json::to_vec(&(
        git::tree_identity(&work.project, &snapshot)?,
        &base,
        &work.task.spec,
    ))?);
    let unchanged = work
        .interrupted
        .as_ref()
        .is_some_and(|claim| claim.binding.as_deref() == Some(binding.as_str()));
    if !unchanged {
        work.task.round += 1;
    }
    work.task.verdict = None;
    work.task.base = Some(base.clone());
    work.task.result = Some(snapshot.clone());
    let subject = Subject::new(&work.task, base, snapshot);
    subject.record(&mut work.task);
    core.store
        .mark_review_mail(&work.req.conversation, &work.task)?;
    {
        let _graph = core.locks.graph();
        let _integration = core.locks.integration();
        ensure_current(core, work)?;
        core.set_status(&work.req.conversation, &mut work.task, status::REVIEWING)?;
    }
    let reviewdir = checkout(core, work, &subject)?;
    let continuation = continuation(core, work, unchanged)?;
    Ok(Prepared {
        subject,
        reviewdir,
        binding,
        continuation,
    })
}

fn continuation(core: &Core, work: &RecoveryWork, unchanged: bool) -> Result<ReviewContinuation> {
    let Some(claim) = &work.interrupted else {
        return Ok(ReviewContinuation::Run(None));
    };
    core.review_continuation(
        claim,
        &format!("reviewer:{}", work.task.id),
        (!unchanged).then_some("the project files or task contract changed"),
    )
}

/// Runs the reviewer without locks, then stores its outcome under them.
fn review(core: &Arc<Core>, work: &mut RecoveryWork, prepared: &Prepared) -> Result<()> {
    let subject = &prepared.subject;
    let (answer, recorded) = match &prepared.continuation {
        ReviewContinuation::Decided { origin, outcome } => {
            let verdict = Box::new(outcome.verdict.clone());
            (Answer::Verdict(verdict), Some(origin))
        }
        ReviewContinuation::Run(_) => {
            let answer = run_reviewer(core, work, prepared)?;
            (Answer::decode(answer.as_deref())?, None)
        }
    };
    require(
        !work.cancel.load(Ordering::SeqCst),
        "manual recovery cancelled",
    )?;
    let source = core.locks.source(&work.req.conversation);
    let primary = core.locks.primary(&work.project)?;
    let _held = scope::both(&source, &primary, &work.cancel)?;
    match outcome::store(core, work, subject, answer)? {
        Stored::Concluded => match recorded {
            Some(origin) if !core.fenced() => core.store.complete_committed_turn(origin, true),
            _ => Ok(()),
        },
        Stored::NoVerdict(reason) => Err(Error::Invalid(reason.into())),
        Stored::Discarded => Err(Error::Invalid(outcome::DISCARDED.into())),
    }
}

/// Marks a cancelled review's task `cancelled`, unless other work owns it now.
fn stop_owned(core: &Core, work: &RecoveryWork, subject: &Subject, error: &Error) -> Result<()> {
    let source = core.locks.source(&work.req.conversation);
    let _source = source.lock().expect("conversation source scope");
    let _graph = core.locks.graph();
    if subject.owned(core, &work.task.id)?.is_some() {
        stop_cancelled(core, work, error)?;
    }
    Ok(())
}

fn run_reviewer(core: &Core, work: &RecoveryWork, prepared: &Prepared) -> Result<Option<String>> {
    let inputs = ReviewInputs::of(core, work, &prepared.subject, &prepared.reviewdir)?;
    let setup = turn_setup(work, prepared);
    core.turn_as(
        TurnCaller::ManualReview,
        setup,
        &work.cancel,
        |session, turn| Ok(inputs.prompt(work, session, turn)),
    )
}

/// What the reviewer's prompt is built from.
struct ReviewInputs {
    project: String,
    changes: String,
    upstream: String,
    comments: String,
    selected_risks: Vec<(String, String)>,
}

impl ReviewInputs {
    fn of(core: &Core, work: &RecoveryWork, subject: &Subject, reviewdir: &Path) -> Result<Self> {
        // Pin (or reuse) this generation's selection before the reviewer
        // launches, from the active project Config on first registration.
        let selected_risks = core.pin_review_risks(&work.task, &work.spec)?;
        let stat = git::diff_stat(&work.project, &subject.base, &subject.snapshot)?;
        // The manual snapshot review answers the user's check comments too, the
        // same untrusted inputs block as the normal task review path.
        let comments =
            core.check_comments(&work.req.conversation, &work.task.plan_id, &work.spec.id);
        let changes = tasks::changes_text(&subject.base, &subject.snapshot, &stat);
        Ok(Self {
            project: reviewdir.to_string_lossy().into_owned(),
            changes: core.with_change_size(&work.project, &work.task, &work.spec, changes),
            upstream: upstream(core, work, subject)?,
            comments,
            selected_risks,
        })
    }

    fn prompt(
        &self,
        work: &RecoveryWork,
        session: SessionContext,
        inputs: &mut TurnInputs,
    ) -> String {
        tasks::reviewer_result_prompt(
            &self.project,
            &work.spec,
            tasks::ReviewReport::Text(work.task.report.as_deref().unwrap_or("")),
            Some(&self.changes),
            session.introduce(),
            &self.upstream,
            &[],
            &self.comments,
            inputs,
            &self.selected_risks,
        )
    }
}

fn turn_setup<'a>(work: &'a RecoveryWork, prepared: &Prepared) -> TurnSetup<'a> {
    let origin = match &prepared.continuation {
        ReviewContinuation::Run(Some(recovery)) => Some(recovery.origin.clone()),
        _ => None,
    };
    let mut setup = reviewer_setup::build(
        &work.req.conversation,
        &work.task,
        format!("reviewer:{}", work.task.id),
        work.config
            .resolve_chain(work.spec.kind, RoleKind::Reviewer),
        &prepared.reviewdir,
        vec![],
        origin,
    );
    setup.assignment = Some(store::WorkflowAssignment {
        binding: Some(prepared.binding.clone()),
        ..store::WorkflowAssignment::for_task("manual_review", &work.task.id)
    });
    setup
}

fn upstream(core: &Core, work: &RecoveryWork, subject: &Subject) -> Result<String> {
    let upstream = core.upstream(&work.task.plan_id, &work.spec)?;
    let context = format!(
        prompts::template!(MANUAL_SNAPSHOT_REVIEW_CONTEXT),
        base = subject.base,
        snapshot = subject.snapshot
    );
    Ok(if upstream.is_empty() {
        context
    } else {
        format!("{upstream}\n{context}")
    })
}

/// The task's checkout with the snapshot's changes, for the reviewer to read.
fn checkout(core: &Core, work: &RecoveryWork, subject: &Subject) -> Result<PathBuf> {
    let reviewdir = paths::worktree_path(&core.state, &work.task)?;
    attach(work, &reviewdir, &subject.snapshot)?;
    let changed = git::changed_files(&work.project, &subject.base, &subject.snapshot)?;
    if !changed.is_empty() {
        apply_snapshot(&reviewdir, subject, &changed)?;
    }
    Ok(reviewdir)
}

fn attach(work: &RecoveryWork, reviewdir: &Path, snapshot: &str) -> Result<()> {
    let branch = paths::branch(&work.task)?;
    if reviewdir.exists() {
        return require(
            git::worktree_branch(reviewdir)? == branch,
            "manual recovery task worktree is attached to a different branch; preserved",
        );
    }
    let reference = format!("refs/heads/{branch}");
    let found = git::git(
        &work.project,
        &["show-ref", "--verify", "--quiet", &reference],
    )?;
    let start = if found.status.success() {
        git::ok(&work.project, &["rev-parse", &reference])?
    } else {
        snapshot.to_owned()
    };
    git::add_worktree(&work.project, reviewdir, &branch, &start)
}

/// Applies the snapshot, taking its content where the checkout conflicts.
fn apply_snapshot(reviewdir: &Path, subject: &Subject, changed: &[String]) -> Result<()> {
    let conflicts = match integrate(reviewdir, subject, changed)? {
        git::Integration::Applied | git::Integration::Committed(_) => return Ok(()),
        git::Integration::Conflict(conflicts) => conflicts,
        git::Integration::UserEdits(files) => return Err(snapshot_conflict(&files)),
    };
    let mergeable = changed
        .iter()
        .filter(|file| !conflicts.contains(file))
        .cloned()
        .collect::<Vec<_>>();
    if !mergeable.is_empty() {
        match integrate(reviewdir, subject, &mergeable)? {
            git::Integration::Applied | git::Integration::Committed(_) => {}
            git::Integration::Conflict(files) | git::Integration::UserEdits(files) => {
                return Err(snapshot_conflict(&files));
            }
        }
    }
    restore_snapshot_conflicts(reviewdir, &subject.snapshot, &conflicts)
}

fn integrate(reviewdir: &Path, subject: &Subject, files: &[String]) -> Result<git::Integration> {
    git::integrate_scoped(
        reviewdir,
        &subject.base,
        &subject.snapshot,
        Some(files),
        false,
    )
}
