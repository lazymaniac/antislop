use super::tool_results::SubmittedPlan;
use super::types::{Selection, TurnResult};
use crate::lean::names;
use crate::lean::tasks::{TaskContract, Verdict};
use crate::{Error, Result, require};
use std::collections::{HashMap, HashSet};

/// The fields of a reframing, in the order `validated_reframing_fields` returns them.
pub(crate) const REFRAMING_FIELDS: [&str; 5] = [
    "expert_contrast",
    "rawest_material",
    "methods_and_tools",
    "independent_evidence",
    "reframed_request",
];

impl TurnResult {
    /// Every reframing field is required and nonblank; rawest material and
    /// independent evidence may explicitly state that evidence is unavailable.
    pub fn validate_reframing(&self) -> Result<()> {
        self.validated_reframing_fields().map(|_| ())
    }

    pub(crate) fn validated_reframing_fields(&self) -> Result<[&str; 5]> {
        let Self::Reframing {
            expert_contrast,
            rawest_material,
            methods_and_tools,
            independent_evidence,
            reframed_request,
        } = self
        else {
            return Err(Error::Invalid(
                "reframing validation applies only to submit_reframing results".into(),
            ));
        };
        let values = [
            expert_contrast,
            rawest_material,
            methods_and_tools,
            independent_evidence,
            reframed_request,
        ]
        .map(String::as_str);
        for (field, value) in REFRAMING_FIELDS.iter().zip(values) {
            require(!value.trim().is_empty(), &format!("{field}: required"))?;
        }
        Ok(values)
    }

