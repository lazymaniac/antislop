use super::tool_results::SubmittedPlan;
use super::types::{Selection, TurnResult};
use crate::lean::tasks::{TaskContract, Verdict};
use crate::{Result, require};

impl TurnResult {
    /// How the gateway hands a result over: a plain report as its bare
    /// text, every other result as JSON.
    pub fn encode(&self) -> Result<String> {
        Ok(match self {
            Self::Report {
                text,
                addressed: None,
                audit_response: None,
            } => text.clone(),
            other => serde_json::to_string(other)?,
        })
    }

    /// What a role without a task contract ended its turn with; the inverse
    /// of [`Self::encode`].
    pub fn decode(text: &str) -> Self {
        serde_json::from_str::<Self>(text)
            .ok()
            .filter(|result| {
                !matches!(
                    result,
                    Self::Report {
                        addressed: None,
                        audit_response: None,
                        ..
                    }
                )
            })
            .unwrap_or_else(|| Self::Report {
                text: text.to_owned(),
                addressed: None,
                audit_response: None,
            })
    }

    /// The words of a planning answer and the plan it submitted, if any: its
    /// tasks and the approved tasks it keeps.
    pub fn plan_answer(text: &str) -> (String, Option<SubmittedPlan>) {
        match Self::decode(text) {
            Self::Plan {
                document,
                tasks,
                keep,
                ..
            } => (document, Some((tasks, keep))),
            other => (other.text(), None),
        }
    }

    /// The verdict of a plan, audit or code review; `None` when the reviewer
    /// ended its turn without one.
    pub(crate) fn parse_turn_review(text: &str) -> Option<(String, Verdict)> {
        match Self::decode(text) {
            Self::Review { report, verdict } => Some((report, verdict)),
            _ => None,
        }
    }

    pub fn review_verdict(text: &str) -> Option<Verdict> {
        Self::parse_turn_review(text).map(|(_, verdict)| verdict)
    }

    /// The comments this answer says it settled.
    pub fn addressed(&self) -> Option<&[u64]> {
        match self {
            Self::Report { addressed, .. } | Self::Plan { addressed, .. } => addressed.as_deref(),
            _ => None,
        }
    }

    pub fn validate_task(&self, spec: &TaskContract, reviewer: bool) -> Result<()> {
        let obligations = crate::lean::tasks::obligations(spec);
        self.validate_task_with_obligations(spec, reviewer, &obligations)
    }

    /// Validate against the obligations for this database task and role,
    /// derived with [`crate::lean::tasks::task_review_obligations_for_turn`]
    /// for reviewers. Runtime-owned H checks appear only for an applicable
    /// independent code review with a result; workers and every other
    /// review role keep the authored obligation set.
    pub fn validate_task_for_task(
        &self,
        task: &crate::lean::store::Task,
        spec: &TaskContract,
        role: &str,
    ) -> Result<()> {
        let reviewer = crate::lean::task_role(role).is_some_and(|(_, reviewer)| reviewer);
        let obligations = if reviewer {
            crate::lean::tasks::task_review_obligations_for_turn(task, spec, role)?
        } else {
            crate::lean::tasks::obligations(spec)
        };
        self.validate_task_with_obligations(spec, reviewer, &obligations)
    }

    /// Validate against the exact obligations rendered into this reviewer
    /// turn. Runtime-owned H checks are included only for an applicable task
    /// review; workers and legacy callers keep the authored obligation set.
    pub fn validate_task_with_obligations(
        &self,
        spec: &TaskContract,
        reviewer: bool,
        obligations: &[(String, String)],
    ) -> Result<()> {
        require(
            serde_json::to_vec(self)?.len() <= 256 * 1024,
            "result exceeds 256 KiB; keep the report compact and reference task artifacts",
        )?;
        self.validate_task_shape(spec, reviewer, obligations)
    }

