use super::super::decision_queue::HeadKeys;
use super::super::input_owner::{InputOwner, Mode};
use super::super::*;
use super::specialized_overview::ENDED_ROUND;
use ratatui::layout::Alignment;

mod graph;
mod portrait;

pub(super) fn draw_secondary_or_main(
    app: &mut App,
    frame: &mut Frame,
    theme: &Theme,
    head: Option<&super::direction::Head>,
) {
    if draw_plan(app, frame, theme, head) || draw_workbench(app, frame, theme, head) {
        return;
    }
    app.draw_main(frame, theme, head);
}

fn draw_plan(
    app: &mut App,
    frame: &mut Frame,
    theme: &Theme,
    head: Option<&super::direction::Head>,
) -> bool {
    if app.plan_view.is_none() {
        return false;
    }
    // The review owns the dock's rows and Enter, but a queued decision still has
    // to show somewhere while it is open, so it keeps the frame's last row.
    let (area, head_row) = super::direction::reserve_head_row(
        super::chrome::branded_area(app, frame, theme),
        head.is_some(),
    );
    let area = super::chrome::notice_row(app, frame, area, theme);
    let held = app.is_held(InputOwner::Plan);
    let plan = app.plan_view.as_mut().unwrap();
    plan.held = held;
    // PlanView::draw and its presentation helpers remain pending ownership transfer
    // to tui-specialized-screens; this coordinator only dispatches and syncs viewport state.
    plan.draw(frame, area, &app.view, theme);
    app.text_area = Some(Rect::new(
        plan.doc_area.x.saturating_add(planview::GUTTER as u16),
        plan.doc_area.y,
        plan.doc_area.width.saturating_sub(planview::GUTTER as u16),
        plan.doc_area.height,
    ));
    app.text_origin = plan.scroll;
    // The review paints no keybar of its own, so the head line is written here:
    // `direction::keybar` names no keys while a surface owns the dock, which
    // leaves the row it reserved to the head alone.
    if let Some(head) = head {
        super::direction::keybar(app, frame, head_row, theme, Some(head));
    }
    true
}

