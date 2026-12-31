// Typed task results. Prose is evidence, never a control protocol.
use super::findings::Decision;
use crate::lean::{
    code_review::{CheckResult, NewFinding, Scope, Wishes},
    interview,
    tasks::{PlannedTask, SuggestedAgent, Verdict},
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum TurnResult {
    Report {
        text: String,
        /// The open comments the orchestrator says this answer settles.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        addressed: Option<Vec<u64>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        audit_response: Option<AuditReply>,
        /// The turn ended on a blocker it cannot get past.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        blocker: bool,
    },
    /// A task graph from `submit_plan`, already checked in the turn.
    Plan {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
        document: String,
        tasks: Vec<PlannedTask>,
        /// Approved tasks of the plan that ran, kept with their results.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keep: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        addressed: Option<Vec<u64>>,
    },
    /// A question for the user from `ask_user`, its id given by the runtime.
    Question {
        question: interview::Question,
    },
    /// A one-per-entry interview reframing from `submit_reframing`: the
    /// agent supplies the checks and rewrite; the runtime derives the
    /// conversation, turn, source boundary and entry identity.
    Reframing {
        expert_contrast: String,
        rawest_material: String,
        methods_and_tools: String,
        independent_evidence: String,
        reframed_request: String,
    },
    /// The interview's requirements summary from `submit_requirements`.
    Requirements {
        markdown: String,
        #[serde(default)]
        title: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        branch: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        agents: Vec<SuggestedAgent>,
    },
    /// The code review that `start_code_review` started.
    CodeReviewRequest {
        scope: Scope,
        #[serde(default)]
        wishes: Wishes,
        note: String,
    },
    Completed {
        summary: String,
        report: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        commit_message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selection: Option<Selection>,
    },
    Review {
        report: String,
        verdict: Verdict,
    },
    /// A check agent's statuses and candidate findings from `report_findings`.
    CheckReport {
        checks: Vec<CheckResult>,
        findings: Vec<NewFinding>,
    },
    /// A confirm agent's decisions from `confirm_findings`.
    Confirmation {
        decisions: Vec<Decision>,
    },
    Blocked {
        report: String,
        resume_condition: String,
    },
    NeedsInput {
        request: String,
        checkpoint: String,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditReply {
    pub audit_ref: String,
    pub findings: Vec<AuditFindingReply>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditFindingReply {
    pub id: u64,
    pub status: AuditDisposition,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuditDisposition {
    Forwarded,
    Blocked,
    Resolved,
}

/// The approach an options task chose and what it was weighed against.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub alternatives: Vec<Alternative>,
    pub selected: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ranking: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub decisive_criterion: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ranking_override: Option<String>,
    pub rationale: String,
    /// Short decision for the user; older stored selections have none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user_summary: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Alternative {
    pub id: String,
    pub approach: String,
    pub tradeoffs: String,
}
