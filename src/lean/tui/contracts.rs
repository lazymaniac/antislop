use super::config::DiscoveryTarget;
use super::review::{Reply, ReviewScreen};
use super::state::ResizeAnchors;
use super::*;
use std::path::PathBuf;

pub enum Update {
    Conversations {
        state_dir: String,
        request_id: u64,
        result: std::result::Result<Value, String>,
    },
    ConversationDeleted {
        conversation: ConversationKey,
        project: String,
        result: std::result::Result<Value, String>,
    },
    SessionAction {
        conversation: ConversationKey,
        completion: u64,
        operation_id: String,
        action: crate::lean::daemon::SessionActionKind,
        result: crate::lean::daemon::SessionActionResult,
        delivery_uncertain: bool,
    },
    ResultDocument {
        conversation: ConversationKey,
        generation: u64,
        key: String,
        selection: u64,
        id: String,
        result: std::result::Result<document::Document, String>,
    },
    NativeInputRejected {
        conversation: ConversationKey,
        role: String,
        input: crate::lean::terminal::Input,
        error: String,
    },
    WorkbenchSessions {
        conversation: ConversationKey,
        generation: u64,
        request_id: u64,
        result: std::result::Result<Vec<crate::lean::store::SessionInfo>, String>,
    },
    PlanHistory {
        conversation: ConversationKey,
        generation: u64,
        offset: usize,
        reply: std::result::Result<crate::lean::store::PlansPage, String>,
    },
    InterviewResult {
        conversation: ConversationKey,
        question: u64,
        result: std::result::Result<(), String>,
    },
    ApprovalResult {
        conversation: ConversationKey,
        request: String,
        operation_id: String,
        result: std::result::Result<(), String>,
        delivery_uncertain: bool,
    },
    /// The daemon's reply to a change of who decides approvals.
    ApprovalMode {
        conversation: ConversationKey,
        mode: super::approval::ApprovalMode,
        result: std::result::Result<(), String>,
    },
    /// The daemon's reply to an answer to the review offer.
    OfferAnswer {
        conversation: ConversationKey,
        operation_id: String,
        accept: bool,
        result: std::result::Result<(), String>,
    },
    /// What the agent of a code review found.
    AgentFindings {
        conversation: ConversationKey,
        role: String,
        result: std::result::Result<Vec<details::AgentFinding>, String>,
    },
    Config {
        project: String,
        save: bool,
        reply: std::result::Result<Value, String>,
    },
    /// The configuration as the popup of agents asked for it, or the reply to
    /// its save of `saved`.
    AgentProfiles {
        conversation: ConversationKey,
        saved: Option<String>,
        reply: std::result::Result<Value, String>,
    },
    /// Models discovered for a profile's provider: a live CLI listing or the
    /// built-in catalog fallback, with the raw failure reason when the live
    /// path did not produce it. Tagged with the owning project's
    /// state-directory identity and the editor's config path so a reply
    /// reaches the active or background per-project editor, never the wrong
    /// one. A reply whose generation moved on, whose profile entry changed
    /// or whose provider, binary, command or args drifted is dropped before
    /// it reaches the editor.
    ModelCandidates {
        project: String,
        editor_path: String,
        profile_path: Vec<String>,
        target: DiscoveryTarget,
        generation: u64,
        result: crate::config::ModelListing,
    },
    Doing {
        conversation: ConversationKey,
        generation: u64,
        roles: std::collections::HashMap<String, crate::lean::native::Doing>,
        /// Since when a role shows nothing new, once that takes longer.
        quiet_since: std::collections::HashMap<String, i64>,
    },
    /// How much each writer changed so far, by the id of its task.
    Changes {
        conversation: ConversationKey,
        generation: u64,
        tasks: std::collections::HashMap<String, crate::lean::git::ChangeStat>,
    },
    ExecutionQueue {
        conversation: ConversationKey,
        generation: u64,
        positions: std::collections::HashMap<String, usize>,
    },
    Events {
        conversation: ConversationKey,
        generation: u64,
        events: Vec<Value>,
        idle: bool,
        observer: bool,
    },
    Conversation(ConversationKey),
    /// A reply to the review screen of one session.
    Review {
        conversation: ConversationKey,
        reply: Reply,
    },
    ConversationCreated {
        project: PathBuf,
        state_dir: PathBuf,
        request_id: u64,
        generation: u64,
        result: std::result::Result<String, String>,
    },
    Notice(String),
    RecoveryConsent {
        conversation: ConversationKey,
        generation: u64,
        plan: String,
        task: String,
        result: std::result::Result<crate::lean::tui::consent::RecoveryConsent, String>,
    },
    /// A project was opened: switch to it, to `conversation` if one was named.
    ProjectReady {
        conn: Box<workspace::ProjectConn>,
        conversation: Option<String>,
    },
    /// The directory must be trusted before it is opened.
    /// The conversations of a connected project, as it last listed them.
    ProjectStatus {
        daemon: PathBuf,
        path: PathBuf,
        conversations: Vec<Value>,
    },
    /// A daemon's reply to one attention poll. `generation` names the choice
    /// of polling connection and `serial` the order of its requests.
    Attention {
        daemon: PathBuf,
        generation: u64,
        serial: u64,
        reply: std::result::Result<Value, String>,
    },
    /// A task's change, for the diff view of `task`.
    Diff {
        conversation: ConversationKey,
        plan: Option<String>,
        generation: u64,
        request_id: u64,
        task: String,
        reply: std::result::Result<Value, String>,
    },
    /// A task as the daemon stores it, for the details of `key`. `round`
    /// is the task's round when the fetch was issued; a reply for a round
    /// that already moved on is dropped instead of shown stale.
    Task {
        conversation: ConversationKey,
        plan: Option<String>,
        generation: u64,
        request_id: u64,
        key: String,
        round: u64,
        task: Value,
        documents: std::collections::HashMap<String, document::Document>,
    },
    TaskFailed {
        conversation: ConversationKey,
        generation: u64,
        plan: String,
        request_id: u64,
        key: String,
        error: String,
    },
    SendResult {
        conversation: ConversationKey,
        generation: u64,
        request_id: u64,
        sent_text: String,
        result: std::result::Result<(), String>,
    },
    CommentResult {
        conversation: ConversationKey,
        plan: Option<String>,
        operation_id: String,
        generation: u64,
        request_id: u64,
        editor: Editor,
        result: std::result::Result<(), String>,
    },
    PlanRevisionResult {
        conversation: ConversationKey,
        generation: u64,
        revision: crate::lean::store::PlanRevision,
        request_ai_review: bool,
        task_id: String,
        task_title: String,
        reply: std::result::Result<Value, String>,
    },
}

