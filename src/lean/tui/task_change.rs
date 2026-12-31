//! The window in which the user says in words how the plan should change. It
//! shows the task the change is for, so that the user sees that it is the
//! right one. The planner works out everything else.

use super::app::jump_guard::move_hint;
use super::editor::InputBuffer;
use super::layout::centered_rect;
use super::plan_edits::is_locked;
use super::taskinfo::worker_status;
use super::theme::Theme;
use super::view::{TaskRow, View, clean, clean_line, fit_hint, wrap};
use super::visual_text_lines;
use crate::lean::TaskChange;
use crate::lean::tasks::status;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

const SEND: &str = "Enter send";
const RETIRE_NOW: &str = "Enter retire it now";
const CLOSE: &str = "Esc close";
/// Columns of the window where the terminal has them.
const WIDTH: u16 = 88;
/// Rows of the text field: what it starts with, and what it grows to.
const FIELD: (usize, usize) = (3, 8);
/// Columns of the names before the facts of a task.
const NAMES: usize = 11;

/// What an open editor changes, as its target says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ChangeTarget {
    pub(super) change: TaskChange,
    pub(super) plan: String,
    /// `None` asks for a new task that follows no other.
    pub(super) task: Option<String>,
}

/// What the window tells the application about the last frame.
#[derive(Default)]
pub(super) struct Drawn {
    pub(super) field_width: usize,
    pub(super) cursor: Option<(u16, u16)>,
    /// The words that send the change and that close the window.
    pub(super) actions: Option<(Rect, Rect)>,
}

impl ChangeTarget {
    pub(super) fn parse(target: &str) -> Option<Self> {
        let mut parts = target.strip_prefix("change:")?.splitn(3, ':');
        let change = match parts.next()? {
            "edit" => TaskChange::Edit,
            "add" => TaskChange::Add,
            "split" => TaskChange::Split,
            "retire" => TaskChange::Retire,
            _ => return None,
        };
        let plan = parts.next()?.to_owned();
        let task = parts.next().filter(|task| !task.is_empty());
        Some(Self {
            change,
            plan,
            task: task.map(str::to_owned),
        })
    }

    pub(super) fn target(&self) -> String {
        let change = match self.change {
            TaskChange::Edit => "edit",
            TaskChange::Add => "add",
            TaskChange::Split => "split",
            TaskChange::Retire => "retire",
        };
        let task = self.task.as_deref().unwrap_or_default();
        format!("change:{change}:{}:{task}", self.plan)
    }

    pub(super) fn title(&self) -> String {
        match (self.change, self.task.as_deref()) {
            (TaskChange::Edit, Some(task)) => format!("Edit task {task}"),
            (TaskChange::Add, Some(task)) => format!("Add a task after {task}"),
            (TaskChange::Split, Some(task)) => format!("Split task {task}"),
            (TaskChange::Retire, Some(task)) => format!("Retire task {task}"),
            _ => "Add a task to the plan".into(),
        }
    }

    fn question(&self) -> &'static str {
        match self.change {
            TaskChange::Edit => "What should change in this task?",
            TaskChange::Add => "What should the new task do?",
            TaskChange::Split => "How should this task be split?",
            TaskChange::Retire => "What should happen to the work that needs it? (optional)",
        }
    }

    fn example(&self) -> &'static str {
        match self.change {
            TaskChange::Edit => "for example: also cover the empty file, leave the rest",
            TaskChange::Add => "for example: describe the new option in the docs",
            TaskChange::Split => "for example: first the reader, then the writer, tests last",
            TaskChange::Retire => "for example: the next task reads the old format instead",
        }
    }
}

pub(super) struct Window<'a> {
    pub(super) target: &'a ChangeTarget,
    pub(super) view: &'a View,
    pub(super) input: &'a InputBuffer,
    /// What went wrong with the last try.
    pub(super) problem: Option<&'a str>,
    pub(super) held: bool,
    pub(super) theme: &'a Theme,
}

