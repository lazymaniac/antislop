//! The window in which the user says in words how the plan should change. It
//! shows the task the change is for, so that the user sees that it is the
//! right one. The planner works out everything else.

use super::editor::InputBuffer;
use super::layout::centered_rect;
use super::plan_edits::is_locked;
use super::taskinfo::worker_status;
use super::theme::{Theme, fit_lines};
use super::view::{TaskRow, View, clean, clean_line, wrap};
use super::visual_text_lines;
use crate::lean::TaskChange;
use crate::lean::tasks::status;
use ratatui::Frame;
use ratatui::layout::{Margin, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

/// Columns of the window where the terminal has them.
const WIDTH: u16 = 88;
/// Rows of the text field: what it starts with, and what it grows to.
const FIELD: (usize, usize) = (3, 8);
/// Rows besides the text field that always show: task, question and keys.
const FIXED: usize = 3;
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

/// What a row of the window is for. Where there is little room, the rows of
/// the last kinds go first; the first two always show.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Fixed,
    Field,
    State,
    Note,
    Fact,
    Gap,
}

type Rows = Vec<(Kind, Line<'static>)>;

/// What the window tells the application about the last frame.
pub(super) struct Drawn {
    pub(super) field_width: usize,
    pub(super) cursor: (u16, u16),
    /// The row that is left for the keys.
    pub(super) keys: Rect,
}

pub(super) struct Window<'a> {
    pub(super) target: &'a ChangeTarget,
    pub(super) view: &'a View,
    pub(super) input: &'a InputBuffer,
    /// What went wrong with the last try.
    pub(super) problem: Option<&'a str>,
    pub(super) theme: &'a Theme,
}

