use super::model::kind_names;
use super::model::{DetailPage, PresentationStop};
use super::*;
use crate::lean::tui::keymap;

impl ConfigEditor {
    pub(in crate::lean::tui) fn accepts_text(&self) -> bool {
        !self.pending
            && self.adding.is_none()
            && self.model_picker.is_none()
            && self.fallback_editor.is_none()
            && self.pager_detail.is_none()
            && self.selected_section.is_none()
            && !self.fields.is_empty()
    }

    /// Mark an ordinary edit without hiding a latched preflight conflict.
    /// Refresh-created conflicts intentionally retain the historical
    /// "Unsaved changes" status until `source` restores their guidance.
    pub(super) fn mark_unsaved(&mut self) {
        self.status = if self.conflict && self.status.starts_with(CONFLICT_PREFIX) {
            conflict_status(self)
        } else {
            "Unsaved changes".into()
        };
    }

    pub fn paste(&mut self, text: &str) {
        if self.pending
            || self.adding.is_some()
            || self.model_picker.is_some()
            || self.fallback_editor.is_some()
        {
            return;
        }
        if self.selected_fallback_field() {
            self.explain_list_editing();
            return;
        }
        if self.selected_section.is_some() {
            self.status = "Select a configuration field before pasting.".into();
            return;
        }
        let Some(field) = self.fields.get_mut(self.selected) else {
            self.status = "Select a configuration field before pasting.".into();
            return;
        };
        field.input.insert_str(&sanitize_single_line_paste(text));
        field.error = None;
        self.selected_section = None;
        self.mark_unsaved();
    }

    fn explain_list_editing(&mut self) {
        if !self.conflict {
            self.status = "Enter edits the fallback list.".into();
        }
    }

    fn show_addition(&mut self, section: String, choices: Vec<String>, index: usize) {
        if choices.is_empty() {
            self.adding = None;
            self.status = format!("Cannot add to {section}: no kinds are available.");
            return;
        }
        let index = index.min(choices.len() - 1);
        self.status = format!(
            "Add {}: {}  Tab/Up/Down: choose  Enter: add  Esc: cancel",
            section, choices[index]
        );
        self.adding = Some((section, choices, index));
    }

    fn addition_key(&mut self, key: KeyEvent) -> bool {
        let Some((section, choices, mut index)) = self.adding.take() else {
            return false;
        };
        if choices.is_empty() {
            self.status = format!("Cannot add to {section}: no kinds are available.");
            return true;
        }
        match key.code {
            KeyCode::Esc => self.status = "Addition cancelled".into(),
            KeyCode::Enter => self.add_kind(section, &choices[index.min(choices.len() - 1)]),
            _ => {
                match key.code {
                    KeyCode::Up | KeyCode::BackTab => {
                        index = (index + choices.len() - 1) % choices.len()
                    }
                    KeyCode::Down | KeyCode::Tab => index = (index + 1) % choices.len(),
                    _ => {}
                }
                self.show_addition(section, choices, index);
            }
        }
        true
    }

    fn first_entry_name(&self, section: &str) -> Option<String> {
        self.fields
            .iter()
            .find(|field| field.path.first().map(String::as_str) == Some(section))
            .and_then(|field| field.path.get(1).cloned())
    }

    fn add_kind(&mut self, section: String, name: &str) {
        let value = match section.as_str() {
            "providers" => serde_json::json!({"binary": name, "args": [], "command": null}),
            "profiles" => {
                self.add_profile();
                return;
            }
            "routing" => {
                let Some(first) = self.first_entry_name("profiles") else {
                    self.status = "Cannot add a route: no profile is configured.".into();
                    return;
                };
                let mut fields = self.fields.iter();
                let default = fields
                    .find(|field| field.path == ["orchestrator", "profile"])
                    .map_or(first, |field| field.input.text.clone());
                // The user changes the default they see here; the other field
                // stays empty, which follows the default.
                if name == "orchestration" {
                    serde_json::json!({"executor": null, "reviewer": default})
                } else {
                    serde_json::json!({"executor": default, "reviewer": null})
                }
            }
            _ => {
                self.status = format!("Add actions are not available for the {section} card.");
                return;
            }
        };
        self.append_entry(vec![section, name.into()], &value);
    }

