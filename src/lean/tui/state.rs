use super::app::confirm::Confirm;
use super::app::follow::Follow;
use super::app::requests::in_order::InOrder;
use super::contracts::*;
use super::decision_queue::session_actions::{SessionActionReceipt, SessionActionSubmission};
use super::render::transcript_cache::TranscriptLayout;
use super::review::ReviewScreen;
use super::*;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Instant;

mod update;

/// What decides the graph's layout and the card it follows. A scroll
/// remembered under one of these means nothing under another.
#[derive(Debug, Clone, PartialEq)]
struct AnchorContext {
    selected: String,
    relations: graph::Relations,
    scope: graph::Scope,
    visibility_exception: Option<String>,
    collapsed: std::collections::HashSet<String>,
    grouping: graph::GroupingMode,
    office: bool,
    expanded: Option<String>,
}

/// Where the graph was scrolled to in each viewport it has been shown in,
/// while the same card stayed selected in the same layout and the view was
/// not panned. Each conversation keeps its own.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct ResizeAnchors {
    context: Option<AnchorContext>,
    views: Vec<((u16, u16), (u16, u16))>,
}

impl ResizeAnchors {
    /// Enough to return from a window dragged through several sizes.
    const LIMIT: usize = 16;

    pub(super) fn forget(&mut self) {
        self.views.clear();
    }

    #[cfg(test)]
    pub(super) fn has_views(&self) -> bool {
        !self.views.is_empty()
    }

    /// Forgets the views of an earlier selection or layout.
    pub(super) fn follow(&mut self, app: &App) {
        let same = self.context.as_ref().is_some_and(|context| {
            context.selected == app.selected
                && context.relations == app.relations
                && context.scope == app.graph_scope
                && context.visibility_exception == app.graph_visibility_exception
                && context.collapsed == app.graph_collapsed
                && context.grouping == app.graph_grouping
                && context.office == app.office_view
                && context.expanded == app.graph_expanded
        });
        if same {
            return;
        }
        self.forget();
        self.context = Some(AnchorContext {
            selected: app.selected.clone(),
            relations: app.relations,
            scope: app.graph_scope.clone(),
            visibility_exception: app.graph_visibility_exception.clone(),
            collapsed: app.graph_collapsed.clone(),
            grouping: app.graph_grouping,
            office: app.office_view,
            expanded: app.graph_expanded.clone(),
        });
    }

