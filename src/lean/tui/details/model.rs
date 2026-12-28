use super::super::{dashboard, document, native_view};
use super::*;
use crate::lean::store::SessionInfo;
use crate::lean::tui::ConversationKey;
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

mod chat;
pub(in crate::lean::tui) use chat::ChatPage;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DetailRecord {
    pub lines: Vec<(Style, String)>,
    pub search_text: String,
    pub(super) document: Option<document::Document>,
    pub(super) comment: Option<u64>,
    pub(super) selected_attachment: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub(in crate::lean::tui) struct LayoutCache {
    records: Vec<Rc<DetailRecord>>,
    query: String,
    width: usize,
    mode: Option<Theme>,
    lines: Vec<Line<'static>>,
    chat_entries: Vec<chat::Entry>,
}

impl LayoutCache {
    pub(in crate::lean::tui) fn update(
        &mut self,
        records: Vec<Rc<DetailRecord>>,
        query: &str,
        width: usize,
    ) -> &[Line<'static>] {
        self.update_styled(records, query, width, None)
    }

    pub(in crate::lean::tui) fn update_chat(
        &mut self,
        records: Vec<Rc<DetailRecord>>,
        query: &str,
        width: usize,
        theme: &Theme,
    ) -> &[Line<'static>] {
        self.update_styled(records, query, width, Some(*theme))
    }

    fn update_styled(
        &mut self,
        records: Vec<Rc<DetailRecord>>,
        query: &str,
        width: usize,
        mode: Option<Theme>,
    ) -> &[Line<'static>] {
        let unchanged = self.mode == mode
            && self.width == width
            && self.query == query
            && self.records.len() == records.len()
            && self
                .records
                .iter()
                .zip(&records)
                .all(|(a, b)| Rc::ptr_eq(a, b) || a == b);
        if !unchanged {
            let append_only = self.mode == mode
                && query.is_empty()
                && self.width == width
                && self.query == query
                && self.records.len() <= records.len()
                && self
                    .records
                    .iter()
                    .zip(&records)
                    .all(|(a, b)| Rc::ptr_eq(a, b));
            let start = if append_only {
                self.records.len()
            } else {
                self.lines.clear();
                self.chat_entries.clear();
                0
            };
            if let Some(theme) = mode {
                let query = query.to_lowercase();
                for record in &records[start..] {
                    let matches =
                        query.is_empty() || record.search_text.to_lowercase().contains(&query);
                    if !matches && record.document.is_none() {
                        continue;
                    }
                    let Some((_, heading)) = record.lines.first() else {
                        continue;
                    };
                    let body = record
                        .lines
                        .iter()
                        .skip(1)
                        .map(|(_, text)| text.as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                    let fill = if heading.starts_with("You ") || heading.starts_with("user ") {
                        theme.raised()
                    } else {
                        theme.card()
                    };
                    let props = super::super::theme::CardProps {
                        fill,
                        accent: theme.accent(),
                        head: vec![Span::styled(heading.clone(), theme.title())],
                        right: String::new(),
                        body: &body,
                        max_body: usize::MAX,
                        width: width.min(usize::from(u16::MAX)) as u16,
                    };
                    let start = self.lines.len();
                    self.lines.extend(
                        super::super::message_inspector::formatted_card(
                            &theme,
                            props,
                            super::super::theme::conversation_card,
                        )
                        .into_iter()
                        .map(|row| row.line.style(row.fill)),
                    );
                    self.chat_entries.push(chat::Entry {
                        lines: start..self.lines.len(),
                        document: record.document.clone(),
                        document_query: if matches {
                            String::new()
                        } else {
                            query.clone()
                        },
                        fill,
                        comment: record.comment,
                        selected_attachment: record.selected_attachment,
                    });
                }
                if self.lines.is_empty() && !query.is_empty() {
                    self.lines.push(Line::styled(
                        format!("No messages matching query \"{query}\"."),
                        theme.dim(),
                    ));
                }
            } else {
                self.lines.extend(
                    Details::render_records(&records[start..], query)
                        .into_iter()
                        .flat_map(|(style, text)| {
                            wrap(&text, width)
                                .into_iter()
                                .map(move |line| Line::styled(line, style))
                        }),
                );
            }
            self.mode = mode;
            self.records = records;
            self.query = query.to_owned();
            self.width = width;
        }
        &self.lines
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Composer {
    pub input: super::super::InputBuffer,
    pub sending: bool,
    pub operation: Option<String>,
    pub error: Option<String>,
    pub sent_text: Option<String>,
    pub mail: Option<u64>,
    pub delivery: Option<String>,
    pub delivery_receipts: Vec<u64>,
    pub delivery_failure: Option<(Vec<u64>, String)>,
    pub address: Option<String>,
    /// How the next message reaches an agent in the middle of a turn.
    pub mode: crate::lean::store::Delivery,
}

pub type Drafts = Rc<RefCell<HashMap<(ConversationKey, String), Composer>>>;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Details {
    pub native: HashMap<String, native_view::Snapshot>,
    pub native_focus: bool,
    /// An earlier round was chosen and its session is being resumed to look at.
    pub resume_round: bool,
    pub native_areas: [Rect; 2],
    /// Live output of a project check, shown in place of the terminal.
    pub(in crate::lean::tui) check_output: super::super::check_output::CheckOutput,
    /// Last rendered document viewport, excluding the scrollbar.
    pub text_area: Rect,
    /// None follows the current round; an explicit older round freezes selection.
    pub selected_round: Option<u64>,
    pub available_rounds: Vec<u64>,
    pub latest_observed: u64,
    pub active_panel: usize,
    /// The last draw put the task info beside (or above) the terminal.
    pub split: bool,
    /// Lines the dashboard is scrolled down from its top.
    pub dash_scroll: usize,
    pub panel_scroll: [usize; 2],
    pub panel_expanded: [bool; 2],
    /// Disk-backed history documents of the fetched task: result, review.
    pub documents: HashMap<String, document::Document>,
    /// Output attachment whose content is expanded in the conversation.
    pub selected_result_document: Option<String>,
    pub(in crate::lean::tui) reveal_attachment: bool,
    pub(in crate::lean::tui) result_index: Vec<String>,
    pub(in crate::lean::tui) result_index_membership: std::collections::HashSet<String>,
    pub(in crate::lean::tui) result_metadata: HashMap<String, Value>,
    pub(in crate::lean::tui) result_metadata_source: Value,
    pub(in crate::lean::tui) result_selection_generation: u64,
    pub(in crate::lean::tui) result_loading: Option<(String, u64, u64)>,
    pub(in crate::lean::tui) result_error: Option<(String, String)>,
    pub(super) panel_layout: [LayoutCache; 2],
    pub fetched_events: u64,
    pub fetch_in_flight: bool,
    pub task_uuid: Option<String>,
    pub daemon: PathBuf,
    pub conversation: String,
    pub drafts: Drafts,
    pub editing: bool,
    pub input_width: [usize; 2],
    pub key: String,
    /// Legacy standalone selection; ignored while a Workbench tab is supplied.
    pub tab: usize,
    pub(in crate::lean::tui) workbench_tab: Option<crate::lean::tui::WorkbenchTab>,
    /// Lines scrolled down from the top.
    pub scroll: usize,
    /// The task as the daemon stores it, once fetched.
    pub task: Option<Value>,
    /// The task round the last task fetch was issued for, so a reply for a
    /// round that already moved on can be dropped and refetched, not shown.
    pub fetched_round: Option<u64>,
    /// Request identity belongs to the saved details, including across A→B→A.
    pub fetched_generation: Option<u64>,
    pub fetched_plan: Option<String>,
    pub(in crate::lean::tui) conversation_comments: Vec<(Range<usize>, u64)>,
    pub(in crate::lean::tui) selected_conversation_comment: Option<u64>,
    /// The selected check on the Checks tab.
    pub check: usize,
    /// The selection moved: the next draw scrolls it into view.
    pub reveal_check: bool,
    /// What an agent of a code review found.
    pub(in crate::lean::tui) found: found::Found,
    /// How many check events the last task fetch had seen.
    pub fetched_checks: u64,
    pub fetch_failures: u32,
    pub fetch_retry_after: Option<std::time::Instant>,
    pub fetch_error: Option<String>,
    /// Scroll memory per (agent_key, tab_index)
    pub scroll_memory: HashMap<(String, usize), usize>,
    /// Query memory per (agent_key, tab_index)
    pub query_memory: HashMap<(String, usize), String>,
    /// Workbench tabs that share legacy Details indices retain independent
    /// scroll and search state by stable target and tab.
    pub workbench_memory: HashMap<(String, crate::lean::tui::WorkbenchTab), (usize, String)>,
    /// Active search/filter query on current tab
    pub query: String,
    /// Whether user is typing a query in search mode
    pub searching: bool,
    /// Retained turn metadata returned by the daemon
    pub sessions: Vec<SessionInfo>,
    /// Explicit flag indicating missing/pruned historical data
    pub history_unavailable: bool,
    /// Follow new entries by default; scrolling up pauses, G/End resumes.
    pub follow: bool,
    /// Full task metadata, explicitly opened instead of the live transcript.
    pub show_info: bool,
    /// Dashboard cards: how much of each is shown, which one has focus, and
    /// the ids of the last draw (the focus walks them in screen order).
    pub dash_fold: HashMap<&'static str, dashboard::Fold>,
    pub dash_ids: Vec<&'static str>,
    /// Cards of the last draw whose preview is their whole body: Enter folds
    /// them straight away.
    pub dash_whole: Vec<&'static str>,
    pub dash_focus: usize,
    pub dash_reveal: bool,
    pub(in crate::lean::tui) pending_g: bool,
    pub(in crate::lean::tui) layout_cache: LayoutCache,
    pub(super) conversation_cache: super::records::ConversationCache,
    pub(in crate::lean::tui) summary_cache: super::super::render::specialized_summary::SummaryCache,
}
