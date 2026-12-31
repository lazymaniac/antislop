use super::*;
use crate::lean::tui::app::compose;
use crate::lean::tui::{ConversationKey, Screen};

impl App {
    #[cfg(test)]
    pub(in crate::lean::tui) fn bind_native_input_for_test(&mut self) -> mpsc::Receiver<Command> {
        let details = self.details.as_mut().expect("Workbench details");
        if details.native_areas[0].is_empty() {
            details.native_areas[0] = Rect::new(1, 1, 50, 12);
        }
        let area = details.native_areas[0];
        let (role, identity) = self
            .workbench_native_binding(self.details.as_ref().unwrap())
            .expect("live terminal owner");
        let (commands, received) = mpsc::sync_channel(16);
        self.native_views.insert(
            (self.active_conversation_key(), role),
            View {
                state: Arc::new(std::sync::Mutex::new(Snapshot::default())),
                commands,
                stop: Arc::new(AtomicBool::new(false)),
                dimensions: (area.width, area.height),
                identity,
            },
        );
        received
    }

    pub(in crate::lean::tui) fn sync_native_views(&mut self) {
        let wanted = self.wanted_native_view();
        let active = self.active_conversation_key();
        let mut retired = false;
        let mut discovered = false;
        self.native_views.retain(|(conversation, role), view| {
            let same_role = wanted
                .as_ref()
                .filter(|entry| conversation == &active && role == &entry.role);
            if same_role.is_some_and(|entry| view.identity == entry.identity) {
                return true;
            }
            // Discovering the first identity keeps focus. A replacement session releases it.
            discovered |= same_role.is_some() && view.identity.starts_with("waiting:");
            retired = true;
            false
        });
        if let Some(details) = &mut self.details {
            details.native.clear();
            if retired {
                details.native_focus = false;
            }
        }
        if retired && !discovered && self.navigation.screen == Screen::Workbench {
            self.navigation
                .update_presentation(|presentation| presentation.native_input = false);
        }
        let Some(WantedView {
            role,
            identity,
            area,
        }) = wanted
        else {
            return;
        };
        let controller = self
            .native_views
            .entry((active, role.clone()))
            .or_insert_with(|| {
                View::start(
                    self.client.clone(),
                    self.conversation.clone(),
                    role.clone(),
                    area.width,
                    area.height,
                    self.updates.clone(),
                    identity,
                )
            });
        controller.resize(area.width, area.height);
        let snapshot = controller.state.lock().expect("native view").clone();
        if let Some(details) = &mut self.details {
            details.native.insert(role, snapshot);
        }
    }

    fn wanted_native_view(&self) -> Option<WantedView> {
        let details = self.details.as_ref()?;
        let area = details.native_areas[0];
        if self.navigation.screen != Screen::Workbench || area.is_empty() {
            return None;
        }
        let (role, identity) = self.workbench_native_binding(details)?;
        Some(WantedView {
            role,
            identity,
            area,
        })
    }

    fn native_binding(&self) -> Option<(String, String)> {
        if self.navigation.screen != Screen::Workbench {
            return None;
        }
        self.workbench_native_binding(self.details.as_ref()?)
    }

    pub(in crate::lean::tui) fn native_focused(&self) -> bool {
        if self.navigation.screen != Screen::Workbench
            || self.native_input_blocked()
            || !self.navigation.presentation().native_input
        {
            return false;
        }
        self.native_binding().is_some_and(|(role, identity)| {
            self.native_views
                .get(&(self.active_conversation_key(), role))
                .is_none_or(|view| view.identity == identity)
        })
    }

    /// The name of the agent whose terminal gets every key now.
    pub(in crate::lean::tui) fn typing_to(&self) -> Option<String> {
        self.native_focused()
            .then(|| view::agent_name(&self.terminal_agent()))
    }

    /// The agent of the terminal on the screen, by the id of its task.
    fn terminal_agent(&self) -> String {
        let owner = self.workbench_terminal_owner();
        crate::lean::task_role(&owner)
            .and_then(|(id, _)| self.view.task_by_id_or_uuid(id))
            .and_then(|task| Some(format!("{}:{}", owner.split_once(':')?.0, task.id)))
            .unwrap_or(owner)
    }

    /// Shows in the message field what the terminal on the screen did not take.
    pub(in crate::lean::tui) fn show_undelivered(&mut self) {
        let agent = if self.navigation.screen == Screen::Workbench {
            self.terminal_agent()
        } else {
            view::ORCHESTRATOR.into()
        };
        if self.input.is_empty() && self.undelivered_roles(&agent).next().is_some() {
            self.address_input(&agent);
        }
        self.insert_undelivered(&agent);
    }

    /// The keys that hold what the terminal of `agent` did not take. A task may
    /// be known by its id or by its uuid.
    fn undelivered_roles(&self, agent: &str) -> impl Iterator<Item = (ConversationKey, String)> {
        let conversation = self.active_conversation_key();
        let uuid = crate::lean::task_role(agent)
            .and_then(|(id, _)| self.view.task_by_id(id)?.uuid.as_deref())
            .and_then(|uuid| Some(format!("{}:{uuid}", agent.split_once(':')?.0)));
        let keys = [Some(agent.to_owned()), uuid].map(|role| Some((conversation.clone(), role?)));
        let held = keys.map(|key| key.filter(|key| self.undelivered.contains_key(key)));
        held.into_iter().flatten()
    }