    /// Records the view being left and returns the offset the one being
    /// entered had, if it was seen.
    pub(super) fn change_views(
        &mut self,
        (from, offset): ((u16, u16), (u16, u16)),
        to: (u16, u16),
    ) -> Option<(u16, u16)> {
        self.views.retain(|(viewport, _)| *viewport != from);
        let destination_offset = self
            .views
            .iter()
            .find(|(viewport, _)| *viewport == to)
            .map(|(_, offset)| *offset);
        if self.views.len() == Self::LIMIT {
            self.views.remove(0);
        }
        self.views.push((from, offset));
        destination_offset
    }
}
pub struct App {
    pub(super) native_views: HashMap<(ConversationKey, String), native_view::View>,
    pub(super) workbench_sessions: Vec<crate::lean::store::SessionInfo>,
    /// Most recently issued CLI owner fetch; older concurrent replies are stale.
    pub(super) workbench_sessions_request_id: u64,
    pub(super) workbench_sessions_inflight: Option<(ConversationKey, u64, u64)>,
    pub(super) workbench_sessions_pending: bool,
    pub(super) workbench_sessions_after: u64,
    pub(super) workbench_sessions_fetch_after: u64,
    pub(super) conversations_request_id: u64,
    pub(super) conversation_deletions: HashSet<ConversationKey>,
    /// Sessions whose approval mode is being changed.
    pub(super) approval_changes: HashSet<ConversationKey>,
    pub(super) plan_history: Option<planhistory::Browser>,
    pub(super) graph_layout_cache: graph::LayoutCache,
    pub(super) transcript_layout: TranscriptLayout,
    pub text_selection: selection::TextSelection,
    pub(super) text_area: Option<Rect>,
    pub(super) text_origin: usize,
    pub(super) pending_clipboard: Option<String>,
    pub config_editor: Option<config::ConfigEditor>,
    /// The review screen of the active session, shown or hidden.
    pub(super) review: Option<ReviewScreen>,
    /// Sends the marks of review findings.
    pub(super) mark_sender: InOrder,
    pub(super) config_drafts: HashMap<String, config::ConfigEditor>,
    /// What was typed for an agent and its terminal did not take, by role. The
    /// message field takes it over once it is addressed to that agent.
    pub(super) undelivered: HashMap<(ConversationKey, String), String>,
    pub client: Client,
    pub project: String,
    pub conversation: String,
    pub generation: u64,
    pub stop_poller: Arc<AtomicBool>,
    /// Highest history sequence advertised by the daemon for each conversation.
    pub(super) history_bounds: HashMap<ConversationKey, Arc<AtomicU64>>,
    pub(super) caught_up_generation: Option<u64>,
    /// When the shown session was opened; what it did before is history.
    pub(super) opened_ms: i64,
    /// Frames drawn so far: advances spinners; tests set it directly.
    pub(super) tick: u64,
    pub view: View,
    pub(super) prompt_focus: decision_queue::PromptFocus,
    pub interview_forms: HashMap<ConversationKey, interview::Form>,
    pub input: InputBuffer,
    pub input_shown: usize,
    pub input_width: usize,
    pub editor_width: usize,
    /// Whether the terminal answered the enhanced-keyboard query at startup, so
    /// a Ctrl+Enter reaches the frontend as its own chord. `shell::run` probes
    /// it once before the event loop reads stdin, and a terminal that does not
    /// answer is recorded as `false`. It only chooses which send chord the key
    /// row names: Ctrl+Enter, or Ctrl+S on a terminal that did not answer. A
    /// test app starts `true`, so the degraded hint has to be asked for.
    pub enhanced_keyboard: bool,
    /// Lines scrolled up from the bottom of the transcript.
    pub scroll: usize,
    /// The transcript entry a search led to: shown at the top, highlighted
    /// until the next key.
    pub found: Option<usize>,
    pub notice: Option<String>,
    /// A terminal draw failure is retained until a later frame can render it.
    /// It is separate from drafts so recovering a frame cannot replace them.
    pub(super) rendering_error: Option<String>,
    pub updates: UpdateSender,
    pub(super) result_fetch: app::requests::ResultFetchCoordinator,
    /// Frontend-owned discovery workers, keyed by (project, editor path,
    /// profile path, resolved target), so quit, error, and drop paths
    /// retire their children instead of abandoning detached threads and
    /// identical targets can be coalesced instead of re-launched.
    pub(super) discovery_runs: Vec<(
        String,
        String,
        Vec<String>,
        config::DiscoveryTarget,
        crate::config::DiscoveryRun,
    )>,
    /// Frontend screen, workbench target, focus and per-target presentation.
    pub navigation: NavigationState,
    pub navigation_revision: u64,
    pub(super) composer_autofocus_opened_at: Option<(u64, u64)>,
    pub(super) composer_opener: Option<Rect>,
    pub send_navigation: HashMap<(ConversationKey, u64), (u64, u64)>,
    /// The selected graph node, by key, so it survives new events.
    pub selected: String,
    /// The relations the graph draws.
    pub relations: graph::Relations,
    /// The graph's top-left corner shown in its panel.
    pub offset: (u16, u16),
    pub details: Option<Details>,
    pub diff: Option<DiffView>,
    pub plan_view: Option<PlanView>,
    pub editor: Option<Editor>,
    pub picker: Option<Picker>,
    /// A picker item was picked by mouse and its release is still to come.
    pub(super) picker_release_pending: bool,
    pub agent_choice: Option<super::agent_choice::AgentChoice>,
    pub help: Option<Help>,
    pub(super) confirm: Option<Confirm>,
    pub help_scroll: usize,
    /// The card of a new session on the last frame.
    pub(super) welcome_area: Rect,
    /// The page of the help; the first one has the keys.
    pub(super) help_page: usize,
    pub terminal_area: Rect,
    pub history: Vec<String>,
    pub(super) history_path: Option<PathBuf>,
    pub history_index: Option<usize>,
    pub history_draft: String,
    pub history_draft_cursor: usize,
    pub history_draft_preferred_col: Option<u16>,
    pub history_item_cursors: HashMap<usize, usize>,
    pub sending: bool,
    pub sending_comment: bool,
    pub pending_send: Option<String>,
    pub pending_comment: Option<Editor>,
    pub send_request_id: u64,
    pub comment_request_id: u64,
    pub diff_request_id: u64,
    pub task_request_id: u64,
    pub failed_send: Option<String>,
    pub(super) image_drafts: HashMap<ConversationKey, Vec<PathBuf>>,
    pub(super) send_images: HashMap<(ConversationKey, u64), Vec<PathBuf>>,
    pub(super) send_operation_keys: HashMap<(ConversationKey, u64), String>,
    pub failed_comment: Option<Editor>,
    pub conversation_drafts: HashMap<ConversationKey, String>,
    pub comment_drafts: HashMap<String, String>,
    /// Stable idempotency ids for comment submissions, keyed by conversation,
    /// target and text so a failed retry keeps the same durable identity.
    pub comment_operations: HashMap<(ConversationKey, String, String), String>,
    /// Stable idempotency ids for chat messages, keyed by conversation and
    /// text, so resending a failed message cannot post it twice.
    pub send_operations: HashMap<(ConversationKey, String), String>,
    /// Another frontend steers this conversation; this one watches until
    /// the user takes control.
    pub observer: bool,
    pub comment_draft_cursors: HashMap<String, (usize, Option<u16>)>,
    pub comment_draft_anchors: HashMap<String, DiffCommentAnchor>,
    pub conversation_states: HashMap<ConversationKey, ConversationState>,
    /// Exact owning project for frontend-preserved conversation state.
    pub conversation_projects: HashMap<ConversationKey, PathBuf>,
    /// Which cards the graph shows.
    pub graph_scope: graph::Scope,
    /// One card exposed by clicking its active row in the Now panel.
    pub graph_visibility_exception: Option<String>,
    /// The card last scrolled into view; the graph follows the selection
    /// only when it changes, so the user can scroll away from it.
    pub graph_revealed: Option<String>,
    /// The card in focus goes to the middle of the view once it is laid out.
    pub(super) graph_centers: bool,
    /// Cards of the last frame and the rows they stood on, the best one to
    /// keep in place first.
    pub(super) graph_landmarks: Vec<(String, u16)>,
    /// Whom the graph follows on its own.
    pub(super) graph_follow: Follow,
    /// How far whoever is in focus told their story.
    pub(super) telling: app::telling::Telling,
    /// The graph's views in earlier viewports, to return to.
    pub(super) graph_resize_anchors: ResizeAnchors,
    pub graph_collapsed: HashSet<String>,
    pub graph_grouping: graph::GroupingMode,
    /// The screen is pixel art, and the graph an office building.
    pub office_view: bool,
    /// What the look of the office adds to the frame being drawn.
    pub(super) scenery: graph::Scenery,
    /// Whether pictures use the finest pixels, when the user chose.
    pub(in crate::lean::tui) fine_pixels: Option<bool>,
    /// Where the look is kept for the next start. Without it a choice holds
    /// only until the end.
    pub(super) preferences: Option<crate::lean::preferences::Kept>,
    /// Whether the user is here, and what they missed.
    pub(super) presence: app::presence::Presence,
    /// The theme the graph was last painted with.
    pub(in crate::lean::tui) graph_theme: Option<super::theme::Theme>,
    /// When the event loop started; unset while nothing animates.
    pub(super) scene_clock: Option<std::time::Instant>,
    /// The only card expanded in the graph, if any.
    pub graph_expanded: Option<String>,
    /// A card growing to (opening) or shrinking from (closing) full size.
    pub animate_graph: bool,
    pub graph_anim: Option<(String, bool, std::time::Instant)>,
    /// Where the animated card's centre was on screen when it began to grow,
    /// so it grows out from there rather than from its top-left corner.
    pub graph_anim_anchor: Option<(i32, i32)>,
    pub graph_tab: usize,
    /// Whether the graph inspector is shown when the terminal meets its minimum size.
    pub graph_inspector_visible: bool,
    pub chrome_keys: Vec<(Rect, KeyCode, KeyModifiers)>,
    pub(super) brand_actions: Vec<(Rect, Command)>,
    pub(super) workbench_tabs: Vec<(Rect, WorkbenchTab)>,
    pub direction_actions: Option<(Rect, Rect)>,
    pub(super) spent_click: Option<(Rect, Instant)>,
    pub direction_area: Rect,
    pub direction_input_area: Rect,
    pub(in crate::lean::tui) direction_choices: Vec<(Rect, super::render::direction::Action)>,
    pub(super) completion_error_scroll: super::render::direction::ErrorScroll,
    pub inspector_hits: Vec<(Rect, super::work_units::InspectorAction)>,
    pub(super) inspector_area: Rect,
    pub(super) inspector_preview_key: (ConversationKey, String),
    pub(super) inspector_preview_offset: usize,
    pub(super) inspector_preview_more: bool,
    pub(super) inspector_messages: super::message_inspector::MessageInspector,
    /// Lines the expanded card's Results tab is scrolled down.
    pub graph_card_scroll: usize,
    /// The expanded card's content area as last drawn, for hit testing.
    pub graph_card_area: Option<Rect>,
    pub detail_states: HashMap<(ConversationKey, String), Details>,
    pub diff_states: HashMap<(ConversationKey, String), DiffView>,
    pub details_scroll_memory: HashMap<(String, usize), usize>,
    pub workbench_memory: HashMap<(String, WorkbenchTab), (usize, String)>,
    pub details_query_memory: HashMap<(String, usize), String>,
    /// The last rendered graph viewport in terminal coordinates, for hit testing.
    pub graph_area: Option<Rect>,
    /// The one-line status bar and the agent it pointed to when drawn.
    pub(super) now_area: Option<Rect>,
    pub(super) now_click_target: Option<(String, bool)>,
    pub chat_area: Rect,
    pub(super) workbench_areas: super::workbench::WorkbenchAreas,
    pub(super) workbench_dragging: bool,
    pub graph_viewport: Option<(u16, u16)>,
    /// The way out for a stopped step, while the user picks one.
    pub(super) unblock: Option<unblock::Unblock>,
    pub(super) recovery_consent: Option<consent::RecoveryConsent>,
    /// How far sending each queued decision's answer has gotten, keyed by
    /// conversation and queue item so a failure survives a conversation switch.
    pub(super) decision_submissions:
        HashMap<(ConversationKey, decision_queue::QueueId), decision_queue::Submit>,
    /// Which option of a queued decision the user raised with a first click.
    /// The dock confirms only the option it already highlights, so the raise is
    /// keyed by conversation and queue item like [`Self::decision_submissions`]:
    /// it survives a view rebuild, and a decision leaving the queue drops it.
    pub(super) raised_options: HashMap<(ConversationKey, decision_queue::QueueId), usize>,
    /// Explicitly selected queued decision per conversation (e.g. from an
    /// attention jump). Defaults to the oldest outstanding decision when unset
    /// or once the selected item resolves.
    pub(super) selected_decisions: HashMap<ConversationKey, decision_queue::QueueId>,
    /// Pending attention landing waiting for destination history replay.
    pub(super) pending_attention_landing: Option<app::attention_jump::PendingAttentionLanding>,
    /// What the unfinished attention landing closed.
    pub(super) landing_cover: Option<app::attention_jump::LandingCover>,
    /// Settings were asked for and the reply that creates them is not in yet.
    pub(super) config_opening: bool,
    pub(super) jump_guard: Option<app::jump_guard::JumpGuard>,
    pub(super) returned: app::jump_guard::Returned,
    /// Session action attempts and their RPC results, keyed by conversation
    /// and completion sequence, until history supplies the action outcome.
    pub(super) session_action_submissions:
        HashMap<ConversationKey, HashMap<u64, Vec<SessionActionSubmission>>>,
    /// Origin of acknowledged requests, retained when the view is replayed.
    pub(super) session_action_acknowledgements:
        HashMap<ConversationKey, HashMap<u64, SessionActionReceipt>>,
    /// The graph filter menu, while it is open.
    pub(super) graph_filters: Option<super::graph_filters::FilterMenu>,
    /// The open menu of a work card.
    pub(super) agent_menu: Option<super::agent_menu::AgentMenu>,
    /// Direct DAG flow editor for in-place task contract and dependency edits.
    pub flow_editor: Option<super::flow_editor::FlowEditor>,
    /// Source task id when interactive visual edge linking (`l`) is active on the graph.
    pub graph_link_source: Option<String>,
    /// The projects the screen is connected to; the active one's client is
    /// `client`.
    pub projects: Vec<workspace::ProjectConn>,
    pub active_project: usize,
    /// What needs the user in every connected daemon.
    pub(super) attention: attention::AttentionQueue,
    /// The list of those entries, while it is open.
    pub(super) attention_list: Option<attention_list::AttentionList>,
    /// Monotonic frontend identity for requests that create a session.
    pub new_conversation_request_id: u64,
    /// Filter a successful delete until a project poll confirms it is absent.
    pub deleted_conversations: HashMap<ConversationKey, PathBuf>,
}

