//! Typed task results. Prose is evidence, never a control protocol.
mod findings;
mod review;
mod tool_results;
mod types;
mod validation;

pub use findings::{Decision, Tested};
pub(crate) use findings::{NOT_RUN, require_own_checks};
pub use review::task_tool_result;
pub use tool_results::{SubmittedPlan, report_with_deliverables, tool_result};
pub(crate) use tool_results::{addressed, required_text};
pub use types::{
    Alternative, AuditDisposition, AuditFindingReply, AuditReply, Selection, TurnResult,
};
pub(crate) use validation::REFRAMING_FIELDS;
pub(crate) use validation::{validate_session_branch_name, validate_worker_commit_subject};

#[cfg(test)]
include!("turn_result/tests.rs");