fn draw_workbench(
    app: &mut App,
    frame: &mut Frame,
    theme: &Theme,
    head: Option<&super::direction::Head>,
) -> bool {
    if app.graph_expanded.is_some()
        || app.navigation.screen != Screen::Workbench
        || (app.diff.is_none() && app.details.is_none())
    {
        return false;
    }
    let presentation = app.navigation.presentation();
    let terminal_owner = app.workbench_terminal_owner();
    let terminal_view_role = app.workbench_terminal_view_role();
    let historical_terminal = app
        .details
        .as_ref()
        .is_some_and(|details| details.historical_terminal(&terminal_owner));
    let historical_diff = app.historical_diff_selected();
    let areas = super::super::workbench::areas_with_footer(
        frame.area(),
        &presentation,
        app.navigation.focus,
        super::direction::footer_height(app, frame.area(), head, theme),
    );
    app.workbench_areas = areas;
    super::chrome::brand(frame, areas.header, app, theme);
    if !areas.separator.is_empty() {
        frame.render_widget(
            Paragraph::new(if theme.ascii { "..." } else { "⋯" })
                .alignment(Alignment::Center)
                .style(theme.faint()),
            areas.separator,
        );
    }
    // The dock's own rows belong where the footer was just sized: the queue
    // head takes them while a decision waits, and the shell's keys keep the row
    // below when none does.
    draw_workbench_dock(app, frame, areas.footer, theme, head);
    if areas.list_visible {
        if theme.office_cards() {
            draw_list_panel(app, frame, areas.list, theme);
        }
        draw_workbench_list(
            frame,
            areas.list,
            &app.view,
            &app.navigation.target,
            &terminal_owner,
            ListKeys {
                focused: app.navigation.focus == NavigationFocus::WorkbenchList,
                pin: app.pin_hint(),
            },
            theme,
        );
    }
    let (tabs, content) = workbench::tab_strip_and_body(areas);
    if !tabs.is_empty() {
        let strip = Rect {
            x: areas.content.x,
            width: areas.content.width,
            ..tabs
        };
        let panel = Rect {
            y: strip.bottom(),
            height: areas.content.bottom().saturating_sub(strip.bottom()),
            ..areas.content
        };
        frame.render_widget(Block::default().style(theme.workbench_tab_bar()), strip);
        frame.render_widget(Block::default().style(theme.card()), panel);
    }
    if let Some(details) = &app.details {
        let delivers = app.diff.is_some()
            || details
                .task_id()
                .and_then(|id| app.view.task_by_id(id))
                .is_some_and(|task| task.change_kind.has_delivery());
        let (mut line, hits) =
            workbench::tab_line(tabs, &details.key, delivers, presentation.tab, theme);
        app.workbench_tabs = hits;
        if let Some((active, _)) = app
            .workbench_tabs
            .iter()
            .find(|(_, tab)| *tab == presentation.tab)
        {
            frame.render_widget(Block::default().style(theme.card()), *active);
        }
        let width = usize::from(tabs.width);
        let mut remaining = width.saturating_sub(line.width() + 2);
        let counts = app
            .diff
            .as_ref()
            .filter(|_| presentation.tab == WorkbenchTab::Diff)
            .map(|diff| Span::styled(diff.workbench_counts(theme), theme.accent()))
            .filter(|counts| counts.width() <= remaining);
        if let Some(counts) = &counts {
            remaining = remaining.saturating_sub(counts.width() + 3);
        }
        let mut right = details.summary_metrics(&app.view, theme, remaining);
        if let Some(counts) = counts {
            if !right.spans.is_empty() {
                right.spans.push(Span::styled(
                    format!(" {} ", theme.glyphs().vertical),
                    theme.faint(),
                ));
            }
            right.spans.push(counts);
        }
        if !right.spans.is_empty() {
            let gap = width.saturating_sub(line.width() + right.width());
            line.spans.push(Span::raw(" ".repeat(gap)));
            line.spans.extend(right.spans);
        }
        let labels = Rect {
            y: tabs.y + tabs.height.saturating_sub(1) / 2,
            height: tabs.height.min(1),
            ..tabs
        };
        frame.render_widget(line, labels);
    }
    match presentation.tab {
        WorkbenchTab::Pty => {}
        WorkbenchTab::Diff if historical_diff => {
            frame.render_widget(
                Paragraph::new("No historical diff is retained for this round.").style(theme.dim()),
                content,
            );
        }
        WorkbenchTab::Diff if app.diff.is_some() => {
            if let Some(diff) = &mut app.diff {
                diff.paint_content(frame, content, &app.view, theme);
            }
        }
        WorkbenchTab::Conversation if app.navigation.target == WorkbenchTarget::Session => {
            app.draw_chat(frame, content, theme);
        }
        _ => {
            if let Some(details) = &mut app.details {
                details.draw_workbench_at(frame, content, &app.view, presentation.tab, theme);
            }
        }
    }
    let native_input = presentation.native_input && !app.native_input_blocked();
    let notice = super::super::taskinfo::terminal_notice(&app.view, &terminal_view_role);
    let check_log = app.check_log(&terminal_view_role);
    let typing_to = app.typing_to();
    if let Some(details) = &mut app.details {
        if historical_terminal {
            draw_historical_terminal(frame, areas.terminal, details, theme);
        } else {
            details.native_focus = native_input;
            details.draw_workbench_terminal_for(
                frame,
                areas.terminal,
                &terminal_view_role,
                super::specialized_overview::TerminalStand {
                    notice: notice.as_deref(),
                    check_log: check_log.as_deref(),
                    running: agent_runs(&app.view, &terminal_view_role),
                    typing_to: typing_to.as_deref(),
                },
                theme,
            );
        }
        if presentation.tab == WorkbenchTab::Pty {
            app.text_area = Some(details.native_areas[0]);
            app.text_origin = 0;
        } else if app.diff.is_none() && details.key != "conversation" {
            app.text_area = Some(details.text_area);
            app.text_origin = details.scroll;
        }
    }
    if let Some(notice) = &app.notice {
        let row = Rect::new(
            areas.footer.x,
            areas.footer.bottom().saturating_sub(1),
            areas.footer.width,
            1,
        );
        frame.render_widget(Clear, row);
        frame.render_widget(
            Paragraph::new(theme.clean(notice)).style(theme.card().patch(theme.warning())),
            row,
        );
        app.chrome_keys.retain(|(hit, _, _)| !hit.intersects(row));
    }
    app.sync_native_views();
    true
}