    fn begin_addition(&mut self) {
        let section = self.addition_section();
        match section.as_str() {
            "providers" | "routing" => {
                if section == "routing" && self.first_entry_name("profiles").is_none() {
                    self.status = "Cannot add a route: no profile is configured.".into();
                    return;
                }
                let candidates = if section == "providers" {
                    kind_names::<ProviderKind>()
                } else {
                    kind_names::<WorkKind>()
                };
                let candidates = match candidates {
                    Ok(candidates) => candidates,
                    Err(error) => {
                        self.status = error;
                        return;
                    }
                };
                self.offer_addition(section, candidates);
            }
            "profiles" => self.add_profile(),
            // Keep the old global profile action for non-structural cards. The
            // three structural cards above always use their own explicit action.
            _ => self.add_profile(),
        }
    }

    fn addition_section(&self) -> String {
        let section = self.active_card();
        // Compatibility for the original recovery shortcut: when Providers
        // has disappeared and no structural card was explicitly selected,
        // Ctrl+N offers provider recovery. An explicitly selected Profiles or
        // Routing card never gets redirected, so its prerequisite guidance is
        // preserved.
        if self.selected_section.is_none()
            && !matches!(section.as_str(), "providers" | "profiles" | "routing")
            && self.first_entry_name("providers").is_none()
        {
            return "providers".into();
        }
        section
    }

    fn offer_addition(&mut self, section: String, candidates: Vec<String>) {
        let choices = candidates
            .into_iter()
            .filter(|name| {
                !self
                    .fields
                    .iter()
                    .any(|field| field.belongs_to_entry(&section, name))
            })
            .collect::<Vec<_>>();
        if choices.is_empty() {
            self.status = format!("Cannot add to {section}: all kinds are configured.");
        } else {
            self.show_addition(section, choices, 0);
        }
    }

    fn add_profile(&mut self) {
        let mut index = 1;
        while self.fields.iter().any(|field| {
            field
                .path
                .get(1)
                .is_some_and(|name| name == &format!("new-profile-{index}"))
        }) {
            index += 1;
        }
        let name = format!("new-profile-{index}");
        let Some(provider) = self.first_entry_name("providers") else {
            self.status = "Cannot add a profile: no provider is configured.".into();
            return;
        };
        self.append_entry(
            vec!["profiles".into(), name],
            &serde_json::json!({"provider":provider,"model":null,"effort":"high","binary":null,"args":[],"command":null,"fallback":[]}),
        );
    }

    fn append_entry(&mut self, path: Vec<String>, value: &Value) {
        let previous_len = self.fields.len();
        let previous_selected = self.selected;
        let previous_section = self.selected_section.clone();
        match self.flatten(path, value) {
            Ok(()) => {
                self.presentation_stamp += 1;
                self.pager_detail = None;
                self.pager_scroll.set(0);
                self.selected = previous_len;
                self.selected_section = None;
                self.mark_unsaved();
            }
            Err(error) => {
                self.fields.truncate(previous_len);
                self.selected = previous_selected;
                self.selected_section = previous_section;
                self.status = error;
            }
        }
    }

    pub fn key(&mut self, key: KeyEvent) {
        if self.pending {
            if key.code == KeyCode::Esc {
                // Every Escape during a request protects the draft, including
                // one which only dismisses an overlay or help on top of it.
                self.preserve_on_reply = true;
                if self.adding.is_some() {
                    self.addition_key(key);
                } else if self.model_picker.is_some() {
                    self.model_picker_key(key);
                } else if self.fallback_editor.is_some() {
                    self.fallback_editor_key(key);
                } else {
                    // Closing the panel is not cancellation of the request and
                    // never throws away the fields. The reply handler honors
                    // preserve_on_reply, including an explicit reload reply.
                    self.visible = false;
                }
                self.status = "Request pending; unsaved draft preserved.".into();
            }
            return;
        }
        if self.fallback_editor.is_some() {
            self.fallback_editor_key(key);
            return;
        }
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        // These shortcuts are allowed to stack the two overlays. Adding is
        // the top overlay when both are present; Escape closes one at a time.
        if control && key.code == KeyCode::Char('n') {
            self.begin_addition();
            return;
        }
        if control
            && key.code == KeyCode::Char('o')
            && self.model_picker.is_none()
            && self.selected_model_field()
        {
            self.open_model_picker();
            return;
        }
        if self.adding.is_some() {
            self.addition_key(key);
            return;
        }
        if self.model_picker.is_some() {
            self.model_picker_key(key);
            return;
        }
        if self.fields.is_empty() && self.selected_section.is_none() {
            let section = self.active_card();
            self.focus_empty_card(section);
        }
        if self.pager_key(key) {
            return;
        }
        if control && self.structural_key(key.code) {
            return;
        }
        let text_edit = matches!(key.code, KeyCode::Backspace | KeyCode::Delete)
            || matches!(key.code, KeyCode::Char(_)) && !control;
        self.edit_selected(key, control);
        self.retire_after_navigation(text_edit);
    }

