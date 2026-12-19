use super::model::kind_names;
use super::*;
impl ConfigEditor {
    pub fn paste(&mut self, text: &str) {
        if self.pending || self.adding.is_some() || self.model_picker.is_some() {
            return;
        }
        self.fields[self.selected]
            .input
            .insert_str(&sanitize_single_line_paste(text));
        self.fields[self.selected].error = None;
        self.status = "Unsaved changes".into();
    }

    fn show_addition(&mut self, section: String, choices: Vec<String>, index: usize) {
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
        match key.code {
            KeyCode::Esc => self.status = "Addition cancelled".into(),
            KeyCode::Enter => self.add_kind(section, &choices[index]),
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
            .find(|field| field.path[0] == section)
            .map(|field| field.path[1].clone())
    }

    fn add_kind(&mut self, section: String, name: &str) {
        let value = if section == "providers" {
            serde_json::json!({"binary": name, "args": [], "command": null})
        } else {
            let Some(profile) = self.first_entry_name("profiles") else {
                self.status = "Cannot add a route: no profile is configured.".into();
                return;
            };
            let executor = if name == "orchestration" {
                self.fields
                    .iter()
                    .find(|f| f.path == ["orchestrator", "profile"])
                    .map(|f| f.input.text.clone())
                    .unwrap_or_else(|| profile.clone())
            } else {
                profile.clone()
            };
            serde_json::json!({"executor": executor, "reviewer": profile})
        };
        self.append_entry(vec![section, name.into()], &value);
    }

    fn begin_addition(&mut self) {
        let section = self.addition_section();
        let candidates = match section.as_str() {
            "providers" => kind_names::<ProviderKind>(),
            "routing" => kind_names::<WorkKind>(),
            _ => Ok(vec![]),
        };
        let candidates = match candidates {
            Ok(candidates) => candidates,
            Err(error) => {
                self.status = error;
                return;
            }
        };
        if candidates.is_empty() {
            self.add_profile();
        } else {
            self.offer_addition(section, candidates);
        }
    }

    fn addition_section(&self) -> String {
        let mut section = self.fields[self.selected].path[0].clone();
        // Empty sections have no selectable field. Keep structural recovery
        // reachable after deleting their last entry.
        if !self.fields.iter().any(|f| f.path[0] == "providers") {
            section = "providers".into();
        } else if !self.fields.iter().any(|f| f.path[0] == "routing") && section != "providers" {
            section = "routing".into();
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
        while self
            .fields
            .iter()
            .any(|f| f.path.get(1) == Some(&format!("new-profile-{index}")))
        {
            index += 1;
        }
        let name = format!("new-profile-{index}");
        let Some(provider) = self.first_entry_name("providers") else {
            self.status = "Cannot add a profile: no provider is configured.".into();
            return;
        };
        self.append_entry(vec!["profiles".into(), name], &serde_json::json!({"provider":provider,"model":null,"effort":"high","binary":null,"args":[],"command":null}));
    }

    fn append_entry(&mut self, path: Vec<String>, value: &Value) {
        let previous_len = self.fields.len();
        match self.flatten(path, value) {
            Ok(()) => {
                self.selected = previous_len;
                self.status = "Unsaved changes".into();
            }
            Err(error) => {
                self.fields.truncate(previous_len);
                self.status = error;
            }
        }
    }

    pub fn key(&mut self, key: KeyEvent) {
        if self.pending || self.addition_key(key) || self.model_picker_key(key) {
            return;
        }
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if control && self.structural_key(key.code) {
            return;
        }
        if control && key.code == KeyCode::Char('o') && self.selected_model_field() {
            self.open_model_picker();
            return;
        }
        let text_edit = matches!(key.code, KeyCode::Backspace | KeyCode::Delete)
            || matches!(key.code, KeyCode::Char(_)) && !control;
        self.edit_selected(key, control);
        self.refetch_after_navigation(text_edit);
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
                self.model_picker = None;
                self.fields[self.selected].input = InputBuffer::with_text(&candidate);
                self.fields[self.selected].error = None;
                self.status = "Unsaved changes".into();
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
        self.fields.get(self.selected).is_some_and(|field| {
            field.path[0] == "profiles" && field.path.len() == 3 && field.path[2] == "model"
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
        let path = self.fields[self.selected].path.clone();
        if matches!(path[0].as_str(), "profiles" | "providers" | "routing") {
            self.fields
                .retain(|field| !field.belongs_to_entry(&path[0], &path[1]));
            self.selected = self.selected.min(self.fields.len() - 1);
            self.status = "Unsaved changes".into();
        }
    }

    fn edit_selected(&mut self, key: KeyEvent, control: bool) {
        if matches!(
            key.code,
            KeyCode::Backspace | KeyCode::Delete | KeyCode::Enter
        ) || matches!(key.code, KeyCode::Char(_)) && !control
        {
            self.fields[self.selected].error = None;
            self.status = "Unsaved changes".into();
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

    fn move_selection(&mut self, forward: bool) {
        let order = self.presentation_field_indices();
        if order.is_empty() {
            return;
        }
        let current = order
            .iter()
            .position(|index| *index == self.selected)
            .unwrap_or(0);
        self.selected = if forward {
            order[(current + 1).min(order.len() - 1)]
        } else {
            order[current.saturating_sub(1)]
        };
    }

    fn select_section(&mut self, forward: bool) {
        let order = self.presentation_field_indices();
        let mut sections = Vec::new();
        for index in &order {
            let section = self.fields[*index].path[0].clone();
            if !sections.contains(&section) {
                sections.push(section);
            }
        }
        if sections.len() < 2 {
            return;
        }
        let current = self.fields[self.selected].path[0].clone();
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
        if let Some(index) = order
            .iter()
            .copied()
            .find(|index| self.fields[*index].path[0] == *target)
        {
            self.selected = index;
        }
    }

    fn edit_field(&mut self, code: KeyCode, control: bool) {
        let choices = self.choices_for(&self.fields[self.selected]);
        let field = &mut self.fields[self.selected];
        if code == KeyCode::Enter && !choices.is_empty() {
            let next = choices
                .iter()
                .position(|v| *v == field.input.text)
                .map_or(0, |i| (i + 1) % choices.len());
            field.input = InputBuffer::with_text(&choices[next]);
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
