//! The last row of a full-screen panel: the keys that work there, each of which
//! a tap on its hint presses, too.

use super::super::graph::Scenery;
use super::super::theme::Theme;
use super::super::*;
use unicode_width::UnicodeWidthStr;

/// A key and where a tap presses it.
pub(super) type Pressed = (Rect, KeyCode, KeyModifiers);

/// Returns the keys that a tap presses; none while the panel is `held`.
pub(super) fn draw_keys(
    frame: &mut Frame,
    area: Rect,
    (hint, held): (&str, bool),
    scenery: &mut Scenery,
    theme: &Theme,
) -> Vec<Pressed> {
    let line = keys_apart(hint, theme);
    frame.render_widget(Paragraph::new(line).style(theme.bar()), area);
    let mut pressed = Vec::new();
    let dot = theme.chrome(DOT).width() as u16;
    let mut x = area.x;
    for part in hint.split(DOT) {
        let shown = theme.chrome(part);
        let place = Rect::new(x, area.y, shown.width() as u16, 1);
        // Lets the office look show the key as one of a keyboard.
        scenery.name_key(place, &shown);
        if !held {
            pressed.extend(pressed_by(part, place.intersection(area), theme));
        }
        x = place.right() + dot;
    }
    pressed
}

/// The keys that `hint` in `area` names. Of two, as in `←/→ finding`, the last
/// one takes the words behind them too.
fn pressed_by(hint: &str, area: Rect, theme: &Theme) -> Vec<Pressed> {
    let named = hint.split(' ').next().unwrap_or_default();
    let names: Vec<&str> = match named.len() {
        1 => vec![named],
        _ => named.split('/').collect(),
    };
    let mut pressed = Vec::new();
    let mut x = area.x;
    for (at, name) in names.iter().enumerate() {
        let next = match at + 1 == names.len() {
            true => area.right(),
            false => x + theme.chrome(name).width() as u16 + 1,
        };
        let place = Rect::new(x, area.y, next.saturating_sub(x), 1);
        let key = key_named(name);
        pressed.extend(key.map(|(code, modifiers)| (place.intersection(area), code, modifiers)));
        x = next;
    }
    pressed
}

/// The key that a hint calls `name`; `None` for a range such as `1-3`.
fn key_named(name: &str) -> Option<(KeyCode, KeyModifiers)> {
    let letter = |name: &str| {
        let mut letters = name.chars();
        letters.next().filter(|_| letters.next().is_none())
    };
    if let Some(name) = name.strip_prefix("ctrl+") {
        let code = KeyCode::Char(letter(name)?);
        return Some((code, KeyModifiers::CONTROL));
    }
    let code = match name.to_ascii_lowercase().as_str() {
        "enter" => KeyCode::Enter,
        "esc" => KeyCode::Esc,
        "tab" => KeyCode::Tab,
        "space" => KeyCode::Char(' '),
        "↑" => KeyCode::Up,
        "↓" => KeyCode::Down,
        "←" => KeyCode::Left,
        "→" => KeyCode::Right,
        _ => KeyCode::Char(letter(name)?),
    };
    Some((code, KeyModifiers::NONE))
}

/// The keys stand out from what they do.
fn keys_apart(hint: &str, theme: &Theme) -> Line<'static> {
    let mut spans = Vec::new();
    for (at, part) in hint.split(DOT).enumerate() {
        if at > 0 {
            spans.push(Span::styled(theme.chrome(DOT), theme.dim()));
        }
        let key = part.find(' ').unwrap_or(part.len());
        let (key, meaning) = part.split_at(key);
        spans.push(Span::styled(theme.chrome(key), theme.accent()));
        spans.push(Span::styled(theme.chrome(meaning), theme.dim()));
    }
    Line::from(spans)
}

/// Between two keys.
const DOT: &str = " · ";
