use super::*;
use crate::lean::tui::render::clear_of_mode_badge;
use ratatui::layout::Rect;
use unicode_width::UnicodeWidthStr;

impl ConfigEditor {
    pub fn draw(&self, frame: &mut Frame) {
        self.draw_themed(frame, &Theme::from_env());
    }

    pub(in crate::lean::tui) fn draw_themed(&self, frame: &mut Frame, theme: &Theme) {
        self.draw_with_theme(
            frame,
            theme,
            crate::lean::paths::config_dir()
                .ok()
                .map(|p| p.join("antislop.toml"))
                .as_deref(),
        );
    }

    pub fn draw_with_theme(
        &self,
        frame: &mut Frame,
        theme: &Theme,
        global: Option<&std::path::Path>,
    ) {
        let area = frame.area();
        if area.width < 12 || area.height < 5 {
            return;
        }
        frame.render_widget(Clear, area);
        frame.render_widget(
            ratatui::widgets::Block::default().style(theme.overlay()),
            area,
        );
        if area.width < 40 || area.height < 9 {
            self.draw_compact(frame, area, theme);
            return;
        }
        let footer = |panel: Rect| {
            let width = usize::from(panel.width.min(area.width.saturating_sub(3)));
            if self.pending {
                return vec!["Applying...".to_owned()];
            }
            key_rows(
                &[
                    "Ctrl+S save/apply",
                    "Ctrl+N add",
                    "Ctrl+D delete",
                    "Ctrl+R refresh",
                    "Ctrl+O models",
                    "Esc close",
                ],
                " | ",
                width,
            )
        };
        let mut panel = super::super::panel_area(area, 84);
        if usize::from(panel.height) < footer(panel).len() + 4 {
            panel = area;
        }
        let actions = footer(panel);
        frame.render_widget(
            ratatui::widgets::Block::default().style(theme.panel()),
            panel,
        );
        let origin = if global == Some(std::path::Path::new(&self.path)) {
            "global"
        } else {
            "project"
        };
        let title = Line::styled(
            theme.clean(&format!("Configuration ({origin}): {}", self.path)),
            theme.title(),
        );
        let footer_y = panel.bottom().saturating_sub(actions.len() as u16 + 1);
        let content_y = (panel.y + 2).min(footer_y);
        let content_height = footer_y.saturating_sub(content_y);
        let left_width = (panel.width / 4)
            .clamp(14, 24)
            .min(panel.width.saturating_sub(1));
        let left = Rect::new(panel.x, content_y, left_width, content_height);
        let right = Rect::new(
            left.right().saturating_add(1).min(panel.right()),
            content_y,
            panel.right().saturating_sub(left.right().saturating_add(1)),
            content_height,
        );
        frame.render_widget(
            Paragraph::new(vec![title]),
            Rect::new(panel.x, panel.y, panel.width, 1),
        );
        frame.render_widget(
            Paragraph::new(Line::raw("Running turns finish with their old profile.")),
            Rect::new(panel.x, panel.y.saturating_add(1), panel.width, 1),
        );

        let sections = self.sections();
        let active = self
            .fields
            .get(self.selected)
            .map(|field| field.path[0].as_str());
        let section_rows: Vec<Line<'static>> = sections
            .iter()
            .map(|(name, count)| {
                let selected = Some(name.as_str()) == active;
                let style = if selected {
                    theme.selected()
                } else {
                    theme.text()
                };
                let label = format!("{} {} ({count})", if selected { ">" } else { " " }, name);
                Line::styled(super::super::sanitize_line(&label), style)
            })
            .collect();
        frame.render_widget(Paragraph::new(section_rows), left);

        let active_fields: Vec<(usize, &Field)> = self
            .fields
            .iter()
            .enumerate()
            .filter(|(_, field)| Some(field.path[0].as_str()) == active)
            .collect();
        let selected_local = active_fields
            .iter()
            .position(|(index, _)| *index == self.selected)
            .unwrap_or(0);
        let viewport = usize::from(right.height.saturating_sub(1));
        let start = selected_local.saturating_sub(viewport.saturating_sub(1));
        let mut lines = Vec::new();
        if let Some(name) = active {
            lines.push(Line::styled(
                format!("{name}: {} fields", active_fields.len()),
                theme.accent(),
            ));
        }
        lines.extend(
            active_fields
                .iter()
                .skip(start)
                .take(viewport)
                .map(|(index, field)| {
                    self.field_line(*index, field, theme, usize::from(right.width))
                }),
        );
        frame.render_widget(Paragraph::new(lines), right);

        let status = self.status_line();
        frame.render_widget(
            Paragraph::new(
                actions
                    .iter()
                    .map(|row| Line::styled(super::super::sanitize_line(row), theme.accent()))
                    .chain([Line::styled(
                        super::super::sanitize_line(&status),
                        theme.dim(),
                    )])
                    .collect::<Vec<_>>(),
            ),
            clear_of_mode_badge(
                Rect::new(
                    panel.x,
                    footer_y,
                    panel.width,
                    panel.bottom().saturating_sub(footer_y),
                ),
                frame.area(),
            ),
        );
        if self.model_picker.is_some() {
            self.draw_model_picker(frame, theme);
        } else if let Some((_, field)) = active_fields
            .iter()
            .find(|(index, _)| *index == self.selected)
            && let Some(y) = self.field_cursor_row(right, selected_local, start, field)
        {
            let width = usize::from(right.width);
            let prefix = format!("{} = ", field.path.join("."));
            let prefix_width = prefix.width().min(width);
            let (column, _) = field
                .input
                .visual_cursor(width.saturating_sub(prefix_width).max(1));
            frame.set_cursor_position((
                right.x + (prefix_width + usize::from(column)).min(width.saturating_sub(1)) as u16,
                y,
            ));
        }
    }

