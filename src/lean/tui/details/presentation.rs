pub use super::checks::{CheckRow, check_rows};
use super::*;
use unicode_width::UnicodeWidthStr;

/// The widest hint that fits beside the tab numbers; a view without rounds
/// does not offer to switch them, nor the conversation a session to show.
pub fn details_footer_hint_for(key: &str, tab: usize, width: usize) -> String {
    let numbers = match width >= 45 {
        true => format!("1–{} / ", tabs_for(key).len()),
        false => String::new(),
    };
    footer_hint_for(key, &numbers, width, |width| {
        details_footer_hint(tab, width)
    })
}

fn footer_hint_for(
    key: &str,
    prefix: &str,
    width: usize,
    hint: impl Fn(usize) -> &'static str,
) -> String {
    let room = width.saturating_sub(UnicodeWidthStr::width(prefix));
    let rounds = key.contains(':') || planning_specialist(key).is_some();
    let shown = |width: usize| {
        let mut hint = hint(width).to_owned();
        if !rounds {
            hint = hint.replace(",/. rounds · ", "");
        }
        if key == "conversation" {
            hint = hint.replace("m dashboard · ", "").replace("m info · ", "");
        }
        hint
    };
    let controls = [usize::MAX, 94, 89, 79, 64, 44]
        .into_iter()
        .map(shown)
        .find(|hint| UnicodeWidthStr::width(hint.as_str()) <= room)
        .unwrap_or_else(|| shown(0));
    format!("{prefix}{controls}")
}

impl Details {
    pub(in crate::lean::tui) fn footer_hint(&self, width: usize) -> String {
        // The legacy facade alone translates its integer selection. Workbench
        // content dispatches directly on the same typed tab as navigation.
        match self.workbench_tab {
            // The row of tabs above shows the number of each.
            Some(tab) => footer_hint_for(&self.key, "", width, |width| match tab {
                crate::lean::tui::WorkbenchTab::Summary if self.shows_checks() => {
                    checks_hint(width)
                }
                crate::lean::tui::WorkbenchTab::Summary if self.shows_findings() => {
                    findings_hint(width)
                }
                crate::lean::tui::WorkbenchTab::Summary if self.is_workbench_summary() => {
                    content_hint(width)
                }
                crate::lean::tui::WorkbenchTab::Checks => checks_hint(width),
                crate::lean::tui::WorkbenchTab::Conversation => content_hint(width),
                _ => overview_hint(width),
            }),
            None => details_footer_hint_for(&self.key, self.tab, width),
        }
    }
}

pub fn details_footer_hint(tab: usize, width: usize) -> &'static str {
    match tab {
        tab if is_overview(tab) => overview_hint(width),
        CHECKS => checks_hint(width),
        _ => content_hint(width),
    }
}

fn overview_hint(width: usize) -> &'static str {
    match width {
        90.. => {
            "Shift+←/→ tabs · ,/. rounds · ↑/↓ PgUp/PgDn · gg/G top/live · m dashboard · / search · c comment · Esc back"
        }
        65..=89 => {
            "Shift+←/→ tabs · ,/. rounds · ↑/↓ scroll · gg/G top/live · m dashboard · / search · Esc back"
        }
        45..=64 => "Shift+←/→ tabs · ,/. rounds · gg/G top/live · m dashboard · Esc",
        _ => "gg/G · m info · Esc back",
    }
}

fn checks_hint(width: usize) -> &'static str {
    match width {
        80.. => {
            "Shift+←/→ tabs · ,/. rounds · ↑/↓ select check · c comment on check · / search · Shift+→ changes · ? help · Esc back"
        }
        45..=79 => "Shift+←/→ tabs · ,/. rounds · ↑/↓ select · c comment · Esc",
        _ => "c com · Esc back",
    }
}

fn findings_hint(width: usize) -> &'static str {
    match width {
        80.. => {
            "Shift+←/→ tabs · ↑/↓ select finding · Enter open in code review · / search · ? help · Esc back"
        }
        45..=79 => "Shift+←/→ tabs · ↑/↓ select · Enter open · Esc",
        _ => "↑/↓ · Enter · Esc back",
    }
}

