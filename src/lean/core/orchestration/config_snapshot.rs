use crate::lean::*;

impl Core {
    /// Pin configuration for one decision or operation. Existing snapshots survive updates.
    pub fn config_snapshot(&self) -> Arc<Config> {
        self.config
            .current
            .read()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
    }

    pub fn replace_config(&self, config: Config) {
        let mut current = self
            .config
            .current
            .write()
            .unwrap_or_else(|error| error.into_inner());
        self.execution.configure(config.policy.single_agent);
        *current = Arc::new(config);
    }

    /// Records the message at once and schedules the appropriate role.
    pub fn send(self: &Arc<Self>, conversation: &str, text: &str) -> Result<Message> {
        crate::lean::record_message_and_wake(self, conversation, text, &[], || Ok(()))
    }

    pub(in crate::lean) fn send_with_images(
        self: &Arc<Self>,
        conversation: &str,
        text: &str,
        images: &[PathBuf],
    ) -> Result<Message> {
        let message = if images.is_empty() {
            text.to_owned()
        } else {
            format!(
                "{text}\n\n[{} image attachment(s) are available through get_images.]",
                images.len()
            )
        };
        crate::lean::record_message_and_wake(self, conversation, &message, images, || Ok(()))
    }

    pub fn start(&self, project: &Path) -> Result<Conversation> {
        let _operation = self.operation("")?;
        let project = project.canonicalize()?;
        // Without Git a project can still be reviewed; what needs it is
        // refused when asked for.
        let repository = git::is_repository(&project);
        if repository {
            Self::validate_session_project(&project)?;
        }
        let identity = paths::project_identity(&project)?;
        // Without Git there is no commit, so no review to offer.
        let size = repository.then(|| self.review_offer_size(&project, &identity));
        let size = size.flatten();
        let _lifecycle = self
            .locks
            .session_lifecycle
            .lock()
            .expect("session lifecycle mutex");
        self.require_accepting()?;
        self.store
            .record_project_identity(&project.to_string_lossy(), &identity)?;
        self.store
            .start_conversation(&project.to_string_lossy(), &identity, size)
    }

    /// Sends an addressed or broadcast message after validating recipient, plan, and delivery.
    pub fn submit(self: &Arc<Self>, conversation: &str, text: &str) -> Result<serde_json::Value> {
        self.submit_addressed(conversation, text, None)
    }

    pub fn send_to_agent(
        self: &Arc<Self>,
        message: &store::AgentMessage,
    ) -> Result<serde_json::Value> {
        let mut reply = self.enqueue_and_refresh(message)?;
        if reply["state"] == "delivered" {
            return Ok(reply);
        }
        if message.delivery != store::Delivery::Queue {
            match self.steer(message, reply["mail"].as_u64())? {
                Some(turn) => {
                    reply["state"] = "steered".into();
                    reply["delivered_turn"] = turn.into();
                    return Ok(reply);
                }
                None => {
                    reply["note"] = format!(
                        "{} has no turn running; the message goes with its next turn",
                        message.recipient
                    )
                    .into();
                }
            }
        }
        self.resume_after_delivery(message)?;
        Ok(reply)
    }

    /// Types `message` into its recipient's running turn and binds the mail
    /// to that turn.
    fn steer(&self, message: &store::AgentMessage, mail: Option<u64>) -> Result<Option<String>> {
        let Some(mail) = mail else {
            return Ok(None);
        };
        let Some(session) = self.native.get(&message.conversation, &message.recipient)? else {
            return Ok(None);
        };
        let interrupt = message.delivery == store::Delivery::Interrupt;
        // Only the raw message is user data; the runtime directive wrapping
        // it is built inside the session, outside the untrusted block.
        let Some(turn) = session.steer(&message.text, interrupt)? else {
            return Ok(None);
        };
        Ok(self
            .store
            .mark_steered(&message.conversation, mail, &turn)?
            .then_some(turn))
    }

    fn enqueue_and_refresh(
        self: &Arc<Self>,
        message: &store::AgentMessage,
    ) -> Result<serde_json::Value> {
        let _operation = self.operation(&message.conversation)?;
        let source = self.locks.source(&message.conversation);
        let _source = source.lock().expect("conversation source scope");
        let graph = self.locks.graph();
        let _scope = self.locks.integration();
        let before = message
            .plan
            .as_ref()
            .map(|plan| self.store.plan(plan))
            .transpose()?
            .unwrap_or_default();
        let update_task = !self.held_by_review(message);
        let reply = self.store.enqueue_mail(message, update_task)?;
        if reply["state"] == "delivered" {
            return Ok(reply);
        }
        self.refresh_delivered_tasks(message, &before)?;
        drop(_scope);
        drop(graph);
        drop(_source);
        if let Some(plan) = &message.plan {
            self.maybe_continue_plan(&message.conversation, plan)?;
        }
        Ok(reply)
    }

