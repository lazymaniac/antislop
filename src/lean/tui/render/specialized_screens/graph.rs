use super::super::super::*;

mod inspector;
mod summary;

impl App {
    /// `spacer_above` says that the row directly above `area` is the header's
    /// blank spacer, so the summary and the upper scroll marker may use it.
    /// Returns how many of the user's decisions the summary tells of.
    pub(super) fn draw_graph(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        spacer_above: bool,
        theme: &Theme,
    ) -> usize {
        let theme = &theme.with_office(self.office_view);
        // Keys and the pointer lay the graph out for the theme on screen.
        self.graph_theme = Some(*theme);
        let (inner, now_area, progress, inspector) = self.graph_areas(frame, area, theme);
        self.now_area = now_area;
        if self.graph_anim.is_some() {
            // The card moves while it grows: keep it in view each frame.
            self.graph_revealed = None;
        }
        let expansion = self.graph_expansion();
        let step = expansion.1;
        let mut graph = self.lay_out_graph(&expansion);
        self.replace_selection(graph.work.card_key(&self.selected));
        self.now_click_targets = progress
            .iter()
            .map(|entry| {
                entry.agent.as_ref().map(|agent| {
                    let key = graph.work.card_key(agent);
                    (
                        agent.clone(),
                        graph.node(&key).is_some_and(|node| node.visible),
                    )
                })
            })
            .collect();
        let focus = self.selected.clone();
        self.follow_work(&graph);
        if self.selected != focus {
            // Another room is open now.
            graph = self.lay_out_graph(&expansion);
        }
        self.keep_graph_selection_visible(&graph);
        if step < graph::FULL_STEP {
            self.center_animated_card(&graph, step);
        }
        // Markers only go in rows the graph owns or was lent: the rows next to
        // `area` hold the header, an outcome or the dock.
        let margins = (
            inner.y > area.y || spacer_above,
            inner.bottom() < area.bottom(),
        );
        let summary = Rect::new(inner.x, area.y.saturating_sub(1), inner.width, 1);
        let told = if spacer_above && theme.office_cards() && !inner.is_empty() {
            self.draw_graph_summary(frame, summary, &graph, theme)
        } else {
            0
        };
        self.draw_graph_position_markers(frame, inner, margins, &graph, theme);
        let mut canvas =
            Canvas::new_window(self.offset.0, self.offset.1, inner.width, inner.height);
        let page = self.told_page(&graph.work);
        graph.render_with(
            &self.view,
            &mut canvas,
            self.relations,
            graph::InFocus {
                card: &self.selected,
                page,
            },
            theme,
            self.scene_tick(),
        );
        canvas.show_with_theme(
            frame.buffer_mut(),
            inner,
            self.offset.0,
            self.offset.1,
            theme,
        );
        if let Some(inspector) = inspector {
            self.draw_graph_inspector(frame, inspector, &graph, theme);
        }
        self.graph_card_area = None;
        if step == graph::FULL_STEP {
            self.draw_expanded_card_panels(frame, inner, &graph, theme);
            self.draw_expanded_entry_arrows(frame, inner, &graph, theme);
        }
        self.draw_progress(frame, now_area, &progress, theme);
        self.draw_agent_menu(frame, inner, theme);
        self.draw_absence(frame, inner, theme);
        told
    }

    fn lay_out_graph(&mut self, (expanded, step): &(Option<String>, u8)) -> std::rc::Rc<Graph> {
        self.graph_layout_cache.get_with_expanded(
            &self.view,
            &self.graph_scope_with_exception(),
            &self.graph_collapsed,
            self.graph_grouping,
            self.graph_viewport,
            graph::LayoutIdentity {
                generation: self.generation,
                expanded: expanded.clone(),
                tab: self.graph_tab,
                step: *step,
            },
        )
    }

    /// Restore incoming arrows after the expanded title has painted its row.
    /// Route coordinates stay in graph space until clipped to the visible
    /// viewport, just like the card panels.
    fn draw_expanded_entry_arrows(
        &self,
        frame: &mut Frame,
        viewport: Rect,
        graph: &Graph,
        theme: &Theme,
    ) {
        let visible = viewport.intersection(frame.area());
        let arrow = theme.chrome("▼");
        for (x, y, style) in graph.expanded_entry_arrows(theme) {
            let screen_x = i32::from(viewport.x) + i32::from(x) - i32::from(self.offset.0);
            let screen_y = i32::from(viewport.y) + i32::from(y) - i32::from(self.offset.1);
            if screen_x < i32::from(visible.x)
                || screen_y < i32::from(visible.y)
                || screen_x >= i32::from(visible.right())
                || screen_y >= i32::from(visible.bottom())
            {
                continue;
            }
            if let Some(cell) = frame
                .buffer_mut()
                .cell_mut((screen_x as u16, screen_y as u16))
            {
                cell.set_symbol(&arrow).set_style(style);
            }
        }
    }