    fn validate_task_shape(
        &self,
        spec: &TaskContract,
        reviewer: bool,
        obligations: &[(String, String)],
    ) -> Result<()> {
        match self {
            Self::Completed {
                summary,
                report,
                commit_message,
                selection,
            } if !reviewer => {
                validate_completion(summary, report, commit_message, selection.as_ref(), spec)
            }
            Self::Blocked {
                report,
                resume_condition,
            } if !reviewer => {
                require(!report.trim().is_empty(), "report: required")?;
                require(
                    !resume_condition.trim().is_empty(),
                    "resume_condition: required",
                )
            }
            Self::Review { report, verdict } if reviewer => {
                validate_review_with_obligations(report, verdict, obligations)
            }
            Self::NeedsInput {
                request,
                checkpoint,
            } => validate_waiting(request, checkpoint),
            _ => invalid_task_result(reviewer),
        }
    }

    /// The words of this result as the conversation shows them.
    pub fn text(&self) -> String {
        match self {
            Self::Report { text, .. }
            | Self::Plan { document: text, .. }
            | Self::Requirements { markdown: text, .. } => text.clone(),
            Self::Completed { report, .. } | Self::Review { report, .. } => report.clone(),
            Self::Blocked {
                report,
                resume_condition,
            } => format!("{report}\n\nResume when: {resume_condition}"),
            Self::NeedsInput { checkpoint, .. } => checkpoint.clone(),
            Self::Question { question } => question.transcript(),
        }
    }
}

fn validate_completion(
    summary: &str,
    report: &str,
    commit_message: &str,
    selection: Option<&Selection>,
    spec: &TaskContract,
) -> Result<()> {
    require(
        !summary.trim().is_empty() && !report.trim().is_empty(),
        "summary and report: required",
    )?;
    match (spec.kind == crate::config::WorkKind::Options, selection) {
        (true, Some(selection)) => selection.validate(),
        (true, None) => Err(crate::Error::Invalid(
            "an options task ends with select, naming the alternatives and the chosen one".into(),
        )),
        (false, Some(_)) => Err(crate::Error::Invalid(
            "select is only for options tasks; end this task with complete".into(),
        )),
        (false, None) => {
            if spec.change_kind().has_delivery() {
                validate_worker_commit_subject(commit_message)
            } else {
                Ok(())
            }
        }
    }
}

pub(crate) fn validate_worker_commit_subject(message: &str) -> Result<()> {
    let line = message.trim();
    let Some((header, summary)) = line.split_once(": ") else {
        return Err(crate::Error::Invalid(
            "commit_message: expected one Conventional Commits header line".into(),
        ));
    };
    let (kind, valid_scope) = match header.split_once('(') {
        Some((kind, scope)) => {
            let scope = scope.strip_suffix(')');
            (
                kind,
                scope.is_some_and(|scope| {
                    !scope.is_empty()
                        && scope
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || b"._/-".contains(&byte))
                }),
            )
        }
        None => (header, true),
    };
    let valid_kind = matches!(
        kind,
        "feat"
            | "fix"
            | "docs"
            | "style"
            | "refactor"
            | "perf"
            | "test"
            | "build"
            | "ci"
            | "chore"
            | "revert"
    );
    crate::require(
        line == message
            && !message.is_empty()
            && !message.contains(['\n', '\r'])
            && !message.chars().any(char::is_control)
            && valid_kind
            && valid_scope
            && !summary.trim().is_empty(),
        "commit_message: expected one line in Conventional Commits format (type: summary or type(scope): summary)",
    )
}

pub(crate) fn validate_session_branch_name(branch: &str) -> Result<()> {
    let trimmed = branch.trim();
    let Some((kind, slug)) = trimmed.split_once('/') else {
        return Err(crate::Error::Invalid(
            "branch: expected conventional branch name in type/short-kebab-slug format (e.g. feat/ui-design-specialist)".into(),
        ));
    };
    let valid_kind = matches!(
        kind,
        "feat"
            | "fix"
            | "docs"
            | "style"
            | "refactor"
            | "perf"
            | "test"
            | "build"
            | "ci"
            | "chore"
            | "revert"
    );
    let valid_slug = !slug.is_empty()
        && slug.len() <= 60
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && !slug.contains("--")
        && slug
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    crate::require(
        trimmed == branch && valid_kind && valid_slug,
        "branch: expected conventional branch name in type/short-kebab-slug format using lowercase ASCII letters, digits, and single hyphens (1-60 chars after the slash), e.g. feat/ui-design-specialist",
    )
}

