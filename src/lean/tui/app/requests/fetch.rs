use super::super::super::*;
use std::sync::{Condvar, Mutex};

#[derive(Clone, Debug, PartialEq, Eq)]
struct ResultFetchIdentity {
    conversation: ConversationKey,
    generation: u64,
    key: String,
    id: String,
}

#[derive(Clone)]
struct ResultFetchRequest {
    identity: ResultFetchIdentity,
    selection: u64,
    metadata: serde_json::Value,
    client: Client,
    updates: UpdateSender,
}

#[derive(Default)]
struct ResultFetchState {
    desired: Option<ResultFetchRequest>,
    revision: u64,
    closed: bool,
    running: Option<ResultFetchIdentity>,
    completed: Option<ResultFetchIdentity>,
}

#[derive(Default)]
struct ResultFetchShared {
    state: Mutex<ResultFetchState>,
    changed: Condvar,
}

/// One worker per TUI app serializes document transfers and coalesces rapid
/// selection changes to the latest requested artifact.
#[derive(Default)]
pub(in crate::lean::tui) struct ResultFetchCoordinator {
    shared: Arc<ResultFetchShared>,
}

impl ResultFetchCoordinator {
    pub(in crate::lean::tui) fn new() -> Self {
        let shared = Arc::new(ResultFetchShared::default());
        let worker = Arc::clone(&shared);
        std::thread::spawn(move || result_fetch_worker(worker));
        Self { shared }
    }

    fn select(&self, request: Option<ResultFetchRequest>) {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let previous_identity = state
            .desired
            .as_ref()
            .map(|request| request.identity.clone());
        let previous_selection = state.desired.as_ref().map(|request| request.selection);
        let next_identity = request.as_ref().map(|request| &request.identity);
        let selected_completed =
            next_identity.is_some_and(|identity| state.completed.as_ref() == Some(identity));
        if !selected_completed
            && (previous_identity.as_ref() != next_identity
                || request.as_ref().is_some_and(|next| {
                    previous_selection.is_some_and(|selection| {
                        selection != next.selection
                            && state.running.as_ref() != Some(&next.identity)
                    })
                }))
        {
            state.revision = state.revision.wrapping_add(1);
        }
        state.desired = request;
        self.shared.changed.notify_one();
    }

    pub(in crate::lean::tui) fn cancel_document_fetch(&self) {
        self.select(None);
    }
}

impl Drop for ResultFetchCoordinator {
    fn drop(&mut self) {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.closed = true;
        state.desired = None;
        self.shared.changed.notify_one();
    }
}

fn result_fetch_worker(shared: Arc<ResultFetchShared>) {
    let mut observed_revision = 0;
    loop {
        let (request, revision) = {
            let mut state = shared
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            while !state.closed {
                let selected_completed = state
                    .desired
                    .as_ref()
                    .is_some_and(|desired| state.completed.as_ref() == Some(&desired.identity));
                if selected_completed {
                    observed_revision = state.revision;
                }
                if state.desired.is_some()
                    && state.revision != observed_revision
                    && !selected_completed
                {
                    break;
                }
                state = shared
                    .changed
                    .wait(state)
                    .unwrap_or_else(|error| error.into_inner());
            }
            if state.closed {
                return;
            }
            let Some(request) = state.desired.clone() else {
                continue;
            };
            observed_revision = state.revision;
            state.running = Some(request.identity.clone());
            (request, state.revision)
        };
        let identity = request.identity.clone();
        let is_current = || {
            shared
                .state
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .desired
                .as_ref()
                .is_some_and(|desired| desired.identity == identity)
        };
        let result = inspection::result_document(
            &request.client,
            &request.identity.conversation.conversation,
            &request.metadata,
            is_current,
        )
        .map_err(|error| error.to_string());
        let mut state = shared
            .state
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if state.running.as_ref() == Some(&identity) {
            state.running = None;
        }
        let current = state
            .desired
            .as_ref()
            .filter(|desired| desired.identity == identity)
            .map(|desired| (desired.selection, desired.updates.clone()));
        if let Some((selection, updates)) = current {
            observed_revision = state.revision;
            let update = match result {
                Ok(Some(document)) => {
                    state.completed = Some(identity.clone());
                    Some(Update::ResultDocument {
                        conversation: identity.conversation.clone(),
                        generation: identity.generation,
                        key: identity.key.clone(),
                        selection,
                        id: identity.id.clone(),
                        result: Ok(document),
                    })
                }
                Ok(None) => None,
                Err(error) => Some(Update::ResultDocument {
                    conversation: identity.conversation.clone(),
                    generation: identity.generation,
                    key: identity.key.clone(),
                    selection,
                    id: identity.id.clone(),
                    result: Err(error),
                }),
            };
            if let Some(update) = update {
                drop(state);
                let _ = updates.send(update);
                continue;
            }
        }
        // A changed request is picked up immediately; an unchanged request
        // waits for another selection or a retry after an error.
        if state.revision == revision {
            observed_revision = revision;
        }
    }
}

