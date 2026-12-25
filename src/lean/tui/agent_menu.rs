//! The menu of one work card, as the dialogue of an adventure game: who works
//! on it, how it goes, and everything the user can do about it. An entry runs
//! the command its key runs on the graph; the menu adds no second way.

use super::graph::{Resident, resident};
use super::theme::Theme;
use super::view::{View, clean, clean_line};
use super::work_units::{WorkUnit, WorkUnitId, WorkUnits};
use super::{App, decision_queue, unblock};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    /// What this key does on the graph.
    Key(KeyCode),
    Hold,
    /// Answers the dialog `request` of the agent's CLI.
    Approve {
        request: String,
        choice: String,
    },
    /// Moves on to the question in the dock.
    Answer,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    key: &'static str,
    label: String,
    action: Action,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Group {
    title: &'static str,
    entries: Vec<Entry>,
}

/// The open menu.
#[derive(Debug, Clone)]
pub(super) struct AgentMenu {
    card: String,
    cursor: usize,
    /// The scene tick at which it opened: people talk from then on.
    since: u64,
    /// Where the menu and each entry were drawn, for the pointer.
    area: Rect,
    rows: Vec<(usize, Rect)>,
}

/// Rows of the menu where there is room for them.
const HEIGHT: u16 = 17;
/// Columns of a group of entries.
const COLUMN: u16 = 28;

fn entry(key: &'static str, label: &str, code: KeyCode) -> Entry {
    Entry {
        key,
        label: label.into(),
        action: Action::Key(code),
    }
}

/// Everything that can be done about `unit` right now, the urgent first.
fn groups(view: &View, unit: &WorkUnit) -> Vec<Group> {
    let mut groups = Vec::new();
    let mut decide = Vec::new();
    for approval in unit.approvals_awaiting_user(view).take(1) {
        decide.extend(approval.options.iter().map(|(id, label, _)| Entry {
            key: "⏎",
            label: clean_line(label),
            action: Action::Approve {
                request: approval.request.clone(),
                choice: id.clone(),
            },
        }));
    }
    if decide.is_empty() && unit.decisions(view) > 0 {
        decide.push(Entry {
            key: "⏎",
            label: "Answer the question".into(),
            action: Action::Answer,
        });
    }
    let row = |stage: &str| {
        let (id, _) = crate::lean::task_role(stage)?;
        view.tasks.iter().find(|task| task.id == id)
    };
    let task = unit.task.as_deref();
    let task = task.and_then(|id| view.tasks.iter().find(|task| task.id == id));
    let stage = unit.active_stage(view).id.0.as_str();
    let stopped = row(stage).is_some_and(|task| unblock::is_blocked(&task.status))
        || unit.id == WorkUnitId::FinalAudit && view.audit_retryable();
    let mut push = |title, entries: Vec<Entry>| {
        if !entries.is_empty() {
            groups.push(Group { title, entries });
        }
    };
    push("DECIDE", decide);
    if stopped {
        push(
            "FIX",
            vec![entry("u", "Unblock or restart", KeyCode::Char('u'))],
        );
    }
    let mut agent = vec![entry("t", "Terminal", KeyCode::Char('t'))];
    if task.is_some_and(|task| task.change_kind.has_delivery()) {
        agent.push(entry("v", "Changes", KeyCode::Char('v')));
    }
    agent.extend([
        entry("s", "Message the agent", KeyCode::Char('s')),
        entry("c", "Comment", KeyCode::Char('c')),
        entry("⏎", "Open in Workbench", KeyCode::Enter),
    ]);
    push("AGENT", agent);
    if let Some(task) = task {
        let held = view
            .task_meta
            .get(&task.id)
            .is_some_and(|meta| meta.deferred);
        push(
            "GRAPH",
            vec![
                entry("e", "Edit task", KeyCode::Char('e')),
                entry("A", "Add dependent task", KeyCode::Char('A')),
                entry("S", "Split task", KeyCode::Char('S')),
                entry("l", "Link / unlink", KeyCode::Char('l')),
                Entry {
                    key: "H",
                    label: if held { "Release" } else { "Hold" }.into(),
                    action: Action::Hold,
                },
                entry("D", "Retire task", KeyCode::Char('D')),
            ],
        );
    }
    groups
}