    pub(in crate::lean::tui) fn native_send(&mut self, input: Input) {
        if let Some((role, _)) = self.native_binding() {
            if self.check_output_takes(&role, &input) {
                return;
            }
            let active = self.active_conversation_key();
            let sent = self
                .native_views
                .get(&(active.clone(), role.clone()))
                .is_some_and(|view| view.send(Command::Input(input.clone())).is_ok());
            if !sent {
                self.recover_native_input(&active, &role, input);
            }
        }
    }
    pub(in crate::lean::tui) fn recover_native_input(
        &mut self,
        conversation: &ConversationKey,
        role: &str,
        input: Input,
    ) {
        let text = recovered_input_text(input);
        if text.is_empty() {
            return;
        }
        // A resumed round attaches as `role#rN`, but a message goes to the role
        // itself; the text belongs where the user can open it.
        let recipient = role.split_once("#r").map_or(role, |(owner, _)| owner);
        let recipient = view::planning_family(recipient).unwrap_or(recipient);
        self.undelivered
            .entry((conversation.clone(), recipient.into()))
            .or_default()
            .push_str(&text);
    }

    /// Moves what the terminal of `key` did not take behind the written text,
    /// when that text goes to `key`.
    pub(in crate::lean::tui) fn insert_undelivered(&mut self, key: &str) {
        if compose::address(&self.input.text).0 != key {
            return;
        }
        for key in self.undelivered_roles(key).collect::<Vec<_>>() {
            let text = self.undelivered.remove(&key).unwrap_or_default();
            self.input.cursor = self.input.text.len();
            if !compose::address(&self.input.text).1.trim().is_empty() {
                self.input.insert_char('\n');
            }
            self.input.insert_str(&text);
        }
    }

    /// Opens the terminal on the screen again when it could not open or ended.
    pub(in crate::lean::tui) fn retry_missing_terminal(&mut self) {
        let Some((role, _)) = self.native_binding() else {
            return;
        };
        let key = (self.active_conversation_key(), role);
        let Some(view) = self.native_views.get(&key) else {
            return;
        };
        let missing = {
            let shown = view.state.lock().expect("native view");
            shown.screen.is_none() && (shown.absent.is_some() || shown.error.is_some())
        };
        if missing && let Err(error) = view.send(Command::Retry) {
            self.notice = Some(format!("✗ could not open the terminal again: {error}"));
        }
    }
}

impl App {
    pub(in crate::lean::tui) fn workbench_terminal_owner(&self) -> String {
        let presentation = self.navigation.presentation();
        if let Some(owner) = presentation.terminal_owner {
            return owner;
        }
        match &self.navigation.target {
            WorkbenchTarget::Session => "orchestrator".into(),
            WorkbenchTarget::Agent(role) => self
                .details
                .as_ref()
                .map_or_else(|| role.clone(), |details| details.composer_recipient(role)),
        }
    }

    pub(in crate::lean::tui) fn workbench_terminal_view_role(&self) -> String {
        self.details
            .as_ref()
            .and_then(|details| self.workbench_native_binding(details))
            .map(|(role, _)| role)
            .unwrap_or_else(|| self.workbench_terminal_owner())
    }

    fn workbench_native_binding(&self, details: &Details) -> Option<(String, String)> {
        let owner = self.workbench_terminal_owner();
        if details.historical_terminal(&owner) {
            return None;
        }
        let role = if view::is_planning_family(&owner) {
            if details.selected_round.is_some() && details.matches_terminal_owner(&owner) {
                let role = details.displayed_run_role()?;
                let turn = details.task.as_ref()?["_run"].as_str()?;
                return Some((role.to_owned(), format!("run:{turn}")));
            }
            self.newest_attempt_role(&owner)?
        } else {
            owner
        };
        let matching = details.matches_terminal_owner(&role).then_some(details);
        if let Some(round) = matching.and_then(|d| d.selected_round) {
            return Some((format!("{role}#r{round}"), format!("round:{round}")));
        }
        let identity = self.workbench_native_identity(matching, &role);
        Some((role, identity))
    }

    /// Prefer a fresh task snapshot. Otherwise use the latest session for this
    /// role, even when the Workbench is pinned to a different task.
    fn workbench_native_identity(&self, details: Option<&Details>, role: &str) -> String {
        let stale = details.is_some_and(|d| d.fetched_events < self.workbench_sessions_after);
        let session = details
            .filter(|_| !stale)
            .and_then(|d| native_session_id(d, role))
            .unwrap_or("waiting");
        let task = details.and_then(|d| d.task.as_ref());
        let round = task
            .filter(|_| crate::lean::task_role(role).is_some())
            .map(|task| task["round"].to_string());

        if (task.is_none() || session == "waiting")
            && let Some((index, last)) = self
                .workbench_sessions
                .iter()
                .filter(|s| s.role == role)
                .enumerate()
                .last()
        {
            let id = last.session_id.as_deref().unwrap_or("waiting");
            return match round {
                Some(round) => format!("{id}:{round}"),
                None => format!("{id}:run:{index}"),
            };
        }
        if stale {
            return format!("waiting:after:{}", self.workbench_sessions_after);
        }
        format!("{session}:{}", round.unwrap_or_default())
    }
}

struct WantedView {
    role: String,
    identity: String,
    area: Rect,
}

fn native_session_id<'a>(details: &'a Details, role: &str) -> Option<&'a str> {
    if let Some(task) = &details.task {
        let turns = task["native_sessions"]
            .as_array()
            .or_else(|| task["turns"].as_array())?;
        let turn = turns.iter().rfind(|turn| turn["role"] == role)?;
        turn["session_id"].as_str()
    } else {
        details
            .sessions
            .iter()
            .rfind(|session| session.role == role)?
            .session_id
            .as_deref()
    }
}

fn recovered_input_text(input: Input) -> String {
    match input {
        Input::Paste { text } => text,
        Input::Key { event }
            if !event
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            match event.code {
                KeyCode::Char(ch) => ch.to_string(),
                KeyCode::Enter => "\n".into(),
                _ => String::new(),
            }
        }
        _ => String::new(),
    }
}