enum DetailSource {
    Task {
        plan: String,
        history_id: String,
        round: u64,
        checks_only: bool,
    },
    Run {
        plan: Option<String>,
    },
}

struct DetailFetch {
    conversation: ConversationKey,
    generation: u64,
    request_id: u64,
    key: String,
    selected: Option<u64>,
    dialogue: bool,
    source: DetailSource,
}

impl App {
    pub(in crate::lean::tui) fn schedule_output_document_fetch(&mut self) {
        let Some(details) = self
            .details
            .as_mut()
            .filter(|details| details.on_tab(WorkbenchTab::Conversation))
        else {
            self.result_fetch.cancel_document_fetch();
            if let Some(details) = self.details.as_mut() {
                details.result_loading = None;
            }
            return;
        };
        let Some(id) = details
            .selected_result_document
            .clone()
            .filter(|id| id.starts_with("result_document:"))
        else {
            self.result_fetch.cancel_document_fetch();
            if let Some(details) = self.details.as_mut() {
                details.result_loading = None;
            }
            return;
        };
        if details.documents.contains_key(&id) {
            self.result_fetch.cancel_document_fetch();
            return;
        }
        if details
            .result_loading
            .as_ref()
            .is_some_and(|(key, selection, generation)| {
                key == &id
                    && *selection == details.result_selection_generation
                    && *generation == self.generation
            })
            || details
                .result_error
                .as_ref()
                .is_some_and(|(key, _)| key == &id)
        {
            return;
        }
        let Some(metadata) = details.result_metadata.get(&id).cloned() else {
            self.result_fetch.cancel_document_fetch();
            return;
        };
        let selection = details.result_selection_generation;
        details.result_loading = Some((id.clone(), selection, self.generation));
        let (key, conversation, generation) = (
            details.key.clone(),
            ConversationKey::new(self.client.state_dir(), &self.conversation),
            self.generation,
        );
        self.result_fetch.select(Some(ResultFetchRequest {
            identity: ResultFetchIdentity {
                conversation,
                generation,
                key,
                id,
            },
            selection,
            metadata,
            client: self.client.clone(),
            updates: self.updates.clone(),
        }));
    }

    /// Capture the plan, target and round together. A late reply must still
    /// identify the original selection, even after the panel has changed.
    pub(in crate::lean::tui) fn fetch_task(&mut self) {
        let conversation = self.active_conversation_key();
        let Some(details) = self.details.as_mut() else {
            return;
        };
        let selected = details.selected_round;
        let source = if let Some(id) = details.task_id() {
            let Some(plan) = self.view.plan.clone() else {
                return;
            };
            let latest = self.view.task_by_id(id).map_or(0, |task| task.round);
            let round = selected.unwrap_or(latest);
            let history_id = details.task_uuid.clone().unwrap_or_else(|| id.to_owned());
            details.fetched_checks = self.view.task_check_events.get(id).copied().unwrap_or(0);
            details.latest_observed = latest;
            details.fetched_round = Some(round);
            DetailSource::Task {
                plan,
                history_id,
                round,
                checks_only: details.shows_checks(),
            }
        } else if details.key != "conversation" {
            details.latest_observed = self.view.latest_agent_round(&details.key);
            DetailSource::Run {
                plan: self.view.plan.clone(),
            }
        } else {
            return;
        };

        self.task_request_id += 1;
        details.fetch_in_flight = true;
        details.fetched_events = self.view.after;
        details.fetched_generation = Some(self.generation);
        details.fetched_plan = self.view.plan.clone();
        let fetch = DetailFetch {
            conversation,
            generation: self.generation,
            request_id: self.task_request_id,
            key: details.key.clone(),
            selected,
            dialogue: self.navigation.presentation().tab == WorkbenchTab::Conversation,
            source,
        };
        let client = self.client.clone();
        let updates = self.updates.clone();
        std::thread::spawn(move || {
            let _ = updates.send(fetch.execute(&client));
        });
    }