/// Every known check of the unit's task: its sign, its text and its state.
fn checks(view: &View, unit: &WorkUnit, theme: &Theme) -> Vec<(String, String, &'static str)> {
    let Some(id) = unit.task.as_deref() else {
        return Vec::new();
    };
    let known = view.review_checks.get(id);
    let mut texts: Vec<(String, String)> = Vec::new();
    if let Some(meta) = view.task_meta.get(id) {
        texts.extend(meta.acceptance_criteria.iter().map(|entry| {
            let text = format!("{} {}", entry.id, clean_line(&entry.text));
            (entry.id.clone(), text)
        }));
    }
    for id in known.iter().flat_map(|checks| checks.states.keys()) {
        if id == crate::lean::tasks::GOAL_CHECK {
            texts.push((id.clone(), "The goal is met".into()));
        } else if !texts.iter().any(|(known, _)| known == id) {
            texts.push((id.clone(), format!("{} from the review", clean_line(id))));
        }
    }
    let mut checks: Vec<_> = texts
        .into_iter()
        .map(|(id, text)| {
            let status = known.and_then(|checks| checks.states.get(&id));
            let (rank, state) = match status.map(Option::as_deref) {
                Some(Some("ok" | "n/a")) => (3, "done"),
                Some(Some("issue" | "blocked")) => (0, "failed"),
                Some(None) => (1, "working"),
                _ => (2, "queued"),
            };
            (rank, (theme.status_glyph(state).to_owned(), text, state))
        })
        .collect();
    checks.sort_by_key(|(rank, _)| *rank);
    checks.into_iter().map(|(_, check)| check).collect()
}

/// How the menu is colored: as the office around it, or as the other forms.
struct Ink {
    paper: Style,
    text: Style,
    dim: Style,
    key: Style,
    heading: Style,
    chosen: Style,
    frame: Style,
    said: Style,
}

impl Ink {
    fn new(theme: &Theme, signal: Color) -> Self {
        let bold = Style::default().add_modifier(Modifier::BOLD);
        if !theme.office_cards() {
            let paper = theme.overlay();
            return Self {
                paper,
                text: paper.patch(theme.text()),
                dim: paper.patch(theme.dim()),
                key: paper.patch(theme.accent()),
                heading: paper.patch(theme.title()),
                chosen: theme.selected().patch(bold),
                frame: paper.patch(theme.accent()),
                said: paper.patch(theme.text()),
            };
        }
        let paper = Style::default().bg(Color::Rgb(0x14, 0x1a, 0x36));
        let ink = |r, g, b| paper.fg(Color::Rgb(r, g, b));
        Self {
            paper,
            text: ink(0xd8, 0xde, 0xf4),
            dim: ink(0x9a, 0xa4, 0xc8),
            key: paper.fg(signal).patch(bold),
            heading: ink(0x9a, 0xc0, 0xff).patch(bold),
            chosen: Style::default()
                .fg(Color::Rgb(0x10, 0x16, 0x2c))
                .bg(Color::Rgb(0xff, 0xe2, 0x8a))
                .patch(bold),
            frame: ink(0xf0, 0xe6, 0xc8),
            said: ink(0xff, 0xf0, 0xc8),
        }
    }
}

impl AgentMenu {
    pub(super) fn new(card: String, since: u64) -> Self {
        Self {
            card,
            cursor: 0,
            since,
            area: Rect::default(),
            rows: Vec::new(),
        }
    }

    /// How many rows at the bottom of a graph `height` rows tall it covers.
    pub(super) fn rows_over(&self, height: u16) -> u16 {
        HEIGHT.min(height)
    }