    /// Keys while the model picker overlay is open: navigation moves, Enter
    /// confirms into the model field's input, Esc dismisses leaving the
    /// input untouched. Discovery results never write here.
    fn model_picker_key(&mut self, key: KeyEvent) -> bool {
        if self.model_picker.is_none() {
            return false;
        }
        let count = self
            .discovery
            .as_ref()
            .map_or(0, |state| state.candidates.len());
        match key.code {
            KeyCode::Esc => {
                self.model_picker = None;
                self.status = "Model picker closed; the model field is unchanged.".into();
            }
            KeyCode::Enter if count > 0 => {
                let candidate = self
                    .discovery
                    .as_ref()
                    .expect("picker candidates")
                    .candidates[self.model_picker.as_ref().expect("open picker").selected]
                    .clone();
                let profile_path = self
                    .model_picker
                    .as_ref()
                    .expect("open picker")
                    .profile_path
                    .clone();
                let Some(index) = self.fields.iter().position(|field| {
                    field.path.len() == 3
                        && field.path[0] == "profiles"
                        && field.path[1] == profile_path.get(1).cloned().unwrap_or_default()
                        && field.path[2] == "model"
                }) else {
                    self.model_picker = None;
                    self.status = "The model field is no longer present; draft preserved.".into();
                    return true;
                };
                self.model_picker = None;
                self.selected = index;
                self.selected_section = None;
                self.fields[index].input = InputBuffer::with_text(&candidate);
                self.fields[index].error = None;
                self.mark_unsaved();
            }
            KeyCode::Up | KeyCode::BackTab if count > 0 => {
                let picker = self.model_picker.as_mut().expect("open picker");
                picker.selected = (picker.selected + count - 1) % count;
            }
            KeyCode::Down | KeyCode::Tab if count > 0 => {
                let picker = self.model_picker.as_mut().expect("open picker");
                picker.selected = (picker.selected + 1) % count;
            }
            _ => {}
        }
        true
    }

    fn selected_model_field(&self) -> bool {
        self.selected_section.is_none()
            && self.fields.get(self.selected).is_some_and(|field| {
                field.path.first().map(String::as_str) == Some("profiles")
                    && field.path.len() == 3
                    && field.path[2] == "model"
            })
    }

    fn structural_key(&mut self, code: KeyCode) -> bool {
        match code {
            KeyCode::Char('n') => self.begin_addition(),
            KeyCode::Char('d') => self.delete_selected_entry(),
            _ => return false,
        }
        true
    }

    fn delete_selected_entry(&mut self) {
        if self.selected_section.is_some() {
            self.status = "No entry is selected in this card.".into();
            return;
        }
        let Some(field) = self.fields.get(self.selected) else {
            self.status = "No entry is selected in this card.".into();
            return;
        };
        let path = field.path.clone();
        if !matches!(
            path.first().map(String::as_str),
            Some("profiles" | "providers" | "routing")
        ) || path.len() < 2
        {
            return;
        }
        let section = path[0].clone();
        let name = path[1].clone();
        self.presentation_stamp += 1;
        self.pager_detail = None;
        self.pager_scroll.set(0);
        self.fields
            .retain(|field| !field.belongs_to_entry(&section, &name));
        // Removing the profile or provider behind a discovery request
        // retires its live run and prunes cache entries for targets that
        // no longer resolve from any remaining profile.
        if let Some(discovery_name) = self
            .discovery
            .as_ref()
            .and_then(|state| state.profile_path.get(1))
            .cloned()
            && self.profile_target(&discovery_name).is_none()
        {
            self.invalidate_discovery();
        }
        self.prune_model_cache();
        if self.fields.is_empty()
            || !self
                .fields
                .iter()
                .any(|field| field.path.first().map(String::as_str) == Some(section.as_str()))
        {
            self.focus_empty_card(section);
        } else {
            // Removing an entry shifts every later field's numeric index.
            // Select a remaining leaf in the same card instead of allowing
            // the old index to land in a later section.
            self.selected = self
                .fields
                .iter()
                .position(|field| field.path.first().map(String::as_str) == Some(section.as_str()))
                .expect("a remaining field in the deleted entry's section");
            self.selected_section = None;
        }
        self.mark_unsaved();
    }

