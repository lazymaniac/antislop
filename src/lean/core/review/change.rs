use crate::lean::core::review::recovery::ReviewContinuation;
use crate::lean::core::task::feedback_helpers::review_json;
use crate::lean::store::InterruptionClaim;
use crate::lean::*;

impl Core {
    /// Reviews a writer's change on the user's request, with the task's
    /// reviewer profile in a session of its own. The findings go to the
    /// orchestrator; the review never changes the task's status.
    pub fn review_change(self: &Arc<Self>, conversation: &str, plan: &str, id: &str) -> Result<()> {
        // Serialize review preparation and slot registration with session
        // deletion. Deletion takes plans before this lock, so this path must
        // not acquire plans while holding the lifecycle lock.
        let _lifecycle = self
            .locks
            .session_lifecycle
            .lock()
            .expect("session lifecycle mutex");
        self.require_accepting()?;
        let work = self.prepare_code_review(conversation, plan, id)?;
        if let Err(error) = self.store.append_event(
            conversation,
            None,
            Some(plan),
            "code_review",
            &json!({"id": id, "status": "running"}),
        ) {
            self.release_review(conversation);
            return Err(error);
        }
        self.spawn_code_review(work);
        Ok(())
    }

    pub(in crate::lean) fn resume_interrupted_code_review(
        self: &Arc<Self>,
        claim: &InterruptionClaim,
    ) -> Result<()> {
        let _lifecycle = self
            .locks
            .session_lifecycle
            .lock()
            .expect("session lifecycle mutex");
        self.require_accepting()?;
        let conversation = claim.conversation_id.as_str();
        if self.activity.review_running(conversation) {
            return Ok(());
        }
        let Some(task) = self.store.task_by_id(&claim.owner_id)? else {
            return self.retire_review_claim(claim, "the reviewed task no longer exists");
        };
        let id = task.spec["id"].as_str().unwrap_or_default();
        let mut work = match self.prepare_code_review(conversation, &task.plan_id, id) {
            Ok(work) => work,
            Err(error) => {
                self.publish_code_review_status(
                    conversation,
                    &task.plan_id,
                    id,
                    &Err(error.to_string()),
                    None,
                )?;
                return self.retire_review_claim(
                    claim,
                    &format!("the code review cannot be resumed: {error}"),
                );
            }
        };
        let changed = (claim.binding.as_deref() != Some(work.binding.as_str()))
            .then_some("the change, task contract or review comments changed");
        let role = format!("{CODE_REVIEW}:{}", work.task_id);
        work.continuation = match self.review_continuation(claim, &role, changed) {
            Ok(continuation) => continuation,
            Err(error) => {
                self.release_review(conversation);
                return Err(error);
            }
        };
        self.spawn_code_review(work);
        Ok(())
    }

    fn spawn_code_review(self: &Arc<Self>, work: CodeReview) {
        let core = self.clone();
        std::thread::spawn(move || core.run_code_review(work));
    }

    fn release_review(&self, conversation: &str) {
        self.activity
            .reviews
            .lock()
            .expect("reviews mutex")
            .remove(conversation);
    }

    fn publish_code_review_status(
        &self,
        conversation: &str,
        plan: &str,
        id: &str,
        review: &std::result::Result<Verdict, String>,
        message: Option<&str>,
    ) -> Result<()> {
        let mut payload = review_json(review);
        payload["id"] = json!(id);
        payload["status"] = json!("done");
        self.store
            .record_code_review(conversation, plan, &payload, message)
    }

    fn prepare_code_review(&self, conversation: &str, plan: &str, id: &str) -> Result<CodeReview> {
        let task = self.task_unscoped(plan, id)?;
        let spec = serde_json::from_value(task.spec.clone())?;
        let (dir, base, result) = self.change(conversation, &task)?;
        let comments = review_comments(&self.store, conversation, plan, id)?;
        let binding = crate::hash(&serde_json::to_vec(&(
            self.current_diff_comment_revision(conversation, &task)?,
            &task.spec,
            &comments,
        ))?);
        let cancel = self.reserve_review(conversation)?;
        Ok(CodeReview {
            cancel,
            conversation: conversation.to_owned(),
            plan: plan.to_owned(),
            task_id: task.id,
            spec,
            dir,
            base,
            result,
            comments,
            binding,
            continuation: ReviewContinuation::Run(None),
        })
    }

    fn reserve_review(&self, conversation: &str) -> Result<Arc<AtomicBool>> {
        let mut reviews = self.activity.reviews.lock().expect("reviews mutex");
        require(
            !reviews.contains_key(conversation),
            "a code review is already running",
        )?;
        let cancel = Arc::new(AtomicBool::new(false));
        reviews.insert(conversation.to_owned(), cancel.clone());
        Ok(cancel)
    }

