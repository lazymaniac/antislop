use super::{ContinuationPhase, Execution, RoundState};
use super::{review, worker};
use crate::lean::daemon::activation::gate_approval;
use crate::lean::*;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

struct FinishedWorker {
    report: String,
    summary: (String, bool),
    changes: Option<String>,
}

impl Execution<'_> {
    pub(super) fn run_round(&mut self, round: u32, state: &mut RoundState) -> Result<bool> {
        self.task.round = round;
        self.task.verdict = None;
        let started = SystemTime::now();
        let recheck = self.prepare_round(state)?;
        let Some(report) = self.worker_or_stop(round, state, recheck, None)? else {
            return Ok(false);
        };
        let Some(finished) = self.finish_worker_report(round, report)? else {
            return Ok(false);
        };
        self.review_and_settle(round, state, finished, None, None, started)
    }

    fn review_and_settle(
        &mut self,
        round: u32,
        state: &mut RoundState,
        finished: FinishedWorker,
        committed: Option<(String, String)>,
        reviewer_origin: Option<String>,
        started: SystemTime,
    ) -> Result<bool> {
        if gate_approval(self.core, self.task)? {
            return Ok(false);
        }
        if committed.is_some() {
            self.task.remove_feedback("unsettled_review");
        }
        let Some(verdict) = self.review_round(
            round,
            state,
            &finished.report,
            finished.changes.as_deref(),
            committed,
            reviewer_origin,
        )?
        else {
            return Ok(false);
        };
        self.settle_round(state, verdict, finished, started)
    }

    pub(super) fn consume_interruption_marker_as(&mut self, running_status: &str) -> Result<()> {
        self.task.remove_feedback("interrupted_result");
        self.core
            .set_status(self.conversation, self.task, running_status)
    }

    pub(super) fn continue_round(
        &mut self,
        phase: ContinuationPhase,
        state: &mut RoundState,
    ) -> Result<bool> {
        let started = self
            .core
            .store
            .round_started_ms(self.task)?
            .and_then(|ms| u64::try_from(ms).ok())
            .map_or_else(SystemTime::now, |ms| UNIX_EPOCH + Duration::from_millis(ms));
        self.consume_interruption_marker_as(phase.running_status())?;
        state.dependents_invalidated |= !matches!(
            phase,
            ContinuationPhase::SettleVerdict {
                worker_result: None,
                ..
            } | ContinuationPhase::ContinueReviewer {
                worker_result: None,
                ..
            }
        );
        match phase {
            ContinuationPhase::SettleVerdict {
                round,
                worker_result,
                review: committed_review,
            } => {
                self.task.round = round;
                let Some(finished) = self.reconcile_reviewed_worker(worker_result)? else {
                    return Ok(false);
                };
                self.review_and_settle(
                    round,
                    state,
                    finished,
                    Some((committed_review.turn_id, committed_review.result)),
                    None,
                    started,
                )
            }
            ContinuationPhase::ContinueReviewer {
                round,
                origin,
                worker_result,
            } => {
                self.task.round = round;
                let Some(finished) = self.reconcile_reviewed_worker(worker_result)? else {
                    return Ok(false);
                };
                self.review_and_settle(round, state, finished, None, Some(origin), started)
            }
            ContinuationPhase::ContinueWorker { round, origin } => {
                self.task.round = round;
                let Some(report) = self.worker_or_stop(round, state, false, Some(origin))? else {
                    return Ok(false);
                };
                let Some(finished) = self.finish_worker_report(round, report)? else {
                    return Ok(false);
                };
                self.review_and_settle(round, state, finished, None, None, started)
            }
            ContinuationPhase::FinishWorkerResult {
                round,
                worker_result,
            } => {
                self.task.round = round;
                let Some(finished) = self.finish_worker_report(round, worker_result.result)? else {
                    return Ok(false);
                };
                self.review_and_settle(round, state, finished, None, None, started)
            }
            ContinuationPhase::ApprovedIntegration
            | ContinuationPhase::NewRound
            | ContinuationPhase::Repair(_) => {
                unreachable!("handled before continue_round")
            }
        }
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
        let changes = worker::committed_changes(self.task, self.worktree.as_deref())?;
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
        let changes = worker::commit_round(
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
    ) -> Result<Option<String>> {
        let report = self.worker_report(round, state, recheck, recovery_origin)?;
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
        })
    }

    fn review_round(
        &mut self,
        round: u32,
        state: &RoundState,
        report: &str,
        changes: Option<&str>,
        committed: Option<(String, String)>,
        recovery_origin: Option<String>,
    ) -> Result<Option<Verdict>> {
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
    ) -> Result<bool> {
        let obligations = tasks::obligations(&self.spec);
        let incomplete = !tasks::unaccounted(&verdict, &obligations).is_empty();
        tasks::settle(
            &mut verdict,
            &obligations,
            !self.spec.change_kind.has_delivery(),
        );
        let report = finished.report.clone();
        self.save_round_verdict(&verdict, finished)?;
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

    fn save_round_verdict(&mut self, verdict: &Verdict, finished: FinishedWorker) -> Result<()> {
        review::record_checks(self.core, self.conversation, self.task, &self.spec, verdict)?;
        review::save_verdict(review::VerdictSave {
            core: self.core,
            task: self.task,
            spec: &self.spec,
            verdict: verdict.clone(),
            report: &finished.report,
            changes: finished.changes.as_deref(),
            summary_effect: Some(finished.summary),
            repairs: self.integration_repairs,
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
                runtime::sweep_uncited(&self.core.state, &self.task.id, &text, started)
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
            crate::lean::core::task::feedback_helpers::land(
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