    /// The model picker overlay: the discovered candidates, the discovery
    /// state, and its own navigation keys. Never edits the field directly;
    /// confirming writes the candidate into it. A listing that fell back to
    /// the catalog renders the raw failure, the source line and the catalog
    /// candidates together — the status never hides the candidate list.
    fn draw_model_picker(&self, frame: &mut Frame, theme: &Theme) {
        let area = frame.area();
        if area.width < 40 || area.height < 9 {
            return;
        }
        let target = self
            .model_picker
            .as_ref()
            .map(|picker| picker.profile_path.join("."))
            .unwrap_or_default();
        let mut lines = vec![Line::styled(format!("Models for {target}"), theme.title())];
        let discovery = self.discovery.as_ref();
        match discovery {
            Some(state) if state.inflight => lines.push(Line::raw("Discovering models...")),
            Some(state) => {
                if let Some(error) = &state.status {
                    lines.push(Line::styled(
                        super::super::sanitize_line(error),
                        theme.error(),
                    ));
                }
                let source = match (&state.source, &state.status) {
                    (crate::config::ListingSource::Live, _) => "Source: provider CLI",
                    (_, Some(_)) => "Source: built-in catalog (live listing failed)",
                    (_, None) => "Source: built-in catalog",
                };
                lines.push(Line::styled(source, theme.dim()));
                if state.candidates.is_empty() {
                    // Defensive only: after the catalog fallback every kind
                    // has at least one candidate, so this branch is reached
                    // only when nothing failed and nothing listed.
                    if state.status.is_none() {
                        lines.push(Line::raw("No models reported by the provider CLI."));
                    }
                } else {
                    let selected = self
                        .model_picker
                        .as_ref()
                        .map_or(0, |picker| picker.selected);
                    for (index, candidate) in state.candidates.iter().enumerate() {
                        let marker = if index == selected { ">" } else { " " };
                        let style = if index == selected {
                            theme.selected()
                        } else {
                            theme.text()
                        };
                        lines.push(Line::styled(
                            format!("{marker} {}", super::super::sanitize_line(candidate)),
                            style,
                        ));
                    }
                }
            }
            None => lines.push(Line::raw("Discovery state is unavailable.")),
        }
        lines.push(Line::styled(
            "Up/Down move  ·  Enter pick  ·  Esc cancel",
            theme.dim(),
        ));
        let width = lines
            .iter()
            .map(|line| line.width())
            .max()
            .unwrap_or(40)
            .saturating_add(4)
            .clamp(40, usize::from(area.width)) as u16;
        let height = (lines.len() as u16 + 2).min(area.height);
        let rect = ratatui::layout::Rect {
            x: area.x + area.width.saturating_sub(width) / 2,
            y: area.y + area.height.saturating_sub(height) / 2,
            width,
            height,
        };
        frame.render_widget(Clear, rect);
        frame.render_widget(
            ratatui::widgets::Block::default().style(theme.overlay()),
            rect,
        );
        frame.render_widget(
            Paragraph::new(lines),
            ratatui::layout::Rect {
                x: rect.x + 1,
                y: rect.y + 1,
                width: rect.width.saturating_sub(2),
                height: rect.height.saturating_sub(2),
            },
        );
    }