    /// How the gateway hands a result over: a plain report as its bare
    /// text, every other result as JSON.
    pub fn encode(&self) -> Result<String> {
        Ok(match self {
            Self::Report {
                text,
                addressed: None,
                audit_response: None,
                blocker: false,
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
                        blocker: false,
                        ..
                    }
                )
            })
            .unwrap_or_else(|| Self::Report {
                text: text.to_owned(),
                addressed: None,
                audit_response: None,
                blocker: false,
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

    /// Validates a result that carries no review verdict; a reviewer's
    /// `Review` needs `validate_task_with_selection`.
    pub fn validate_task(&self, spec: &TaskContract, reviewer: bool) -> Result<()> {
        self.validate_size(0)?;
        self.validate_task_shape(spec, reviewer)
    }

    /// Validates a reviewer's verdict against the risks selected for its
    /// turn; any other result is validated by `validate_task`.
    pub fn validate_task_with_selection(
        &self,
        spec: &TaskContract,
        reviewer: bool,
        selected_risks: &[(String, String)],
    ) -> Result<()> {
        if matches!(self, Self::Review { .. }) && reviewer {
            let obligations = crate::lean::tasks::task_review_obligations(
                spec,
                &format!("reviewer:{}", spec.id),
                selected_risks,
            )?;
            return self.validate_checks(&obligations);
        }
        self.validate_task(spec, reviewer)
    }

    /// Validates a review against the checks it has to settle; any other
    /// result has none.
    pub fn validate_checks(&self, obligations: &[(String, String)]) -> Result<()> {
        let Self::Review { report, verdict } = self else {
            return Ok(());
        };
        self.validate_size(minimum_coverage_bytes(obligations)?)?;
        validate_review(report, verdict, obligations)
    }

    fn validate_size(&self, mandatory_bytes: usize) -> Result<()> {
        require(
            serde_json::to_vec(self)?
                .len()
                .saturating_sub(mandatory_bytes)
                <= 256 * 1024,
            "result exceeds 256 KiB (excluding minimum mandatory review coverage); keep the report compact and reference task artifacts",
        )
    }

    fn validate_task_shape(&self, spec: &TaskContract, reviewer: bool) -> Result<()> {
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
            | Self::CodeReviewRequest { note: text, .. }
            | Self::Requirements { markdown: text, .. } => text.clone(),
            Self::Reframing {
                reframed_request, ..
            } => reframed_request.clone(),
            Self::Completed { report, .. } | Self::Review { report, .. } => report.clone(),
            Self::Blocked {
                report,
                resume_condition,
            } => format!("{report}\n\nResume when: {resume_condition}"),
            Self::NeedsInput { checkpoint, .. } => checkpoint.clone(),
            Self::Question { question } => question.transcript(),
            Self::CheckReport { .. } | Self::Confirmation { .. } => self.judged_text(),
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
        (true, None) => Err(Error::Invalid(
            "an options task ends with select, naming the alternatives and the chosen one".into(),
        )),
        (false, Some(_)) => Err(Error::Invalid(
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
        return Err(Error::Invalid(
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
        return Err(Error::Invalid(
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
        && !slug.starts_with('-')
        && !slug.ends_with('-')
        && !slug.contains("--")
        && slug
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
    crate::require(
        trimmed == branch && branch.len() <= names::MAX && valid_kind && valid_slug,
        "branch: expected conventional branch name in type/short-kebab-slug format using lowercase ASCII letters, digits, and single hyphens (at most 64 bytes including the type), e.g. feat/ui-design-specialist",
    )
}

/// Account for the smallest valid coverage object required by the trusted
/// obligations. Additional note bytes, fields and findings consume the
/// ordinary result budget. The omitted empty coverage field contributes no
/// bytes, so include its serialized field name and separator.
fn minimum_coverage_bytes(obligations: &[(String, String)]) -> Result<usize> {
    let minimal = serde_json::json!({"status": "ok", "note": "x"});
    let coverage: std::collections::BTreeMap<_, _> = obligations
        .iter()
        .map(|(id, _)| (id.as_str(), &minimal))
        .collect();
    Ok(serde_json::to_vec(&coverage)?.len() + ",\"coverage\":".len())
}

fn validate_review(
    report: &str,
    verdict: &Verdict,
    obligations: &[(String, String)],
) -> Result<()> {
    require(!report.trim().is_empty(), "report: required")?;
    let assigned: HashSet<&str> = obligations.iter().map(|(id, _)| id.as_str()).collect();
    validate_coverage(verdict, &assigned)?;
    validate_findings(verdict, &assigned)?;
    let blocking_by_check = blocking_by_check(&verdict.findings);
    for (id, check) in &verdict.coverage {
        if check["status"] == "issue" {
            require(
                blocking_by_check.get(id.as_str()) != Some(&false),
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

/// For each check that has findings, whether any of them blocks.
fn blocking_by_check(findings: &[serde_json::Value]) -> HashMap<&str, bool> {
    let mut checks = HashMap::new();
    for finding in findings {
        if let Some(check) = finding["check"].as_str() {
            *checks.entry(check).or_default() |= crate::lean::progress::blocks(finding);
        }
    }
    checks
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

fn validate_coverage(verdict: &Verdict, assigned: &HashSet<&str>) -> Result<()> {
    require(
        verdict
            .coverage
            .keys()
            .all(|id| assigned.contains(id.as_str())),
        "checks: use only the check ids this prompt lists",
    )
}

fn validate_findings(verdict: &Verdict, assigned: &HashSet<&str>) -> Result<()> {
    let mut ids = std::collections::BTreeSet::new();
    for finding in &verdict.findings {
        validate_finding(finding, assigned, &mut ids)?;
    }
    Ok(())
}

fn validate_finding(
    finding: &serde_json::Value,
    assigned: &HashSet<&str>,
    ids: &mut std::collections::BTreeSet<String>,
) -> Result<()> {
    let id = required_finding_id(finding)?;
    validate_finding_fields(finding)?;
    require(ids.insert(id.to_owned()), "findings: duplicate id")?;
    require(
        finding["check"]
            .as_str()
            .is_some_and(|check| assigned.contains(check)),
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
        .ok_or_else(|| Error::Invalid("findings: stable id required".into()))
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
    Err(Error::Invalid(message.into()))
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
