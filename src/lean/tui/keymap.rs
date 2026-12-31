use super::palette::{Command, Help};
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

pub(super) const GLOBAL: [Binding; 23] = [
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
    bind(
        'R',
        Command::CodeReview,
        "code review: quality, security or both",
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
    bind(
        'A',
        Command::Approvals,
        "approvals: you, the orchestrator or automatic",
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

/// Keys that did something in an earlier version: where, which, and what does
/// it now.
const MOVED: &[(&[Help], &str, &str)] = &[
    (
        &[Help::Graph, Help::Details],
        "s",
        "t opens the terminal of the agent, where you write to it",
    ),
    (
        &[Help::Details],
        "LT",
        "t opens the terminal, of an earlier round too, and tries again",
    ),
    (
        &[Help::Graph],
        "eSDl",
        "m opens the menu of the card, which edits the graph",
    ),
    (
        &[Help::Graph],
        "a",
        "To follow the agents, press : and type follow",
    ),
    (
        &[Help::Graph],
        "g",
        "To group the cards, press : and type group",
    ),
    (&[Help::Graph], ",.", "[ and ] turn the pages of a story"),
    (&[Help::Details], ",.", "[ and ] change the round"),
    (
        &[Help::Details],
        "m",
        "The Summary tab shows the task info: press 1",
    ),
    (
        &[Help::Details, Help::Diff],
        "z",
        "To zoom the panel, press : and type zoom",
    ),
    (&[Help::Diff], ",.", "[ and ] change the file"),
    (&[Help::Diff], "f", "b shows or hides the list of files"),
    (&[Help::Diff], "r", "Ctrl+R refreshes the changes"),
    (
        &[Help::Plan],
        "W",
        "To comment on the whole plan, press : and type whole plan",
    ),
    (&[Help::Plan], "V", "Ctrl+S sends your comments for review"),
    (&[Help::Plan, Help::History], "q", "Esc closes this"),
];

/// What replaced a key that does nothing any more on the surface of `help`.
pub(super) fn moved(help: Help, key: KeyEvent) -> Option<&'static str> {
    let ch = plain_char(key)?;
    let mut moved = MOVED.iter();
    let moved = moved.find(|(places, keys, _)| places.contains(&help) && keys.contains(ch));
    moved.map(|(_, _, now)| *now)
}

pub(super) type Keys = &'static [(char, &'static str)];

/// A key means the same wherever it works, so a label two surfaces share is
/// written once.
const COMMENT: (char, &str) = ('c', "comment: agent, check, line or file");
const TERMINAL: (char, &str) = ('t', "terminal (Ctrl+] returns)");
const CHANGES: (char, &str) = ('v', "changes");
const PANEL: (char, &str) = ('b', "side panel: show, hide or focus");
const PREVIOUS: (char, &str) = ('[', "previous round, page, file or plan");
const NEXT: (char, &str) = (']', "next round, page, file or plan");
const RESOLVE: (char, &str) = ('r', "resolve / reopen comment");
const DELETE: (char, &str) = ('d', "delete comment");
const TOP: (char, &str) = ('g', "gg: top");
const BOTTOM: (char, &str) = ('G', "bottom, where a live view follows");

/// The global keys that work on the plan, too.
const fn everywhere(key: char) -> (char, &'static str) {
    let mut index = 0;
    while GLOBAL[index].key != key {
        index += 1;
    }
    (key, GLOBAL[index].label)
}

pub(super) const GRAPH: Keys = &[
    CHANGES,
    TERMINAL,
    COMMENT,
    PANEL,
    ('f', "filters"),
    ('m', "menu of the selected card, also to edit the graph"),
    PREVIOUS,
    NEXT,
    ('z', "fold / unfold card"),
    ('1', "dependencies (or first card tab)"),
    ('2', "review (or second card tab)"),
    ('3', "messages (or third card tab)"),
    ('4', "supervision"),
];

pub(super) const WORKBENCH: Keys = &[
    PANEL,
    ('W', "switch worker / reviewer"),
    ('P', "split view: keep this terminal while you browse"),
    TERMINAL,
    CHANGES,
    RESOLVE,
    DELETE,
    COMMENT,
    PREVIOUS,
    NEXT,
    TOP,
    BOTTOM,
    ('e', "expand all cards"),
];

pub(super) const DIFF: Keys = &[
    COMMENT,
    ('V', "code review of this change"),
    PANEL,
    PREVIOUS,
    NEXT,
];

pub(super) const PLAN: Keys = &[
    ('a', "accept plan"),
    everywhere('x'),
    COMMENT,
    everywhere('M'),
    RESOLVE,
    DELETE,
    ('D', "retire task"),
    PANEL,
    everywhere('J'),
    everywhere('R'),
    everywhere('y'),
    TOP,
    BOTTOM,
    ('j', "down"),
    ('k', "up"),
];

pub(super) const HISTORY: Keys = &[PANEL, PREVIOUS, NEXT, everywhere('?')];

/// Ctrl+Y, which copies also where plain `y` is text.
pub(super) fn copy_chord(key: KeyEvent) -> bool {
    is_chord(key, 'y')
}

/// Ctrl+G, which opens and closes the attention list also where `J` is text.
/// No function key does: a phone has none.
pub(super) fn attention_chord(key: KeyEvent) -> bool {
    is_chord(key, 'g')
}

/// Ctrl+L, which turns the detail pages of the settings editor.
pub(super) fn detail_chord(key: KeyEvent) -> bool {
    is_chord(key, 'l')
}

fn is_chord(key: KeyEvent, letter: char) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char(letter)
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

/// Whether `key` is the letter of `command`.
pub(super) fn names(command: Command, key: &KeyEvent) -> bool {
    global(*key).is_some_and(|binding| binding.command == command)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    const SURFACES: [(Help, Keys); 5] = [
        (Help::Graph, GRAPH),
        (Help::Details, WORKBENCH),
        (Help::Diff, DIFF),
        (Help::Plan, PLAN),
        (Help::History, HISTORY),
    ];

    #[test]
    fn a_key_means_the_same_wherever_it_works() {
        let global = GLOBAL.iter().map(|binding| (binding.key, binding.label));
        let own = SURFACES.iter().flat_map(|(_, keys)| keys.iter().copied());
        let mut meanings: BTreeMap<char, &str> = BTreeMap::new();
        for (key, label) in global.chain(own) {
            let known = *meanings.entry(key).or_insert(label);
            assert_eq!(known, label, "{key:?} has two meanings");
        }
    }

    #[test]
    fn a_key_that_moved_does_nothing_else_where_it_was() {
        for (places, keys, now) in MOVED {
            for key in keys.chars() {
                assert!(
                    !GLOBAL.iter().any(|binding| binding.key == key) || key == 'q',
                    "{key:?}: {now}"
                );
                for (_, own) in SURFACES.iter().filter(|(help, _)| places.contains(help)) {
                    assert!(own.iter().all(|(other, _)| *other != key), "{key:?}: {now}");
                }
            }
        }
    }
}
