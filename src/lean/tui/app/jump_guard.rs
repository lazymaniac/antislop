use super::super::input_owner::{InputKind, InputOwner, Mode};
use super::super::*;
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use ratatui::layout::Position;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::lean::tui) enum JumpGuard {
    Enter,
    Click(Position),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::lean::tui) enum Press {
    Repeat,
    HighlightOnly,
    Normal,
}

/// A key or a click, to tell its repeats from new input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::lean::tui) enum Input {
    Key(KeyCode, KeyModifiers),
    Click(Position),
}

/// What a held overlay shows in place of its key hints: the move it waits for,
/// cut to `width` columns but never dropped.
pub(in crate::lean::tui) fn move_hint(theme: &Theme, width: usize, esc: bool) -> String {
    let full = if esc {
        "↑/↓ first · Esc close"
    } else {
        "↑/↓ first"
    };
    let hint = [full, "↑/↓ first"]
        .into_iter()
        .find(|hint| hint.width() <= width)
        .unwrap_or("↑/↓");
    theme.chrome(hint)
}

/// A deliberate move: it acts as usual and ends the hold.
fn is_move(key: &KeyEvent) -> bool {
    let modified = key
        .modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
    !modified
        && matches!(
            key.code,
            KeyCode::Up
                | KeyCode::Down
                | KeyCode::Left
                | KeyCode::Right
                | KeyCode::Tab
                | KeyCode::BackTab
                | KeyCode::PageUp
                | KeyCode::PageDown
                | KeyCode::Home
                | KeyCode::End
        )
}

/// The overlays that came back by themselves and wait for a first move.
#[derive(Debug, Default)]
pub(in crate::lean::tui) struct Returned {
    last: Option<Input>,
    /// What was latest when an overlay came to the front by itself; it does
    /// not count while it keeps repeating.
    spent: Option<Input>,
    held: Vec<InputOwner>,
    front: Option<InputOwner>,
    conversation: Option<ConversationKey>,
}

impl App {
    pub(in crate::lean::tui) fn hold_returned(&mut self, returned: Vec<InputOwner>) {
        if returned.is_empty() {
            return;
        }
        self.returned.conversation = Some(self.active_conversation_key());
        self.returned.front = Some(self.input_owner(InputKind::Key));
        self.returned.spent = self.returned.last;
        if let Some(editor) = self.flow_editor.as_mut() {
            editor.takes_paste |= returned.contains(&InputOwner::Flow);
        }
        for owner in returned {
            if !self.returned.held.contains(&owner) {
                self.returned.held.push(owner);
            }
        }
    }

    /// Ends the holds of overlays that closed or whose conversation was left.
    pub(in crate::lean::tui) fn end_closed_holds(&mut self) {
        if self.returned.held.is_empty() {
            return;
        }
        if self.returned.conversation != Some(self.active_conversation_key()) {
            self.release_returned();
            return;
        }
        let open = self.open_overlays();
        self.returned.held.retain(|owner| open.contains(owner));
        self.spend_on_uncovered();
    }

    /// What brought a held overlay to the front, by closing the one above it,
    /// must not count in it.
    fn spend_on_uncovered(&mut self) {
        let front = self.input_owner(InputKind::Key);
        if self.returned.front.replace(front) != Some(front) && self.is_held(front) {
            self.returned.spent = self.returned.last;
        }
        if self.returned.held.is_empty() {
            self.returned.spent = None;
        }
    }

    pub(in crate::lean::tui) fn release_returned(&mut self) {
        self.returned.held.clear();
        self.returned.spent = None;
    }

    /// Ends the hold of one overlay, after a move in it or when the user opens
    /// it again.
    pub(in crate::lean::tui) fn release_hold(&mut self, owner: InputOwner) {
        self.returned.held.retain(|held| *held != owner);
        if self.returned.held.is_empty() {
            self.returned.spent = None;
        }
    }

    pub(in crate::lean::tui) fn release_opened(&mut self, command: Command) {
        let owner = match command {
            Command::Config => InputOwner::Config,
            Command::Plan => InputOwner::Plan,
            Command::EditTask
            | Command::AddDependentTask
            | Command::SplitTask
            | Command::RetireTask => InputOwner::Flow,
            Command::Filter => InputOwner::Filters,
            Command::TaskActions => InputOwner::Recovery,
            Command::Comment | Command::CommentPlan | Command::Reject => InputOwner::Editor,
            Command::CodeReview | Command::SecurityReview => InputOwner::Review,
            _ => return,
        };
        self.release_hold(owner);
    }

    pub(in crate::lean::tui) fn open_overlays(&self) -> Vec<InputOwner> {
        let settings = self
            .config_editor
            .as_ref()
            .is_some_and(|editor| editor.visible);
        [
            (settings, InputOwner::Config),
            (self.flow_editor.is_some(), InputOwner::Flow),
            (self.graph_filters.is_some(), InputOwner::Filters),
            (self.recovery_consent.is_some(), InputOwner::Consent),
            (self.unblock.is_some(), InputOwner::Recovery),
            (self.editor.is_some(), InputOwner::Editor),
            (self.review_visible(), InputOwner::Review),
            (self.plan_view.is_some(), InputOwner::Plan),
        ]
        .into_iter()
        .filter_map(|(open, owner)| open.then_some(owner))
        .collect()
    }

