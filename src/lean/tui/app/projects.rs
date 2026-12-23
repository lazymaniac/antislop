use super::super::*;
use crate::lean::daemon::ControlRequest;
use crate::lean::paths::project_state;

impl App {
    /// Adds a connected project to the screen, once; its conversations are
    /// listed in the background from then on. Returns its place.
    pub fn register_project(&mut self, conn: workspace::ProjectConn) -> usize {
        if let Some(index) = self.projects.iter().position(|p| p.path == conn.path) {
            return index;
        }
        let _ = projects::Projects::from_env().and_then(|list| list.remember(&conn.path));
        let scope = self.attention.register(conn.client.state_dir(), &conn.path);
        spawn_project_poller(
            conn.client.clone(),
            conn.path.clone(),
            scope,
            self.updates.clone(),
        );
        self.projects.push(conn);
        self.projects.len() - 1
    }

    /// Makes a connected project the one on screen, showing `conversation`
    /// or the project's latest.
    pub fn switch_project(&mut self, index: usize, conversation: Option<String>) {
        let Some(conn) = self.projects.get(index).cloned() else {
            return;
        };
        let conversation = match conversation {
            Some(id) => id,
            None => match workspace::latest_or_new(&conn) {
                Ok(id) => id,
                Err(error) => {
                    self.notice = Some(format!("✗ {}: {error}", conn.name));
                    return;
                }
            },
        };
        let target = ConversationKey::new(conn.client.state_dir(), &conversation);
        if self.refuse_pending_deletion(&target) {
            return;
        }
        self.prepare_for_project_switch();
        self.restore_project_history(index, &conn);
        self.switch_config_workspace(&conn);
        self.active_project = index;
        self.client = conn.client.clone();
        self.project = conn.name.clone();
        self.conversation_projects.insert(target, conn.path.clone());
        self.activate_and_restore(conversation);
    }

    pub fn conversation_owner(&self, key: &ConversationKey) -> Option<std::path::PathBuf> {
        let key = ConversationKey::new(&key.daemon, &key.conversation);
        self.conversation_projects
            .get(&key)
            .cloned()
            .or_else(|| self.attention.owner(&key).map(std::path::Path::to_path_buf))
            .or_else(|| {
                self.projects
                    .iter()
                    .find(|project| {
                        attention::daemon_key(project.client.state_dir()) == key.daemon
                            && project
                                .conversations
                                .iter()
                                .any(|item| item["id"] == key.conversation)
                    })
                    .map(|project| project.path.clone())
            })
    }

    pub fn switch_to_conversation(
        &mut self,
        key: &ConversationKey,
        owner: Option<&std::path::Path>,
    ) -> std::result::Result<(), String> {
        let target = ConversationKey::new(&key.daemon, &key.conversation);
        if self.refuse_pending_deletion(&target) {
            return Err(self
                .notice
                .clone()
                .unwrap_or_else(|| "Session deletion is pending".into()));
        }
        if self.projects.is_empty() {
            if target.daemon != self.daemon_key() {
                let msg = format!(
                    "Daemon {} is not connected; session was not opened",
                    target.daemon.display()
                );
                self.notice = Some(format!("✗ {msg}"));
                return Err(msg);
            }
            if target != self.active_conversation_key() {
                self.open(target.conversation);
            }
            return Ok(());
        }
        let owner_path = owner
            .map(std::path::Path::to_path_buf)
            .or_else(|| self.conversation_owner(&target));
        let Some(owner_path) = owner_path else {
            let msg = "Session project is unknown; session was not opened".to_owned();
            self.notice = Some(format!("✗ {msg}"));
            return Err(msg);
        };
        let Some(index) = self.project_index(&owner_path) else {
            return Err(self.reject_unavailable_project(&owner_path));
        };
        self.switch_within_project(index, &owner_path, target)
    }

    pub(in crate::lean::tui) fn switch_within_project(
        &mut self,
        index: usize,
        owner: &std::path::Path,
        target: ConversationKey,
    ) -> std::result::Result<(), String> {
        let project_daemon = attention::daemon_key(self.projects[index].client.state_dir());
        if project_daemon != target.daemon {
            return Err(self.reject_foreign_owner(owner, &project_daemon, &target));
        }
        if index != self.active_project {
            self.switch_project(index, Some(target.conversation));
        } else if target != self.active_conversation_key() {
            self.open(target.conversation);
        }
        Ok(())
    }