    fn refresh_delivered_tasks(
        self: &Arc<Self>,
        message: &store::AgentMessage,
        before: &[Task],
    ) -> Result<()> {
        if !message.recipient.contains(':') {
            return Ok(());
        }
        let Some(plan) = &message.plan else {
            return Ok(());
        };
        let tasks = self.store.plan(plan)?;
        self.cancel_changed_task_inputs(before, &tasks);
        for task in tasks {
            self.announce_task(&message.conversation, &task, None);
        }
        Ok(())
    }

    fn resume_after_delivery(self: &Arc<Self>, message: &store::AgentMessage) -> Result<()> {
        if matches!(message.recipient.as_str(), PLAN_REVIEWER | AUDITOR) {
            self.resume_agent_reviews(&message.conversation)?;
        }
        if matches!(
            message.recipient.as_str(),
            ORCHESTRATOR | PLANNER | COMMENT_ORCHESTRATOR
        ) {
            self.wake(&message.conversation);
        }
        Ok(())
    }

    pub fn conversation_revision_token(&self, conversation: &str) -> Result<String> {
        let latest_seq = self.store.latest_event_seq(conversation)?;
        let paused = self.store.paused(conversation)?;
        let idle = self.is_idle(conversation);
        let active_plan = self
            .store
            .latest_plan(conversation)?
            .first()
            .map(|t| t.plan_id.clone());
        Ok(crate::hash(
            format!(
                "{conversation}:{latest_seq}:{paused}:{idle}:{:?}",
                active_plan
            )
            .as_bytes(),
        ))
    }

    pub fn plan_revision_token(&self, _conversation: &str, plan_id: &str) -> Result<String> {
        if let Some(request) = self.store.pending_scope_revision(plan_id)? {
            return self.store.scope_revision_token(&request);
        }
        let tasks = self.store.plan(plan_id)?;
        let revision = (
            self.store.plan_revision(plan_id)?,
            self.store.plan_scope_id(plan_id)?,
        );
        Ok(crate::hash(
            format!("{}:{revision:?}", task_state_digest(&tasks)).as_bytes(),
        ))
    }

    pub fn diff_revision_token(&self, conversation: &str, plan: &str, id: &str) -> Result<String> {
        let task = self.task_unscoped(plan, id)?;
        let (_, base, result) = self.change(conversation, &task)?;
        Ok(diff_revision_token(
            conversation,
            plan,
            id,
            &base,
            result.as_deref(),
        ))
    }

    /// Read-only daemon-wide attention snapshot. The durable read is one
    /// coherent store view; in-memory activity only suppresses stops whose
    /// work is still live, never the watermark. Liveness is sampled on both
    /// sides of the read so work ending during it cannot surface as stopped.
    pub fn attention(&self) -> Result<AttentionSnapshot> {
        self.attention_reading(|| self.store.attention_snapshot())
    }

    pub(in crate::lean) fn attention_reading(
        &self,
        read: impl FnOnce() -> Result<AttentionSnapshot>,
    ) -> Result<AttentionSnapshot> {
        let before = self.liveness()?;
        let mut snapshot = read()?;
        let after = self.liveness()?;
        snapshot.items.retain(|item| {
            ![&before, &after].into_iter().any(|sample| {
                sample
                    .get(&item.conversation)
                    .is_some_and(|live| live.suppresses(item))
            })
        });
        Ok(snapshot)
    }

    fn liveness(&self) -> Result<HashMap<String, Liveness>> {
        Ok(self
            .store
            .conversation_ids()?
            .into_iter()
            .map(|id| {
                let orchestrating = self
                    .activity
                    .running
                    .lock()
                    .expect("running mutex")
                    .contains_key(&id);
                let live = Liveness {
                    busy: !self.is_idle(&id),
                    orchestrating,
                    planning: self.activity.plan_running(&id),
                    reviewing: self.activity.agent_review_running(&id),
                };
                (id, live)
            })
            .collect())
    }

    pub fn conversations(&self) -> Result<Vec<ConversationSummary>> {
        self.store
            .conversations()?
            .iter()
            .map(|conversation| self.conversation_summary(conversation))
            .collect()
    }

