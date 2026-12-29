use super::super::reviewer_setup;
use super::{Execution, RoundState};
use crate::lean::*;

pub(super) enum ReviewStart {
    New,
    Continues(String),
    Answered(store::TaskTurnResult),
}

pub(super) struct CompletedReview {
    pub verdict: Verdict,
    pub selected_risks: Vec<(String, String)>,
}

impl Execution<'_> {
    pub(super) fn review_round(
        &mut self,
        round: u32,
        state: &RoundState,
        report: &str,
        changes: Option<&str>,
        start: ReviewStart,
    ) -> Result<Option<CompletedReview>> {
        // Pin this generation's selection before the reviewer launches.
        let selected_risks = self.core.pin_review_risks(self.task, &self.spec)?;
        let answer = self.request_review(round, state, report, changes, start, &selected_risks)?;
        let Some(answer) = answer else {
            self.core
                .stop_task(self.conversation, self.task, &self.reviewer, self.cancel)?;
            return Ok(None);
        };
        let verdict = self.parse_verdict(answer, report)?;
        Ok(verdict.map(|verdict| CompletedReview {
            verdict,
            selected_risks,
        }))
    }

    fn request_review(
        &mut self,
        round: u32,
        state: &RoundState,
        report: &str,
        changes: Option<&str>,
        start: ReviewStart,
        selected_risks: &[(String, String)],
    ) -> Result<Option<String>> {
        if let ReviewStart::Answered(answer) = &start {
            self.core
                .store
                .complete_committed_turn(&answer.turn_id, true)?;
        }
        self.core
            .set_status(self.conversation, self.task, status::REVIEWING)?;
        let origin = match start {
            ReviewStart::Answered(answer) => return Ok(Some(answer.result)),
            ReviewStart::Continues(origin) => Some(origin),
            ReviewStart::New => None,
        };
        let setup = reviewer_setup::build(
            self.conversation,
            self.task,
            self.reviewer.clone(),
            self.core
                .config_snapshot()
                .resolve_chain(self.spec.kind, RoleKind::Reviewer),
            &self.workdir,
            self.add_dirs.clone(),
            origin,
        );
        let checks = self
            .core
            .check_comments(self.conversation, &self.task.plan_id, &self.spec.id);
        // Repeat the contract at the start of each round. The CLI may have
        // compacted the history even when it kept the session.
        let new_round = round == 1
            || !self
                .core
                .has_round_turn(self.conversation, &self.reviewer, self.task)?;
        let report = tasks::ReviewReport::for_task(&self.core.store, self.task, &self.spec, report);
        self.core.turn(setup, self.cancel, |session, inputs| {
            Ok(tasks::reviewer_result_prompt(
                &self.workdir.to_string_lossy(),
                &self.spec,
                report.clone(),
                changes,
                session.introduce() || new_round,
                &self.upstream,
                &state.findings,
                &checks,
                inputs,
                selected_risks,
            ))
        })
    }

    pub(super) fn parse_verdict(
        &mut self,
        answer: String,
        report: &str,
    ) -> Result<Option<Verdict>> {
        let completion: turn_result::TurnResult = serde_json::from_str(&answer)?;
        match completion {
            turn_result::TurnResult::Review { verdict, .. } => Ok(Some(verdict)),
            turn_result::TurnResult::NeedsInput {
                request,
                checkpoint,
            } => {
                self.task.report = Some(format!("{report}\n{checkpoint}"));
                self.core
                    .wait_for_question(self.conversation, self.task, &request, true)?;
                Ok(None)
            }
            _ => Err(Error::Invalid("reviewer did not submit a review".into())),
        }
    }

    pub(super) fn save_round_verdict(
        &mut self,
        verdict: &Verdict,
        summary: (String, bool),
        obligations: &[(String, String)],
    ) -> Result<()> {
        if !self.core.fenced() {
            let updates: Vec<_> = obligations
                .iter()
                .filter_map(|(id, _)| check_update(verdict, id))
                .collect();
            self.core
                .store
                .set_verdict_checks(self.conversation, self.task, &updates)?;
        }
        if self.core.fenced() {
            return Ok(());
        }
        self.task.verdict = Some(serde_json::to_value(verdict)?);
        let (effect, effect_cut) = summary;
        let mut feedback = json!({
            "round":self.task.round,
            "effect":effect,
            "effect_cut":effect_cut,
            "coverage":tasks::coverage(verdict,obligations),
        });
        if let Some(source) = self
            .task
            .feedback
            .as_ref()
            .and_then(|f| f["carried_from"].as_str())
        {
            feedback["carried_from"] = source.into();
        }
        if self.integration_repairs > 0 {
            feedback["integration_repairs"] = json!(self.integration_repairs);
        }
        self.task.feedback = Some(feedback);
        if self.spec.kind == WorkKind::Options && verdict.approved {
            let result = self.core.store.completed_task_output(self.task)?;
            let selection: turn_result::Selection =
                serde_json::from_value(result["selection"].clone())?;
            let chosen = selection.chosen().ok_or_else(|| {
                Error::Invalid("options completion has no selected alternative".into())
            })?;
            self.task.feedback.as_mut().expect("round feedback")["selection"] = json!({
                "selected":tasks::bound(&selection.selected, tasks::DETAIL_LIMIT),
                "user_summary":tasks::bound(&selection.user_summary, tasks::DETAIL_LIMIT),
                "approach":tasks::bound(&chosen.approach, tasks::DETAIL_LIMIT),
                "tradeoffs":tasks::bound(&chosen.tradeoffs, tasks::DETAIL_LIMIT),
                "rationale":tasks::bound(&selection.rationale, tasks::DETAIL_LIMIT)
            });
        }
        self.core.store.update_task(self.task)
    }
}

fn check_update(verdict: &Verdict, id: &str) -> Option<tasks::CheckUpdate> {
    let entry = verdict.coverage.get(id)?;
    let status = entry["status"]
        .as_str()
        .map(str::to_ascii_lowercase)
        .filter(|s| matches!(s.as_str(), "ok" | "issue" | "blocked" | "n/a"));
    let note = tasks::bound(
        entry["note"].as_str().unwrap_or_default(),
        tasks::DETAIL_LIMIT,
    );
    Some(tasks::CheckUpdate {
        id: id.to_owned(),
        status,
        note,
    })
}
