use super::super::*;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::layout::Position;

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

impl App {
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
