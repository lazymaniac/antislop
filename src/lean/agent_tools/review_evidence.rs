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

    pub(in crate::lean) fn check_review_evidence(
        &self,
        conversation: &str,
        turn: &str,
        task: &Task,
        spec: &TaskContract,
        verdict: &tasks::Verdict,
    ) -> Result<()> {
        if crate::lean::tasks::task_review_applies_for_task(
            task,
            spec,
            &format!("reviewer:{}", task.id),
        ) {
            self.check_hygiene_review_evidence(conversation, turn, task, verdict)?;
        }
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
                fixed.scenario == reproduction.scenario,
                &format!("finding {id}: rerun the same reproduction scenario"),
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

    pub(in crate::lean) fn check_hygiene_review_evidence(
        &self,
        _conversation: &str,
        turn: &str,
        task: &Task,
        verdict: &tasks::Verdict,
    ) -> Result<()> {
        if task.round == 0 || task.result.is_none() {
            return Ok(());
        }
        let spec: TaskContract = serde_json::from_value(task.spec.clone())?;
        if !crate::lean::tasks::task_review_applies_for_task(
            task,
            &spec,
            &format!("reviewer:{}", task.id),
        ) {
            return Ok(());
        }
        let bundle = self
            .store
            .task_review_bundle_for_turn(turn)?
            .ok_or_else(|| crate::invalid("H001–H004: missing exact runtime hygiene bundle"))?;
        require(
            bundle.task_id == task.id
                && bundle.input_generation == task.input_generation
                && bundle.round == task.round
                && bundle.base == task.base.clone().unwrap_or_default()
                && task.result.as_deref() == Some(bundle.result.as_str()),
            "H001–H004: runtime bundle is stale for this reviewer result",
        )?;
        self.check_hygiene_bundle(turn, task, verdict, &bundle)
    }

    /// Revalidate a stored approved verdict against the current runtime
    /// bundle for the task's exact identity, without a reviewer turn. This is
    /// the landing/recovery gate: a legacy verdict with no H coverage, a
    /// verdict whose result moved, or a bundle whose rows are blocked or
    /// unreadable fails here and must not mutate Git.
    pub(in crate::lean) fn validate_current_hygiene_verdict(
        &self,
        task: &Task,
        spec: &TaskContract,
        verdict: &tasks::Verdict,
    ) -> Result<()> {
        if !crate::lean::tasks::task_review_applies_for_task(
            task,
            spec,
            &format!("reviewer:{}", task.id),
        ) {
            return Ok(());
        }
        require(verdict.approved, "H001–H004: verdict is not approved")?;
        require(task.round > 0, "H001–H004: verdict has no review round")?;
        let base = task
            .base
            .as_deref()
            .ok_or_else(|| crate::invalid("H001–H004: approved verdict has no recorded base"))?;
        let result = task
            .result
            .as_deref()
            .ok_or_else(|| crate::invalid("H001–H004: approved verdict has no recorded result"))?;
        let ids = self.store.task_review_bundle_ids_for_current(
            &task.id,
            task.input_generation,
            task.round,
            base,
            result,
        )?;
        require(
            ids.len() == 1,
            "H001–H004: no current runtime hygiene bundle for this approved verdict",
        )?;
        let bundle = self
            .store
            .task_review_bundle(&ids[0], None)?
            .ok_or_else(|| {
                crate::invalid("H001–H004: current runtime hygiene bundle is missing")
            })?;
        require(
            bundle.task_id == task.id
                && bundle.input_generation == task.input_generation
                && bundle.round == task.round
                && bundle.base == base
                && bundle.result == result,
            "H001–H004: runtime bundle is stale for this approved verdict",
        )?;
        let turn = bundle.reviewer_turn.clone();
        self.check_hygiene_bundle(&turn, task, verdict, &bundle)
    }

    /// Fail-closed landing gate for a producer whose acceptance is already
    /// established (e.g. batch producer status APPROVED): an applicable
    /// task must carry a parseable approved verdict with current H-backed
    /// coverage. Missing, unparseable, or non-approved verdicts block.
    pub(in crate::lean) fn require_current_hygiene_verdict(
        &self,
        task: &Task,
        spec: &TaskContract,
    ) -> Result<()> {
        if !crate::lean::tasks::task_review_applies_for_task(
            task,
            spec,
            &format!("reviewer:{}", task.id),
        ) {
            return Ok(());
        }
        let raw = task.verdict.as_ref().ok_or_else(|| {
            crate::invalid("H001–H004: accepted producer has no approved verdict")
        })?;
        let verdict: tasks::Verdict = serde_json::from_value(raw.clone()).map_err(|error| {
            crate::invalid(format!(
                "H001–H004: approved verdict is unparseable: {error}"
            ))
        })?;
        self.validate_current_hygiene_verdict(task, spec, &verdict)
    }

    /// Fail-closed variant for paths that only validate when a verdict is
    /// stored: a present verdict must be parseable, and an approved one
    /// must still carry current H-backed coverage. A missing or
    /// non-approved verdict keeps the caller's existing path.
    pub(in crate::lean) fn validate_stored_hygiene_verdict(
        &self,
        task: &Task,
        spec: &TaskContract,
    ) -> Result<()> {
        if !crate::lean::tasks::task_review_applies_for_task(
            task,
            spec,
            &format!("reviewer:{}", task.id),
        ) {
            return Ok(());
        }
        let Some(raw) = task.verdict.as_ref() else {
            return Ok(());
        };
        let verdict: tasks::Verdict = serde_json::from_value(raw.clone()).map_err(|error| {
            crate::invalid(format!("H001–H004: stored verdict is unparseable: {error}"))
        })?;
        if verdict.approved {
            self.validate_current_hygiene_verdict(task, spec, &verdict)?;
        }
        Ok(())
    }

    fn check_hygiene_bundle(
        &self,
        turn: &str,
        _task: &Task,
        verdict: &tasks::Verdict,
        bundle: &crate::lean::store::ReviewBundle,
    ) -> Result<()> {
        if let Some(row) = bundle
            .captures
            .iter()
            .chain(bundle.sections.iter())
            .find(|row| {
                matches!(
                    row.status.as_str(),
                    "blocked"
                        | "error"
                        | "denied_read"
                        | "non_utf8"
                        | "overflow"
                        | "stale"
                        | "ambiguous"
                )
            })
        {
            return Err(crate::invalid(format!(
                "H001–H004: runtime evidence is {}: {}",
                row.status,
                row.error.clone().unwrap_or_else(|| "no diagnostic".into())
            )));
        }
        for id in crate::lean::tasks::HYGIENE_OBLIGATION_IDS {
            let check = verdict.coverage.get(id).ok_or_else(|| {
                crate::invalid(format!("checks.{id}: missing runtime hygiene check"))
            })?;
            let note = check["note"].as_str().unwrap_or_default().trim();
            require(!note.is_empty(), &format!("checks.{id}.note: required"))?;
            let status = check["status"].as_str().unwrap_or_default();
            require(
                matches!(status, "ok" | "issue" | "blocked" | "n/a"),
                &format!("checks.{id}.status: invalid runtime hygiene status"),
            )?;
            if status == "issue" {
                require(
                    verdict.findings.iter().any(|finding| {
                        finding["check"].as_str() == Some(id)
                            && crate::lean::progress::blocks(finding)
                            && finding["where"]
                                .as_str()
                                .is_some_and(|where_| where_.contains(':') || where_.contains('/'))
                            && finding["issue"]
                                .as_str()
                                .is_some_and(|issue| issue.contains(id))
                    }),
                    &format!(
                        "checks.{id}: issue requires a blocking finding naming {id} at a file:line/path"
                    ),
                )?;
            }
            if status == "n/a" {
                let lower = note.to_ascii_lowercase();
                require(
                    lower.contains("diff")
                        && [
                            "no new code",
                            "no added",
                            "no code",
                            "no change",
                            "empty diff",
                            "nothing added",
                            "no files changed",
                        ]
                        .iter()
                        .any(|phrase| lower.contains(phrase)),
                    &format!("checks.{id}: n/a needs diff proof that there is no new code"),
                )?;
            }
            let evidence = check["evidence"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let evidence_input = evidence.and_then(exact_input_id);
            if let Some(value) = evidence {
                // The evidence field is a citation, not a free-form report.
                // A valid input in the note must not make an arbitrary
                // agent_evidence/task.feedback id in this field authoritative.
                require(
                    value == bundle.id || evidence_input.is_some(),
                    &format!(
                        "checks.{id}: {value} is not a runtime review-input citation; agent_evidence and task.feedback are not authoritative for H001–H004"
                    ),
                )?;
            }
            let mut cited_inputs = input_ids(note);
            if let Some(value) = evidence {
                cited_inputs.extend(input_ids(value));
            }
            cited_inputs.sort_unstable();
            cited_inputs.dedup();
            for input in &cited_inputs {
                require(
                    self.store
                        .task_review_input_belongs_to_bundle(turn, &bundle.id, input)?,
                    &format!("checks.{id}.evidence: {input} is not bound to this reviewer bundle"),
                )?;
            }
            let bundle_citation = evidence == Some(bundle.id.as_str()) || note.contains(&bundle.id);
            if bundle_citation {
                require(
                    note.contains("diff") || note.contains(':') || note.contains('/'),
                    &format!("checks.{id}: bundle citation needs a diff/range or file:line/path"),
                )?;
            }
            if !cited_inputs.is_empty() || evidence_input.is_some() || bundle_citation {
                // Every input-looking citation is checked, not just the first;
                // an additional unbound/ambiguous ID cannot be ignored.
                continue;
            }
            return Err(crate::invalid(format!(
                "checks.{id}: missing evidence citation to the runtime bundle or an exact review input"
            )));
        }
        Ok(())
    }
}

fn exact_input_id(text: &str) -> Option<&str> {
    let text = text.trim();
    let ids = input_ids(text);
    (ids.len() == 1 && ids[0] == text).then_some(text)
}

fn input_ids(text: &str) -> Vec<&str> {
    text.split(|character: char| {
        !(character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
    })
    .filter(|token| {
        token
            .strip_prefix("input-")
            .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
    })
    .collect()
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CarryFinding {
    id: String,
    #[serde(rename = "where")]
    location: Option<String>,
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
