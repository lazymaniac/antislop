use super::super::*;
use serde_json::json;
use std::path::Path;

impl App {
    pub(super) fn apply_plan_history(&mut self, update: Update) {
        match update {
            Update::PlanHistory {
                conversation,
                generation,
                offset,
                reply,
            } => {
                if conversation == self.active_conversation_key()
                    && generation == self.generation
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
            _ => unreachable!("update routed to wrong handler"),
        }
    }

    pub(super) fn apply_config(&mut self, update: Update) {
        let Update::Config {
            project,
            save,
            reply,
        } = update
        else {
            unreachable!("update routed to wrong handler");
        };
        let active = project == self.client.state_dir().to_string_lossy();
        if save {
            self.apply_config_save(&project, active, reply);
        } else {
            self.refresh_config(&project, active, reply);
        }
    }

    /// A discovery reply routed by project identity: the active editor, or
    /// the background draft stored for a project switched away from, so a
    /// fetch started before a project switch still lands in its own editor.
    /// Stale generations and provider/binary/command/args drift are dropped
    /// inside the editor itself.
    pub(in crate::lean::tui) fn apply_model_candidates(&mut self, update: Update) {
        let Update::ModelCandidates {
            project,
            editor_path,
            profile_path,
            target,
            generation,
            result,
        } = update
        else {
            unreachable!("update routed to wrong handler");
        };
        let active = project == self.client.state_dir().to_string_lossy();
        let editor = if active {
            self.config_editor.as_mut()
        } else {
            self.config_drafts.get_mut(&project)
        };
        let Some(editor) = editor else {
            return;
        };
        editor.deliver_model_candidates(profile_path, target, &editor_path, generation, result);
    }

    fn apply_config_save(
        &mut self,
        project: &str,
        active: bool,
        reply: std::result::Result<Value, String>,
    ) {
        let editor = if active {
            self.config_editor.as_mut()
        } else {
            self.config_drafts.get_mut(project)
        };
        let had_editor = editor.is_some();
        if let Some(editor) = editor {
            let preserve = editor.preserve_on_reply;
            let external_conflict = reply
                .as_ref()
                .err()
                .is_some_and(|error| is_external_config_error(error));
            editor.pending = false;
            let submitted = editor.pending_source.take();
            let status = save_config(editor, submitted, reply.clone());
            if preserve {
                // The request is finished even when Escape hid the panel. Do
                // not let a later ordinary refresh mistake this for a new
                // reload request; the fields themselves were never replaced.
                editor.preserve_on_reply = false;
                editor.reload_requested = false;
            }
            if external_conflict {
                // A preflight/revision conflict is a latched save guard, not
                // merely a transient status. Keep the raw reason in the
                // latched status so later edits cannot erase recovery instructions.
                latch_conflict(editor, status.clone());
            } else {
                editor.status = status.clone();
            }
            if status != "Saved and applied live."
                && !status.starts_with("Applied live with warnings:")
            {
                // A failure belongs to the owning draft. Only the active
                // project surfaces it globally, bare; a background failure
                // stays on its own editor (or, with no editor, is labelled
                // with its owner) so it never reads as the active project's.
                if active {
                    self.notice = Some(status);
                }
                // Inactive failures stay on the owning draft; the active
                // project's notice is left untouched.
            }
        } else if !active
            && !had_editor
            && let Err(error) = reply
        {
            self.notice = Some(format!("{}: {error}", self.config_owner_label(project)));
        }
    }

    fn config_owner_label(&self, project: &str) -> String {
        self.projects
            .iter()
            .find(|owner| owner.client.state_dir() == std::path::Path::new(project))
            .map(|owner| owner.name.clone())
            .unwrap_or_else(|| project.to_owned())
    }

    fn refresh_config(
        &mut self,
        project: &str,
        active: bool,
        reply: std::result::Result<Value, String>,
    ) {
        match reply.and_then(config::ConfigEditor::from_reply) {
            Ok(fresh) => self.install_fresh_config(project, active, fresh),
            Err(error) => self.record_config_error(project, active, error),
        }
    }

    fn install_fresh_config(
        &mut self,
        project: &str,
        active: bool,
        mut fresh: config::ConfigEditor,
    ) {
        if active {
            return self.install_active_config(project, fresh);
        }
        fresh.visible = false;
        if let Some(editor) = self.config_drafts.get_mut(project) {
            if editor.refresh(fresh) {
                self.cancel_discovery_for_project(project);
            }
        } else {
            self.config_drafts.insert(project.to_owned(), fresh);
            self.cancel_discovery_for_project(project);
        }
    }

    fn install_active_config(&mut self, project: &str, mut fresh: config::ConfigEditor) {
        self.config_opening = false;
        if let Some(editor) = &mut self.config_editor {
            // A replaced editor discarded its discovery state (and
            // cache); its live runs must not deliver into the fresh
            // draft or outlive the reload.
            if editor.refresh(fresh) {
                self.cancel_discovery_for_project(project);
            }
        } else {
            // A reply that arrives must not take the place of the review
            // screen, or of what an attention jump landed on.
            let covered = self.landing_cover.as_ref();
            fresh.visible = !self.review_visible() && !covered.is_some_and(|cover| cover.settings);
            self.config_editor = Some(fresh);
            self.cancel_discovery_for_project(project);
        }
    }

    fn record_config_error(&mut self, project: &str, active: bool, error: String) {
        if active {
            self.config_opening = false;
        }
        let editor = if active {
            self.config_editor.as_mut()
        } else {
            self.config_drafts.get_mut(project)
        };
        let had_editor = editor.is_some();
        if let Some(editor) = editor {
            editor.pending = false;
            editor.reload_requested = false;
            editor.preserve_on_reply = false;
            record_config_request_error(editor, error.clone());
        }
        if active {
            self.notice = Some(error);
        } else if !had_editor {
            self.notice = Some(format!("{}: {error}", self.config_owner_label(project)));
        }
        // An inactive failure with an owning draft stays on that draft;
        // the active project's notice is left untouched.
    }

    pub(super) fn apply_conversation(&mut self, update: Update) {
        match update {
            Update::Conversation(key) => {
                if key.daemon == self.daemon_key() {
                    self.open(key.conversation);
                } else {
                    let _ = self.switch_to_conversation(&key, None);
                }
            }
            _ => unreachable!("update routed to wrong handler"),
        }
    }

    pub(super) fn apply_conversation_created(&mut self, update: Update) {
        let Update::ConversationCreated {
            project,
            state_dir,
            request_id,
            generation,
            result,
        } = update
        else {
            unreachable!("update routed to wrong handler");
        };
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

    pub(super) fn apply_project_ready(&mut self, update: Update) {
        match update {
            Update::ProjectReady { conn, conversation } => {
                let notice = conn.client.notice.clone();
                let index = self.register_project(*conn);
                self.switch_project(index, conversation);
                if notice.is_some() {
                    self.notice = notice;
                }
            }
            _ => unreachable!("update routed to wrong handler"),
        }
    }

    pub(super) fn apply_project_status(&mut self, update: Update) {
        match update {
            Update::ProjectStatus {
                daemon,
                path,
                mut conversations,
            } => {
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
            _ => unreachable!("update routed to wrong handler"),
        }
    }

    pub(super) fn apply_attention(&mut self, update: Update) {
        let Update::Attention {
            daemon,
            generation,
            serial,
            reply,
        } = update
        else {
            unreachable!("update routed to wrong handler");
        };
        self.attention.apply(&daemon, generation, serial, reply);
        self.sync_stop_reasons();
        self.try_complete_attention_landing();
    }

    /// The attention entries of every connected daemon.
    pub fn attention_queue(&self) -> &attention::AttentionQueue {
        &self.attention
    }

    pub(super) fn apply_notice(&mut self, update: Update) {
        let Update::Notice(text) = update else {
            unreachable!("update routed to wrong handler");
        };
        self.notice = Some(text);
    }
}

const CONFLICT_PREFIX: &str = "Conflict: ";

fn latch_conflict(editor: &mut config::ConfigEditor, error: String) {
    editor.conflict = true;
    // Retain the raw reason in the bounded history and recompose `status`
    // from it, so repeated distinct conflict/reload errors cannot grow the
    // status string without bound. The latched conflict flag (not the
    // string) is what preserves recovery guidance after later edits.
    editor.push_diagnostic_history(&error);
    let history = editor.diagnostic_history_text();
    editor.status = if history.is_empty() {
        format!("{CONFLICT_PREFIX}{error}")
    } else {
        format!("{CONFLICT_PREFIX}{history}")
    };
    // `source` takes its conflict branch and composes the same recovery
    // surface used by the renderer without changing any draft field.
    let _ = editor.source();
}

fn record_config_request_error(editor: &mut config::ConfigEditor, error: String) {
    if editor.conflict {
        latch_conflict(editor, error);
    } else {
        editor.status = error;
    }
}

fn is_external_config_error(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    error.contains("configuration changed externally")
        || error.contains("configuration changed: reload before saving")
        || error.contains("expected revision")
}

fn save_config(
    editor: &mut config::ConfigEditor,
    submitted: Option<String>,
    reply: std::result::Result<Value, String>,
) -> String {
    match reply.and_then(|value| apply_saved_config(editor, submitted, value.clone())) {
        Ok(value)
            if value["warnings"]
                .as_array()
                .is_some_and(|warnings| !warnings.is_empty()) =>
        {
            format!("Applied live with warnings: {}", value["warnings"])
        }
        Ok(_) => "Saved and applied live.".into(),
        Err(error) => error,
    }
}

fn apply_saved_config(
    editor: &mut config::ConfigEditor,
    submitted: Option<String>,
    value: Value,
) -> std::result::Result<Value, String> {
    // Parse the reply before looking at the current draft so a malformed
    // daemon payload always retains its own precise diagnostic. The shared
    // validator applies SetConfig's required envelope and consistency rules.
    let saved = config::ConfigEditor::from_save_reply(value.clone())?;
    if saved.path != editor.path {
        return Err("Configuration reply refers to a different file".into());
    }
    // Verify the echo against the exact TOML stored when the save was
    // issued; re-emitting would re-run draft validation and mutate field
    // diagnostics. Direct update delivery in tests and embedders has no
    // stored payload, so fall back to emitting the current draft there.
    let requested = match submitted {
        Some(toml) => toml,
        None => editor.source().ok_or_else(|| {
            "Invalid configuration reply: cannot verify SetConfig TOML without the requested draft"
                .to_owned()
        })?,
    };
    if saved.base_source != requested {
        return Err(
            "Invalid configuration reply: SetConfig TOML mismatch; reply differs from the requested draft"
                .into(),
        );
    }
    editor.applied(&requested);
    Ok(value)
}
