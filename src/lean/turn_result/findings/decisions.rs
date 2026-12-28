//! What a confirm agent decides on the candidate findings of its part.

use super::super::types::TurnResult;
use crate::lean::code_review::{Part, Severity, finding_number};
use crate::{Result, invalid, require};
use serde::de::Error;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// What testing a candidate finding showed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tested {
    Holds,
    Rejected,
    /// Nothing is known: the agent could not test it.
    NotChecked,
}

/// The confirm agent's answer on one candidate finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    pub finding: String,
    /// An older stored result says only whether the finding `holds`.
    #[serde(alias = "holds", deserialize_with = "tested")]
    pub verdict: Tested,
    /// Always there when the finding holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub severity: Option<Severity>,
    /// Another finding that reports the same defect.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same_as: Option<String>,
    pub reason: String,
}

fn tested<'de, D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Tested, D::Error> {
    match Value::deserialize(deserializer)? {
        Value::Bool(true) => Ok(Tested::Holds),
        Value::Bool(false) => Ok(Tested::Rejected),
        word => Tested::deserialize(word).map_err(D::Error::custom),
    }
}

pub(in crate::lean::turn_result) fn confirm_tool(args: &Value) -> Result<TurnResult> {
    let mut decisions: Vec<Decision> = serde_json::from_value(args["decisions"].clone())
        .map_err(|error| invalid(format!("decisions: {error}")))?;
    for decision in &mut decisions {
        decision.same_as = decision.same_as.take().filter(|id| !id.trim().is_empty());
        require_complete(decision)?;
    }
    Ok(TurnResult::Confirmation { decisions })
}

fn require_complete(decision: &Decision) -> Result<()> {
    let id = &decision.finding;
    require(
        !decision.reason.trim().is_empty(),
        &format!("decisions ({id}): give the reason from the files"),
    )?;
    require(
        decision.severity.is_some() || decision.verdict != Tested::Holds,
        &format!("decisions ({id}): give the severity, also when the reported one is right"),
    )?;
    require(
        decision.same_as.is_none() || decision.verdict == Tested::Holds,
        &format!("decisions ({id}): same_as needs verdict holds; a repeated finding holds too"),
    )
}

pub(super) fn decision_line(decision: &Decision) -> String {
    let verdict = match decision.verdict {
        Tested::Holds => "holds",
        Tested::Rejected => "rejected",
        Tested::NotChecked => "not checked",
    };
    let same = decision.same_as.as_ref();
    let same = same.map_or_else(String::new, |other| format!(", same as {other}"));
    format!("{} {verdict}{same}: {}", decision.finding, decision.reason)
}

pub(super) fn require_decisions(decisions: &[Decision], part: &Part) -> Result<()> {
    let listed = part.candidates.join(", ");
    for (index, decision) in decisions.iter().enumerate() {
        let id = &decision.finding;
        require(
            part.candidates.contains(id),
            &format!("decisions: {id} is not a candidate; decide exactly these: {listed}"),
        )?;
        require(
            !decisions[..index].iter().any(|other| &other.finding == id),
            &format!("decisions: {id} has more than one decision; keep one"),
        )?;
        require_earlier(decision, part)?;
        require_no_trifle(decision, part)?;
    }
    let decided = |id: &&String| decisions.iter().any(|entry| &entry.finding == *id);
    let missing = part.candidates.iter().filter(|id| !decided(id));
    let missing: Vec<&str> = missing.map(String::as_str).collect();
    require(
        missing.is_empty(),
        &format!(
            "decisions: no decision for {}; give exactly one per candidate",
            missing.join(", ")
        ),
    )
}

fn require_no_trifle(decision: &Decision, part: &Part) -> Result<()> {
    let trifle = decision.verdict == Tested::Holds && decision.severity == Some(Severity::Low);
    require(
        !(part.no_trifles && trifle),
        &format!(
            "decisions ({}): this review leaves low findings out; reject it and give that as the reason",
            decision.finding
        ),
    )
}

/// The one with the lower number stays, so that two agents who decide at the
/// same time never point their findings at each other.
fn require_earlier(decision: &Decision, part: &Part) -> Result<()> {
    let Some(same) = &decision.same_as else {
        return Ok(());
    };
    let id = &decision.finding;
    require(
        part.known.contains(same) || part.candidates.contains(same),
        &format!(
            "decisions ({id}): same_as is {same}, which is no candidate and no finding listed for you"
        ),
    )?;
    require(
        finding_number(same) < finding_number(id),
        &format!(
            "decisions ({id}): same_as must name a finding with a lower number; say it in {same} instead if that is a candidate"
        ),
    )
}