    fn conversation_summary(&self, conversation: &Conversation) -> Result<ConversationSummary> {
        let tasks = self.store.latest_plan(&conversation.id)?;
        let active_plan = tasks.first().map(|task| task.plan_id.clone());
        let tasks_done = tasks
            .iter()
            .filter(|task| task.status == status::APPROVED)
            .count();
        let paused = self.store.paused(&conversation.id).unwrap_or(false);
        let (mut status, mut status_error) =
            match self.conversation_status(&conversation.id, paused, &tasks, &active_plan) {
                Ok(status) => (status, None),
                Err(error) => ("failed".into(), Some(error.to_string())),
            };
        let branch = match self.persisted_session_branch(&conversation.id) {
            Ok(Some(branch)) => Some(branch),
            Ok(None) => self.store.session_branch_name(&conversation.id)?,
            Err(error) => {
                status = "failed".into();
                status_error.get_or_insert_with(|| error.to_string());
                self.store.session_branch_name(&conversation.id)?
            }
        };
        let revision_token = self
            .conversation_revision_token(&conversation.id)
            .unwrap_or_default();
        Ok(ConversationSummary {
            id: conversation.id.clone(),
            goal: self.store.conversation_goal(&conversation.id)?,
            branch,
            project: conversation.project.clone(),
            created_ms: conversation.created_ms,
            status,
            status_error,
            active_plan,
            tasks_total: tasks.len(),
            tasks_done,
            revision_token,
        })
    }

    fn conversation_status(
        &self,
        conversation: &str,
        paused: bool,
        tasks: &[Task],
        active_plan: &Option<String>,
    ) -> Result<String> {
        if let Some(status) = live_status(paused, self.is_idle(conversation)) {
            return Ok(status.into());
        }
        if tasks.iter().all(|task| task.status == status::APPROVED) && !tasks.is_empty() {
            return Ok(self.approved_plan_status(conversation, active_plan)?.into());
        }
        Ok(plan_status(tasks).into())
    }

    fn approved_plan_status(
        &self,
        conversation: &str,
        active_plan: &Option<String>,
    ) -> Result<&'static str> {
        let Some(plan) = active_plan else {
            return Ok("audit_pending");
        };
        Ok(if self.final_audit_current(conversation, plan)? {
            "done"
        } else {
            "audit_pending"
        })
    }

    pub fn sessions(&self, conversation: &str) -> Result<Vec<store::SessionInfo>> {
        self.store.sessions(conversation)
    }

    pub fn history(
        &self,
        conversation: &str,
        after: u64,
        limit: Option<usize>,
    ) -> Result<store::HistoryPage> {
        let lim = limit.unwrap_or(500).min(500);
        self.store.history_page(conversation, after, lim)
    }

    /// Sends a comment now, except plan comments wait for review; it stays in prompts until resolved.
    pub fn comment(
        self: &Arc<Self>,
        conversation: &str,
        target: &str,
        text: &str,
    ) -> Result<Comment> {
        self.comment_scoped(conversation, None, target, text)
    }

    /// Comments on an element, scoped optionally to a specific plan (active or historical).
    pub fn comment_scoped(
        self: &Arc<Self>,
        conversation: &str,
        plan_id: Option<&str>,
        target: &str,
        text: &str,
    ) -> Result<Comment> {
        self.comment_at(conversation, plan_id, target, text, None, None)
    }
}

/// What one conversation is doing in memory right now.
struct Liveness {
    busy: bool,
    orchestrating: bool,
    planning: bool,
    reviewing: bool,
}

impl Liveness {
    /// Failed and stopped tasks stay visible while unrelated work runs; a
    /// coordination wait or an interruption is not a stop while anything does.
    fn suppresses(&self, item: &AttentionItem) -> bool {
        match item.kind {
            AttentionKind::TaskStop => {
                self.busy && matches!(item.status.as_str(), status::COORDINATING | "interrupted")
            }
            AttentionKind::SessionStop if item.role.as_deref() == Some(AUDITOR) => {
                self.planning || self.reviewing
            }
            AttentionKind::SessionStop => self.orchestrating || self.reviewing,
            _ => false,
        }
    }
}

fn live_status(paused: bool, idle: bool) -> Option<&'static str> {
    if paused {
        Some("paused")
    } else if !idle {
        Some("working")
    } else {
        None
    }
}

fn plan_status(tasks: &[Task]) -> &'static str {
    if tasks.is_empty() {
        "idle"
    } else if tasks.iter().all(|task| task.status == status::PROPOSED) {
        "proposed"
    } else if tasks.iter().any(|task| task.status == status::NEEDS_USER) {
        "needs_user"
    } else if tasks.iter().any(|task| task.status == status::WAITING) {
        "waiting"
    } else if tasks.iter().any(|task| task.status == status::FAILED) {
        "failed"
    } else if tasks.iter().any(|task| task.status == status::CANCELLED) {
        "cancelled"
    } else {
        "idle"
    }
}
