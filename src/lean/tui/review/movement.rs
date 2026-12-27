//! The keys that move in the lists, texts and menus of every tab.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

/// Ctrl and Alt make another key of a letter that a tab uses.
pub(super) fn is_chord(key: KeyEvent) -> bool {
    let chord = KeyModifiers::CONTROL | KeyModifiers::ALT;
    key.modifiers.intersects(chord)
}

/// How many lines a movement key goes in a tab that shows `height` of them;
/// `None` for any other key.
pub(super) fn travel(code: KeyCode, height: usize) -> Option<isize> {
    let page = isize::try_from(height.max(1)).unwrap_or(isize::MAX);
    match code {
        KeyCode::Up | KeyCode::Char('k') => Some(-1),
        KeyCode::Down | KeyCode::Char('j') => Some(1),
        KeyCode::PageUp => Some(-page),
        KeyCode::PageDown => Some(page),
        KeyCode::Home => Some(isize::MIN),
        KeyCode::End => Some(isize::MAX),
        _ => None,
    }
}

/// The next cursor in a menu of `count` choices.
pub(super) fn stepped(cursor: usize, count: usize, down: bool) -> usize {
    match down {
        true => (cursor + 1).min(count.saturating_sub(1)),
        false => cursor.saturating_sub(1),
    }
}
