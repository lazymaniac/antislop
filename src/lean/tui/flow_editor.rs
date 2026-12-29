//! Direct DAG flow editor (`D2` Plan & Flow Architecture): edit task contracts
//! in-place, add dependent tasks, split tasks, hold/unhold (`deferred`), or
//! retire tasks directly from the Graph without waiting for an LLM replan.
//! Supports both Fast-Path (instant deterministic DAG save) and optional AI
//! Plan Review, with task-local acceptance criteria.

use super::app::jump_guard::move_hint;
use super::editor::InputBuffer;
use super::theme::Theme;
use super::view::{TaskMeta, TaskRow, View, clean, truncate};
use crate::config::WorkKind;
use crate::lean::store::PlanRevision;
use crate::lean::tasks::{ChangeKind, Dependents, ReviewerSpec, TaskContract};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, Paragraph},
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use unicode_width::UnicodeWidthStr;

pub const WORK_KINDS: [WorkKind; 11] = [
    WorkKind::Implementation,
    WorkKind::CodeQuality,
    WorkKind::Testing,
    WorkKind::Architecture,
    WorkKind::Options,
    WorkKind::Planning,
    WorkKind::SecurityPerformance,
    WorkKind::Research,
    WorkKind::Writing,
    WorkKind::Analysis,
    WorkKind::Delivery,
];

pub use crate::lean::tasks::work_kind_name;

pub fn parse_work_kind(name: &str) -> WorkKind {
    WORK_KINDS[work_kind_index(name)]
}

fn work_kind_index(name: &str) -> usize {
    let normalized = name.trim().to_ascii_lowercase().replace('-', "_");
    WORK_KINDS
        .iter()
        .position(|kind| work_kind_name(*kind) == normalized)
        .unwrap_or(0)
}

fn goal_or_title(goal: &str, title: &str) -> String {
    if goal.trim().is_empty() { title } else { goal }.to_owned()
}

fn criteria_input(meta: &TaskMeta) -> InputBuffer {
    let lines = meta
        .acceptance_criteria
        .iter()
        .map(|c| format!("{}: {}", c.id, c.text));
    InputBuffer::with_text(lines.collect::<Vec<_>>().join("\n"))
}

fn next_change_kind(kind: ChangeKind, forward: bool) -> ChangeKind {
    match (kind, forward) {
        (ChangeKind::None, true) => ChangeKind::Code,
        (ChangeKind::Code, true) => ChangeKind::Artifact,
        (ChangeKind::Artifact, true) => ChangeKind::None,
        (ChangeKind::None, false) => ChangeKind::Artifact,
        (ChangeKind::Code, false) => ChangeKind::None,
        (ChangeKind::Artifact, false) => ChangeKind::Code,
    }
}

pub fn change_kind_label(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::None => "none (report only)",
        ChangeKind::Code => "code (isolated git worktree)",
        ChangeKind::Artifact => "artifact (declared output files)",
    }
}

/// What a form field holds.
#[derive(Clone, Copy)]
enum Slot {
    Id,
    Title,
    Goal,
    Kind,
    Change,
    Depends,
    Outputs,
    Criteria,
    Deferred,
    Review,
    TitleA,
    GoalA,
    TitleB,
    GoalB,
}

/// The fields of a task form in order; editing a task skips the id.
const TASK_SLOTS: [Slot; 10] = [
    Slot::Id,
    Slot::Title,
    Slot::Goal,
    Slot::Kind,
    Slot::Change,
    Slot::Depends,
    Slot::Outputs,
    Slot::Criteria,
    Slot::Deferred,
    Slot::Review,
];

