use super::super::*;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::HashMap;
use unicode_segmentation::UnicodeSegmentation;

#[cfg(test)]
pub(super) mod destructive_keys_confirm;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean::tui) enum ConfirmAction {
    CancelWork,
    DeleteComment(u64),
    UnlinkDependency {
        source: String,
        target: String,
    },
    /// The message that waits would start so many finished tasks again.
    Reopen {
        finished: usize,
        message: Outgoing,
    },
    Quit,
}

/// Where the text of a message waits to be sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::lean::tui) enum Outgoing {
    Chat,
    Agent,
}

#[derive(Debug, Clone)]
pub(in crate::lean::tui) struct Confirm {
    pub action: ConfirmAction,
    pub conversation: ConversationKey,
}

impl ConfirmAction {
    fn question_and_effect(&self) -> (String, &'static str) {
        match self {
            Self::CancelWork => (
                "Cancel all work?".into(),
                "Running work in this session stops.",
            ),
            Self::DeleteComment(id) => {
                (format!("Delete #{id} comment?"), "The comment is removed.")
            }
            Self::UnlinkDependency { source, target } => (
                format!("Unlink {source} from {target}?"),
                "The plan loses this dependency.",
            ),
            Self::Reopen { finished: 1, .. } => (
                "Start 1 finished task again?".into(),
                "Your message counts as a correction. For a note to the whole session, write to the orchestrator.",
            ),
            Self::Reopen { finished, .. } => (
                format!("Start {finished} finished tasks again?"),
                "Your message counts as a correction, also for what builds on it. For a note to the whole session, write to the orchestrator.",
            ),
            Self::Quit => ("Quit, lose drafts?".into(), "Unsent drafts are discarded."),
        }
    }

    fn question_lines(&self, columns: usize, rows: usize) -> Vec<String> {
        let lines = wrap(&self.question_and_effect().0, columns);
        match self {
            Self::UnlinkDependency { source, target } if lines.len() > rows => vec![
                format!("Unlink {}", shortened(source, columns.saturating_sub(7))),
                format!("from {}?", shortened(target, columns.saturating_sub(6))),
            ],
            _ => lines,
        }
    }
}

pub(super) fn linked(view: &View, first: &str, second: &str) -> bool {
    view.tasks.iter().any(|task| {
        let other = if task.id == first {
            second
        } else if task.id == second {
            first
        } else {
            return false;
        };
        task.depends_on.iter().any(|id| id == other)
    })
}

fn written(text: &str) -> bool {
    !text.trim().is_empty()
}

fn holds_unsent(
    input: &InputBuffer,
    sends: [&Option<String>; 2],
    editors: [&Option<Editor>; 3],
    comment_drafts: &HashMap<String, String>,
) -> bool {
    written(&input.text)
        || sends.into_iter().flatten().any(|text| written(text))
        || editors
            .into_iter()
            .flatten()
            .any(|editor| written(&editor.input.text))
        || comment_drafts.values().any(|text| written(text))
}

fn may_hold_unsent_answer(form: &interview::Form) -> bool {
    !form.sent && !form.resolved && written(&form.input.text)
}

fn shortened(text: &str, width: usize) -> String {
    let graphemes: Vec<&str> = text.graphemes(true).collect();
    if graphemes.len() <= width {
        return text.into();
    }
    let kept = width.saturating_sub(1);
    let head = graphemes[..kept.div_ceil(2)].concat();
    let tail = graphemes[graphemes.len() - kept / 2..].concat();
    format!("{head}~{tail}")
}

impl App {
    pub(in crate::lean::tui) fn ask_confirmation(&mut self, action: ConfirmAction) {
        self.confirm = Some(Confirm {
            action,
            conversation: self.active_conversation_key(),
        });
    }

    pub(in crate::lean::tui) fn confirm_quit_if_unsent(&mut self) -> bool {
        let unsent = self.has_unsent_drafts();
        if unsent {
            self.ask_confirmation(ConfirmAction::Quit);
        }
        unsent
    }

