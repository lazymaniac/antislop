use crate::lean::agent_tools::turn_inputs::{ReadFor, TurnInputs};
use crate::lean::core::task::feedback_helpers::review_json;
use crate::lean::turn_result::TurnResult;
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
            self.activity
                .reviews
                .lock()
                .expect("reviews mutex")
                .remove(conversation);
            return Err(error);
        }
        let core = self.clone();
        std::thread::spawn(move || core.run_code_review(work));
        Ok(())
    }

    fn prepare_code_review(&self, conversation: &str, plan: &str, id: &str) -> Result<CodeReview> {
        let task = self.task_unscoped(plan, id)?;
        let mut work = self.load_code_review(conversation, plan, task)?;
        work.cancel = self.reserve_review(conversation)?;
        Ok(work)
    }

    fn load_code_review(&self, conversation: &str, plan: &str, task: Task) -> Result<CodeReview> {
        let spec: TaskContract = serde_json::from_value(task.spec.clone())?;
        let (dir, base, result) = self.change(conversation, &task)?;
        let comments = review_comments(&self.store, conversation, plan, &spec.id)?;
        Ok(CodeReview {
            cancel: Arc::default(),
            conversation: conversation.to_owned(),
            plan: plan.to_owned(),
            task_id: task.id,
            spec,
            dir,
            base,
            result,
            comments,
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
        if let Err(error) = publish_code_review(&self, &work, &review, (false, false)) {
            self.notice(
                &work.conversation,
                &format!(
                    "could not store the code review of task {}: {error}",
                    work.spec.id
                ),
            );
        }
        self.finish_recovered(
            &work.conversation,
            &format!("{CODE_REVIEW}:{}", work.task_id),
        );
        if !work.cancel.load(Ordering::SeqCst) {
            self.wake(&work.conversation);
        }
        self.activity
            .reviews
            .lock()
            .expect("reviews mutex")
            .remove(&work.conversation);
    }

    /// Publishes a recovered code review, unless it already was. False when a
    /// cancellation came first.
    pub(in crate::lean) fn recover_code_review(
        self: &Arc<Self>,
        conversation: &str,
        plan: &str,
        task_id: &str,
        turn_id: &str,
        answer: Option<String>,
        cancel: &AtomicBool,
    ) -> Result<bool> {
        let task = self.task_unscoped(plan, task_id)?;
        let spec: TaskContract = serde_json::from_value(task.spec.clone())?;
        let published =
            self.store
                .code_review_published(turn_id, &spec.id, &review_heading(&spec))?;
        if published == (true, true) {
            return Ok(true);
        }
        let work = self.load_code_review(conversation, plan, task)?;
        let review = review_outcome(self, &work, answer);
        let _plans = self.activity.plans.lock().expect("plans mutex");
        if cancel.load(Ordering::SeqCst) {
            return Ok(false);
        }
        let stored = publish_code_review(self, &work, &review, published);
        if !cancel.load(Ordering::SeqCst) {
            self.wake(conversation);
        }
        stored.map(|()| true)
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
    let setup = review_turn_setup(core, work);
    let answer = core
        .turn(setup, &work.cancel, |_, inputs| review_prompt(work, inputs))
        .map_err(|error| error.to_string())?;
    review_outcome(core, work, answer)
}

fn review_outcome(
    core: &Core,
    work: &CodeReview,
    answer: Option<String>,
) -> std::result::Result<Verdict, String> {
    match answer {
        Some(answer) => TurnResult::review_verdict(&answer)
            .ok_or_else(|| "the code review ended without a review".to_owned()),
        None => Err(review_failure(core, work)),
    }
}

fn review_turn_setup<'a>(core: &Core, work: &'a CodeReview) -> TurnSetup<'a> {
    TurnSetup {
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
    }
}

fn review_prompt(work: &CodeReview, inputs: &mut TurnInputs) -> String {
    let spec = inputs.task_contract(&work.spec, ReadFor::Review);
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

/// Stores the review's event and message, except those already stored. A
/// failure of one does not keep the other from being stored.
fn publish_code_review(
    core: &Core,
    work: &CodeReview,
    review: &std::result::Result<Verdict, String>,
    (recorded, posted): (bool, bool),
) -> Result<()> {
    let event = if recorded {
        Ok(())
    } else {
        record_code_review(core, work, review)
    };
    let message = match review {
        Ok(verdict) if !posted => publish_review_message(core, work, verdict),
        _ => Ok(()),
    };
    event.and(message)
}

fn record_code_review(
    core: &Core,
    work: &CodeReview,
    review: &std::result::Result<Verdict, String>,
) -> Result<()> {
    let mut payload = review_json(review);
    payload["id"] = json!(work.spec.id);
    payload["status"] = json!("done");
    core.store.append_event(
        &work.conversation,
        None,
        Some(&work.plan),
        "code_review",
        &payload,
    )?;
    Ok(())
}

fn review_heading(spec: &TaskContract) -> String {
    format!(
        "{CODE_REVIEW_PREFIX} of task {} \"{}\", requested by the user]",
        spec.id, spec.title
    )
}

fn publish_review_message(core: &Core, work: &CodeReview, verdict: &Verdict) -> Result<()> {
    let findings = if verdict.findings.is_empty() {
        "No findings.".to_owned()
    } else {
        tasks::findings_text(&verdict.findings)
    };
    let text = format!("{}\n{findings}", review_heading(&work.spec));
    core.store
        .add_message(&work.conversation, CODE_REVIEW, &text)?;
    Ok(())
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