    /// The card being laid out as expanded and how far it has grown: it eases
    /// out over `ANIMATION` both when opening and when closing.
    pub(in crate::lean::tui) fn graph_expansion(&mut self) -> (Option<String>, u8) {
        const ANIMATION: std::time::Duration = std::time::Duration::from_millis(220);
        let Some((key, opening, started)) = self.graph_anim.clone() else {
            return (self.graph_expanded.clone(), graph::FULL_STEP);
        };
        let t = started.elapsed().as_secs_f32() / ANIMATION.as_secs_f32();
        if t >= 1.0 {
            self.graph_anim = None;
            let settled = opening.then_some(key);
            return (settled, graph::FULL_STEP);
        }
        let eased = 1.0 - (1.0 - t).powi(3);
        let full = f32::from(graph::FULL_STEP);
        let grown = (eased * full).round() as u8;
        let step = if opening {
            grown
        } else {
            graph::FULL_STEP - grown
        };
        (Some(key), step)
    }

    /// Scroll so the animated card grows out of (or shrinks into) its
    /// centre: its centre moves from where the card was shown when the
    /// animation began (the viewport centre when closing) to where the fully
    /// opened card is shown, while both edges move outward.
    fn center_animated_card(&mut self, graph: &Graph, step: u8) {
        let Some((key, opening, _)) = self.graph_anim.as_ref() else {
            return;
        };
        let (Some(node), Some((width, height))) = (graph.node(key), self.graph_viewport) else {
            return;
        };
        let (node_x, node_y) = (i32::from(node.x), i32::from(node.y));
        let (node_w, node_h) = (i32::from(node.width), i32::from(node.height));
        let (anchor_x, anchor_y) = self
            .graph_anim_anchor
            .filter(|_| *opening)
            .unwrap_or((i32::from(width) / 2, i32::from(height) / 2));
        let progress = i32::from(step);
        let full = i32::from(graph::FULL_STEP);
        // Measured from the target, so the last steps settle onto it instead
        // of stopping a cell short when `from` is above or left of the view.
        let lerp = |from: i32, to: i32| to + (from - to) * (full - progress) / full;
        // The fully opened card lands where reveal_selected_node puts it.
        let (outer_x, outer_y) =
            expanded_outer_origin(graph, node.x, node.y, node.group.as_deref());
        let settled_offset_x = outer_x
            .saturating_sub(1)
            .min(graph.width.saturating_sub(width));
        let settled_offset_y = outer_y
            .saturating_sub(1)
            .min(graph.height.saturating_sub(height));
        let settled = node_x - i32::from(settled_offset_x);
        let left = lerp(anchor_x - node_w / 2, settled);
        let top = lerp(anchor_y - node_h / 2, node_y - i32::from(settled_offset_y));
        let max_x = i32::from(graph.width.saturating_sub(width));
        let max_y = i32::from(graph.height.saturating_sub(height));
        self.offset.0 = (node_x - left).clamp(0, max_x.max(0)) as u16;
        self.offset.1 = (node_y - top).clamp(0, max_y.max(0)) as u16;
    }