    fn edit_selected(&mut self, key: KeyEvent, control: bool) {
        if self.fields.is_empty() || self.selected_section.is_some() {
            match key.code {
                KeyCode::Esc => self.visible = false,
                KeyCode::Left if key.modifiers == KeyModifiers::SHIFT => self.select_section(false),
                KeyCode::Right if key.modifiers == KeyModifiers::SHIFT => self.select_section(true),
                KeyCode::Up | KeyCode::BackTab => self.move_selection(false),
                KeyCode::Down | KeyCode::Tab => self.move_selection(true),
                _ => {}
            }
            return;
        }
        if matches!(key.code, KeyCode::Backspace | KeyCode::Delete)
            || matches!(key.code, KeyCode::Char(_)) && !control
        {
            if self.selected_fallback_field() {
                self.explain_list_editing();
                return;
            }
            if let Some(field) = self.fields.get_mut(self.selected) {
                field.error = None;
            }
            self.mark_unsaved();
        }
        match key.code {
            KeyCode::Esc => self.visible = false,
            KeyCode::Left if key.modifiers == KeyModifiers::SHIFT => self.select_section(false),
            KeyCode::Right if key.modifiers == KeyModifiers::SHIFT => self.select_section(true),
            KeyCode::Up | KeyCode::BackTab => self.move_selection(false),
            KeyCode::Down | KeyCode::Tab => self.move_selection(true),
            code => self.edit_field(code, control),
        }
    }

    /// Shared indexed presentation order, cached per structural state.
    /// Navigation and rendering read the same order; structural edits bump
    /// `presentation_stamp` so the next lookup rebuilds exactly once.
    pub(super) fn presentation_stops(&mut self) -> Vec<PresentationStop> {
        if let Some((stamp, len, stops)) = &self.presentation_cache
            && *stamp == self.presentation_stamp
            && *len == self.fields.len()
        {
            return stops.clone();
        }
        let panel = self.panel_with_locations(None, None);
        let mut stops = Vec::new();
        for section in panel.sections {
            if section.fields.is_empty() {
                stops.push(PresentationStop::Card(section.key));
                continue;
            }
            let section_stops: Vec<PresentationStop> = section
                .grouped_fields()
                .into_iter()
                .map(|(_, _, _, index)| PresentationStop::Field(index))
                .collect();
            if section_stops.is_empty() {
                stops.push(PresentationStop::Card(section.key));
            } else {
                stops.extend(section_stops);
            }
        }
        self.presentation_cache = Some((self.presentation_stamp, self.fields.len(), stops.clone()));
        stops
    }

    /// Pager keys: Ctrl+L cycles Diagnostics/Source/Actions detail pages;
    /// while a page is open Up/Down and PgUp/PgDn scroll it, Tab cycles,
    /// Esc closes without touching the draft or selection. PgDn/PgUp with
    /// no page open opens Diagnostics. Returns true when consumed.
    fn pager_key(&mut self, key: KeyEvent) -> bool {
        if keymap::detail_chord(key) {
            self.pager_detail = Some(match self.pager_detail {
                None => DetailPage::Diagnostics,
                Some(page) => page.next(),
            });
            self.pager_scroll.set(0);
            return true;
        }
        if self.pager_detail.is_some() {
            match key.code {
                KeyCode::Esc => {
                    self.pager_detail = None;
                    self.pager_scroll.set(0);
                }
                KeyCode::Up => self.scroll_pager(|line| line.saturating_sub(1)),
                KeyCode::Down => self.scroll_pager(|line| line.saturating_add(1)),
                KeyCode::PageUp => self.scroll_pager(|line| line.saturating_sub(4)),
                KeyCode::PageDown => self.scroll_pager(|line| line.saturating_add(4)),
                KeyCode::Home => self.pager_scroll.set(0),
                KeyCode::End => self.pager_scroll.set(usize::MAX),
                KeyCode::Tab => {
                    self.pager_detail = Some(self.pager_detail.unwrap().next());
                    self.pager_scroll.set(0);
                }
                _ => {}
            }
            return true;
        }
        if matches!(key.code, KeyCode::PageDown | KeyCode::PageUp) {
            self.pager_detail = Some(DetailPage::Diagnostics);
            self.pager_scroll.set(0);
            return true;
        }
        false
    }

