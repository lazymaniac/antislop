use super::super::palette::Action;
use super::super::*;
use super::confirm::ConfirmAction;

fn conversation_subject(branch: Option<&str>, goal: &str, id: &str, dot: &str) -> String {
    if let Some((_, slug)) = branch.and_then(|branch| branch.split_once('/'))
        && !slug.is_empty()
        && !slug.contains('/')
    {
        return view::clean_line(&slug.replace('-', " "));
    }
    let goal = goal.split_whitespace().collect::<Vec<_>>().join(" ");
    if goal.is_empty() {
        format!("New session {dot} {id}")
    } else {
        view::clean_line(&goal)
    }
}

fn conversation_title(value: &Value, id: &str, current: bool) -> String {
    let status = value["status"].as_str().unwrap_or("idle");
    let status = match value["status_error"].as_str() {
        Some(error) => format!("{status}: {}", view::clean_line(error)),
        None => status.to_owned(),
    };
    let mark = if current { "(current) " } else { "" };
    let total = value["tasks_total"].as_u64().unwrap_or(0);
    let subject = conversation_subject(
        value["branch"].as_str(),
        value["goal"].as_str().unwrap_or_default(),
        id,
        "·",
    );
    if total == 0 {
        format!("{mark}{subject} · {status}")
    } else {
        let done = value["tasks_done"].as_u64().unwrap_or(0);
        format!("{mark}{subject} · {status} · {done}/{total} tasks")
    }
}

impl App {
    pub(in crate::lean::tui) fn session_subject(&self, dot: &str) -> String {
        let conversation = self.projects.get(self.active_project).and_then(|project| {
            project
                .conversations
                .iter()
                .find(|item| item["id"] == self.conversation)
        });
        let branch = self
            .view
            .session_branch
            .as_deref()
            .or_else(|| conversation.and_then(|item| item["branch"].as_str()));
        let goal = conversation
            .and_then(|item| item["goal"].as_str())
            .filter(|goal| !goal.trim().is_empty())
            .or_else(|| {
                self.view
                    .messages
                    .iter()
                    .find(|message| message.kind == "user" && !message.text.trim().is_empty())
                    .map(|message| message.text.as_str())
            })
            .unwrap_or_default();
        conversation_subject(branch, goal, &self.conversation, dot)
    }

    fn is_active_conversation(&self, id: &str, project: &str) -> bool {
        id == self.conversation
            && self
                .projects
                .get(self.active_project)
                .is_none_or(|active| active.path.to_string_lossy() == project)
    }

    pub fn open_conversation_picker(&mut self) {
        let mut items = Vec::new();
        self.append_project_conversations(&mut items, true);
        self.append_saved_conversations(&mut items);
        self.ensure_active_conversation(&mut items);
        let mut picker = Picker::new(Kind::Conversations);
        if let Some((index, item)) = items
            .iter()
            .enumerate()
            .find(|(_, item)| self.is_active_conversation(&item.id, &item.project))
        {
            picker.selected = index;
            picker.current_conversation = Some(Action::SwitchConversation {
                id: item.id.clone(),
                project: item.project.clone(),
            });
        }
        picker.conversations = items;
        picker.status = Some("Loading sessions...".into());
        self.picker = Some(picker);
        self.conversations_request_id = self.conversations_request_id.wrapping_add(1);
        let request_id = self.conversations_request_id;
        let client = self.client.clone();
        let updates = self.updates.clone();
        let state_dir = client.state_dir().to_string_lossy().into_owned();
        std::thread::spawn(move || {
            let result = client.call(&Request::Control(
                crate::lean::daemon::ControlRequest::Conversations,
            ));
            let _ = updates.send(Update::Conversations {
                state_dir,
                request_id,
                result: result.map_err(|error| error.to_string()),
            });
        });
    }