/// A comment being written on one element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editor {
    pub diff_anchor: Option<DiffCommentAnchor>,
    pub target: String,
    pub input: InputBuffer,
}

impl Editor {
    pub fn new(target: impl Into<String>, input: InputBuffer) -> Self {
        Self {
            target: target.into(),
            input,
            diff_anchor: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffCommentAnchor {
    pub plan: String,
    pub round: u32,
    pub revision: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Focus {
    #[default]
    Chat,
    Graph,
}

/// Frontend screen selected independently of the daemon's projected data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Screen {
    #[default]
    Graph,
    Workbench,
}

/// Stable frontend target identity. Agent keys are the existing graph keys.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum WorkbenchTarget {
    #[default]
    Session,
    Agent(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum WorkbenchTab {
    #[default]
    Summary,
    Conversation,
    Pty,
    Checks,
    Diff,
}

impl WorkbenchTab {
    /// These tabs use the Overview adapter's layout/follow rules; Conversation
    /// and Diff still have their own records and independent view memory.
    pub(in crate::lean::tui) fn uses_overview(self) -> bool {
        matches!(self, Self::Summary | Self::Conversation | Self::Diff)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NavigationFocus {
    #[default]
    Navigation,
    Graph,
    WorkbenchList,
    WorkbenchContent,
    WorkbenchTerminal,
    Composer,
}

/// Presentation preferences scoped to a session and stable workbench target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkbenchPresentation {
    pub tab: WorkbenchTab,
    pub round: Option<u64>,
    /// Focus remembered for this target; distinct from the current input owner.
    pub focus: NavigationFocus,
    pub split: bool,
    /// Preferred PTY share of the vertical content area, in percent (1..=99).
    pub terminal_percent: u8,
    pub zoomed: bool,
    pub split_before_zoom: bool,
    pub list_visible: bool,
    pub list_requested: bool,
    pub pinned: bool,
    /// Agent CLI shown in the Workbench terminal, independent of content tab.
    pub terminal_owner: Option<String>,
    /// Key events are delivered to the CLI only while this is enabled.
    pub native_input: bool,
}

impl Default for WorkbenchPresentation {
    fn default() -> Self {
        Self {
            tab: WorkbenchTab::Summary,
            round: None,
            focus: NavigationFocus::WorkbenchContent,
            split: false,
            terminal_percent: 50,
            zoomed: false,
            split_before_zoom: false,
            list_visible: true,
            list_requested: false,
            pinned: false,
            terminal_owner: None,
            native_input: false,
        }
    }
}

/// Frontend navigation model; it contains no daemon-owned or persisted data.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NavigationState {
    /// Focus of the graph/chat surface behind Workbench or composer.
    pub background_focus: Focus,
    pub screen: Screen,
    pub target: WorkbenchTarget,
    pub focus: NavigationFocus,
    pub presentations: std::collections::HashMap<WorkbenchTarget, WorkbenchPresentation>,
    pub composer_return: Option<(NavigationFocus, Focus)>,
    pub session_delivery: crate::lean::store::Delivery,
    pub compact_secondary: bool,
    pub work_selection: Option<super::work_units::WorkSelection>,
}

impl NavigationState {
    /// Select the underlying graph/chat surface, preserving its return focus
    /// when a Workbench pane or composer subsequently takes input.
    pub fn set_surface_focus(&mut self, focus: Focus) {
        self.background_focus = focus;
        self.focus = match focus {
            Focus::Chat => NavigationFocus::Navigation,
            Focus::Graph => NavigationFocus::Graph,
        };
    }

    pub fn presentation(&self) -> WorkbenchPresentation {
        self.presentations
            .get(&self.target)
            .cloned()
            .unwrap_or_default()
    }

    pub fn update_presentation(&mut self, update: impl FnOnce(&mut WorkbenchPresentation)) {
        update(self.presentations.entry(self.target.clone()).or_default());
    }

    pub fn zoom(&mut self, zoomed: bool) {
        let presentation = self.presentation();
        let current = presentation.zoomed;
        if zoomed && !current {
            self.update_presentation(|presentation| {
                presentation.split_before_zoom = presentation.split;
            });
        }
        self.update_presentation(|presentation| presentation.zoomed = zoomed);
        if !zoomed {
            self.update_presentation(|presentation| {
                presentation.split = presentation.split_before_zoom;
            });
        }
    }
}

/// Full preserved state of a conversation across switches.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ConversationState {
    pub input: InputBuffer,
    pub editor: Option<Editor>,
    pub sending: bool,
    pub pending_send: Option<String>,
    pub send_request_id: u64,
    pub failed_send: Option<String>,
    pub sending_comment: bool,
    pub pending_comment: Option<Editor>,
    pub comment_request_id: u64,
    pub failed_comment: Option<Editor>,
    pub comment_drafts: std::collections::HashMap<String, String>,
    pub comment_draft_cursors: std::collections::HashMap<String, (usize, Option<u16>)>,
    pub comment_draft_anchors: std::collections::HashMap<String, DiffCommentAnchor>,
    pub selected: String,
    pub relations: Relations,
    pub offset: (u16, u16),
    pub details: Option<Details>,
    pub diff: Option<DiffView>,
    pub plan_view: Option<PlanView>,
    pub review: Option<ReviewScreen>,
    pub scroll: usize,
    pub found: Option<usize>,
    pub task_request_id: u64,
    pub diff_request_id: u64,
    pub navigation: NavigationState,
    pub graph_scope: Scope,
    pub graph_visibility_exception: Option<String>,
    pub graph_collapsed: std::collections::HashSet<String>,
    pub graph_grouping: graph::GroupingMode,
    pub details_scroll_memory: std::collections::HashMap<(String, usize), usize>,
    pub workbench_memory: std::collections::HashMap<(String, WorkbenchTab), (usize, String)>,
    pub details_query_memory: std::collections::HashMap<(String, usize), String>,
    pub graph_viewport: Option<(u16, u16)>,
    graph_follow: super::app::follow::Follow,
    /// Earlier scrolls of this conversation's graph.
    graph_resize_anchors: ResizeAnchors,
    pub flow_editor: Option<flow_editor::FlowEditor>,
    pub recovery_consent: Option<consent::RecoveryConsent>,
    pub graph_link_source: Option<String>,
    pub(in crate::lean::tui) unblock: Option<unblock::Unblock>,
    pub(in crate::lean::tui) graph_filters: Option<graph_filters::FilterMenu>,
    pub graph_expanded: Option<String>,
    pub graph_tab: usize,
    pub graph_card_scroll: usize,
    pub observer: bool,
    /// Latest event known to supersede an earlier completion card.
    completion_history_after: u64,
}

impl ConversationState {
    pub(super) fn capture(app: &App) -> Self {
        let mut state = Self::default();
        state.capture_composer(app);
        state.capture_navigation(app);
        state.capture_overlays(app);
        state.capture_requests(app);
        state
    }

    fn capture_composer(&mut self, app: &App) {
        self.input = app.input.clone();
        self.editor = app.editor.clone();
        self.sending = app.sending;
        self.pending_send = app.pending_send.clone();
        self.send_request_id = app.send_request_id;
        self.failed_send = app.failed_send.clone();
        self.sending_comment = app.sending_comment;
        self.pending_comment = app.pending_comment.clone();
        self.comment_request_id = app.comment_request_id;
        self.failed_comment = app.failed_comment.clone();
        self.comment_drafts = app.comment_drafts.clone();
        self.comment_draft_cursors = app.comment_draft_cursors.clone();
        self.comment_draft_anchors = app.comment_draft_anchors.clone();
    }

    fn capture_navigation(&mut self, app: &App) {
        self.selected = app.selected.clone();
        self.relations = app.relations;
        self.offset = app.offset;
        self.scroll = app.scroll;
        self.found = app.found;
        self.navigation = app.navigation.clone();
        self.graph_scope = app.graph_scope.clone();
        self.graph_visibility_exception = app.graph_visibility_exception.clone();
        self.graph_collapsed = app.graph_collapsed.clone();
        self.graph_grouping = app.graph_grouping;
        self.graph_viewport = app.graph_viewport;
        self.graph_follow = app.graph_follow.clone();
        self.graph_resize_anchors = app.graph_resize_anchors.clone();
        self.graph_expanded = app.graph_expanded.clone();
        self.graph_tab = app.graph_tab;
        self.graph_card_scroll = app.graph_card_scroll;
        self.observer = app.observer;
    }

    fn capture_overlays(&mut self, app: &App) {
        self.details = app.details.clone();
        self.diff = app.diff.clone();
        self.plan_view = app.plan_view.clone();
        self.review = app.review.clone();
        self.flow_editor = app.flow_editor.clone();
        self.graph_link_source = app.graph_link_source.clone();
        self.recovery_consent = app.recovery_consent.clone();
        self.unblock = app.unblock.clone();
        self.graph_filters = app.graph_filters.clone();
    }

    fn capture_requests(&mut self, app: &App) {
        self.task_request_id = app.task_request_id;
        self.diff_request_id = app.diff_request_id;
        self.details_scroll_memory = app.details_scroll_memory.clone();
        self.details_query_memory = app.details_query_memory.clone();
        self.workbench_memory = app.workbench_memory.clone();
        self.completion_history_after = app.view.completion_history_after;
    }

    pub(super) fn restore(&self, app: &mut App) {
        self.restore_composer(app);
        self.restore_navigation(app);
        self.restore_overlays(app);
        self.restore_requests(app);
    }

    /// The agent whose Diff tab this view shows, on the expanded card or in
    /// the Workbench.
    pub(super) fn diff_owner(&self) -> Option<&str> {
        if let Some(card) = &self.graph_expanded {
            return (self.graph_tab == 2).then_some(card);
        }
        match &self.navigation.target {
            WorkbenchTarget::Agent(key)
                if self.navigation.screen == Screen::Workbench
                    && self.navigation.presentation().tab == WorkbenchTab::Diff =>
            {
                Some(key)
            }
            _ => None,
        }
    }

    /// Reopens the overlays of `saved` whose place is free. The Diff is the
    /// content of a tab, so it returns only where this view shows that tab.
    /// The editors, filters and recovery panels share one place: an older one
    /// would take the keys from a newer one.
    pub(super) fn resume_overlays(&mut self, saved: Self) {
        let shown = self.diff_owner();
        if shown.is_some() && shown == saved.diff_owner() {
            self.diff = self.diff.take().or(saved.diff);
        }
        self.plan_view = self.plan_view.take().or(saved.plan_view);
        // A landing only hid the review screen, which kept taking replies.
        match &mut self.review {
            Some(review) => review.visible |= ReviewScreen::on_display(saved.review.as_ref()),
            None => self.review = saved.review,
        }
        if self.editor.is_none()
            && self.flow_editor.is_none()
            && self.graph_filters.is_none()
            && self.recovery_consent.is_none()
            && self.unblock.is_none()
        {
            self.editor = saved.editor;
            self.flow_editor = saved.flow_editor;
            self.graph_filters = saved.graph_filters;
            self.recovery_consent = saved.recovery_consent;
            self.unblock = saved.unblock;
        }
    }

    /// Adds what an earlier landing closed to what this later one is closing.
    pub(super) fn keep_earlier(&mut self, earlier: Self) {
        if self.diff.is_none() {
            self.diff = earlier.diff.clone();
            self.navigation = earlier.navigation.clone();
            self.graph_expanded = earlier.graph_expanded.clone();
            self.graph_tab = earlier.graph_tab;
        }
        self.resume_overlays(earlier);
    }

    fn restore_composer(&self, app: &mut App) {
        app.input = self.input.clone();
        app.editor = self.editor.clone();
        app.sending = self.sending;
        app.pending_send = self.pending_send.clone();
        app.send_request_id = self.send_request_id;
        app.failed_send = self.failed_send.clone();
        app.sending_comment = self.sending_comment;
        app.pending_comment = self.pending_comment.clone();
        app.comment_request_id = self.comment_request_id;
        app.failed_comment = self.failed_comment.clone();
        app.comment_drafts = self.comment_drafts.clone();
        app.comment_draft_cursors = self.comment_draft_cursors.clone();
        app.comment_draft_anchors = self.comment_draft_anchors.clone();
    }

    fn restore_navigation(&self, app: &mut App) {
        app.selected = self.selected.clone();
        app.relations = self.relations;
        app.offset = self.offset;
        app.scroll = self.scroll;
        app.found = self.found;
        app.navigation = self.navigation.clone();
        app.graph_scope = self.graph_scope.clone();
        app.graph_visibility_exception = self.graph_visibility_exception.clone();
        app.graph_collapsed = self.graph_collapsed.clone();
        app.graph_grouping = self.graph_grouping;
        app.graph_viewport = self.graph_viewport;
        app.graph_follow = self.graph_follow.clone();
        app.graph_resize_anchors = self.graph_resize_anchors.clone();
        app.graph_expanded = self.graph_expanded.clone();
        app.graph_tab = self.graph_tab;
        app.graph_card_scroll = self.graph_card_scroll;
        app.graph_anim = None;
        app.graph_anim_anchor = None;
        app.observer = self.observer;
    }

    pub(super) fn restore_overlays(&self, app: &mut App) {
        app.details = self.details.clone();
        app.diff = self.diff.clone();
        app.plan_view = self.plan_view.clone();
        app.review = self.review.clone();
        app.flow_editor = self.flow_editor.clone();
        app.graph_link_source = self.graph_link_source.clone();
        app.recovery_consent = self.recovery_consent.clone();
        app.unblock = self.unblock.clone();
        app.graph_filters = self.graph_filters.clone();
    }

    fn restore_requests(&self, app: &mut App) {
        app.task_request_id = self.task_request_id;
        app.diff_request_id = self.diff_request_id;
        app.details_scroll_memory = self.details_scroll_memory.clone();
        app.details_query_memory = self.details_query_memory.clone();
        app.workbench_memory = self.workbench_memory.clone();
        app.view.completion_history_after = self.completion_history_after;
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::*;

    #[test]
    fn conversation_snapshot_round_trips_target_presentation_and_existing_draft() {
        let mut app = App::test_app();
        app.input = InputBuffer::with_text("draft 👩‍💻 e\u{301}");
        app.navigation.screen = Screen::Workbench;
        app.navigation.target = WorkbenchTarget::Agent("worker:t7".into());
        app.navigation.focus = NavigationFocus::WorkbenchContent;
        app.navigation.update_presentation(|presentation| {
            presentation.tab = WorkbenchTab::Diff;
            presentation.round = Some(3);
            presentation.split = true;
            presentation.pinned = true;
        });
        app.navigation.zoom(true);

        let snapshot = ConversationState::capture(&app);
        app.input = InputBuffer::new();
        app.navigation = NavigationState::default();
        snapshot.restore(&mut app);

        assert_eq!(app.input.text, "draft 👩‍💻 e\u{301}");
        assert_eq!(app.navigation.screen, Screen::Workbench);
        assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchContent);
        let presentation = app.navigation.presentation();
        assert_eq!(presentation.tab, WorkbenchTab::Diff);
        assert_eq!(presentation.round, Some(3));
        assert!(presentation.split && presentation.zoomed && presentation.pinned);
        app.navigation.zoom(false);
        assert!(app.navigation.presentation().split);
    }

    #[test]
    fn snapshot_preserves_current_remembered_and_background_focus_independently() {
        let mut app = App::test_app();
        app.set_focus(Focus::Graph);
        app.navigation.screen = Screen::Workbench;
        app.navigation.target = WorkbenchTarget::Agent("reviewer:t1".into());
        app.navigation.update_presentation(|p| {
            p.focus = NavigationFocus::WorkbenchTerminal;
            p.tab = WorkbenchTab::Checks;
        });
        app.navigation.focus = NavigationFocus::Composer;
        app.workbench_memory.insert(
            ("reviewer:t1".into(), WorkbenchTab::Checks),
            (7, "e\u{301} 👩‍💻".into()),
        );
        let saved = ConversationState::capture(&app);
        app.navigation = NavigationState::default();
        app.workbench_memory.clear();
        saved.restore(&mut app);
        assert_eq!(app.navigation.focus, NavigationFocus::Composer);
        assert_eq!(
            app.navigation.presentation().focus,
            NavigationFocus::WorkbenchTerminal
        );
        assert_eq!(app.navigation.background_focus, Focus::Graph);
        assert_eq!(
            app.workbench_memory[&("reviewer:t1".into(), WorkbenchTab::Checks)],
            (7, "e\u{301} 👩‍💻".into())
        );
    }

    #[test]
    fn presentation_preferences_are_scoped_to_stable_target() {
        let mut nav = NavigationState {
            target: WorkbenchTarget::Agent("worker:t1".into()),
            ..NavigationState::default()
        };
        nav.update_presentation(|p| p.tab = WorkbenchTab::Checks);
        nav.target = WorkbenchTarget::Agent("reviewer:t1".into());
        assert_eq!(nav.presentation().tab, WorkbenchTab::Summary);
        nav.target = WorkbenchTarget::Agent("worker:t1".into());
        assert_eq!(nav.presentation().tab, WorkbenchTab::Checks);
    }

    #[test]
    fn conversation_snapshot_captures_focus_changed_by_pointer_transition() {
        let mut app = App::test_app();
        app.navigation.screen = Screen::Workbench;
        app.navigation.focus = NavigationFocus::WorkbenchContent;
        app.set_focus(Focus::Graph);

        let snapshot = ConversationState::capture(&app);
        app.set_focus(Focus::Chat);
        snapshot.restore(&mut app);

        assert_eq!(app.navigation.background_focus, Focus::Graph);
        assert_eq!(app.navigation.focus, NavigationFocus::Graph);
    }

    #[test]
    fn conversation_snapshot_preserves_workbench_content_focus_opened_from_graph() {
        let mut app = App::test_app();
        app.set_focus(Focus::Graph);
        assert_eq!(app.navigation.background_focus, Focus::Graph);
        app.navigation.screen = Screen::Workbench;
        app.navigation.focus = NavigationFocus::WorkbenchContent;

        let snapshot = ConversationState::capture(&app);
        app.navigation.screen = Screen::Graph;
        app.navigation.focus = NavigationFocus::Graph;
        snapshot.restore(&mut app);

        assert_eq!(app.navigation.screen, Screen::Workbench);
        assert_eq!(app.navigation.focus, NavigationFocus::WorkbenchContent);
        assert_eq!(app.navigation.background_focus, Focus::Graph);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn pending_approval_carries_its_arrival_seq() {
        // The queue orders every kind of decision by one key, so the projected
        // approval must keep the sequence of the event that queued it.
        let mut view = crate::lean::tui::view::View::default();
        view.apply(&serde_json::json!({
            "seq": 17,
            "kind": "approval_requested",
            "payload": {
                "request": "r-17",
                "role": "worker:t1",
                "provider": "codex",
                "summary": "Allow the requested command?",
                "decider": "user",
                "options": [{"id": "allow", "label": "Allow", "decision": "allow_once"}]
            }
        }));
        assert_eq!(view.approvals[0].seq, 17);
        // An event without a sequence keeps the last key the view projected.
        view.apply(&serde_json::json!({
            "kind": "approval_requested",
            "payload": {
                "request": "r-unseen",
                "role": "worker:t1",
                "provider": "codex",
                "summary": "Allow?",
                "decider": "user",
                "options": []
            }
        }));
        assert_eq!(view.approvals[1].seq, 17);
    }
}