macro_rules! initial_app {
    ($client:expr, $updates:expr) => {
        App {
            plan_history: None,
            graph_layout_cache: graph::LayoutCache::default(),
            transcript_layout: TranscriptLayout::default(),
            text_selection: Default::default(),
            text_area: None,
            text_origin: 0,
            pending_clipboard: None,
            config_editor: None,
            config_drafts: Default::default(),
            undelivered: Default::default(),
            client: $client,
            project: "test".into(),
            conversation: "test-conv".into(),
            generation: 1,
            stop_poller: Arc::new(AtomicBool::new(false)),
            history_bounds: Default::default(),
            caught_up_generation: None,
            opened_ms: 0,
            tick: 0,
            view: View::default(),
            prompt_focus: Default::default(),
            interview_forms: Default::default(),
            input: InputBuffer::new(),
            input_shown: 0,
            input_width: 80,
            editor_width: 80,
            enhanced_keyboard: true,
            scroll: 0,
            found: None,
            notice: None,
            rendering_error: None,
            updates: $updates,
            result_fetch: app::requests::ResultFetchCoordinator::new(),
            discovery_runs: Vec::new(),
            navigation: NavigationState {
                focus: NavigationFocus::Graph,
                background_focus: Focus::Graph,
                ..Default::default()
            },
            navigation_revision: 0,
            composer_autofocus_opened_at: None,
            composer_opener: None,
            send_navigation: Default::default(),
            selected: ORCHESTRATOR.into(),
            relations: graph::Relations::default(),
            offset: (0, 0),
            details: None,
            native_views: HashMap::new(),
            workbench_sessions: Vec::new(),
            workbench_sessions_request_id: 0,
            workbench_sessions_inflight: None,
            workbench_sessions_pending: false,
            workbench_sessions_after: 0,
            workbench_sessions_fetch_after: 0,
            conversations_request_id: 0,
            conversation_deletions: Default::default(),
            approval_changes: Default::default(),
            diff: None,
            plan_view: None,
            review: None,
            mark_sender: Default::default(),
            editor: None,
            picker: None,
            picker_release_pending: false,
            agent_choice: None,
            help: None,
            confirm: None,
            help_scroll: 0,
            welcome_area: Rect::default(),
            help_page: 0,
            terminal_area: Rect::new(0, 0, 80, 24),
            history: vec![],
            history_path: None,
            history_index: None,
            history_draft: String::new(),
            history_draft_cursor: 0,
            history_draft_preferred_col: None,
            history_item_cursors: HashMap::new(),
            sending: false,
            sending_comment: false,
            pending_send: None,
            pending_comment: None,
            send_request_id: 0,
            comment_request_id: 0,
            diff_request_id: 0,
            task_request_id: 0,
            failed_send: None,
            image_drafts: Default::default(),
            send_images: Default::default(),
            send_operation_keys: Default::default(),
            failed_comment: None,
            conversation_drafts: HashMap::new(),
            comment_drafts: HashMap::new(),
            comment_operations: HashMap::new(),
            send_operations: HashMap::new(),
            observer: false,
            comment_draft_cursors: HashMap::new(),
            comment_draft_anchors: HashMap::new(),
            conversation_states: HashMap::new(),
            conversation_projects: HashMap::new(),
            graph_scope: graph::Scope::default(),
            graph_visibility_exception: None,
            graph_revealed: None,
            graph_centers: false,
            graph_landmarks: Vec::new(),
            graph_follow: Follow::default(),
            telling: Default::default(),
            graph_resize_anchors: ResizeAnchors::default(),
            graph_collapsed: HashSet::new(),
            graph_grouping: graph::GroupingMode::default(),
            office_view: false,
            scenery: Default::default(),
            fine_pixels: None,
            preferences: None,
            presence: Default::default(),
            graph_theme: None,
            scene_clock: None,
            graph_expanded: None,
            animate_graph: false,
            graph_anim: None,
            graph_anim_anchor: None,
            graph_tab: 0,
            graph_inspector_visible: true,
            chrome_keys: Vec::new(),
            brand_actions: Vec::new(),
            workbench_tabs: Vec::new(),
            direction_actions: None,
            spent_click: None,
            direction_area: Rect::default(),
            direction_input_area: Rect::default(),
            direction_choices: Vec::new(),
            completion_error_scroll: Default::default(),
            inspector_hits: Vec::new(),
            inspector_area: Rect::default(),
            inspector_preview_key: Default::default(),
            inspector_preview_offset: 0,
            inspector_preview_more: false,
            inspector_messages: Default::default(),
            graph_card_scroll: 0,
            graph_card_area: None,
            detail_states: Default::default(),
            diff_states: Default::default(),
            details_scroll_memory: HashMap::new(),
            workbench_memory: Default::default(),
            details_query_memory: HashMap::new(),
            graph_viewport: None,
            graph_area: None,
            now_area: None,
            now_click_target: None,
            chat_area: Rect::default(),
            workbench_areas: super::workbench::WorkbenchAreas::default(),
            workbench_dragging: false,
            unblock: None,
            recovery_consent: None,
            decision_submissions: Default::default(),
            raised_options: Default::default(),
            selected_decisions: Default::default(),
            pending_attention_landing: None,
            landing_cover: None,
            config_opening: false,
            jump_guard: None,
            returned: Default::default(),
            session_action_submissions: Default::default(),
            session_action_acknowledgements: Default::default(),
            graph_filters: None,
            agent_menu: None,
            flow_editor: None,
            graph_link_source: None,
            projects: Vec::new(),
            active_project: 0,
            attention: Default::default(),
            attention_list: None,
            new_conversation_request_id: 0,
            deleted_conversations: Default::default(),
        }
    };
}

