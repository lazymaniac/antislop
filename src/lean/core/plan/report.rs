use super::review::ReviewRecovery;
use crate::lean::core::task::feedback_helpers::review_json;
use crate::lean::prompts;
use crate::lean::store::{Event, InterruptionClaim};
use crate::lean::turn_result::TurnResult;
use crate::lean::*;

const CANCELLED_AUDIT: &str = "final audit cancelled; retry the audit to finish this session";

type AuditOutcome = std::result::Result<(String, Verdict), String>;

enum AuditRecovery {
    Saved(Event),
    Committed {
        origin: String,
        report: String,
        verdict: Verdict,
    },
    Run(Option<ReviewRecovery>),
}

impl Core {
    /// The finished plan's results, and an independent audit of whether they
    /// deliver the user's request, for the orchestrator to answer the user.
    pub fn plan_report(
        self: &Arc<Self>,
        conversation: &str,
        plan_id: &str,
        cancel: &AtomicBool,
    ) -> Result<String> {
        Ok(self
            .finished_plan_report_with_mode(conversation, plan_id, cancel, false)?
            .0)
    }

    pub(in crate::lean) fn finished_plan_report(
        self: &Arc<Self>,
        conversation: &str,
        plan_id: &str,
        cancel: &AtomicBool,
    ) -> Result<(String, Option<u64>)> {
        self.finished_plan_report_with_mode(conversation, plan_id, cancel, true)
    }

    fn finished_plan_report_with_mode(
        self: &Arc<Self>,
        conversation: &str,
        plan_id: &str,
        cancel: &AtomicBool,
        automatic: bool,
    ) -> Result<(String, Option<u64>)> {
        let tasks = self.store.plan(plan_id)?;
        let team = self.store.team(conversation)?;
        let code_review = team == tasks::Team::CodeReview;
        let results = task_results(&self.store, &tasks)?;
        if team == tasks::Team::NoQualityGates {
            if let Some(claim) = self.pending_review_claim(conversation, "queued_audit")? {
                self.retire_review_claim(&claim, "the selected rigor runs no quality gates")?;
            }
            if automatic {
                self.store
                    .settle_final_audit_interruptions(conversation, plan_id, None)?;
            }
            return Ok((report_intro(&results), None));
        }
        let mut text = if code_review {
            format!(prompts::template!(PLAN_REPORT), results = results)
        } else {
            report_intro(&results)
        };
        let audit = if cancel.load(Ordering::SeqCst) {
            None
        } else {
            Some(self.append_plan_audit(
                PlanAuditInput {
                    conversation,
                    plan_id,
                    cancel,
                    tasks: &tasks,
                    results: &results,
                    automatic,
                },
                &mut text,
            )?)
        };
        Ok((text, audit))
    }

    fn append_plan_audit(
        self: &Arc<Self>,
        input: PlanAuditInput<'_>,
        text: &mut String,
    ) -> Result<u64> {
        if self.fenced() {
            return Ok(0);
        }
        let binding = self.final_audit_binding(input.conversation, input.plan_id)?;
        let recovery = if input.automatic {
            self.recover_automatic_audit(input.conversation, input.plan_id, &binding)?
        } else {
            self.recover_queued_audit(input.conversation, input.plan_id, &binding)?
        };
        let mut recorded = None;
        let (audit, origin) = match recovery {
            AuditRecovery::Saved(event) => {
                self.store.settle_final_audit_interruptions(
                    input.conversation,
                    input.plan_id,
                    None,
                )?;
                let approved = event.payload["error"]
                    .is_null()
                    .then(|| event.payload["approved"] == true);
                append_audit_summary(text, approved, event.seq);
                return Ok(event.seq);
            }
            AuditRecovery::Committed {
                origin,
                report,
                verdict,
            } => {
                recorded = (!input.automatic).then(|| origin.clone());
                (Ok((report, verdict)), Some(origin))
            }
            AuditRecovery::Run(recovery) => {
                let origin = recovery.as_ref().map(|item| item.origin.clone());
                (self.run_report_audit(&input, &binding, recovery)?, origin)
            }
        };
        let audit_ref = self.record_plan_audit(&input, &binding, origin.as_deref(), audit, text)?;
        if let Some(origin) = recorded
            && !self.fenced()
        {
            self.store.complete_committed_turn(&origin, true)?;
        }
        Ok(audit_ref)
    }