    fn draw_graph_position_markers(
        &mut self,
        frame: &mut Frame,
        viewport: Rect,
        (has_top_margin, has_bottom_margin): (bool, bool),
        graph: &Graph,
        theme: &Theme,
    ) {
        if viewport.is_empty() {
            return;
        }
        let (top, bottom_y) = (self.offset.1, viewport.bottom());
        let (above, below) = graph_vertical_markers(graph, self.offset.1, viewport.height);
        if !above && !below {
            return;
        }

        let style = Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED);
        let x = viewport.x.saturating_add(viewport.width / 2);
        if above && has_top_margin {
            let marker = graph_position_marker_glyph(true, theme.ascii);
            frame
                .buffer_mut()
                .set_string(x, viewport.y - 1, marker, style);
            let place = (x, viewport.y - 1);
            // The end of the row may tell of decisions.
            let width = (viewport.width / 2).saturating_sub(24);
            if theme.office_cards() {
                self.draw_out_of_sight(frame, place, width, |row| row < top, graph, theme);
            }
        }
        if below && has_bottom_margin {
            let marker = graph_position_marker_glyph(false, theme.ascii);
            frame.buffer_mut().set_string(x, bottom_y, marker, style);
            let (place, end) = ((x, bottom_y), top.saturating_add(viewport.height));
            if theme.office_cards() {
                let width = viewport.width / 2;
                self.draw_out_of_sight(frame, place, width, |row| row >= end, graph, theme);
            }
        }
    }

    fn draw_expanded_card_panels(
        &mut self,
        frame: &mut Frame,
        viewport: Rect,
        graph: &Graph,
        theme: &Theme,
    ) {
        let Some(key) = self.graph_expanded.clone() else {
            return;
        };
        let Some(node) = graph.node(&key).cloned().filter(|node| node.visible) else {
            return;
        };
        // The card's real screen position: when the graph is scrolled past
        // its top or left edge it starts outside the viewport, and the panels
        // must be clipped with it instead of sliding along with the scroll.
        let left = i32::from(viewport.x) + i32::from(node.x) - i32::from(self.offset.0);
        let top = i32::from(viewport.y) + i32::from(node.y) - i32::from(self.offset.1);
        let [card, mut title, content] =
            graph::expanded_card_areas(viewport, (left, top), (node.width, node.height));
        if card.is_empty() {
            self.graph_card_area = None;
            return;
        }
        self.graph_card_area = Some(content).filter(|area| !area.is_empty());
        if !title.is_empty() {
            // A dependency entry can share the title row. Keep the title
            // painter out of that cell so its suffix is not cut in half
            // before the final arrow pass restores the route glyph.
            for (x, y, _) in graph.expanded_entry_arrows(theme) {
                let arrow_x = i32::from(viewport.x) + i32::from(x) - i32::from(self.offset.0);
                let arrow_y = i32::from(viewport.y) + i32::from(y) - i32::from(self.offset.1);
                if arrow_y == i32::from(title.y)
                    && arrow_x >= i32::from(title.x)
                    && arrow_x < i32::from(title.right())
                {
                    title.width = title.width.min((arrow_x - i32::from(title.x)) as u16);
                }
            }
            render_card_title(frame, title, self.details.as_ref(), &self.view, &key, theme);
        }
        if content.is_empty() {
            return;
        }
        if self.graph_tab == 0 {
            self.draw_card_details(frame, content, &key, theme);
        }

        if self.graph_tab == 2
            && let Some(diff) = &mut self.diff
        {
            if self
                .details
                .as_ref()
                .is_some_and(|details| details.selected_round.is_some())
            {
                render_card_history_message(
                    frame,
                    content,
                    "No historical diff is retained for this round.",
                    theme,
                );
            } else {
                diff.paint_with_theme(
                    frame,
                    Rect::new(card.x, content.y, card.width, content.height),
                    &self.view,
                    theme,
                );
            }
        }
        let has_round_snapshot = self.details.as_ref().is_some_and(|details| {
            details.key == key && (details.task_id().is_some() || details.selected_round.is_some())
        });
        if has_round_snapshot
            && self.graph_tab == 1
            && let Some(scroll) = render_card_round_data(
                frame,
                content,
                self.graph_card_scroll,
                self.details.as_ref(),
                theme,
            )
        {
            self.graph_card_scroll = scroll;
        }
    }

    /// The Details tab shows the agent's dashboard: its task, state, checks,
    /// findings and history, scrolled within the card.
    fn draw_card_details(&mut self, frame: &mut Frame, content: Rect, key: &str, theme: &Theme) {
        let Some(details) = self
            .details
            .as_mut()
            .filter(|details| details.key == key && details.key != "conversation")
        else {
            return;
        };
        if content.width < 24 || content.height < 3 {
            return;
        }
        frame.render_widget(ratatui::widgets::Clear, content);
        frame.render_widget(Block::default().style(theme.raised()), content);
        // One blank row parts the tabs from the first card.
        let body = Rect::new(content.x, content.y + 1, content.width, content.height - 1);
        details.draw_dashboard(frame, &self.view, body, theme);
    }

    fn graph_areas(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        theme: &Theme,
    ) -> (
        Rect,
        Option<Rect>,
        Vec<crate::lean::tui::view::ProgressEntry>,
        Option<Rect>,
    ) {
        let mut frame_inner = self.draw_graph_frame(frame, area, theme);
        let inspector = if (self.graph_inspector_visible && self.terminal_area.width >= 120
            || self.navigation.compact_secondary)
            && area.width >= 12
            && self.terminal_area.height >= 16
            && area.height >= 10
        {
            if area.width < 90 {
                let inspector = frame_inner;
                frame_inner = Rect::default();
                Some(inspector)
            } else {
                let columns = Layout::horizontal([
                    Constraint::Min(1),
                    Constraint::Length(3),
                    Constraint::Length(41),
                ])
                .areas::<3>(frame_inner);
                frame_inner = columns[0];
                Some(columns[2])
            }
        } else {
            None
        };
        let progress = self.view.now_click_rows(1);
        let graph_area = frame_inner;
        let now_area = None;
        let inner = Rect::new(
            graph_area.x,
            graph_area.y,
            graph_area.width,
            if graph_area.height > 1 {
                graph_area.height - 1
            } else {
                graph_area.height
            },
        );
        if let Some(viewport) = self
            .graph_viewport
            .filter(|viewport| *viewport != (inner.width, inner.height))
        {
            self.anchor_resized_view(viewport, (inner.width, inner.height));
        }
        self.graph_viewport = Some((inner.width, inner.height));
        self.graph_area = Some(inner);
        (inner, now_area, progress, inspector)
    }

    fn draw_graph_inspector(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        graph: &Graph,
        theme: &Theme,
    ) {
        use crate::lean::tui::work_units::InspectorAction;
        use crate::lean::{task_role, tasks::status::NEEDS_USER};
        frame.render_widget(Block::default().style(theme.card()), area);
        let Some(unit) = graph.work.for_stage(&self.selected) else {
            return;
        };
        let selected = self
            .selected_work_stage()
            .unwrap_or_else(|| unit.active_stage(&self.view).id.0.clone());
        self.inspector_area = area;
        let preview_key = (self.active_conversation_key(), selected.clone());
        if self.inspector_preview_key != preview_key {
            self.inspector_preview_key = preview_key;
            self.inspector_preview_offset = 0;
        }
        self.inspector_preview_more = false;
        let content = area.inner(ratatui::layout::Margin::new(2, 2));
        if content.is_empty() {
            return;
        }
        let width = usize::from(content.width);
        let available = usize::from(content.height);
        let mut lines = Vec::new();
        let mut hits = Vec::new();
        let active_task = task_role(&selected)
            .and_then(|(id, _)| self.view.tasks.iter().find(|task| task.id == id));
        let task = active_task.or_else(|| {
            unit.task
                .as_deref()
                .and_then(|id| self.view.tasks.iter().find(|task| task.id == id))
        });
        for stage in &unit.stages {
            let health = graph::health(&self.view, &stage.id.0);
            let stage_task = task_role(&stage.id.0)
                .and_then(|(id, _)| self.view.tasks.iter().find(|t| t.id == id));
            let needs_decision = health == graph::Health::Problem
                && (stage_task.is_some_and(|t| t.status == NEEDS_USER)
                    || unit
                        .approvals_awaiting_user(&self.view)
                        .any(|a| self.view.agent_key(&a.role) == stage.id.0));
            let (glyph, state) = if self.view.paused && health == graph::Health::Working {
                (theme.glyphs().paused.into(), "paused")
            } else if needs_decision {
                ("!".into(), "needs decision")
            } else {
                let glyph = graph::stage_glyph(&self.view, &stage.id.0, theme);
                (glyph, health.name())
            };
            let quiet = self.view.quiet_minutes(&stage.id.0);
            let quiet = quiet.filter(|_| health == graph::Health::Working);
            let state = quiet.map_or_else(
                || state.to_owned(),
                |minutes| format!("quiet for {minutes} min"),
            );
            let style = if stage.id.0 == selected {
                theme.selected()
            } else {
                theme.dim()
            };
            hits.push((lines.len(), InspectorAction::Stage(stage.id.0.clone())));
            lines.push(Line::styled(
                format!("{glyph} {} {} {state}", stage.label, theme.glyphs().dot),
                style,
            ));
        }
        if let Some(task) = task {
            let waiting = match self.view.task_bottleneck_count(&task.id) {
                0 => None,
                1 => Some("1 task waits for this".to_owned()),
                more => Some(format!("{more} tasks wait for this")),
            };
            lines.extend(waiting.map(|waiting| Line::styled(waiting, theme.dim())));
            if let Some(reason) = &task.reason {
                lines.extend(
                    wrap(reason, width)
                        .into_iter()
                        .take(3)
                        .map(|line| Line::styled(line, theme.error())),
                );
            }
        }
        let decisions = unit.decisions(&self.view);
        let has_diff = task.is_some_and(|task| task.change_kind.has_delivery());
        let has_recovery = task.is_some_and(|task| {
            matches!(
                task.status.as_str(),
                "failed" | "needs_user" | "coordinating"
            )
        });
        for member in &unit.stages {
            if let Some((id, _)) = task_role(&member.id.0)
                && let Some(member_task) = self.view.tasks.iter().find(|task| task.id == id)
                && task.is_none_or(|selected| selected.id != member_task.id)
                && let Some(reason) = &member_task.reason
            {
                for line in wrap(&format!("{}: {}", member.label, view::clean(reason)), width) {
                    lines.push(Line::styled(line, theme.error()));
                }
            }
        }
        // Keep exact internal relation endpoints in stage details.
        for ((from, to), link) in &self.view.links {
            if (from == &selected || to == &selected)
                && graph
                    .work
                    .for_stage(from)
                    .is_some_and(|other| other.id == unit.id)
                && graph
                    .work
                    .for_stage(to)
                    .is_some_and(|other| other.id == unit.id)
            {
                for line in wrap(&format!("{from} → {to} · {} messages", link.count), width) {
                    lines.push(Line::styled(line, theme.dim()));
                }
            }
        }
        let action_start = lines.len();
        hits.push((lines.len(), InspectorAction::Pty(selected.clone())));
        lines.push(Line::styled(theme.chrome("PTY · t"), theme.accent()));
        if has_diff {
            hits.push((lines.len(), InspectorAction::Diff(selected.clone())));
            // The room of the office says how much they are.
            let much = task
                .filter(|_| !theme.office_cards())
                .and_then(|task| self.view.change_stat(task))
                .map_or_else(String::new, |stat| {
                    format!(" · {}", view::change_words(stat).join(" "))
                });
            lines.push(Line::styled(
                theme.chrome(&format!("Changes · v{much}")),
                theme.accent(),
            ));
        }
        if has_recovery {
            hits.push((lines.len(), InspectorAction::Recovery(selected.clone())));
            lines.push(Line::styled(
                theme.chrome("Recovery actions · u"),
                theme.decision(),
            ));
        }
        lines.push(Line::styled(
            theme.chrome("m menu · Enter Workbench · Tab stage"),
            theme.dim(),
        ));
        if decisions > 0 {
            lines.push(Line::raw(""));
            lines.push(Line::styled(
                theme.chrome("◇ YOUR DECISION"),
                theme.decision(),
            ));
            // The example is one of the decisions the count just counted, so it
            // comes out of the same query the count used rather than repeating
            // its filter: a dialog still held by the orchestrator, or one that
            // belongs to another card's stages, is in neither set.
            if let Some(approval) = unit.approvals_awaiting_user(&self.view).next() {
                for line in wrap(&view::clean(&approval.summary), width)
                    .into_iter()
                    .take(3)
                {
                    lines.push(Line::styled(line, theme.text()));
                }
            }
            // The count stays; the key it used to name does not. A queued
            // decision is answered from the chat dock, where its options are
            // drawn, so this row informs and claims no click.
            lines.push(Line::styled(
                theme.chrome(&format!("{decisions} pending decision(s) · answer below")),
                theme.decision(),
            ));
        }
        if let Some(integration) = task.and_then(|task| task.integration.as_ref()) {
            let commit = integration["detail"]
                .as_str()
                .and_then(|detail| detail.strip_prefix("committed as "))
                .or_else(|| {
                    (integration["outcome"] == "committed")
                        .then(|| integration["commit"].as_str())
                        .flatten()
                });
            if let Some(commit) = commit {
                lines.extend(
                    wrap(&format!("committed as {commit}"), width)
                        .into_iter()
                        .map(|line| Line::styled(line, theme.dim())),
                );
            }
        }
        let title = task.map_or(unit.title.as_str(), |task| task.title.as_str());
        // The room in the picture beside it bears the same name.
        let on_screen = self
            .graph_landmarks
            .iter()
            .any(|(key, _)| *key == unit.card);
        let named = on_screen && graph::names(graph, &self.view, unit, title, theme);
        let mut body: Vec<_> = crate::lean::tui::theme::wrapped_rows(
            (!named).then_some(title),
            width,
            crate::lean::tui::theme::Paragraphs::Lines,
        )
        .take(available.saturating_sub(1))
        .map(Line::raw)
        .collect();
        let footer_budget = available.saturating_sub(body.len());
        if lines.len() > footer_budget {
            let actions = lines.split_off(action_start);
            let keep = footer_budget.saturating_sub(actions.len());
            lines.truncate(keep);
            hits.retain(|(row, _)| *row < keep || *row >= action_start);
            for (row, _) in &mut hits {
                if *row >= action_start {
                    *row = keep + *row - action_start;
                }
            }
            lines.extend(actions.into_iter().take(footer_budget));
        }
        let preview_height = footer_budget.saturating_sub(lines.len());
        let message_row = body.len();
        let messages = matches!(
            selected.as_str(),
            ORCHESTRATOR | crate::lean::COMMENT_ORCHESTRATOR
        );
        if messages {
            body.resize(body.len() + preview_height, Line::default());
        } else {
            let offset = self.inspector_preview_offset;
            let (mut preview, mut more, top) = inspector::role_window(
                &self.view,
                &selected,
                task,
                width,
                preview_height,
                theme,
                offset,
            );
            if top < offset {
                self.inspector_preview_offset = top;
                (preview, more, _) = inspector::role_window(
                    &self.view,
                    &selected,
                    task,
                    width,
                    preview_height,
                    theme,
                    top,
                );
            }
            self.inspector_preview_more = more;
            let gap = !preview.is_empty() && preview.len() < preview_height;
            body.extend(preview);
            body.extend(gap.then(Line::default));
        }
        let footer_row = body.len();
        self.inspector_hits.extend(
            hits.into_iter()
                .filter(|(row, _)| footer_row + *row < available)
                .map(|(row, action)| {
                    (
                        Rect::new(
                            content.x,
                            content.y + (footer_row + row) as u16,
                            content.width,
                            1,
                        ),
                        action,
                    )
                }),
        );
        body.extend(lines);
        frame.render_widget(Paragraph::new(body).style(theme.text()), content);
        if messages {
            let conversation = self.active_conversation_key();
            let height = preview_height.min(available.saturating_sub(message_row));
            self.inspector_messages.draw(
                frame,
                Rect::new(
                    content.x,
                    content.y + message_row as u16,
                    content.width,
                    height as u16,
                ),
                &self.view,
                &conversation,
                &selected,
                theme,
            );
        }
    }

    fn draw_graph_frame(&self, frame: &mut Frame, area: Rect, theme: &Theme) -> Rect {
        if self.graph_link_source.is_none()
            && !self.graph_scope.is_filtered()
            && self.graph_grouping == graph::GroupingMode::Dependency
            && self.relations == Relations::default()
        {
            return area;
        }
        let fill = theme.overlay();
        let title = if let Some(src) = &self.graph_link_source {
            truncate(
                &format!(" 🔗 LINKING FROM {src} (Enter/l: toggle edge, Esc: cancel) "),
                usize::from(area.width.saturating_sub(4)),
            )
        } else {
            graph_title(
                &self.relations.name(),
                self.graph_scope.is_filtered(),
                self.graph_grouping.name(),
                area.width.saturating_sub(4),
            )
        };
        let title = theme.chrome(&title);
        let title_style = if self.graph_link_source.is_some() {
            theme.warning()
        } else {
            theme.dim()
        };
        let block = Block::default()
            .style(fill)
            .title(Span::styled(title, title_style));
        let inner = block.inner(area);
        frame.render_widget(block, area);
        inner
    }

    /// A smaller viewport has to scroll further to the selection, so coming
    /// back to an earlier size first returns to the scroll it had there. The
    /// selection is then revealed in the layout rebuilt for this viewport,
    /// which moves nothing if it is already in sight.
    fn anchor_resized_view(&mut self, from: (u16, u16), to: (u16, u16)) {
        self.follow_resize_anchors();
        let earlier = self
            .graph_resize_anchors
            .change_views((from, self.offset), to);
        self.offset = earlier.unwrap_or(self.offset);
        self.graph_revealed = None;
        self.graph_landmarks.clear();
    }

    fn follow_resize_anchors(&mut self) {
        let mut anchors = std::mem::take(&mut self.graph_resize_anchors);
        anchors.follow(self);
        self.graph_resize_anchors = anchors;
    }

    fn keep_graph_selection_visible(&mut self, graph: &Graph) {
        self.repair_graph_selection(graph);
        // Every frame, so that returning to a card or layout later does not
        // bring back a scroll from before it was left.
        self.follow_resize_anchors();
        self.stay_at_landmark(graph);
        self.fit_graph_offset(graph);
        // The view follows the selection only when it moves, so the user
        // can scroll away from it.
        if self.graph_revealed.as_deref() != Some(self.selected.as_str()) {
            if std::mem::take(&mut self.graph_centers)
                && let (Some(node), Some((_, height))) =
                    (graph.node(&self.selected), self.graph_viewport)
            {
                self.offset.1 = node.mid_y().saturating_sub(height / 2);
                self.fit_graph_offset(graph);
            }
            self.reveal_selected_node(graph);
            self.graph_revealed = Some(self.selected.clone());
        }
        self.remember_landmarks(graph);
    }

    /// Rooms of the office open and close while the user looks at another
    /// one: what was on screen stays where it was.
    fn stay_at_landmark(&mut self, graph: &Graph) {
        let same_focus = self.graph_revealed.as_deref() == Some(self.selected.as_str());
        let mut landmarks = self.graph_landmarks.iter();
        let landmark = landmarks.find(|(key, _)| same_focus || *key != self.selected);
        let Some((node, was)) = landmark.and_then(|(key, was)| Some((graph.node(key)?, *was)))
        else {
            return;
        };
        if node.visible {
            let moved = i32::from(node.y) - i32::from(was);
            self.offset.1 = (i32::from(self.offset.1) + moved).max(0) as u16;
        }
    }

    /// The card in focus, if it is on screen, and the uppermost one that is.
    fn remember_landmarks(&mut self, graph: &Graph) {
        let rows = self.graph_viewport.map_or(0, |(_, height)| height);
        let rows = self.offset.1..self.offset.1.saturating_add(rows);
        self.graph_landmarks = graph.landmarks(&self.selected, rows);
    }

    fn repair_graph_selection(&mut self, graph: &Graph) {
        if graph.node(&self.selected).is_some_and(|node| node.visible) {
            return;
        }
        let worker = self
            .selected
            .split_once(':')
            .map(|(_, id)| format!("worker:{id}"));
        self.graph_visibility_exception = None;
        let selected = worker
            .filter(|key| graph.node(key).is_some_and(|node| node.visible))
            .or_else(|| {
                graph
                    .nodes
                    .iter()
                    .find(|node| node.visible && node.key == ORCHESTRATOR)
                    .map(|node| node.key.clone())
            })
            .or_else(|| {
                graph
                    .nodes
                    .iter()
                    .find(|node| node.visible)
                    .map(|node| node.key.clone())
            })
            .unwrap_or_else(|| ORCHESTRATOR.into());
        self.replace_selection(selected);
    }

    fn fit_graph_offset(&mut self, graph: &Graph) {
        let Some((width, height)) = self.graph_viewport else {
            return;
        };
        let height = height - self.rows_under_menu(height);
        self.offset.0 = self.offset.0.min(graph.width.saturating_sub(width));
        self.offset.1 = self.offset.1.min(graph.height.saturating_sub(height));
    }

    fn reveal_selected_node(&mut self, graph: &Graph) {
        let Some(node) = graph.node(&self.selected) else {
            return;
        };
        let (left, top) = &mut self.offset;
        if self.graph_expanded.as_deref() == Some(self.selected.as_str()) {
            // Keep the unit frame's outer edge one cell inside the viewport.
            let (outer_x, outer_y) =
                expanded_outer_origin(graph, node.x, node.y, node.group.as_deref());
            *left = outer_x.saturating_sub(1).min(
                graph
                    .width
                    .saturating_sub(self.graph_viewport.map_or(0, |v| v.0)),
            );
            *top = outer_y.saturating_sub(1).min(
                graph
                    .height
                    .saturating_sub(self.graph_viewport.map_or(0, |v| v.1)),
            );
            return;
        }
        reveal_axis(
            left,
            node.x,
            node.width,
            self.graph_viewport.map_or(0, |v| v.0),
            3,
        );
        let rows = self.graph_viewport.map_or(0, |v| v.1);
        let menu = self.agent_menu.as_ref();
        let rows = rows - menu.map_or(0, |menu| menu.rows_over(rows));
        let (y, height) = graph.shown_around(&self.view, node, rows);
        reveal_tall_axis(top, y, height, rows);
    }

    fn draw_progress(
        &self,
        frame: &mut Frame,
        area: Option<Rect>,
        progress: &[crate::lean::tui::view::ProgressEntry],
        theme: &Theme,
    ) {
        let Some(area) = area else {
            return;
        };
        let width = usize::from(area.width.saturating_sub(4));
        let lines = progress
            .iter()
            .take(usize::from(area.height.saturating_sub(2)))
            .map(|entry| Line::raw(truncate(&entry.text, width)))
            .collect::<Vec<_>>();
        frame.render_widget(
            Paragraph::new(lines).block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_style(theme.separator(false))
                    .border_set(theme.borders())
                    .title(" now ")
                    .padding(ratatui::widgets::Padding::horizontal(1)),
            ),
            area,
        );
    }
}