    pub(in crate::lean::tui) fn confirm_key(&mut self, key: KeyEvent) -> bool {
        let chord = key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key.code {
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => false,
            KeyCode::Char('y') if !chord => self.run_confirmed(),
            KeyCode::Char('n') if !chord => {
                self.confirm = None;
                true
            }
            KeyCode::Esc => {
                self.confirm = None;
                true
            }
            _ => true,
        }
    }

    fn run_confirmed(&mut self) -> bool {
        let Some(confirm) = self.confirm.take() else {
            return true;
        };
        if confirm.conversation != self.active_conversation_key() {
            return true;
        }
        match confirm.action {
            ConfirmAction::CancelWork => self.send_cancel(),
            ConfirmAction::DeleteComment(id) => self.send_comment_status(id, "deleted"),
            ConfirmAction::UnlinkDependency { source, target } => {
                self.unlink_dependency(&source, &target)
            }
            ConfirmAction::Reopen { message, .. } => self.send_agreed(message),
            ConfirmAction::Quit => return false,
        }
        true
    }

    fn has_unsent_drafts(&self) -> bool {
        let active = holds_unsent(
            &self.input,
            [&self.failed_send, &self.pending_send],
            [&self.editor, &self.failed_comment, &self.pending_comment],
            &self.comment_drafts,
        ) || (self.history_index.is_some() && written(&self.history_draft));
        let current = self.active_conversation_key();
        let other_saved = self
            .conversation_states
            .iter()
            .filter(|(id, _)| **id != current)
            .any(|(_, state)| {
                holds_unsent(
                    &state.input,
                    [&state.failed_send, &state.pending_send],
                    [&state.editor, &state.failed_comment, &state.pending_comment],
                    &state.comment_drafts,
                )
            });
        let unvisited = self.conversation_drafts.iter().any(|(id, text)| {
            *id != current && !self.conversation_states.contains_key(id) && written(text)
        });
        active
            || other_saved
            || unvisited
            || self
                .agent_drafts
                .borrow()
                .values()
                .any(|composer| written(&composer.input.text))
            || self.image_drafts.values().any(|images| !images.is_empty())
            || self.interview_forms.values().any(may_hold_unsent_answer)
            || self
                .config_editor
                .iter()
                .chain(self.config_drafts.values())
                .any(|editor| editor.is_dirty())
    }

    pub(in crate::lean::tui) fn draw_confirm(&self, frame: &mut Frame, theme: &Theme) {
        let Some(confirm) = &self.confirm else {
            return;
        };
        let screen = frame.area();
        let width = screen.width.min(56);
        let room_for_border = screen.height >= 7;
        let rows_above_mode_badge = screen.height - 1;
        let height = if room_for_border {
            7
        } else {
            rows_above_mode_badge
        };
        let area = Rect::new(
            screen.x + (screen.width - width) / 2,
            screen.y + (screen.height - height) / 2,
            width,
            height,
        );
        frame.render_widget(Clear, area);
        let block = Block::default()
            .borders(if room_for_border {
                Borders::ALL
            } else {
                Borders::NONE
            })
            .border_set(theme.borders())
            .border_style(theme.separator(false))
            .style(theme.overlay());
        let inner = block.inner(area);
        frame.render_widget(block, area);
        let columns = usize::from(inner.width);
        let rows = usize::from(inner.height.saturating_sub(1));
        let (_, effect) = confirm.action.question_and_effect();
        let mut lines: Vec<Line> = confirm
            .action
            .question_lines(columns, rows)
            .into_iter()
            .map(|line| Line::styled(line, Style::default().add_modifier(Modifier::BOLD)))
            .collect();
        let effect = wrap(effect, columns);
        if lines.len() + effect.len() <= rows {
            lines.extend(effect.into_iter().map(Line::raw));
        }
        lines.truncate(rows);
        frame.render_widget(
            Paragraph::new(lines),
            Rect::new(inner.x, inner.y, inner.width, rows as u16),
        );
        let hint = if columns >= 20 {
            "y confirm   n/Esc no"
        } else {
            "y yes n no"
        };
        frame.render_widget(
            Paragraph::new(hint).style(theme.accent()),
            Rect::new(inner.x, inner.bottom().saturating_sub(1), inner.width, 1),
        );
    }
}