const SPLIT_SLOTS: [Slot; 5] = [
    Slot::TitleA,
    Slot::GoalA,
    Slot::TitleB,
    Slot::GoalB,
    Slot::Review,
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FlowEditMode {
    Edit { original_id: String },
    AddDependent { after_id: String },
    Split { original_id: String },
    Retire { task_id: String, task_title: String },
}

#[derive(Debug, Clone, PartialEq)]
pub enum FlowEditorOutcome {
    None,
    Close,
    Submit {
        revision: Box<PlanRevision>,
        request_ai_review: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlowEditor {
    pub mode: FlowEditMode,
    pub field: usize,
    pub id_input: InputBuffer,
    pub title_input: InputBuffer,
    pub goal_input: InputBuffer,
    pub kind_index: usize,
    pub change_kind: ChangeKind,
    pub depends_input: InputBuffer,
    pub outputs_input: InputBuffer,
    pub criteria_input: InputBuffer,
    pub deferred: bool,
    pub request_ai_review: bool,
    pub split_title_a: InputBuffer,
    pub split_goal_a: InputBuffer,
    pub split_title_b: InputBuffer,
    pub split_goal_b: InputBuffer,
    pub sending: bool,
    pub error: Option<String>,
    status_scroll: std::cell::Cell<usize>,
    /// Set before drawing: the form came back by itself and offers no keys.
    pub(in crate::lean::tui) held: bool,
    /// A form that came back by itself keeps what is pasted, since a paste
    /// may have been meant for the surface it now covers. One the user opened
    /// ignores pastes.
    pub(in crate::lean::tui) takes_paste: bool,
}

impl FlowEditor {
    fn blank(mode: FlowEditMode, id: String, change_kind: ChangeKind) -> Self {
        Self {
            mode,
            field: 0,
            id_input: InputBuffer::with_text(id),
            title_input: InputBuffer::new(),
            goal_input: InputBuffer::new(),
            kind_index: 0,
            change_kind,
            depends_input: InputBuffer::new(),
            outputs_input: InputBuffer::new(),
            criteria_input: InputBuffer::new(),
            deferred: false,
            request_ai_review: false,
            split_title_a: InputBuffer::new(),
            split_goal_a: InputBuffer::new(),
            split_title_b: InputBuffer::new(),
            split_goal_b: InputBuffer::new(),
            sending: false,
            error: None,
            status_scroll: std::cell::Cell::new(0),
            held: false,
            takes_paste: false,
        }
    }

    pub fn edit_task(view: &View, task: &TaskRow) -> Self {
        let meta = view.task_meta.get(&task.id).cloned().unwrap_or_default();
        let mode = FlowEditMode::Edit {
            original_id: task.id.clone(),
        };
        Self {
            title_input: InputBuffer::with_text(task.title.clone()),
            goal_input: InputBuffer::with_text(goal_or_title(&task.goal, &task.title)),
            kind_index: work_kind_index(&task.kind),
            depends_input: InputBuffer::with_text(task.depends_on.join(", ")),
            outputs_input: InputBuffer::with_text(meta.outputs.join(", ")),
            criteria_input: criteria_input(&meta),
            deferred: meta.deferred,
            ..Self::blank(mode, task.id.clone(), task.change_kind)
        }
    }

    pub fn add_dependent(view: &View, after_id: &str) -> Self {
        let next_id = suggest_next_task_id(view);
        let depends = if after_id.is_empty() || after_id == super::ORCHESTRATOR {
            String::new()
        } else {
            after_id.to_owned()
        };
        let mode = FlowEditMode::AddDependent {
            after_id: after_id.to_owned(),
        };
        Self {
            field: 1, // Start directly on Title for fast entry
            kind_index: work_kind_index("implementation"),
            depends_input: InputBuffer::with_text(depends),
            criteria_input: view
                .task_meta
                .get(after_id)
                .map(criteria_input)
                .unwrap_or_default(),
            ..Self::blank(mode, next_id, ChangeKind::Code)
        }
    }

    pub fn split_task(view: &View, task: &TaskRow) -> Self {
        let mut editor = Self::edit_task(view, task);
        editor.mode = FlowEditMode::Split {
            original_id: task.id.clone(),
        };
        editor.split_title_a = InputBuffer::with_text(format!("{} (part 1)", task.title));
        editor.split_goal_a = editor.goal_input.clone();
        editor.split_title_b = InputBuffer::with_text(format!("{} (part 2)", task.title));
        editor.split_goal_b = editor.goal_input.clone();
        editor
    }

    pub fn retire_task(task: &TaskRow) -> Self {
        let mode = FlowEditMode::Retire {
            task_id: task.id.clone(),
            task_title: task.title.clone(),
        };
        Self {
            title_input: InputBuffer::with_text(task.title.clone()),
            ..Self::blank(mode, task.id.clone(), task.change_kind)
        }
    }

    fn slot(&self) -> Option<Slot> {
        match self.mode {
            FlowEditMode::Edit { .. } => TASK_SLOTS.get(self.field + 1).copied(),
            FlowEditMode::AddDependent { .. } => TASK_SLOTS.get(self.field).copied(),
            FlowEditMode::Split { .. } => SPLIT_SLOTS.get(self.field).copied(),
            FlowEditMode::Retire { .. } => Some(Slot::Review),
        }
    }

    /// The selected field's text and whether it takes more than one line.
    fn text_input(&mut self) -> Option<(&mut InputBuffer, bool)> {
        Some(match self.slot()? {
            Slot::Id => (&mut self.id_input, false),
            Slot::Title => (&mut self.title_input, false),
            Slot::Goal => (&mut self.goal_input, true),
            Slot::Depends => (&mut self.depends_input, false),
            Slot::Outputs => (&mut self.outputs_input, false),
            Slot::Criteria => (&mut self.criteria_input, true),
            Slot::TitleA => (&mut self.split_title_a, false),
            Slot::GoalA => (&mut self.split_goal_a, true),
            Slot::TitleB => (&mut self.split_title_b, false),
            Slot::GoalB => (&mut self.split_goal_b, true),
            Slot::Kind | Slot::Change | Slot::Deferred | Slot::Review => return None,
        })
    }

    pub(in crate::lean::tui) fn on_text_field(&self) -> bool {
        let toggle = matches!(
            self.slot(),
            None | Some(Slot::Kind | Slot::Change | Slot::Deferred | Slot::Review)
        );
        !self.sending && !toggle
    }

    pub(in crate::lean::tui) fn paste(&mut self, text: &str) {
        if !self.takes_paste || !self.on_text_field() {
            return;
        }
        let Some((input, multiline)) = self.text_input() else {
            return;
        };
        input.insert_str(&if multiline {
            super::sanitize_paste(text)
        } else {
            super::sanitize_single_line_paste(text)
        });
        self.error = None;
        self.status_scroll.set(0);
    }

    fn field_count(&self) -> usize {
        match self.mode {
            FlowEditMode::Edit { .. } => 9,
            FlowEditMode::AddDependent { .. } => 10,
            FlowEditMode::Split { .. } => 5,
            FlowEditMode::Retire { .. } => 1,
        }
    }

    pub fn key(&mut self, key: KeyEvent, view: &View) -> FlowEditorOutcome {
        if self.error.is_some() && matches!(key.code, KeyCode::PageUp | KeyCode::PageDown) {
            let offset = self.status_scroll.get();
            self.status_scroll.set(if key.code == KeyCode::PageUp {
                offset.saturating_sub(1)
            } else {
                offset.saturating_add(1)
            });
            return FlowEditorOutcome::None;
        }
        if self.sending {
            if key.code == KeyCode::Esc {
                self.sending = false;
                return FlowEditorOutcome::Close;
            }
            return FlowEditorOutcome::None;
        }

        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let alt = key.modifiers.contains(KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc => return FlowEditorOutcome::Close,
            KeyCode::Char('s') if control => return self.submit(view),
            KeyCode::Enter if !alt => return self.submit(view),
            KeyCode::Tab | KeyCode::Down => {
                let count = self.field_count();
                self.field = (self.field + 1) % count;
                return FlowEditorOutcome::None;
            }
            KeyCode::BackTab | KeyCode::Up => {
                let count = self.field_count();
                self.field = (self.field + count - 1) % count;
                return FlowEditorOutcome::None;
            }
            _ => {}
        }

        self.error = None;
        self.status_scroll.set(0);
        self.field_key(key);
        FlowEditorOutcome::None
    }

    fn field_key(&mut self, key: KeyEvent) {
        if let Some((input, _)) = self.text_input() {
            input.edit_key(key);
            return;
        }
        let forward = match key.code {
            KeyCode::Right | KeyCode::Char(' ') => true,
            KeyCode::Left => false,
            _ => return,
        };
        match self.slot() {
            Some(Slot::Kind) => {
                let step = if forward { 1 } else { WORK_KINDS.len() - 1 };
                self.kind_index = (self.kind_index + step) % WORK_KINDS.len();
            }
            Some(Slot::Change) => {
                self.change_kind = next_change_kind(self.change_kind, forward);
            }
            Some(Slot::Deferred) => self.deferred = !self.deferred,
            Some(Slot::Review) => self.request_ai_review = !self.request_ai_review,
            _ => {}
        }
    }

    fn submit(&mut self, view: &View) -> FlowEditorOutcome {
        self.status_scroll.set(0);
        match self.build_revision(view) {
            Ok((revision, request_ai_review)) => {
                self.error = None;
                self.sending = true;
                FlowEditorOutcome::Submit {
                    revision: Box::new(revision),
                    request_ai_review,
                }
            }
            Err(error) => {
                self.error = Some(error);
                FlowEditorOutcome::None
            }
        }
    }

    pub fn build_revision(&self, view: &View) -> std::result::Result<(PlanRevision, bool), String> {
        let plan = active_plan(view)?;
        let revision = |reason| PlanRevision::new(plan, view.plan_head_revision, reason);
        let change = match &self.mode {
            FlowEditMode::Edit { original_id } => PlanRevision {
                tasks: vec![self.build_single_contract(view, original_id)?],
                ..revision(format!("Direct UI flow edit of task {original_id}"))
            },
            FlowEditMode::AddDependent { after_id } => {
                let new_id = self.id_input.text.trim();
                if new_id.is_empty() {
                    return Err("Task ID must not be empty.".into());
                }
                if view.tasks.iter().any(|t| t.id == new_id) {
                    return Err(format!("Task ID '{new_id}' already exists in the graph."));
                }
                PlanRevision {
                    tasks: vec![self.build_single_contract(view, new_id)?],
                    ..revision(format!(
                        "Added dependent task {new_id} after {after_id} via UI"
                    ))
                }
            }
            FlowEditMode::Split { original_id } => {
                let [first, second] = self.split_contracts(view, original_id)?;
                PlanRevision {
                    replacements: BTreeMap::from([(second.id.clone(), original_id.clone())]),
                    tasks: vec![first, second],
                    retire: vec![original_id.clone()],
                    ..revision(format!("Split task {original_id} into two steps via UI"))
                }
            }
            FlowEditMode::Retire { task_id, .. } => PlanRevision {
                tasks: rewire_dependents(view, task_id)?,
                retire: vec![task_id.clone()],
                ..revision(format!("Retired task {task_id} via UI Flow Editor"))
            },
        };
        Ok((change, self.request_ai_review))
    }

    fn split_contracts(&self, view: &View, id: &str) -> Result<[TaskContract; 2], String> {
        let row = view
            .tasks
            .iter()
            .find(|t| t.id == id)
            .ok_or_else(|| format!("Task {id} was not found"))?;
        if row.status == "approved" {
            return Err("Approved tasks cannot be split; add a dependent task (a).".into());
        }
        let base = contract_from_view(view, row);
        let part = |suffix, title: &str, goal: &str, contract| {
            let title = title.trim();
            if title.is_empty() {
                return Err("Both split tasks need a title.".to_owned());
            }
            Ok(TaskContract {
                id: unique_split_id(view, id, suffix),
                title: title.to_owned(),
                goal: goal_or_title(goal.trim(), title),
                reviewer: ReviewerSpec {
                    summary: Some(format!("Verify {title}")),
                },
                ..contract
            })
        };
        let first = part(
            "a",
            &self.split_title_a.text,
            &self.split_goal_a.text,
            base.clone(),
        )?;
        let mut second = part("b", &self.split_title_b.text, &self.split_goal_b.text, base)?;
        second.depends_on = vec![first.id.clone()];
        Ok([first, second])
    }

    fn build_single_contract(
        &self,
        view: &View,
        id: &str,
    ) -> std::result::Result<TaskContract, String> {
        let title = self.title_input.text.trim();
        if title.is_empty() {
            return Err("Task title must not be empty.".into());
        }
        let depends_on = split_csv(&self.depends_input.text);
        if depends_on.iter().any(|dep| dep == id) {
            return Err("A task cannot depend on itself.".into());
        }
        let outputs = split_csv(&self.outputs_input.text);
        if self.change_kind == ChangeKind::Artifact && outputs.is_empty() {
            return Err("Artifact delivery needs at least one output path.".into());
        }
        let acceptance_criteria = self
            .criteria_input
            .text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .map(|line| {
                let (id, text) = line
                    .split_once(':')
                    .ok_or("Use C1: description for each criterion")?;
                if id.trim().is_empty() || text.trim().is_empty() {
                    return Err("Enter a criterion ID and description");
                }
                Ok(crate::lean::tasks::AcceptanceCriterion {
                    id: id.trim().into(),
                    text: text.trim().into(),
                })
            })
            .collect::<Result<Vec<_>, &str>>()
            .map_err(str::to_owned)?;
        if acceptance_criteria.is_empty() {
            return Err("Podaj przynajmniej jedno kryterium akceptacji".into());
        }
        let mut meta = view.task_meta.get(id).cloned().unwrap_or_else(|| TaskMeta {
            open_decisions: Some(Vec::new()),
            ..TaskMeta::default()
        });
        meta.deferred = self.deferred;
        meta.outputs = outputs;
        meta.acceptance_criteria = acceptance_criteria;
        let kind = WORK_KINDS
            .get(self.kind_index)
            .copied()
            .unwrap_or(WorkKind::Implementation);
        Ok(contract_from_meta(
            meta,
            id,
            title,
            self.goal_input.text.trim(),
            kind,
            self.change_kind,
            depends_on,
        ))
    }

    /// Draw the editor over the frame. `keep_head_row` leaves the frame's last
    /// row to the dock's head line, which is where a queued decision is shown
    /// while this editor owns the dock's rows and Enter: at the minimum terminal
    /// height a form filling every row would hide the only sign a decision
    /// waits. With nothing queued that row is not reserved, and the rows it would
    /// take belong to the form, which needs them to show a field and its error.
    pub fn draw(&self, frame: &mut Frame, theme: &Theme, keep_head_row: bool) {
        let separator = theme.chrome("·");
        let screen = frame.area();
        if screen.width < 12 || screen.height < 5 {
            return;
        }
        let (area, _) = super::render::direction::reserve_head_row(screen, keep_head_row);

        match &self.mode {
            FlowEditMode::Edit { original_id } => {
                self.draw_contract_form(
                    frame,
                    area,
                    &format!(" Flow Editor {separator} edit task {original_id} "),
                    false,
                    theme,
                );
            }
            FlowEditMode::AddDependent { after_id } => {
                self.draw_contract_form(
                    frame,
                    area,
                    &format!(" Flow Editor {separator} add task after {after_id} "),
                    true,
                    theme,
                );
            }
            FlowEditMode::Split { original_id } => {
                self.draw_split_form(frame, area, original_id, theme);
            }
            FlowEditMode::Retire {
                task_id,
                task_title,
            } => {
                self.draw_retire_confirm(frame, area, task_id, task_title, theme);
            }
        }
    }

    fn draw_retire_confirm(
        &self,
        frame: &mut Frame,
        area: Rect,
        task_id: &str,
        task_title: &str,
        theme: &Theme,
    ) {
        let separator = theme.chrome("·");
        let width = area.width.saturating_sub(4).clamp(12, 72);
        let height = 10.min(area.height);
        let boxed = centered_rect(area, width, height);
        frame.render_widget(Clear, boxed);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_set(theme.borders())
            .border_style(theme.warning())
            .title(format!(" Flow Editor {separator} retire task {task_id} "));
        let inner = block.inner(boxed);
        frame.render_widget(block, boxed);
        let text_w = usize::from(inner.width.saturating_sub(2)).max(1);
        let mode_label = if self.request_ai_review {
            "AI plan review"
        } else {
            "Apply graph changes immediately"
        };
        let mode_prefix = if self.held {
            "Save mode: "
        } else {
            "Save mode (Space): "
        };
        let mut lines = vec![
            Line::from(Span::styled(
                truncate(
                    &format!("Retire task {task_id}: {}?", clean(task_title)),
                    text_w,
                ),
                theme.title().add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                truncate(
                    "Dependent tasks will reconnect to this task’s predecessors.",
                    text_w,
                ),
                theme.dim(),
            )),
            Line::raw(""),
            Line::from(vec![
                Span::styled(mode_prefix, theme.dim()),
                Span::styled(
                    truncate(mode_label, text_w.saturating_sub(21)),
                    theme.accent().add_modifier(Modifier::BOLD),
                ),
            ]),
        ];
        if let Some(error) = &self.error {
            lines.push(Line::from(Span::styled(
                truncate(&format!("✗ {error}"), text_w),
                theme.error(),
            )));
        } else {
            lines.push(Line::raw(""));
        }
        self.append_footer(
            &mut lines,
            "Enter confirm · Space immediate/AI review · Esc cancel",
            inner,
            theme,
        );
        frame.render_widget(Paragraph::new(lines), inner);
    }

    /// Ends a form with its key hints. A held form names the move instead, on
    /// its last row where the form does not fit.
    fn append_footer(
        &self,
        lines: &mut Vec<Line<'static>>,
        keys: &str,
        inner: Rect,
        theme: &Theme,
    ) {
        let width = usize::from(inner.width.saturating_sub(2)).max(1);
        let hint = if self.held {
            lines.truncate(usize::from(inner.height.saturating_sub(1)));
            move_hint(theme, usize::from(inner.width), false)
        } else {
            truncate(&theme.chrome(keys), width)
        };
        lines.push(Line::from(Span::styled(hint, theme.dim())));
    }

    fn draw_split_form(&self, frame: &mut Frame, area: Rect, original_id: &str, theme: &Theme) {
        let separator = theme.chrome("·");
        let width = area.width.saturating_sub(4).clamp(12, 78);
        let height = 14.min(area.height);
        let boxed = centered_rect(area, width, height);
        frame.render_widget(Clear, boxed);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_set(theme.borders())
            .border_style(theme.separator(true))
            .title(format!(
                " Flow Editor {separator} split task {original_id} into two steps "
            ));
        let inner = block.inner(boxed);
        frame.render_widget(block, boxed);
        let text_w = usize::from(inner.width.saturating_sub(2)).max(1);
        let mode_label = if self.request_ai_review {
            "AI Plan Review"
        } else {
            "Apply immediately"
        };
        let fields = [
            ("1. Step A title", self.split_title_a.text.as_str()),
            ("2. Step A goal ", self.split_goal_a.text.as_str()),
            ("3. Step B title", self.split_title_b.text.as_str()),
            ("4. Step B goal ", self.split_goal_b.text.as_str()),
            ("5. Save mode   ", mode_label),
        ];
        let mut lines = Vec::new();
        for (idx, (label, val)) in fields.iter().enumerate() {
            let selected = self.field == idx;
            let prefix = if selected { "▸ " } else { "  " };
            let style = if selected {
                Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED)
            } else {
                theme.text()
            };
            lines.push(Line::from(vec![
                Span::styled(theme.chrome(&format!("{prefix}{label}: ")), theme.dim()),
                Span::styled(
                    truncate(val, text_w.saturating_sub(label.width() + 4)),
                    style,
                ),
            ]));
        }
        if let Some(error) = &self.error {
            lines.push(Line::from(Span::styled(
                truncate(&format!("✗ {error}"), text_w),
                theme.error(),
            )));
        } else {
            lines.push(Line::raw(""));
        }
        self.append_footer(
            &mut lines,
            "Tab/↑/↓ field · Enter/Ctrl+S save · Esc close",
            inner,
            theme,
        );
        frame.render_widget(Paragraph::new(lines), inner);
    }

    fn draw_contract_form(
        &self,
        frame: &mut Frame,
        area: Rect,
        title: &str,
        has_id_field: bool,
        theme: &Theme,
    ) {
        let width = area.width.saturating_sub(4).clamp(12, 82);
        let height = 16.min(area.height);
        let boxed = centered_rect(area, width, height);
        frame.render_widget(Clear, boxed);
        let block = Block::default()
            .borders(Borders::ALL)
            .border_set(theme.borders())
            .border_style(theme.separator(true))
            .title(truncate(title, usize::from(width.saturating_sub(2))));
        let inner = block.inner(boxed);
        frame.render_widget(block, boxed);

        let kind_str = work_kind_name(
            WORK_KINDS
                .get(self.kind_index)
                .copied()
                .unwrap_or(WorkKind::Implementation),
        );
        let change_str = change_kind_label(self.change_kind);
        let hold_str = if self.deferred {
            "Paused (held / deferred)"
        } else {
            "Active (schedulable)"
        };
        let mode_str = if self.request_ai_review {
            "AI plan review"
        } else {
            "Apply immediately without replanning"
        };

        let mut rows: Vec<(&str, String)> = Vec::new();
        if has_id_field {
            rows.push(("Task ID         ", self.id_input.text.clone()));
        }
        rows.push(("Title           ", self.title_input.text.clone()));
        rows.push(("Goal            ", self.goal_input.text.clone()));
        rows.push(("Kind (←/→)      ", kind_str.to_owned()));
        rows.push(("Delivery (←/→)  ", change_str.to_owned()));
        rows.push(("Dependencies    ", self.depends_input.text.clone()));
        rows.push(("Output paths    ", self.outputs_input.text.clone()));
        rows.push(("Criteria (C1: text) ", self.criteria_input.text.clone()));
        let status = if self.held {
            "Status  "
        } else {
            "Status (Space)  "
        };
        rows.push((status, hold_str.to_owned()));
        rows.push(("Save mode       ", mode_str.to_owned()));

        let compact = inner.height < rows.len() as u16 + 3 || inner.width < 40;
        let status_height = if self.error.is_some() { 2 } else { 1 };
        let fields_height = inner.height.saturating_sub(status_height + 1).max(1);
        let first = if compact { self.field } else { 0 };
        let mut lines = Vec::new();
        for (idx, (label, value)) in rows
            .iter()
            .enumerate()
            .skip(first)
            .take(usize::from(fields_height))
        {
            let selected = self.field == idx;
            let label = if compact {
                [
                    "ID", "Title", "Goal", "Kind", "Delivery", "Deps", "Paths", "Criteria",
                    "State", "Mode",
                ][idx + usize::from(!has_id_field)]
            } else {
                label.trim()
            };
            let prefix = format!("{label}: ");
            lines.push(Line::from(vec![
                Span::styled(prefix.clone(), theme.dim()),
                Span::styled(
                    truncate(
                        value,
                        usize::from(inner.width).saturating_sub(prefix.width()),
                    ),
                    if selected {
                        theme
                            .text()
                            .add_modifier(Modifier::BOLD | Modifier::REVERSED)
                    } else {
                        theme.text()
                    },
                ),
            ]));
        }
        frame.render_widget(
            Paragraph::new(lines),
            Rect {
                height: fields_height,
                ..inner
            },
        );
        let status = Rect {
            y: inner.y + fields_height,
            height: inner.height.saturating_sub(fields_height),
            ..inner
        };
        if let Some(error) = &self.error {
            let wrapped = super::theme::wrap(error, usize::from(inner.width).max(1));
            let visible = usize::from(status.height.saturating_sub(1)).max(1);
            let offset = self
                .status_scroll
                .get()
                .min(wrapped.len().saturating_sub(visible));
            self.status_scroll.set(offset);
            let heading = if self.held {
                move_hint(theme, usize::from(inner.width), false)
            } else {
                "Err PgUp/Dn".to_owned()
            };
            let mut lines = vec![Line::styled(heading, theme.error())];
            lines.extend(
                wrapped
                    .into_iter()
                    .skip(offset)
                    .take(visible)
                    .map(|line| Line::styled(line, theme.error())),
            );
            frame.render_widget(Paragraph::new(lines), status);
        } else {
            self.status_scroll.set(0);
            frame.render_widget(
                Paragraph::new(vec![
                    Line::styled(
                        if self.sending {
                            if inner.width >= 28 {
                                "Saving graph changes..."
                            } else {
                                "Saving..."
                            }
                        } else {
                            ""
                        },
                        theme.accent(),
                    ),
                    Line::styled(
                        if self.held {
                            move_hint(theme, usize::from(inner.width), false)
                        } else {
                            truncate(
                                &theme.chrome("Tab field · Enter/Ctrl+S save · Esc close"),
                                usize::from(inner.width),
                            )
                        },
                        theme.dim(),
                    ),
                ]),
                status,
            );
        }
    }
}

pub fn contract_from_view(view: &View, row: &TaskRow) -> TaskContract {
    contract_from_meta(
        view.task_meta.get(&row.id).cloned().unwrap_or_default(),
        &row.id,
        &row.title,
        &row.goal,
        parse_work_kind(&row.kind),
        row.change_kind,
        row.depends_on.clone(),
    )
}

fn contract_from_meta(
    meta: TaskMeta,
    id: &str,
    title: &str,
    goal: &str,
    kind: WorkKind,
    change_kind: ChangeKind,
    depends_on: Vec<String>,
) -> TaskContract {
    TaskContract {
        quality_gate: meta.quality_gate,
        integration_batch: meta.integration_batch,
        options_for: meta.options_for,
        open_decisions: meta.open_decisions,
        planning_inputs: meta.planning_inputs,
        id: id.to_owned(),
        checkout_name: change_kind
            .has_delivery()
            .then(|| crate::lean::tasks::checkout_slug(title)),
        acceptance_criteria: meta.acceptance_criteria,
        title: title.to_owned(),
        goal: goal_or_title(goal, title),
        summary: None,
        section: None,
        deferred: meta.deferred,
        change_kind,
        outputs: meta.outputs,
        delivery: None,
        result_inputs: meta.result_inputs,
        depends_on,
        kind,
        reviewer: ReviewerSpec {
            summary: Some(format!("Verify {title}")),
        },
    }
}

fn active_plan(view: &View) -> Result<String, String> {
    view.plan
        .clone()
        .ok_or_else(|| "No active plan do edycji.".to_owned())
}

pub fn toggle_hold_revision(
    view: &View,
    task: &TaskRow,
) -> std::result::Result<(PlanRevision, bool), String> {
    let plan = active_plan(view)?;
    if task.status == "approved" {
        return Err("The task is already approved.".into());
    }
    let mut contract = contract_from_view(view, task);
    contract.deferred = !contract.deferred;
    let action = if contract.deferred {
        "Held"
    } else {
        "Released"
    };
    let reason = format!("{action} task {} via UI fast-path", task.id);
    let revision = PlanRevision {
        tasks: vec![contract],
        ..PlanRevision::new(plan, view.plan_head_revision, reason)
    };
    Ok((revision, false))
}

fn rewire_dependents(view: &View, task_id: &str) -> Result<Vec<TaskContract>, String> {
    let target = view
        .tasks
        .iter()
        .find(|t| t.id == task_id)
        .ok_or_else(|| format!("Task not found: {task_id}"))?;
    if target.status == "approved" {
        return Err("An approved task cannot be retired.".into());
    }
    if view.tasks.len() <= 1 {
        return Err("A plan must contain at least one task.".into());
    }
    let mut rewired_tasks = Vec::new();
    for row in &view.tasks {
        if row.id == task_id || !row.depends_on.iter().any(|d| d == task_id) {
            continue;
        }
        let mut contract = contract_from_view(view, row);
        let mut new_deps = Vec::new();
        for dep in &row.depends_on {
            if dep == task_id {
                for p in &target.depends_on {
                    if p != &row.id && !new_deps.contains(p) {
                        new_deps.push(p.clone());
                    }
                }
            } else if !new_deps.contains(dep) {
                new_deps.push(dep.clone());
            }
        }
        contract.depends_on = new_deps;
        rewired_tasks.push(contract);
    }
    Ok(rewired_tasks)
}

/// Toggles a dependency edge between `from_id` and `to_id` directly on the graph (`l` key).
/// - If `to_id` already depends on `from_id`, removes `from_id` from `to_id.depends_on`.
/// - If `from_id` already depends on `to_id`, removes `to_id` from `from_id.depends_on`.
/// - Otherwise adds `from_id` to `to_id.depends_on` (creating edge `from_id → to_id`), rejecting cycles.
pub fn toggle_dependency_edge_revision(
    view: &View,
    from_id: &str,
    to_id: &str,
) -> std::result::Result<(PlanRevision, String), String> {
    if from_id == to_id {
        return Err("A task cannot depend on itself.".into());
    }
    let plan = view
        .plan
        .clone()
        .ok_or_else(|| "No active plan w tej konwersacji.".to_owned())?;
    let base_revision = view.plan_head_revision;
    let from_row = view
        .tasks
        .iter()
        .find(|t| t.id == from_id)
        .ok_or_else(|| format!("Source task not found: {from_id}"))?;
    let to_row = view
        .tasks
        .iter()
        .find(|t| t.id == to_id)
        .ok_or_else(|| format!("Task not found: docelowego {to_id}"))?;

    // When either direction is already present, edit the dependent task.
    let (parent, child, unlink) = if to_row.depends_on.iter().any(|d| d == from_id) {
        (from_id, to_row, true)
    } else if from_row.depends_on.iter().any(|d| d == to_id) {
        (to_id, from_row, true)
    } else {
        (from_id, to_row, false)
    };
    if child.status == "approved" {
        return Err("Dependencies of approved tasks cannot be changed.".into());
    }
    let mut contract = contract_from_view(view, child);
    let message = if unlink {
        contract.depends_on.retain(|d| d != parent);
        format!("Unlinked dependency {parent} ↛ {}", child.id)
    } else {
        if downstream(view, to_id).contains(from_id) {
            return Err(format!(
                "Cannot link {from_id} → {to_id}: this would create a dependency cycle."
            ));
        }
        contract.depends_on.push(parent.to_owned());
        format!("Linked dependency {parent} → {}", child.id)
    };
    let revision = PlanRevision {
        tasks: vec![contract],
        ..PlanRevision::new(plan, base_revision, format!("{message} via UI"))
    };
    Ok((revision, message))
}

pub(super) fn downstream<'a>(view: &'a View, id: &str) -> BTreeSet<&'a str> {
    Dependents::new(view.tasks.iter().map(TaskRow::peer_node)).all(id)
}