fn validate_review_with_obligations(
    report: &str,
    verdict: &Verdict,
    obligations: &[(String, String)],
) -> Result<()> {
    require(!report.trim().is_empty(), "report: required")?;
    validate_coverage(verdict, obligations)?;
    validate_findings(verdict, obligations)?;
    validate_hygiene_coverage(verdict, obligations)?;
    for (id, check) in &verdict.coverage {
        if check["status"] == "issue" {
            let related: Vec<_> = verdict
                .findings
                .iter()
                .filter(|finding| finding["check"] == *id)
                .collect();
            require(
                related.is_empty()
                    || related
                        .iter()
                        .any(|finding| crate::lean::progress::blocks(finding)),
                &format!(
                    "checks.{id}: issue blocks acceptance, but its findings are all low. Leave a satisfied check ok for optional advice; if a real contract violation blocks acceptance, describe it with its actual severity."
                ),
            )?;
        }
    }
    validate_complete_coverage(verdict, obligations)?;
    validate_blocking_checks(verdict)?;
    validate_verdict_consistency(verdict)
}

/// A blocking finding, including one carried from an earlier round, keeps its
/// check unsettled, so the checks never read as accepted while the verdict
/// sends the task back.
fn validate_blocking_checks(verdict: &Verdict) -> Result<()> {
    for finding in verdict
        .findings
        .iter()
        .filter(|finding| crate::lean::progress::blocks(finding))
    {
        let Some(check) = finding["check"].as_str() else {
            continue;
        };
        let status = verdict
            .coverage
            .get(check)
            .and_then(|entry| entry["status"].as_str());
        require(
            !matches!(status, Some("ok" | "n/a")),
            &format!(
                "checks.{check}: finding {} is {} but its check is {}; mark the check issue while the finding blocks, or list the finding in resolved once it is fixed",
                finding["id"].as_str().unwrap_or("?"),
                finding["severity"].as_str().unwrap_or("?"),
                status.unwrap_or("?")
            ),
        )?;
    }
    Ok(())
}

/// H001–H004 admission, generic over the bundle: every status needs a
/// nonempty note and a runtime citation (an `input-N` review input, or a
/// bundle citation in the note paired with a diff/range or file:line/path).
/// `n/a` needs diff proof of no new code; `issue` needs a blocking finding
/// naming the H check at a file:line/path. The database-bound check in
/// `agent_tools::review_evidence` additionally verifies the citation is
/// bound to the exact reviewer bundle and that no capture is blocked.
fn validate_hygiene_coverage(verdict: &Verdict, obligations: &[(String, String)]) -> Result<()> {
    for (id, _) in obligations {
        if !crate::lean::tasks::is_hygiene_obligation_id(id) {
            continue;
        }
        let check = verdict.coverage.get(id.as_str()).ok_or_else(|| {
            crate::Error::Invalid(format!("checks.{id}: missing runtime hygiene check"))
        })?;
        let note = check["note"].as_str().unwrap_or_default();
        require(
            !note.trim().is_empty(),
            &format!("checks.{id}.note: required"),
        )?;
        let status = check["status"].as_str().unwrap_or_default();
        require(
            matches!(status, "ok" | "issue" | "blocked" | "n/a"),
            &format!("checks.{id}.status: invalid runtime hygiene status"),
        )?;
        let evidence = check["evidence"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let cited = evidence.is_some_and(has_input_id)
            || has_input_id(note)
            || (note.to_ascii_lowercase().contains("bundle")
                && (note.contains("diff") || note.contains(':') || note.contains('/')));
        require(
            cited,
            &format!(
                "checks.{id}: cite the runtime bundle or an exact review input (input-N) in evidence or note"
            ),
        )?;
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
        if status == "issue" {
            require(
                verdict.findings.iter().any(|finding| {
                    finding["check"].as_str() == Some(id.as_str())
                        && crate::lean::progress::blocks(finding)
                        && finding["where"]
                            .as_str()
                            .is_some_and(|where_| where_.contains(':') || where_.contains('/'))
                        && finding["issue"]
                            .as_str()
                            .is_some_and(|issue| issue.contains(id.as_str()))
                }),
                &format!(
                    "checks.{id}: issue requires a blocking finding naming {id} at a file:line/path"
                ),
            )?;
        }
    }
    Ok(())
}

fn has_input_id(text: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_')))
        .any(|token| {
            token.strip_prefix("input-").is_some_and(|suffix| {
                !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit())
            })
        })
}