    pub(in crate::lean::tui) fn apply_conversations(
        &mut self,
        state_dir: String,
        request_id: u64,
        result: std::result::Result<Value, String>,
    ) {
        if state_dir != self.client.state_dir().to_string_lossy()
            || request_id != self.conversations_request_id
            || !self
                .picker
                .as_ref()
                .is_some_and(|picker| picker.kind == Kind::Conversations)
        {
            return;
        }
        // Every outcome below changes the status line or the list.
        if let Some(picker) = &mut self.picker {
            picker.invalidate_drawn();
        }
        let values = match result {
            Ok(Value::Array(values)) => values,
            Ok(_) => {
                self.picker.as_mut().unwrap().status = Some("Invalid session list response".into());
                return;
            }
            Err(error) => {
                self.picker.as_mut().unwrap().status = Some(error.clone());
                self.notice = Some(error);
                return;
            }
        };
        let mut items = values
            .iter()
            .filter_map(|value| self.daemon_conversation(value))
            .collect::<Vec<_>>();
        self.append_project_conversations(&mut items, false);
        self.append_saved_conversations(&mut items);
        self.ensure_active_conversation(&mut items);
        let current = items
            .iter()
            .find(|item| self.is_active_conversation(&item.id, &item.project))
            .map(|item| Action::SwitchConversation {
                id: item.id.clone(),
                project: item.project.clone(),
            });
        let delete_target = {
            let picker = self.picker.as_mut().unwrap();
            picker.current_conversation = current;
            picker.set_conversations(items, &self.view);
            picker.delete_target.clone()
        };
        let delete_pending = delete_target.as_ref().is_some_and(|target| {
            let daemon = self
                .projects
                .iter()
                .find(|project| project.path.to_string_lossy() == target.project)
                .map(|project| project.daemon_key())
                .unwrap_or_else(|| self.daemon_key());
            self.conversation_deletions.contains(&ConversationKey {
                daemon,
                conversation: target.id.clone(),
            })
        });
        if !delete_pending {
            self.picker.as_mut().unwrap().status = None;
        }
    }

    fn daemon_conversation(&self, value: &Value) -> Option<palette::ConversationItem> {
        let project = value["project"].as_str().unwrap_or_default();
        let active_path = self
            .projects
            .get(self.active_project)
            .map(|project| project.path.to_string_lossy().into_owned());
        if self.projects.is_empty() && !project.is_empty() {
            let basename = std::path::Path::new(project)
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(project);
            if project != self.project && basename != self.project {
                return None;
            }
        }
        if !project.is_empty()
            && active_path
                .as_deref()
                .is_some_and(|active| active != project)
            && self
                .projects
                .iter()
                .all(|candidate| candidate.path.to_string_lossy() != project)
        {
            return None;
        }
        let id = value["id"].as_str()?.to_owned();
        if id.is_empty() {
            return None;
        }
        let project = if project.is_empty() {
            active_path.unwrap_or_default()
        } else {
            project.to_owned()
        };
        if self
            .deleted_conversations
            .contains_key(&self.conversation_key(&id))
        {
            return None;
        }
        Some(palette::ConversationItem {
            title: conversation_title(value, &id, self.is_active_conversation(&id, &project)),
            project,
            id,
        })
    }

    fn append_project_conversations(
        &self,
        items: &mut Vec<palette::ConversationItem>,
        include_active: bool,
    ) {
        for (index, project) in self.projects.iter().enumerate() {
            if index == self.active_project && !include_active {
                continue;
            }
            for conversation in &project.conversations {
                let Some(id) = conversation["id"].as_str().filter(|id| !id.is_empty()) else {
                    continue;
                };
                if self
                    .deleted_conversations
                    .contains_key(&ConversationKey::new(project.client.state_dir(), id))
                {
                    continue;
                }
                if items
                    .iter()
                    .any(|item| item.id == id && item.project == project.path.to_string_lossy())
                {
                    continue;
                }
                items.push(palette::ConversationItem {
                    title: conversation_title(
                        conversation,
                        id,
                        index == self.active_project && id == self.conversation,
                    ),
                    project: project.path.to_string_lossy().into_owned(),
                    id: id.to_owned(),
                });
            }
        }
    }