    pub(in crate::lean::tui) fn reject_unavailable_project(
        &mut self,
        owner: &std::path::Path,
    ) -> String {
        let msg = format!(
            "Project connection for {} is unavailable; session was not opened",
            owner.display()
        );
        self.notice = Some(format!("✗ {msg}"));
        msg
    }

    fn reject_foreign_owner(
        &mut self,
        owner: &std::path::Path,
        owner_daemon: &std::path::Path,
        target: &ConversationKey,
    ) -> String {
        let msg = format!(
            "Owner worktree {} belongs to daemon {}, not {}; session was not opened",
            owner.display(),
            owner_daemon.display(),
            target.daemon.display()
        );
        self.notice = Some(format!("✗ {msg}"));
        msg
    }

    pub fn switch_to_attention(
        &mut self,
        record: &attention::AttentionRecord,
    ) -> std::result::Result<(), String> {
        let target = ConversationKey::new(
            &record.key.conversation.daemon,
            &record.key.conversation.conversation,
        );
        if self.refuse_pending_deletion(&target) {
            return Err(self
                .notice
                .clone()
                .unwrap_or_else(|| "Session deletion is pending".into()));
        }
        if let Some(index) = self.project_index(&record.owner) {
            return self.switch_within_project(index, &record.owner, target);
        }
        let canonical = record.owner.canonicalize().map_err(|error| {
            let msg = format!(
                "Owner worktree {} is unavailable: {error}",
                record.owner.display()
            );
            self.notice = Some(format!("✗ {msg}"));
            msg
        })?;
        if !canonical.is_dir() {
            let msg = format!("Owner worktree {} is not a directory", canonical.display());
            self.notice = Some(format!("✗ {msg}"));
            return Err(msg);
        }
        let existing_client = self
            .projects
            .iter()
            .find(|project| attention::daemon_key(project.client.state_dir()) == target.daemon)
            .map(|project| project.client.clone())
            .or_else(|| {
                (self.projects.is_empty() && self.daemon_key() == target.daemon)
                    .then(|| self.client.clone())
            });
        let Some(existing_client) = existing_client else {
            let msg = format!(
                "Daemon {} is not connected; session was not opened",
                target.daemon.display()
            );
            self.notice = Some(format!("✗ {msg}"));
            return Err(msg);
        };
        let owner_state = project_state(&canonical).map_err(|error| {
            let msg = format!(
                "Could not resolve daemon for {}: {error}",
                canonical.display()
            );
            self.notice = Some(format!("✗ {msg}"));
            msg
        })?;
        let owner_daemon = attention::daemon_key(&owner_state);
        if owner_daemon != target.daemon {
            return Err(self.reject_foreign_owner(&canonical, &owner_daemon, &target));
        }
        let index = self.register_project(workspace::ProjectConn::new(canonical, existing_client));
        self.switch_project(index, Some(target.conversation));
        Ok(())
    }

    pub fn switch_to_attention_key(
        &mut self,
        key: &attention::AttentionKey,
    ) -> std::result::Result<(), String> {
        let Some(record) = self.attention.get(key) else {
            let msg = format!(
                "Attention entry for {} is no longer present",
                key.conversation.conversation
            );
            self.notice = Some(format!("✗ {msg}"));
            return Err(msg);
        };
        self.switch_to_attention(&record)
    }

    pub(in crate::lean::tui) fn project_index(&self, path: &std::path::Path) -> Option<usize> {
        if let Some(index) = self.projects.iter().position(|p| p.path == path) {
            return Some(index);
        }
        let canonical = path.canonicalize().ok()?;
        self.projects.iter().position(|p| p.path == canonical)
    }