    fn run_code_review(self: Arc<Self>, work: CodeReview) {
        let review = execute_code_review(&self, &work);
        // Keep the review-to-orchestrator handoff atomic to idle observers
        // and cancellation, using the same outer lock as plan completion.
        let _plans = self.activity.plans.lock().expect("plans mutex");
        if let Err(error) = publish_code_review(&self, &work, &review) {
            self.notice(
                &work.conversation,
                &format!("could not publish the code review: {error}"),
            );
        } else if let ReviewContinuation::Decided { origin, .. } = &work.continuation
            && !self.fenced()
            && let Err(error) = self.store.complete_committed_turn(origin, true)
        {
            self.notice(
                &work.conversation,
                &format!("could not settle the recorded code review: {error}"),
            );
        }
        if !work.cancel.load(Ordering::SeqCst) && !self.fenced() {
            self.wake(&work.conversation);
        }
        self.release_review(&work.conversation);
    }

    /// Open comments targeting the plan document or whole plan `plan_id`.
    pub fn open_plan_comments(&self, conversation: &str, plan_id: &str) -> Result<Vec<Comment>> {
        let prefix = format!("plan:{plan_id}:");
        let exact = format!("plan:{plan_id}");
        // Drafts count: they have not been answered either.
        let mut comments = self.store.comments(conversation, "open")?;
        comments.extend(self.store.comments(conversation, "draft")?);
        Ok(comments
            .into_iter()
            // The same rule as the screen's (`View::open_plan_comments`).
            .filter(|c| {
                (c.plan_id.is_none() || c.plan_id.as_deref() == Some(plan_id))
                    && (c.target == "plan"
                        || c.target == exact
                        || c.target.starts_with(&prefix)
                        || c.target.starts_with("plan:line:"))
            })
            .collect())
    }

    /// Activates a plan after the independent plan review succeeds.
    pub(in crate::lean) fn activate_reviewed_plan(
        self: &Arc<Self>,
        conversation: &str,
        plan_id: &str,
    ) -> Result<Vec<Task>> {
        require(
            self.store.plan_review_approved(conversation, plan_id)?,
            "this plan must pass independent review before it can be accepted",
        )?;
        let open = self.open_plan_comments(conversation, plan_id)?;
        require(
            open.is_empty(),
            "send the draft plan comments with Review and resolve all open ones before activating the reviewed plan",
        )?;
        self.start_plan(conversation, plan_id, |store, cancel| {
            store.queue_plan_cancellable(conversation, plan_id, cancel)
        })
    }

    /// Rejects the proposed plan `plan_id` and asks the orchestrator to revise it.
    pub fn reject_plan(
        self: &Arc<Self>,
        conversation: &str,
        plan_id: &str,
        reason: Option<&str>,
    ) -> Result<()> {
        if self.reject_scope_revision(conversation, plan_id, reason)? {
            return Ok(());
        }
        self.store.conversation(conversation)?;
        self.store
            .settle_workflow_interruption("proposal", plan_id)?;
        let changed = self
            .store
            .set_plan_status(plan_id, status::PROPOSED, status::CANCELLED)?;
        require(changed > 0, "this plan is not waiting for approval")?;
        let tasks = self.store.plan(plan_id)?;
        let reason = rejection_reason(reason);
        self.announce_rejected_tasks(conversation, &tasks);
        self.record_plan_rejection(conversation, plan_id, &reason)?;
        self.wake(conversation);
        Ok(())
    }

    fn announce_rejected_tasks(&self, conversation: &str, tasks: &[Task]) {
        for task in tasks {
            self.announce_task(conversation, task, Some("plan rejected by user"));
        }
    }

    fn record_plan_rejection(&self, conversation: &str, plan_id: &str, reason: &str) -> Result<()> {
        self.store.append_event(
            conversation,
            None,
            Some(plan_id),
            "plan_rejected",
            &json!({"plan": plan_id, "reason": reason}),
        )?;
        self.store.add_message(
            conversation,
            "user",
            &format!("[rejected plan {plan_id}] {reason}"),
        )?;
        Ok(())
    }
}

fn rejection_reason(reason: Option<&str>) -> String {
    reason
        .map(str::trim)
        .filter(|reason| !reason.is_empty())
        .unwrap_or("Please revise the plan or clarify requirements.")
        .to_owned()
}

struct CodeReview {
    cancel: Arc<AtomicBool>,
    conversation: String,
    plan: String,
    task_id: String,
    spec: TaskContract,
    dir: PathBuf,
    base: String,
    result: Option<String>,
    comments: Vec<Comment>,
    binding: String,
    continuation: ReviewContinuation,
}

