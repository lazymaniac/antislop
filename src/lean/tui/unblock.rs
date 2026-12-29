//! The way out for a step that stopped: what happened, and what the user can
//! do about it. The choices are the recovery actions the daemon offers.

use super::app::jump_guard::move_hint;
use super::theme::Theme;
use super::view::{TaskRow, clean, fit_hint, truncate, wrap};
use crate::lean::{COMMENT_ORCHESTRATOR, ORCHESTRATOR, PLANNER, RecoveryAction};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

/// Whether a task has stopped short of approval and waits for the user.
pub fn is_blocked(status: &str) -> bool {
    matches!(
        status,
        "failed" | "coordinating" | "needs_user" | "waiting" | "cancelled" | "skipped"
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub action: RecoveryAction,
    pub label: &'static str,
    /// The user may write a hint or a reason first.
    pub asks_text: bool,
}

/// The choices that fit a stopped task: a writer's change can be kept or
/// integrated after independent approval. Tasks can be retried with guidance
/// or cancelled; unresolved requirements remain open.
pub fn choices_for(task: &TaskRow) -> Vec<Choice> {
    if matches!(task.status.as_str(), "queued" | "working" | "reviewing") {
        return vec![restart_choice()];
    }
    let mut choices = vec![retry_choice()];
    if task.change_kind.has_delivery() && matches!(task.status.as_str(), "needs_user" | "failed") {
        choices.extend(written_recovery_choices());
    }
    choices.push(restart_choice());
    choices
}

fn choice(action: RecoveryAction, label: &'static str, asks_text: bool) -> Choice {
    Choice {
        action,
        label,
        asks_text,
    }
}

fn restart_choice() -> Choice {
    choice(
        RecoveryAction::RestartAgent,
        "Restart the agent in a fresh session",
        true,
    )
}

fn retry_choice() -> Choice {
    choice(
        RecoveryAction::RetryWithGuidance,
        "Retry with a hint for the worker",
        true,
    )
}

fn written_recovery_choices() -> [Choice; 3] {
    [
        choice(
            RecoveryAction::IntegrateWithConsent,
            "Review integration readiness and choose files",
            false,
        ),
        choice(
            RecoveryAction::KeepOnBranch,
            "Preserve its change while integration is pending",
            false,
        ),
        choice(
            RecoveryAction::ReviewManualSnapshot,
            "I fixed it myself: review my working tree",
            false,
        ),
    ]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    None,
    Close,
    Choose(Choice),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unblock {
    pub plan: String,
    pub task: String,
    pub title: String,
    pub status: String,
    pub reason: String,
    pub choices: Vec<Choice>,
    pub selected: usize,
    /// Where each choice was drawn, for the mouse.
    pub rects: Vec<Rect>,
    /// First shown row of the wrapped reason, and how many rows were drawn.
    reason_scroll: usize,
    reason_page: usize,
    pub(super) enter_held: bool,
    pub(super) held: bool,
}

impl Unblock {
    pub fn auditor(plan: &str, reason: &str) -> Self {
        Self::auditor_stop(plan, "stopped", reason)
    }

    pub fn auditor_stop(plan: &str, status: &str, reason: &str) -> Self {
        Self {
            plan: plan.into(),
            task: super::view::AUDITOR.into(),
            title: "End-to-End & Final Audit".into(),
            status: stop_status(status),
            reason: reason.into(),
            choices: vec![choice(
                RecoveryAction::RestartAgent,
                "Retry the final audit; keep approved task results",
                false,
            )],
            selected: 0,
            rects: Vec::new(),
            reason_scroll: 0,
            reason_page: 1,
            enter_held: false,
            held: false,
        }
    }

    pub fn orchestrator() -> Self {
        Self::orchestrator_stop(
            ORCHESTRATOR,
            "working",
            "Restart orchestration while preserving conversation history and task work.",
        )
    }

    pub fn orchestrator_stop(role: &str, status: &str, reason: &str) -> Self {
        let title = match role {
            ORCHESTRATOR => "Orchestrator",
            PLANNER => "Planner",
            COMMENT_ORCHESTRATOR => "Comment Orchestrator",
            other => other,
        };
        let mut modal = Self::new(
            "",
            &TaskRow {
                id: ORCHESTRATOR.into(),
                title: title.into(),
                status: stop_status(status),
                reason: Some(reason.into()),
                ..TaskRow::default()
            },
        );
        modal.choices = vec![choice(
            RecoveryAction::RestartAgent,
            "Restart the orchestrator in a fresh session",
            false,
        )];
        modal
    }

    pub fn review_agent(role: &str, title: &str, status: &str, reason: &str) -> Self {
        let mut modal = Self::new(
            "",
            &TaskRow {
                id: role.into(),
                title: title.into(),
                status: stop_status(status),
                reason: Some(reason.into()),
                ..TaskRow::default()
            },
        );
        modal.choices = vec![choice(
            RecoveryAction::RestartAgent,
            "Restart this code review agent in a fresh session",
            false,
        )];
        modal
    }

    pub fn new(plan: &str, task: &TaskRow) -> Self {
        Self {
            plan: plan.to_owned(),
            task: task.id.clone(),
            title: task.title.clone(),
            status: task.status.clone(),
            reason: task
                .reason
                .clone()
                .unwrap_or_else(|| "no reason was recorded".into()),
            choices: choices_for(task),
            selected: 0,
            rects: Vec::new(),
            reason_scroll: 0,
            reason_page: 1,
            enter_held: false,
            held: false,
        }
    }

    pub fn key(&mut self, key: KeyEvent) -> Outcome {
        let last = self.choices.len().saturating_sub(1);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => Outcome::Close,
            KeyCode::Up | KeyCode::Char('k') => {
                self.selected = self.selected.saturating_sub(1);
                Outcome::None
            }
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Tab => {
                self.selected = (self.selected + 1).min(last);
                Outcome::None
            }
            KeyCode::PageUp => {
                self.scroll_reason(false, self.reason_page);
                Outcome::None
            }
            KeyCode::PageDown => {
                self.scroll_reason(true, self.reason_page);
                Outcome::None
            }
            KeyCode::Char(c @ '1'..='9') => {
                let index = (c as usize) - ('1' as usize);
                match self.choices.get(index) {
                    Some(choice) => Outcome::Choose(choice.clone()),
                    None => Outcome::None,
                }
            }
            KeyCode::Enter => self
                .choices
                .get(self.selected)
                .cloned()
                .map_or(Outcome::None, Outcome::Choose),
            _ => Outcome::None,
        }
    }

    /// Scrolls a reason longer than its rows; drawing stops it at the end.
    fn scroll_reason(&mut self, down: bool, rows: usize) {
        self.reason_scroll = if down {
            self.reason_scroll.saturating_add(rows)
        } else {
            self.reason_scroll.saturating_sub(rows)
        };
    }

    /// The wheel moves the reason by a few rows, never past unread ones.
    pub fn wheel(&mut self, down: bool) {
        self.scroll_reason(down, self.reason_page.min(3));
    }

    pub fn click(&mut self, col: u16, row: u16) -> Outcome {
        let at = Position::new(col, row);
        match self.rects.iter().position(|rect| rect.contains(at)) {
            Some(index) => {
                self.selected = index;
                Outcome::Choose(self.choices[index].clone())
            }
            None => Outcome::None,
        }
    }

    pub fn draw(&mut self, frame: &mut Frame) {
        let theme = Theme::from_env();
        let separator = theme.chrome("·");
        let area = frame.area();
        let width = box_width(area);
        let text_width = usize::from(width.saturating_sub(4)).max(1);
        let reason = wrap(&clean(&self.reason), text_width);
        let boxed = centered_box(area, width, self.choices.len(), reason.len().max(1));
        frame.render_widget(Clear, boxed);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_set(theme.borders())
            .border_style(theme.separator(false))
            .title(format!(
                " Task actions {} {separator} {} ",
                clean(&self.task),
                self.status.replace('_', " ")
            ));
        let inner = block.inner(boxed);
        frame.render_widget(block, boxed);
        let lines = self.lines(inner, text_width, &reason);
        frame.render_widget(Paragraph::new(lines), inner);
    }

    fn lines(&mut self, inner: Rect, text_width: usize, reason: &[String]) -> Vec<Line<'static>> {
        // The title, a blank row, the choices and the footer keep their rows.
        let free = usize::from(inner.height).saturating_sub(self.choices.len() + 3);
        self.reason_page = free.clamp(1, reason.len().max(1));
        self.reason_scroll = self
            .reason_scroll
            .min(reason.len().saturating_sub(self.reason_page));
        let end = (self.reason_scroll + self.reason_page).min(reason.len());
        let mut lines = title_lines(&self.title, &reason[self.reason_scroll..end], text_width);
        self.rects = choice_rects(inner, lines.len() as u16, self.choices.len());
        lines.extend(choice_lines(
            &self.choices,
            self.selected,
            !self.held,
            text_width,
        ));
        let shown = (reason.len() > self.reason_page).then(|| {
            format!(
                "PgUp/PgDn reason {}-{end}/{}",
                self.reason_scroll + 1,
                reason.len()
            )
        });
        let (hint, footer_width) = if self.held {
            let rows_above_move = inner.height.saturating_sub(1);
            lines.truncate(usize::from(rows_above_move));
            let width = usize::from(inner.width);
            (move_hint(&Theme::from_env(), width, true), width)
        } else if self.enter_held {
            let width = usize::from(inner.width);
            (held_hint(shown.as_deref(), width), width)
        } else if let Some(shown) = &shown {
            let parts = [shown, "↑/↓ choose", "Enter or 1-9 do it", "Esc back"];
            (fit_hint(&parts, text_width, true), text_width)
        } else {
            (
                "↑/↓ choose · Enter or 1-9 do it · Esc back".into(),
                text_width,
            )
        };
        append_footer(&mut lines, inner.height, footer_width, &hint);
        lines
    }
}

