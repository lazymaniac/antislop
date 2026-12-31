use super::super::*;
use serde_json::json;
use std::path::Path;

impl App {
    pub(super) fn apply_project_ready(
        &mut self,
        conn: workspace::ProjectConn,
        conversation: Option<String>,
    ) {
        let notice = conn.client.notice.clone();
        let index = self.register_project(conn);
        self.switch_project(index, conversation);
        if notice.is_some() {
            self.notice = notice;
        }
    }

    pub(super) fn apply_attention(
        &mut self,
        daemon: PathBuf,
        generation: u64,
        serial: u64,
        reply: std::result::Result<Value, String>,
    ) {
        self.attention.apply(&daemon, generation, serial, reply);
        self.sync_stop_reasons();
        self.try_complete_attention_landing();
    }

    pub(super) fn apply_plan_history(
        &mut self,
        conversation: ConversationKey,
        generation: u64,
        offset: usize,
        reply: std::result::Result<crate::lean::store::PlansPage, String>,
    ) {
        if self.is_current_update(&conversation, generation)
            && let Some(browser) = self
                .plan_history
                .as_mut()
                .filter(|browser| browser.offset == offset)
        {
            match reply {
                Ok(page) => browser.loaded(page),
                Err(error) => {
                    browser.loading = false;
                    browser.error = Some(error);
                }
            }
        }
    }

    pub(super) fn apply_conversation_created(
        &mut self,
        project: PathBuf,
        state_dir: PathBuf,
        request_id: u64,
        generation: u64,
        result: std::result::Result<String, String>,
    ) {
        let id = match result {
            Ok(id) if !id.is_empty() => id,
            Ok(_) => {
                self.notice = Some(format!(
                    "✗ {}: daemon returned an empty session id",
                    project.display()
                ));
                return;
            }
            Err(error) => {
                self.notice = Some(format!(
                    "✗ {}: {error} (session was not opened)",
                    project.display()
                ));
                return;
            }
        };
        let key = ConversationKey::new(&state_dir, &id);
        self.add_to_project_list(&project, key);
        let active_daemon = self.daemon_key();
        let created_daemon = attention::daemon_key(&state_dir);
        let active_project = self
            .projects
            .get(self.active_project)
            .map(|owner| owner.path.as_path());
        let project_is_active = active_project.map_or(project.as_os_str().is_empty(), |path| {
            path == project.as_path()
        });
        if request_id != self.new_conversation_request_id
            || generation != self.generation
            || !project_is_active
            || active_daemon != created_daemon
        {
            return;
        }
        self.open_created(&project, id);
        self.navigation.screen = Screen::Workbench;
        self.navigation.target = WorkbenchTarget::Session;
        self.enter_composer();
    }

    /// Lists a new session under its project before the next poll does.
    pub(in crate::lean::tui) fn add_to_project_list(
        &mut self,
        project: &Path,
        key: ConversationKey,
    ) {
        let id = &key.conversation;
        if let Some(owner) = self.projects.iter_mut().find(|owner| owner.path == project)
            && !owner.conversations.iter().any(|item| item["id"] == *id)
        {
            owner
                .conversations
                .push(json!({"id": id, "project": project.to_string_lossy()}));
        }
        self.conversation_projects
            .insert(key, project.to_path_buf());
    }

    pub(in crate::lean::tui) fn open_created(&mut self, project: &Path, id: String) {
        if let Some(index) = self.projects.iter().position(|owner| owner.path == project) {
            self.switch_project(index, Some(id));
        } else {
            self.open(id);
        }
    }

    pub(super) fn apply_project_status(
        &mut self,
        daemon: PathBuf,
        path: PathBuf,
        mut conversations: Vec<Value>,
    ) {
        let daemon = attention::daemon_key(&daemon);
        let present: std::collections::HashSet<String> = conversations
            .iter()
            .filter_map(|item| item["id"].as_str().map(str::to_owned))
            .collect();
        self.deleted_conversations.retain(|key, owner| {
            key.daemon != daemon || *owner != path || present.contains(&key.conversation)
        });
        conversations.retain(|item| {
            item["id"].as_str().is_none_or(|id| {
                !self.deleted_conversations.contains_key(&ConversationKey {
                    daemon: daemon.clone(),
                    conversation: id.to_owned(),
                })
            })
        });
        if let Some(project) = self.projects.iter_mut().find(|p| p.path == path) {
            project.conversations = conversations;
        }
    }

    /// The attention entries of every connected daemon.
    pub fn attention_queue(&self) -> &attention::AttentionQueue {
        &self.attention
    }
}
