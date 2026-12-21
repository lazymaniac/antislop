use super::*;
use ratatui::{
    layout::Rect,
    text::{Line, Span},
};
use std::path::Path;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ControlKind {
    Boolean,
    Choice,
    ProfileReference,
    Text,
}

#[derive(Clone, Copy)]
struct CursorPlacement {
    column: u16,
}

/// A displayed control value and the byte cursor within that displayed value.
/// Keeping the cursor in display coordinates is important: brackets,
/// placeholders, capitalization, and Unicode all change raw-input offsets.
struct ControlValue {
    text: String,
    cursor: usize,
}

struct RenderRow {
    line: Line<'static>,
    field: Option<usize>,
    cursor: Option<CursorPlacement>,
}

impl RenderRow {
    fn text(line: Line<'static>) -> Self {
        Self {
            line,
            field: None,
            cursor: None,
        }
    }
}

impl ConfigEditor {
    pub fn draw(&self, frame: &mut Frame) {
        self.draw_themed(frame, &Theme::from_env());
    }

    pub(in crate::lean::tui) fn draw_themed(&self, frame: &mut Frame, theme: &Theme) {
        let project = std::env::current_dir().ok();
        self.draw_themed_for_project(frame, theme, project.as_deref());
    }

    pub(in crate::lean::tui) fn draw_themed_for_project(
        &self,
        frame: &mut Frame,
        theme: &Theme,
        project: Option<&Path>,
    ) {
        let global = crate::lean::paths::config_dir()
            .ok()
            .map(|directory| directory.join("antislop.toml"));
        self.draw_with_locations(frame, theme, global.as_deref(), project);
    }

    pub fn draw_with_theme(
        &self,
        frame: &mut Frame,
        theme: &Theme,
        global: Option<&std::path::Path>,
    ) {
        let project = std::env::current_dir().ok();
        self.draw_with_locations(frame, theme, global, project.as_deref());
    }

    /// Render with an explicit project context.  This is useful for embedders
    /// and tests which do not want to infer an origin from the process cwd.
    pub fn draw_with_theme_for_project(
        &self,
        frame: &mut Frame,
        theme: &Theme,
        global: Option<&Path>,
        project: Option<&Path>,
    ) {
        self.draw_with_locations(frame, theme, global, project);
    }