impl Window<'_> {
    pub(super) fn draw(&self, frame: &mut Frame, area: Rect) -> Drawn {
        let framed = area.height >= 9 && area.width >= 24;
        // The border, and beside the text an empty column.
        let around = if framed {
            Margin::new(2, 1)
        } else {
            Margin::default()
        };
        let width = area.width.min(WIDTH);
        let columns = usize::from(width - 2 * around.horizontal);
        let room = usize::from(area.height - 2 * around.vertical);
        // The bar before the text, and a column for the cursor behind it.
        let field_width = columns - 3;
        let (field, (column, row)) = self.field(field_width, room - FIXED);
        let rows = self.rows(field, columns, room);

        let height = rows.len() as u16 + 2 * around.vertical;
        let place = centered_rect(area, width, height);
        let inner = place.inner(around);
        frame.render_widget(Clear, place);
        frame.render_widget(self.block(framed, columns), place);
        let start = rows.iter().position(|(kind, _)| *kind == Kind::Field);
        let start = inner.y + start.unwrap_or_default() as u16;
        let lines: Vec<_> = rows.into_iter().map(|(_, line)| line).collect();
        frame.render_widget(Paragraph::new(lines), inner);
        Drawn {
            field_width,
            cursor: (inner.x + column, start + row),
            keys: Rect::new(inner.x, inner.bottom() - 1, inner.width, 1),
        }
    }

    /// What Enter does now.
    pub(super) fn send_label(&self) -> &'static str {
        if self.retires_now() {
            "Enter retire it now"
        } else {
            "Enter send"
        }
    }

    fn retires_now(&self) -> bool {
        self.target.change == TaskChange::Retire && self.input.text.trim().is_empty()
    }

    fn block(&self, framed: bool, columns: usize) -> Block<'static> {
        let theme = self.theme;
        let block = Block::new().style(theme.overlay());
        if !framed {
            return block;
        }
        let title = theme.fit(&format!(" {} ", self.target.title()), columns);
        block
            .borders(ratatui::widgets::Borders::ALL)
            .border_set(theme.borders())
            .border_style(theme.frame())
            .title(Span::styled(title, theme.title()))
    }

    fn rows(&self, field: Vec<Line<'static>>, columns: usize, room: usize) -> Rows {
        let task = self.target.task.as_deref();
        let task = task.and_then(|id| self.view.task_by_id(id));
        let mut rows = match task {
            Some(task) => self.about_task(task, columns),
            None => self.about_plan(),
        };
        let question = self.theme.fit(self.target.question(), columns);
        let bold = self.theme.accent().add_modifier(Modifier::BOLD);
        rows.push((Kind::Gap, Line::default()));
        rows.push((Kind::Fixed, Line::styled(question, bold)));
        rows.extend(field.into_iter().map(|line| (Kind::Field, line)));
        rows.extend(self.notes(task, columns));
        rows.push((Kind::Gap, Line::default()));
        rows.push((Kind::Fixed, Line::default()));
        while rows.len() > room {
            let kinds = rows.iter().enumerate();
            let last = kinds.max_by_key(|(_, (kind, _))| *kind);
            let last = last.map_or(0, |(row, _)| row);
            rows.remove(last);
        }
        rows
    }

    fn about_plan(&self) -> Rows {
        let tasks = &self.view.tasks;
        let finished = tasks.iter().filter(|task| is_locked(task)).count();
        let state = format!("{} tasks, {finished} finished", tasks.len());
        vec![
            (Kind::Fixed, Line::styled("The whole plan", self.bold())),
            (Kind::State, Line::styled(state, self.theme.dim())),
        ]
    }

    fn about_task(&self, task: &TaskRow, columns: usize) -> Rows {
        let theme = self.theme;
        let name = format!("{}  {}", task.id, clean_line(&task.title));
        let name = theme.fit(&theme.clean(&name), columns);
        let mut rows = vec![
            (Kind::Fixed, Line::styled(name, self.bold())),
            (Kind::State, self.state(task, columns)),
        ];
        for (name, text, max) in self.facts(task) {
            rows.extend(self.fact(name, &text, max, columns));
        }
        rows
    }

    fn state(&self, task: &TaskRow, columns: usize) -> Line<'static> {
        let theme = self.theme;
        let glyph = theme.status_glyph(&task.status);
        let state = theme.chrome(&format!("{glyph} {}", worker_status(task)));
        let meta = self.view.task_meta.get(&task.id);
        let held = meta.is_some_and(|meta| meta.deferred);
        let kind = task.kind.replace('_', " ");
        let about = [
            kind.as_str(),
            task.delivers(),
            if held { "held" } else { "" },
        ];
        let about = about.into_iter().filter(|word| !word.is_empty());
        let about: String = about.map(|word| format!(" · {word}")).collect();
        let about = theme.fit(&theme.chrome(&about), columns.saturating_sub(state.width()));
        Line::from(vec![
            Span::styled(state, theme.status(&task.status)),
            Span::styled(about, theme.dim()),
        ])
    }

    /// The name, the text and the most rows of what tells this task from the
    /// others, the plainest first.
    fn facts(&self, task: &TaskRow) -> Vec<(&'static str, String, usize)> {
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
        let asked = view.comments_on(&asked).into_iter();
        facts.extend(
            asked
                .filter(|comment| comment.status == "open")
                .map(|comment| {
                    let state = view.comment_state(comment.id);
                    let text = format!("#{} ({state}) {}", comment.id, clean_line(&comment.text));
                    ("Asked for", text, 1)
                }),
        );
        let meta = view.task_meta.get(&task.id);
        let criteria = meta.into_iter().flat_map(|meta| &meta.acceptance_criteria);
        facts.extend(criteria.map(|entry| {
            let text = format!("{}: {}", entry.id, clean_line(&entry.text));
            ("Done when", text, 1)
        }));
        facts.retain(|(_, text, _)| !text.is_empty());
        facts
    }

    /// The name stands in a column of its own, or before the text where the
    /// window is narrow.
    fn fact(&self, name: &str, text: &str, max: usize, columns: usize) -> Rows {
        let theme = self.theme;
        let (indent, text) = if columns >= 40 {
            (NAMES, theme.clean(text))
        } else {
            (0, theme.clean(&format!("{name}: {text}")))
        };
        let names = std::iter::once(name).chain(std::iter::repeat(""));
        let lines = fit_lines(&text, columns - indent, max);
        let rows = names.zip(lines).map(|(name, line)| {
            let name = if indent > 0 { name } else { "" };
            Line::from(vec![
                Span::styled(format!("{name:<indent$}"), theme.dim()),
                Span::styled(theme.chrome(&line), theme.text()),
            ])
        });
        rows.map(|row| (Kind::Fact, row)).collect()
    }

    /// At most `room` rows of the text field, and the place of the cursor in
    /// them.
    fn field(&self, width: usize, room: usize) -> (Vec<Line<'static>>, (u16, u16)) {
        let theme = self.theme;
        let text = visual_text_lines(&self.input.text, width);
        let (column, row) = self.input.visual_cursor(width);
        let height = text.len().clamp(FIELD.0, FIELD.1).min(room);
        let first = (row + 1).saturating_sub(height);
        let mut shown = if self.input.is_empty() {
            let example = theme.fit(self.target.example(), width);
            vec![Span::styled(example, theme.dim())]
        } else {
            let text = text.into_iter().skip(first).take(height);
            text.map(|line| Span::styled(line, theme.text())).collect()
        };
        shown.resize(height, Span::default());
        let bar = Span::styled(format!("{} ", theme.glyphs().bar), theme.accent());
        let shown = shown.into_iter();
        let lines = shown.map(|text| Line::from(vec![bar.clone(), text]));
        (lines.collect(), (column + 2, (row - first) as u16))
    }

    /// What sending does, or what went wrong with it.
    fn notes(&self, task: Option<&TaskRow>, columns: usize) -> Rows {
        let theme = self.theme;
        let note = |text: &str, style: Style| {
            let lines = wrap(text, columns).into_iter();
            lines
                .map(|line| (Kind::Note, Line::styled(line, style)))
                .collect()
        };
        if let Some(problem) = self.problem {
            return note(&theme.chrome(problem), theme.warning());
        }
        let mut text = if self.retires_now() {
            "With no text the task leaves the plan at once, and what needed it gets what it needed. With text the planner does it.".to_owned()
        } else {
            let drafts = match self.view.draft_plan_comments().len() {
                0 => String::new(),
                1 => " Your comment that waits on the plan goes with it.".into(),
                drafts => format!(" Your {drafts} comments that wait on the plan go with it."),
            };
            format!("The planner works this into the plan.{drafts}")
        };
        let in_work =
            |task: &TaskRow| matches!(task.status.as_str(), status::WORKING | status::REVIEWING);
        if task.is_some_and(in_work) {
            text.push_str(match self.target.change {
                TaskChange::Add => "",
                TaskChange::Retire => " The task is in work: its agent stops then.",
                TaskChange::Edit | TaskChange::Split => {
                    " The task is in work: it starts again once the change takes effect."
                }
            });
        }
        note(&text, theme.dim())
    }

    fn bold(&self) -> Style {
        self.theme.text().add_modifier(Modifier::BOLD)
    }
}

#[cfg(test)]
mod tests;
