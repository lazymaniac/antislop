use super::super::view::{CODE_CHECKS, planning_family};
use super::*;
use crate::lean::tui::ConversationKey;

impl Details {
    pub(in crate::lean::tui) fn prepare_workbench_details(
        &mut self,
        previous: Option<crate::lean::tui::WorkbenchTab>,
        next: crate::lean::tui::WorkbenchTab,
    ) {
        let previous_state = (self.scroll, self.query.clone());
        self.workbench_tab = Some(next);
        self.conversation_comments.clear();
        self.selected_conversation_comment = None;
        self.reveal_attachment = false;
        if let Some(previous) = previous {
            self.workbench_memory
                .insert((self.key.clone(), previous), previous_state);
        }
        if let Some((scroll, query)) = self.workbench_memory.get(&(self.key.clone(), next)) {
            self.scroll = *scroll;
            self.query = query.clone();
        } else if previous.is_some() {
            self.scroll = 0;
            self.query.clear();
            if next == super::super::WorkbenchTab::Conversation {
                self.follow = self.selected_round.is_none();
            }
        }
        self.searching = false;
        self.show_info = next == crate::lean::tui::WorkbenchTab::Summary;
    }

    pub fn neighbour_tab(&self, steps: isize) -> usize {
        let tabs = tabs_for(&self.key);
        let at = tabs.iter().position(|tab| *tab == self.tab).unwrap_or(0) as isize;
        tabs[(at + steps).rem_euclid(tabs.len() as isize) as usize]
    }

    /// The tab a number key picks: the n-th (from 0) of this agent's tabs.
    pub fn nth_tab(&self, n: usize) -> Option<usize> {
        tabs_for(&self.key).get(n).copied()
    }

    pub fn switch_tab(&mut self, next: usize) {
        if self.workbench_tab.is_some() {
            self.save_current_tab();
            self.workbench_tab = None;
            self.restore_current_tab();
        }
        if next == self.tab || !tabs_for(&self.key).contains(&next) {
            return;
        }
        self.save_current_tab();
        self.tab = next;
        self.restore_current_tab();
        self.searching = false;
    }

    pub fn switch_key(&mut self, new_key: String) {
        self.save_current_tab();
        self.workbench_tab = None;
        self.key = new_key;
        self.conversation_comments.clear();
        self.selected_conversation_comment = None;
        self.reveal_attachment = false;
        let tabs = tabs_for(&self.key);
        if !tabs.contains(&self.tab) {
            self.tab = tabs[0];
        }
        self.fetch_in_flight = false;
        self.show_info = false;
        self.selected_round = None;
        self.resume_round = false;
        self.task_uuid = None;
        self.available_rounds.clear();
        self.documents.clear();
        self.selected_result_document = None;
        self.result_index.clear();
        self.result_index_membership.clear();
        self.result_metadata.clear();
        self.result_metadata_source = serde_json::Value::Null;
        self.result_selection_generation = self.result_selection_generation.wrapping_add(1);
        self.result_loading = None;
        self.result_error = None;
        self.resume_round = false;
        self.panel_scroll = [0; 2];
        self.panel_expanded = [false; 2];
        self.active_panel = 0;
        // A different element is a different task: its old record is gone.
        self.task = None;
        self.fetch_in_flight = false;
        self.fetched_round = None;
        self.fetched_generation = None;
        self.fetched_plan = None;
        self.fetch_failures = 0;
        self.fetch_retry_after = None;
        self.fetch_error = None;
        self.restore_current_tab();
        self.searching = false;
    }

    pub fn switch_role(&mut self) {
        let Some((role @ ("worker" | "reviewer"), id)) = self.key.split_once(':') else {
            return;
        };
        let other = if role == "worker" {
            "reviewer"
        } else {
            "worker"
        };
        let key = format!("{other}:{id}");
        self.save_current_tab();
        self.workbench_tab = None;
        self.key = key;
        self.tab = tabs_for(&self.key)[0];
        // Replies for the previous role are ignored; let this role refetch.
        self.fetch_in_flight = false;
        self.fetched_round = None;
        self.fetch_failures = 0;
        self.fetch_retry_after = None;
        self.fetch_error = None;
        self.result_loading = None;
        self.result_error = None;
        self.show_info = false;
        self.active_panel = 0;
        self.panel_scroll = [0; 2];
        self.panel_expanded = [false; 2];
        self.restore_current_tab();
        self.searching = false;
    }

    pub(in crate::lean::tui) fn composer_recipient(&self, key: &str) -> String {
        match (key.split_once(':'), &self.task_uuid) {
            (Some((role, _)), Some(uuid)) => format!("{role}:{uuid}"),
            _ => key.to_owned(),
        }
    }

    pub(in crate::lean::tui) fn bind(&mut self, key: ConversationKey) {
        self.daemon = key.daemon;
        self.conversation = key.conversation;
    }

    pub fn conversation_key(&self) -> ConversationKey {
        ConversationKey {
            daemon: self.daemon.clone(),
            conversation: self.conversation.clone(),
        }
    }

    pub fn composer_key(&self) -> (ConversationKey, String) {
        let keys = self.session_keys();
        let key = keys.get(self.active_panel).unwrap_or(&self.key);
        (self.conversation_key(), self.draft_owner(key))
    }

    pub(in crate::lean::tui) fn draft_owner(&self, key: &str) -> String {
        let recipient = self.composer_recipient(key);
        if recipient == CODE_CHECKS
            && let Some(ended) = &self.kept_draft_role
        {
            return ended.clone();
        }
        planning_family(&recipient)
            .map(str::to_owned)
            .unwrap_or(recipient)
    }