    fn recover_queued_audit(
        &self,
        conversation: &str,
        plan_id: &str,
        binding: &str,
    ) -> Result<AuditRecovery> {
        let Some(claim) = self.pending_review_claim(conversation, "queued_audit")? else {
            return Ok(AuditRecovery::Run(None));
        };
        if claim.owner_id != plan_id {
            self.retire_review_claim(&claim, "the audited plan was replaced")?;
            return Ok(AuditRecovery::Run(None));
        }
        if claim.binding.as_deref() == Some(binding) {
            let recovery = self.resume_interrupted_audit(&claim)?;
            if matches!(recovery, AuditRecovery::Run(_))
                && self.has_uncovered_requests(&claim, AUDITOR)?
            {
                self.retire_review_claim(&claim, "a new audit was requested since it started")?;
                return Ok(AuditRecovery::Run(None));
            }
            return Ok(recovery);
        }
        self.notice(
            conversation,
            "Starting a new auditor session for the current valid scope: plan, scope or integrated files changed since the interrupted audit started",
        );
        Ok(AuditRecovery::Run(None))
    }

    fn recover_automatic_audit(
        &self,
        conversation: &str,
        plan_id: &str,
        binding: &str,
    ) -> Result<AuditRecovery> {
        let unpublished = self
            .store
            .unpublished_automatic_plan_audit(conversation, plan_id)?;
        if let Some(event) = unpublished
            .as_ref()
            .filter(|event| event.payload["binding"].as_str() == Some(binding))
        {
            return Ok(AuditRecovery::Saved(event.clone()));
        }
        let claim = self
            .store
            .pending_workflow_interruption("audit", plan_id)?
            .filter(|claim| claim.conversation_id == conversation);
        if let Some(claim) = claim
            .as_ref()
            .filter(|claim| claim.binding.as_deref() == Some(binding))
        {
            return self.resume_interrupted_audit(claim);
        }
        if unpublished.is_some() || claim.is_some_and(|claim| claim.origin_turn_id.is_some()) {
            self.notice(
                conversation,
                "Starting a new auditor session for the current valid scope: plan, scope or integrated files changed since the previous final audit started",
            );
        }
        Ok(AuditRecovery::Run(None))
    }

    fn resume_interrupted_audit(&self, claim: &InterruptionClaim) -> Result<AuditRecovery> {
        let Some(recovery) = ReviewRecovery::of(claim) else {
            return Ok(AuditRecovery::Run(None));
        };
        Ok(match self.store.turn_result(&recovery.origin)? {
            Some(TurnResult::Review { report, verdict }) => AuditRecovery::Committed {
                origin: recovery.origin,
                report,
                verdict,
            },
            _ => AuditRecovery::Run(Some(recovery)),
        })
    }

    fn record_plan_audit(
        &self,
        input: &PlanAuditInput<'_>,
        binding: &str,
        origin: Option<&str>,
        mut audit: AuditOutcome,
        text: &mut String,
    ) -> Result<u64> {
        if self.fenced() {
            return Ok(0);
        }
        let code_review = self.store.team(input.conversation)? == tasks::Team::CodeReview;
        let audit_report = audit.as_ref().ok().map(|(report, _)| report.clone());
        let source = self.locks.source(input.conversation);
        let _source = source.lock().expect("conversation source scope");
        let _graph = self.locks.graph();
        let _integration = self.locks.integration();
        if self.fenced() {
            return Ok(0);
        }
        let cancelled = input.cancel.load(Ordering::SeqCst);
        if cancelled {
            let reason = self
                .store
                .last_turn(input.conversation, AUDITOR)?
                .and_then(|turn| turn.error)
                .unwrap_or_else(|| CANCELLED_AUDIT.into());
            audit = Err(reason);
        } else if self.final_audit_binding(input.conversation, input.plan_id)? != binding {
            audit=Err("plan, scope or integrated files changed during final audit; audit the current result again".into());
        }
        if self.fenced() {
            return Ok(0);
        }
        let mut verdict = audit.map(|(_, verdict)| verdict);
        apply_audit_gates(&mut verdict, input.tasks);
        let audit_ref = self.persist_plan_audit(
            input.conversation,
            input.plan_id,
            binding,
            code_review,
            input.automatic,
            audit_report.as_deref(),
            &verdict,
            cancelled,
        )?;
        if input.automatic {
            self.store.settle_final_audit_interruptions(
                input.conversation,
                input.plan_id,
                origin,
            )?;
        }
        let approved = verdict.as_ref().ok().map(|verdict| verdict.approved);
        append_audit_summary(text, approved, audit_ref);
        Ok(audit_ref)
    }

