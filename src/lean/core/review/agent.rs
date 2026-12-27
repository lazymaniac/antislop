//! Explicit user review requests use normal review context and durable delivery.
use crate::lean::core::plan::review::ReviewRecovery;
use crate::lean::store::InterruptionClaim;
use crate::lean::turn_result::TurnResult;
use crate::lean::*;

impl Core {
    pub(in crate::lean) fn resume_agent_reviews(
        self: &Arc<Self>,
        conversation: &str,
    ) -> Result<()> {
        let Some(cancel) = self.register_agent_review(conversation)? else {
            return Ok(());
        };
        self.spawn_agent_review_worker(conversation, cancel);
        Ok(())
    }

    fn register_agent_review(&self, conversation: &str) -> Result<Option<Arc<AtomicBool>>> {
        // Make the active slot visible before deletion can pass its idle check.
        let _lifecycle = self
            .locks
            .session_lifecycle
            .lock()
            .expect("session lifecycle mutex");
        self.store.conversation(conversation)?;
        self.require_accepting()?;
        let mut jobs = self
            .activity
            .agent_reviews
            .lock()
            .expect("agent reviews mutex");
        if jobs.contains_key(conversation) {
            return Ok(None);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        jobs.insert(conversation.into(), cancel.clone());
        Ok(Some(cancel))
    }

    fn spawn_agent_review_worker(self: &Arc<Self>, conversation: &str, cancel: Arc<AtomicBool>) {
        let core = self.clone();
        let conversation = conversation.to_owned();
        thread::spawn(move || {
            git::cancelled_by(&cancel.clone(), || {
                run_review_queue(core, conversation, cancel)
            });
        });
    }

    fn clear_agent_review(&self, conversation: &str) {
        self.activity
            .agent_reviews
            .lock()
            .expect("agent reviews mutex")
            .remove(conversation);
    }
}

fn run_review_queue(core: Arc<Core>, conversation: String, cancel: Arc<AtomicBool>) {
    while let Some(role) = next_review_role(&core, &conversation, &cancel) {
        if let Err(error) = review_mail(&core, &conversation, role, &cancel) {
            core.notice(&conversation, &format!("{role}: {error}"));
            core.clear_agent_review(&conversation);
            break;
        }
    }
}

fn next_review_role(core: &Core, conversation: &str, cancel: &AtomicBool) -> Option<&'static str> {
    let mut jobs = core
        .activity
        .agent_reviews
        .lock()
        .expect("agent reviews mutex");
    let role = [PLAN_REVIEWER, AUDITOR].into_iter().find(|role| {
        !core.park_recovering(conversation, role)
            && (core
                .store
                .pending_mail(conversation, role)
                .is_ok_and(|mail| !mail.is_empty())
                || *role == AUDITOR
                    && unpublished_queued_audit(core, conversation)
                        .is_ok_and(|claim| claim.is_some()))
    });
    if role.is_none() || cancel.load(Ordering::SeqCst) || core.fenced() {
        jobs.remove(conversation);
        return None;
    }
    role
}

fn review_mail(
    core: &Arc<Core>,
    conversation: &str,
    role: &str,
    cancel: &AtomicBool,
) -> Result<()> {
    if role == AUDITOR
        && let Some(claim) = unpublished_queued_audit(core, conversation)?
    {
        return publish_recorded_audit(core, &claim, cancel);
    }
    review_role(core, conversation, role, cancel)?;
    require(
        core.store.pending_mail(conversation, role)?.is_empty(),
        "review did not consume the request; automatic retry disabled",
    )
}

fn review_role(
    core: &Arc<Core>,
    conversation: &str,
    role: &str,
    cancel: &AtomicBool,
) -> Result<()> {
    let tasks = core.store.latest_plan(conversation)?;
    let plan = tasks.first().map(|task| task.plan_id.as_str());
    let project = PathBuf::from(core.store.conversation(conversation)?.project);
    if role == AUDITOR {
        return review_audit(core, conversation, plan, &project, cancel);
    }
    review_plan(core, conversation, role, plan, &tasks, &project, cancel)
}

fn review_audit(
    core: &Arc<Core>,
    conversation: &str,
    plan: Option<&str>,
    project: &Path,
    cancel: &AtomicBool,
) -> Result<()> {
    if let Some(plan) = plan {
        core.plan_report(conversation, plan, cancel)?;
        return Ok(());
    }
    let assignment = queued_assignment(core, conversation, AUDITOR, None, &[])?;
    let recovery = queued_recovery(core, conversation, AUDITOR, &assignment)?;
    core.review_with_assignment(
        conversation,
        AUDITOR,
        None,
        project,
        cancel,
        Some(assignment),
        recovery,
        |_, request, inputs| {
            Ok(tasks::render_no_plan_audit(
                &project.to_string_lossy(),
                request,
                inputs,
            ))
        },
    )?
    .map_err(Error::Invalid)?;
    Ok(())
}

