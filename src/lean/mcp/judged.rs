//! The tools of the agents of a code review.

use super::gateway::{CONFIRM_FINDINGS, Gateway, ProtocolObserver, REPORT_FINDINGS, Shared};
use super::gateway::{State, TOOL};
use super::schema;
use super::tools::{self, ToolSpec};
use crate::lean::agent::persisted_error;
use crate::lean::code_review::{CHECK_ROLE, CONFIRM_ROLE, Part, SUMMARY_ROLE, Severity};
use crate::lean::prompts;
use crate::lean::turn_result::{NOT_RUN, tool_result};
use crate::{Error, Result, invalid};
use serde_json::{Map, Value, json};
use std::sync::Arc;

#[cfg(test)]
mod tests;

pub(super) fn role_tools(role: &str) -> Option<Vec<&'static str>> {
    let result = if role.starts_with(CHECK_ROLE) {
        REPORT_FINDINGS
    } else if role.starts_with(CONFIRM_ROLE) {
        CONFIRM_FINDINGS
    } else if role == SUMMARY_ROLE {
        TOOL
    } else {
        return None;
    };
    Some(vec![result, "current_turn"])
}

pub(super) fn contract(name: &str) -> ToolSpec {
    if name == REPORT_FINDINGS {
        return (
            format!(
                prompts::template!(TOOL_REPORT_FINDINGS),
                RETRY = prompts::RETRY
            ),
            schema::report_findings(),
            vec!["turn", "checks", "findings"],
        );
    }
    (
        format!(
            prompts::template!(TOOL_CONFIRM_FINDINGS),
            RETRY = prompts::RETRY
        ),
        schema::confirm_findings(),
        vec!["turn", "decisions"],
    )
}

/// The role's tools, with the result tool narrowed to the bound part.
pub(super) fn tool_list(state: &State) -> Vec<Value> {
    let mut list = tools::tool_list(&state.role);
    let Some(part) = &state.review_part else {
        return list;
    };
    for tool in &mut list {
        if tool["name"] == REPORT_FINDINGS {
            bind_checks(&mut tool["inputSchema"]["properties"], part);
        } else if tool["name"] == CONFIRM_FINDINGS {
            bind_candidates(&mut tool["inputSchema"]["properties"], part);
        }
    }
    list
}

fn bind_checks(properties: &mut Value, part: &Part) {
    let checks = &mut properties["checks"];
    let mut status = checks["additionalProperties"].clone();
    if part.gate_files.is_some() {
        allow_not_run(&mut status["properties"]);
    }
    let listed = listed_checks(part);
    let entries = listed.iter().map(|id| (id.clone(), status.clone()));
    checks["properties"] = entries.collect::<Map<_, _>>().into();
    if listed.len() == part.checks.len() {
        checks["required"] = json!(listed);
    } else {
        checks["description"] = prompts::PORTION_CHECKS.into();
    }
    checks["additionalProperties"] = false.into();
    let finding = &mut properties["findings"]["items"]["properties"];
    finding["check"] = json!({"enum":listed});
    bind_severity(finding, part);
}

/// The tools of a reviewer stay the same over all its lists of checks for the
/// same files: a provider reads a conversation again from the start when the
/// tools before it change.
fn listed_checks(part: &Part) -> &[String] {
    match part.portion_checks.len() > part.checks.len() {
        true => &part.portion_checks,
        false => &part.checks,
    }
}

fn bind_severity(fields: &mut Value, part: &Part) {
    if let Some(values) = fields["severity"]["enum"].as_array_mut() {
        values.retain(|value| !part.no_trifles || value != Severity::Low.name());
    }
}

fn allow_not_run(status: &mut Value) {
    if let Some(values) = status["status"]["enum"].as_array_mut() {
        values.push(NOT_RUN.into());
    }
    status["note"]["description"] = prompts::GATE_STATUS_NOTE.into();
}

fn bind_candidates(properties: &mut Value, part: &Part) {
    let decisions = &mut properties["decisions"];
    decisions["minItems"] = part.candidates.len().into();
    decisions["maxItems"] = part.candidates.len().into();
    let fields = &mut decisions["items"]["properties"];
    fields["finding"] = json!({"enum":part.candidates});
    bind_severity(fields, part);
    let mut others = part.known.clone();
    // The last candidate has the highest number, so no other can repeat it.
    let earlier = part.candidates.len().saturating_sub(1);
    others.extend_from_slice(&part.candidates[..earlier]);
    if others.is_empty() {
        fields
            .as_object_mut()
            .map(|fields| fields.remove("same_as"));
    } else {
        fields["same_as"]["enum"] = json!(others);
    }
}

/// Refuses a result that does not fit the part, before the turn can end, and
/// records the refusal.
pub(super) fn require_part(shared: &Shared, name: &str, args: &Value) -> Result<()> {
    if !matches!(name, REPORT_FINDINGS | CONFIRM_FINDINGS) {
        return Ok(());
    }
    let (fit, observer) = {
        let state = shared.state.lock().map_err(invalid)?;
        let fit = fits_part(&state, name, args);
        (fit, state.protocol_observer.clone())
    };
    if let (Err(error), Some(observer)) = (&fit, observer) {
        record_refusal(&observer, name, error)?;
    }
    fit
}

fn fits_part(state: &State, name: &str, args: &Value) -> Result<()> {
    let part = state.review_part.as_ref().ok_or_else(|| {
        invalid("no review part is bound to this turn; wait for a new runtime prompt")
    })?;
    tool_result(name, args)?.require_part(part)
}

fn record_refusal(observer: &Arc<ProtocolObserver>, name: &str, error: &Error) -> Result<()> {
    let reason = persisted_error(&error.to_string());
    let event = json!({"stage":"gateway","tool":name,"error":reason});
    observer(&event).map_err(|logging| {
        invalid(format!(
            "{error}; recording tool rejection also failed: {logging}"
        ))
    })
}

impl Gateway {
    /// Binds the part that the next check or confirm turn works on.
    pub(crate) fn set_review_part(&self, part: Part) -> Result<()> {
        self.shared.state.lock().map_err(invalid)?.review_part = Some(part);
        Ok(())
    }
}