/// An open card's title row: its task and status as of the round shown, then
/// that round and how to reach the others.
fn render_card_title(
    frame: &mut Frame,
    row: Rect,
    details: Option<&Details>,
    view: &View,
    key: &str,
    theme: &Theme,
) {
    let separator = theme.chrome("·");
    if row.width < 4 {
        return;
    }
    let details = details.filter(|details| details.key == key);
    let task = key
        .split_once(':')
        .and_then(|(_, id)| view.tasks.iter().find(|task| task.id == id));
    let snapshot = |field: &str| {
        details
            .and_then(|details| details.task.as_ref())
            .and_then(|task| task[field].as_str())
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    let heading = match task {
        Some(task) => {
            let title = snapshot("title").unwrap_or_else(|| task.title.clone());
            let status = snapshot("status").unwrap_or_else(|| task.status.clone());
            if status.is_empty() {
                title
            } else {
                format!("{title} {separator} {status}")
            }
        }
        None => graph::agent_heading(view, key, theme),
    };
    let mut spans = vec![Span::styled(
        theme.clean(&heading),
        theme.title().add_modifier(Modifier::BOLD),
    )];
    if let Some(round) = task.map(|task| round_label(details, task.round, theme)) {
        spans.push(Span::styled(
            format!(" {separator} {round}"),
            theme.accent(),
        ));
    }
    let line = Line::from(spans);
    let width = usize::from(row.width);
    let line = if line.width() > width {
        // Keep the round in view: the heading gives way first.
        let round = line.spans.get(1).map(|span| span.content.to_string());
        let room = width.saturating_sub(
            round
                .as_deref()
                .map_or(0, unicode_width::UnicodeWidthStr::width),
        );
        let mut spans = vec![Span::styled(
            truncate(&line.spans[0].content, room.max(8).min(width)),
            line.spans[0].style,
        )];
        if let Some(round) = round.filter(|_| room >= 8) {
            spans.push(Span::styled(round, theme.accent()));
        }
        Line::from(spans)
    } else {
        line
    };
    frame.render_widget(
        Paragraph::new(line).style(theme.card_header()),
        row.intersection(frame.area()),
    );
}

/// The round an open task card shows, its place among the retained rounds,
/// and the keys that move to the neighbouring ones.
fn round_label(details: Option<&Details>, latest: u64, theme: &Theme) -> String {
    let mut rounds = details.map_or_else(Vec::new, |details| details.available_rounds.clone());
    let latest = if latest > 0 {
        latest
    } else {
        rounds
            .last()
            .copied()
            .or_else(|| details.and_then(|details| details.task.as_ref()?.get("round")?.as_u64()))
            .unwrap_or(0)
    };
    if latest == 0 && rounds.is_empty() {
        return "round unavailable".to_owned();
    }
    if !rounds.contains(&latest) {
        rounds.push(latest);
        rounds.sort_unstable();
    }
    let selected = details
        .and_then(|details| details.selected_round)
        .unwrap_or(latest);
    let position = rounds
        .iter()
        .position(|round| *round == selected)
        .unwrap_or(0)
        + 1;
    let mut label = format!("Round {selected} ({position}/{})", rounds.len());
    if position > 1 {
        label.push_str(&theme.chrome(" · , previous"));
    }
    if position < rounds.len() {
        label.push_str(&theme.chrome(" · . next"));
    }
    label
}

/// Draws the selected round's results from `scroll`; returns the scroll the
/// page settled at.
fn render_card_round_data(
    frame: &mut Frame,
    area: Rect,
    scroll: usize,
    details: Option<&Details>,
    theme: &Theme,
) -> Option<usize> {
    let Some(details) = details else {
        render_card_history_message(frame, area, "Round data is unavailable.", theme);
        return None;
    };
    if details.task.is_none() {
        let message = if let Some(error) = details.fetch_error.as_deref() {
            format!("Round data unavailable: {error}")
        } else if details.fetch_in_flight {
            "Loading selected round data…".to_owned()
        } else {
            "No stored data is available for this round.".to_owned()
        };
        render_card_history_message(frame, area, &message, theme);
        return None;
    }
    if let Some(document) = details.documents.get("result") {
        match document.viewport_filtered(
            usize::from(area.width),
            usize::from(area.height),
            scroll,
            false,
            "",
        ) {
            Ok(Some(page)) => {
                let settled = page.scroll;
                frame.render_widget(
                    Paragraph::new(
                        page.lines
                            .into_iter()
                            .map(|(_, line)| Line::raw(theme.clean(&line)))
                            .collect::<Vec<_>>(),
                    )
                    .style(theme.text()),
                    area,
                );
                return Some(settled);
            }
            Ok(None) => {
                render_card_history_message(frame, area, "Preparing selected round results…", theme)
            }
            Err(error) => render_card_history_message(
                frame,
                area,
                &format!("Could not render selected round results: {error}"),
                theme,
            ),
        }
    } else {
        render_card_history_message(
            frame,
            area,
            "No result data is retained for this round.",
            theme,
        );
    }
    None
}

fn render_card_history_message(frame: &mut Frame, area: Rect, message: &str, theme: &Theme) {
    frame.render_widget(
        Paragraph::new(theme.clean(message)).style(theme.dim()),
        area,
    );
}

fn graph_vertical_markers(graph: &Graph, offset_y: u16, viewport_height: u16) -> (bool, bool) {
    let bottom = offset_y.saturating_add(viewport_height);
    graph
        .nodes
        .iter()
        .filter(|node| node.visible)
        .fold((false, false), |(above, below), node| {
            (
                above || node.y < offset_y,
                below || node.y.saturating_add(node.height) > bottom,
            )
        })
}

fn expanded_outer_origin(graph: &Graph, x: u16, y: u16, group: Option<&str>) -> (u16, u16) {
    group
        .and_then(|group| {
            graph
                .frames
                .iter()
                .find(|frame| frame.key == group && frame.visible)
        })
        .map_or((x, y), |frame| (frame.x, frame.y))
}

fn graph_position_marker_glyph(above: bool, ascii: bool) -> &'static str {
    match (above, ascii) {
        (true, true) => "^",
        (false, true) => "v",
        (true, false) => "↑",
        (false, false) => "↓",
    }
}