fn held_hint(shown: Option<&str>, width: usize) -> String {
    let keys = ["↑/↓ then Enter, or 1-9", "↑↓→Enter, 1-9"]
        .into_iter()
        .find(|keys| keys.width() <= width)
        .unwrap_or("↑↓→Ent,1-9");
    let mut parts = vec![keys];
    parts.extend(shown);
    parts.push("Esc back");
    let hint = fit_hint(&parts, width, true);
    if hint.width() <= width {
        hint
    } else {
        keys.to_owned()
    }
}

fn stop_status(status: &str) -> String {
    if status.trim().is_empty() {
        "stopped".into()
    } else {
        status.into()
    }
}

fn box_width(area: Rect) -> u16 {
    area.width.saturating_sub(4).clamp(12, 78)
}

fn centered_box(area: Rect, width: u16, choices: usize, reason_rows: usize) -> Rect {
    let height = (choices + reason_rows + 7).min(usize::from(area.height)) as u16;
    Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    )
}

fn title_lines(title: &str, reason: &[String], width: usize) -> Vec<Line<'static>> {
    let error = Theme::from_env().error();
    let mut lines = vec![Line::from(Span::styled(
        truncate(&clean(title), width),
        Style::default().add_modifier(Modifier::BOLD),
    ))];
    lines.extend(
        reason
            .iter()
            .map(|row| Line::from(Span::styled(row.clone(), error))),
    );
    if reason.is_empty() {
        lines.push(Line::raw(""));
    }
    lines.push(Line::raw(""));
    lines
}