    fn append_saved_conversations(&self, items: &mut Vec<palette::ConversationItem>) {
        let active = self.active_conversation_key();
        for key in self.conversation_states.keys() {
            let project = self
                .conversation_projects
                .get(key)
                .map(|path| path.to_string_lossy().into_owned())
                .or_else(|| {
                    self.projects
                        .iter()
                        .find(|project| project.daemon_key() == key.daemon)
                        .map(|project| project.path.to_string_lossy().into_owned())
                })
                .unwrap_or_else(|| self.project.clone());
            if !items
                .iter()
                .any(|item| item.id == key.conversation && item.project == project)
            {
                let mark = if *key == active { "(current) " } else { "" };
                items.push(palette::ConversationItem {
                    id: key.conversation.clone(),
                    project,
                    title: format!("{mark}{} · saved state", key.conversation),
                });
            }
        }
    }

    fn ensure_active_conversation(&self, items: &mut Vec<palette::ConversationItem>) {
        if !self.conversation.is_empty()
            && !items
                .iter()
                .any(|item| self.is_active_conversation(&item.id, &item.project))
        {
            items.insert(
                0,
                palette::ConversationItem {
                    id: self.conversation.clone(),
                    project: self
                        .projects
                        .get(self.active_project)
                        .map(|project| project.path.to_string_lossy().into_owned())
                        .unwrap_or_else(|| self.project.clone()),
                    title: format!("(current) {} · active", self.session_subject("·")),
                },
            );
        }
    }

    pub(in crate::lean::tui) fn set_comment(&mut self, id: u64, status: &str) {
        if status == "deleted" {
            self.ask_confirmation(ConfirmAction::DeleteComment(id));
        } else {
            self.send_comment_status(id, status);
        }
    }

    pub(super) fn send_comment_status(&self, id: u64, status: &str) {
        self.request(
            Request::Conversation(crate::lean::daemon::ConversationRequest::CommentStatus {
                conversation: self.conversation.clone(),
                id,
                status: status.into(),
            }),
            None,
        );
    }

    pub(in crate::lean::tui) fn selection_context(&self) -> String {
        use std::hash::{Hash, Hasher};
        let details = self.details.as_ref().map(|details| {
            let mut query = std::collections::hash_map::DefaultHasher::new();
            details.query.hash(&mut query);
            (&details.key, details.content_tab(), query.finish())
        });
        // What scrolls the review screen's text away from a selection.
        let review = self.review.as_ref().filter(|review| review.visible);
        let review = review.map(|review| {
            let findings = &review.findings;
            let scrolled = (review.scroll, findings.top, findings.detail.scroll);
            (review.tab, findings.at, scrolled)
        });
        format!(
            "{}:{}:{}:{}:{:?}:{:?}:{review:?}",
            self.daemon_key().display(),
            self.conversation,
            self.generation,
            self.view.after,
            details,
            self.plan_view.as_ref().map(|p| &p.plan_id)
        )
    }

    pub(in crate::lean::tui) fn selection_blocked(&self) -> bool {
        use super::super::input_owner::{InputKind, InputOwner};
        !matches!(
            self.input_owner(InputKind::Mouse),
            InputOwner::Navigation
                | InputOwner::Composer
                | InputOwner::DetailsInput
                | InputOwner::Plan
                | InputOwner::Review
        ) || self.diff.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conversation_picker_uses_branch_slug_and_goal_fallback() {
        assert_eq!(
            conversation_title(
                &serde_json::json!({"branch":"feat/session-deletion","goal":"Add session deletion","status":"done"}),
                "session-id",
                false,
            ),
            "session deletion · done"
        );
        assert_eq!(
            conversation_title(
                &serde_json::json!({"branch":"fix/session-deletion-2","goal":"Fix session deletion","status":"idle"}),
                "session-id",
                true,
            ),
            "(current) session deletion 2 · idle"
        );
        let named = conversation_title(
            &serde_json::json!({"acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"  Add   session deletion ","status":"done"}),
            "session-id",
            false,
        );
        assert_eq!(named, "Add session deletion · done");
        assert_eq!(
            conversation_title(&serde_json::json!({"status":"idle"}), "session-id", false),
            "New session · session-id · idle"
        );
        assert_eq!(
            conversation_title(
                &serde_json::json!({"goal":"Old session","status":"failed","status_error":"session branch is missing"}),
                "session-id",
                false,
            ),
            "Old session · failed: session branch is missing"
        );
    }
}