/// The longest title that fits `width` between the corners: the keys go
/// first, then the labels, rather than cutting a word in half.
fn graph_title(relations: &str, filtered: bool, grouping: &str, width: u16) -> String {
    let cards = if filtered { "some" } else { "all" };
    [
        format!(
            " Canvas · relations: {relations} (1-4) · cards: {cards} (f) · groups: {grouping} (g) · flow: e/a/S/l "
        ),
        format!(
            " Canvas · relations: {relations} (1-4) · cards: {cards} (f) · groups: {grouping} (g) "
        ),
        format!(" Canvas · relations: {relations} · cards: {cards} · groups: {grouping} "),
        format!(" Canvas · {relations} · {cards} · {grouping} "),
        format!(" Canvas · {relations} "),
    ]
    .into_iter()
    .find(|title| unicode_width::UnicodeWidthStr::width(title.as_str()) <= usize::from(width))
    .unwrap_or_else(|| " Canvas ".into())
}

fn reveal_axis(offset: &mut u16, start: u16, size: u16, viewport: u16, margin: u16) {
    if start < *offset {
        *offset = start.saturating_sub(margin);
    } else if start.saturating_add(size).saturating_add(margin) > offset.saturating_add(viewport) {
        // A card wider than the viewport shows its left, where its text starts.
        *offset = start
            .saturating_add(size)
            .saturating_add(margin)
            .saturating_sub(viewport)
            .min(start);
    }
}