impl Window<'_> {
    pub(super) fn draw(&self, frame: &mut Frame, area: Rect) -> Drawn {
        let theme = self.theme;
        let framed = area.height >= 9 && area.width >= 24;
        let around = if framed { (4, 2) } else { (0, 0) };
        let width = area.width.min(WIDTH);
        let columns = usize::from(width.saturating_sub(around.0)).max(1);
        // The bar before the text, and a column for the cursor behind it.
        let field_width = columns.saturating_sub(3).max(1);
        let rows = self.rows(columns, field_width, area.height - around.1);
        let height = rows.height() + around.1;
        let place = centered_rect(area, width, height);
        let block = if framed {
            let title = theme.fit(&format!(" {} ", self.target.title()), columns);
            Block::bordered()
                .border_set(theme.borders())
                .border_style(theme.frame())
                .title(Span::styled(title, theme.title()))
        } else {
            Block::new()
        };
        let inner = block.inner(place);
        frame.render_widget(Clear, place);
        frame.render_widget(block.style(theme.overlay()), place);
        let inner = inner.inner(ratatui::layout::Margin::new(u16::from(framed), 0));
        self.paint(frame, inner, rows, field_width)
    }

    /// Shares `height` rows out: the field and the name of the task always
    /// show, the rest as far as there is room.
    fn rows(&self, columns: usize, field_width: usize, height: u16) -> Rows {
        let task = self.target.task.as_deref();
        let task = task.and_then(|id| self.view.task_by_id(id));
        let text = visual_text_lines(&self.input.text, field_width);
        // The question and the keys take a row each.
        let mut left = usize::from(height).saturating_sub(2);
        let mut take = |wanted: usize| {
            let taken = wanted.min(left);
            left -= taken;
            taken
        };
        let mut field = take(1);
        let mut head = self.head(task, columns);
        let named = take(1);
        field += take(FIELD.0 - 1);
        head.truncate(named + take(head.len() - 1));
        let mut notes = self.notes(task, columns);
        notes.truncate(take(notes.len()));
        let mut gaps = take(1);
        let mut facts = task.map_or_else(Vec::new, |task| self.facts(task, columns));
        facts.truncate(take(facts.len()));
        field += take(text.len().clamp(FIELD.0, FIELD.1) - FIELD.0);
        gaps += take(1);
        head.append(&mut facts);
        Rows {
            head,
            gaps,
            text,
            field,
            notes,
        }
    }

    fn head(&self, task: Option<&TaskRow>, columns: usize) -> Vec<Line<'static>> {
        let theme = self.theme;
        let bold = theme.text().add_modifier(Modifier::BOLD);
        let Some(task) = task else {
            let tasks = self.view.tasks.len();
            let finished = self.view.tasks.iter().filter(|task| is_locked(task));
            let facts = format!("{tasks} tasks, {} finished", finished.count());
            return vec![
                Line::styled("The whole plan", bold),
                Line::styled(facts, theme.dim()),
            ];
        };
        let name = format!("{}  {}", task.id, clean_line(&task.title));
        let meta = self.view.task_meta.get(&task.id);
        let delivers = if task.change_kind.has_delivery() {
            "file changes"
        } else {
            "report"
        };
        let mut about = vec![task.kind.replace('_', " "), delivers.into()];
        about.retain(|word: &String| !word.is_empty());
        if meta.is_some_and(|meta| meta.deferred) {
            about.push("held".into());
        }
        let state = format!(
            "{} {}",
            theme.status_glyph(&task.status),
            worker_status(task)
        );
        let about = theme.chrome(&format!(" · {}", about.join(" · ")));
        let about = theme.fit(&about, columns.saturating_sub(state.width()));
        vec![
            Line::styled(theme.fit(&theme.clean(&name), columns), bold),
            Line::from(vec![
                Span::styled(theme.chrome(&state), theme.status(&task.status)),
                Span::styled(about, theme.dim()),
            ]),
        ]
    }

    /// The facts that tell this task from the others, the plainest first.
    fn facts(&self, task: &TaskRow, columns: usize) -> Vec<Line<'static>> {
        let view = self.view;
        let after = view.tasks.iter();
        let after = after.filter(|other| other.depends_on.contains(&task.id));
        let after: Vec<_> = after.map(|other| other.id.as_str()).collect();
        let list = |ids: String| if ids.is_empty() { "none".into() } else { ids };
        let mut facts = vec![
            ("Goal", clean(&task.goal), 3),
            ("Waits for", list(task.depends_on.join(", ")), 1),
            ("Needed by", list(after.join(", ")), 1),
        ];
        let asked = format!("plan:{}:task:{}", self.target.plan, task.id);
        for comment in view.comments_on(&asked) {
            if comment.status == "open" {
                let state = view.comment_state(comment.id);
                let text = format!("#{} ({state}) {}", comment.id, clean_line(&comment.text));
                facts.push(("Asked for", text, 1));
            }
        }
        if let Some(meta) = view.task_meta.get(&task.id) {
            let criteria = meta.acceptance_criteria.iter();
            let criteria = criteria.map(|entry| (entry, clean_line(&entry.text)));
            facts.extend(criteria.map(|(entry, text)| {
                let text = format!("{}: {text}", entry.id);
                ("Done when", text, 1)
            }));
        }
        let mut lines = Vec::new();
        let mut last = "";
        facts.retain(|(_, text, _)| !text.is_empty());
        for (name, text, rows) in facts.into_iter().take(9) {
            let shown = if name == last { "" } else { name };
            lines.extend(self.fact(shown, &text, rows, columns));
            last = name;
        }
        lines
    }

    fn fact(&self, name: &str, text: &str, rows: usize, columns: usize) -> Vec<Line<'static>> {
        let theme = self.theme;
        let named = if columns >= 40 { NAMES } else { 0 };
        let text = theme.clean(text);
        let text = if named == 0 && !name.is_empty() {
            format!("{name}: {text}")
        } else {
            text
        };
        let room = columns - named;
        let wrapped = wrap(&text, room);
        let cut = wrapped.len() > rows;
        let mut lines = Vec::new();
        for (row, line) in wrapped.iter().take(rows).enumerate() {
            let name = if row == 0 && named > 0 { name } else { "" };
            let line = if cut && row + 1 == rows {
                theme.fit(&format!("{line} {}", theme.glyphs().ellipsis), room)
            } else {
                line.clone()
            };
            lines.push(Line::from(vec![
                Span::styled(format!("{name:<named$}"), theme.dim()),
                Span::styled(line, theme.text()),
            ]));
        }
        lines
    }

    fn notes(&self, task: Option<&TaskRow>, columns: usize) -> Vec<Line<'static>> {
        let theme = self.theme;
        if let Some(problem) = self.problem {
            let lines = wrap(&theme.chrome(problem), columns).into_iter().take(4);
            return lines
                .map(|line| Line::styled(line, theme.warning()))
                .collect();
        }
        let mut notes = Vec::new();
        if self.retires_now() {
            notes.push("With no text the task leaves the plan at once, and what needed it gets what it needed. With text the planner does it.".to_owned());
        } else {
            notes.push("The planner works this into the plan.".into());
            let drafts = self.view.draft_plan_comments().len();
            match drafts {
                0 => {}
                1 => notes.push("Your comment that waits on the plan goes with it.".into()),
                _ => notes.push(format!(
                    "Your {drafts} comments that wait on the plan go with it."
                )),
            }
        }
        let in_work =
            |task: &TaskRow| matches!(task.status.as_str(), status::WORKING | status::REVIEWING);
        if task.is_some_and(in_work) {
            notes.extend(match self.target.change {
                TaskChange::Add => None,
                TaskChange::Retire => Some("The task is in work: its agent stops then.".into()),
                _ => Some(
                    "The task is in work: it starts again once the change takes effect.".into(),
                ),
            });
        }
        wrap(&notes.join(" "), columns)
            .into_iter()
            .map(|line| Line::styled(line, theme.dim()))
            .collect()
    }

    fn retires_now(&self) -> bool {
        self.target.change == TaskChange::Retire && self.input.text.trim().is_empty()
    }

    fn paint(&self, frame: &mut Frame, area: Rect, rows: Rows, field_width: usize) -> Drawn {
        let theme = self.theme;
        let mut y = area.y;
        let mut place = |height: usize| {
            let place = Rect::new(area.x, y, area.width, height as u16).intersection(area);
            y += height as u16;
            place
        };
        frame.render_widget(Paragraph::new(rows.head.clone()), place(rows.head.len()));
        place(rows.gaps.min(1));
        let columns = usize::from(area.width);
        let question = theme.fit(self.target.question(), columns);
        let question = Line::styled(question, theme.accent().add_modifier(Modifier::BOLD));
        frame.render_widget(Paragraph::new(question), place(1));
        let (column, row) = self.input.visual_cursor(field_width);
        let field = place(rows.field);
        let first = (row + 1).saturating_sub(rows.field);
        let bar = theme.glyphs().bar;
        let empty = self.input.text.is_empty();
        let lines: Vec<_> = (0..rows.field)
            .map(|line| {
                let text = match rows.text.get(first + line) {
                    _ if empty && line == 0 => {
                        let example = theme.fit(self.target.example(), field_width);
                        Span::styled(example, theme.dim())
                    }
                    Some(text) => Span::styled(text.clone(), theme.text()),
                    None => Span::raw(""),
                };
                Line::from(vec![Span::styled(format!("{bar} "), theme.accent()), text])
            })
            .collect();
        frame.render_widget(Paragraph::new(lines), field);
        let cursor = (
            field.x + 2 + column,
            field.y + row.saturating_sub(first) as u16,
        );
        frame.render_widget(Paragraph::new(rows.notes.clone()), place(rows.notes.len()));
        place(rows.gaps.saturating_sub(1));
        let keys = place(1);
        Drawn {
            field_width,
            cursor: area.contains(cursor.into()).then_some(cursor),
            actions: self.paint_keys(frame, keys),
        }
    }

    /// The keys, which the pointer can press, too.
    fn paint_keys(&self, frame: &mut Frame, area: Rect) -> Option<(Rect, Rect)> {
        let theme = self.theme;
        let columns = usize::from(area.width);
        if self.held {
            let hint = move_hint(theme, columns, true);
            frame.render_widget(Paragraph::new(hint).style(theme.accent()), area);
            return None;
        }
        let send = if self.retires_now() { RETIRE_NOW } else { SEND };
        let hint = fit_hint(&[send, "Alt+Enter new line", CLOSE], columns, true);
        let on_screen = |words: &str| {
            let start = hint[..hint.find(words)?].width();
            let place = Rect::new(area.x + start as u16, area.y, words.width() as u16, 1);
            Some(place.intersection(area))
        };
        let places = on_screen(send).zip(on_screen(CLOSE));
        let hint = theme.chrome(&hint);
        frame.render_widget(Paragraph::new(hint).style(theme.dim()), area);
        places
    }
}

/// What each part of the window shows.
struct Rows {
    head: Vec<Line<'static>>,
    /// Empty rows: before the question first, then before the keys.
    gaps: usize,
    text: Vec<String>,
    field: usize,
    notes: Vec<Line<'static>>,
}

impl Rows {
    fn height(&self) -> u16 {
        // The question and the keys are the two more.
        (self.head.len() + self.gaps + self.field + self.notes.len() + 2) as u16
    }
}

#[cfg(test)]
mod tests;