fn validate_coverage(verdict: &Verdict, obligations: &[(String, String)]) -> Result<()> {
    require(
        verdict
            .coverage
            .keys()
            .all(|id| obligations.iter().any(|(assigned, _)| assigned == id)),
        "checks: use only the check ids this prompt lists",
    )
}

fn validate_findings(verdict: &Verdict, obligations: &[(String, String)]) -> Result<()> {
    let mut ids = std::collections::BTreeSet::new();
    for finding in &verdict.findings {
        validate_finding(finding, obligations, &mut ids)?;
    }
    Ok(())
}

fn validate_finding(
    finding: &serde_json::Value,
    obligations: &[(String, String)],
    ids: &mut std::collections::BTreeSet<String>,
) -> Result<()> {
    let id = required_finding_id(finding)?;
    validate_finding_fields(finding)?;
    require(ids.insert(id.to_owned()), "findings: duplicate id")?;
    require(
        obligations
            .iter()
            .any(|(check, _)| finding["check"] == *check),
        &format!(
            "findings.check: {} is not one of the check ids this prompt lists; name the check each finding belongs to",
            finding["check"]
        ),
    )
}

fn required_finding_id(finding: &serde_json::Value) -> Result<&str> {
    finding["id"]
        .as_str()
        .filter(|id| !id.is_empty())
        .ok_or_else(|| crate::Error::Invalid("findings: stable id required".into()))
}

fn validate_finding_fields(finding: &serde_json::Value) -> Result<()> {
    require(
        matches!(
            finding["severity"].as_str(),
            Some("critical" | "high" | "medium" | "low")
        ) && finding["issue"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty())
            && finding["where"]
                .as_str()
                .is_some_and(|text| !text.trim().is_empty()),
        "findings: severity, issue and where are required",
    )
}

fn validate_waiting(request: &str, checkpoint: &str) -> Result<()> {
    require(
        !request.trim().is_empty() && !checkpoint.trim().is_empty(),
        "ask a question with ask before waiting for its answer",
    )
}

fn invalid_task_result(reviewer: bool) -> Result<()> {
    let message = if reviewer {
        "a reviewer ends its turn with review or wait_for_answer"
    } else {
        "a worker ends its turn with complete (select for an options task), report_blocker or wait_for_answer"
    };
    Err(crate::Error::Invalid(message.into()))
}

fn validate_complete_coverage(verdict: &Verdict, obligations: &[(String, String)]) -> Result<()> {
    let missing = crate::lean::tasks::unaccounted(verdict, obligations);
    require(
        missing.is_empty(),
        &format!(
            "checks: give a status and note for every listed check; missing: {}",
            missing
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    )
}

fn validate_verdict_consistency(verdict: &Verdict) -> Result<()> {
    require(
        !verdict.approved
            || !verdict.findings.iter().any(|finding| {
                matches!(
                    finding["severity"].as_str(),
                    Some("high" | "medium" | "critical")
                )
            }),
        "verdict: approval contradicts blocking findings",
    )?;
    require(
        !verdict.approved
            || verdict
                .coverage
                .values()
                .all(|assessment| matches!(assessment["status"].as_str(), Some("ok" | "n/a"))),
        "verdict: approval contradicts unsettled checks",
    )
}