impl App {
    fn active_client(&self) -> &Client {
        self.projects
            .get(self.active_project)
            .map(|project| &project.client)
            .unwrap_or(&self.client)
    }

    pub fn daemon_key(&self) -> PathBuf {
        attention::daemon_key(self.active_client().state_dir())
    }

    pub fn conversation_key(&self, conversation: impl Into<String>) -> ConversationKey {
        ConversationKey::new(self.active_client().state_dir(), conversation)
    }

    pub fn active_conversation_key(&self) -> ConversationKey {
        self.conversation_key(self.conversation.clone())
    }

    /// Select graph/chat focus through the navigation model.
    pub fn set_focus(&mut self, focus: Focus) {
        self.navigation.set_surface_focus(focus);
    }

    pub(super) fn bootstrap(client: Client, updates: UpdateSender) -> App {
        initial_app!(client, updates)
    }

    pub fn test_app() -> App {
        let (updates, _rx) = super::update_channel(256);
        Self::test_app_with_client_and_updates(
            Client::at(std::path::Path::new("/dev/null")),
            updates,
        )
    }

    pub fn test_app_with_client(client: Client) -> (App, super::UpdateReceiver) {
        let (updates, rx) = super::update_channel(256);
        (Self::test_app_with_client_and_updates(client, updates), rx)
    }

    pub fn test_app_with_client_and_updates(client: Client, updates: UpdateSender) -> App {
        Self::bootstrap(client, updates)
    }
}

#[cfg(test)]
mod resize_anchor_tests {
    use super::ResizeAnchors;

    #[test]
    fn returning_to_the_oldest_view_at_capacity_keeps_its_offset() {
        let mut anchors = ResizeAnchors::default();
        let viewport = |number: u16| (number, number);
        let offset = |number: u16| (number, number * 10);

        let current = ResizeAnchors::LIMIT as u16;
        for from in 0..current {
            assert_eq!(
                anchors.change_views((viewport(from), offset(from)), viewport(from + 1)),
                None
            );
        }

        assert_eq!(
            anchors.change_views((viewport(current), offset(current)), viewport(0)),
            Some(offset(0))
        );
    }
}