    fn scroll_pager(&mut self, step: impl FnOnce(usize) -> usize) {
        let line = self.pager_scroll.get_mut();
        *line = step(*line);
    }

    fn apply_stop(&mut self, stop: &PresentationStop) {
        match stop {
            PresentationStop::Field(index) => {
                self.selected = *index;
                self.selected_section = None;
            }
            PresentationStop::Card(section) => self.focus_empty_card(section.clone()),
        }
    }

    fn stop_section(&self, stop: &PresentationStop) -> String {
        match stop {
            PresentationStop::Field(index) => self
                .fields
                .get(*index)
                .and_then(|field| field.path.first())
                .cloned()
                .unwrap_or_default(),
            PresentationStop::Card(section) => section.clone(),
        }
    }

    fn move_selection(&mut self, forward: bool) {
        self.pager_detail = None;
        self.pager_scroll.set(0);
        let order = self.presentation_stops();
        if order.is_empty() {
            return;
        }
        let current = order
            .iter()
            .position(|stop| match stop {
                PresentationStop::Field(index) => {
                    self.selected_section.is_none() && *index == self.selected
                }
                PresentationStop::Card(section) => {
                    self.selected_section.as_deref() == Some(section.as_str())
                }
            })
            .unwrap_or(0);
        let next = if forward {
            (current + 1).min(order.len() - 1)
        } else {
            current.saturating_sub(1)
        };
        let stop = order[next].clone();
        self.apply_stop(&stop);
    }

    fn select_section(&mut self, forward: bool) {
        self.pager_detail = None;
        self.pager_scroll.set(0);
        let panel = self.panel_with_locations(None, None);
        let sections = panel
            .sections
            .iter()
            .map(|section| section.key.clone())
            .collect::<Vec<_>>();
        if sections.len() < 2 {
            return;
        }
        let current = self.active_card();
        let position = sections
            .iter()
            .position(|section| *section == current)
            .unwrap_or(0);
        let next = if forward {
            (position + 1) % sections.len()
        } else {
            (position + sections.len() - 1) % sections.len()
        };
        let target = &sections[next];
        let stops = self.presentation_stops();
        if let Some(stop) = stops
            .iter()
            .find(|stop| self.stop_section(stop) == *target)
            .cloned()
        {
            self.apply_stop(&stop);
        }
    }

    fn edit_field(&mut self, code: KeyCode, control: bool) {
        let Some(field) = self.fields.get(self.selected) else {
            return;
        };
        if field.is_fallback_list() {
            if code == KeyCode::Enter {
                self.open_fallback_editor();
            }
            return;
        }
        let choices = self.choices_for(field);
        let field = self.fields.get_mut(self.selected).expect("selected field");
        if code == KeyCode::Enter && !choices.is_empty() {
            let current = choices.iter().position(|value| *value == field.input.text);
            // A nonempty custom value is draft text, not a choice to silently
            // replace. Keep it so validation can explain the problem; an empty
            // field may still choose its first option, and valid choices cycle.
            if !field.input.text.is_empty() && current.is_none() {
                return;
            }
            let next = current.map_or(0, |index| (index + 1) % choices.len());
            field.input = InputBuffer::with_text(&choices[next]);
            field.error = None;
            self.mark_unsaved();
            return;
        }
        match code {
            KeyCode::Char(c) if !control => field.input.insert_char(c),
            KeyCode::Backspace => {
                field.input.backspace();
            }
            KeyCode::Delete => {
                field.input.delete();
            }
            KeyCode::Left => field.input.move_left(),
            KeyCode::Right => field.input.move_right(),
            KeyCode::Home => field.input.move_home(),
            KeyCode::End => field.input.move_end(),
            _ => {}
        }
    }
}
