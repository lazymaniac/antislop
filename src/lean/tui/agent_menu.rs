//! The menu of one work card, as the dialogue of an adventure game: who works
//! on it, how it goes, and everything the user can do about it. The graph is
//! edited from here; the other entries do what their key does on the graph.

use super::graph::{Resident, resident};
use super::palette::Command;
use super::plan_edits::{is_locked, locked_notice};
use super::theme::Theme;
use super::view::{TaskRow, View, clean, clean_line};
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
    Run(Command),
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
    /// It would change finished work: it shows, but does nothing.
    locked: bool,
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
    /// Opened over the plan, it only changes the plan.
    plan_only: bool,
    cursor: usize,
    /// The scene tick at which it opened: people talk from then on.
    since: u64,
    /// Where the menu and each entry were drawn, for the pointer.
    area: Rect,
    rows: Vec<(usize, Rect)>,
}

/// Rows of the menu where there is room for them.
const HEIGHT: u16 = 17;
const LOCKED: &str = "FINISHED, LOCKED";
/// Columns of a group of entries.
const COLUMN: u16 = 28;

fn entry(key: &'static str, label: &str, code: KeyCode) -> Entry {
    Entry {
        key,
        label: label.into(),
        action: Action::Key(code),
        locked: false,
    }
}

/// What can be changed about `task` in the plan. Finished work is locked.
fn edits(view: &View, task: &TaskRow) -> Group {
    let locked = is_locked(task);
    let meta = view.task_meta.get(&task.id);
    let held = meta.is_some_and(|meta| meta.deferred);
    let hold = if held { "Release" } else { "Hold" };
    let entries = [
        ("e", "Edit task", Command::EditTask),
        ("A", "Add dependent task", Command::AddDependentTask),
        ("S", "Split task", Command::SplitTask),
        ("l", "Link / unlink", Command::LinkTask),
        ("H", hold, Command::HoldTask),
        ("D", "Retire task", Command::RetireTask),
    ];
    Group {
        title: if locked { LOCKED } else { "GRAPH" },
        entries: entries
            .into_iter()
            .map(|(key, label, command)| Entry {
                key,
                label: label.into(),
                action: Action::Run(command),
                locked,
            })
            .collect(),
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
            locked: false,
        }));
    }
    if decide.is_empty() && unit.decisions(view) > 0 {
        decide.push(Entry {
            key: "⏎",
            label: "Answer the question".into(),
            action: Action::Answer,
            locked: false,
        });
    }
    let row = |stage: &str| {
        let (id, _) = crate::lean::task_role(stage)?;
        view.task_by_id(id)
    };
    let task = unit.task.as_deref();
    let task = task.and_then(|id| view.task_by_id(id));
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
        entry("c", "Comment to the orchestrator", KeyCode::Char('c')),
        entry("⏎", "Open in Workbench", KeyCode::Enter),
    ]);
    push("AGENT", agent);
    groups.extend(task.map(|task| edits(view, task)));
    groups
}