    pub(in crate::lean::tui) fn is_held(&self, owner: InputOwner) -> bool {
        self.returned.held.contains(&owner)
    }

    fn held_front(&self) -> Option<InputOwner> {
        Some(self.input_owner(InputKind::Key)).filter(|owner| self.is_held(*owner))
    }

    /// Remembers a key or click; false while it only repeats a spent one.
    fn take_input(&mut self, input: Input) -> bool {
        self.returned.last = Some(input);
        if self.returned.spent == Some(input) {
            return false;
        }
        self.returned.spent = None;
        true
    }

    pub(in crate::lean::tui) fn take_paste(&mut self) {
        self.returned.spent = None;
    }

    fn app_answers(&self, owner: InputOwner, key: &KeyEvent) -> bool {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return match key.code {
                KeyCode::Char('c') => true,
                KeyCode::Char('y') => owner == InputOwner::Editor && !self.selection_blocked(),
                _ => false,
            };
        }
        self.opens_attention(key)
            || match owner {
                InputOwner::Review => self.command_over_review(*key).is_some(),
                InputOwner::Plan => {
                    matches!(keymap::plain_char(*key), Some(':' | '?' | 'y'))
                }
                InputOwner::Config => {
                    keymap::plain_char(*key) == Some('?') && self.mode() == Mode::Navigation
                }
                _ => false,
            }
    }

    /// Whether a typed key goes no further because it repeats what was spent.
    /// Closing, editing text and the app's own keys always count.
    pub(in crate::lean::tui) fn repeats_spent_key(&mut self, key: &KeyEvent) -> bool {
        !self.take_input(Input::Key(key.code, key.modifiers))
            && self.held_front().is_some_and(|owner| {
                !(self.app_answers(owner, key)
                    || key.code == KeyCode::Esc && owner != InputOwner::Flow
                    || self.edits_text(owner, key))
            })
    }

    pub(in crate::lean::tui) fn repeats_spent_click(&mut self, at: Position) -> bool {
        !self.take_input(Input::Click(at))
            && (self.held_front().is_some() || self.is_held(self.input_owner(InputKind::Mouse)))
    }

    /// Whether the held overlay swallows this key. A move passes and ends the
    /// hold.
    pub(in crate::lean::tui) fn held_overlay_consumes(&mut self, key: &KeyEvent) -> bool {
        let Some(owner) = self.held_front() else {
            return false;
        };
        if key.kind == KeyEventKind::Release {
            return true;
        }
        match key.code {
            KeyCode::Esc => owner == InputOwner::Flow,
            _ if self.app_answers(owner, key) => false,
            _ if is_move(key) => {
                self.release_hold(owner);
                false
            }
            _ => !self.edits_text(owner, key),
        }
    }

    fn edits_text(&self, owner: InputOwner, key: &KeyEvent) -> bool {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        let text = match key.code {
            KeyCode::Char(_) if !control => true,
            KeyCode::Backspace | KeyCode::Delete => true,
            KeyCode::Left | KeyCode::Right | KeyCode::Home | KeyCode::End => control || alt,
            _ => false,
        };
        let chord = control && matches!(key.code, KeyCode::Char('j' | 'w' | 'u' | 'k' | 'a' | 'e'));
        match owner {
            InputOwner::Editor => text || chord || alt && key.code == KeyCode::Enter,
            InputOwner::Flow => {
                (text || chord || alt && key.code == KeyCode::Enter)
                    && self
                        .flow_editor
                        .as_ref()
                        .is_some_and(flow_editor::FlowEditor::on_text_field)
            }
            InputOwner::Config => {
                text && self
                    .config_editor
                    .as_ref()
                    .is_some_and(config::ConfigEditor::accepts_text)
            }
            InputOwner::Review => text && self.mode() == Mode::Text,
            _ => false,
        }
    }

    pub(in crate::lean::tui) fn enter_held(&self) -> bool {
        self.jump_guard == Some(JumpGuard::Enter)
    }

    pub(in crate::lean::tui) fn holds_back(&self, key: &KeyEvent) -> bool {
        self.enter_held() && key.code == KeyCode::Enter && key.modifiers.is_empty()
    }

    pub(in crate::lean::tui) fn guard_press(&mut self, at: Position) -> Press {
        match self.jump_guard {
            Some(JumpGuard::Click(opened)) if opened == at => Press::Repeat,
            guard => {
                self.jump_guard = None;
                if matches!(guard, Some(JumpGuard::Click(_))) {
                    Press::HighlightOnly
                } else {
                    Press::Normal
                }
            }
        }
    }

    pub(in crate::lean::tui) fn hint_answers(
        &self,
        code: KeyCode,
        modifiers: KeyModifiers,
    ) -> bool {
        matches!(
            (code, modifiers),
            (KeyCode::Enter, KeyModifiers::NONE) | (KeyCode::Char('r'), KeyModifiers::ALT)
        ) && (self.interview_visible()
            || self.selected_decision().is_some()
                && (self.head_keys(false).confirm || self.workbench_completion_holds_retry_keys()))
    }
}
