use super::{Execution, InterruptedRound, RoundState};
use super::{review, worker};
use crate::lean::core::task::feedback_helpers::land;
use crate::lean::core::task::verification::{Report, Step, Subject};
use crate::lean::daemon::activation::gate_approval;
use crate::lean::*;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct FinishedWorker {
    report: String,
    summary: (String, bool),
    changes: Option<String>,
}

/// Where the round's first worker turn comes from.
enum WorkerTurn {
    New,
    /// Continues the interrupted turn with this id.
    Continues(String),
    /// Already answered; the worker does not run again.
    Answered(String),
}

/// The committed review or the interrupted reviewer turn a round goes on from.
#[derive(Default)]
struct ReviewStart {
    committed: Option<store::TaskTurnResult>,
    origin: Option<String>,
}

enum Verification {
    /// This result has no project checks.
    Skipped,
    Cancelled,
    Done(Report),
}

impl Execution<'_> {
    pub(super) fn recover(mut self, round: u32, answer: String, reviewer: bool) -> Result<()> {
        if self.spec.integration_batch {
            return self.run_batch_integration();
        }
        let approved = self
            .task
            .verdict
            .as_ref()
            .is_some_and(|verdict| verdict["approved"] == true);
        if approved && self.worktree.is_some() {
            return self.approve_round();
        }
        let mut state = self.round_state()?;
        let next = if reviewer {
            self.recover_reviewer_round(round, &mut state, answer)?
        } else {
            self.recover_worker_round(round, &mut state, answer)?
        };
        if !next {
            return Ok(());
        }
        self.run_rounds(round + 1, &mut state)
    }

    pub(super) fn run_rounds(&mut self, first: u32, state: &mut RoundState) -> Result<()> {
        for round in first.. {
            if !self.run_round(round, state)? {
                return Ok(());
            }
        }
        self.exhausted()
    }

    fn recover_worker_round(
        &mut self,
        round: u32,
        state: &mut RoundState,
        answer: String,
    ) -> Result<bool> {
        self.task.round = round;
        self.task.verdict = None;
        let worker = WorkerTurn::Answered(answer);
        self.finish_round(round, state, false, worker, SystemTime::now())
    }

    fn recover_reviewer_round(
        &mut self,
        round: u32,
        state: &mut RoundState,
        answer: String,
    ) -> Result<bool> {
        self.task.round = round;
        if let Some(verdict) = self
            .task
            .verdict
            .as_ref()
            .filter(|verdict| verdict["round"] == round)
        {
            if verdict["approved"] != true {
                return Ok(true);
            }
            self.approve_round()?;
            return Ok(false);
        }
        let started = SystemTime::now();
        let raw = self
            .core
            .store
            .completed_task_output(self.task)?
            .to_string();
        let Some(finished) = self.finish_worker_report(round, raw)? else {
            return Ok(false);
        };
        let Some(verdict) = review::parse_verdict(
            self.core,
            self.conversation,
            self.task,
            answer,
            &finished.report,
        )?
        else {
            return Ok(false);
        };
        // The pin of this generation, which the parked reviewer was given.
        let selected_risks = self.core.pin_review_risks(self.task, &self.spec)?;
        self.settle_round(state, verdict, finished, started, &selected_risks)
    }

    pub(super) fn run_round(&mut self, round: u32, state: &mut RoundState) -> Result<bool> {
        self.task.round = round;
        self.task.verdict = None;
        let started = SystemTime::now();
        let recheck = self.prepare_round(state)?;
        self.finish_round(round, state, recheck, WorkerTurn::New, started)
    }

    /// Checks and reviews what the round's worker delivers. Returns whether
    /// another round follows.
    fn finish_round(
        &mut self,
        round: u32,
        state: &mut RoundState,
        recheck: bool,
        worker: WorkerTurn,
        started: SystemTime,
    ) -> Result<bool> {
        let Some((finished, verified)) = self.verified_report(round, state, recheck, worker)?
        else {
            return Ok(false);
        };
        let review = ReviewStart::default();
        self.review_and_settle(round, state, (finished, verified), review, started)
    }

    fn review_and_settle(
        &mut self,
        round: u32,
        state: &mut RoundState,
        (finished, verified): (FinishedWorker, Option<Report>),
        review: ReviewStart,
        started: SystemTime,
    ) -> Result<bool> {
        let changes = match (&finished.changes, verified) {
            (Some(changes), Some(report)) => Some(format!("{changes}\n{}", report.for_reviewer())),
            (changes, _) => changes.clone(),
        };
        let Some(completed) = self.review_round(
            round,
            state,
            &finished.report,
            changes.as_deref(),
            review.committed,
            review.origin,
        )?
        else {
            return Ok(false);
        };
        self.settle_round(
            state,
            completed.verdict,
            finished,
            started,
            &completed.selected_risks,
        )
    }

    /// The worker's committed result once the project checks accept it. The
    /// worker fixes failures in the same round, so it keeps its session. When
    /// it returns the tree unchanged it disputes the failure, and the reviewer
    /// decides with the results at hand.
    fn verified_report(
        &mut self,
        round: u32,
        state: &RoundState,
        recheck: bool,
        mut worker: WorkerTurn,
    ) -> Result<Option<(FinishedWorker, Option<Report>)>> {
        let mut failed: Option<Report> = None;
        loop {
            let failure = failed.as_ref().map(Report::for_worker);
            let failure = failure.as_deref();
            let report = match std::mem::replace(&mut worker, WorkerTurn::New) {
                WorkerTurn::Answered(answer) => Some(answer),
                WorkerTurn::Continues(origin) => {
                    self.worker_or_stop(round, state, recheck, Some(origin), failure)?
                }
                WorkerTurn::New => self.worker_or_stop(round, state, recheck, None, failure)?,
            };
            let Some(report) = report else {
                return Ok(None);
            };
            let Some(finished) = self.finish_worker_report(round, report)? else {
                return Ok(None);
            };
            if gate_approval(self.core, self.task)? {
                return Ok(None);
            }
            let verified = match self.verify_commit()? {
                Verification::Skipped => return Ok(Some((finished, None))),
                Verification::Cancelled => return Ok(None),
                Verification::Done(verified) => verified,
            };
            let disputed = failed
                .as_ref()
                .is_some_and(|earlier| earlier.tree == verified.tree);
            let failures = verified
                .failures()
                .map(|check| format!("`{}`", check.command))
                .collect::<Vec<_>>()
                .join(", ");
            if failures.is_empty() || recheck || disputed {
                return Ok(Some((finished, Some(verified))));
            }
            self.core.notice(
                self.conversation,
                &format!(
                    "Project checks failed for task {} and went back to its worker before review: {failures}",
                    self.spec.id
                ),
            );
            failed = Some(verified);
        }
    }

    /// Runs the project checks on the round's commit; stops the task when they
    /// were cancelled.
    fn verify_commit(&mut self) -> Result<Verification> {
        let commands = self.core.config_snapshot().verification.commands.clone();
        let (Some(worktree), Some(base), Some(result)) =
            (&self.worktree, &self.task.base, &self.task.result)
        else {
            return Ok(Verification::Skipped);
        };
        if commands.is_empty() || !self.spec.changes_code() {
            return Ok(Verification::Skipped);
        }
        // A pause holds new work, and the checks are new work.
        while !self.cancel.load(Ordering::SeqCst) && self.core.store.paused(self.conversation)? {
            std::thread::sleep(Duration::from_millis(200));
        }
        let subject = Subject {
            project: &self.project,
            worktree,
            base,
            result,
        };
        let verified = self
            .core
            .verify_result(&commands, subject, self.cancel, &|step| {
                self.announce_check(step)
            })?;
        if let Some(verified) = verified {
            return Ok(Verification::Done(verified));
        }
        // A forced stop leaves the task as it is; the next start goes on.
        if !self.core.fenced() {
            self.core.stop(
                self.conversation,
                self.task,
                status::QUEUED,
                Some("project checks were cancelled"),
            )?;
        }
        Ok(Verification::Cancelled)
    }

    /// The agents are idle while the checks run, so the screen must say what
    /// happens. A lost announcement must not fail the checks themselves.
    fn announce_check(&self, step: Step<'_>) {
        if let Err(error) = self.core.store.append_event(
            self.conversation,
            None,
            Some(&self.task.plan_id),
            "project_check",
            &step.payload(&self.spec.id, &self.task.id),
        ) {
            eprintln!("antislop: could not record a project check step: {error}");
        }
    }

    pub(super) fn consume_interruption_marker_as(&mut self, running_status: &str) -> Result<()> {
        self.task.remove_feedback("interrupted_result");
        self.core
            .set_status(self.conversation, self.task, running_status)
    }

    pub(super) fn continue_round(
        &mut self,
        interrupted: InterruptedRound,
        state: &mut RoundState,
    ) -> Result<bool> {
        let round = self.task.round;
        let started = self
            .core
            .store
            .round_started_ms(self.task)?
            .and_then(|ms| u64::try_from(ms).ok())
            .map_or_else(SystemTime::now, |ms| UNIX_EPOCH + Duration::from_millis(ms));
        self.consume_interruption_marker_as(interrupted.running_status())?;
        state.dependents_invalidated |= !matches!(
            interrupted,
            InterruptedRound::SettleVerdict {
                worker_result: None,
                ..
            } | InterruptedRound::ContinueReviewer {
                worker_result: None,
                ..
            }
        );
        let (worker_result, review) = match interrupted {
            InterruptedRound::ContinueWorker { origin } => {
                let worker = WorkerTurn::Continues(origin);
                return self.finish_round(round, state, false, worker, started);
            }
            InterruptedRound::FinishWorkerResult(answer) => {
                let worker = WorkerTurn::Answered(answer.result);
                return self.finish_round(round, state, false, worker, started);
            }
            InterruptedRound::SettleVerdict {
                worker_result,
                review,
            } => {
                let committed = Some(review);
                (
                    worker_result,
                    ReviewStart {
                        committed,
                        origin: None,
                    },
                )
            }
            InterruptedRound::ContinueReviewer {
                origin,
                worker_result,
            } => {
                let origin = Some(origin);
                (
                    worker_result,
                    ReviewStart {
                        committed: None,
                        origin,
                    },
                )
            }
        };
        let Some(finished) = self.reconcile_reviewed_worker(worker_result)? else {
            return Ok(false);
        };
        self.continue_review(round, state, finished, review, started)
    }

    /// The worker's part is over, so a failed check goes to the reviewer.
    fn continue_review(
        &mut self,
        round: u32,
        state: &mut RoundState,
        finished: FinishedWorker,
        review: ReviewStart,
        started: SystemTime,
    ) -> Result<bool> {
        if gate_approval(self.core, self.task)? {
            return Ok(false);
        }
        let mut verified = None;
        if review.committed.is_some() {
            self.task.remove_feedback("unsettled_review");
        } else {
            match self.verify_commit()? {
                Verification::Skipped => {}
                Verification::Cancelled => return Ok(false),
                Verification::Done(report) => verified = Some(report),
            }
        }
        self.review_and_settle(round, state, (finished, verified), review, started)
    }

    fn reconcile_reviewed_worker(
        &mut self,
        worker_result: Option<store::TaskTurnResult>,
    ) -> Result<Option<FinishedWorker>> {
        let raw = match worker_result {
            Some(result) => result.result,
            None => self
                .core
                .store
                .completed_task_output(self.task)?
                .to_string(),
        };
        let Some(completed) = worker::complete_report(
            self.core,
            self.conversation,
            self.task,
            &self.spec,
            self.worktree.as_deref(),
            raw,
        )?
        else {
            return Ok(None);
        };
        self.task.report = Some(completed.report.clone());
        let mut changes = worker::committed_changes(self.task, self.worktree.as_deref())?;
        if let Some(path) = self.worktree.as_deref() {
            let measured = |text| {
                self.core
                    .with_change_size(path, self.task, &self.spec, text)
            };
            changes = changes.map(measured);
        }
        Ok(Some(FinishedWorker {
            report: completed.report,
            summary: completed.effect,
            changes,
        }))
    }

    fn finish_worker_report(&mut self, round: u32, raw: String) -> Result<Option<FinishedWorker>> {
        let Some(completed) = worker::complete_report(
            self.core,
            self.conversation,
            self.task,
            &self.spec,
            self.worktree.as_deref(),
            raw,
        )?
        else {
            return Ok(None);
        };
        let mut changes = worker::commit_round(
            self.task,
            &self.spec,
            self.worktree.as_deref(),
            round,
            &completed.report,
            &completed.effect.0,
            &completed.commit_message,
        )?;
        if let Some(path) = self.worktree.as_deref() {
            self.core
                .validate_artifact_delta(self.task, &self.spec, path)?;
            let measured = |text| {
                self.core
                    .with_change_size(path, self.task, &self.spec, text)
            };
            changes = changes.map(measured);
        }
        if let Some(result) = &self.task.result {
            self.core.store.db().execute("INSERT INTO task_source_revisions(task_id,generation,revision) VALUES(?1,?2,?3) ON CONFLICT(task_id,generation) DO UPDATE SET revision=excluded.revision",rusqlite::params![self.task.id,self.task.input_generation,result])?;
        }
        Ok(Some(FinishedWorker {
            report: completed.report,
            summary: completed.effect,
            changes,
        }))
    }

    fn worker_or_stop(
        &mut self,
        round: u32,
        state: &RoundState,
        recheck: bool,
        recovery_origin: Option<String>,
        failure: Option<&str>,
    ) -> Result<Option<String>> {
        let report = self.worker_report(round, state, recheck, recovery_origin, failure)?;
        if report.is_none() {
            self.core
                .stop_task(self.conversation, self.task, &self.worker, self.cancel)?;
        }
        Ok(report)
    }

    fn prepare_round(&mut self, state: &mut RoundState) -> Result<bool> {
        let recheck = worker::is_recheck(
            self.core,
            self.conversation,
            self.task,
            &self.worker,
            &self.reviewer,
        )?;
        if !recheck && state.resumed && !state.dependents_invalidated {
            self.core
                .invalidate_task_dependents(self.conversation, self.task)?;
            state.dependents_invalidated = true;
        }
        if !recheck {
            self.task.report = None;
        }
        self.task.feedback = if recheck {
            self.task
                .feedback
                .as_ref()
                .and_then(|f| f["carried_from"].as_str())
                .map(|source| json!({"round": self.task.round,"carried_from":source}))
        } else {
            None
        };
        self.core.set_status(
            self.conversation,
            self.task,
            if recheck {
                status::REVIEWING
            } else {
                status::WORKING
            },
        )?;
        Ok(recheck)
    }

    fn worker_report(
        &self,
        round: u32,
        state: &RoundState,
        recheck: bool,
        recovery_origin: Option<String>,
        failure: Option<&str>,
    ) -> Result<Option<String>> {
        worker::run(worker::WorkerRound {
            core: self.core,
            conversation: self.conversation,
            task: self.task,
            cancel: self.cancel,
            spec: &self.spec,
            workdir: &self.workdir,
            project_text: &self.project_text,
            add_dirs: &self.add_dirs,
            upstream: &self.upstream,
            worker: &self.worker,
            round,
            state,
            recheck,
            recovery_origin,
            failure,
        })
    }

    fn review_round(
        &mut self,
        round: u32,
        state: &RoundState,
        report: &str,
        changes: Option<&str>,
        committed: Option<store::TaskTurnResult>,
        recovery_origin: Option<String>,
    ) -> Result<Option<review::CompletedReview>> {
        review::run(review::ReviewRound {
            core: self.core,
            conversation: self.conversation,
            task: self.task,
            cancel: self.cancel,
            spec: &self.spec,
            workdir: &self.workdir,
            add_dirs: &self.add_dirs,
            upstream: &self.upstream,
            reviewer: &self.reviewer,
            round,
            findings: &state.findings,
            report,
            changes,
            committed,
            recovery_origin,
        })
    }

    fn settle_round(
        &mut self,
        state: &mut RoundState,
        mut verdict: Verdict,
        finished: FinishedWorker,
        started: SystemTime,
        selected_risks: &[(String, String)],
    ) -> Result<bool> {
        let obligations = tasks::review_obligations(&self.spec, selected_risks);
        let incomplete = !tasks::settle(&mut verdict, &obligations).is_empty();
        let report = finished.report.clone();
        self.save_round_verdict(&verdict, finished, selected_risks)?;
        self.sweep_runtime(&report, &verdict, started);
        if incomplete {
            return self.incomplete();
        }
        if verdict.approved {
            self.approve_round()?;
            return Ok(false);
        }
        self.update_progress(state, verdict)
    }

    fn save_round_verdict(
        &mut self,
        verdict: &Verdict,
        finished: FinishedWorker,
        selected_risks: &[(String, String)],
    ) -> Result<()> {
        review::record_checks(
            self.core,
            self.conversation,
            self.task,
            &self.spec,
            verdict,
            selected_risks,
        )?;
        review::save_verdict(review::VerdictSave {
            core: self.core,
            task: self.task,
            spec: &self.spec,
            verdict: verdict.clone(),
            report: &finished.report,
            changes: finished.changes.as_deref(),
            summary_effect: Some(finished.summary),
            repairs: self.integration_repairs,
            selected_risks: selected_risks.to_vec(),
        })
    }

    /// Removes runtime entries the settled round no longer cites. A sweep
    /// failure is reported and never stops the task.
    fn sweep_runtime(&self, report: &str, verdict: &Verdict, started: SystemTime) {
        use crate::lean::core::task::runtime;
        let swept = serde_json::to_string(verdict)
            .map_err(Error::from)
            .and_then(|verdict| runtime::citations(self.core, self.task, report, &verdict))
            .and_then(|text| {
                runtime::sweep_uncited(
                    &self.core.store,
                    &self.core.state,
                    &self.task.id,
                    &text,
                    started,
                )
            });
        let text = match swept {
            Ok(sweep) if sweep.removed.is_empty() && sweep.errors.is_empty() => return,
            Ok(sweep) => {
                let mut text = format!(
                    "Removed {} uncited runtime entr{} ({:.1} GB) for task {} after round {}.",
                    sweep.removed.len(),
                    if sweep.removed.len() == 1 { "y" } else { "ies" },
                    sweep.bytes as f64 / 1e9,
                    self.spec.id,
                    self.task.round,
                );
                if !sweep.errors.is_empty() {
                    text.push_str(&format!(" Could not remove: {}", sweep.errors.join("; ")));
                }
                text
            }
            Err(error) => format!("Runtime cleanup for task {} failed: {error}", self.spec.id),
        };
        self.core.notice(self.conversation, &text);
    }

    fn incomplete(&mut self) -> Result<bool> {
        self.core.stop(
            self.conversation,
            self.task,
            status::NEEDS_USER,
            Some("the reviewer's verdict still leaves obligations unaccounted for"),
        )?;
        Ok(false)
    }

    pub(super) fn approve_round(&mut self) -> Result<()> {
        if self.task.status == status::APPROVED {
            return Ok(());
        }
        if self.spec.changes_code()
            && !self.spec.integration_batch
            && self.core.store.team(self.conversation)? == tasks::Team::NoQualityGates
        {
            const NOTICE: &str =
                "Accepted; final branch integration is queued after all code producers finish.";
            if let Some(report) = &mut self.task.report
                && !report.contains(NOTICE)
            {
                report.push_str("\n\n");
                report.push_str(NOTICE);
            }
            self.core.store.update_task(self.task)?;
            return self
                .core
                .set_status(self.conversation, self.task, status::APPROVED);
        }
        if let Some(path) = &self.worktree {
            return self.core.integrate(
                self.conversation,
                self.task,
                &self.spec,
                &self.project,
                path,
                &self.config,
                self.cancel,
            );
        }
        let _integration = self
            .core
            .locks
            .integrating
            .lock()
            .expect("integration mutex");
        if self.core.defer_agent_work(self.conversation, self.task)? {
            return Ok(());
        }
        if self
            .task
            .feedback
            .as_ref()
            .and_then(|f| f.get("integration"))
            .is_none()
        {
            land(
                self.task,
                Outcome::NotApplicable,
                "run",
                "read-only task; nothing needs to land",
                None,
                None,
                &[],
            );
        }
        self.core
            .set_status(self.conversation, self.task, status::APPROVED)
    }

    fn update_progress(&mut self, state: &mut RoundState, verdict: Verdict) -> Result<bool> {
        let fixed = super::super::progress::fixed_earlier(&state.findings, &verdict);
        let stalled = state
            .run
            .progress
            .record_round(super::super::progress::open_obligations(&verdict), fixed);
        state.run.rejections += 1;
        state.run.findings = verdict.findings.clone();
        self.core.store.record_task_progress(
            self.conversation,
            self.task,
            Some(&serde_json::to_value(&state.run)?),
        )?;
        if stalled {
            self.core.notice(self.conversation, "Review found no resolved obligation in this round; the worker continues with its findings and must change its approach where needed.");
        }
        state.findings = verdict.findings;
        Ok(true)
    }
}
