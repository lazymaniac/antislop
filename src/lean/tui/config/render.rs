use super::super::{app::jump_guard::move_hint, palette::wrap_hint, visual_text_lines};
use super::model::DetailPage;
use super::*;
use crate::config::ValidationIssue;
use crate::config::validation::{same_provider_warnings, string_array_from_text};
use crate::lean::tui::render::clear_of_mode_badge;
use ratatui::{layout::Rect, text::Line, widgets::Block};
use std::path::Path;
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ControlKind {
    Boolean,
    Choice,
    List,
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

const MIN_TEXT_VALUE_WIDTH: usize = 12;
const ERROR_HEAD: &str = " ERROR: JSON array";

struct RenderRow {
    label_above: Option<Line<'static>>,
    line: Line<'static>,
    field: Option<usize>,
    cursor: Option<CursorPlacement>,
}

impl RenderRow {
    fn text(line: Line<'static>) -> Self {
        Self {
            label_above: None,
            line,
            field: None,
            cursor: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TextTone {
    Accent,
    Dim,
    Error,
    Header,
    Selected,
    Warning,
}

const FOOTER_ACTIONS: [&str; 8] = [
    "Ctrl+S save/apply",
    "Ctrl+R reload: discards dirty on success",
    "Ctrl+O models",
    "Esc close",
    "Ctrl+N add",
    "Ctrl+D delete",
    "F2 detail",
    "Shift+Left/Right section",
];

const COMPACT_ACTIONS: [&str; 6] = [
    "Ctrl+S save",
    "Ctrl+R reload",
    "Ctrl+O models",
    "Ctrl+D delete",
    "F2 detail",
    "Esc close",
];
const COMPACT_NAVIGATION: [&str; 2] = ["Shift+←/→ sections", "↑/↓ fields"];
const COMPACT_PRIORITY: [&str; 8] = [
    "F2 detail",
    "Esc close",
    "Ctrl+S save",
    "Ctrl+R reload",
    "Ctrl+O models",
    "Ctrl+D delete",
    "Shift+←/→ sections",
    "↑/↓ fields",
];
const DETAIL_ACTIONS: [&str; 7] = [
    "Esc back",
    "? help",
    "F2 next",
    "↑/↓ scroll",
    "PgUp/PgDn page",
    "Ctrl+S save",
    "Ctrl+R reload",
];
const ADDITION_ACTIONS: [&str; 3] = ["Up/Down/Tab choose", "Enter add", "Esc cancel"];
const ADDITION_PRIORITY: [&str; 4] = ["? help", "Esc cancel", "Enter add", "↑/↓ choose"];
const PICKER_ACTIONS: [&str; 3] = ["Up/Down move", "Enter pick", "Esc cancel"];
const PICKER_PRIORITY: [&str; 4] = ["? help", "Esc cancel", "Enter pick", "↑/↓ move"];
const FALLBACK_ACTIONS: [&str; 6] = [
    "a add",
    "x/Del remove",
    "u/d move",
    "↑/↓ select",
    "Enter apply",
    "Esc cancel",
];
const FALLBACK_PRIORITY: [&str; 7] = [
    "? help",
    "Esc cancel",
    "Enter apply",
    "a add",
    "x/Del remove",
    "u/d move",
    "↑/↓ select",
];
const NOTE_WIDTH: usize = 72;

fn hint_rows(
    theme: &Theme,
    actions: &[&str],
    priority: &[&str],
    width: usize,
    room: usize,
) -> Vec<String> {
    let chrome = |hints: &[&str]| -> Vec<String> {
        hints
            .iter()
            .map(|hint| theme.chrome(hint))
            .filter(|hint| hint.width() <= width)
            .collect()
    };
    let shown = chrome(actions);
    if shown.len() == actions.len() {
        let rows = action_rows(&shown, width);
        if rows.len() <= room {
            return rows;
        }
    }
    let mut rows = action_rows(&chrome(priority), width);
    rows.truncate(room);
    rows
}

fn field_actions(actions: &[&'static str], list: bool) -> Vec<&'static str> {
    actions
        .iter()
        .map(|action| match *action {
            "Ctrl+O models" if list => "Enter edit",
            action => action,
        })
        .collect()
}

fn draw_overlay(frame: &mut Frame, theme: &Theme, lines: Vec<Line<'static>>) {
    let area = frame.area();
    let compact = compact_overlay(area);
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
        Rect {
            x: area.x + area.width.saturating_sub(width) / 2,
            y: area.y + area.height.saturating_sub(height) / 2,
            width,
            height,
        }
    };
    frame.render_widget(Clear, rect);
    frame.render_widget(Block::default().style(theme.overlay()), rect);
    let content = if compact {
        rect
    } else {
        Rect {
            x: rect.x + 1,
            y: rect.y + 1,
            width: rect.width.saturating_sub(2),
            height: rect.height.saturating_sub(2),
        }
    };
    frame.render_widget(Paragraph::new(lines), content);
}

fn compact_overlay(area: Rect) -> bool {
    area.width < 40 || area.height < 9
}

fn warning_lines(warnings: &[ValidationIssue], path: &[String]) -> impl Iterator<Item = String> {
    warnings
        .iter()
        .filter(move |warning| warning.path == path)
        .map(|warning| format!("Warning: {warning}"))
}

fn overlay_hint_width(area: Rect, inset: usize) -> usize {
    if inset == 0 {
        clear_of_mode_badge(area, area).width.into()
    } else {
        usize::from(area.width).saturating_sub(inset)
    }
}

fn fit_status(theme: &Theme, status: &str, width: usize) -> String {
    let shown = fit(theme, status, width);
    if !status.contains("Ctrl+") || theme.clean(status).width() <= width {
        return shown;
    }
    match shown.rsplit_once(' ') {
        Some((words, _)) => format!("{words}{}", theme.glyphs().ellipsis),
        None => shown,
    }
}

fn action_rows<T: AsRef<str>>(actions: &[T], width: usize) -> Vec<String> {
    let mut rows: Vec<String> = Vec::new();
    for action in actions {
        let action = action.as_ref();
        match rows.last_mut() {
            Some(row) if row.width() + 3 + action.width() <= width => {
                row.push_str(" | ");
                row.push_str(action);
            }
            _ => rows.push(action.to_owned()),
        }
    }
    rows
}

/// One planned row for the active section. Planning is cheap (no value
/// formatting or wrapping); only rows inside the visible window are then
/// formatted, so offscreen fields cost nothing per frame.
enum PlannedRow {
    Text(String, TextTone),
    Field { index: usize, label: String },
    Desc(String),
    Add(&'static str, TextTone),
}

impl ConfigEditor {
    pub fn draw(&self, frame: &mut Frame) {
        self.draw_themed(frame, &Theme::from_env());
    }

    pub(in crate::lean::tui) fn draw_themed(&self, frame: &mut Frame, theme: &Theme) {
        let project = std::env::current_dir().ok();
        self.draw_themed_for_project(frame, theme, project.as_deref());
    }

    /// Returns the row a compact layout can best share with a header mark.
    pub(in crate::lean::tui) fn draw_themed_for_project(
        &self,
        frame: &mut Frame,
        theme: &Theme,
        project: Option<&Path>,
    ) -> Option<u16> {
        let global = crate::lean::paths::config_dir()
            .ok()
            .map(|directory| directory.join("antislop.toml"));
        self.draw_with_locations(frame, theme, global.as_deref(), project)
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
    ) -> Option<u16> {
        let area = frame.area();
        if area.width < 12 || area.height < 5 {
            return None;
        }
        frame.render_widget(Clear, area);
        frame.render_widget(
            ratatui::widgets::Block::default().style(theme.overlay()),
            area,
        );
        let panel = self.panel_with_locations(global, project);
        if area.width < 40 || area.height < 9 {
            return Some(self.draw_compact(frame, area, theme, &panel));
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
        let actions = if self.pending {
            vec!["Applying..."]
        } else if self.pager_detail.is_some() {
            DETAIL_ACTIONS.to_vec()
        } else {
            field_actions(&FOOTER_ACTIONS, self.selected_fallback_field())
        };
        let footer_width = usize::from(clear_of_mode_badge(panel_area, area).width);
        let action_rows = self.held_hint(theme, footer_width).unwrap_or_else(|| {
            action_rows(
                &actions
                    .iter()
                    .map(|action| theme.chrome(action))
                    .collect::<Vec<_>>(),
                footer_width,
            )
        });
        let footer_y = panel_area
            .bottom()
            .saturating_sub(action_rows.len() as u16 + 1);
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
        let active_row = panel
            .sections
            .iter()
            .position(|section| section.key == active)
            .unwrap_or(0);
        let first_row = active_row.saturating_sub(usize::from(left.height).saturating_sub(1));
        frame.render_widget(
            Paragraph::new(section_rows.into_iter().skip(first_row).collect::<Vec<_>>()),
            left,
        );

        let viewport = usize::from(right.height);
        let mut cursor = None;
        if let Some(detail) = self.pager_detail {
            let lines = self.detail_lines(detail, &panel, theme, usize::from(right.width));
            let start = self.clamp_pager_scroll(lines.len());
            let visible: Vec<Line<'static>> = lines
                .iter()
                .skip(start)
                .take(viewport)
                .map(|line| Line::styled(fit(theme, line, usize::from(right.width)), theme.text()))
                .collect();
            frame.render_widget(Paragraph::new(visible), right);
        } else if let Some(active_section) =
            panel.section(&active).or_else(|| panel.sections.first())
        {
            let width = usize::from(right.width);
            let plan = self.section_plan(active_section, width);
            let selected_row = plan
                .iter()
                .position(
                    |row| matches!(row, PlannedRow::Field { index, .. } if *index == self.selected),
                )
                .unwrap_or(0);
            let format = |row| self.format_planned(row, theme, width, false, viewport > 1);
            let row_height = |row| 1 + usize::from(format(row).label_above.is_some());
            let mut start = selected_row;
            let mut used = plan.get(start).map_or(0, row_height);
            while start > 0 {
                used += row_height(&plan[start - 1]);
                if used > viewport {
                    break;
                }
                start -= 1;
            }
            let mut visible: Vec<Line<'static>> = Vec::new();
            for row in plan.iter().skip(start) {
                if visible.len() >= viewport {
                    break;
                }
                let rendered = format(row);
                visible.extend(rendered.label_above);
                if rendered.field == Some(self.selected)
                    && let Some(placement) = rendered.cursor
                    && visible.len() < viewport
                {
                    cursor = Some((
                        right.x.saturating_add(placement.column),
                        right.y.saturating_add(visible.len() as u16),
                    ));
                }
                visible.push(rendered.line);
            }
            visible.truncate(viewport);
            frame.render_widget(Paragraph::new(visible), right);
        }

        let mut footer: Vec<Line<'static>> = action_rows
            .into_iter()
            .map(|row| Line::styled(row, theme.accent()))
            .collect();
        footer.push(Line::styled(
            fit_status(theme, &self.status_line(), footer_width),
            theme.dim(),
        ));
        frame.render_widget(
            Paragraph::new(footer),
            Rect::new(
                panel_area.x,
                footer_y,
                panel_area.width,
                panel_area.bottom().saturating_sub(footer_y),
            ),
        );
        if !self.draw_open_overlay(frame, theme)
            && let Some((x, y)) = cursor
        {
            frame.set_cursor_position((x, y));
        }
        None
    }

    /// Every descriptor appears exactly once, in grouped presentation order.
    fn section_plan(&self, section: &Section<'_>, width: usize) -> Vec<PlannedRow> {
        let mut plan = vec![
            PlannedRow::Text(section.label.clone(), TextTone::Accent),
            PlannedRow::Text(section.description.clone(), TextTone::Dim),
        ];
        for (path, error) in &self.section_errors {
            if path.first().map(String::as_str) == Some(section.key.as_str()) {
                plan.push(PlannedRow::Text(
                    format!("{}: {error}", path.join(".")),
                    TextTone::Error,
                ));
            }
        }
        let add_action = match section.key.as_str() {
            "providers" => "Ctrl+N: Add provider",
            "profiles" => "Ctrl+N: Add profile",
            "routing" => "Ctrl+N: Add route",
            _ => "Ctrl+N: Add profile (global action)",
        };
        plan.push(PlannedRow::Add(
            add_action,
            if self.selected_section.as_deref() == Some(section.key.as_str()) {
                TextTone::Selected
            } else {
                TextTone::Dim
            },
        ));
        if section.empty {
            plan.push(PlannedRow::Text(
                "No entries in this card.".into(),
                TextTone::Dim,
            ));
            return plan;
        }
        let warnings = if section.key == "profiles" {
            self.draft_warnings()
        } else {
            Vec::new()
        };
        let mut current_entry = None;
        let mut current_group = None;
        for (entry, group, descriptor, index) in section.grouped_fields() {
            if current_entry != entry {
                if let Some(entry) = entry {
                    let title = match section.key.as_str() {
                        "profiles" => format!("{entry} profile"),
                        "providers" => format!("{entry} provider"),
                        "routing" => format!("{} route", super::view::friendly_name(entry)),
                        _ => entry.to_owned(),
                    };
                    plan.push(PlannedRow::Text(title, TextTone::Header));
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
                    plan.push(PlannedRow::Text(heading.into(), TextTone::Dim));
                }
                current_group = Some(group);
            }
            for warning in warning_lines(&warnings, descriptor.path()) {
                plan.extend(
                    visual_text_lines(&warning, width.max(1))
                        .into_iter()
                        .map(|line| PlannedRow::Text(line, TextTone::Warning)),
                );
            }
            plan.push(PlannedRow::Field {
                index,
                label: descriptor.label.clone(),
            });
            plan.push(PlannedRow::Desc(descriptor.description.clone()));
        }
        plan
    }

    fn format_planned(
        &self,
        row: &PlannedRow,
        theme: &Theme,
        width: usize,
        compact: bool,
        stack: bool,
    ) -> RenderRow {
        let toned = |text: &str, tone: TextTone| {
            RenderRow::text(Line::styled(
                fit(theme, text, width),
                match tone {
                    TextTone::Accent => theme.accent(),
                    TextTone::Dim => theme.dim(),
                    TextTone::Error => theme.error(),
                    TextTone::Header => theme.card_header(),
                    TextTone::Selected => theme.selected(),
                    TextTone::Warning => theme.warning(),
                },
            ))
        };
        match row {
            PlannedRow::Text(text, tone) => toned(text, *tone),
            PlannedRow::Add(text, tone) => {
                let (text, shortest) = if self.held {
                    (text.trim_start_matches("Ctrl+N: "), "Add")
                } else {
                    (*text, "Ctrl+N add")
                };
                let short = text.split(" (").next().unwrap_or(text);
                let shown = [text, short]
                    .into_iter()
                    .find(|text| text.width() <= width)
                    .unwrap_or(shortest);
                toned(shown, *tone)
            }
            PlannedRow::Desc(text) => {
                let shown = match text.split_once("; ") {
                    Some((purpose, _)) if self.held || text.width() + 2 > width => purpose,
                    _ => text,
                };
                RenderRow::text(Line::styled(
                    fit(theme, &format!("  {shown}"), width),
                    theme.dim(),
                ))
            }
            PlannedRow::Field { index, label } => {
                if compact {
                    self.compact_field_row(*index, label, theme, width)
                } else {
                    self.field_row(*index, label, theme, width, stack)
                }
            }
        }
    }

    /// Value-first field row for narrow viewports: the decorated value is
    /// kept whole where possible and the label is shortened or dropped. A
    /// selected value longer than the row shows the part around its cursor.
    fn compact_field_row(
        &self,
        index: usize,
        label: &str,
        theme: &Theme,
        width: usize,
    ) -> RenderRow {
        let Some(field) = self.fields.get(index) else {
            return RenderRow::text(Line::styled(fit(theme, label, width), theme.text()));
        };
        let kind = control_kind(field);
        let value = control_value(field, kind);
        let selected = index == self.selected;
        let short = label.rsplit(": ").next().unwrap_or(label);
        let marker = if field.error.is_some() { "!" } else { "" };
        let cursor_cell = usize::from(selected && kind == ControlKind::Text);
        let room = width.saturating_sub(marker.width() + cursor_cell).max(1);
        let label_room = if width >= 24 {
            short.width().min(width / 3) + 1
        } else {
            0
        };
        let value_room = room.saturating_sub(label_room).max(1);
        let (value_width, value_cells) = if value.text.width() <= value_room {
            let width = value.text.width().max(1);
            (width, width)
        } else {
            let cell = usize::from(selected) - cursor_cell;
            (value_room.saturating_sub(cell).max(1), value_room)
        };
        let (shown, column) = if selected && kind != ControlKind::List {
            cursor_window(&value, value_width)
        } else if selected {
            (fit(theme, &value.text, value_width), value.cursor)
        } else {
            (fit(theme, &value.text, value_width), 0)
        };
        let prefix = match room.saturating_sub(value_cells) {
            budget @ 3.. => format!("{} ", fit(theme, short, budget - 1)),
            _ => String::new(),
        };
        let cursor = selected.then(|| CursorPlacement {
            column: (prefix.width() + column).min(width.saturating_sub(1)) as u16,
        });
        let style = if field.error.is_some() {
            theme.error()
        } else if selected {
            theme.selected()
        } else {
            theme.text()
        };
        RenderRow {
            label_above: None,
            line: Line::styled(
                fit(theme, &format!("{prefix}{shown}{marker}"), width),
                style,
            ),
            field: Some(index),
            cursor,
        }
    }

    fn field_row(
        &self,
        index: usize,
        label: &str,
        theme: &Theme,
        width: usize,
        stack: bool,
    ) -> RenderRow {
        let Some(field) = self.fields.get(index) else {
            return RenderRow::text(Line::styled(fit(theme, label, width), theme.text()));
        };
        let kind = control_kind(field);
        let label = if kind == ControlKind::Choice {
            format!("{label} choice")
        } else {
            label.to_owned()
        };
        let value = control_value(field, kind);
        let error_room = field.error.as_ref().map_or(0, |_| ERROR_HEAD.width());
        let needed_value_width = if kind == ControlKind::Text {
            MIN_TEXT_VALUE_WIDTH
        } else {
            value.text.width()
        } + usize::from(field.error.is_some())
            + error_room;
        let mut prefix = format!("{label}  ");
        let room_beside_label = width.saturating_sub(prefix.width());
        let crowded = room_beside_label < needed_value_width
            || kind == ControlKind::Text && room_beside_label == value.text.width();
        if crowded {
            prefix = if stack {
                "  ".into()
            } else {
                let short = label.rsplit(": ").next().unwrap_or(&label);
                let budget = width.saturating_sub(needed_value_width + 3).max(1);
                format!("{}  ", fit(theme, short, budget))
            };
        }
        let prefix_width = prefix.width().min(width);
        let selected = index == self.selected;
        let cursor_or_ellipsis_cell = field.error.is_some()
            || kind == ControlKind::Text
            || selected && value.text.width() > width.saturating_sub(prefix_width);
        let value_room = width.saturating_sub(prefix_width + usize::from(cursor_or_ellipsis_cell));
        let value_width = value_room
            .saturating_sub(error_room)
            .max(value_room.min(MIN_TEXT_VALUE_WIDTH))
            .max(1);
        let mut displayed_input = InputBuffer::with_text(value.text.clone());
        displayed_input.cursor = value.cursor;
        let layout = super::super::editor::compute_visual_lines(&value.text, value_width);
        let (mut column, mut row) = if selected {
            displayed_input.visual_cursor_from_lines(&layout)
        } else {
            (0, 0)
        };
        if selected && kind != ControlKind::Text && row > 0 {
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
        let shown = if selected && kind != ControlKind::List {
            lines
                .get(row)
                .or_else(|| lines.last())
                .cloned()
                .unwrap_or_default()
        } else if field.error.is_some() || kind == ControlKind::List {
            fit(theme, &value.text, value_width)
        } else {
            value.text.clone()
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
            let column = prefix_width + usize::from(column);
            CursorPlacement {
                column: column.min(width.saturating_sub(1)) as u16,
            }
        });
        RenderRow {
            label_above: (crowded && stack)
                .then(|| Line::styled(fit_label(theme, &label, width), style)),
            line: Line::styled(fit(theme, &text, width), style),
            field: Some(index),
            cursor,
        }
    }

    fn clamp_pager_scroll(&self, lines: usize) -> usize {
        let start = self.pager_scroll.get().min(lines.saturating_sub(1));
        self.pager_scroll.set(start);
        start
    }

    /// Wrapped logical lines for a pager detail page. Only the selected
    /// field (or active card) is materialized, never every field.
    fn detail_lines(
        &self,
        page: DetailPage,
        panel: &Panel<'_>,
        theme: &Theme,
        width: usize,
    ) -> Vec<String> {
        let status = if self.conflict {
            conflict_status(self)
        } else {
            self.status.clone()
        };
        let status = (!status.is_empty()).then(|| format!("Status: {status}"));
        let logical: Vec<String> = match page {
            DetailPage::Diagnostics => {
                if let Some(section) = &self.selected_section {
                    let mut lines = vec![format!("Card: {section}")];
                    if let Some(section) = panel.section(section) {
                        lines.push(section.label.clone());
                        lines.push(section.description.clone());
                    }
                    for (path, error) in &self.section_errors {
                        if path.first().map(String::as_str) == Some(section.as_str()) {
                            lines.push(format!("{}: {error}", path.join(".")));
                        }
                    }
                    if lines.len() == 3 {
                        lines.push("No diagnostics for this card.".into());
                    }
                    lines.extend(status);
                    lines
                } else if let Some(field) = self.fields.get(self.selected) {
                    let mut lines = vec![
                        format!("Field: {}", field.path.join(".")),
                        format!("Value: {}", field.input.text),
                    ];
                    if let Some(error) = &field.error {
                        lines.push(format!("Error: {error}"));
                    } else {
                        lines.push("No error on this field.".into());
                    }
                    lines.extend(warning_lines(&self.draft_warnings(), &field.path));
                    lines.extend(status);
                    lines
                } else {
                    vec!["No field selected.".into()]
                }
            }
            DetailPage::Source => vec![
                format!("Origin: {}", panel.origin.label()),
                format!("Path: {}", panel.path),
                match panel.origin {
                    Origin::Global => "Global configuration file.".into(),
                    Origin::Project => "Project configuration file.".into(),
                    Origin::Custom => {
                        "Custom path: neither the global nor the project file.".into()
                    }
                    Origin::Unknown => "Unknown origin: path is not absolute.".into(),
                },
                "Closing and reopening refreshes and preserves a dirty draft.".into(),
                "Ctrl+R reloads explicitly and discards a dirty draft on success.".into(),
                "A failed reload preserves the draft and shows the raw error.".into(),
                "Esc during a request preserves the draft.".into(),
            ],
            DetailPage::Actions => vec![
                "Ctrl+S save/apply".into(),
                "Ctrl+R reload: discards dirty draft on success; failure keeps it".into(),
                "Reopen: refresh, keeps dirty draft".into(),
                "Ctrl+N add provider/profile/route".into(),
                "Ctrl+D delete selected entry".into(),
                "Ctrl+O discover models on a model field".into(),
                "Enter edit the list on a fallback field".into(),
                "F2 next page: Diagnostics, Source, Actions".into(),
                "↑/↓ fields; PgUp/PgDn scroll an open detail page".into(),
                "Shift+←/→ switch section".into(),
                "? full help on this page".into(),
                "Esc close; draft kept".into(),
            ],
        };
        logical
            .into_iter()
            .flat_map(|line| match page {
                DetailPage::Actions => wrap_hint(&theme.chrome(&line), width.max(1)),
                _ => visual_text_lines(&line, width.max(1)),
            })
            .collect()
    }

    /// Addition overlay: distinct provider/route choices with the selection
    /// visible at any size, unlike the single-choice status line.
    fn draw_addition(&self, frame: &mut Frame, theme: &Theme) {
        let area = frame.area();
        if area.width < 12 || area.height < 5 {
            return;
        }
        let Some((section, choices, selected)) = self.adding.as_ref() else {
            return;
        };
        let compact = compact_overlay(area);
        let mut lines = vec![Line::styled(
            theme.chrome(&format!("Add {section}")),
            theme.title(),
        )];
        let inset = if compact { 0 } else { 2 };
        let room = usize::from(area.height).saturating_sub(lines.len() + inset);
        let hint_width = overlay_hint_width(area, inset);
        let hints = self.held_hint(theme, hint_width).unwrap_or_else(|| {
            hint_rows(
                theme,
                &ADDITION_ACTIONS,
                &ADDITION_PRIORITY,
                hint_width,
                (room / 2).max(1),
            )
        });
        let visible = room.saturating_sub(hints.len()).max(1);
        let start = selected
            .saturating_sub(visible.saturating_sub(1))
            .min(choices.len().saturating_sub(visible));
        for (index, choice) in choices.iter().enumerate().skip(start).take(visible) {
            let marker = if index == *selected { ">" } else { " " };
            lines.push(Line::styled(
                format!("{marker} {}", super::super::sanitize_line(choice)),
                if index == *selected {
                    theme.selected()
                } else {
                    theme.text()
                },
            ));
        }
        lines.extend(
            hints
                .into_iter()
                .map(|hint| Line::styled(hint, theme.dim())),
        );
        draw_overlay(frame, theme, lines);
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
        let compact = compact_overlay(area);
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
        let inset = if compact { 0 } else { 2 };
        let hints = |used: usize| {
            let room = usize::from(area.height).saturating_sub(used + inset);
            let width = overlay_hint_width(area, inset);
            self.held_hint(theme, width).unwrap_or_else(|| {
                hint_rows(
                    theme,
                    &PICKER_ACTIONS,
                    &PICKER_PRIORITY,
                    width,
                    (room / 2).max(1),
                )
            })
        };
        let mut footer = Vec::new();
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
                    footer = hints(lines.len());
                    let reserved = lines.len() + footer.len() + inset;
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
        if footer.is_empty() {
            footer = hints(lines.len());
        }
        lines.extend(
            footer
                .into_iter()
                .map(|hint| Line::styled(hint, theme.dim())),
        );
        // Compact terminals get the picker as a full-area bounded viewport;
        // the candidate window above already scrolls to keep the selection
        // visible at any height.
        draw_overlay(frame, theme, lines);
    }

    fn draw_fallback_editor(&self, frame: &mut Frame, theme: &Theme) {
        let area = frame.area();
        let Some(list) = self.fallback_editor.as_ref() else {
            return;
        };
        let inset = if compact_overlay(area) { 0 } else { 2 };
        let width = usize::from(area.width).saturating_sub(inset);
        let (title, rows, selected, actions, priority): (_, _, _, &[&str], &[&str]) =
            match list.adding {
                Some(choice) => (
                    "Add to",
                    self.fallback_candidates(list),
                    choice,
                    &ADDITION_ACTIONS,
                    &ADDITION_PRIORITY,
                ),
                None => (
                    "Fallbacks of",
                    list.entries
                        .iter()
                        .enumerate()
                        .map(|(index, entry)| format!("{}. {entry}", index + 1))
                        .collect(),
                    list.selected,
                    &FALLBACK_ACTIONS,
                    &FALLBACK_PRIORITY,
                ),
            };
        let room = usize::from(area.height).saturating_sub(1 + inset);
        let hints = hint_rows(theme, actions, priority, width, (room / 2).max(1));
        let available = room.saturating_sub(hints.len()).max(1);
        let notes = self.fallback_notes(theme, width.min(NOTE_WIDTH));
        let visible = rows
            .len()
            .min(
                available
                    .saturating_sub(notes.len())
                    .max(available.div_ceil(2)),
            )
            .max(1);
        let start = selected
            .saturating_sub(visible - 1)
            .min(rows.len().saturating_sub(visible));
        let mut lines = vec![Line::styled(
            fit(theme, &format!("{title} {}", list.profile), width),
            theme.title(),
        )];
        if rows.is_empty() {
            lines.push(Line::styled(fit(theme, "No fallbacks", width), theme.dim()));
        }
        for (index, row) in rows.iter().enumerate().skip(start).take(visible) {
            let (marker, style) = if index == selected {
                (">", theme.selected())
            } else {
                (" ", theme.text())
            };
            lines.push(Line::styled(
                fit(theme, &format!("{marker} {row}"), width),
                style,
            ));
        }
        lines.extend(notes.into_iter().take(available.saturating_sub(visible)));
        lines.extend(
            hints
                .into_iter()
                .map(|hint| Line::styled(hint, theme.dim())),
        );
        draw_overlay(frame, theme, lines);
    }

    fn fallback_notes(&self, theme: &Theme, width: usize) -> Vec<Line<'static>> {
        let Some(list) = self.fallback_editor.as_ref().filter(|l| l.adding.is_none()) else {
            return Vec::new();
        };
        let error = self
            .fields
            .get(self.selected)
            .filter(|field| {
                string_array_from_text(&field.input.text).as_ref() == Some(&list.entries)
            })
            .and_then(|field| field.error.as_ref())
            .map(|error| (format!("ERROR: {error}"), theme.error()));
        let providers = self.provider_by_entry();
        let warnings = same_provider_warnings(&list.profile, &list.entries, |name| {
            providers.get(name).copied()
        });
        list.note
            .map(|note| (note.to_owned(), theme.warning()))
            .into_iter()
            .chain(error)
            .chain(
                warnings
                    .into_iter()
                    .map(|warning| (format!("Warning: {warning}"), theme.warning())),
            )
            .flat_map(|(text, style)| {
                visual_text_lines(&theme.clean(&text), width.max(1))
                    .into_iter()
                    .map(move |line| Line::styled(line, style))
            })
            .collect()
    }

    /// Compact pager: title, a section pager row, a bounded field window
    /// scrolled to the selected field, a status row, and rows of whole
    /// hints. An open detail page replaces the title and pager rows with its
    /// name.
    /// Navigation (Shift+Left/Right sections, Up/Down fields) is unchanged;
    /// only the viewport is smaller. Long selected-field errors are wrapped
    /// grapheme-aware below their field row so the window scrolls them into
    /// view instead of truncating them away.
    /// Returns the row a header mark can share: the pager keeps its position
    /// beside it, a detail page its title and keys, and a chooser its choices.
    fn draw_compact(&self, frame: &mut Frame, area: Rect, theme: &Theme, panel: &Panel<'_>) -> u16 {
        let width = usize::from(area.width);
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
        let list = self.selected_fallback_field();
        let mut actions = field_actions(&COMPACT_ACTIONS, list);
        let header = if let Some(page) = self.pager_detail {
            vec![Line::styled(
                fit(theme, &format!("{} detail", page.label()), width),
                theme.selected(),
            )]
        } else {
            let title = format!("Config ({}): {}", panel.origin.label(), self.path);
            let mut pager = format!("{position}/{} {label}", panel.sections.len());
            for hint in COMPACT_NAVIGATION {
                if pager.width() + 2 + hint.width() <= width {
                    pager.push_str("  ");
                    pager.push_str(&theme.chrome(hint));
                } else {
                    actions.push(hint);
                }
            }
            vec![
                Line::styled(fit(theme, &title, width), theme.title()),
                Line::styled(fit(theme, &pager, width), theme.selected()),
            ]
        };
        let body_y = area.y + header.len() as u16;
        frame.render_widget(
            Paragraph::new(header),
            Rect::new(area.x, area.y, area.width, body_y - area.y),
        );
        let error_lines = if self.selected_section.is_none() && self.pager_detail.is_none() {
            self.fields
                .get(self.selected)
                .and_then(|field| field.error.as_deref())
                .map_or(0, |error| visual_text_lines(error, width).len())
        } else {
            0
        };
        let rows = usize::from(area.bottom() - body_y).saturating_sub(1);
        let room = rows
            .div_ceil(2)
            .min(rows.saturating_sub(1 + error_lines))
            .max(1);
        let hint_width = usize::from(clear_of_mode_badge(area, area).width);
        let hints = if let Some(hint) = self.held_hint(theme, hint_width) {
            hint
        } else if self.pager_detail.is_some() {
            hint_rows(theme, &DETAIL_ACTIONS, &DETAIL_ACTIONS, hint_width, room)
        } else {
            let priority = field_actions(&COMPACT_PRIORITY, list);
            hint_rows(theme, &actions, &priority, hint_width, room)
        };
        let hints_y = area.bottom() - hints.len() as u16;
        let status_y = hints_y - 1;
        let body_height = usize::from(status_y - body_y);
        let mut cursor = None;
        if body_height > 0 {
            if let Some(detail) = self.pager_detail {
                let lines = self.detail_lines(detail, panel, theme, width);
                let start = self.clamp_pager_scroll(lines.len());
                let visible: Vec<Line<'static>> = lines
                    .iter()
                    .skip(start)
                    .take(body_height)
                    .map(|line| Line::styled(fit(theme, line, width), theme.text()))
                    .collect();
                frame.render_widget(
                    Paragraph::new(visible),
                    Rect::new(area.x, body_y, area.width, body_height as u16),
                );
            } else if let Some(active_section) =
                panel.section(&active).or_else(|| panel.sections.first())
            {
                let plan = self.section_plan(active_section, width);
                let selected_row = plan
                    .iter()
                    .position(|row| matches!(row, PlannedRow::Field { index, .. } if *index == self.selected))
                    .unwrap_or(0);
                // Reserve trailing slots for the selected field's wrapped
                // error so its tail is reachable at 39x12; at 12x5 the
                // F2 Diagnostics page is the full-error path.
                let trailing = error_lines.min(body_height.saturating_sub(1));
                let start = selected_row
                    .saturating_sub(body_height.saturating_sub(1).saturating_sub(trailing));
                let mut rendered: Vec<RenderRow> = plan
                    .iter()
                    .skip(start)
                    .take(body_height)
                    .map(|row| self.format_planned(row, theme, width, true, false))
                    .collect();
                if let Some(position) = rendered
                    .iter()
                    .position(|row| row.field == Some(self.selected))
                    && let Some(field) = self.fields.get(self.selected)
                    && let Some(error) = &field.error
                {
                    let wrapped = super::super::visual_text_lines(error, width);
                    let room = body_height.saturating_sub(position + 1);
                    rendered.splice(
                        position + 1..position + 1,
                        wrapped.iter().take(room).map(|line| {
                            RenderRow::text(Line::styled(fit(theme, line, width), theme.error()))
                        }),
                    );
                    rendered.truncate(body_height);
                }
                let mut visible = Vec::new();
                for (offset, row) in rendered.into_iter().enumerate() {
                    if row.field == Some(self.selected)
                        && let Some(placement) = row.cursor
                    {
                        cursor = Some((
                            area.x.saturating_add(placement.column),
                            body_y + offset as u16,
                        ));
                    }
                    visible.push(row.line);
                }
                frame.render_widget(
                    Paragraph::new(visible),
                    Rect::new(area.x, body_y, area.width, body_height as u16),
                );
            }
        }
        let status = self.status_line();
        let status_style = if status.contains("ERROR") || status.contains("Render error:") {
            theme.error()
        } else {
            theme.dim()
        };
        frame.render_widget(
            Paragraph::new(Line::styled(
                fit_status(theme, &status, width),
                status_style,
            )),
            Rect::new(area.x, status_y, area.width, 1),
        );
        frame.render_widget(
            Paragraph::new(
                hints
                    .into_iter()
                    .map(|hint| Line::styled(hint, theme.accent()))
                    .collect::<Vec<_>>(),
            ),
            Rect::new(area.x, hints_y, area.width, area.bottom() - hints_y),
        );
        if self.draw_open_overlay(frame, theme) {
            return area.y;
        }
        if let Some((x, y)) = cursor {
            frame.set_cursor_position((x, y));
        }
        if self.pager_detail.is_some() {
            status_y
        } else {
            body_y - 1
        }
    }

    fn draw_open_overlay(&self, frame: &mut Frame, theme: &Theme) -> bool {
        if self.adding.is_some() {
            self.draw_addition(frame, theme);
        } else if self.model_picker.is_some() {
            self.draw_model_picker(frame, theme);
        } else if self.fallback_editor.is_some() {
            self.draw_fallback_editor(frame, theme);
        } else {
            return false;
        }
        true
    }

    /// What replaces every key hint while these settings wait for a move.
    fn held_hint(&self, theme: &Theme, width: usize) -> Option<Vec<String>> {
        self.held.then(|| vec![move_hint(theme, width, true)])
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
        } else if let Some((section, choices, index)) = &self.adding {
            format!(
                "Add {section}: {}",
                choices.get(*index).map_or("", String::as_str)
            )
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
        if self.held {
            line = line.replace(RELOAD_HINT, "draft preserved");
        }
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

fn cursor_window(value: &ControlValue, width: usize) -> (String, usize) {
    let (before, after) = value.text.split_at(value.cursor);
    let mut column = 0;
    let start = before
        .grapheme_indices(true)
        .rev()
        .take_while(|(_, grapheme)| {
            column += grapheme.width();
            column <= width
        })
        .last()
        .map_or(before.len(), |(at, _)| at);
    let mut shown = before[start..].to_owned();
    let column = shown.width();
    let mut used = column;
    for grapheme in after.graphemes(true) {
        used += grapheme.width();
        if used > width {
            break;
        }
        shown.push_str(grapheme);
    }
    (shown, column)
}

fn control_kind(field: &Field) -> ControlKind {
    if field.is_boolean() {
        ControlKind::Boolean
    } else if field.is_fallback_list() {
        ControlKind::List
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
        ControlKind::List => match string_array_from_text(raw) {
            Some(names) if names.is_empty() => ("(none)".into(), 0),
            Some(names) => (names.join(", "), 0),
            None => (raw.into(), 0),
        },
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

fn fit_label(theme: &Theme, label: &str, width: usize) -> String {
    match label.rsplit_once(": ") {
        Some((entry, setting)) if label.width() > width => {
            let entry_width = width.saturating_sub(setting.width() + 2);
            if entry_width > 1 {
                let entry = fit(theme, entry, entry_width);
                fit(theme, &format!("{entry}: {setting}"), width)
            } else {
                fit(theme, setting, width)
            }
        }
        _ => fit(theme, label, width),
    }
}

fn fit(theme: &Theme, text: &str, width: usize) -> String {
    theme.fit(&theme.clean(text), width)
}