    /// Draws the menu over the bottom of `area`, which shows the graph.
    /// Returns whether its card is still there.
    fn draw(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        view: &View,
        theme: &Theme,
        tick: u64,
    ) -> bool {
        let units = WorkUnits::new(view);
        let Some(unit) = units.for_stage(&self.card) else {
            return false;
        };
        let person = resident(view, &units.units, unit, theme, self.since);
        let ink = Ink::new(theme, person.signal);
        let height = self.rows_over(area.height);
        let margin = if area.width >= 80 { 2 } else { 0 };
        self.area = Rect::new(
            area.x + margin,
            area.bottom() - height,
            area.width - 2 * margin,
            height,
        );
        let borders = if theme.office_cards() {
            ratatui::symbols::border::QUADRANT_OUTSIDE
        } else {
            theme.borders()
        };
        let block = Block::bordered()
            .border_set(borders)
            .border_style(ink.frame)
            .style(ink.paper);
        let mut inner = block.inner(self.area);
        frame.render_widget(Clear, self.area);
        frame.render_widget(block, self.area);
        let (across, down) = Resident::SIZE;
        if theme.office_cards() && inner.width >= across + 3 * COLUMN && inner.height > down {
            let place = Rect::new(inner.x + 1, inner.y, across, down.min(inner.height));
            person.draw(place, frame.buffer_mut(), tick);
            inner.x += across + 3;
            inner.width -= across + 3;
        } else {
            inner.x += 1;
            inner.width = inner.width.saturating_sub(2);
        }
        let top = self.draw_head(frame, inner, unit, &person, (view, theme, &ink, tick));
        let left = inner.height.saturating_sub(top);
        let body = Rect::new(inner.x, inner.y + top, inner.width, left);
        self.draw_groups(frame, body, unit, (view, theme, &ink));
        true
    }

    /// Who it is, on what, how it goes and what they say; returns the rows
    /// that took.
    fn draw_head(
        &self,
        frame: &mut Frame,
        area: Rect,
        unit: &WorkUnit,
        person: &Resident,
        (view, theme, ink, tick): (&View, &Theme, &Ink, u64),
    ) -> u16 {
        let width = usize::from(area.width);
        let role = if theme.office_cards() {
            person.role
        } else {
            unit.active_stage(view).label.as_str()
        };
        let clock = super::flow_editor::format_clock_mm_ss(unit.elapsed_ms(view));
        let facts: Vec<&str> = [person.progress.as_str(), &clock]
            .into_iter()
            .filter(|fact| !fact.is_empty())
            .collect();
        let dot = theme.chrome(" · ");
        let facts = theme.fit(&theme.chrome(&facts.join(&dot)), width / 2);
        let plate = format!(" {role} ");
        let room = width.saturating_sub(plate.width() + facts.width() + 2);
        let state = theme.fit(&theme.chrome(&person.state), room);
        let gap = room.saturating_sub(state.width()) + 1;
        let plate_style = if theme.office_cards() {
            ink.chosen.bg(person.signal)
        } else {
            ink.chosen
        };
        let mut lines = vec![
            Line::from(vec![
                Span::styled(plate, plate_style),
                Span::styled(format!(" {state}{}", " ".repeat(gap)), ink.key),
                Span::styled(facts, ink.dim),
            ]),
            Line::styled(
                theme.fit(&theme.clean(&clean(&unit.title)), width),
                ink.text.add_modifier(Modifier::BOLD),
            ),
        ];
        if area.height >= 13 {
            let model = person.model.as_deref().unwrap_or_default();
            lines.push(Line::styled(
                theme.fit(&theme.chrome(model), width),
                ink.dim,
            ));
            if theme.office_cards() && !person.speech.is_empty() {
                use unicode_segmentation::UnicodeSegmentation;
                let said = theme.fit(&format!("“{}”", person.speech.join(" ")), width);
                let spoken = (tick.saturating_sub(self.since) as usize + 1) * 3;
                let said: String = said.graphemes(true).take(spoken).collect();
                lines.push(Line::styled(said, ink.said));
            }
            lines.push(Line::default());
        }
        let height = (lines.len() as u16).min(area.height);
        frame.render_widget(
            Paragraph::new(lines).style(ink.paper),
            Rect::new(area.x, area.y, area.width, height),
        );
        height
    }