    pub(in crate::lean::tui) fn displayed_run_role(&self) -> Option<&str> {
        self.task.as_ref()?["turns"][0]["role"].as_str()
    }

    pub fn change_round(&mut self, view: &View, direction: isize) {
        let latest = self
            .task_id()
            .and_then(|id| view.tasks.iter().find(|task| task.id == id))
            .map_or_else(
                || {
                    self.available_rounds
                        .last()
                        .copied()
                        .unwrap_or(0)
                        .max(view.latest_family_round(&self.key))
                },
                |task| task.round,
            );
        let mut rounds = self.available_rounds.clone();
        if !rounds.contains(&latest) {
            rounds.push(latest);
            rounds.sort_unstable();
        }
        let current = self.selected_round.unwrap_or(latest);
        if let Some(index) = rounds.iter().position(|round| *round == current) {
            let next = (index as isize + direction)
                .clamp(0, rounds.len().saturating_sub(1) as isize) as usize;
            let round = rounds[next];
            if round == current {
                return;
            }
            self.selected_round = (round != latest).then_some(round);
            self.conversation_comments.clear();
            self.selected_conversation_comment = None;
            self.reveal_attachment = false;
            self.editing = false;
            self.task = None;
            self.documents.clear();
            self.selected_result_document = None;
            self.result_index.clear();
            self.result_index_membership.clear();
            self.result_metadata.clear();
            self.result_metadata_source = serde_json::Value::Null;
            self.result_selection_generation = self.result_selection_generation.wrapping_add(1);
            self.result_loading = None;
            self.result_error = None;
            self.resume_round = false;
            self.scroll = 0;
            self.panel_scroll = [0; 2];
            self.follow = false;
        }
    }

    pub fn save_current_tab(&mut self) {
        if let Some(tab) = self.workbench_tab {
            self.workbench_memory
                .insert((self.key.clone(), tab), (self.scroll, self.query.clone()));
            return;
        }
        self.scroll_memory
            .insert((self.key.clone(), self.tab), self.scroll);
        self.query_memory
            .insert((self.key.clone(), self.tab), self.query.clone());
    }

    pub fn restore_current_tab(&mut self) {
        if let Some(tab) = self.workbench_tab {
            let (scroll, query) = self
                .workbench_memory
                .get(&(self.key.clone(), tab))
                .cloned()
                .unwrap_or_default();
            self.scroll = scroll;
            self.query = query;
            self.follow = self.overview() && !self.show_info;
            self.pending_g = false;
            return;
        }
        self.scroll = *self
            .scroll_memory
            .get(&(self.key.clone(), self.tab))
            .unwrap_or(&0);
        self.follow = self.overview() && !self.show_info;
        self.pending_g = false;
        self.query = self
            .query_memory
            .get(&(self.key.clone(), self.tab))
            .cloned()
            .unwrap_or_default();
    }

    pub fn change_result_document(&mut self, direction: isize) {
        let keys = &self.result_index;
        if keys.is_empty() {
            self.selected_result_document = None;
            return;
        }
        let at = self
            .selected_result_document
            .as_ref()
            .and_then(|key| keys.iter().position(|item| item == key))
            .unwrap_or(0);
        let next = (at as isize + direction).rem_euclid(keys.len() as isize) as usize;
        self.selected_result_document = Some(keys[next].clone());
        self.result_selection_generation = self.result_selection_generation.wrapping_add(1);
        self.result_loading = None;
        self.result_error = None;
        self.reveal_attachment = true;
        self.follow = false;
    }

    /// Result documents available in Conversation.
    pub(in crate::lean::tui) fn visible_result_keys(&self) -> &[String] {
        &self.result_index
    }

    pub(in crate::lean::tui) fn has_result_key(&self, key: &str) -> bool {
        self.result_index_membership.contains(key)
    }

    /// Rebuild once per metadata update; rendering only borrows this cached order.
    pub(in crate::lean::tui) fn rebuild_result_index(&mut self) {
        let metadata = self
            .task
            .as_ref()
            .and_then(|task| task["_result_documents"].as_array())
            .cloned()
            .unwrap_or_default();
        let mut keys = Vec::new();
        let mut records = std::collections::HashMap::new();
        let mut membership = std::collections::HashSet::new();
        let mut artifacts = Vec::new();
        for item in &metadata {
            if let Some(id) = item["id"].as_str() {
                let key = format!("result_document:{id}");
                if membership.insert(key.clone()) {
                    artifacts.push(key.clone());
                }
                records.insert(key, item.clone());
            }
        }
        artifacts.sort();
        keys.extend(artifacts);
        let mut cached = self
            .documents
            .keys()
            .filter(|key| key.starts_with("result_document:") && membership.insert((*key).clone()))
            .cloned()
            .collect::<Vec<_>>();
        cached.sort();
        keys.extend(cached);
        let source = serde_json::Value::Array(metadata);
        self.result_index = keys;
        self.result_index_membership = membership;
        self.result_metadata = records;
        self.result_metadata_source = source;
        if self
            .selected_result_document
            .as_ref()
            .is_some_and(|key| !self.has_result_key(key))
        {
            self.selected_result_document = None;
            self.result_selection_generation = self.result_selection_generation.wrapping_add(1);
            self.result_loading = None;
            self.result_error = None;
        }
        if self.selected_result_document.is_none() {
            self.selected_result_document = self.result_index.first().cloned();
        }
    }
}
