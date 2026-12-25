use super::model::FallbackEditor;
use super::*;
use crate::config::validation::string_array_from_text;

impl ConfigEditor {
    pub(super) fn selected_fallback_field(&self) -> bool {
        self.selected_section.is_none()
            && self
                .fields
                .get(self.selected)
                .is_some_and(Field::is_fallback_list)
    }

    pub(super) fn open_fallback_editor(&mut self) {
        if !self.selected_fallback_field() {
            return;
        }
        let field = &self.fields[self.selected];
        self.fallback_editor = Some(FallbackEditor {
            profile: field.path[1].clone(),
            entries: string_array_from_text(&field.input.text).unwrap_or_default(),
            selected: 0,
            adding: None,
            note: None,
        });
    }

    pub(super) fn fallback_candidates(&self, list: &FallbackEditor) -> Vec<String> {
        self.draft_entry_names()
            .filter(|name| *name != list.profile && !list.entries.iter().any(|entry| entry == name))
            .map(str::to_owned)
            .collect()
    }

    pub(super) fn fallback_editor_key(&mut self, key: KeyEvent) {
        let Some(mut list) = self.fallback_editor.take() else {
            return;
        };
        list.note = None;
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if list.adding.is_none() && key.code == KeyCode::Char('n') {
                offer_fallback(self, &mut list);
            }
            self.fallback_editor = Some(list);
            return;
        }
        if let Some(choice) = list.adding {
            let mut candidates = self.fallback_candidates(&list);
            let count = candidates.len();
            match key.code {
                KeyCode::Esc => list.adding = None,
                KeyCode::Enter if choice < count => {
                    list.entries.push(candidates.swap_remove(choice));
                    list.selected = list.entries.len() - 1;
                    list.adding = None;
                }
                KeyCode::Up | KeyCode::BackTab if count > 0 => {
                    list.adding = Some((choice + count - 1) % count);
                }
                KeyCode::Down | KeyCode::Tab if count > 0 => {
                    list.adding = Some((choice + 1) % count);
                }
                _ => {}
            }
            self.fallback_editor = Some(list);
            return;
        }
        let count = list.entries.len();
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        match key.code {
            KeyCode::Esc => {
                self.status = "Fallback list closed; the draft is unchanged.".into();
                return;
            }
            KeyCode::Enter => {
                self.apply_fallback(list.entries);
                return;
            }
            KeyCode::Char('a') => offer_fallback(self, &mut list),
            KeyCode::Delete | KeyCode::Backspace | KeyCode::Char('x') if count > 0 => {
                list.entries.remove(list.selected);
                list.selected = list.selected.min(list.entries.len().saturating_sub(1));
            }
            KeyCode::Up if shift => move_up(&mut list),
            KeyCode::Down if shift => move_down(&mut list),
            KeyCode::Char('u') => move_up(&mut list),
            KeyCode::Char('d') => move_down(&mut list),
            KeyCode::Up | KeyCode::BackTab if count > 0 => {
                list.selected = (list.selected + count - 1) % count;
            }
            KeyCode::Down | KeyCode::Tab if count > 0 => {
                list.selected = (list.selected + 1) % count;
            }
            _ => {}
        }
        self.fallback_editor = Some(list);
    }

    fn apply_fallback(&mut self, entries: Vec<String>) {
        let Some(field) = self.fields.get_mut(self.selected) else {
            return;
        };
        if string_array_from_text(&field.input.text).as_ref() == Some(&entries) {
            self.status = "Fallback list unchanged.".into();
            return;
        }
        field.input = InputBuffer::with_text(serde_json::json!(entries).to_string());
        field.error = None;
        self.mark_unsaved();
    }
}

fn offer_fallback(editor: &ConfigEditor, list: &mut FallbackEditor) {
    if editor.fallback_candidates(list).is_empty() {
        list.note = Some("No other profile to add.");
    } else {
        list.adding = Some(0);
    }
}

fn move_up(list: &mut FallbackEditor) {
    if list.selected > 0 {
        list.entries.swap(list.selected, list.selected - 1);
        list.selected -= 1;
    }
}

fn move_down(list: &mut FallbackEditor) {
    if list.selected + 1 < list.entries.len() {
        list.entries.swap(list.selected, list.selected + 1);
        list.selected += 1;
    }
}