    fn draw_groups(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        unit: &WorkUnit,
        (view, theme, ink): (&View, &Theme, &Ink),
    ) {
        self.rows.clear();
        let groups = groups(view, unit);
        let count = groups
            .iter()
            .map(|group| group.entries.len())
            .sum::<usize>();
        self.cursor = self.cursor.min(count.saturating_sub(1));
        let columns = usize::from(area.width / COLUMN);
        let tallest = groups.iter().map(|group| group.entries.len()).max();
        let fits =
            columns >= groups.len() && tallest.is_some_and(|rows| rows < usize::from(area.height));
        if !fits {
            self.draw_list(frame, area, &groups, theme, ink);
            return;
        }
        let mut number = 0;
        let mut x = area.x;
        for group in &groups {
            let title = Rect::new(x, area.y, COLUMN - 1, 1);
            frame.render_widget(
                Paragraph::new(Line::styled(group.title, ink.heading)),
                title,
            );
            for (row, entry) in (1..).zip(&group.entries) {
                let place = Rect::new(x, area.y + row, COLUMN - 1, 1);
                self.draw_entry(frame, place, number, entry, theme, ink);
                number += 1;
            }
            x += COLUMN;
        }
        let rest = area.right().saturating_sub(x);
        if rest >= 20 {
            let place = Rect::new(x, area.y, rest, area.height);
            draw_checks(frame, place, &checks(view, unit, theme), theme, ink);
        }
        let hint = theme.chrome("↑↓ choose · enter do it · esc close");
        if area.height > tallest.unwrap_or(0) as u16 + 2 {
            let place = Rect::new(area.x, area.bottom() - 1, area.width, 1);
            let hint = theme.fit(&hint, usize::from(area.width));
            frame.render_widget(Paragraph::new(Line::styled(hint, ink.dim)), place);
        }
    }

    /// One entry below the other, the chosen one always in view.
    fn draw_list(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        groups: &[Group],
        theme: &Theme,
        ink: &Ink,
    ) {
        let entries = groups.iter().flat_map(|group| &group.entries);
        let height = usize::from(area.height);
        let first = (self.cursor + 1).saturating_sub(height);
        for (number, entry) in entries.enumerate().skip(first).take(height) {
            let row = area.y + (number - first) as u16;
            let place = Rect::new(area.x, row, area.width, 1);
            self.draw_entry(frame, place, number, entry, theme, ink);
        }
    }

    fn draw_entry(
        &mut self,
        frame: &mut Frame,
        place: Rect,
        number: usize,
        entry: &Entry,
        theme: &Theme,
        ink: &Ink,
    ) {
        let chosen = number == self.cursor;
        let pointer = if chosen { theme.glyphs().pointer } else { " " };
        let key = match entry.key {
            "⏎" if theme.chrome("·") != "·" => "",
            key => key,
        };
        let key = format!("{key:<1}");
        let label = theme.clean(&entry.label);
        let room = usize::from(place.width).saturating_sub(key.width() + 5);
        let label = theme.fit(&label, room);
        let line = if chosen {
            let text = format!("{pointer} {key}  {label}");
            let pad = usize::from(place.width).saturating_sub(text.width());
            Line::styled(format!("{text}{}", " ".repeat(pad)), ink.chosen)
        } else {
            Line::from(vec![
                Span::styled(format!("{pointer} "), ink.text),
                Span::styled(key, ink.key),
                Span::styled(format!("  {label}"), ink.text),
            ])
        };
        frame.render_widget(Paragraph::new(line), place);
        self.rows.push((number, place));
    }

    fn entry_at(&self, column: u16, row: u16) -> Option<usize> {
        let at = (column, row).into();
        let hit = self.rows.iter().find(|(_, place)| place.contains(at));
        hit.map(|(number, _)| *number)
    }
}

