//! Full-screen plan viewer: prose and inline comments beside an interactive
//! task dependency graph, with a fixed bottom action bar.

mod actions;
mod document;
mod graph;
mod render;
#[cfg(test)]
#[path = "planview/tests.rs"]
mod wrap_tests;

use super::app::jump_guard::move_hint;
use super::theme::{Theme, Tone};
use super::view::{Comment, TaskRow, View, clean, fit_hint, status_label};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};

/// Actions that `PlanView` can request from the parent `App`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanAction {
    None,
    Close,
    Unavailable(&'static str),
    Accept,
    Reject,
    CommentLine {
        line: usize,
        text_preview: String,
    },
    CommentWholePlan,
    /// The user finished commenting: the agent may work on the drafts.
    SubmitReview,
    /// Choose the optional agents that work on this plan.
    ChooseAgents,
    /// Take the selected task out of the plan.
    RetireTask,
    /// Show what can be changed about the selected task.
    TaskMenu,
    ToggleResolveComment {
        id: u64,
        next_status: String,
    },
}

/// Which button in the fixed bottom bar is currently highlighted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BottomButton {
    Accept,
    Reject,
    CommentWholePlan,
    Review,
    Agents,
}

impl BottomButton {
    pub fn next(self) -> Self {
        match self {
            Self::Accept => Self::Reject,
            Self::Reject => Self::CommentWholePlan,
            Self::CommentWholePlan => Self::Review,
            Self::Review => Self::Agents,
            Self::Agents => Self::Accept,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Accept => Self::Agents,
            Self::Reject => Self::Accept,
            Self::CommentWholePlan => Self::Reject,
            Self::Review => Self::CommentWholePlan,
            Self::Agents => Self::Review,
        }
    }
}

/// One logical line in the rendered plan document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocLine {
    /// 1-based line number in the plan document.
    pub number: usize,
    pub text: String,
    /// Optional section name or task id associated with this line.
    pub section: Option<String>,
    /// Optional task id directly represented by this line.
    pub task_id: Option<String>,
    /// Whether this line is a Markdown heading.
    pub is_heading: bool,
    /// How the tasks of this line's section are doing.
    pub state: SectionState,
}

/// The combined state of the tasks assigned to a plan section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionState {
    /// No task is assigned, or none has started.
    Open,
    Working,
    Problem,
    /// Every assigned task is approved.
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanView {
    pub plan_id: String,
    pub cursor: usize,
    pub scroll: usize,
    pub button: BottomButton,
    /// Hit-boxes for the plan accept, reject, comment, review, and agent actions.
    pub button_rects: [Rect; 5],
    /// Hit-box for the clickable count of agents in the Plan header.
    pub agents_rect: Rect,
    /// Inner document area for mouse line selection.
    pub doc_area: Rect,
    /// The document line each screen row belongs to, from the last draw.
    pub row_docs: Vec<Option<usize>>,
    /// Advances the in-progress spinner; the app sets it before drawing.
    pub tick: u64,
    /// The task graph has its own selection and scroll position.
    pub graph_focused: bool,
    pub graph_selected: usize,
    pub graph_offset: (u16, u16),
    pub graph_area: Rect,
    /// Full task pane, including its header and selected-task details.
    pub(super) task_area: Rect,
    pub task_rects: Vec<(Rect, usize)>,
    /// Hit-box for the words that open the menu of the selected task.
    menu_rect: Rect,
    /// The task that the next one picked is linked with.
    pub(super) link_source: Option<String>,
    pub(in crate::lean::tui) graph_reveal: bool,
    task_scroll: usize,
    pending_g: bool,
    pub(in crate::lean::tui) held: bool,
}

/// Columns taken by the line number and its separator.
pub(super) const GUTTER: usize = 7;

struct VisualRow {
    /// The document line the row shows or comments on.
    doc: Option<usize>,
    line: Line<'static>,
}

impl PlanView {
    pub fn new(plan_id: String) -> Self {
        Self {
            plan_id,
            cursor: 0,
            scroll: 0,
            button: BottomButton::CommentWholePlan,
            button_rects: [Rect::default(); 5],
            agents_rect: Rect::default(),
            doc_area: Rect::default(),
            row_docs: Vec::new(),
            tick: 0,
            graph_focused: false,
            graph_selected: 0,
            graph_offset: (0, 0),
            graph_area: Rect::default(),
            task_area: Rect::default(),
            task_rects: Vec::new(),
            menu_rect: Rect::default(),
            link_source: None,
            graph_reveal: true,
            task_scroll: 0,
            pending_g: false,
            held: false,
        }
    }

    /// The task under the selection: of the graph, or of the document line.
    pub(super) fn selected_task<'a>(&self, view: &'a View) -> Option<&'a TaskRow> {
        let of_line = || {
            let lines = self.description_lines(view);
            let id = lines.get(self.cursor)?.task_id.as_deref()?;
            view.task_by_id(id)
        };
        let of_line = if self.graph_focused { None } else { of_line() };
        of_line.or_else(|| view.tasks.get(self.graph_selected))
    }

    pub(super) fn select_task(&mut self, view: &View, id: &str) {
        if let Some(index) = view.tasks.iter().position(|task| task.id == id) {
            self.graph_focused = true;
            self.graph_selected = index;
            self.graph_reveal = true;
        }
    }

    /// Comments on the task: on its lines, and the changes asked for it.
    fn task_comments<'a>(&self, view: &'a View, task: &TaskRow) -> Vec<&'a Comment> {
        let lines = self.build_lines(view);
        let own = lines
            .iter()
            .filter(|line| line.task_id.as_deref() == Some(&task.id));
        let changes = format!("plan:{}:task:{}", self.plan_id, task.id);
        let changes = view.comments.values().filter(|c| c.target == changes);
        own.flat_map(|line| self.line_comments(view, line.number))
            .chain(changes.filter(|c| c.status != "deleted"))
            .collect()
    }

    /// Comments attached to the whole plan rather than a single line.
    pub fn whole_plan_comments<'a>(&self, view: &'a View) -> Vec<&'a Comment> {
        let target_scoped = format!("plan:{}", self.plan_id);
        view.comments
            .values()
            .filter(|c| c.status != "deleted")
            .filter(|c| {
                (c.target == target_scoped || c.target == "plan")
                    && (c.plan_id.is_none() || c.plan_id.as_deref() == Some(self.plan_id.as_str()))
            })
            .collect()
    }
}
