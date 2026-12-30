use super::*;
use std::collections::HashMap;
use view::planning_family;

#[path = "update_delivery.rs"]
mod delivery;
#[path = "update_details.rs"]
mod details;
#[path = "update_events.rs"]
mod events;
#[path = "update_records.rs"]
mod records;

/// What is known of each role, by the card that shows it. Of the attempts of
/// one planning specialist the newest that started is meant.
fn by_card<T>(view: &View, roles: HashMap<String, T>) -> HashMap<String, T> {
    let mut cards = HashMap::new();
    for (role, known) in roles {
        let key = view.agent_key(&role);
        let started =
            planning_family(&role).map(|family| view.newest_started_planning_role(family));
        match started {
            None => {
                cards.insert(key, known);
            }
            Some(Some(active)) if role == active => {
                cards.insert(key, known);
            }
            Some(Some(_)) => {}
            Some(None) => {
                cards.entry(key).or_insert(known);
            }
        }
    }
    cards
}

struct TaskSnapshotReply {
    conversation: ConversationKey,
    plan: Option<String>,
    generation: u64,
    request_id: u64,
    key: String,
    round: u64,
    task: Value,
    documents: std::collections::HashMap<String, document::Document>,
}

impl App {
    fn is_current_update(&self, conversation: &ConversationKey, generation: u64) -> bool {
        generation == self.generation && *conversation == self.active_conversation_key()
    }

    pub(in crate::lean::tui) fn apply_update_inner(&mut self, update: Update) {
        // Each row forwards the named fields in order. The match stays exhaustive
        // and handlers cannot receive a different kind of update by mistake.
        macro_rules! dispatch {
            ($($variant:ident { $($field:ident),+ } => $handler:ident,)+) => {
                match update {
                    $(Update::$variant { $($field,)+ .. } => self.$handler($($field),+),)+
                    Update::Notice(text) => self.notice = Some(text),
                    Update::Conversation(key) => self.apply_conversation(key),
                    Update::ProjectReady { conn, conversation } => self.apply_project_ready(*conn, conversation),
                    Update::NativeInputRejected { conversation, role, input, .. } => {
                        self.recover_native_input(&conversation, &role, input);
                    }
                    Update::Task { conversation, plan, generation, request_id, key, round, task, documents } => {
                        self.apply_task_snapshot(TaskSnapshotReply {
                            conversation, plan, generation, request_id, key, round, task, documents,
                        });
                    }
                }
            };
        }
        dispatch! {
            Conversations { state_dir, request_id, result } => apply_conversations,
            ConversationDeleted { conversation, project, result } => apply_conversation_deleted,
            SessionAction { conversation, completion, operation_id, action, result, delivery_uncertain } =>
                apply_session_action_result,
            ResultDocument { conversation, generation, key, selection, id, result } =>
                apply_result_document,
            WorkbenchSessions { conversation, generation, request_id, result } =>
                apply_workbench_sessions,
            PlanHistory { conversation, generation, offset, reply } => apply_plan_history,
            AgentMessage { conversation, recipient, operation, text, result } => apply_agent_message,
            Config { project, save, reply } => apply_config,
            AgentProfiles { conversation, saved, reply } => apply_agent_profiles,
            ModelCandidates { project, editor_path, profile_path, target, generation, result } =>
                apply_model_candidates,
            Doing { conversation, generation, roles, quiet_since } => apply_doing,
            Changes { conversation, generation, tasks } => apply_changes,
            ExecutionQueue { conversation, generation, positions } => apply_execution_queue,
            Events { conversation, generation, events, idle, observer } => apply_events,
            Review { conversation, reply } => apply_review,
            AgentFindings { conversation, role, result } => apply_agent_findings,
            ConversationCreated { project, state_dir, request_id, generation, result } =>
                apply_conversation_created,
            ProjectStatus { daemon, path, conversations } => apply_project_status,
            Attention { daemon, generation, serial, reply } => apply_attention,
            RecoveryConsent { conversation, generation, plan, result } => apply_recovery_consent,
            TaskFailed { conversation, generation, plan, request_id, key, error } => apply_task_failed,
            Diff { conversation, plan, request_id, task, reply } => apply_diff,
            InterviewResult { conversation, question, result } => apply_interview_result,
            ApprovalResult { conversation, request, operation_id, result, delivery_uncertain } =>
                apply_approval_result,
            OfferAnswer { conversation, operation_id, accept, result } => apply_offer_answer,
            SendResult { conversation, request_id, sent_text, result } => apply_send_result,
            CommentResult { conversation, plan, operation_id, request_id, editor, result } =>
                apply_comment_result,
            PlanRevisionResult { conversation, reply } => apply_plan_revision_result,
        }
    }

