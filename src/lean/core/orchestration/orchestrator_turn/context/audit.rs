use crate::lean::turn_result::{AuditDisposition, AuditReply};
use crate::lean::*;
use serde_json::Value;
use std::collections::BTreeSet;

pub(in crate::lean) struct PlanReportContext {
    pub handoff: store::PlanReportHandoff,
    pub approved: bool,
    pub code_review: bool,
    pub findings: Vec<Value>,
    pub retained_results: Option<String>,
    pub error: Option<String>,
}

impl PlanReportContext {
    pub fn audit_ref(&self) -> Option<String> {
        self.handoff.audit.map(|seq| format!("audit:{seq}"))
    }

    pub fn needs_dispositions(&self) -> bool {
        self.handoff.audit.is_some() && self.error.is_none() && !self.approved
    }
}

impl Core {
    pub(in crate::lean) fn pending_plan_report(
        &self,
        conversation: &str,
        upto: u64,
        plan: Option<&str>,
    ) -> Result<Option<PlanReportContext>> {
        let Some(plan) = plan else { return Ok(None) };
        let handoff = match self.store.plan_report_handoff(conversation, upto)? {
            Some((handoff, false)) if handoff.plan == plan => handoff,
            Some(_) => return Ok(None),
            None => {
                let Some(handoff) = self.legacy_plan_report(conversation, upto, plan)? else {
                    return Ok(None);
                };
                handoff
            }
        };
        let mut context = PlanReportContext {
            handoff,
            approved: false,
            code_review: self.store.team(conversation)? == tasks::Team::CodeReview,
            findings: Vec::new(),
            retained_results: None,
            error: None,
        };
        if let Some(seq) = context.handoff.audit {
            let event = self
                .store
                .events_since(conversation, seq - 1, 1)?
                .into_iter()
                .find(|event| {
                    event.seq == seq
                        && event.kind == "audit"
                        && event.plan_id.as_deref() == Some(plan)
                });
            if let Some(event) = event {
                context.approved = event.payload["approved"] == true;
                context.code_review = event.payload["code_review"]
                    .as_bool()
                    .unwrap_or(context.code_review);
                context.findings = event.payload["findings"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                context.error = event.payload["error"].as_str().map(str::to_owned);
            } else {
                context.error = Some("The bound audit verdict is unavailable.".into());
            }
        }
        Ok(Some(context))
    }

    fn legacy_plan_report(
        &self,
        conversation: &str,
        upto: u64,
        plan: &str,
    ) -> Result<Option<store::PlanReportHandoff>> {
        let reports = self.store.messages_by(conversation, RUNTIME, 0)?;
        let Some(report) = reports.iter().rev().find(|message| {
            message.seq <= upto
                && (message
                    .text
                    .starts_with("The plan finished. Results of each task follow.")
                    || message.text.starts_with("# Code review results"))
        }) else {
            return Ok(None);
        };
        if !self
            .store
            .messages_by(conversation, ORCHESTRATOR, report.seq)?
            .is_empty()
        {
            return Ok(None);
        }
        let audit = report
            .text
            .lines()
            .rev()
            .find_map(|line| {
                line.strip_prefix("Verdict: ")
                    .and_then(|line| line.split_once("read_audit audit_ref=audit:"))
            })
            .and_then(|(_, reference)| reference.trim_end_matches('.').parse::<u64>().ok())
            .filter(|seq| *seq > 0);
        // Old reports did not carry a structured plan binding. The referenced
        // audit still has to belong to the turn's plan.
        if let Some(seq) = audit
            && !self
                .store
                .events_since(conversation, seq - 1, 1)?
                .first()
                .is_some_and(|event| {
                    event.seq == seq
                        && event.kind == "audit"
                        && event.plan_id.as_deref() == Some(plan)
                })
        {
            return Ok(None);
        }
        Ok(Some(store::PlanReportHandoff {
            message: report.seq,
            plan: plan.to_owned(),
            audit,
        }))
    }

    pub(in crate::lean) fn plan_report_for_turn(
        &self,
        conversation: &str,
        turn: &str,
    ) -> Result<Option<PlanReportContext>> {
        let (upto, plan): (i64, Option<String>) = self.store.db().query_row(
            "SELECT upto_message,plan_id FROM turns WHERE id=?1 AND conversation_id=?2",
            rusqlite::params![turn, conversation],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        self.pending_plan_report(conversation, upto as u64, plan.as_deref())
    }

    pub(in crate::lean) fn validate_audit_reply(
        &self,
        conversation: &str,
        report: Option<&PlanReportContext>,
        reply: Option<&AuditReply>,
    ) -> Result<()> {
        let Some(report) = report else {
            return require(
                reply.is_none(),
                "audit_response: this turn has no pending plan report",
            );
        };
        let Some(reply) = reply else {
            if report.needs_dispositions() {
                return Err(crate::invalid(format!(
                    "audit_response: provide audit_ref {} and one disposition per finding in finish_turn",
                    report.audit_ref().unwrap_or_default()
                )));
            }
            return Ok(());
        };
        require(
            report.audit_ref().as_deref() == Some(&reply.audit_ref),
            "audit_response.audit_ref: use the audit bound to this turn",
        )?;
        let ids = reply
            .findings
            .iter()
            .map(|finding| finding.id)
            .collect::<BTreeSet<_>>();
        require(
            ids.len() == reply.findings.len()
                && ids.iter().copied().eq(1..=report.findings.len() as u64),
            "audit_response.findings: list every finding number exactly once",
        )?;
        let forwarded = self.store.audit_handoffs(conversation, &reply.audit_ref)?;
        for finding in &reply.findings {
            require(
                !finding.reason.trim().is_empty(),
                &format!(
                    "audit_response.findings: give a reason for finding {}",
                    finding.id
                ),
            )?;
            match finding.status {
                AuditDisposition::Forwarded => require(
                    forwarded.contains(&finding.id),
                    &format!(
                        "audit_response.findings: finding {} has no recorded request_replan handoff",
                        finding.id
                    ),
                )?,
                AuditDisposition::Reported => require(
                    report.code_review,
                    "audit_response.findings: reported applies to confirmed findings in Code Review only",
                )?,
                _ => {}
            }
        }
        Ok(())
    }

    pub(in crate::lean) fn validate_audit_handoff(
        &self,
        conversation: &str,
        turn: &str,
        audit_ref: Option<&str>,
        ids: &[u64],
    ) -> Result<()> {
        let Some(audit_ref) = audit_ref else {
            return require(
                ids.is_empty(),
                "finding_ids: supply audit_ref with audit finding numbers",
            );
        };
        let report = self
            .plan_report_for_turn(conversation, turn)?
            .filter(PlanReportContext::needs_dispositions)
            .filter(|report| report.audit_ref().as_deref() == Some(audit_ref))
            .ok_or_else(|| {
                crate::invalid("audit_ref: use the pending rejected audit bound to this turn")
            })?;
        let unique: BTreeSet<_> = ids.iter().copied().collect();
        require(
            unique.len() == ids.len()
                && unique
                    .iter()
                    .all(|id| (1..=report.findings.len() as u64).contains(id))
                && (ids.is_empty() == report.findings.is_empty()),
            "finding_ids: supply distinct numbers from the bound audit, or an empty list for a verdict with no findings",
        )
    }
}