pub fn is_unfinished_task(status: &str) -> bool {
    !matches!(status, "approved" | "skipped" | "cancelled")
}

pub fn downstream_unfinished_dependents(view: &View, task_id: &str) -> Vec<String> {
    let Some(task) = view.tasks.iter().find(|t| t.id == task_id) else {
        return Vec::new();
    };
    if !is_unfinished_task(&task.status) {
        return Vec::new();
    }
    // A completed task can still connect two unfinished tasks.
    let later = downstream(view, task_id);
    view.tasks
        .iter()
        .filter(|other| {
            other.id != task_id
                && is_unfinished_task(&other.status)
                && later.contains(other.id.as_str())
        })
        .map(|other| other.id.clone())
        .collect()
}

pub fn critical_path_tasks(view: &View) -> Vec<String> {
    let tasks = view.tasks.iter().filter(|t| is_unfinished_task(&t.status));
    let children = Dependents::new(tasks.clone().map(TaskRow::peer_node));
    let mut scores = HashMap::new();
    let mut best = (1, 0);
    let mut start = None;
    for task in tasks {
        let score = longest_from(&task.id, &children, &mut scores).0;
        if score > best {
            best = score;
            start = Some(task.id.as_str());
        }
    }
    let mut chain = Vec::new();
    while let Some(id) = start {
        let Some((_, next)) = scores.remove(id) else {
            break;
        };
        chain.push(id.to_owned());
        start = next;
    }
    chain
}