fn draw_checks(
    frame: &mut Frame,
    area: Rect,
    checks: &[(String, String, &'static str)],
    theme: &Theme,
    ink: &Ink,
) {
    if checks.is_empty() || area.height < 2 {
        return;
    }
    let width = usize::from(area.width);
    let rows = usize::from(area.height) - 1;
    let mut lines = vec![Line::styled("CHECKS", ink.heading)];
    let shown = if checks.len() > rows { rows - 1 } else { rows };
    for (sign, label, state) in checks.iter().take(shown) {
        let label = theme.clean(label);
        lines.push(Line::from(vec![
            Span::styled(format!("{sign} "), ink.paper.patch(theme.status(state))),
            Span::styled(theme.fit(&label, width.saturating_sub(2)), ink.text),
        ]));
    }
    if checks.len() > shown {
        lines.push(Line::styled(
            format!("{} more", checks.len() - shown),
            ink.dim,
        ));
    }
    frame.render_widget(Paragraph::new(lines).style(ink.paper), area);
}

impl App {
    pub(super) fn open_agent_menu(&mut self) {
        let units = WorkUnits::new(&self.view);
        let card = units.card_key(&self.selected);
        if units.for_stage(&card).is_none() {
            self.notice = Some("✗ no work card is selected".into());
            return;
        }
        // The menu lies over the graph, so the inspector has to make place.
        self.navigation.compact_secondary = false;
        self.agent_menu = Some(AgentMenu::new(card, self.scene_tick()));
        // The graph moves so that the card is seen above its menu.
        self.graph_revealed = None;
    }

    /// Rows of a graph `height` rows tall that an open menu covers.
    pub(super) fn rows_under_menu(&self, height: u16) -> u16 {
        let menu = self.agent_menu.as_ref();
        menu.map_or(0, |menu| menu.rows_over(height))
    }

    /// Draws the open menu over the graph. It closes with its card: a menu
    /// nobody sees must not keep the keys.
    pub(super) fn draw_agent_menu(&mut self, frame: &mut Frame, area: Rect, theme: &Theme) {
        let tick = self.scene_tick();
        let Some(menu) = self.agent_menu.as_mut() else {
            return;
        };
        if area.is_empty() || !menu.draw(frame, area, &self.view, theme, tick) {
            self.agent_menu = None;
        }
    }

    fn agent_menu_groups(&self) -> Vec<Group> {
        let units = WorkUnits::new(&self.view);
        let menu = self.agent_menu.as_ref();
        menu.and_then(|menu| units.for_stage(&menu.card))
            .map(|unit| groups(&self.view, unit))
            .unwrap_or_default()
    }

    pub(super) fn route_agent_menu(&mut self, key: KeyEvent) {
        let groups = self.agent_menu_groups();
        let entries: Vec<&Entry> = groups.iter().flat_map(|group| &group.entries).collect();
        let Some(menu) = self.agent_menu.as_mut() else {
            return;
        };
        let last = entries.len().saturating_sub(1);
        menu.cursor = menu.cursor.min(last);
        let plain = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key.code {
            KeyCode::Esc => self.agent_menu = None,
            KeyCode::Up => menu.cursor = menu.cursor.saturating_sub(1),
            KeyCode::Down => menu.cursor = (menu.cursor + 1).min(last),
            KeyCode::Left | KeyCode::Right => {
                menu.cursor = beside(&groups, menu.cursor, key.code == KeyCode::Right);
            }
            KeyCode::Enter => {
                if let Some(entry) = entries.get(menu.cursor) {
                    let action = entry.action.clone();
                    self.run_agent_action(action);
                }
            }
            KeyCode::Char('m' | 'q') if plain => self.agent_menu = None,
            KeyCode::Char(letter) if plain => {
                let mut own = entries.iter();
                let entry = own.find(|entry| entry.key.chars().eq([letter]));
                if let Some(action) = entry.map(|entry| entry.action.clone()) {
                    self.run_agent_action(action);
                }
            }
            _ => {}
        }
    }

    pub(super) fn click_agent_menu(&mut self, mouse: MouseEvent) {
        if mouse.kind != MouseEventKind::Down(MouseButton::Left) {
            return;
        }
        let Some(menu) = self.agent_menu.as_mut() else {
            return;
        };
        if let Some(number) = menu.entry_at(mouse.column, mouse.row) {
            menu.cursor = number;
            self.route_agent_menu(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        } else if !menu.area.contains((mouse.column, mouse.row).into()) {
            self.agent_menu = None;
        }
    }

    fn run_agent_action(&mut self, action: Action) {
        let Some(menu) = self.agent_menu.take() else {
            return;
        };
        self.selected = menu.card;
        match action {
            Action::Key(code) => {
                self.graph_key(KeyEvent::new(code, KeyModifiers::NONE));
            }
            Action::Hold => self.toggle_flow_hold(),
            Action::Approve { request, choice } => self.send_approval_decision(request, &choice),
            Action::Answer => self.prompt_focus = decision_queue::PromptFocus::Focused,
        }
    }
}

/// The entry at the same height in the group beside the one of `cursor`.
fn beside(groups: &[Group], cursor: usize, right: bool) -> usize {
    let mut first = 0;
    let mut starts = Vec::new();
    for group in groups {
        starts.push((first, group.entries.len()));
        first += group.entries.len();
    }
    let Some(here) = starts
        .iter()
        .position(|(start, count)| (*start..start + count).contains(&cursor))
    else {
        return cursor;
    };
    let there = if right {
        here + 1
    } else {
        here.wrapping_sub(1)
    };
    let row = cursor - starts[here].0;
    starts
        .get(there)
        .map_or(cursor, |(start, count)| start + row.min(count - 1))
}

#[cfg(test)]
#[path = "agent_menu/tests.rs"]
mod tests;