    pub fn open_details(&mut self, key: String) {
        let key = self.view.agent_key(&key);
        let target = if key == "conversation" {
            WorkbenchTarget::Session
        } else {
            WorkbenchTarget::Agent(key.clone())
        };
        let target_initialized = self.navigation.presentations.contains_key(&target);
        self.remember_workbench();
        let previous_focus = self.navigation.focus;
        let previous_round = self
            .details
            .as_ref()
            .and_then(|details| details.selected_round);
        let pinned_owner = (self.details.is_some() && self.navigation.screen == Screen::Workbench)
            .then(|| self.navigation.presentation())
            .filter(|presentation| presentation.pinned)
            .and_then(|presentation| presentation.terminal_owner);
        if self.details.is_some() && self.navigation.screen == Screen::Workbench {
            self.navigation.update_presentation(|presentation| {
                presentation.focus = previous_focus;
                presentation.round = previous_round;
            });
        }
        self.navigation.screen = Screen::Workbench;
        self.navigation.target = target;
        if let Some(owner) = pinned_owner {
            self.navigation.update_presentation(|presentation| {
                presentation.pinned = true;
                presentation.terminal_owner = Some(owner);
            });
        }
        self.follow_workbench_task(&key);
        if !target_initialized {
            let tab = super::super::super::workbench::default_tab(&key, false);
            self.navigation.update_presentation(|presentation| {
                presentation.tab = tab;
                presentation.focus = NavigationFocus::WorkbenchContent;
            });
        }
        // Opening a target closes its composer; restore a navigation pane instead
        // of routing subsequent keys into an editor that is no longer visible.
        self.navigation.update_presentation(|presentation| {
            if !matches!(
                presentation.focus,
                NavigationFocus::WorkbenchList
                    | NavigationFocus::WorkbenchContent
                    | NavigationFocus::WorkbenchTerminal
            ) {
                presentation.focus = NavigationFocus::WorkbenchContent;
            }
        });
        self.navigation.focus = self.navigation.presentation().focus;
        self.result_fetch.cancel_document_fetch();
        self.restore_details(&key);
        self.resolve_details_task();
        if self.graph_expanded.is_none() && self.navigation.presentation().tab == WorkbenchTab::Diff
        {
            self.load_diff(&key);
        } else {
            self.diff = None;
        }
        if self.navigation.presentation().tab == WorkbenchTab::Conversation {
            self.schedule_output_document_fetch();
        }
        self.fetch_task();
        self.read_agent_findings();
    }

    pub(in crate::lean::tui) fn fetch_workbench_sessions(&mut self) {
        let active = self.active_conversation_key();
        if let Some((conversation, generation, _)) = &self.workbench_sessions_inflight {
            self.workbench_sessions_pending |=
                conversation != &active || *generation != self.generation;
            return;
        }
        let Some(request_id) = self.workbench_sessions_request_id.checked_add(1) else {
            self.notice = Some("Could not load CLI session owners: request id exhausted".into());
            return;
        };
        self.workbench_sessions_request_id = request_id;
        self.workbench_sessions_pending = false;
        self.workbench_sessions_fetch_after = self.view.after;
        self.workbench_sessions_inflight = Some((active.clone(), self.generation, request_id));
        let client = self.client.clone();
        let updates = self.updates.clone();
        let generation = self.generation;
        std::thread::spawn(move || {
            let result = client
                .call(&crate::lean::daemon::Request::Session(
                    crate::lean::daemon::SessionRequest::Sessions {
                        conversation: active.conversation.clone(),
                    },
                ))
                .and_then(|value| serde_json::from_value(value).map_err(crate::Error::from));
            let _ = updates.send(Update::WorkbenchSessions {
                conversation: active,
                generation,
                request_id,
                result: result.map_err(|error| error.to_string()),
            });
        });
    }