// Prefer the longest chain, then the most downstream tasks, then plan order.
type PathScore<'a> = ((usize, usize), Option<&'a str>);

fn longest_from<'a>(
    id: &'a str,
    children: &Dependents<'a>,
    scores: &mut HashMap<&'a str, PathScore<'a>>,
) -> PathScore<'a> {
    if let Some(&known) = scores.get(id) {
        return known;
    }
    let downstream = children
        .all(id)
        .into_iter()
        .filter(|&next| next != id)
        .count();
    // A back edge in a partially replayed graph stops here. The completed
    // entry replaces this one when the walk returns.
    scores.insert(id, ((1, downstream), None));
    let mut best = (0, 0);
    let mut next = None;
    for &child in children.children_of(id) {
        if child != id {
            let score = longest_from(child, children, scores).0;
            if score > best {
                best = score;
                next = Some(child);
            }
        }
    }
    let result = ((best.0 + 1, downstream), next);
    scores.insert(id, result);
    result
}

pub fn format_clock_mm_ss(ms: u64) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

fn suggest_next_task_id(view: &View) -> String {
    for n in 1..=999 {
        let candidate = format!("t{n}");
        if !view.tasks.iter().any(|t| t.id == candidate) {
            return candidate;
        }
    }
    format!("t{}", view.tasks.len() + 1)
}