    fn draw_compact(&self, frame: &mut Frame, area: Rect, theme: &Theme) {
        let field = &self.fields[self.selected];
        let title = format!("Config: {}", self.path);
        frame.render_widget(
            Paragraph::new(Line::styled(
                fit(theme, &title, usize::from(area.width)),
                theme.title(),
            )),
            Rect::new(area.x, area.y, area.width, 1),
        );
        if area.height > 1 {
            let (value, column) = selected_field_line(field, usize::from(area.width));
            frame.render_widget(
                Paragraph::new(Line::styled(theme.clean(&value), theme.selected())),
                Rect::new(area.x, area.y + 1, area.width, 1),
            );
            frame.set_cursor_position((area.x + column.min(area.width - 1), area.y + 1));
        }
        let width = usize::from(area.width.saturating_sub(3));
        let room = usize::from(area.height.saturating_sub(2));
        let full = key_rows(
            &[
                "Ctrl+S save",
                "Ctrl+N add",
                "Ctrl+D delete",
                "Ctrl+R refresh",
                "Ctrl+O models",
                "Esc close",
            ],
            " | ",
            width,
        );
        let keys = if full.len() < room && full.iter().all(|row| row.width() <= width) {
            full
        } else {
            key_rows(&["^S", "^N", "^D", "^R", "^O", "Esc"], " ", width)
        };
        let keys_height = (keys.len() as u16).min(area.height.saturating_sub(2));
        let keys_y = area.bottom() - keys_height;
        if keys_y > area.y + 2 {
            let status = self.status_line();
            let error = field.error.as_deref().unwrap_or(&status);
            frame.render_widget(
                Paragraph::new(Line::styled(
                    fit(theme, error, usize::from(area.width)),
                    theme.dim(),
                )),
                Rect::new(area.x, keys_y - 1, area.width, 1),
            );
        }
        for (y, row) in (keys_y..area.bottom()).zip(keys) {
            frame.render_widget(
                Paragraph::new(Line::raw(row)),
                clear_of_mode_badge(Rect::new(area.x, y, area.width, 1), frame.area()),
            );
        }
    }

    fn sections(&self) -> Vec<(String, usize)> {
        let mut sections: Vec<(String, usize)> = Vec::new();
        for field in &self.fields {
            let name = field.path[0].clone();
            if let Some((_, count)) = sections.iter_mut().find(|(section, _)| *section == name) {
                *count += 1;
            } else {
                sections.push((name, 1));
            }
        }
        sections
    }

    fn field_line(
        &self,
        index: usize,
        field: &Field,
        theme: &Theme,
        width: usize,
    ) -> Line<'static> {
        if index == self.selected {
            let (label, _) = selected_field_line(field, width);
            return Line::styled(theme.clean(&label), theme.selected());
        }
        let error = field
            .error
            .as_ref()
            .map(|error| format!(" ERROR: {error}"))
            .unwrap_or_default();
        let label = format!("{} = {}{error}", field.path.join("."), field.input.text);
        let style = if index == self.selected {
            theme.selected()
        } else if field.error.is_some() {
            theme.error()
        } else {
            theme.text()
        };
        Line::styled(fit(theme, &label, width), style)
    }

    fn field_cursor_row(
        &self,
        area: Rect,
        selected: usize,
        start: usize,
        _field: &Field,
    ) -> Option<u16> {
        let row = selected.saturating_sub(start);
        (row < usize::from(area.height)).then_some(area.y + row as u16 + 1)
    }

    fn status_line(&self) -> String {
        let mut line = if self.adding.is_some() {
            self.status.clone()
        } else {
            self.fields[self.selected]
                .error
                .clone()
                .unwrap_or_else(|| self.status.clone())
        };
        // A Gemini entry has no native effort control; the hint is advisory
        // only and never couples the value to saving.
        if self.gemini_effort_selected() {
            line.push_str(" · Gemini CLI has no effort control; it is ignored.");
        }
        line
    }

    fn gemini_effort_selected(&self) -> bool {
        let Some(field) = self.fields.get(self.selected) else {
            return false;
        };
        field.path[0] == "profiles"
            && field.path.len() == 3
            && field.path[2] == "effort"
            && self.fields.iter().any(|other| {
                other.path.len() == 3
                    && other.path[0] == "profiles"
                    && other.path[1] == field.path[1]
                    && other.path[2] == "provider"
                    && other.input.text == "gemini"
            })
    }
}

fn fit(theme: &Theme, text: &str, width: usize) -> String {
    theme.fit(&theme.clean(text), width)
}

fn selected_field_line(field: &Field, width: usize) -> (String, u16) {
    let prefix = format!("{} = ", field.path.join("."));
    let prefix_width = prefix.width().min(width);
    let value_width = width.saturating_sub(prefix_width).max(1);
    let (column, row) = field.input.visual_cursor(value_width);
    let lines = super::super::visual_text_lines(&field.input.text, value_width);
    let value = lines.get(row).map(String::as_str).unwrap_or_default();
    let error = field
        .error
        .as_ref()
        .map(|error| format!(" ERROR: {error}"))
        .unwrap_or_default();
    (
        format!("{prefix}{value}{error}"),
        (prefix_width + usize::from(column)).min(width.saturating_sub(1)) as u16,
    )
}

fn key_rows(keys: &[&str], separator: &str, width: usize) -> Vec<String> {
    let mut rows: Vec<String> = Vec::new();
    for key in keys {
        match rows.last_mut() {
            Some(row) if row.width() + separator.width() + key.width() <= width => {
                row.push_str(separator);
                row.push_str(key);
            }
            _ => rows.push((*key).to_owned()),
        }
    }
    rows
}