/// The Workbench's dock: the queue head's rows fill the footer the shell just
/// sized, and the shell's own keys take its last row whenever no decision
/// needs the space. The graph surface does the same from [`App::draw_footer`].
fn draw_workbench_dock(
    app: &mut App,
    frame: &mut Frame,
    area: Rect,
    theme: &Theme,
    head: Option<&super::direction::Head>,
) {
    let (direction, keys) = super::direction::dock_areas(area, head);
    app.direction_area = direction;
    if keys.is_empty() {
        return;
    }
    if super::direction::keybar(app, frame, keys, theme, head) {
        return;
    }
    if app.mode() == Mode::Pty {
        super::chrome::keybar(
            app,
            frame,
            keys,
            &[
                ("ctrl ] release", KeyCode::Char(']'), KeyModifiers::CONTROL),
                ("shift ↑/↓ agent", KeyCode::Down, KeyModifiers::SHIFT),
            ],
            theme,
        );
        return;
    }
    let panel = if app.files_are_the_side_panel() {
        "b files"
    } else {
        "b tasks"
    };
    let mut hints = vec![
        (": actions", KeyCode::Char(':'), KeyModifiers::NONE),
        ("i type", KeyCode::Char('i'), KeyModifiers::NONE),
        (panel, KeyCode::Char('b'), KeyModifiers::NONE),
        ("←", KeyCode::Left, KeyModifiers::NONE),
        ("→ tabs", KeyCode::Right, KeyModifiers::NONE),
    ];
    if let Some(pane) = app.next_pane_hint() {
        hints.push((pane, KeyCode::Tab, KeyModifiers::NONE));
    }
    hints.push(("t terminal", KeyCode::Char('t'), KeyModifiers::NONE));
    if let Some(pin) = app.pin_hint() {
        let label = match pin {
            PinHint::Pin => "P pin terminal",
            PinHint::Unpin => "P unpin terminal",
        };
        hints.push((label, KeyCode::Char('P'), KeyModifiers::NONE));
    }
    hints.extend([
        ("esc back", KeyCode::Esc, KeyModifiers::NONE),
        ("? help", KeyCode::Char('?'), KeyModifiers::NONE),
    ]);
    super::chrome::keybar(app, frame, keys, &hints, theme);
}

fn agent_runs(view: &View, role: &str) -> bool {
    let role = role.split_once("#r").map_or(role, |(role, _)| role);
    view.agents.get(role).is_some_and(|agent| agent.running)
        || view.tasks.iter().any(|row| {
            row.uuid.as_deref().is_some_and(|uuid| {
                role.strip_suffix(uuid).is_some_and(|prefix| {
                    view.agents
                        .get(&format!("{prefix}{}", row.id))
                        .is_some_and(|agent| agent.running)
                })
            })
        })
}

fn draw_historical_terminal(
    frame: &mut Frame,
    area: Rect,
    details: &mut super::super::Details,
    theme: &Theme,
) {
    details.native_focus = false;
    details.native_areas = [Rect::default(); 2];
    frame.render_widget(
        Paragraph::new(theme.clean(ENDED_ROUND)).style(theme.dim()),
        area,
    );
}