fn choice_rects(inner: Rect, top: u16, count: usize) -> Vec<Rect> {
    (0..count)
        .map(|index| {
            let y = inner.y + top + index as u16;
            if y < inner.bottom().saturating_sub(1) {
                Rect::new(inner.x, y, inner.width, 1)
            } else {
                Rect::default()
            }
        })
        .collect()
}

fn choice_lines(
    choices: &[Choice],
    selected: usize,
    numbered: bool,
    width: usize,
) -> Vec<Line<'static>> {
    choices
        .iter()
        .enumerate()
        .map(|(index, choice)| {
            let picked = index == selected;
            let marker = if picked { "▸" } else { " " };
            let style = if picked {
                Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
            } else {
                Style::default()
            };
            let number = if numbered {
                format!("{}. ", index + 1)
            } else {
                String::new()
            };
            Line::from(Span::styled(
                truncate(&format!("{marker} {number}{}", choice.label), width + 1),
                style,
            ))
        })
        .collect()
}

fn append_footer(lines: &mut Vec<Line<'static>>, height: u16, width: usize, hint: &str) {
    if height > lines.len() as u16 {
        let gap = height - 1 - lines.len() as u16;
        lines.extend((0..gap).map(|_| Line::raw("")));
        lines.push(Line::from(Span::styled(
            truncate(&Theme::from_env().chrome(hint), width),
            Theme::from_env().dim(),
        )));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    fn row(status: &str, writes: bool) -> TaskRow {
        TaskRow {
            id: "t1".into(),
            title: "Storage".into(),
            status: status.into(),
            change_kind: if writes {
                crate::lean::tasks::ChangeKind::Code
            } else {
                crate::lean::tasks::ChangeKind::None
            },
            reason: Some("the reviewer repeated the same findings".into()),
            ..TaskRow::default()
        }
    }

    fn press(modal: &mut Unblock, code: KeyCode) -> Outcome {
        modal.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn actions(task: &TaskRow) -> Vec<RecoveryAction> {
        choices_for(task).into_iter().map(|c| c.action).collect()
    }

    #[test]
    fn the_choices_fit_why_the_task_stopped() {
        use RecoveryAction::*;
        assert_eq!(
            actions(&row("needs_user", true)),
            [
                RetryWithGuidance,
                IntegrateWithConsent,
                KeepOnBranch,
                ReviewManualSnapshot,
                RestartAgent,
            ]
        );
        assert_eq!(
            actions(&row("failed", true)),
            [
                RetryWithGuidance,
                IntegrateWithConsent,
                KeepOnBranch,
                ReviewManualSnapshot,
                RestartAgent,
            ]
        );
        assert_eq!(
            actions(&row("needs_user", false)),
            [RetryWithGuidance, RestartAgent]
        );
        assert_eq!(
            actions(&row("waiting", true)),
            [RetryWithGuidance, RestartAgent]
        );
        assert!(is_blocked("skipped") && !is_blocked("working") && !is_blocked("approved"));
    }

    #[test]
    fn active_tasks_offer_only_restart() {
        for status in ["queued", "working", "reviewing"] {
            assert_eq!(actions(&row(status, true)), [RecoveryAction::RestartAgent]);
        }
    }

    #[test]
    fn keys_and_clicks_choose_and_the_text_asking_ones_say_so() {
        let mut modal = Unblock::new("p1", &row("needs_user", false));
        assert_eq!(press(&mut modal, KeyCode::Down), Outcome::None);
        let Outcome::Choose(choice) = press(&mut modal, KeyCode::Enter) else {
            panic!("Enter chooses");
        };
        assert_eq!(choice.action, RecoveryAction::RestartAgent);
        assert!(choice.asks_text);
        let Outcome::Choose(choice) = press(&mut modal, KeyCode::Char('1')) else {
            panic!("a number chooses");
        };
        assert!(choice.asks_text);
        assert_eq!(press(&mut modal, KeyCode::Char('9')), Outcome::None);
        assert_eq!(press(&mut modal, KeyCode::Esc), Outcome::Close);
        // Up at the top and Down at the bottom stay put.
        modal.selected = 0;
        press(&mut modal, KeyCode::Up);
        assert_eq!(modal.selected, 0);
        for _ in 0..10 {
            press(&mut modal, KeyCode::Down);
        }
        assert_eq!(modal.selected, modal.choices.len() - 1);
    }

    #[test]
    fn the_modal_draws_on_any_terminal_and_clicks_hit_what_was_drawn() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        let mut modal = Unblock::new("p1", &row("needs_user", true));
        for (w, h) in [(80, 24), (40, 12), (12, 5), (2, 2)] {
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            term.draw(|f| modal.draw(f)).unwrap();
        }
        let mut term = Terminal::new(TestBackend::new(80, 24)).unwrap();
        term.draw(|f| modal.draw(f)).unwrap();
        let text: String = term
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(text.contains("Task actions t1"));
        assert!(text.contains("the reviewer repeated the same findings"));
        let rect = modal.rects[1];
        let Outcome::Choose(choice) = modal.click(rect.x + 2, rect.y) else {
            panic!("a click on a choice chooses it");
        };
        assert_eq!(choice.action, RecoveryAction::IntegrateWithConsent);
        assert_eq!(modal.click(0, 0), Outcome::None);
    }

    #[test]
    fn a_long_reason_scrolls_while_the_choices_stay_in_reach() {
        use crate::lean::tui::tests::terminal_text;
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        let mut task = row("needs_user", true);
        let rows: String = (0..40).map(|n| format!("row {n}\n")).collect();
        task.reason = Some(format!("{rows}TAIL_MARK"));
        let mut modal = Unblock::new("p1", &task);
        for (w, h) in [(80, 24), (40, 12), (12, 5)] {
            let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
            let mut draw = |modal: &mut Unblock| {
                term.draw(|f| modal.draw(f)).unwrap();
                terminal_text(&term)
            };
            assert!(draw(&mut modal).contains("row 0"));
            // Twelve columns split the mark over two rows, shown in turn.
            let mut seen = String::new();
            for _ in 0..200 {
                modal.wheel(true);
                seen.push_str(&draw(&mut modal));
            }
            assert!(seen.contains("TAIL_M"), "{w}x{h}");
            if h > 5 {
                let rect = modal.rects[4];
                assert!(matches!(modal.click(rect.x, rect.y), Outcome::Choose(_)));
                assert!(draw(&mut modal).contains("5. Restart the agent"));
            }
            for _ in 0..200 {
                press(&mut modal, KeyCode::PageUp);
            }
        }
    }
}
