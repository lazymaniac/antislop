use super::super::decision_queue::HeadKeys;
use super::super::input_owner::Mode;
use super::super::keymap;
use super::super::*;
use ratatui::layout::Alignment;

mod graph;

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
    let plan = app.plan_view.as_mut().unwrap();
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
    let historical_terminal = historical_workbench_terminal(app.details.as_ref(), &terminal_owner);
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
        draw_workbench_list(
            frame,
            areas.list,
            &app.view,
            &app.navigation.target,
            &terminal_owner,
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
                .and_then(|id| app.view.tasks.iter().find(|task| task.id == id))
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
    if let Some(details) = &mut app.details {
        draw_workbench_terminal(
            frame,
            areas.terminal,
            details,
            &terminal_view_role,
            native_input,
            historical_terminal,
            theme,
        );
        if presentation.tab == WorkbenchTab::Pty {
            app.text_area = Some(details.native_areas[0]);
            app.text_origin = 0;
        } else if app.diff.is_none() && details.key != "conversation" {
            app.text_area = Some(details.text_area);
            app.text_origin = details.scroll;
        }
    }
    if let Some(notice) = &app.notice {
        frame.render_widget(
            Paragraph::new(theme.clean(notice)).style(theme.warning()),
            Rect::new(
                areas.footer.x,
                areas.footer.bottom().saturating_sub(1),
                areas.footer.width,
                1,
            ),
        );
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
    let actions = keymap::entry(Command::Palette, "actions");
    let typing = keymap::entry(Command::Compose, "type");
    let help = keymap::entry(Command::Help, "help");
    super::chrome::keybar(
        app,
        frame,
        keys,
        &[
            (actions.0.as_str(), actions.1, actions.2),
            (typing.0.as_str(), typing.1, typing.2),
            ("b tasks", KeyCode::Char('b'), KeyModifiers::NONE),
            ("shift ← tabs", KeyCode::Left, KeyModifiers::SHIFT),
            ("shift →", KeyCode::Right, KeyModifiers::SHIFT),
            ("tab panes", KeyCode::Tab, KeyModifiers::NONE),
            ("t terminal", KeyCode::Char('t'), KeyModifiers::NONE),
            ("P pin", KeyCode::Char('P'), KeyModifiers::NONE),
            ("z expand", KeyCode::Char('z'), KeyModifiers::NONE),
            ("esc back", KeyCode::Esc, KeyModifiers::NONE),
            (help.0.as_str(), help.1, help.2),
        ],
        theme,
    );
}

fn historical_workbench_terminal(details: Option<&super::super::Details>, owner: &str) -> bool {
    details.is_some_and(|details| {
        details.selected_round.is_some()
            && !details.resume_round
            && details_match_terminal_owner(details, owner)
    })
}

fn details_match_terminal_owner(details: &super::super::Details, owner: &str) -> bool {
    details.composer_recipient(&details.key) == owner
        || details.task_uuid.as_deref().is_some_and(|task| {
            owner
                .split_once(':')
                .is_some_and(|(_, owner_task)| owner_task == task)
        })
}

fn draw_workbench_terminal(
    frame: &mut Frame,
    area: Rect,
    details: &mut super::super::Details,
    role: &str,
    native_input: bool,
    historical: bool,
    theme: &Theme,
) {
    if historical {
        details.native_focus = false;
        details.native_areas = [Rect::default(); 2];
        frame.render_widget(
            Paragraph::new(
                theme.clean(
                    "Historical PTY is read-only; no retained terminal snapshot is available.",
                ),
            )
            .style(theme.dim()),
            area,
        );
    } else {
        details.native_focus = native_input;
        details.draw_workbench_terminal_for(frame, area, role, theme);
    }
}

fn draw_workbench_list(
    frame: &mut Frame,
    area: Rect,
    view: &View,
    target: &WorkbenchTarget,
    owner: &str,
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
        let style = if group_selected {
            theme.selected().patch(style)
        } else {
            style
        };
        let label = if row.stage {
            let health = crate::lean::tui::graph::health(view, &row.key);
            let status = if !view.execution_queue.contains_key(&row.key)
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
                crate::lean::tui::graph::stage_glyph(view, &row.key, theme),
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
        let task = owner.split_once(':').and_then(|(_, id)| {
            view.tasks
                .iter()
                .find(|task| task.id == id || task.uuid.as_deref() == Some(id))
        });
        let title = task.map_or("Session", |task| task.title.as_str());
        let role = owner.split(':').next().unwrap_or(owner);
        frame.render_widget(
            Paragraph::new("TERMINAL FOLLOWS").style(theme.dim()),
            Rect::new(area.x, area.bottom() - 4, area.width, 1),
        );
        frame.render_widget(
            Paragraph::new(theme.fit(&format!("{title} / {role}"), usize::from(area.width)))
                .style(theme.text()),
            Rect::new(area.x, area.bottom() - 3, area.width, 1),
        );
        frame.render_widget(
            Paragraph::new(theme.chrome("P · pin this terminal")).style(theme.dim()),
            Rect::new(area.x, area.bottom() - 1, area.width, 1),
        );
    }
}

impl App {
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
        let pause = if self.view.paused {
            "space continue"
        } else {
            "space pause"
        };
        // The row names the keys as they behave here and now, and it reads the
        // head's own claim so it can never promise a key the head took. Enter
        // has three owners: the queued head answers with it while it holds the
        // chat surface; a written draft still sends with it where the terminal
        // cannot tell the two send chords apart, which is why the head left it
        // alone; and wherever neither holds it, the canvas opens what it has
        // selected. The option keys follow the head's `selection` claim.
        let claimed = head.map_or(HeadKeys::NONE, |head| head.claimed_keys());
        let confirm = if let Some(head) = head.filter(|_| claimed.confirm) {
            head.confirm_key
        } else {
            ("enter inspect", KeyCode::Enter, KeyModifiers::NONE)
        };
        let actions = keymap::entry(Command::Palette, "actions");
        let typing = keymap::entry(Command::Compose, "type");
        let history = keymap::entry(Command::Plans, "history");
        let help = keymap::entry(Command::Help, "help");
        let inspector = if self.navigation.compact_secondary {
            "b canvas"
        } else {
            "b inspector"
        };
        let mut hints = vec![
            (actions.0.as_str(), actions.1, actions.2),
            (typing.0.as_str(), typing.1, typing.2),
            (history.0.as_str(), history.1, history.2),
            (help.0.as_str(), help.1, help.2),
            (
                if claimed.selection {
                    "↑ ↓ choice"
                } else {
                    "↑ ↓ focus"
                },
                KeyCode::Down,
                KeyModifiers::NONE,
            ),
            confirm,
            (pause, KeyCode::Char(' '), KeyModifiers::NONE),
        ];
        if self.navigation.background_focus == Focus::Graph && self.diff.is_none() {
            hints.insert(1, (inspector, KeyCode::Char('b'), KeyModifiers::NONE));
        }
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
        // the queue's count of what it can actually draw.
        let pending = self.decisions_waiting();
        let status_area = super::chrome::brand(frame, identity, self, theme);
        if pending > 0 && identity.height > 1 && identity.width >= 60 {
            frame.render_widget(
                Paragraph::new(theme.chrome(&decisions_waiting_text(pending)))
                    .style(theme.decision()),
                Rect::new(identity.right().saturating_sub(22), identity.y + 1, 22, 1),
            );
        }
        if has_outcome && let Some((title, text, tone)) = self.view.session_action_outcome() {
            let line = format!("{} · {}", title, view::clean_line(text));
            frame.render_widget(
                Paragraph::new(theme.fit(&theme.chrome(&line), usize::from(outcome_row.width)))
                    .style(super::transcript_cards::tone_style(&tone, theme)),
                outcome_row,
            );
        }
        self.draw_graph(frame, canvas, theme);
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