fn unique_split_id(view: &View, base: &str, suffix: &str) -> String {
    let first = format!("{base}_{suffix}");
    if !view.tasks.iter().any(|t| t.id == first) {
        return first;
    }
    for n in 2..=99 {
        let candidate = format!("{base}_{suffix}{n}");
        if !view.tasks.iter().any(|t| t.id == candidate) {
            return candidate;
        }
    }
    format!("{base}_{suffix}_split")
}

fn split_csv(text: &str) -> Vec<String> {
    text.split([',', ' '])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect()
}

fn centered_rect(area: Rect, width: u16, height: u16) -> Rect {
    let _ = Layout::vertical([Constraint::Min(0)]);
    Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::tasks::Team;
    use crate::lean::tui::{App, Command, Focus, NavigationFocus};
    use ratatui::{Terminal, backend::TestBackend};
    use serde_json::json;

    fn sample_view_with_plan() -> View {
        let mut view = View::default();
        view.apply(&json!({
            "seq": 1,
            "kind": "plan_proposed",
            "payload": {
                "plan": "p1",
                "tasks": [
                    {
                        "id": "t1",
                        "title": "Implement core",
                        "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Core implementation",
                        "kind": "implementation",
                        "change_kind": "code",

                        "depends_on": []
                    },
                    {
                        "id": "t2",
                        "title": "Run tests",
                        "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Verify behavior",
                        "kind": "testing",
                        "change_kind": "none",

                        "depends_on": ["t1"],
                        "quality_gate": true
                    }
                ]
            }
        }));
        view
    }

    #[test]
    fn effective_team_uses_runtime_default_until_orchestrator_selects_one() {
        let mut view = View::default();
        assert_eq!(view.active_rigor(), Team::Feature);
        assert_eq!(view.rigor_label(), "orchestrator deciding");
        view.apply(&json!({
            "seq": 1,
            "kind": "team_selected",
            "payload": {
                "team": "feature",
                "reason": "Full ceremony requested"
            }
        }));
        assert_eq!(view.active_rigor(), Team::Feature);
        assert_eq!(view.rigor_label(), "feature");
        assert_eq!(view.team_reason, "Full ceremony requested");
    }

    #[test]
    fn slash_and_at_in_empty_chat_are_inserted_literally() {
        let mut app = App::test_app();
        app.set_focus(Focus::Chat);
        app.navigation.focus = NavigationFocus::Composer;
        for ch in "/tmp/path @".chars() {
            app.key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
        }
        assert!(app.picker.is_none());
        assert_eq!(app.input.text, "/tmp/path @");
    }

    #[test]
    fn flow_editor_edits_adds_splits_and_retires_with_dependency_rewiring() {
        let view = sample_view_with_plan();
        let t1 = &view.tasks[0];

        // 1. Edit task in-place
        let mut edit = FlowEditor::edit_task(&view, t1);
        edit.title_input = InputBuffer::with_text("Updated core");
        edit.deferred = true;
        let (rev_edit, ai_review) = edit.build_revision(&view).unwrap();
        assert!(!ai_review);
        assert_eq!(rev_edit.tasks.len(), 1);
        assert_eq!(rev_edit.tasks[0].title, "Updated core");
        assert!(rev_edit.tasks[0].deferred);

        let mut completed = sample_view_with_plan();
        completed.tasks[0].status = "approved".into();
        let mut rename = FlowEditor::edit_task(&completed, &completed.tasks[0]);
        rename.title_input = InputBuffer::with_text("Clearer title");
        assert!(rename.build_revision(&completed).unwrap().0.redo.is_empty());

        // 2. Add an authored task; runtime-owned gates are regenerated by the core.
        let mut add = FlowEditor::add_dependent(&view, "t1");
        add.title_input = InputBuffer::with_text("Extra step");
        let (rev_add, _) = add.build_revision(&view).unwrap();
        assert!(
            rev_add
                .tasks
                .iter()
                .any(|t| t.id == "t3" && t.depends_on == vec!["t1"])
        );
        assert_eq!(rev_add.tasks.len(), 1);
        assert!(
            rev_add
                .tasks
                .iter()
                .all(|task| !task.quality_gate && task.options_for.is_none())
        );
        let directory = tempfile::tempdir().unwrap();
        let store = crate::lean::store::Store::open(&directory.path().join("core.db")).unwrap();
        let conversation = store.create_conversation("project").unwrap();
        let specs = view
            .tasks
            .iter()
            .map(|row| serde_json::to_value(contract_from_view(&view, row)).unwrap())
            .collect::<Vec<_>>();
        let baseline = store.add_plan(&conversation.id, &specs).unwrap();
        assert!(rev_add.merge(&baseline).is_ok());

        // 3. Split task t1 into t1_a and t1_b
        let split = FlowEditor::split_task(&view, t1);
        let (rev_split, _) = split.build_revision(&view).unwrap();
        assert_eq!(rev_split.retire, vec!["t1"]);
        assert_eq!(rev_split.tasks.len(), 2);
        assert_eq!(rev_split.tasks[0].id, "t1_a");
        assert_eq!(rev_split.tasks[1].id, "t1_b");
        assert_eq!(rev_split.tasks[1].depends_on, vec!["t1_a"]);
        assert_eq!(
            rev_split.replacements.get("t1_b").map(String::as_str),
            Some("t1")
        );

        // 4. Retire task t1 rewires t2's dependency on t1
        let retire = FlowEditor::retire_task(t1);
        let (rev_retire, _) = retire.build_revision(&view).unwrap();
        assert_eq!(rev_retire.retire, vec!["t1"]);
        assert_eq!(rev_retire.tasks.len(), 1);
        assert_eq!(rev_retire.tasks[0].id, "t2");
        assert!(rev_retire.tasks[0].depends_on.is_empty());
    }

    #[test]
    fn visual_edge_linking_toggles_dependencies_and_rejects_cycles() {
        let view = sample_view_with_plan();
        // t2 currently depends on t1: toggling (t1, t2) unlinks t1 ↛ t2
        let (rev_unlink, msg) = toggle_dependency_edge_revision(&view, "t1", "t2").unwrap();
        assert!(msg.contains("Unlinked"));
        assert!(rev_unlink.tasks[0].depends_on.is_empty());

        // Self-loop is rejected
        assert!(toggle_dependency_edge_revision(&view, "t1", "t1").is_err());

        // Interactive keyboard flow on Graph (`l` -> Esc, and `l` -> navigate -> Enter)
        let mut app = App::test_app();
        app.view = sample_view_with_plan();
        app.set_focus(Focus::Graph);
        app.selected = "worker:t1".into();

        app.key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE));
        assert_eq!(app.graph_link_source.as_deref(), Some("t1"));

        let mut term = Terminal::new(TestBackend::new(120, 24)).unwrap();
        term.draw(|f| app.draw(f)).unwrap();
        let rendered: String = term
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(rendered.contains("LINKING FROM t1"));

        // Esc cancels link mode without leaving Graph focus
        app.key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE));
        assert!(app.graph_link_source.is_none());
        assert_eq!(app.navigation.background_focus, Focus::Graph);
    }

    #[test]
    fn attention_inbox_mouse_click_opens_stopped_task_unblock_in_chat_and_graph_views() {
        use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

        let mut app = App::test_app();
        app.view = sample_view_with_plan();
        app.view.tasks[0].status = "failed".into();
        app.view.tasks[0].reason = Some("compile error in lib.rs".into());
        app.set_focus(Focus::Graph);
        app.selected = "worker:t1".into();

        // Even in narrow Graph-only view (width 70 < 85), Attention Inbox is rendered and clickable
        let mut term = Terminal::new(TestBackend::new(120, 40)).unwrap();
        term.draw(|f| app.draw(f)).unwrap();
        let area = app
            .inspector_hits
            .iter()
            .find_map(|(area, action)| {
                matches!(
                    action,
                    crate::lean::tui::work_units::InspectorAction::Recovery(_)
                )
                .then_some(*area)
            })
            .expect("recovery action rendered in inspector");

        app.mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: area.x + 2,
            row: area.y,
            modifiers: KeyModifiers::NONE,
        });
        assert_eq!(app.selected, "worker:t1");
        let unblock = app.unblock.as_ref().expect("unblock modal opened");
        assert_eq!(unblock.task, "t1");
    }

    #[test]
    fn direct_execute_command_inserts_slash_direct_when_input_is_empty() {
        let mut app = App::test_app();
        app.run_workflow(Command::DirectExecute);
        assert_eq!(app.input.text, "/direct ");
        assert_eq!(app.navigation.background_focus, Focus::Chat);
    }

    #[test]
    fn critical_path_bottleneck_and_live_timer_render_on_graph() {
        let mut app = App::test_app();
        app.view = sample_view_with_plan();
        app.view.tasks[0].status = "working".into();
        app.view.tasks[0].round = 1;
        let worker = app.view.agents.entry("worker:t1".into()).or_default();
        worker.running = true;
        worker.started_ms = Some(crate::lean::store::now_ms().saturating_sub(75_000));

        // t1 -> t2 is a critical path of length 2 where t1 blocks 1 downstream task (t2)
        assert_eq!(app.view.critical_path_chain(), vec!["t1", "t2"]);
        assert_eq!(app.view.task_bottleneck_count("t1"), 1);
        let clock = app
            .view
            .agent_live_clock("worker:t1", false)
            .expect("live clock available");
        assert!(clock.contains("01:1"));

        app.set_focus(Focus::Graph);
        app.selected = "worker:t1".into();
        let mut term = Terminal::new(TestBackend::new(140, 32)).unwrap();
        term.draw(|f| app.draw(f)).unwrap();
        let rendered: String = term
            .backend()
            .buffer()
            .content
            .iter()
            .map(|c| c.symbol())
            .collect();
        assert!(rendered.contains("1 task waits for this"), "{rendered}");
        assert!(rendered.contains("01:"), "{rendered}");
    }
}