fn content_hint(width: usize) -> &'static str {
    match width {
        90.. => {
            "Shift+←/→ tabs · ,/. rounds · ↑/↓ PgUp/PgDn · gg/G top/end · / search · c comment · Shift+→ changes · Esc back"
        }
        65..=89 => "Shift+←/→ tabs · ,/. rounds · ↑/↓ scroll · gg/G top/end · / search · Esc back",
        45..=64 => "Shift+←/→ tabs · ,/. rounds · gg/G top/end · Esc",
        _ => "gg/G · ↑/↓ · Esc back",
    }
}

pub fn format_tabs<'a>(agent_key: &str, active_tab: usize, max_width: usize) -> Line<'a> {
    let tabs = TabStrip::new(agent_key, active_tab);
    if tabs.full_width() <= max_width {
        tabs.full()
    } else {
        tabs.narrow(max_width)
    }
}

struct TabStrip<'a> {
    key: &'a str,
    agent: String,
    visible: Vec<usize>,
    active: usize,
}

impl<'a> TabStrip<'a> {
    fn new(key: &'a str, active_tab: usize) -> Self {
        let agent = match key.split_once(':') {
            Some(("worker" | "reviewer", id)) => format!(" {id} "),
            _ => format!(" {} ", agent_name(key)),
        };
        let visible = tabs_for(key);
        let active = visible
            .iter()
            .position(|tab| *tab == active_tab)
            .unwrap_or(0);
        Self {
            key,
            agent,
            visible,
            active,
        }
    }

    fn name(&self, index: usize) -> &'static str {
        tab_name(self.key, self.visible[index])
    }

    fn full_width(&self) -> usize {
        self.agent.len()
            + (0..self.visible.len())
                .map(|index| self.name(index).len() + if index == self.active { 4 } else { 3 })
                .sum::<usize>()
    }

    fn agent_span(&self) -> Span<'static> {
        Span::styled(
            self.agent.clone(),
            Style::default().add_modifier(Modifier::BOLD),
        )
    }

    fn full(&self) -> Line<'static> {
        let mut spans = vec![self.agent_span()];
        for index in 0..self.visible.len() {
            spans.push(Span::raw(" "));
            spans.push(self.tab_span(index, false));
        }
        Line::from(spans)
    }

    fn narrow(&self, max_width: usize) -> Line<'static> {
        let (left, right) = self.window(max_width);
        let mut spans = vec![self.agent_span()];
        if left > 0 {
            spans.push(Span::styled("◀ ", dim()));
        }
        spans.extend((left..=right).map(|index| self.tab_span(index, true)));
        if right + 1 < self.visible.len() {
            spans.push(Span::styled("▶", dim()));
        }
        Line::from(spans)
    }

    fn window(&self, max_width: usize) -> (usize, usize) {
        let (mut left, mut right) = (self.active, self.active);
        let mut width = self.agent.len() + self.name(self.active).len() + 4;
        while left > 0 || right + 1 < self.visible.len() {
            let changed = self.extend_right(&mut right, &mut width, max_width)
                | self.extend_left(&mut left, &mut width, max_width);
            if !changed {
                break;
            }
        }
        (left, right)
    }

    fn extend_right(&self, right: &mut usize, width: &mut usize, max: usize) -> bool {
        if *right + 1 >= self.visible.len() {
            return false;
        }
        let extra = self.name(*right + 1).len() + 5;
        if *width + extra > max {
            return false;
        }
        *right += 1;
        *width += extra;
        true
    }

    fn extend_left(&self, left: &mut usize, width: &mut usize, max: usize) -> bool {
        if *left == 0 {
            return false;
        }
        let extra = self.name(*left - 1).len() + 5;
        if *width + extra > max {
            return false;
        }
        *left -= 1;
        *width += extra;
        true
    }

    fn tab_span(&self, index: usize, narrow: bool) -> Span<'static> {
        if index == self.active {
            let label = if narrow {
                format!("[{}] ", self.name(index))
            } else {
                format!("[{}]", self.name(index))
            };
            Span::styled(
                label,
                Style::default()
                    .fg(super::super::theme::ayu::YELLOW)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            let label = if narrow {
                format!("{} ", self.name(index))
            } else {
                format!(" {} ", self.name(index))
            };
            Span::styled(label, dim())
        }
    }
}
