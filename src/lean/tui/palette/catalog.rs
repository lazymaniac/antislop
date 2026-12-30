use ratatui::layout::Rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    InterviewQuestion,
    Config,
    Reject,
    Plan,
    Plans,
    Resume,
    Cancel,
    Pause,
    Continue,
    /// Whatever takes the session on: pause, resume, or what waits for the user.
    Proceed,
    RestartOrchestrator,
    NewConversation,
    SwitchConversation,
    Find,
    Search,
    Details,
    Diff,
    Comment,
    Filter,
    Help,
    Quit,
    AddressMessage,
    ConversationDetails,
    Projects,
    TaskActions,
    ApprovalsSupervised,
    ApprovalsAutonomous,
    ApprovalsAutomatic,
    TakeControl,
    ChooseAgents,
    EditTask,
    AddDependentTask,
    SplitTask,
    HoldTask,
    RetireTask,
    SteerAgent,
    AcceptPlan,
    DirectExecute,
    LinkTask,
    ToggleOfficeView,
    /// Tells what happened while the user was away once more.
    WhileAway,
    ToggleNotifications,
    /// Between the finest pixels and those that every font has.
    ToggleFinePixels,
    CodeReview,
    SecurityReview,
    /// Goes to the next agent who needs the user or works, or of one kind.
    FocusNext(Option<crate::lean::tui::graph::Attention>),
    /// Orders the cards by their dependencies or by their state.
    GroupGraph,
    CommentPlan,
    SplitView,
    ZoomPanel,
    Palette,
    Compose,
    SearchHere,
    Copy,
    Attention,
}

pub(super) const COMMANDS: [(Command, &str); 14] = [
    (
        Command::ApprovalsSupervised,
        "Approvals: you decide what agents may do",
    ),
    (
        Command::ApprovalsAutonomous,
        "Approvals: the orchestrator decides, you can overrule",
    ),
    (
        Command::ApprovalsAutomatic,
        "Approvals: automatic one-time permissions",
    ),
    (
        Command::ConversationDetails,
        "Conversation details (inspector)",
    ),
    (
        Command::CodeReview,
        "Code review: look for quality, security or both",
    ),
    (
        Command::TakeControl,
        "Take control: steer this conversation from this window",
    ),
    (Command::Projects, "Open projects"),
    (Command::SwitchConversation, "Open sessions"),
    (Command::NewConversation, "New session"),
    (
        Command::ToggleOfficeView,
        "Graph style: switch classic / office (pixel-art agents)",
    ),
    (
        Command::ToggleFinePixels,
        "Pixels: switch fine / coarse (every font shows the coarse ones)",
    ),
    (
        Command::WhileAway,
        "While you were away: what happened in this session",
    ),
    (
        Command::ToggleNotifications,
        "Notifications: switch on / off (when something waits for you)",
    ),
    (
        Command::Attention,
        "Attention: what needs you in every session · F9",
    ),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectItem {
    pub path: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationItem {
    pub id: String,
    pub project: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Run(Command),
    /// Select this graph node.
    Select(String),
    /// Show this entry of the conversation.
    Show(usize),
    /// Switch to another conversation.
    SwitchConversation {
        id: String,
        project: String,
    },
    /// Address a message to a recipient.
    Address(String),
    /// Open this project (a directory) or switch to it.
    OpenProject(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Commands,
    Agents,
    History,
    Conversations,
    Recipients,
    Projects,
}

/// What the last painted frame showed, so a pointer event resolves against
/// the rows on screen. Holds only the visible window, never the whole list.
#[derive(Debug)]
pub(super) struct DrawnItems {
    /// The picker box.
    pub(super) area: Rect,
    /// The cells covered by painted item rows, excluding headers and footer.
    pub(super) rows: Rect,
    /// Index in the filtered list of the first painted row.
    pub(super) start: usize,
    /// Length of the filtered list that was drawn.
    pub(super) count: usize,
    pub(super) query: String,
    /// Whether the status header was present.
    pub(super) status: bool,
    /// The action of each painted row, top to bottom.
    pub(super) actions: Vec<Action>,
}

#[derive(Debug)]
pub struct Picker {
    pub status: Option<String>,
    pub kind: Kind,
    pub query: String,
    pub selected: usize,
    pub conversations: Vec<ConversationItem>,
    pub(in crate::lean::tui) current_conversation: Option<Action>,
    pub projects: Vec<ProjectItem>,
    pub confirm_delete: bool,
    pub delete_target: Option<ConversationItem>,
    /// The confirmation also gives up work that is saved nowhere else.
    pub discard_work: bool,
    pub(super) drawn: Option<DrawnItems>,
}
