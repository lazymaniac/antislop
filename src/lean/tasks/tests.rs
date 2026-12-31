use super::*;
use serde_json::json;

mod artifact_paths;

fn verdict_with(coverage: serde_json::Map<String, serde_json::Value>) -> Verdict {
    Verdict {
        resolved: Vec::new(),
        resolution_evidence: Default::default(),
        approved: false,
        findings: vec![],
        coverage,
    }
}

fn default_gates(tasks: Vec<TaskContract>) -> Vec<TaskContract> {
    with_gates(tasks, &AgentSet::default(), &Default::default())
}

/// A plan as `submit_plan` receives it, checked as the tool checks it.
fn submitted(plan: serde_json::Value) -> crate::Result<Vec<TaskContract>> {
    let tasks: Vec<PlannedTask> = serde_json::from_value(plan["tasks"].clone())?;
    let specs = planned_graph(tasks)?;
    validate(&specs)?;
    Ok(specs)
}

mod card_outcomes;
mod coverage;
mod hygiene_obligations;
mod options_and_gates;
mod own_agents;
mod parsing_and_validation;
mod plans_and_messages;
mod requirements_and_graph;
mod verdicts_and_bounds;