    pub(in crate::lean) fn retire_unfinished_audit(&self, conversation: &str) -> Result<()> {
        let Some(plan) = self.unfinished_final_audit_plan(conversation)? else {
            return Ok(());
        };
        let unpublished = self
            .store
            .unpublished_automatic_plan_audit(conversation, &plan)?;
        let claim = self.store.pending_workflow_interruption("audit", &plan)?;
        let saved = |key: &str| {
            unpublished
                .as_ref()
                .and_then(|event| event.payload[key].as_str())
        };
        let retained_binding = saved("binding")
            .or_else(|| claim.as_ref().and_then(|claim| claim.binding.as_deref()))
            .unwrap_or_default();
        self.persist_plan_audit(
            conversation,
            &plan,
            retained_binding,
            self.store.team(conversation)? == tasks::Team::CodeReview,
            true,
            saved("report"),
            &Err(CANCELLED_AUDIT.into()),
            true,
        )?;
        Ok(())
    }

    pub(in crate::lean) fn unfinished_final_audit_plan(
        &self,
        conversation: &str,
    ) -> Result<Option<String>> {
        let Some(plan) = self.store.accepted_plan(conversation)? else {
            return Ok(None);
        };
        if !self.final_audit_due(&plan)? {
            return Ok(None);
        }
        let interrupted = self
            .store
            .pending_workflow_interruption("audit", &plan)?
            .is_some_and(|claim| claim.conversation_id == conversation);
        let unpublished = !interrupted
            && self.store.team(conversation)? != tasks::Team::NoQualityGates
            && self
                .store
                .unpublished_automatic_plan_audit(conversation, &plan)?
                .is_some();
        Ok((interrupted || unpublished).then_some(plan))
    }

    pub(in crate::lean) fn unfinished_plan_report_wake(&self, conversation: &str) -> Result<bool> {
        let Some(plan) = self.store.accepted_plan(conversation)? else {
            return Ok(false);
        };
        let unreplied = self
            .store
            .plan_report_handoff(conversation, i64::MAX as u64)?
            .is_some_and(|(handoff, replied)| !replied && handoff.plan == plan);
        Ok(unreplied && self.unanswered(conversation)?.is_some())
    }

    #[allow(clippy::too_many_arguments)]
    fn persist_plan_audit(
        &self,
        conversation: &str,
        plan_id: &str,
        binding: &str,
        code_review: bool,
        automatic: bool,
        report: Option<&str>,
        verdict: &std::result::Result<Verdict, String>,
        cancelled: bool,
    ) -> Result<u64> {
        let mut payload = review_json(verdict);
        payload["report"] = json!(report);
        payload["code_review"] = json!(code_review);
        payload["automatic"] = json!(automatic);
        payload["cancelled"] = json!(cancelled);
        payload["plan"] = json!(plan_id);
        payload["binding"] = json!(binding);
        self.store
            .append_event(conversation, None, Some(plan_id), "audit", &payload)
    }