fn reveal_tall_axis(offset: &mut u16, start: u16, size: u16, viewport: u16) {
    if size > viewport {
        let last = start.saturating_add(size).saturating_sub(viewport);
        if *offset < start || *offset > last {
            *offset = start;
        }
    } else if start < *offset {
        *offset = start;
    } else if start.saturating_add(size) > offset.saturating_add(viewport) {
        *offset = start.saturating_add(size).saturating_sub(viewport);
    }
}

#[cfg(test)]
mod tests {
    use super::{graph_position_marker_glyph, graph_title, graph_vertical_markers, reveal_axis};
    use crate::lean::tui::{graph::Graph, view::View};
    use ratatui::style::{Modifier, Style};

    #[test]
    fn graph_position_markers_have_ascii_and_visible_no_color_styles() {
        assert_eq!(graph_position_marker_glyph(true, false), "↑");
        assert_eq!(graph_position_marker_glyph(false, false), "↓");
        assert_eq!(graph_position_marker_glyph(true, true), "^");
        assert_eq!(graph_position_marker_glyph(false, true), "v");

        let marker_style = Style::default().add_modifier(Modifier::BOLD | Modifier::REVERSED);
        assert!(marker_style.add_modifier.contains(Modifier::BOLD));
        assert!(marker_style.add_modifier.contains(Modifier::REVERSED));
    }