    fn restore_details(&mut self, key: &str) {
        self.remember_workbench();
        let active = self.active_conversation_key();
        if let Some(saved) = self.detail_states.remove(&(active, key.to_owned())) {
            self.details = Some(saved);
            if let Some(details) = &mut self.details {
                details.fetch_in_flight = false;
                details.editing = false;
                details.native_focus = false;
                details.result_loading = None;
                details.prepare_workbench_details(None, self.navigation.presentation().tab);
            }
            return;
        }
        let presentation = self.navigation.presentation();
        if let Some(details) = &mut self.details {
            details.switch_key(key.to_owned());
            details.selected_round = presentation.round;
            details.prepare_workbench_details(None, presentation.tab);
        } else {
            let mut details = Details::new(key.to_owned());
            details.bind(self.active_conversation_key());
            details.drafts = std::rc::Rc::clone(&self.agent_drafts);
            details.scroll_memory = self
                .details_scroll_memory
                .iter()
                .filter(|((target, _), _)| target == key)
                .map(|(key, value)| (key.clone(), *value))
                .collect();
            details.query_memory = self
                .details_query_memory
                .iter()
                .filter(|((target, _), _)| target == key)
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            details.workbench_memory = self
                .workbench_memory
                .iter()
                .filter(|((target, _), _)| target == key)
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect();
            details.selected_round = presentation.round;
            details.restore_current_tab();
            details.prepare_workbench_details(None, presentation.tab);
            self.details = Some(details);
        }
    }

    fn resolve_details_task(&mut self) {
        if let Some(details) = &mut self.details {
            details.task_uuid = details
                .task_id()
                .and_then(|id| self.view.task_by_id(id))
                .and_then(|task| task.uuid.clone());
            if details.task_id().is_some() {
                details.prepare_workbench_details(None, self.navigation.presentation().tab);
            }
        }
    }
}

#[cfg(test)]
#[path = "fetch_tests.rs"]
mod result_fetch_tests;

impl DetailFetch {
    fn execute(self, client: &Client) -> Update {
        let Self {
            conversation,
            generation,
            request_id,
            key,
            selected,
            dialogue,
            source,
        } = self;
        let id = &conversation.conversation;
        let (plan, round, result) = match source {
            DetailSource::Task {
                plan,
                history_id,
                round,
                checks_only,
            } => {
                let snapshot = inspection::task_snapshot(
                    client,
                    id,
                    &plan,
                    &history_id,
                    selected,
                    checks_only,
                );
                (Some(plan), Some(round), snapshot)
            }
            DetailSource::Run { plan } => (
                plan,
                None,
                inspection::run_snapshot(client, id, &key, selected),
            ),
        };
        let result = result.and_then(|mut snapshot| {
            if dialogue {
                inspection::load_prompts(client, id, &key, &mut snapshot.task)?;
            }
            Ok(snapshot)
        });
        match result {
            Ok(snapshot) => Update::Task {
                conversation,
                plan,
                generation,
                request_id,
                key,
                round: round.unwrap_or_else(|| snapshot.task["round"].as_u64().unwrap_or(0)),
                task: snapshot.task,
                documents: snapshot.documents,
            },
            Err(error) => Update::TaskFailed {
                conversation,
                plan: plan.unwrap_or_default(),
                generation,
                request_id,
                key,
                error: error.to_string(),
            },
        }
    }
}

impl App {
    pub(in crate::lean::tui) fn remember_workbench(&mut self) {
        if let Some(details) = &self.details {
            let mut saved = details.clone();
            // A saved panel owns only its target's tab state. Copying the
            // conversation-wide maps into every panel grows quadratically.
            saved
                .scroll_memory
                .retain(|(key, _), _| key == &details.key);
            saved.query_memory.retain(|(key, _), _| key == &details.key);
            saved
                .workbench_memory
                .retain(|(key, _), _| key == &details.key);
            let target = if details.key == "conversation" {
                WorkbenchTarget::Session
            } else {
                WorkbenchTarget::Agent(details.key.clone())
            };
            if let Some(presentation) = self.navigation.presentations.get(&target) {
                saved.workbench_memory.insert(
                    (details.key.clone(), presentation.tab),
                    (details.scroll, details.query.clone()),
                );
            }
            let conversation_key = details.conversation_key();
            self.detail_states
                .insert((conversation_key.clone(), details.key.clone()), saved);
            if let Some(diff) = &self.diff {
                self.diff_states
                    .insert((conversation_key, details.key.clone()), diff.clone());
            }
        }
    }
}