    pub(in crate::lean) fn final_audit_binding(
        &self,
        conversation: &str,
        plan: &str,
    ) -> Result<String> {
        let project = PathBuf::from(self.store.conversation(conversation)?.project);
        let specs = self
            .store
            .plan_specs(plan)?
            .into_iter()
            .map(serde_json::from_value::<TaskContract>)
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let files = if git::is_repository(&project) {
            let integrated = self.session_result_fingerprint(conversation, &project)?;
            let artifacts = specs
                .iter()
                .filter(|task| task.delivery == Some(tasks::DeliveryMode::Untracked))
                .flat_map(|task| &task.outputs)
                .map(|path| project.join(path).to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            (
                integrated,
                if artifacts.is_empty() {
                    String::new()
                } else {
                    git::recovery_fingerprint(&project, &artifacts)?
                },
            )
        } else {
            let outputs = specs
                .into_iter()
                .flat_map(|task| task.outputs)
                .collect::<Vec<_>>();
            (
                git::recovery_fingerprint(&project, &outputs)?,
                String::new(),
            )
        };
        Ok(crate::hash(serde_json::to_vec(&(
            self.plan_revision_token(conversation, plan)?,
            files,
        ))?))
    }

    pub(in crate::lean) fn final_audit_current(
        &self,
        conversation: &str,
        plan: &str,
    ) -> Result<bool> {
        let event = self.store.latest_audit_event(conversation)?;
        let Some(event) = event else {
            return Ok(false);
        };
        Ok(event.payload["plan"] == plan
            && event.payload["approved"] == true
            && event.payload["binding"] == self.final_audit_binding(conversation, plan)?)
    }

    fn run_report_audit(
        self: &Arc<Self>,
        input: &PlanAuditInput<'_>,
        binding: &str,
        recovery: Option<ReviewRecovery>,
    ) -> Result<AuditOutcome> {
        let PlanAuditInput {
            conversation,
            plan_id,
            cancel,
            results,
            ..
        } = *input;
        let mut payload = json!({
            "plan": plan_id,
            "binding": binding,
            "results": results,
        });
        if !input.automatic {
            payload["requests"] = json!(self.pending_review_requests(conversation, AUDITOR)?);
        }
        let assignment = store::WorkflowAssignment {
            owner_kind: if input.automatic {
                "audit"
            } else {
                "queued_audit"
            }
            .into(),
            owner_id: plan_id.to_owned(),
            payload: Some(payload.to_string()),
            request_key: None,
            binding: Some(binding.to_owned()),
        };
        let project = PathBuf::from(self.store.conversation(conversation)?.project);
        let integrated = if git::is_repository(&project) {
            self.session_worktree(conversation, &project)?
        } else {
            project.clone()
        };
        let project_text = integrated.to_string_lossy().into_owned();
        let code_review = self.store.team(conversation)? == tasks::Team::CodeReview;
        let mut sources = format!(
            prompts::template!(INTEGRATED_AUDIT_SCOPE),
            scope = self.plan_scope_context(conversation, plan_id)?,
            integrated = integrated.display()
        );
        // The untracked-artifacts sentence applies only to delivery audits
        // integrated elsewhere with a plan task delivering untracked outputs.
        if !code_review && integrated != project {
            let has_untracked = self.store.plan_specs(plan_id)?.iter().any(|spec| {
                matches!(
                    serde_json::from_value::<tasks::DeliveryMode>(spec["delivery"].clone()),
                    Ok(tasks::DeliveryMode::Untracked)
                )
            });
            if has_untracked {
                sources.push_str(&format!(
                    prompts::template!(INTEGRATED_AUDIT_UNTRACKED),
                    project = project.display()
                ));
            }
        }
        // A re-audit of the same plan gets the one-line prior-audit handle;
        // every auditor turn is an independent session with the full prompt.
        let previous = self
            .store
            .latest_audit_event(conversation)?
            .filter(|event| event.plan_id.as_deref() == Some(plan_id))
            .map(|event| {
                format!(
                    prompts::template!(AUDIT_PREVIOUS_AUDIT),
                    prior_ref = event.seq
                )
            })
            .unwrap_or_default();
        self.review_with_assignment(
            conversation,
            AUDITOR,
            Some(plan_id),
            &integrated,
            cancel,
            Some(assignment),
            recovery,
            |_first, request, inputs| {
                let audit_request = if request.is_empty() {
                    sources.clone()
                } else {
                    format!(
                        prompts::template!(AUDIT_NEW_MESSAGES),
                        sources = sources,
                        request = request
                    )
                };
                if code_review {
                    tasks::final_scope_audit_prompt(
                        &project_text,
                        &audit_request,
                        results,
                        &previous,
                        inputs,
                    )
                } else {
                    tasks::render_result_audit(
                        &project_text,
                        &audit_request,
                        results,
                        &previous,
                        inputs,
                    )
                }
            },
        )
        .map(|result| result.map(|outcome| (outcome.report, outcome.verdict)))
    }
}

struct PlanAuditInput<'a> {
    conversation: &'a str,
    plan_id: &'a str,
    cancel: &'a AtomicBool,
    tasks: &'a [Task],
    results: &'a str,
    automatic: bool,
}

fn append_audit_summary(text: &mut String, approved: Option<bool>, audit_ref: u64) {
    let label = match approved {
        Some(true) => "approved",
        Some(false) => prompts::AUDIT_NOT_APPROVED,
        None => "unaudited",
    };
    text.push_str(&format!(
        prompts::template!(PLAN_AUDIT_RESULT),
        label,
        audit_ref = audit_ref
    ));
}