    #[test]
    fn graph_position_marker_conditions_respect_viewport_boundaries() {
        let mut graph = Graph::new(&View::default());
        for node in &mut graph.nodes {
            node.visible = false;
        }
        let node = &mut graph.nodes[0];
        node.visible = true;
        node.y = 5;
        node.height = 3;

        assert_eq!(graph_vertical_markers(&graph, 0, 8), (false, false));
        assert_eq!(graph_vertical_markers(&graph, 0, 7), (false, true));
        assert_eq!(graph_vertical_markers(&graph, 8, 1), (true, false));
        assert_eq!(graph_vertical_markers(&graph, 0, 0), (false, true));
    }

    #[test]
    fn a_card_wider_than_the_viewport_is_revealed_from_its_left() {
        let revealed = |start, size, viewport| {
            let mut offset = 0;
            reveal_axis(&mut offset, start, size, viewport, 3);
            offset
        };
        assert_eq!(revealed(20, 16, 12), 20);
        assert_eq!(revealed(20, 16, 18), 20);
        assert_eq!(revealed(20, 16, 30), 9);
    }

    #[test]
    fn graph_title_drops_its_keys_before_cutting_a_word() {
        let full = graph_title("DRM", false, "dependencies", 200);
        assert_eq!(
            full,
            " Canvas · relations: DRM (1-4) · cards: all (f) · groups: dependencies (g) · flow: e/a/S/l "
        );
        // A phone-wide panel: the keys go, every word stays whole.
        let narrow = graph_title("DRM", false, "dependencies", 68);
        assert_eq!(
            narrow,
            " Canvas · relations: DRM · cards: all · groups: dependencies "
        );
        assert_eq!(
            graph_title("DRM", true, "status", 30),
            " Canvas · DRM · some · status "
        );
        assert_eq!(graph_title("DRM", false, "dependencies", 4), " Canvas ");
    }
}