/// Every known check of the unit's task: its sign, its text and its state.
fn checks(view: &View, unit: &WorkUnit, theme: &Theme) -> Vec<(String, String, &'static str)> {
    let Some(id) = unit.task.as_deref() else {
        return Vec::new();
    };
    let known = view.review_checks.get(id);
    let meta = view.task_meta.get(id);
    let criteria = meta.iter().flat_map(|meta| &meta.acceptance_criteria);
    let mut codes: Vec<&str> = criteria.map(|entry| entry.id.as_str()).collect();
    for code in known.iter().flat_map(|checks| checks.states.keys()) {
        if !codes.contains(&code.as_str()) {
            codes.push(code);
        }
    }
    let mut checks: Vec<_> = codes
        .into_iter()
        .map(|code| {
            let text = view.check_words(id, code).beside(code);
            let status = known.and_then(|checks| checks.states.get(code));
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
pub(super) struct Ink {
    pub(super) paper: Style,
    pub(super) text: Style,
    pub(super) dim: Style,
    pub(super) key: Style,
    pub(super) heading: Style,
    pub(super) chosen: Style,
    pub(super) frame: Style,
    pub(super) said: Style,
}

impl Ink {
    pub(super) fn new(theme: &Theme, signal: Color) -> Self {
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
            frame: Style::default().fg(super::theme::ayu::FRAME),
            said: ink(0xff, 0xf0, 0xc8),
        }
    }
}

impl AgentMenu {
    pub(super) fn new(card: String, since: u64) -> Self {
        Self {
            card,
            plan_only: false,
            cursor: 0,
            since,
            area: Rect::default(),
            rows: Vec::new(),
        }
    }

    fn groups(&self, view: &View, unit: &WorkUnit) -> Vec<Group> {
        if !self.plan_only {
            return groups(view, unit);
        }
        let task = unit.task.as_deref().and_then(|id| view.task_by_id(id));
        task.map(|task| edits(view, task)).into_iter().collect()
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
        let block = Block::bordered()
            .border_set(theme.borders())
            .border_style(ink.frame)
            .style(ink.paper);
        let mut inner = block.inner(self.area);
        frame.render_widget(Clear, self.area);
        frame.render_widget(block, self.area);
        let (across, down) = Resident::SIZE;
        if theme.office_cards() && inner.width >= across + 3 * COLUMN && inner.height > down {
            let place = Rect::new(inner.x + 1, inner.y, across, down.min(inner.height));
            person.draw(place, frame.buffer_mut(), theme, tick);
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
        let clock = super::plan_edits::format_clock_mm_ss(unit.elapsed_ms(view));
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
        let groups = self.groups(view, unit);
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
        let named = |group: &Group| {
            // No title stands over the entries here to say it.
            let mut entries = group.entries.clone();
            for entry in entries.iter_mut().filter(|entry| entry.locked) {
                entry.label.push_str(" (finished, locked)");
            }
            entries
        };
        let entries: Vec<_> = groups.iter().flat_map(named).collect();
        let height = usize::from(area.height);
        let first = (self.cursor + 1).saturating_sub(height);
        for (number, entry) in entries.iter().enumerate().skip(first).take(height) {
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
            let (of_key, of_label) = if entry.locked {
                (ink.dim, ink.dim)
            } else {
                (ink.key, ink.text)
            };
            Line::from(vec![
                Span::styled(format!("{pointer} "), ink.text),
                Span::styled(key, of_key),
                Span::styled(format!("  {label}"), of_label),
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
        let on_plan = self.plan_view.as_ref();
        let task = on_plan.and_then(|plan| plan.selected_task(&self.view));
        let selected = match task {
            Some(task) => format!("worker:{}", task.id),
            None => self.selected.clone(),
        };
        let card = units.card_key(&selected);
        if units.for_stage(&card).is_none() {
            self.notice = Some("✗ no work card is selected".into());
            return;
        }
        let mut menu = AgentMenu::new(card, self.scene_tick());
        menu.plan_only = on_plan.is_some();
        // The menu lies over the graph, so the inspector has to make place.
        self.navigation.compact_secondary = false;
        self.notice = None;
        self.agent_menu = Some(menu);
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
        menu.and_then(|menu| Some(menu.groups(&self.view, units.for_stage(&menu.card)?)))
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
                    self.run_entry(entry);
                }
            }
            KeyCode::Char('m' | 'q') if plain => self.agent_menu = None,
            KeyCode::Char(letter) if plain => {
                let mut own = entries.iter();
                let entry = own.find(|entry| entry.key.chars().eq([letter]));
                if let Some(entry) = entry {
                    self.run_entry(entry);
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

    fn run_entry(&mut self, entry: &Entry) {
        let Some(card) = self.agent_menu.as_ref().map(|menu| menu.card.clone()) else {
            return;
        };
        let task = WorkUnits::new(&self.view).for_stage(&card).cloned();
        let task = task.and_then(|unit| unit.task);
        if entry.locked {
            self.notice = task.as_deref().map(locked_notice);
            return;
        }
        self.agent_menu = None;
        match (&mut self.plan_view, task) {
            (Some(plan), Some(task)) => plan.select_task(&self.view, &task),
            _ => self.selected = card,
        }
        match entry.action.clone() {
            Action::Key(code) => {
                self.graph_key(KeyEvent::new(code, KeyModifiers::NONE));
            }
            Action::Run(command) => self.run_workflow(command),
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
mod tests;
