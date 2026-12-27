use crate::lean::agent_tools::turn_inputs::{ReadFor, TurnInputs};
use crate::lean::code_review::CODE_REVIEW_RUNNING;
use crate::lean::core::review::recovery::ReviewContinuation;
use crate::lean::core::task::feedback_helpers::review_json;
use crate::lean::store::InterruptionClaim;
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
        self.require_not_finishing(conversation)?;
        let work = self.prepare_code_review(conversation, plan, id, None)?;
        // A restart may continue this review; it reads the selection from here.
        let mut running = json!({"id": id, "status": "running"});
        let retained = retain_selection(self, &work.publication.selected_risks, &mut running);
        let started =
            self.store
                .append_event(conversation, None, Some(plan), "code_review", &running);
        drop(retained);
        if let Err(error) = started {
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
        let origin = claim.origin_turn_id.as_deref();
        let mut work = match self.prepare_code_review(conversation, &task.plan_id, id, origin) {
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
        let role = format!("{CODE_REVIEW}:{}", work.publication.task_id);
        work.publication.continuation = match self.review_continuation(claim, &role, changed) {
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

    /// `origin` is the interrupted turn whose review this one continues.
    fn prepare_code_review(
        &self,
        conversation: &str,
        plan: &str,
        id: &str,
        origin: Option<&str>,
    ) -> Result<CodeReview> {
        let task = self.task_unscoped(plan, id)?;
        let spec: TaskContract = serde_json::from_value(task.spec.clone())?;
        // Capture the ordered selected risks now, so later project edits
        // cannot change this request: the effective selection from the
        // active project's Config snapshot, with WorkKind/light filtering.
        let selected_risks = self.review_selection(origin, &task.id, &spec)?;
        let mut work = self.load_code_review(conversation, plan, task, selected_risks)?;
        work.cancel = self.reserve_review(conversation)?;
        Ok(work)
    }

    /// What the review of `turn` was started with, else the current selection.
    fn review_selection(
        &self,
        turn: Option<&str>,
        task_id: &str,
        spec: &TaskContract,
    ) -> Result<Vec<(String, String)>> {
        let started_with = match turn {
            Some(turn) => self
                .store
                .code_review_selection(turn, [task_id, &spec.id])?,
            None => None,
        };
        match started_with {
            Some(selection) => Ok(selection),
            None => crate::lean::risks::try_effective_for_task(&self.config_snapshot(), spec),
        }
    }

    fn load_code_review(
        &self,
        conversation: &str,
        plan: &str,
        task: Task,
        selected_risks: Vec<(String, String)>,
    ) -> Result<CodeReview> {
        let spec: TaskContract = serde_json::from_value(task.spec.clone())?;
        let (dir, base, result) = self.change(conversation, &task)?;
        let comments = review_comments(&self.store, conversation, plan, &spec.id)?;
        let binding = crate::hash(&serde_json::to_vec(&(
            self.current_diff_comment_revision(conversation, &task)?,
            &task.spec,
            &comments,
        ))?);
        Ok(CodeReview {
            publication: ReviewPublication::new(conversation, plan, task.id, spec, selected_risks),
            cancel: Arc::default(),
            dir,
            base,
            result,
            comments,
            binding,
        })
    }

    pub(in crate::lean::core) fn reserve_review(
        &self,
        conversation: &str,
    ) -> Result<Arc<AtomicBool>> {
        let mut reviews = self.activity.reviews.lock().expect("reviews mutex");
        require(!reviews.contains_key(conversation), CODE_REVIEW_RUNNING)?;
        let cancel = Arc::new(AtomicBool::new(false));
        reviews.insert(conversation.to_owned(), cancel.clone());
        Ok(cancel)
    }

    fn run_code_review(self: Arc<Self>, work: CodeReview) {
        let review = execute_code_review(&self, &work);
        let publication = &work.publication;
        let task = &publication.spec.id;
        // Keep the review-to-orchestrator handoff atomic to idle observers
        // and cancellation, using the same outer lock as plan completion.
        let _plans = self.activity.plans.lock().expect("plans mutex");
        if let Err(error) = publish_code_review(&self, publication, &review, (false, false)) {
            self.notice(
                &publication.conversation,
                &format!("could not store the code review of task {task}: {error}"),
            );
        } else if let ReviewContinuation::Decided { origin, .. } = &publication.continuation
            && !self.fenced()
            && let Err(error) = self.store.complete_committed_turn(origin, true)
        {
            self.notice(
                &publication.conversation,
                &format!("could not settle the recorded code review of task {task}: {error}"),
            );
        }
        self.finish_recovered(
            &publication.conversation,
            &format!("{CODE_REVIEW}:{}", publication.task_id),
        );
        if !work.cancel.load(Ordering::SeqCst) && !self.fenced() {
            self.wake(&publication.conversation);
        }
        self.release_review(&publication.conversation);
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
        let selected_risks = self.review_selection(Some(turn_id), &task.id, &spec)?;
        let work = ReviewPublication::new(conversation, plan, task.id, spec, selected_risks);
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
    publication: ReviewPublication,
    cancel: Arc<AtomicBool>,
    dir: PathBuf,
    base: String,
    result: Option<String>,
    comments: Vec<Comment>,
    binding: String,
}

/// What publishing a review reads. A recorded result is published from this
/// alone, also when the reviewed change can no longer be found.
struct ReviewPublication {
    conversation: String,
    plan: String,
    task_id: String,
    spec: TaskContract,
    /// Ordered risks captured at request preparation; immutable for the
    /// life of this review and persisted with its completion.
    selected_risks: Vec<(String, String)>,
    continuation: ReviewContinuation,
}

impl ReviewPublication {
    fn new(
        conversation: &str,
        plan: &str,
        task_id: String,
        spec: TaskContract,
        selected_risks: Vec<(String, String)>,
    ) -> Self {
        Self {
            conversation: conversation.to_owned(),
            plan: plan.to_owned(),
            task_id,
            spec,
            selected_risks,
            continuation: ReviewContinuation::Run(None),
        }
    }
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
    if let ReviewContinuation::Decided { outcome, .. } = &work.publication.continuation {
        return Ok(outcome.verdict.clone());
    }
    let setup = review_turn_setup(core, work).map_err(|error| error.to_string())?;
    let answer = core
        .turn(setup, &work.cancel, |_, inputs| {
            Ok(review_prompt(work, inputs))
        })
        .map_err(|error| error.to_string())?;
    review_outcome(core, &work.publication, answer)
}

fn review_outcome(
    core: &Core,
    work: &ReviewPublication,
    answer: Option<String>,
) -> std::result::Result<Verdict, String> {
    match answer {
        Some(answer) => TurnResult::review_verdict(&answer)
            .ok_or_else(|| "the code review ended without a review".to_owned()),
        None => Err(review_failure(core, work)),
    }
}

fn review_turn_setup<'a>(core: &Core, work: &'a CodeReview) -> Result<TurnSetup<'a>> {
    Ok(TurnSetup {
        // Q1 (p8): every user-requested review starts a fresh independent
        // session instead of resuming the role session.
        session_policy: SessionPolicy::Independent,
        conversation: &work.publication.conversation,
        plan_id: Some(work.publication.plan.clone()),
        role: format!("{CODE_REVIEW}:{}", work.publication.task_id),
        profile: core
            .config_snapshot()
            .resolve_chain(work.publication.spec.kind, RoleKind::Reviewer),
        cwd: work.dir.clone(),
        add_dirs: vec![],

        upto_message: 0,
        recovery_origin: match &work.publication.continuation {
            ReviewContinuation::Run(Some(recovery)) => Some(recovery.origin.clone()),
            _ => None,
        },
        assignment: Some(store::WorkflowAssignment {
            binding: Some(work.binding.clone()),
            ..store::WorkflowAssignment::for_task("code_review", &work.publication.task_id)
        }),
        review_generation: None,
    })
}

fn review_prompt(work: &CodeReview, inputs: &mut TurnInputs) -> String {
    // Register the full contract for `read_turn_input` when it is large
    // enough to offload, but build obligations from the original spec:
    // the offloaded substitute drops the goal and authored criteria.
    let _ = inputs.task_contract(&work.publication.spec, ReadFor::Review);
    tasks::code_review_prompt(
        &work.dir.to_string_lossy(),
        &work.publication.spec,
        &work.base,
        work.result.as_deref(),
        &work.comments,
        &work.publication.selected_risks,
    )
}

fn review_failure(core: &Core, work: &ReviewPublication) -> String {
    let role = format!("{CODE_REVIEW}:{}", work.task_id);
    core.store
        .last_turn(&work.conversation, &role)
        .ok()
        .flatten()
        .and_then(|turn| turn.error)
        .unwrap_or_else(|| "no reason recorded".into())
}

/// Stores the review's event and message, except those already stored. A
/// failure of one does not keep the other from being stored, unless the review
/// is published again later.
fn publish_code_review(
    core: &Core,
    work: &ReviewPublication,
    review: &std::result::Result<Verdict, String>,
    (recorded, posted): (bool, bool),
) -> Result<()> {
    if core.fenced() {
        return Ok(());
    }
    if !recorded && !posted {
        let stored = publish_whole_review(core, work, review);
        // The next continue publishes a recorded verdict again, as a whole.
        let kept = matches!(work.continuation, ReviewContinuation::Decided { .. });
        if stored.is_ok() || kept {
            return stored;
        }
    }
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

/// Retains the exact ordered selection by reference in `payload`, so the event
/// shows what this request reviews against, regardless of later project edits.
/// Hold the returned lease until the event holds the reference: it keeps
/// cleanup away.
fn retain_selection(
    core: &Core,
    selected_risks: &[(String, String)],
    payload: &mut serde_json::Value,
) -> Result<crate::lean::content::PublishedContent> {
    let selection = json!(
        selected_risks
            .iter()
            .map(|(id, text)| json!({"id": id, "text": text}))
            .collect::<Vec<_>>()
    );
    let count = selected_risks.len();
    let retained = core.store.publish_durable_text(&selection.to_string());
    match &retained {
        Ok(published) => {
            payload["selected_risks"] =
                json!({"session_content": published.reference, "count": count});
        }
        Err(error) => {
            payload["selected_risks"] = json!({"count": count});
            payload["selected_risks_error"] = json!(format!(
                "the reviewed risk selection was not retained: {error}"
            ));
        }
    }
    retained
}

/// Stores the event and the message together, so a stop never leaves only one.
fn publish_whole_review(
    core: &Core,
    work: &ReviewPublication,
    review: &std::result::Result<Verdict, String>,
) -> Result<()> {
    let (payload, retained) = finished_payload(core, work, review);
    let message = review
        .as_ref()
        .ok()
        .map(|verdict| review_message(&work.spec, verdict));
    core.store
        .record_code_review(&work.conversation, &work.plan, &payload, message.as_deref())?;
    drop(retained);
    Ok(())
}

fn finished_payload(
    core: &Core,
    work: &ReviewPublication,
    review: &std::result::Result<Verdict, String>,
) -> (
    serde_json::Value,
    Result<crate::lean::content::PublishedContent>,
) {
    let mut payload = review_json(review);
    payload["id"] = json!(work.spec.id);
    payload["status"] = json!("done");
    let retained = retain_selection(core, &work.selected_risks, &mut payload);
    (payload, retained)
}

fn record_code_review(
    core: &Core,
    work: &ReviewPublication,
    review: &std::result::Result<Verdict, String>,
) -> Result<()> {
    let (payload, retained) = finished_payload(core, work, review);
    core.store.append_event(
        &work.conversation,
        None,
        Some(&work.plan),
        "code_review",
        &payload,
    )?;
    drop(retained);
    Ok(())
}

fn review_heading(spec: &TaskContract) -> String {
    format!(
        "{CODE_REVIEW_PREFIX} of task {} \"{}\", requested by the user]",
        spec.id, spec.title
    )
}

fn review_message(spec: &TaskContract, verdict: &Verdict) -> String {
    let findings = if verdict.findings.is_empty() {
        "No findings.".to_owned()
    } else {
        tasks::findings_text(&verdict.findings)
    };
    format!("{}\n{findings}", review_heading(spec))
}

fn publish_review_message(core: &Core, work: &ReviewPublication, verdict: &Verdict) -> Result<()> {
    let text = review_message(&work.spec, verdict);
    core.store
        .add_message(&work.conversation, CODE_REVIEW, &text)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::store::Event;
    use serde_json::Value;
    use std::sync::atomic::AtomicBool;

    fn review_spec(goal: String) -> TaskContract {
        serde_json::from_value(serde_json::json!({
            "id": "send",
            "title": "Send",
            "goal": goal,
            "kind": "implementation",
            "change_kind": "code",
            "acceptance_criteria": [{"id": "C4", "text": "Drafts remain recoverable"}],
        }))
        .unwrap()
    }

    fn review_work(spec: TaskContract, selected_risks: Vec<(String, String)>) -> CodeReview {
        let task_id = spec.id.clone();
        CodeReview {
            publication: ReviewPublication::new(
                "conversation",
                "plan",
                task_id,
                spec,
                selected_risks,
            ),
            cancel: Arc::new(AtomicBool::new(false)),
            dir: PathBuf::from("/p"),
            base: "base".into(),
            result: Some("result".into()),
            comments: vec![],
            binding: String::new(),
        }
    }

    #[test]
    fn review_prompt_keeps_full_goal_and_criteria_when_the_contract_offloads() {
        let goal = format!("UNIQUE_GOAL {}", "x".repeat(9_000));
        let work = review_work(
            review_spec(goal),
            vec![(
                "R900".into(),
                "New problem How to check: New detection".into(),
            )],
        );
        let mut inputs = TurnInputs::default();
        let prompt = review_prompt(&work, &mut inputs);
        // The contract was large enough to offload (a required read is
        // pending), yet the prompt itself still carries the full goal
        // and authored criteria, plus only the captured selection.
        assert!(inputs.require_reads("review").is_err());
        assert!(prompt.contains("UNIQUE_GOAL"), "{prompt:.200}");
        assert!(prompt.contains(&"x".repeat(100)), "{prompt:.200}");
        assert!(
            prompt.contains("C4: Drafts remain recoverable"),
            "{prompt:.200}"
        );
        assert!(prompt.contains("- R900: New problem How to check: New detection"));
        assert!(!prompt.contains("- R022:"), "{prompt:.200}");
    }

    #[test]
    fn empty_kind_request_has_goal_and_criteria_only() {
        let spec = TaskContract {
            kind: WorkKind::UiDesign,
            ..review_spec("Design the empty view".into())
        };
        let work = review_work(spec, vec![]);
        let mut inputs = TurnInputs::default();
        let prompt = review_prompt(&work, &mut inputs);
        assert!(prompt.contains("Design the empty view"), "{prompt:.200}");
        assert!(
            prompt.contains("C4: Drafts remain recoverable"),
            "{prompt:.200}"
        );
        assert!(!prompt.contains("- R"), "{prompt:.200}");
    }

    const EXAMPLE: &str = include_str!("../../../../examples/antislop.toml");

    fn open_core(state: &std::path::Path, toml: &str) -> Arc<Core> {
        Core::open(state, Config::from_toml(toml).unwrap()).unwrap()
    }

    fn pairs(entries: &[(&str, &str)]) -> Vec<(String, String)> {
        entries
            .iter()
            .map(|(id, text)| ((*id).to_owned(), (*text).to_owned()))
            .collect()
    }

    fn publish(
        core: &Core,
        conversation: &str,
        selection: Vec<(String, String)>,
        review: std::result::Result<Verdict, String>,
    ) -> Event {
        let spec = review_spec("Reject incompatible images".into());
        let mut work = review_work(spec, selection).publication;
        work.conversation = conversation.to_owned();
        publish_code_review(core, &work, &review, (false, false)).unwrap();
        core.store
            .events_since(conversation, 0, 10_000)
            .unwrap()
            .into_iter()
            .rfind(|event| event.kind == "code_review")
            .unwrap()
    }

    fn read_selection(core: &Core, conversation: &str, event: u64) -> Value {
        let mut text = String::new();
        let mut offset = 0;
        loop {
            let chunk = core
                .store
                .session_content(conversation, event, "selected_risks", offset)
                .unwrap();
            assert!(chunk.text.len() <= crate::lean::content::CHUNK_BYTES);
            text.push_str(&chunk.text);
            if chunk.done {
                return serde_json::from_str(&text).unwrap();
            }
            offset = chunk.next_offset;
        }
    }

    fn expected(selection: &[(String, String)]) -> Value {
        selection
            .iter()
            .map(|(id, text)| json!({"id": id, "text": text}))
            .collect()
    }

    fn rejected() -> Verdict {
        Verdict {
            approved: false,
            findings: vec![],
            coverage: Default::default(),
            resolved: vec![],
            resolution_evidence: Default::default(),
        }
    }

    #[test]
    fn publish_code_review_persists_the_captured_selected_risks() {
        let directory = tempfile::tempdir().unwrap();
        let state = directory.path().join("state");
        let core = open_core(&state, EXAMPLE);
        let conversation = core.store.create_conversation(".").unwrap().id;
        // Same ids, changed text: each completion keeps its own capture.
        let first = pairs(&[("R022", "First problem"), ("R900", "New problem")]);
        let second = pairs(&[("R022", "Second problem"), ("R900", "New problem")]);
        let succeeded = publish(&core, &conversation, first.clone(), Ok(rejected()));
        // A review that fails before any prompt is persisted.
        let failed = publish(&core, &conversation, second.clone(), Err("no CLI".into()));

        assert_eq!(succeeded.payload["status"], "done");
        assert_eq!(succeeded.payload["approved"], false);
        assert_eq!(failed.payload["status"], "done");
        assert_eq!(failed.payload["error"], "no CLI");
        for event in [&succeeded, &failed] {
            assert_eq!(event.payload["selected_risks"]["count"], 2);
            assert!(event.payload.get("selected_risks_error").is_none());
            assert!(!event.payload.to_string().contains("problem"));
        }

        drop(core);
        let edited = format!(
            "{EXAMPLE}\n[[review_risks.implementation]]\nid = \"R022\"\nproblem = \"Later\"\ndetect = \"Later\"\n"
        );
        let core = open_core(&state, &edited);
        core.store
            .content
            .remove_unreferenced(&mut core.store.db())
            .unwrap();
        assert_eq!(
            read_selection(&core, &conversation, succeeded.seq),
            expected(&first)
        );
        assert_eq!(
            read_selection(&core, &conversation, failed.seq),
            expected(&second)
        );
        let other = core.store.create_conversation(".").unwrap().id;
        assert!(
            core.store
                .session_content(&other, succeeded.seq, "selected_risks", 0)
                .is_err()
        );
    }

    #[test]
    fn publish_code_review_bounds_large_selections_and_reads_inline_history() {
        let directory = tempfile::tempdir().unwrap();
        let core = open_core(&directory.path().join("state"), EXAMPLE);
        let conversation = core.store.create_conversation(".").unwrap().id;
        let large: Vec<_> = (0..1_000)
            .map(|index| (format!("R{index}"), "é".repeat(200)))
            .collect();
        let event = publish(&core, &conversation, large.clone(), Ok(rejected()));
        assert!(event.payload.to_string().len() < 1_024);
        assert_eq!(event.payload["selected_risks"]["count"], 1_000);
        assert_eq!(
            read_selection(&core, &conversation, event.seq),
            expected(&large)
        );

        let inline = json!({"id": "send", "status": "done", "selected_risks": expected(&large)});
        let seq = core
            .store
            .append_event(&conversation, None, None, "code_review", &inline)
            .unwrap();
        assert_eq!(read_selection(&core, &conversation, seq), expected(&large));
        let stored = core.store.events_since(&conversation, seq - 1, 1).unwrap();
        assert_eq!(stored[0].payload, inline);
    }

    #[test]
    fn publish_code_review_reports_an_unretained_selection() {
        let directory = tempfile::tempdir().unwrap();
        let core = open_core(&directory.path().join("state"), EXAMPLE);
        let conversation = core.store.create_conversation(".").unwrap().id;
        core.store
            .content
            .set_directory_sync_hook(|| Err(std::io::Error::other("injected sync failure")));
        let event = publish(
            &core,
            &conversation,
            pairs(&[("R022", "Problem")]),
            Err("no CLI".into()),
        );
        assert_eq!(event.payload["status"], "done");
        assert_eq!(event.payload["error"], "no CLI");
        assert_eq!(event.payload["selected_risks"], json!({"count": 1}));
        let error = event.payload["selected_risks_error"].as_str().unwrap();
        assert!(error.contains("injected sync failure"), "{error}");
        let lines = crate::lean::cli::review_lines("code review send", &event.payload);
        assert!(
            lines.iter().any(|line| line.contains("not retained")),
            "{lines:?}"
        );
        let read = core
            .store
            .session_content(&conversation, event.seq, "selected_risks", 0)
            .unwrap_err()
            .to_string();
        assert!(read.contains("injected sync failure"), "{read}");
    }

    #[test]
    fn a_review_does_not_start_while_the_session_removes_its_checkouts() {
        let directory = tempfile::tempdir().unwrap();
        let core = open_core(&directory.path().join("state"), EXAMPLE);
        let session = core.store.create_conversation(".").unwrap();
        core.activity
            .finishing
            .lock()
            .unwrap()
            .insert(session.id.clone(), Default::default());

        let error = core
            .review_change(&session.id, "plan", "send")
            .unwrap_err()
            .to_string();
        assert!(error.contains("finalizing its result"), "{error}");
        assert!(!core.activity.review_running(&session.id));
    }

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
        let deleting =
            std::thread::spawn(move || deleting_core.delete_session(&conversation, false));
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