fn task_results(store: &Store, tasks: &[Task]) -> Result<String> {
    tasks
        .iter()
        .map(|task| {
            let summary = match store.task_summary(task) {
                Ok(summary) => summary,
                Err(Error::Sql(rusqlite::Error::QueryReturnedNoRows)) => task.spec["summary"]
                    .as_str()
                    .unwrap_or(crate::lean::prompts::FULL_RESULT_REFERENCE)
                    .to_owned(),
                Err(error) => return Err(error),
            };
            Ok(task_result(task, &summary))
        })
        .collect()
}

fn report_intro(results: &str) -> String {
    format!(prompts::template!(REPORT_INTRO), results = results)
}

fn task_result(task: &Task, summary: &str) -> String {
    let findings = task_findings(task);
    format!(
        prompts::template!(TASK_RESULT),
        task.spec["id"].as_str().unwrap_or_default(),
        task.spec["title"].as_str().unwrap_or_default(),
        task.status,
        task.round,
        summary,
        task.id,
        task.id,
        findings = findings
    )
}

fn task_findings(task: &Task) -> String {
    if task.status == status::APPROVED {
        return "none".into();
    }
    let Some(verdict) = task
        .verdict
        .as_ref()
        .and_then(|value| serde_json::from_value::<Verdict>(value.clone()).ok())
    else {
        return format!(prompts::template!(UNAPPROVED_TASK_RESULT), task.status);
    };
    if verdict.approved {
        format!(
            prompts::template!(APPROVED_WORKTREE_UNFINISHED_TASK),
            task.status
        )
    } else {
        let text = tasks::findings_text(&verdict.findings);
        if text.is_empty() { "none".into() } else { text }
    }
}

fn apply_audit_gates(audit: &mut std::result::Result<Verdict, String>, tasks: &[Task]) {
    if let Ok(verdict) = audit
        && verdict.approved
        && tasks.iter().any(|task| task.status != status::APPROVED)
    {
        verdict.approved = false;
        verdict.findings.push(json!({
            "severity":"high",
            "issue":format!("Tasks in plan were not approved: {}", unapproved_task_ids(tasks)),
            "where":"plan"
        }));
    }
}

