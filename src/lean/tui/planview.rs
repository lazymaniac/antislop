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
    /// Open the regime / rigor picker to choose how this plan executes.
    OpenRegimePicker,
    /// Remove a task from the plan.
    RemoveTask(String),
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
    Regime,
}

impl BottomButton {
    pub fn next(self) -> Self {
        match self {
            Self::Accept => Self::Reject,
            Self::Reject => Self::CommentWholePlan,
            Self::CommentWholePlan => Self::Review,
            Self::Review => Self::Regime,
            Self::Regime => Self::Accept,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Accept => Self::Regime,
            Self::Reject => Self::Accept,
            Self::CommentWholePlan => Self::Reject,
            Self::Review => Self::CommentWholePlan,
            Self::Regime => Self::Review,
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
    /// Hit-boxes for the plan accept, reject, comment, review, and regime actions.
    pub button_rects: [Rect; 5],
    /// Hit-box for the clickable regime badge in the Plan header.
    pub regime_rect: Rect,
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
            regime_rect: Rect::default(),
            doc_area: Rect::default(),
            row_docs: Vec::new(),
            tick: 0,
            graph_focused: false,
            graph_selected: 0,
            graph_offset: (0, 0),
            graph_area: Rect::default(),
            task_area: Rect::default(),
            task_rects: Vec::new(),
            graph_reveal: true,
            task_scroll: 0,
            pending_g: false,
            held: false,
        }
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
