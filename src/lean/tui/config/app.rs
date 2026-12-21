use super::super::App;
use super::super::Update;
use super::super::config;
use crate::lean::daemon::Request;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

impl App {
    pub(in crate::lean::tui) fn config_key(&mut self, key: KeyEvent) -> bool {
        if !self
            .config_editor
            .as_ref()
            .is_some_and(|editor| editor.visible)
        {
            return false;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('p') {
            return false;
        } else if key.code == KeyCode::F(1) {
            self.show_help(super::super::palette::Help::Picker);
        } else if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('r') {
            self.reload_config();
        } else if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('s') {
            self.save_config();
        } else if let Some(editor) = self.config_editor.as_mut() {
            // Sync the canonical owning project directory before any
            // discovery resolution, so a fetch launched from a frontend
            // started in another project (or with a global config path)
            // still runs in the project whose editor is on screen.
            if let Some(owner) = self
                .projects
                .get(self.active_project)
                .map(|project| project.path.clone())
            {
                editor.set_owner_directory(&owner);
            }
            editor.key(key);
            // The picker's fetch runs outside the editor: fields keep
            // editing while the listing runs, and the reply returns as an
            // Update the staleness guard checks.
            if let Some(mut fetch) = editor.take_discovery_fetch() {
                // Tag the fetch with the owning project's identity so its
                // reply routes back here even after a project switch.
                fetch.project = self.client.state_dir().to_string_lossy().into_owned();
                self.start_discovery_fetch(fetch);
            }
        }
        true
    }

    /// Register and launch one discovery fetch, retiring any previous run
    /// for the same project/editor first so a superseded listing cannot
    /// outlive the fetch that replaced it. Runs for other projects stay
    /// live: their replies route to their own background drafts.
    fn start_discovery_fetch(&mut self, fetch: config::DiscoveryFetch) {
        let key = (fetch.project.clone(), fetch.editor_path.clone());
        self.discovery_runs.retain(|(project, editor, run)| {
            if (project.as_str(), editor.as_str()) == (key.0.as_str(), key.1.as_str()) {
                run.cancel();
                false
            } else {
                true
            }
        });
        let run = config::spawn_discovery_fetch(fetch, self.updates.clone());
        self.discovery_runs.push((key.0, key.1, run));
    }

    /// Cancel every live discovery run without waiting; workers kill
    /// their children and exit on their own.
    pub(in crate::lean::tui) fn cancel_discovery(&mut self) {
        for (_, _, run) in &self.discovery_runs {
            run.cancel();
        }
    }

    /// Cancel and join every live discovery run within a bounded grace
    /// period, on normal quit and on error returns from the event loop.
    pub(in crate::lean::tui) fn shutdown_discovery(&mut self) {
        for (_, _, run) in self.discovery_runs.drain(..) {
            let mut run = run;
            let _ = run.shutdown(std::time::Duration::from_secs(2));
        }
    }

    fn reload_config(&mut self) {
        if let Some(editor) = self.config_editor.as_mut().filter(|editor| !editor.pending) {
            editor.pending = true;
            editor.reload_requested = true;
            self.config_request(
                Request::Control(crate::lean::daemon::ControlRequest::GetConfig),
                false,
            );
        }
    }

    fn save_config(&mut self) {
        let Some(editor) = self.config_editor.as_mut().filter(|editor| !editor.pending) else {
            return;
        };
        let Some(toml) = editor.source() else {
            // `source` records structured issues and focuses the first one,
            // including section-level issues which have no leaf of their own.
            return;
        };
        // Store the exact submitted TOML so the reply is verified against
        // this payload instead of re-emitting (and re-diagnosing) the draft.
        editor.pending_source = Some(toml.clone());
        editor.pending = true;
        editor.status = "Applying...".into();
        let expected_revision = crate::hash(&editor.base_source);
        self.config_request(
            Request::Control(crate::lean::daemon::ControlRequest::SetConfig {
                toml,
                expected_revision,
            }),
            true,
        );
    }

    pub(in crate::lean::tui) fn open_config(&mut self) {
        if let Some(editor) = &mut self.config_editor {
            editor.visible = true;
            if editor.pending {
                return;
            }
            editor.pending = true;
        }
        self.config_request(
            Request::Control(crate::lean::daemon::ControlRequest::GetConfig),
            false,
        );
    }

    fn config_request(&self, request: Request, save: bool) {
        let client = self.client.clone();
        let updates = self.updates.clone();
        let project = self.client.state_dir().to_string_lossy().into_owned();
        let expected = self.config_save_guard(save);
        std::thread::spawn(move || {
            let reply = config_reply(client, request, expected);
            let _ = updates.send(Update::Config {
                project,
                save,
                reply,
            });
        });
    }

    fn config_save_guard(&self, save: bool) -> Option<(String, String)> {
        save.then_some(self.config_editor.as_ref())
            .flatten()
            .map(|editor| (editor.base_source.clone(), editor.path.clone()))
    }
}

fn config_reply(
    client: crate::lean::daemon::Client,
    request: Request,
    expected: Option<(String, String)>,
) -> Result<serde_json::Value, String> {
    if let Some((source, path)) = expected {
        let current_reply = client
            .call(&Request::Control(
                crate::lean::daemon::ControlRequest::GetConfig,
            ))
            .map_err(|error| error.to_string())?;
        let current = config::ConfigEditor::from_reply(current_reply).map_err(|error| {
            // A response which cannot be parsed or semantically validated
            // cannot prove that the file is unchanged. Latch the same
            // external-edit guard as a source mismatch, while retaining the
            // raw parser/validator reason for the user.
            format!(
                "Configuration changed externally: preflight GetConfig reply could not be validated; draft preserved: {error}"
            )
        })?;
        if current.base_source != source || current.path != path {
            return Err("Configuration changed externally. Reopen it (F8) or use Ctrl+R to reload; draft preserved.".into());
        }
    }
    client.call(&request).map_err(|error| error.to_string())
}