fn review_plan(
    core: &Arc<Core>,
    conversation: &str,
    role: &str,
    plan: Option<&str>,
    tasks: &[Task],
    project: &Path,
    cancel: &AtomicBool,
) -> Result<()> {
    let specs = task_contracts(tasks)?;
    // A manual review receives the same scope and team context as the
    // automatic review of a proposed plan.
    let scope_context = match plan {
        Some(plan) => Some(core.plan_scope_context(conversation, plan)?),
        None => None,
    };
    let team_guidance = core.store.team_guidance(conversation)?;
    let assignment = queued_assignment(core, conversation, role, plan, &specs)?;
    let recovery = queued_recovery(core, conversation, role, &assignment)?;
    core.review_with_assignment(
        conversation,
        role,
        plan,
        project,
        cancel,
        Some(assignment),
        recovery,
        |initial, request, inputs| {
            let request = match &scope_context {
                Some(scope) => format!("{scope}\nNew messages:\n{request}"),
                None => request.to_owned(),
            };
            let mut prompt = tasks::render_candidate_review(
                &project.to_string_lossy(),
                &request,
                &specs,
                initial,
                inputs,
            );
            super::super::plan::proposal::helpers::review::append_team_guidance(
                &mut prompt,
                team_guidance.as_ref(),
            );
            Ok(prompt)
        },
    )?
    .map_err(Error::Invalid)?;
    Ok(())
}

fn publish_recorded_audit(
    core: &Arc<Core>,
    claim: &InterruptionClaim,
    cancel: &AtomicBool,
) -> Result<()> {
    let tasks = core.store.latest_plan(&claim.conversation_id)?;
    if tasks.first().map(|task| &task.plan_id) != Some(&claim.owner_id) {
        return core.retire_review_claim(claim, "the audited plan was replaced");
    }
    let published = core.plan_report(&claim.conversation_id, &claim.owner_id, cancel);
    if !core.fenced() && !cancel.load(Ordering::SeqCst) {
        core.retire_review_claim(claim, "its recorded audit verdict could not be published")?;
    }
    published.map(drop)
}

fn unpublished_queued_audit(core: &Core, conversation: &str) -> Result<Option<InterruptionClaim>> {
    let Some(claim) = core.pending_review_claim(conversation, "queued_audit")? else {
        return Ok(None);
    };
    let Some(origin) = claim.origin_turn_id.as_deref() else {
        return Ok(None);
    };
    let recorded = matches!(
        core.store.turn_result(origin)?,
        Some(TurnResult::Review { .. })
    );
    Ok(recorded.then_some(claim))
}

fn queued_recovery(
    core: &Core,
    conversation: &str,
    role: &str,
    assignment: &store::WorkflowAssignment,
) -> Result<Option<ReviewRecovery>> {
    let Some(claim) = core.pending_review_claim(conversation, &assignment.owner_kind)? else {
        return Ok(None);
    };
    if claim.owner_id == assignment.owner_id && claim.payload == assignment.payload {
        return Ok(ReviewRecovery::of(&claim));
    }
    core.notice(
        conversation,
        &format!("Not continuing the interrupted {role} review; reviewing for the current request instead: the plan, its tasks or the request changed since it started"),
    );
    core.store
        .settle_workflow_interruption(&claim.owner_kind, &claim.owner_id)?;
    Ok(None)
}

fn queued_assignment(
    core: &Core,
    conversation: &str,
    role: &str,
    plan: Option<&str>,
    specs: &[TaskContract],
) -> Result<store::WorkflowAssignment> {
    let requests = core.pending_review_requests(conversation, role)?;
    Ok(store::WorkflowAssignment {
        owner_kind: if role == AUDITOR {
            "queued_audit"
        } else {
            "queued_review"
        }
        .into(),
        owner_id: plan.unwrap_or(conversation).into(),
        payload: Some(
            json!({"role": role, "plan": plan, "specs": specs, "requests": requests}).to_string(),
        ),
        request_key: None,
        binding: None,
    })
}

fn task_contracts(tasks: &[Task]) -> Result<Vec<TaskContract>> {
    tasks
        .iter()
        .map(|task| serde_json::from_value(task.spec.clone()))
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(Error::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delayed_agent_review_registration_cannot_start_after_deletion() {
        let directory = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&directory.path().join("state"), config).unwrap();
        let session = core.store.create_conversation(".").unwrap();

        // Hold the same lifecycle gate as deletion, queue a review resume,
        // then remove the session before allowing registration to continue.
        let lifecycle = core
            .locks
            .session_lifecycle
            .lock()
            .expect("session lifecycle mutex");
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let review_core = Arc::clone(&core);
        let conversation = session.id.clone();
        let review = thread::spawn(move || {
            started_tx.send(()).unwrap();
            review_core.resume_agent_reviews(&conversation)
        });
        started_rx.recv().unwrap();

        core.store.delete_session(&session.id).unwrap();
        drop(lifecycle);
        let error = review.join().unwrap().unwrap_err().to_string();

        assert!(error.contains("no conversation"), "{error}");
        assert!(core.store.conversation(&session.id).is_err());
        assert!(!core.activity.agent_review_running(&session.id));
    }
}