#[derive(Clone, Copy)]
struct ListKeys {
    /// ↑/↓ choose the agent.
    focused: bool,
    pin: Option<PinHint>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PinHint {
    Pin,
    Unpin,
}

/// What the list of the look of the office lies on, with whoever is chosen
/// above the lines about the terminal.
fn draw_list_panel(app: &App, frame: &mut Frame, list: Rect, theme: &Theme) {
    let panel = list.outer(ratatui::layout::Margin::new(1, 0));
    frame.render_widget(
        Block::default().style(theme.card()),
        panel.intersection(frame.area()),
    );
    let work = super::super::work_units::WorkUnits::new(&app.view);
    let rows = super::super::workbench::sidebar_with_units(&app.view, &work);
    let key = match &app.navigation.target {
        WorkbenchTarget::Session => ORCHESTRATOR,
        WorkbenchTarget::Agent(key) => key,
    };
    let taken = u16::try_from(rows.len() + LIST_FOOT + 2).unwrap_or(u16::MAX);
    // The plate under the picture has a row of its own.
    let height = portrait::portrait_height(list.height.saturating_sub(taken + 1));
    if let Some(unit) = work.for_stage(key).filter(|_| height > 0) {
        let foot = LIST_FOOT as u16 + 1;
        let top = list.bottom() - foot - height - 1;
        portrait::draw_portrait(
            frame,
            Rect::new(list.x, top, list.width, height + 1),
            (&app.view, &work.units, unit),
            (theme, app.scene_tick()),
        );
    }
}

/// Rows that tell which terminal is shown, below the list.
const LIST_FOOT: usize = 4;

fn draw_workbench_list(
    frame: &mut Frame,
    area: Rect,
    view: &View,
    target: &WorkbenchTarget,
    owner: &str,
    keys: ListKeys,
    theme: &Theme,
) {
    let work = super::super::work_units::WorkUnits::new(view);
    let rows = super::super::workbench::sidebar_with_units(view, &work);
    let (start, selected_row) =
        super::super::workbench::sidebar_position(&rows, target, area.height);
    let selected = match target {
        WorkbenchTarget::Session => "conversation",
        WorkbenchTarget::Agent(key) => key,
    };
    let selected_unit = selected_row.and_then(|row| work.for_stage(&row.key));
    for (index, row) in rows
        .iter()
        .skip(start)
        .take(usize::from(area.height))
        .enumerate()
    {
        let row_area = Rect::new(area.x, area.y + index as u16, area.width, 1);
        let current = row.key == selected;
        let group_selected = !row.label.is_empty()
            && work
                .for_stage(&row.key)
                .zip(selected_unit)
                .is_some_and(|(a, b)| a.id == b.id);
        let style = if current && row.stage {
            theme.accent()
        } else if row.stage || row.label.starts_with(' ') || row.key == "conversation" {
            theme.dim()
        } else {
            theme.text()
        };
        let chosen = current && (row.stage || row.key == "conversation");
        let style = if chosen && keys.focused {
            theme
                .accent()
                .add_modifier(Modifier::BOLD | Modifier::REVERSED)
        } else if group_selected {
            theme.selected().patch(style)
        } else {
            style
        };
        let label = if row.stage {
            let health = crate::lean::tui::graph::health(view, &row.key);
            let status = if view.queued_position(&row.key).is_none()
                && row.key == owner
                && view.agents.get(&row.key).is_some_and(|agent| agent.running)
            {
                "live PTY"
            } else {
                health.name()
            };
            let marker = if current { theme.glyphs().to } else { " " };
            let left = format!(
                "{marker} {} {}",
                health.stage_glyph(view, &row.key, theme),
                row.label.trim_start()
            );
            let gap = usize::from(area.width.saturating_sub(1)).saturating_sub(
                unicode_width::UnicodeWidthStr::width(left.as_str()) + status.len(),
            );
            format!("{left}{}{status}", " ".repeat(gap.max(1)))
        } else if row.metadata {
            // Convert generated metadata chrome; keep task titles literal.
            theme.chrome(&row.label)
        } else {
            row.label.clone()
        };
        frame.render_widget(
            Paragraph::new(theme.fit(&theme.clean(&label), usize::from(area.width))).style(style),
            row_area,
        );
    }
    if rows.len().saturating_sub(start) + 5 < usize::from(area.height) {
        let task = owner
            .split_once(':')
            .and_then(|(_, id)| view.task_by_id_or_uuid(id));
        let title = task.map_or("Session", |task| task.title.as_str());
        let role = owner.split(':').next().unwrap_or(owner);
        frame.render_widget(
            Paragraph::new(match keys.pin {
                Some(PinHint::Unpin) => "TERMINAL PINNED TO",
                _ => "TERMINAL FOLLOWS",
            })
            .style(theme.dim()),
            Rect::new(area.x, area.bottom() - 4, area.width, 1),
        );
        frame.render_widget(
            Paragraph::new(theme.fit(&format!("{title} / {role}"), usize::from(area.width)))
                .style(theme.text()),
            Rect::new(area.x, area.bottom() - 3, area.width, 1),
        );
        if let Some(pin) = keys.pin {
            let label = match pin {
                PinHint::Pin => "P · keep it while you browse",
                PinHint::Unpin => "P · follow the agent again",
            };
            frame.render_widget(
                Paragraph::new(theme.chrome(label)).style(theme.dim()),
                Rect::new(area.x, area.bottom() - 1, area.width, 1),
            );
        }
    }
}

impl App {
    /// Where Tab moves ↑/↓; `None` while nothing else on the screen takes them.
    fn next_pane_hint(&self) -> Option<&'static str> {
        let in_list = self.navigation.focus == NavigationFocus::WorkbenchList;
        if self.shows_changed_files() && !in_list {
            return Some("tab files / lines");
        }
        self.workbench_areas.list_visible.then_some(if in_list {
            "tab to content"
        } else {
            "tab to agents"
        })
    }

    /// The pin matters beside other content: elsewhere no terminal is on the
    /// screen while another agent is.
    fn pin_hint(&self) -> Option<PinHint> {
        if self.navigation.presentation().pinned {
            Some(PinHint::Unpin)
        } else {
            self.workbench_areas.split.then_some(PinHint::Pin)
        }
    }

