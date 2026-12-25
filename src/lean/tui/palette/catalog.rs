pub(super) const SELECTION_HELP: &str =
    "Ctrl+Y           copy selection (drag / double click selects)";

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
    PauseOrContinue,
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
    SelectTeam(crate::lean::tasks::Team),
    OpenRigorPicker,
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
    Attention,
}

pub(super) const COMMANDS: [(Command, &str); 10] = [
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
        "Conversation details (inspector) · Ctrl+T",
    ),
    (
        Command::TakeControl,
        "Take control: steer this conversation from this window",
    ),
    (Command::Projects, "Open projects · Ctrl+G"),
    (Command::SwitchConversation, "Open sessions · Ctrl+O"),
    (Command::NewConversation, "New session · Ctrl+N"),
    (
        Command::ToggleOfficeView,
        "Graph style: switch classic / office (pixel-art agents)",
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
    SlashCommands,
    Rigor,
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
    pub recommendation: Option<(crate::lean::tasks::Team, String)>,
}