fn review_comments(
    store: &Store,
    conversation: &str,
    plan: &str,
    id: &str,
) -> Result<Vec<Comment>> {
    let prefix = format!("diff:{id}");
    Ok(store
        .comments(conversation, "open")?
        .into_iter()
        .filter(|comment| {
            comment.plan_id.as_deref() == Some(plan) && comment.target.starts_with(&prefix)
        })
        .collect())
}

fn execute_code_review(core: &Core, work: &CodeReview) -> std::result::Result<Verdict, String> {
    if let ReviewContinuation::Decided { outcome, .. } = &work.continuation {
        return Ok(outcome.verdict.clone());
    }
    let setup = review_turn_setup(core, work).map_err(|error| error.to_string())?;
    let answer = core
        .turn(setup, &work.cancel, |_, inputs| {
            Ok(review_prompt(work, inputs))
        })
        .map_err(|error| error.to_string())?;
    match answer {
        Some(answer) => crate::lean::turn_result::TurnResult::review_verdict(&answer)
            .ok_or_else(|| "the code review ended without a review".to_owned()),
        None => Err(review_failure(core, work)),
    }
}

fn review_turn_setup<'a>(core: &Core, work: &'a CodeReview) -> Result<TurnSetup<'a>> {
    Ok(TurnSetup {
        // Q1 (p8): every user-requested review starts a fresh independent
        // session instead of resuming the role session.
        session_policy: SessionPolicy::Independent,
        conversation: &work.conversation,
        plan_id: Some(work.plan.clone()),
        role: format!("{CODE_REVIEW}:{}", work.task_id),
        profile: core
            .config_snapshot()
            .resolve(work.spec.kind, RoleKind::Reviewer),
        cwd: work.dir.clone(),
        add_dirs: vec![],

        upto_message: 0,
        recovery_origin: match &work.continuation {
            ReviewContinuation::Run(Some(recovery)) => Some(recovery.origin.clone()),
            _ => None,
        },
        assignment: Some(store::WorkflowAssignment {
            binding: Some(work.binding.clone()),
            ..store::WorkflowAssignment::for_task(
                "code_review",
                &work.task_id,
                &serde_json::to_value(&work.spec)?,
            )
        }),
    })
}

fn review_prompt(
    work: &CodeReview,
    inputs: &mut crate::lean::agent_tools::turn_inputs::TurnInputs,
) -> String {
    let spec = inputs.task_contract(
        &work.spec,
        crate::lean::agent_tools::turn_inputs::ReadFor::Review,
    );
    tasks::code_review_prompt(
        &work.dir.to_string_lossy(),
        &spec,
        &work.base,
        work.result.as_deref(),
        &work.comments,
    )
}

fn review_failure(core: &Core, work: &CodeReview) -> String {
    let role = format!("{CODE_REVIEW}:{}", work.task_id);
    core.store
        .last_turn(&work.conversation, &role)
        .ok()
        .flatten()
        .and_then(|turn| turn.error)
        .unwrap_or_else(|| "no reason recorded".into())
}

fn publish_code_review(
    core: &Core,
    work: &CodeReview,
    review: &std::result::Result<Verdict, String>,
) -> Result<()> {
    if core.fenced() {
        return Ok(());
    }
    let message = review
        .as_ref()
        .ok()
        .map(|verdict| review_message(work, verdict));
    core.publish_code_review_status(
        &work.conversation,
        &work.plan,
        &work.spec.id,
        review,
        message.as_deref(),
    )
}

fn review_message(work: &CodeReview, verdict: &Verdict) -> String {
    let findings = if verdict.findings.is_empty() {
        "No findings.".to_owned()
    } else {
        tasks::findings_text(&verdict.findings)
    };
    format!(
        "{CODE_REVIEW_PREFIX} of task {} \"{}\", requested by the user]\n{findings}",
        work.spec.id, work.spec.title
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deletion_waits_for_review_registration_and_then_rejects_it() {
        let directory = tempfile::tempdir().unwrap();
        let config = Config::from_toml(include_str!("../../../../examples/antislop.toml")).unwrap();
        let core = Core::open(&directory.path().join("state"), config).unwrap();
        let session = core.store.create_conversation(".").unwrap();

        // Model review preparation holding the lifecycle gate while it
        // registers its active slot. Deletion queues behind that gate.
        let lifecycle = core
            .locks
            .session_lifecycle
            .lock()
            .expect("session lifecycle mutex");
        let deleting_core = core.clone();
        let conversation = session.id.clone();
        let deleting = std::thread::spawn(move || deleting_core.delete_session(&conversation));
        while core.activity.plans.try_lock().is_ok() {
            std::thread::yield_now();
        }
        core.reserve_review(&session.id).unwrap();
        drop(lifecycle);

        let error = deleting.join().unwrap().unwrap_err().to_string();
        assert!(error.contains("stop this session's work"), "{error}");
        assert!(core.store.conversation(&session.id).is_ok());
    }
}