    fn draw_footer(
        &mut self,
        frame: &mut Frame,
        footer: Rect,
        theme: &Theme,
        head: Option<&super::direction::Head>,
    ) {
        if super::direction::keybar(self, frame, footer, theme, head) {
            return;
        }
        // The row names the keys as they behave here and now, and it reads the
        // head's own claim so it can never promise a key the head took. Enter
        // has two owners here: the queued head answers with it while it holds
        // the chat surface, and otherwise the canvas opens what it has
        // selected. A composer's own send is named by the composer's key row,
        // drawn above. The option keys follow the head's `selection` claim.
        let claimed = head.map_or(HeadKeys::NONE, |head| head.claimed_keys());
        let confirm = if let Some(head) = head.filter(|_| claimed.confirm) {
            head.confirm_key
        } else {
            ("enter inspect", KeyCode::Enter, KeyModifiers::NONE)
        };
        let inspector = if self.navigation.compact_secondary {
            "b canvas"
        } else {
            "b inspector"
        };
        let room = super::clear_of_mode_badge(footer, frame.area()).width;
        let mut hints = vec![
            (": actions", KeyCode::Char(':'), KeyModifiers::NONE),
            (
                self.view.approval_mode.hint(room),
                KeyCode::Char('A'),
                KeyModifiers::NONE,
            ),
            ("i type", KeyCode::Char('i'), KeyModifiers::NONE),
            ("h history", KeyCode::Char('h'), KeyModifiers::NONE),
            ("? help", KeyCode::Char('?'), KeyModifiers::NONE),
            (
                if claimed.selection {
                    super::direction::ARROW_CHOICE
                } else {
                    "↑ ↓ focus"
                },
                KeyCode::Down,
                KeyModifiers::NONE,
            ),
            confirm,
        ];
        if self.navigation.background_focus == Focus::Graph && self.diff.is_none() {
            hints.insert(2, (inspector, KeyCode::Char('b'), KeyModifiers::NONE));
            hints.insert(3, ("m menu", KeyCode::Char('m'), KeyModifiers::NONE));
        }
        // A narrow row drops its last keys, and this one matters most.
        if let Some((_, step)) = self.next_step() {
            hints.insert(1, (step, KeyCode::Char(' '), KeyModifiers::NONE));
        }
        super::direction::hold_enter(self, claimed, &mut hints, room);
        super::chrome::keybar(self, frame, footer, &hints, theme);
    }

    pub(super) fn draw_main(
        &mut self,
        frame: &mut Frame,
        theme: &Theme,
        head: Option<&super::direction::Head>,
    ) {
        let area = frame.area();
        let body = super::chrome::inset(area);
        self.chat_area = body;
        let spacious = body.height >= 25;
        let has_outcome = body.height >= 10 && self.view.session_action_outcome().is_some();
        let [identity, outcome_row, canvas, dock] = Layout::vertical([
            Constraint::Length(if body.height >= 10 && body.width < 88 {
                3
            } else if spacious {
                2
            } else {
                u16::from(body.height >= 10)
            }),
            Constraint::Length(u16::from(has_outcome)),
            Constraint::Min(0),
            Constraint::Length(super::direction::footer_height(self, area, head, theme)),
        ])
        .areas(body);
        // The header counts every decision waiting for an answer, including a
        // dialog the dock cannot show because the orchestrator still holds it,
        // so a pending dialog is never invisible; the dock's own `1 of N` is
        // the queue's count of what it can actually draw. The summary above
        // the office takes its place when it tells of all of them.
        let pending = self.decisions_waiting();
        let status_area = super::chrome::brand(frame, identity, self, theme);
        if has_outcome && let Some((title, text, tone)) = self.view.session_action_outcome() {
            let line = format!("{} · {}", title, view::clean_line(text));
            frame.render_widget(
                Paragraph::new(theme.fit(&theme.chrome(&line), usize::from(outcome_row.width)))
                    .style(super::transcript_cards::tone_style(&tone, theme)),
                outcome_row,
            );
        }
        // A header taller than one row ends in a spacer, blank but for the
        // decision count at its right end; an outcome row comes after it.
        let spacer_above = identity.height > 1 && !has_outcome;
        let told = self.draw_graph(frame, canvas, spacer_above, theme);
        if pending > told && identity.height > 1 && identity.width >= 60 {
            frame.render_widget(
                Paragraph::new(theme.chrome(&decisions_waiting_text(pending)))
                    .style(theme.decision()),
                Rect::new(identity.right().saturating_sub(22), identity.y + 1, 22, 1),
            );
        }
        self.now_area = status_area;

        let (direction, keys) = super::direction::dock_areas(dock, head);
        self.direction_area = direction;
        if !keys.is_empty() {
            self.draw_footer(frame, keys, theme, head);
        }
    }
}

fn decisions_waiting_text(waiting: usize) -> String {
    format!("{waiting} decision(s) waiting")
}