    fn apply_conversation(&mut self, key: ConversationKey) {
        if key.daemon == self.daemon_key() {
            self.open(key.conversation);
        } else {
            let _ = self.switch_to_conversation(&key, None);
        }
    }

    fn apply_doing(
        &mut self,
        conversation: ConversationKey,
        generation: u64,
        roles: HashMap<String, crate::lean::native::Doing>,
        quiet_since: HashMap<String, i64>,
    ) {
        if self.is_current_update(&conversation, generation) {
            self.view.doing = by_card(&self.view, roles);
            self.view.quiet_since = by_card(&self.view, quiet_since);
        }
    }

    fn apply_changes(
        &mut self,
        conversation: ConversationKey,
        generation: u64,
        tasks: HashMap<String, crate::lean::git::ChangeStat>,
    ) {
        if self.is_current_update(&conversation, generation) {
            self.view.changes = tasks;
        }
    }

    fn apply_execution_queue(
        &mut self,
        conversation: ConversationKey,
        generation: u64,
        positions: HashMap<String, usize>,
    ) {
        if self.is_current_update(&conversation, generation) {
            self.view.execution_queue = positions
                .into_iter()
                .map(|(role, position)| match planning_family(&role) {
                    Some(_) => (role, position),
                    None => (self.view.agent_key(&role), position),
                })
                .collect();
        }
    }