fn unapproved_task_ids(tasks: &[Task]) -> String {
    tasks
        .iter()
        .filter(|task| task.status != status::APPROVED)
        .map(|task| {
            format!(
                "{}: {}",
                task.spec["id"].as_str().unwrap_or(&task.id),
                task.status
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_final_audit_persists_its_own_report_and_verdict() {
        for code_review in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let project = dir.path().join("project");
            std::fs::create_dir(&project).unwrap();
            let config =
                Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
            let core = Core::open(&dir.path().join("state"), config).unwrap();
            let conversation = core
                .store
                .create_conversation(project.to_str().unwrap())
                .unwrap()
                .id;
            core.store
                .select_team(
                    &conversation,
                    if code_review {
                        tasks::Team::CodeReview
                    } else {
                        tasks::Team::Feature
                    },
                    "Audit run",
                )
                .unwrap();
            let tasks = core
            .store
            .add_plan(
                &conversation,
                &[json!({
                    "id":"review",
                    "title":"Review candidate",
                    "goal":"Inspect the candidate",
                    "kind":"code_review",
                    "change_kind":"none",
                    "acceptance_criteria":[{"id":"C1","text":"Findings are supported by evidence"}]
                })],
            )
            .unwrap();
            let plan_id = &tasks[0].plan_id;
            let report = "Scope: src/lib.rs:1-80\nVerdict: no confirmed findings";
            let verdict = Ok(Verdict {
                approved: false,
                findings: vec![json!({
                    "severity":"medium",
                    "issue":"Input X causes Y",
                    "where":"src/lib.rs:42"
                })],
                coverage: serde_json::Map::new(),
                resolved: vec![],
                resolution_evidence: Default::default(),
            });

            core.persist_plan_audit(
                &conversation,
                plan_id,
                "binding-123",
                code_review,
                true,
                Some(report),
                &verdict,
                false,
            )
            .unwrap();

            let event = core
                .store
                .latest_audit_event(&conversation)
                .unwrap()
                .expect("final audit event was persisted");
            assert_eq!(event.kind, "audit");
            assert_eq!(event.plan_id.as_deref(), Some(plan_id.as_str()));
            assert_eq!(event.payload["plan"], json!(plan_id));
            assert_eq!(event.payload["binding"], "binding-123");
            assert_eq!(event.payload["report"], report);
            assert_eq!(event.payload["approved"], false);
            assert_eq!(event.payload["findings"][0]["issue"], "Input X causes Y");
            assert_eq!(event.payload["findings"][0]["where"], "src/lib.rs:42");
        }
    }

    #[test]
    fn no_quality_gates_plan_report_does_not_start_or_append_a_final_audit() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&dir.path().join("state"), config).unwrap();
        let conversation = core
            .store
            .create_conversation(project.to_str().unwrap())
            .unwrap()
            .id;
        core.store
            .select_team(
                &conversation,
                tasks::Team::NoQualityGates,
                "No quality pipeline",
            )
            .unwrap();
        let tasks = core
            .store
            .add_plan(
                &conversation,
                &[json!({
                    "id":"implementation",
                    "title":"Implement requested change",
                    "goal":"Make the requested change",
                    "kind":"implementation",
                    "change_kind":"code",
                    "acceptance_criteria":[{"id":"C1","text":"The requested behavior is present"}]
                })],
            )
            .unwrap();
        let report = core
            .plan_report(&conversation, &tasks[0].plan_id, &AtomicBool::new(false))
            .unwrap();
        assert!(report.contains("Results of each task follow"));
        assert!(!report.contains("Independent audit"));
        assert!(
            core.store
                .latest_audit_event(&conversation)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn an_audit_is_current_only_for_the_same_scope_plan_and_integrated_files() {
        for git_project in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let project = dir.path().join("project");
            std::fs::create_dir(&project).unwrap();
            if git_project {
                git::ok(&project, &["init", "--quiet", "--initial-branch=main"]).unwrap();
            }
            std::fs::write(project.join("result.txt"), "accepted result").unwrap();
            if git_project {
                git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
            }
            std::fs::write(project.join("report.md"), "accepted artifact").unwrap();
            let config =
                Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
            let core = Core::open(&dir.path().join("state"), config).unwrap();
            let conversation = core
                .store
                .create_conversation(project.to_str().unwrap())
                .unwrap()
                .id;
            let tasks=core.store.add_plan(&conversation,&[json!({"id":"deliver","title":"Deliver","goal":"Deliver the result","outputs":["result.txt"],"kind":"analysis","change_kind":"none","acceptance_criteria":[{"id":"C1","text":"Result contains the accepted text"}]}), json!({"id":"report","title":"Report","goal":"Deliver the report","kind":"writing","change_kind":"artifact","delivery":"untracked","outputs":["report.md"],"acceptance_criteria":[{"id":"C1","text":"Report matches the accepted artifact"}]})]).unwrap();
            let plan = &tasks[0].plan_id;
            let integrated = if git_project {
                core.session_worktree(&conversation, &project).unwrap()
            } else {
                project.clone()
            };
            let scope = core
                .store
                .create_scope(&conversation, "Deliver the accepted text")
                .unwrap();
            core.store
                .bind_plan_scope(&conversation, plan, &scope.id)
                .unwrap();
            assert!(!core.final_audit_current(&conversation, plan).unwrap());
            let binding = core.final_audit_binding(&conversation, plan).unwrap();
            core.store
                .append_event(
                    &conversation,
                    None,
                    Some(plan),
                    "audit",
                    &json!({"plan":plan,"approved":true,"binding":binding}),
                )
                .unwrap();
            assert!(core.final_audit_current(&conversation, plan).unwrap());
            std::fs::write(integrated.join("result.txt"), "different result").unwrap();
            assert!(!core.final_audit_current(&conversation, plan).unwrap());
            std::fs::write(integrated.join("result.txt"), "accepted result").unwrap();
            assert!(core.final_audit_current(&conversation, plan).unwrap());
            std::fs::write(project.join("report.md"), "changed artifact").unwrap();
            assert!(!core.final_audit_current(&conversation, plan).unwrap());
            std::fs::write(project.join("report.md"), "accepted artifact").unwrap();
            assert!(core.final_audit_current(&conversation, plan).unwrap());
            if git_project {
                std::fs::write(project.join("result.txt"), "separate user edit").unwrap();
                assert!(
                    core.final_audit_current(&conversation, plan).unwrap(),
                    "the audit observes the session result, not the user's primary checkout"
                );
            }
            let replacement = core
                .store
                .create_scope(&conversation, "Changed acceptance scope")
                .unwrap();
            core.store
                .db()
                .execute(
                    "UPDATE plan_heads SET revision=revision+1 WHERE plan_id=?1",
                    [plan],
                )
                .unwrap();
            core.store
                .bind_plan_scope(&conversation, plan, &replacement.id)
                .unwrap();
            assert!(!core.final_audit_current(&conversation, plan).unwrap());
        }
    }
}
