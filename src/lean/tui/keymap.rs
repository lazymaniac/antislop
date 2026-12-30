use super::palette::Command;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Debug, Clone, Copy)]
pub(super) struct Binding {
    pub key: char,
    pub command: Command,
    pub label: &'static str,
}

const fn bind(key: char, command: Command, label: &'static str) -> Binding {
    Binding {
        key,
        command,
        label,
    }
}

pub(super) const GLOBAL: [Binding; 21] = [
    bind(':', Command::Palette, "command palette"),
    bind('?', Command::Help, "help"),
    bind('i', Command::Compose, "write a message"),
    bind('w', Command::ConversationDetails, "Workbench"),
    bind('/', Command::SearchHere, "search here"),
    bind('F', Command::Search, "search conversation history"),
    bind('n', Command::NewConversation, "new session"),
    bind('o', Command::SwitchConversation, "switch session"),
    bind('O', Command::Projects, "open projects"),
    bind(
        'J',
        Command::Attention,
        "attention: jump to what needs you in any session",
    ),
    bind('p', Command::Plan, "open plan"),
    bind('h', Command::Plans, "plan history"),
    bind('I', Command::InterviewQuestion, "answer interview"),
    bind(
        'u',
        Command::TaskActions,
        "agent actions: restart orchestrator/worker or unblock",
    ),
    bind(
        ' ',
        Command::Proceed,
        "next step: pause, continue, resume or answer",
    ),
    bind('X', Command::Cancel, "cancel work (asks first)"),
    bind('x', Command::Reject, "reject proposed plan"),
    bind('C', Command::Config, "configuration"),
    bind(
        'M',
        Command::ChooseAgents,
        "choose the optional agents of this goal",
    ),
    bind('y', Command::Copy, "copy selection (drag or double click)"),
    bind('q', Command::Quit, "quit; daemon work continues"),
];

/// Keys that did something in an earlier version, and what does it now.
const MOVED: [(char, &str); 1] = [('R', "Space resumes a plan")];

/// What replaced a key that does nothing any more.
pub(super) fn moved(key: KeyEvent) -> Option<&'static str> {
    let ch = plain_char(key)?;
    let moved = MOVED.iter().find(|(key, _)| *key == ch);
    moved.map(|(_, now)| *now)
}

pub(super) type Keys = &'static [(char, &'static str)];

pub(super) const GRAPH: Keys = &[
    ('e', "edit task"),
    ('A', "add dependent task"),
    ('S', "split task"),
    ('D', "retire task"),
    ('l', "link dependency"),
    ('s', "steer agent"),
    ('v', "changes"),
    ('t', "terminal"),
    ('c', "comment"),
    ('b', "show / hide inspector"),
    ('g', "grouping (dependencies / state)"),
    ('f', "filters"),
    ('m', "menu of the selected card"),
    ('a', "follow who works; again: the next one"),
    (',', "office: the agent's story, previous page"),
    ('.', "office: the agent's story, next page"),
    ('z', "fold / unfold card"),
    ('1', "dependencies (or first card tab)"),
    ('2', "review (or second card tab)"),
    ('3', "messages (or third card tab)"),
    ('4', "supervision"),
];

pub(super) const WORKBENCH: Keys = &[
    ('b', "show / hide task and agent list"),
    ('W', "switch worker / reviewer"),
    ('P', "pin terminal owner"),
    ('s', "split view"),
    ('z', "zoom panel"),
    ('t', "terminal (Ctrl+] returns)"),
    ('T', "retry terminal attach"),
    ('m', "task info"),
    ('v', "changes"),
    ('r', "resolve / reopen comment"),
    ('d', "delete comment"),
    ('L', "resume earlier round"),
    ('c', "comment"),
    (',', "previous round"),
    ('.', "next round"),
    ('g', "gg: first entry"),
    ('G', "last entry, follow live"),
    ('e', "expand all cards"),
];

pub(super) const DIFF: Keys = &[
    ('c', "comment on line or file"),
    ('V', "code review of this change"),
    ('r', "refresh"),
    ('f', "hide / show file list"),
    ('[', "previous file"),
    (']', "next file"),
];

pub(super) const PLAN: Keys = &[
    ('a', "accept plan"),
    ('x', "reject plan"),
    ('c', "comment on line"),
    ('W', "comment on whole plan"),
    ('V', "submit review"),
    ('M', "optional agents"),
    ('r', "resolve / reopen comment"),
    ('d', "delete comment"),
    ('D', "retire task"),
    ('b', "graph panel"),
    ('J', "attention: jump to what needs you in any session"),
    ('y', "copy selection (drag or double click)"),
    ('g', "gg: top"),
    ('G', "bottom"),
    ('j', "down"),
    ('k', "up"),
];

pub(super) const HISTORY: Keys = &[
    ('b', "graph panel"),
    ('[', "older plan"),
    (']', "newer plan"),
    ('?', "help"),
    ('q', "close"),
];

/// Ctrl+Y, which copies also where plain `y` is text.
pub(super) fn copy_chord(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('y')
}

pub(super) fn plain_char(key: KeyEvent) -> Option<char> {
    match key.code {
        KeyCode::Char(ch)
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            Some(ch)
        }
        _ => None,
    }
}

pub(super) fn global(key: KeyEvent) -> Option<&'static Binding> {
    let ch = plain_char(key)?;
    GLOBAL.iter().find(|binding| binding.key == ch)
}

pub(super) fn name(key: char) -> String {
    match key {
        ' ' => "space".into(),
        key => key.into(),
    }
}

pub(super) fn key_of(command: Command) -> Option<String> {
    GLOBAL
        .iter()
        .find(|binding| binding.command == command)
        .map(|binding| name(binding.key))
}
