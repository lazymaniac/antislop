//! Reproduced findings stay open until there is a matching passing observation,
//! or, for a task without delivery, until the reviewer resolves them.
use super::*;
use crate::lean::tasks::ScenarioEvidence;
use std::collections::BTreeMap;

impl Core {
    pub(super) fn carry_review_findings(
        &self,
        conversation: &str,
        role: &str,
        turn: &str,
        verdict: &mut tasks::Verdict,
        requested: &Value,
    ) -> Result<()> {
        if requested.is_null() {
            return Ok(());
        }
        let requested: Vec<CarryFinding> = serde_json::from_value(requested.clone())?;
        if requested.is_empty() {
            return Ok(());
        }
        let (task_id, _) = task_role(role)
            .filter(|(_, reviewer)| *reviewer)
            .ok_or_else(|| crate::invalid("carry_findings requires a task reviewer"))?;
        let task = self
            .store
            .task_by_id(task_id)?
            .ok_or_else(|| crate::invalid("task no longer exists"))?;
        let (_, previous) = self
            .store
            .previous_task_review(conversation, &task, turn)?
            .ok_or_else(|| {
                crate::invalid("carry_findings: no earlier review of these task inputs")
            })?;
        let disposed = self.store.disposed_findings(&task)?;
        for carry in requested {
            require(
                !disposed.contains(&carry.id),
                "carry_findings: this finding already has an approved disposition",
            )?;
            let mut entry = previous
                .findings
                .iter()
                .find(|finding| finding["id"] == carry.id)
                .cloned()
                .ok_or_else(|| {
                    crate::invalid(format!("carry_findings: unknown open id {}", carry.id))
                })?;
            require(
                !verdict.resolved.contains(&carry.id)
                    && !verdict
                        .findings
                        .iter()
                        .any(|finding| finding["id"] == carry.id),
                &format!(
                    "finding {} cannot be carried more than once or both carried and resolved",
                    carry.id
                ),
            )?;
            if let Some(location) = carry.location {
                require(
                    !location.trim().is_empty(),
                    "carry_findings.where must be nonempty",
                )?;
                entry["where"] = json!(location);
            }
            verdict.approved &= !progress::blocks(&entry);
            verdict.findings.push(entry);
        }
        Ok(())
    }

    /// Only an earlier reproduced finding needs evidence of its fix; evidence
    /// attached to any other resolved item is dropped instead of refused.
    pub(super) fn keep_required_resolution_evidence(
        &self,
        conversation: &str,
        role: &str,
        turn: &str,
        verdict: &mut tasks::Verdict,
    ) -> Result<()> {
        if verdict.resolution_evidence.is_empty() {
            return Ok(());
        }
        let Some((task_id, true)) = task_role(role) else {
            return Ok(());
        };
        let Some(task) = self.store.task_by_id(task_id)? else {
            return Ok(());
        };
        let previous = self.store.previous_task_review(conversation, &task, turn)?;
        let previous = reproduced_findings(
            previous
                .as_ref()
                .map_or(&[], |(_, verdict)| verdict.findings.as_slice()),
        )?;
        let disposed = self.store.disposed_findings(&task)?;
        verdict
            .resolution_evidence
            .retain(|id, _| previous.contains_key(id.as_str()) && !disposed.contains(id));
        Ok(())
    }

    pub(super) fn check_review_evidence(
        &self,
        conversation: &str,
        turn: &str,
        task: &Task,
        spec: &TaskContract,
        verdict: &tasks::Verdict,
    ) -> Result<()> {
        // Preserve open findings across coordination and cancelled rounds.
        let previous = self.store.previous_task_review(conversation, task, turn)?;
        let mut previous = reproduced_findings(
            previous
                .as_ref()
                .map_or(&[], |(_, verdict)| verdict.findings.as_slice()),
        )?;
        let disposed = self.store.disposed_findings(task)?;
        previous.retain(|id, _| !disposed.contains(*id));
        let current = reproduced_findings(&verdict.findings)?;
        require(
            current.keys().all(|id| !disposed.contains(*id)),
            "a reproduced ID already has an approved disposition; a new finding needs its own location",
        )?;
        let transferred = if verdict.approved {
            self.store.transferred_criteria(task)?
        } else {
            Default::default()
        };
        require(
            verdict
                .resolution_evidence
                .keys()
                .all(|id| previous.contains_key(id.as_str()) && verdict.resolved.contains(id)),
            "resolution_evidence: use only ids of earlier reproduced findings listed in resolved",
        )?;
        if current.is_empty() && previous.is_empty() && transferred.is_empty() {
            return Ok(());
        }
        for criterion in transferred {
            let evidence = verdict
                .coverage
                .get(&criterion)
                .and_then(|check| check["evidence"].as_str())
                .ok_or_else(|| {
                    crate::invalid(format!(
                        "checks.{criterion}.evidence: attach the evidence id for the transferred scenario"
                    ))
                })?;
            self.authorized_evidence(conversation, evidence)?;
        }
        for (id, proof) in &current {
            require(
                !verdict.resolved.iter().any(|fixed| fixed == id),
                &format!("finding {id}: cannot be both reproduced and resolved"),
            )?;
            if previous.get(id) == Some(proof) {
                continue;
            }
            self.authorized_evidence(conversation, &proof.evidence)?;
        }
        for (id, reproduction) in previous {
            if current.get(id) == Some(&reproduction) {
                continue;
            }
            // Without delivery the reviewed tree cannot change, so the same
            // reproduction can never pass; the corrected report closes it.
            if !spec.change_kind().has_delivery() && !verdict.resolution_evidence.contains_key(id) {
                require(
                    verdict.resolved.iter().any(|fixed| fixed == id),
                    &format!(
                        "finding {id} ({}): list it in resolved once the updated report corrects it, or keep it open with carry_findings using its exact ID",
                        reproduction.scenario
                    ),
                )?;
                continue;
            }
            let fixed = verdict.resolution_evidence.get(id).ok_or_else(|| crate::invalid(format!(
                "finding {id} ({}): keep the reproduction open with carry_findings using its exact ID, or provide resolution_evidence with new evidence",
                reproduction.scenario
            )))?;
            require(
                same_scenario(&fixed.scenario, &reproduction.scenario),
                &format!(
                    "finding {id}: resolution_evidence.scenario must repeat the reproduced scenario; rerun it and submit {}",
                    json!({id:{"scenario":reproduction.scenario,"evidence":fixed.evidence}})
                ),
            )?;
            require(
                fixed.evidence != reproduction.evidence,
                &format!(
                    "finding {id}: resolution_evidence must cite new evidence, not the reproduction's"
                ),
            )?;
            self.authorized_evidence(conversation, &fixed.evidence)?;
        }
        Ok(())
    }
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CarryFinding {
    id: String,
    #[serde(rename = "where")]
    location: Option<String>,
}

/// Whitespace and letter case do not change what was reproduced.
fn same_scenario(left: &str, right: &str) -> bool {
    let words = |text: &str| {
        text.split_whitespace()
            .map(str::to_lowercase)
            .collect::<Vec<_>>()
    };
    words(left) == words(right)
}

fn reproduced_findings(findings: &[Value]) -> Result<BTreeMap<&str, ScenarioEvidence>> {
    findings
        .iter()
        .filter(|finding| progress::blocks(finding) && finding["reproduction"].is_object())
        .map(|finding| {
            let id = finding["id"]
                .as_str()
                .ok_or_else(|| crate::invalid("reproduced finding requires an id"))?;
            Ok((id, serde_json::from_value(finding["reproduction"].clone())?))
        })
        .collect()
}
