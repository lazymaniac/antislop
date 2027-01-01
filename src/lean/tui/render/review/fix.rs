//! The Fix tab: the marked findings with their button, then the fixes that
//! were started, as one scrolling list. An opened finding takes its place.

mod rounds;
mod row;
mod text;

use super::super::super::review::{FixButton, FixLine, Held, Hit, ReviewScreen};
use super::super::super::theme::Theme;
use super::super::super::view::wrap;
use super::super::super::*;
use super::detail;
use super::findings::{draw_notice, notice};
use super::list::{Hits, in_view, line_hits};
use super::roomy;
use super::text::{cut, marker};
use std::iter;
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
    if roomy(frame.area()) {
        head = with_free_rows(head, &lines);
    }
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
    screen.hits.extend(finding_hits(area, &lines, &shown));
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

/// A free row above each part of the list.
fn with_free_rows(slots: Vec<Slot>, lines: &[FixLine]) -> Vec<Slot> {
    let mut spaced: Vec<Slot> = Vec::new();
    for slot in slots {
        let part = matches!(
            lines[slot.line],
            FixLine::Heading(..) | FixLine::Refused | FixLine::Button
        );
        let above = spaced.last().map(|above| above.line);
        if part && slot.first && above.is_some_and(|above| lines[above] != FixLine::Blank) {
            spaced.push(Slot {
                line: slot.line,
                first: false,
                text: Some((String::new(), Style::default())),
            });
        }
        spaced.push(slot);
    }
    spaced
}

/// How many first rows stay while the list scrolls: the counts and the agents,
/// which Enter on the button goes by. A low terminal scrolls them too.
fn pinned(lines: &[FixLine], slots: &[Slot], height: usize) -> usize {
    let counted = |slot: &&Slot| matches!(lines[slot.line], FixLine::Summary(_) | FixLine::Agents);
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
    let (FixButton::Offer(_) | FixButton::Queue(_)) = screen.fix_button() else {
        return None;
    };
    let button = |slot: &Slot| slot.first && lines[slot.line] == FixLine::Button;
    let (y, slot) = (area.y..).zip(shown).find(|(_, slot)| button(slot))?;
    let (text, _) = slot.text.as_ref()?;
    let hit = Rect::new(area.x + 1, y, text.width() as u16, 1);
    Some((hit.intersection(area), Hit::CreateFix))
}

/// The checkbox of each marked finding, then the rows of every finding.
fn finding_hits(area: Rect, lines: &[FixLine], shown: &[&Slot]) -> Hits {
    let width = row::mark_width(area.width);
    let marked = |slot: &Slot| slot.first && matches!(lines[slot.line], FixLine::Marked(_));
    let marks = (area.y..).zip(shown).filter(|(_, slot)| marked(slot));
    let marks = marks.map(|(y, slot)| {
        let mark = Rect::new(area.x, y, width, 1);
        (mark.intersection(area), Hit::Mark(slot.line))
    });
    let finding = |slot: &&Slot| {
        let line = lines[slot.line];
        let tapped = matches!(
            line,
            FixLine::Marked(_) | FixLine::Started(_) | FixLine::Bulk(..)
        );
        tapped.then_some(slot.line)
    };
    let rows: Vec<Option<usize>> = shown.iter().map(finding).collect();
    marks.chain(line_hits(area, &rows, |_| None)).collect()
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
    iter::once(finding).chain(below)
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
    let size = (height, slots.len());
    in_view(screen.fix.top, through, size, |_| false).min(cursor)
}

fn drawn_row(
    screen: &ReviewScreen,
    slot: &Slot,
    line: FixLine,
    (current, width): (bool, usize),
    theme: &Theme,
) -> Line<'static> {
    let start = Span::styled(marker(current, theme), theme.accent());
    let button = slot.first && line == FixLine::Button;
    let spans = match &slot.text {
        Some((text, style)) if button || !current => {
            vec![start, Span::styled(text.clone(), *style)]
        }
        Some((text, _)) => vec![start, Span::raw(text.clone())],
        None => {
            let mut spans = row::finding_row(screen, line, width.saturating_sub(1), theme);
            spans.insert(0, start);
            spans
        }
    };
    let filled = current && !button;
    let (mut spans, used) = cut(spans, width, theme);
    if filled {
        spans.push(Span::raw(" ".repeat(width - used)));
    }
    let style = match filled {
        true => theme.selected(),
        false => theme.text(),
    };
    Line::from(spans).style(style)
}