    fn apply_recovery_consent(
        &mut self,
        conversation: ConversationKey,
        generation: u64,
        plan: String,
        result: std::result::Result<crate::lean::tui::consent::RecoveryConsent, String>,
    ) {
        if self.is_current_update(&conversation, generation)
            && self.view.plan.as_deref() == Some(&plan)
        {
            match result {
                Ok(consent) => self.recovery_consent = Some(consent),
                Err(error) => self.notice = Some(format!("✗ {error}")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn session(session_id: &str) -> crate::lean::store::SessionInfo {
        crate::lean::store::SessionInfo {
            turn_id: session_id.into(),
            plan_id: None,
            role: "orchestrator".into(),
            provider: "codex".into(),
            session_id: Some(session_id.into()),
            status: "running".into(),
            error: None,
            upto_message: 0,
            started_ms: 0,
            finished_ms: None,
            pid: None,
            profile: None,
            switched_to: None,
        }
    }

    #[test]
    fn new_turn_invalidates_owner_cache_and_reissues_after_older_inflight_read() {
        let mut app = App::test_app();
        app.navigation.screen = Screen::Workbench;
        app.navigation.target = WorkbenchTarget::Session;
        app.details = Some(Details::new("conversation".into()));
        app.workbench_sessions = vec![session("old")];
        app.workbench_sessions_request_id = 1;
        app.workbench_sessions_inflight = Some((app.active_conversation_key(), app.generation, 1));
        app.apply_update(Update::Events { conversation: app.active_conversation_key(), generation: app.generation,
            events: vec![serde_json::json!({"seq":1,"kind":"turn_started","payload":{"role":"orchestrator","provider":"codex"}})], idle:false, observer:false });
        assert!(app.workbench_sessions.is_empty());
        assert!(app.workbench_sessions_pending);
        assert_eq!(app.workbench_sessions_request_id, 1);
        for _ in 0..2 {
            app.key(crossterm::event::KeyEvent::new(
                crossterm::event::KeyCode::Char('p'),
                crossterm::event::KeyModifiers::NONE,
            ));
            assert!(app.workbench_sessions_pending);
            assert_eq!(app.workbench_sessions_request_id, 1);
        }
        app.apply_update(Update::WorkbenchSessions {
            conversation: app.active_conversation_key(),
            generation: app.generation,
            request_id: 1,
            result: Ok(vec![session("stale")]),
        });
        assert!(
            app.workbench_sessions.is_empty(),
            "old snapshot must not restore a retired owner"
        );
        assert_eq!(app.workbench_sessions_request_id, 2);
        assert!(!app.workbench_sessions_pending);
        assert!(app.details.as_ref().unwrap().sessions.is_empty());
        assert_eq!(app.workbench_sessions_after, 1);
        assert_eq!(app.workbench_sessions_fetch_after, 1);
        app.apply_update(Update::WorkbenchSessions {
            conversation: app.active_conversation_key(),
            generation: app.generation,
            request_id: 2,
            result: Ok(vec![session("fresh")]),
        });
        assert_eq!(
            app.workbench_sessions[0].session_id.as_deref(),
            Some("fresh")
        );
        assert_eq!(
            app.details.as_ref().unwrap().sessions[0]
                .session_id
                .as_deref(),
            Some("fresh")
        );
        assert!(app.workbench_sessions_inflight.is_none());
    }

    #[test]
    fn only_the_newest_attempt_invalidates_a_specialist_family_terminal() {
        const FAMILY: &str = "planning-analysis";
        let mut app = App::test_app();
        app.navigation.screen = Screen::Workbench;
        app.navigation.target = WorkbenchTarget::Agent(FAMILY.into());
        app.details = Some(Details::new(FAMILY.into()));
        app.navigation
            .update_presentation(|state| state.native_input = true);
        app.workbench_sessions_request_id = 1;
        app.workbench_sessions_inflight = Some((app.active_conversation_key(), app.generation, 1));
        let apply = |app: &mut App, attempt: &str, kind: &str| {
            let event = json!({"seq": app.view.after + 1, "turn_id": attempt, "kind": kind,
                "payload": {"role": format!("{FAMILY}:{attempt}"), "status": "done"}});
            app.apply_update(Update::Events {
                conversation: app.active_conversation_key(),
                generation: app.generation,
                events: vec![event],
                idle: false,
                observer: false,
            });
        };
        apply(&mut app, "a", "turn_queued");
        apply(&mut app, "b", "turn_queued");
        app.workbench_sessions = vec![session("a")];

        apply(&mut app, "a", "turn_started");
        apply(&mut app, "a", "turn_finished");
        assert!(!app.workbench_sessions_pending);
        assert_eq!(app.workbench_sessions.len(), 1);
        assert!(app.navigation.presentation().native_input);

        apply(&mut app, "b", "turn_started");
        assert!(app.workbench_sessions_pending);
        assert!(app.workbench_sessions.is_empty());
        assert!(!app.navigation.presentation().native_input);

        app.workbench_sessions_pending = false;
        apply(&mut app, "b", "turn_finished");
        assert!(app.workbench_sessions_pending);
    }

    #[test]
    fn stale_workbench_sessions_reply_cannot_replace_latest_owner_identity() {
        let mut app = App::test_app();
        app.workbench_sessions_request_id = 2;
        app.workbench_sessions = vec![session("latest")];

        app.apply_update(Update::WorkbenchSessions {
            conversation: app.active_conversation_key(),
            generation: app.generation,
            request_id: 1,
            result: Ok(vec![session("stale")]),
        });

        assert_eq!(
            app.workbench_sessions[0].session_id.as_deref(),
            Some("latest")
        );
    }

    #[test]
    fn latest_workbench_sessions_reply_updates_owner_identity() {
        let mut app = App::test_app();
        app.workbench_sessions_request_id = 2;

        app.apply_update(Update::WorkbenchSessions {
            conversation: app.active_conversation_key(),
            generation: app.generation,
            request_id: 2,
            result: Ok(vec![session("current")]),
        });

        assert_eq!(
            app.workbench_sessions[0].session_id.as_deref(),
            Some("current")
        );
    }
}
