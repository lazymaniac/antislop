use super::super::decision_queue::HeadKeys;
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
    let terminal_round = workbench_terminal_round(
        &app.workbench_sessions,
        app.workbench_sessions_after,
        app.details.as_ref(),
        &presentation,
        &terminal_owner,
    );
    let historical_terminal = historical_workbench_terminal(app.details.as_ref(), &terminal_owner);
    let historical_diff = app.historical_diff_selected();
    let areas = super::super::workbench::areas_with_footer(
        frame.area(),
        &presentation,
        app.navigation.focus,
        super::direction::footer_height(app, frame.area(), head),
    );
    app.workbench_areas = areas;
    draw_workbench_chrome(
        frame,
        areas,
        app,
        &presentation,
        &terminal_owner,
        terminal_round,
        theme,
    );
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
    if presentation.tab == WorkbenchTab::Pty {
        let key = app
            .details
            .as_ref()
            .map_or("conversation", |details| details.key.as_str());
        let delivers = app
            .details
            .as_ref()
            .and_then(|details| details.task_id())
            .and_then(|id| app.view.tasks.iter().find(|task| task.id == id))
            .is_some_and(|task| task.change_kind.has_delivery());
        let pad_x = u16::from(areas.content.width >= 80) * 2;
        let pad_y = u16::from(areas.content.height >= 3);
        let tab_bar = Rect::new(
            areas.content.x.saturating_add(pad_x),
            areas.content.y.saturating_add(pad_y),
            areas.content.width.saturating_sub(pad_x * 2),
            areas.content.height.min(1),
        );
        app.workbench_tabs = super::super::workbench::tab_hits(tab_bar, key, delivers);
        frame.render_widget(
            super::super::workbench::tab_line(key, delivers, presentation.tab, theme),
            tab_bar,
        );
    } else if let Some(diff) = &mut app.diff {
        let panel = areas.content.inner(ratatui::layout::Margin::new(
            u16::from(areas.content.width >= 80) * 2,
            u16::from(areas.content.height >= 10),
        ));
        let [heading, tabs, content] = Layout::vertical([
            Constraint::Length(if panel.height >= 16 { 2 } else { 0 }),
            Constraint::Length(if panel.height >= 12 { 2 } else { 1 }),
            Constraint::Min(0),
        ])
        .areas(panel);
        let task = app
            .details
            .as_ref()
            .and_then(|details| details.task_id())
            .and_then(|id| app.view.tasks.iter().find(|task| task.id == id));
        let title = task.map_or("Changes", |task| task.title.as_str());
        let mut label = vec![Span::styled(theme.clean(title), theme.text())];
        if let Some(branch) = &app.view.session_branch {
            label.push(Span::styled(
                format!("    {}", theme.clean(branch)),
                theme.dim(),
            ));
        }
        frame.render_widget(
            Paragraph::new(Line::from(label)),
            Rect::new(heading.x, heading.y, heading.width, 1),
        );
        let (counts, metadata) = diff.workbench_labels(theme);
        let counts_width = unicode_width::UnicodeWidthStr::width(counts.as_str()) as u16;
        if heading.width >= counts_width + 24 {
            frame.render_widget(
                Paragraph::new(counts).style(theme.accent()),
                Rect::new(heading.right() - counts_width, heading.y, counts_width, 1),
            );
        }
        if tabs.height > 1 {
            frame.render_widget(
                Paragraph::new(metadata).style(theme.dim()),
                Rect::new(tabs.x, tabs.y + 1, tabs.width, 1),
            );
        }
        if let Some(details) = &app.details {
            app.workbench_tabs = super::super::workbench::tab_hits(tabs, &details.key, true);
            frame.render_widget(
                super::super::workbench::tab_line(&details.key, true, WorkbenchTab::Diff, theme),
                Rect::new(tabs.x, tabs.y, tabs.width, 1),
            );
        }
        if historical_diff {
            frame.render_widget(
                Paragraph::new(theme.clean("No historical diff is retained for this round."))
                    .style(theme.dim()),
                content,
            );
        } else {
            diff.paint_content(frame, content, &app.view, theme);
        }
    } else if app
        .details
        .as_ref()
        .is_some_and(|details| details.key == "conversation")
        && presentation.tab == WorkbenchTab::Conversation
    {
        let [tabs, chat] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(areas.content);
        frame.render_widget(
            super::super::workbench::tab_line("conversation", false, presentation.tab, theme),
            tabs,
        );
        app.workbench_tabs = super::super::workbench::tab_hits(tabs, "conversation", false);
        app.draw_chat(frame, chat, theme);
    } else if let Some(details) = &mut app.details {
        let content = areas.content.inner(ratatui::layout::Margin::new(
            u16::from(areas.content.width >= 80) * 2,
            u16::from(areas.content.height >= 10),
        ));
        let delivers = details
            .task_id()
            .and_then(|id| app.view.tasks.iter().find(|task| task.id == id))
            .is_some_and(|task| task.change_kind.has_delivery());
        app.workbench_tabs = super::super::workbench::tab_hits(content, &details.key, delivers);
        details.draw_workbench_at(
            frame,
            content,
            Rect::default(),
            &app.view,
            presentation.tab,
            theme,
        );
    }
    if let Some(details) = &mut app.details {
        draw_workbench_terminal(
            frame,
            areas.terminal,
            details,
            &app.view,
            &terminal_view_role,
            presentation.native_input,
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

fn draw_workbench_chrome(
    frame: &mut Frame,
    areas: super::super::workbench::WorkbenchAreas,
    app: &mut App,
    presentation: &WorkbenchPresentation,
    terminal_owner: &str,
    terminal_round: Option<u64>,
    theme: &Theme,
) {
    let role = terminal_owner.split(':').next().unwrap_or(terminal_owner);
    let state = if presentation.native_input {
        "native input"
    } else {
        "preview"
    };
    super::chrome::brand(frame, areas.header, app, theme);
    let context = theme.chrome(&format!(
        "{role} {state} · round {} · {}",
        terminal_round.map_or_else(|| "—".into(), |round| round.to_string()),
        if presentation.pinned {
            "pinned"
        } else {
            "following"
        },
    ));
    let task = app
        .details
        .as_ref()
        .and_then(|details| details.task_id())
        .and_then(|id| app.view.tasks.iter().find(|task| task.id == id));
    let title = task.map_or("Session", |task| task.title.as_str());
    let pane = match app.navigation.focus {
        NavigationFocus::WorkbenchList => "Agents",
        NavigationFocus::WorkbenchTerminal => "Terminal",
        NavigationFocus::Composer => "Message",
        _ => "Content",
    };
    let y = areas.header.y + if areas.header.height >= 4 { 2 } else { 1 };
    let context_width = if areas.header.width >= 80 {
        (unicode_width::UnicodeWidthStr::width(context.as_str()) as u16).min(areas.header.width / 2)
    } else {
        0
    };
    let title_width = areas
        .header
        .width
        .saturating_sub(context_width + u16::from(context_width > 0) * 6 + 18);
    let heading = if areas.header.width < 80 {
        format!("{pane} · {}", theme.clean(title))
    } else {
        format!("{pane} · Workbench / {}", theme.clean(title))
    };
    frame.render_widget(
        Paragraph::new(theme.fit(&theme.chrome(&heading), usize::from(title_width)))
            .style(theme.text()),
        Rect::new(areas.header.x, y, title_width, 1),
    );
    if context_width > 0 {
        frame.render_widget(
            Paragraph::new(theme.fit(&context, usize::from(context_width))).style(theme.dim()),
            Rect::new(
                areas.header.right() - context_width - 21,
                y,
                context_width,
                1,
            ),
        );
    }
    super::chrome::keybar(
        app,
        frame,
        Rect::new(
            areas.header.right().saturating_sub(18).max(areas.header.x),
            y,
            areas.header.width.min(18),
            1,
        ),
        &[
            ("Tasks", KeyCode::Char('b'), KeyModifiers::CONTROL),
            ("Pane", KeyCode::Tab, KeyModifiers::NONE),
        ],
        theme,
    );
    if !areas.separator.is_empty() {
        frame.render_widget(
            Paragraph::new(if theme.ascii { "..." } else { "⋯" })
                .alignment(Alignment::Center)
                .style(theme.faint()),
            areas.separator,
        );
    }
    frame.render_widget(Block::default().style(theme.card()), areas.content);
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
    super::chrome::keybar(
        app,
        frame,
        keys,
        &[
            ("shift ← tabs", KeyCode::Left, KeyModifiers::SHIFT),
            ("shift →", KeyCode::Right, KeyModifiers::SHIFT),
            ("tab panes", KeyCode::Tab, KeyModifiers::NONE),
            ("t terminal", KeyCode::Char('t'), KeyModifiers::NONE),
            ("p pin", KeyCode::Char('p'), KeyModifiers::NONE),
            ("z expand", KeyCode::Char('z'), KeyModifiers::NONE),
            ("esc back", KeyCode::Esc, KeyModifiers::NONE),
            ("ctrl p actions", KeyCode::Char('p'), KeyModifiers::CONTROL),
            ("F1 help", KeyCode::F(1), KeyModifiers::NONE),
        ],
        theme,
    );
}

fn workbench_terminal_round(
    sessions: &[crate::lean::store::SessionInfo],
    sessions_after: u64,
    details: Option<&super::super::Details>,
    presentation: &WorkbenchPresentation,
    owner: &str,
) -> Option<u64> {
    let matching_details = details.filter(|details| details_match_terminal_owner(details, owner));
    matching_details
        .and_then(|details| details.selected_round)
        .or_else(|| {
            matching_details
                .filter(|details| details.fetched_events >= sessions_after)
                .and_then(|details| details.task.as_ref()?.get("round")?.as_u64())
        })
        .or_else(|| {
            sessions
                .iter()
                .filter(|session| session.role == owner)
                .count()
                .checked_sub(1)
                .map(|index| index as u64)
        })
        .or(presentation.round.filter(|_| matching_details.is_some()))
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

#[allow(clippy::too_many_arguments)]
fn draw_workbench_terminal(
    frame: &mut Frame,
    area: Rect,
    details: &mut super::super::Details,
    view: &View,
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
        details.draw_workbench_terminal_for(frame, area, view, role, theme);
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
    let start = super::super::workbench::visible_start(&rows, target, area.height);
    let selected = match target {
        WorkbenchTarget::Session => "conversation",
        WorkbenchTarget::Agent(key) => key,
    };
    let selected_unit = work.for_stage(selected);
    for (index, row) in rows
        .iter()
        .skip(start)
        .take(usize::from(area.height))
        .enumerate()
    {
        let row_area = Rect::new(area.x, area.y + index as u16, area.width, 1);
        let current = row.key == selected;
        let group_selected = !row.stage
            && !row.label.is_empty()
            && work
                .for_stage(&row.key)
                .zip(selected_unit)
                .is_some_and(|(a, b)| a.id == b.id);
        let style = if group_selected {
            theme.selected().patch(if row.label.starts_with(' ') {
                theme.dim()
            } else {
                theme.text()
            })
        } else if current && row.stage {
            theme.accent()
        } else if row.stage || row.label.starts_with(' ') || row.key == "conversation" {
            theme.dim()
        } else {
            theme.text()
        };
        let label = if row.stage {
            let health = crate::lean::tui::graph::health(view, &row.key);
            let status = if row.key == owner
                && view.agents.get(&row.key).is_some_and(|agent| agent.running)
            {
                "live PTY"
            } else {
                health.name()
            };
            let left = format!(
                "  {} {}",
                theme.status_glyph(health.name()),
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
            Paragraph::new(theme.chrome("p · pin this terminal")).style(theme.dim()),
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
        } else if self.navigation.background_focus == Focus::Chat && !self.input.is_empty() {
            ("enter send", KeyCode::Enter, KeyModifiers::NONE)
        } else {
            ("enter inspect", KeyCode::Enter, KeyModifiers::NONE)
        };
        super::chrome::keybar(
            self,
            frame,
            footer,
            &[
                (
                    if self.navigation.compact_secondary {
                        "canvas"
                    } else {
                        "inspector"
                    },
                    KeyCode::Char('b'),
                    KeyModifiers::CONTROL,
                ),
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
                ("h history", KeyCode::Char('h'), KeyModifiers::NONE),
                ("ctrl p actions", KeyCode::Char('p'), KeyModifiers::CONTROL),
                ("F1 help", KeyCode::F(1), KeyModifiers::NONE),
            ],
            theme,
        );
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
        let outcome = self
            .view
            .session_action_outcome()
            .filter(|_| body.height >= 10);
        let [identity, outcome_row, canvas, dock] = Layout::vertical([
            Constraint::Length(if spacious {
                2
            } else {
                u16::from(body.height >= 10)
            }),
            Constraint::Length(u16::from(outcome.is_some())),
            Constraint::Min(0),
            Constraint::Length(super::direction::footer_height(self, area, head)),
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
        if let Some((title, text, tone)) = outcome {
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