    fn draw_with_locations(
        &self,
        frame: &mut Frame,
        theme: &Theme,
        global: Option<&Path>,
        project: Option<&Path>,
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
        let panel = self.panel_with_locations(global, project);
        if area.width < 40 || area.height < 9 {
            self.draw_compact(frame, area, theme, &panel);
            return;
        }
        // The generic centered panel reserves four rows vertically.  On a
        // short or narrow terminal that can leave no configuration content
        // at all, so use the available viewport directly in that case.
        let panel_area = if area.height < 16 || area.width < 60 {
            area
        } else {
            super::super::panel_area(area, 84)
        };
        frame.render_widget(
            ratatui::widgets::Block::default().style(theme.panel()),
            panel_area,
        );
        let title = Line::styled(theme.clean(&panel.title()), theme.title());
        let footer_y = panel_area.bottom().saturating_sub(2);
        let content_y = (panel_area.y + 2).min(footer_y);
        let content_height = footer_y.saturating_sub(content_y);
        let left_width = (panel_area.width / 4)
            .clamp(14, 24)
            .min(panel_area.width.saturating_sub(1));
        let left = Rect::new(panel_area.x, content_y, left_width, content_height);
        let right = Rect::new(
            left.right().saturating_add(1).min(panel_area.right()),
            content_y,
            panel_area
                .right()
                .saturating_sub(left.right().saturating_add(1)),
            content_height,
        );
        frame.render_widget(
            Paragraph::new(vec![title]),
            Rect::new(panel_area.x, panel_area.y, panel_area.width, 1),
        );
        frame.render_widget(
            Paragraph::new(Line::raw("Running turns finish with their old profile.")),
            Rect::new(
                panel_area.x,
                panel_area.y.saturating_add(1),
                panel_area.width,
                1,
            ),
        );

        let active = self.active_card();
        let section_rows: Vec<Line<'static>> = panel
            .sections
            .iter()
            .map(|section| {
                let selected = active.as_str() == section.key.as_str();
                let style = if selected {
                    theme.selected()
                } else {
                    theme.text()
                };
                let label = format!(
                    "{} {} ({})",
                    if selected { ">" } else { " " },
                    section.label,
                    section.fields.len()
                );
                Line::styled(super::super::sanitize_line(&label), style)
            })
            .collect();
        frame.render_widget(Paragraph::new(section_rows), left);

        let active_section = panel.section(&active).or_else(|| panel.sections.first());
        let rows = active_section
            .map(|section| self.section_rows(section, theme, usize::from(right.width)))
            .unwrap_or_default();
        let selected_row = rows
            .iter()
            .position(|row| row.field == Some(self.selected))
            .unwrap_or(0);
        let viewport = usize::from(right.height);
        let start = selected_row.saturating_sub(viewport.saturating_sub(1));
        let mut visible = Vec::new();
        let mut cursor = None;
        for (offset, row) in rows.iter().skip(start).take(viewport).enumerate() {
            if row.field == Some(self.selected)
                && let Some(placement) = row.cursor
            {
                cursor = Some((
                    right.x.saturating_add(placement.column),
                    right.y.saturating_add(offset as u16),
                ));
            }
            visible.push(row.line.clone());
        }
        frame.render_widget(Paragraph::new(visible), right);

        let status = self.status_line();
        let actions = if self.pending {
            "Applying..."
        } else {
            "Ctrl+S save/apply | Ctrl+R refresh | Ctrl+O models | Esc close"
        };
        // Actions and status keep their own rows: a long action strip must
        // never cut the status note or the Gemini effort hint.
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(vec![Span::styled(
                    super::super::sanitize_line(actions),
                    theme.accent(),
                )]),
                Line::from(vec![Span::styled(
                    super::super::sanitize_line(&status),
                    theme.dim(),
                )]),
            ]),
            Rect::new(
                panel_area.x,
                footer_y,
                panel_area.width,
                panel_area.bottom().saturating_sub(footer_y),
            ),
        );
        if self.model_picker.is_some() {
            self.draw_model_picker(frame, theme);
        } else if let Some((x, y)) = cursor {
            frame.set_cursor_position((x, y));
        }
    }

    /// Build the friendly card rows for one section.  Every descriptor is
    /// emitted exactly once; grouping is presentation only and never changes
    /// the editor's canonical field order or draft values.
    fn section_rows(&self, section: &Section<'_>, theme: &Theme, width: usize) -> Vec<RenderRow> {
        let mut rows = vec![
            RenderRow::text(Line::styled(section.label.clone(), theme.accent())),
            RenderRow::text(Line::styled(
                fit(theme, &section.description, width),
                theme.dim(),
            )),
        ];
        for (path, error) in &self.section_errors {
            if path.first().map(String::as_str) == Some(section.key.as_str()) {
                rows.push(RenderRow::text(Line::styled(
                    fit(theme, &format!("{}: {error}", path.join(".")), width),
                    theme.error(),
                )));
            }
        }
        let add_action = match section.key.as_str() {
            "providers" => "Ctrl+N: Add provider",
            "profiles" => "Ctrl+N: Add profile",
            "routing" => "Ctrl+N: Add route",
            _ => "Ctrl+N: Add profile (global action)",
        };
        let card_selected = self.selected_section.as_deref() == Some(section.key.as_str());
        rows.push(RenderRow::text(Line::styled(
            fit(theme, add_action, width),
            if card_selected {
                theme.selected()
            } else {
                theme.dim()
            },
        )));
        if section.empty {
            rows.push(RenderRow::text(Line::styled(
                fit(theme, "No entries in this card.", width),
                theme.dim(),
            )));
            return rows;
        }

        let mut current_entry = None;
        let mut current_group = None;
        for (entry, group, descriptor) in section.grouped_fields() {
            if current_entry != entry {
                if let Some(entry) = entry {
                    let title = match section.key.as_str() {
                        "profiles" => format!("{entry} profile"),
                        "providers" => format!("{entry} provider"),
                        "routing" => format!("{} route", super::view::friendly_name(entry)),
                        _ => entry.to_owned(),
                    };
                    rows.push(RenderRow::text(Line::styled(
                        fit(theme, &title, width),
                        theme.card_header(),
                    )));
                }
                current_entry = entry;
                current_group = None;
            }
            if current_group != Some(group) {
                if group == Group::Advanced {
                    let heading = match section.key.as_str() {
                        "routing" => "Executor and reviewer profiles",
                        "profiles" | "providers" => "Advanced launch settings",
                        _ => "Advanced settings",
                    };
                    rows.push(RenderRow::text(Line::styled(
                        fit(theme, heading, width),
                        theme.dim(),
                    )));
                }
                current_group = Some(group);
            }
            let index = self
                .fields
                .iter()
                .position(|field| field.path == descriptor.path())
                .expect("panel descriptor belongs to the editor");
            rows.push(self.field_row(descriptor, index, theme, width));
            rows.push(RenderRow::text(Line::styled(
                fit(theme, &format!("  {}", descriptor.description), width),
                theme.dim(),
            )));
        }
        rows
    }

    fn field_row(
        &self,
        descriptor: &FieldDescriptor<'_>,
        index: usize,
        theme: &Theme,
        width: usize,
    ) -> RenderRow {
        let field = descriptor.field;
        let kind = control_kind(field);
        let label = if kind == ControlKind::Choice {
            format!("{} choice", descriptor.label)
        } else {
            descriptor.label.clone()
        };
        let prefix = format!("{label}  ");
        let prefix_width = prefix.width().min(width);
        let value_width = width.saturating_sub(prefix_width).max(1);
        let value = control_value(field, kind);
        let selected = index == self.selected;
        let mut displayed_input = InputBuffer::with_text(value.text.clone());
        displayed_input.cursor = value.cursor;
        let layout = super::super::editor::compute_visual_lines(&value.text, value_width);
        let (mut column, mut row) = if selected {
            displayed_input.visual_cursor_from_lines(&layout)
        } else {
            (0, 0)
        };
        if selected && kind != ControlKind::Text && row > 0 {
            // At an exact soft-wrap boundary, InputBuffer chooses the next
            // line.  For a decorated control the next line can contain only
            // the trailing space/bracket; keep the cursor on the editable
            // segment immediately before that decoration instead.
            let current = &layout[row];
            let previous = &layout[row - 1];
            let at_boundary = displayed_input.cursor == current.start_byte
                && previous.end_byte == current.start_byte;
            let trailing_decoration = value.text[current.start_byte..]
                .chars()
                .next()
                .is_some_and(|character| character.is_whitespace() || character == ']');
            if at_boundary && trailing_decoration {
                column = previous.width;
                row -= 1;
            }
        }
        let lines = super::super::visual_text_lines(&value.text, value_width);
        let shown = if selected {
            lines
                .get(row)
                .or_else(|| lines.last())
                .map(String::as_str)
                .unwrap_or_default()
        } else {
            value.text.as_str()
        };
        let error = field
            .error
            .as_ref()
            .map(|error| format!(" ERROR: {error}"))
            .unwrap_or_default();
        let text = format!("{prefix}{shown}{error}");
        let style = if field.error.is_some() {
            theme.error()
        } else if selected {
            theme.selected()
        } else {
            theme.text()
        };
        let cursor = selected.then(|| {
            // `column` already includes brackets, placeholders, and wrapping
            // because it was projected from the displayed control value.
            let column = prefix_width + usize::from(column);
            CursorPlacement {
                column: column.min(width.saturating_sub(1)) as u16,
            }
        });
        RenderRow {
            line: Line::styled(fit(theme, &text, width), style),
            field: Some(index),
            cursor,
        }
    }

    /// The model picker overlay: the discovered candidates, the discovery
    /// state, and its own navigation keys. Never edits the field directly;
    /// confirming writes the candidate into it. A listing that fell back to
    /// the catalog renders the raw failure, the source line and the catalog
    /// candidates together — the status never hides the candidate list.
    fn draw_model_picker(&self, frame: &mut Frame, theme: &Theme) {
        let area = frame.area();
        if area.width < 12 || area.height < 5 {
            return;
        }
        let compact = area.width < 40 || area.height < 9;
        let target = self
            .model_picker
            .as_ref()
            .and_then(|picker| picker.profile_path.get(1))
            .cloned()
            .unwrap_or_else(|| "unknown".into());
        let mut lines = vec![Line::styled(
            theme.chrome(&format!("Models for {target} profile")),
            theme.title(),
        )];
        let discovery = self.discovery.as_ref();
        match discovery {
            Some(state) if state.inflight => lines.push(Line::styled(
                theme.chrome("Discovering models..."),
                theme.text(),
            )),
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
                lines.push(Line::styled(theme.chrome(source), theme.dim()));
                if state.candidates.is_empty() {
                    if state.status.is_none() {
                        lines.push(Line::raw("No models reported by the provider CLI."));
                    }
                } else {
                    let selected = self
                        .model_picker
                        .as_ref()
                        .map_or(0, |picker| picker.selected);
                    // Bounded window: the overlay height is capped by the
                    // terminal, so scroll the list to keep the selection
                    // visible instead of clipping it off the bottom.
                    let reserved = lines.len() + 2; // header rows + footer + borders
                    let visible = usize::from(area.height).saturating_sub(reserved).max(1);
                    let start = selected
                        .saturating_sub(visible.saturating_sub(1))
                        .min(state.candidates.len().saturating_sub(visible));
                    for (index, candidate) in state
                        .candidates
                        .iter()
                        .enumerate()
                        .skip(start)
                        .take(visible)
                    {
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
            None => lines.push(Line::styled(
                theme.chrome("Discovery state is unavailable."),
                theme.dim(),
            )),
        }
        lines.push(Line::styled(
            theme.chrome("Up/Down move  ·  Enter pick  ·  Esc cancel"),
            theme.dim(),
        ));
        // Compact terminals get the picker as a full-area bounded viewport
        // instead of a centred box; the candidate window above already
        // scrolls to keep the selection visible at any height.
        let rect = if compact {
            area
        } else {
            let width = lines
                .iter()
                .map(|line| line.width())
                .max()
                .unwrap_or(40)
                .saturating_add(4)
                .clamp(40, usize::from(area.width)) as u16;
            let height = (lines.len() as u16 + 2).min(area.height).max(1);
            ratatui::layout::Rect {
                x: area.x + area.width.saturating_sub(width) / 2,
                y: area.y + area.height.saturating_sub(height) / 2,
                width,
                height,
            }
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

    /// Compact pager: title, a section pager row, a bounded field window
    /// scrolled to the selected field, a status row, and an actions row.
    /// Navigation (Shift+Left/Right sections, Up/Down fields) is unchanged;
    /// only the viewport is smaller. Long selected-field errors are wrapped
    /// grapheme-aware below their field row so the window scrolls them into
    /// view instead of truncating them away.
    fn draw_compact(&self, frame: &mut Frame, area: Rect, theme: &Theme, panel: &Panel<'_>) {
        let width = usize::from(area.width);
        let title = format!("Config ({}): {}", panel.origin.label(), self.path);
        frame.render_widget(
            Paragraph::new(Line::styled(fit(theme, &title, width), theme.title())),
            Rect::new(area.x, area.y, area.width, 1),
        );
        let active = self.active_card();
        let position = panel
            .sections
            .iter()
            .position(|section| section.key == active)
            .map_or(0, |index| index + 1);
        let label = panel
            .section(&active)
            .map(|section| section.label.clone())
            .unwrap_or(active.clone());
        let pager = format!(
            "{position}/{} {label}  Shift+\u{2190}/\u{2192} sections  \u{2191}/\u{2193} fields",
            panel.sections.len()
        );
        frame.render_widget(
            Paragraph::new(Line::styled(
                fit(theme, &theme.chrome(&pager), width),
                theme.selected(),
            )),
            Rect::new(area.x, area.y + 1, area.width, 1),
        );
        let status_y = area.bottom().saturating_sub(2);
        let body_height = usize::from(status_y.saturating_sub(area.y + 2));
        if body_height > 0 {
            let active_section = panel.section(&active).or_else(|| panel.sections.first());
            let mut rows = active_section
                .map(|section| self.section_rows(section, theme, width))
                .unwrap_or_default();
            // Wrap the selected field's error below its row; the window
            // below scrolls to the field, carrying its error lines with it
            // at any viewport height. Insert ascending: each insert grows
            // the vector by one, so `index + 1 + offset` is always a valid
            // insertion point (descending order would exceed `len` for
            // late fields whose row is near the end of the section).
            let mut error_line_count = 0usize;
            if self.selected_section.is_none()
                && let Some(field) = self.fields.get(self.selected)
                && let Some(error) = &field.error
                && let Some(index) = rows.iter().position(|row| row.field == Some(self.selected))
            {
                let wrapped = super::super::visual_text_lines(error, width);
                error_line_count = wrapped.len();
                for (offset, line) in wrapped.iter().enumerate() {
                    rows.insert(
                        index + 1 + offset,
                        RenderRow::text(Line::styled(fit(theme, line, width), theme.error())),
                    );
                }
            }
            let selected_row = rows
                .iter()
                .position(|row| row.field == Some(self.selected))
                .unwrap_or(0);
            // Anchor the window so the selected row and as many of its
            // wrapped error lines as fit stay visible: reserve the
            // trailing slots for error lines instead of placing the
            // selected row last and clipping every continuation. When
            // the error alone exceeds the body, anchor at the selected
            // row and show its first error lines.
            let trailing = error_line_count.min(body_height.saturating_sub(1));
            let start =
                selected_row.saturating_sub(body_height.saturating_sub(1).saturating_sub(trailing));
            let mut cursor = None;
            let mut visible = Vec::new();
            for (offset, row) in rows.iter().skip(start).take(body_height).enumerate() {
                if row.field == Some(self.selected)
                    && let Some(placement) = row.cursor
                {
                    cursor = Some((
                        area.x.saturating_add(placement.column),
                        area.y + 2 + offset as u16,
                    ));
                }
                visible.push(row.line.clone());
            }
            frame.render_widget(
                Paragraph::new(visible),
                Rect::new(area.x, area.y + 2, area.width, body_height as u16),
            );
            if let Some((x, y)) = cursor {
                frame.set_cursor_position((x, y));
            }
        }
        // `status_line` applies the same conflict/rendering/error precedence
        // as the full panel; the selected field row renders its diagnostic
        // independently above.
        let status = self.status_line();
        let status_style = if status.contains("ERROR") || status.contains("Render error:") {
            theme.error()
        } else {
            theme.dim()
        };
        frame.render_widget(
            Paragraph::new(Line::styled(fit(theme, &status, width), status_style)),
            Rect::new(area.x, status_y, area.width, 1),
        );
        frame.render_widget(
            Paragraph::new(Line::styled(
                fit(
                    theme,
                    &theme.chrome("Ctrl+S save | Ctrl+R refresh | Ctrl+O models | Esc close"),
                    width,
                ),
                theme.accent(),
            )),
            Rect::new(area.x, area.bottom().saturating_sub(1), area.width, 1),
        );
        if self.model_picker.is_some() {
            self.draw_model_picker(frame, theme);
        }
    }

    fn status_line(&self) -> String {
        let rendering_error = self.status.contains("Render error:");
        let field_error = if self.selected_section.is_none() {
            self.fields
                .get(self.selected)
                .and_then(|field| field.error.clone())
        } else {
            None
        };
        let discovery_note = self
            .discovery
            .as_ref()
            .and_then(|state| state.status.as_deref());
        let advisory_status = self.status == "Unsaved changes"
            || self.status == "Discovering models..."
            || discovery_note.is_some_and(|note| !note.is_empty() && self.status.contains(note));
        let mut line = if rendering_error && !self.status.is_empty() {
            // A recovered backend error is an actionable frontend diagnostic,
            // not an advisory note which a stale field error may hide.
            self.status.clone()
        } else if self.conflict {
            // Conflict recovery is more urgent than a stale selected-field
            // diagnostic; the inline field error remains visible separately.
            conflict_status(self)
        } else if self.adding.is_some() {
            self.status.clone()
        } else if self.selected_section.is_some() {
            let section = self.active_card();
            let section_error = self
                .section_errors
                .iter()
                .find(|(path, _)| path.first().map(String::as_str) == Some(section.as_str()))
                .map(|(_, error)| error.clone());
            if self.status.is_empty() || advisory_status {
                // Structural validation belongs on the card while the draft is
                // merely unsaved. A real request/backend error is more
                // actionable and must not be hidden by that stale card issue;
                // section_rows still renders the structural diagnostic itself.
                section_error.unwrap_or_else(|| self.status.clone())
            } else {
                self.status.clone()
            }
        } else if let Some(error) = field_error {
            if self.status.is_empty() || advisory_status {
                error
            } else {
                // Real statuses (including an unlabelled raw backend error)
                // must not be hidden by a stale selected-field diagnostic.
                self.status.clone()
            }
        } else {
            self.status.clone()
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

fn control_kind(field: &Field) -> ControlKind {
    if field.is_boolean() {
        ControlKind::Boolean
    } else if field.is_profile_reference() {
        ControlKind::ProfileReference
    } else if !field.choices.is_empty() {
        ControlKind::Choice
    } else {
        ControlKind::Text
    }
}

fn control_value(field: &Field, kind: ControlKind) -> ControlValue {
    let raw = field.input.text.as_str();
    let raw_cursor = grapheme_cursor(raw, field.input.cursor);
    let (value, value_cursor) = match kind {
        ControlKind::Boolean if raw == "true" => replaced_value("On", raw, raw_cursor),
        ControlKind::Boolean if raw == "false" => replaced_value("Off", raw, raw_cursor),
        ControlKind::Choice if raw.is_empty() => ("(choose)".into(), 0),
        ControlKind::Choice if field.path.last().is_some_and(|leaf| leaf == "effort") => {
            capitalized_value(raw, raw_cursor)
        }
        ControlKind::Choice | ControlKind::ProfileReference | ControlKind::Text
            if raw.is_empty() =>
        {
            ("(not set)".into(), 0)
        }
        _ => (raw.into(), raw_cursor),
    };
    if kind == ControlKind::Text {
        ControlValue {
            text: value,
            cursor: value_cursor,
        }
    } else {
        ControlValue {
            text: format!("[ {value} ]"),
            // `[ ` is two ASCII columns/bytes before the displayed value.
            cursor: value_cursor + 2,
        }
    }
}

/// Project a cursor through a whole-value label such as `true` -> `On`.
/// The raw and displayed values need not have the same length, so use their
/// grapheme positions rather than adding a fixed bracket offset.
fn replaced_value(replacement: &str, raw: &str, raw_cursor: usize) -> (String, usize) {
    let raw_count = raw.graphemes(true).count();
    let replacement_count = replacement.graphemes(true).count();
    let raw_index = raw[..raw_cursor].graphemes(true).count();
    let replacement_index = raw_index
        .saturating_mul(replacement_count)
        .checked_div(raw_count)
        .unwrap_or(0);
    let cursor = replacement
        .grapheme_indices(true)
        .map(|(index, _)| index)
        .nth(replacement_index)
        .unwrap_or(replacement.len());
    (replacement.into(), cursor)
}

/// Capitalize the first scalar while retaining a cursor mapping for the rest
/// of the UTF-8 input.  Uppercase mappings may expand (for example, a scalar
/// can become multiple chars), hence the explicit offset calculation.
fn capitalized_value(raw: &str, raw_cursor: usize) -> (String, usize) {
    let Some(first) = raw.chars().next() else {
        return (String::new(), 0);
    };
    let first_len = first.len_utf8();
    let uppercase = first.to_uppercase().collect::<String>();
    let mut value = uppercase.clone();
    value.push_str(&raw[first_len..]);
    let cursor = if raw_cursor == 0 {
        0
    } else if raw_cursor <= first_len {
        uppercase.len()
    } else {
        uppercase.len() + raw_cursor - first_len
    };
    (value, cursor)
}

/// InputBuffer normally maintains grapheme boundaries.  Clamp defensively
/// before slicing so a malformed/test-supplied cursor cannot panic rendering.
fn grapheme_cursor(text: &str, cursor: usize) -> usize {
    let cursor = cursor.min(text.len());
    text.grapheme_indices(true)
        .map(|(index, _)| index)
        .find(|index| *index >= cursor)
        .unwrap_or(text.len())
}

fn fit(theme: &Theme, text: &str, width: usize) -> String {
    theme.fit(&theme.clean(text), width)
}
