use super::{Execution, RoundState};
use super::{review, worker};
use crate::lean::daemon::activation::gate_approval;
use crate::lean::*;

struct FinishedWorker {
    report: String,
    summary: (String, bool),
    changes: Option<String>,
}

impl Execution<'_> {
    pub(super) fn recover(mut self, round: u32, answer: String, reviewer: bool) -> Result<()> {
        if self.spec.integration_batch {
            return self.run_batch_integration();
        }
        if self.resume_approved_writer()? {
            return self.integrate_approved();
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
        for round in (round + 1).. {
            if !self.run_round(round, &mut state)? {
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
        let started = std::time::SystemTime::now();
        let Some(finished) = self.finish_worker_report(round, answer)? else {
            return Ok(false);
        };
        if gate_approval(self.core, self.task)? {
            return Ok(false);
        }
        let Some(verdict) =
            self.review_round(round, state, &finished.report, finished.changes.as_deref())?
        else {
            return Ok(false);
        };
        self.settle_round(state, verdict, finished, started)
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
        let started = std::time::SystemTime::now();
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
        self.settle_round(state, verdict, finished, started)
    }

    pub(super) fn run_round(&mut self, round: u32, state: &mut RoundState) -> Result<bool> {
        self.task.round = round;
        self.task.verdict = None;
        let started = std::time::SystemTime::now();
        let recheck = self.prepare_round(state)?;
        let Some(report) = self.worker_or_stop(round, state, recheck)? else {
            return Ok(false);
        };
        let Some(finished) = self.finish_worker_report(round, report)? else {
            return Ok(false);
        };
        if gate_approval(self.core, self.task)? {
            return Ok(false);
        }
        let Some(verdict) =
            self.review_round(round, state, &finished.report, finished.changes.as_deref())?
        else {
            return Ok(false);
        };
        self.settle_round(state, verdict, finished, started)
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
    ) -> Result<Option<String>> {
        let report = self.worker_report(round, state, recheck)?;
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
        })
    }

    fn review_round(
        &mut self,
        round: u32,
        state: &RoundState,
        report: &str,
        changes: Option<&str>,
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
        })
    }

    fn settle_round(
        &mut self,
        state: &mut RoundState,
        mut verdict: Verdict,
        finished: FinishedWorker,
        started: std::time::SystemTime,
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
    fn sweep_runtime(&self, report: &str, verdict: &Verdict, started: std::time::SystemTime) {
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

    fn approve_round(&mut self) -> Result<()> {
        if self.spec.changes_code()
            && !self.spec.integration_batch
            && self.core.store.team(self.conversation)? == tasks::Team::NoQualityGates
        {
            if let Some(report) = &mut self.task.report {
                report.push_str("\n\nAccepted; final branch integration is queued after all code producers finish.");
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
        crate::lean::core::task::feedback_helpers::land(
            self.task,
            Outcome::NotApplicable,
            "run",
            "read-only task; nothing needs to land",
            None,
            None,
            &[],
        );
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