    /// Opens a project by directory, or switches to it if it is open. The
    /// selected directory supplies its own project configuration.
    pub fn open_project(&mut self, path: &str) {
        let path = expand_home(path);
        if let Ok(canonical) = path.canonicalize()
            && let Some(index) = self.projects.iter().position(|p| p.path == canonical)
        {
            self.switch_project(index, None);
            return;
        }
        let executable = match self.client.frontend_binary() {
            Ok(executable) => executable,
            Err(error) => {
                self.notice = Some(format!("✗ {error}"));
                return;
            }
        };
        let updates = self.updates.clone();
        std::thread::spawn(move || {
            let update = match workspace::connect(&path, &executable) {
                Ok(conn) => match workspace::latest_or_new(&conn) {
                    Ok(id) => Update::ProjectReady {
                        conn: Box::new(conn),
                        conversation: Some(id),
                    },
                    Err(error) => Update::Notice(format!("✗ {error}")),
                },
                Err(error) => Update::Notice(format!("✗ {error}")),
            };
            let _ = updates.send(update);
        });
    }

    /// The projects open here and those opened before, to pick from.
    pub fn open_projects_picker(&mut self) {
        let mut items = self.open_project_items();
        self.append_remembered_projects(&mut items);
        let mut picker = Picker::new(Kind::Projects);
        picker.projects = items;
        self.picker = Some(picker);
    }

    fn restore_project_history(&mut self, index: usize, conn: &workspace::ProjectConn) {
        if self.active_project != index && self.history_path.is_some() {
            self.load_history(conn.client.state_dir());
        }
    }

    fn switch_config_workspace(&mut self, conn: &workspace::ProjectConn) {
        if self.client.state_dir() == conn.client.state_dir() {
            return;
        }
        if let Some(mut editor) = self.config_editor.take() {
            editor.visible = false;
            self.config_drafts.insert(
                self.client.state_dir().to_string_lossy().into_owned(),
                editor,
            );
        }
        self.config_editor = self
            .config_drafts
            .remove(conn.client.state_dir().to_string_lossy().as_ref());
    }

    fn open_project_items(&self) -> Vec<palette::ProjectItem> {
        self.projects
            .iter()
            .enumerate()
            .map(|(index, project)| project_item(project, index == self.active_project))
            .collect()
    }

    fn append_remembered_projects(&self, items: &mut Vec<palette::ProjectItem>) {
        if let Ok(list) = projects::Projects::from_env() {
            items.extend(
                list.list()
                    .into_iter()
                    .filter(|path| !self.projects.iter().any(|p| p.path == *path))
                    .map(remembered_project_item),
            );
        }
    }
}

/// Lists the project's conversations in the background and, while it is the
/// daemon's polling connection, what needs the user across the daemon.
fn spawn_project_poller(
    client: Client,
    path: std::path::PathBuf,
    scope: std::sync::Arc<attention::DaemonScope>,
    updates: UpdateSender,
) {
    std::thread::spawn(move || {
        loop {
            if let Ok(list) = client.call(&Request::Control(ControlRequest::Conversations)) {
                let conversations = list
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|item| item["project"] == path.to_string_lossy().as_ref())
                    .cloned()
                    .collect();
                if updates
                    .send(Update::ProjectStatus {
                        daemon: scope.daemon.clone(),
                        path: path.clone(),
                        conversations,
                    })
                    .is_err()
                {
                    return;
                }
            }
            if let Some((generation, serial)) = scope.poll_turn(&path) {
                let reply = client
                    .call(&Request::Control(ControlRequest::Attention))
                    .map_err(|error| error.to_string());
                let update = Update::Attention {
                    daemon: scope.daemon.clone(),
                    generation,
                    serial,
                    reply,
                };
                if updates.send(update).is_err() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}

fn project_item(project: &workspace::ProjectConn, current: bool) -> palette::ProjectItem {
    let (working, attention) = project.badges();
    let mut title = format!("{} · {}", project.name, project.path.display());
    if current {
        title.push_str(" (current)");
    }
    if working > 0 {
        title.push_str(&format!("  ●{working}"));
    }
    if attention > 0 {
        title.push_str(&format!("  !{attention}"));
    }
    palette::ProjectItem {
        path: project.path.to_string_lossy().into_owned(),
        title,
    }
}

fn remembered_project_item(path: std::path::PathBuf) -> palette::ProjectItem {
    palette::ProjectItem {
        title: format!(
            "{} · {} (not open)",
            workspace::name_of(&path),
            path.display()
        ),
        path: path.to_string_lossy().into_owned(),
    }
}
