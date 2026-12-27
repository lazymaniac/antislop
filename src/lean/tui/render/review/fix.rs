//! The Fix tab: the marked findings with their button, then the fixes that
//! were started, as one scrolling list. An opened finding takes its place.

mod row;
mod text;

use super::super::super::review::{FixButton, FixLine, Held, Hit, ReviewScreen};
use super::super::super::theme::Theme;
use super::super::super::view::wrap;
use super::super::super::*;
use super::detail;
use super::findings::{draw_notice, notice};
use super::list::in_view;
use unicode_width::UnicodeWidthStr;

pub(super) fn draw_fix(frame: &mut Frame, area: Rect, screen: &mut ReviewScreen, theme: &Theme) {
    let Held::Review(review) = &screen.held else {
        return;
    };
    // An unread list says why it could not be read itself.
    let listing = &screen.findings.listing;
    let stale = listing.failed.as_ref().filter(|_| listing.loaded);
    let stale = stale.map(|reason| format!("✗ {reason}"));
    let notice = notice(frame.area(), stale, review);
    let [under, body] = Layout::vertical([
        Constraint::Length(u16::from(notice.is_some())),
        Constraint::Min(0),
    ])
    .areas(area);
    draw_notice(frame, under, notice.as_deref().unwrap_or_default(), theme);
    let opened = screen.fix.detail.open;
    match screen.finding_at_cursor().filter(|_| opened).cloned() {
        Some(finding) => detail::draw_opened(frame, body, screen, &finding, theme),
        None => draw_list(frame, body, screen, theme),
    }
}

/// One drawn row: its line and, unless that is a finding, its text.
struct Slot {
    line: usize,
    /// The first row of its line, which the cursor marks.
    first: bool,
    text: Option<(String, Style)>,
}

fn draw_list(frame: &mut Frame, area: Rect, screen: &mut ReviewScreen, theme: &Theme) {
    let lines = screen.fix_lines();
    let at = screen.fix_cursor(&lines);
    let width = usize::from(area.width);
    let mut head = slots(screen, &lines, width, theme);
    let height = usize::from(area.height);
    let body = head.split_off(pinned(&lines, &head, height));
    screen.fix.height = height - head.len();
    screen.fix.top = top(screen, &lines, &body, at);
    if let Some(at) = at {
        screen.remember_fix_line(at);
    }
    let scrolled = body.iter().skip(screen.fix.top).take(screen.fix.height);
    let shown: Vec<&Slot> = head.iter().chain(scrolled).collect();
    screen.hits.extend(button_hit(screen, area, &lines, &shown));
    let drawn: Vec<Line> = shown
        .into_iter()
        .map(|slot| {
            let cursor = slot.first && at == Some(slot.line);
            let current = cursor && screen.is_stop(lines[slot.line]);
            drawn_row(screen, slot, lines[slot.line], (current, width), theme)
        })
        .collect();
    frame.render_widget(Paragraph::new(drawn), area);
}

/// How many first rows stay while the list scrolls: the counts and the rigor,
/// which Enter on the button goes by. A low terminal scrolls them too.
fn pinned(lines: &[FixLine], slots: &[Slot], height: usize) -> usize {
    let counted = |slot: &&Slot| matches!(lines[slot.line], FixLine::Summary(_) | FixLine::Rigor);
    let head = slots.iter().take_while(counted).count();
    if height >= head + 3 { head } else { 0 }
}

/// Only the offered button takes a click, on its own columns.
fn button_hit(
    screen: &ReviewScreen,
    area: Rect,
    lines: &[FixLine],
    shown: &[&Slot],
) -> Option<(Rect, Hit)> {
    let FixButton::Offer(_) = screen.fix_button() else {
        return None;
    };
    let button = |slot: &Slot| slot.first && lines[slot.line] == FixLine::Button;
    let (y, slot) = (area.y..).zip(shown).find(|(_, slot)| button(slot))?;
    let (text, _) = slot.text.as_ref()?;
    let hit = Rect::new(area.x + 1, y, text.width() as u16, 1);
    Some((hit.intersection(area), Hit::CreateFix))
}

/// Findings are formatted only when drawn, but for what takes rows under
/// them.
fn slots(screen: &ReviewScreen, lines: &[FixLine], width: usize, theme: &Theme) -> Vec<Slot> {
    let mut slots = Vec::new();
    for (line, &kind) in lines.iter().enumerate() {
        if let FixLine::Marked(_) | FixLine::Started(_) = kind {
            slots.extend(finding_slots(screen, (line, kind), width, theme));
            continue;
        }
        let room = width.saturating_sub(1).max(1);
        let texts = text::texts(screen, kind, width, theme);
        let rows = texts.into_iter().flat_map(|(text, style)| {
            let rows = wrap(&theme.chrome(&text), room).into_iter();
            rows.map(move |row| (row, style))
        });
        slots.extend(rows.enumerate().map(|(at, text)| Slot {
            line,
            first: at == 0,
            text: Some(text),
        }));
    }
    slots
}

/// The finding's own row and those under it.
fn finding_slots(
    screen: &ReviewScreen,
    (line, kind): (usize, FixLine),
    width: usize,
    theme: &Theme,
) -> impl Iterator<Item = Slot> + use<> {
    let finding = Slot {
        line,
        first: true,
        text: None,
    };
    let style = theme.dim();
    let below = row::text_under(screen, kind, width, theme).into_iter();
    let below = below.map(move |text| Slot {
        line,
        first: false,
        text: Some((text, style)),
    });
    std::iter::once(finding).chain(below)
}

/// The first row to draw: the cursor's row is in view, with the text that
/// follows it, and the first stop shows what is above it. Scrolling past the
/// cursor holds.
fn top(screen: &ReviewScreen, lines: &[FixLine], slots: &[Slot], at: Option<usize>) -> usize {
    let height = screen.fix.height;
    let last = slots.len().saturating_sub(height);
    let Some(at) = at.filter(|_| !screen.fix.free) else {
        return screen.fix.top.min(last);
    };
    let cursor = slots.iter().position(|slot| slot.line == at).unwrap_or(0);
    let next = slots
        .iter()
        .position(|slot| slot.line > at && screen.is_stop(lines[slot.line]));
    let through = next.unwrap_or(slots.len()).saturating_sub(1);
    let first = !lines[..at].iter().any(|&line| screen.is_stop(line));
    if first && cursor < height {
        return 0;
    }
    in_view(screen.fix.top, through, height, slots.len()).min(cursor)
}

fn drawn_row(
    screen: &ReviewScreen,
    slot: &Slot,
    line: FixLine,
    (current, width): (bool, usize),
    theme: &Theme,
) -> Line<'static> {
    let (text, style) = match &slot.text {
        Some((text, style)) => (text.clone(), *style),
        None => {
            let room = width.saturating_sub(1);
            (row::finding_row(screen, line, room, theme), theme.text())
        }
    };
    let marker = if current {
        theme.chrome("▸")
    } else {
        " ".into()
    };
    let text = theme.fit(&(marker + &text), width);
    if !current {
        return Line::styled(text, style);
    }
    let pad = " ".repeat(width.saturating_sub(text.width()));
    Line::styled(text + &pad, theme.selected())
}
