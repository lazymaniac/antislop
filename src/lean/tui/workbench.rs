//! Shared geometry and role policy for the agent/session Workbench.
//!
//! Content and native terminal adapters receive these rectangles; neither
//! adapter decides the outer split or the active target.

use super::{NavigationFocus, WorkbenchPresentation, WorkbenchTab, WorkbenchTarget};
use ratatui::layout::{Constraint, Layout, Rect};
use std::collections::HashMap;

#[cfg(test)]
thread_local! {
    // Task rows visited while indexing, then attempted metadata lookups.
    pub(super) static METADATA_WORK: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
    pub(super) static PROJECTION_BUILDS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

#[derive(Debug, Clone)]
pub struct SidebarRow {
    pub key: String,
    pub label: String,
    pub stage: bool,
    pub(super) metadata: bool,
}

pub fn sidebar(view: &super::view::View) -> Vec<SidebarRow> {
    let projection = super::work_units::WorkUnits::new(view);
    sidebar_with_units(view, &projection)
}

/// Derive rows from the same ownership projection used to paint selection.
pub(super) fn sidebar_with_units(
    view: &super::view::View,
    projection: &super::work_units::WorkUnits,
) -> Vec<SidebarRow> {
    #[cfg(test)]
    PROJECTION_BUILDS.with(|count| {
        let (units, rows) = count.get();
        count.set((units, rows + 1));
    });
    let mut tasks_by_id = HashMap::with_capacity(view.tasks.len());
    for task in &view.tasks {
        #[cfg(test)]
        METADATA_WORK.with(|count| {
            let (visits, lookups) = count.get();
            count.set((visits + 1, lookups));
        });
        // Preserve the first match used by the former linear search.
        tasks_by_id.entry(task.id.as_str()).or_insert(task);
    }
    let mut rows = vec![SidebarRow {
        key: "conversation".into(),
        label: "SESSION TASKS".into(),
        stage: false,
        metadata: false,
    }];
    for unit in &projection.units {
        rows.push(SidebarRow {
            key: unit.card.clone(),
            label: String::new(),
            stage: false,
            metadata: false,
        });
        rows.push(SidebarRow {
            key: unit.card.clone(),
            label: unit.title.clone(),
            stage: false,
            metadata: false,
        });
        if let Some(task) = unit.task.as_deref().and_then(|id| {
            #[cfg(test)]
            METADATA_WORK.with(|count| {
                let (visits, lookups) = count.get();
                count.set((visits, lookups + 1));
            });
            tasks_by_id.get(id)
        }) {
            rows.push(SidebarRow {
                key: unit.card.clone(),
                label: format!("  {} · round {}", task.kind, task.round),
                stage: false,
                metadata: true,
            });
        }
        if let Some(activity) = unit.review_activity(view) {
            rows.push(SidebarRow {
                key: unit.card.clone(),
                label: format!("  {activity}"),
                stage: false,
                metadata: true,
            });
        }
        for stage in &unit.stages {
            rows.push(SidebarRow {
                key: stage.id.0.clone(),
                label: format!("  {}", stage.label),
                stage: true,
                metadata: false,
            });
        }
    }
    rows
}

pub fn visible_start(rows: &[SidebarRow], target: &WorkbenchTarget, height: u16) -> usize {
    sidebar_position(rows, target, height).0
}

pub(super) fn sidebar_position<'a>(
    rows: &'a [SidebarRow],
    target: &WorkbenchTarget,
    height: u16,
) -> (usize, Option<&'a SidebarRow>) {
    let selected = match target {
        WorkbenchTarget::Session => "conversation",
        WorkbenchTarget::Agent(key) => key,
    };
    let stage = |key: &str| {
        rows.iter()
            .enumerate()
            .find(|(_, row)| row.stage && row.key == key)
    };
    let active = stage(selected)
        .or_else(|| rows.iter().enumerate().find(|(_, row)| row.key == selected))
        .or_else(|| {
            // A task can be inspected as a reviewer before that stage starts.
            let task = selected.strip_prefix("reviewer:")?;
            stage(&format!("worker:{task}"))
        });
    let at = active.map_or(0, |(index, _)| index);
    let height = usize::from(height);
    let start = at
        .saturating_sub(height / 2)
        .min(rows.len().saturating_sub(height));
    (start, active.map(|(_, row)| row))
}

const MIN_PANEL_HEIGHT: u16 = 8;
const LIST_WIDTH: u16 = 30;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkbenchRole {
    Session,
    Worker,
    Reviewer,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkbenchContext {
    pub target: WorkbenchTarget,
    pub role: WorkbenchRole,
    pub round: Option<u64>,
    pub focus: NavigationFocus,
}

pub fn context(target: &WorkbenchTarget, presentation: &WorkbenchPresentation) -> WorkbenchContext {
    let role = match target {
        WorkbenchTarget::Session => WorkbenchRole::Session,
        WorkbenchTarget::Agent(key) => {
            match key.split_once(':').map_or(key.as_str(), |(role, _)| role) {
                "worker" => WorkbenchRole::Worker,
                "reviewer" => WorkbenchRole::Reviewer,
                other => WorkbenchRole::Other(other.to_owned()),
            }
        }
    };
    WorkbenchContext {
        target: target.clone(),
        role,
        round: presentation.round,
        focus: presentation.focus,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WorkbenchAreas {
    pub list: Rect,
    pub content: Rect,
    pub separator: Rect,
    pub terminal: Rect,
    pub header: Rect,
    pub footer: Rect,
    pub list_visible: bool,
    pub split: bool,
}

/// Allocate the Workbench once for both task and session content adapters.
/// Secondary panes need 120 columns; the PTY split needs 30 rows.
/// Both thresholds are measured against the complete terminal viewport.
pub fn areas(
    viewport: Rect,
    presentation: &WorkbenchPresentation,
    focus: NavigationFocus,
) -> WorkbenchAreas {
    areas_with_footer(
        viewport,
        presentation,
        focus,
        if viewport.height >= 40 { 3 } else { 2 },
    )
}

pub(in crate::lean::tui) fn areas_with_footer(
    viewport: Rect,
    presentation: &WorkbenchPresentation,
    focus: NavigationFocus,
    footer_height: u16,
) -> WorkbenchAreas {
    if viewport.is_empty() {
        return WorkbenchAreas::default();
    }
    let margin = ratatui::layout::Margin::new(
        if viewport.width >= 100 {
            2
        } else {
            u16::from(viewport.width >= 40)
        },
        u16::from(viewport.height >= 30),
    );
    let header_height = if viewport.height < 10 {
        1
    } else if viewport.width < 90 {
        3
    } else {
        2
    };
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(header_height),
        Constraint::Min(0),
        Constraint::Length(footer_height),
    ])
    .areas(viewport.inner(margin));
    let wide_enough = viewport.width >= 120;
    let list_visible = (wide_enough && presentation.list_visible) || presentation.list_requested;
    if presentation.list_requested && viewport.width < 90 {
        return WorkbenchAreas {
            list: body,
            header,
            footer,
            list_visible: true,
            ..Default::default()
        };
    }
    let (list, work) = if list_visible {
        let [list, _, work] = Layout::horizontal([
            Constraint::Length(LIST_WIDTH),
            Constraint::Length(3),
            Constraint::Min(0),
        ])
        .areas(body);
        (list, work)
    } else {
        (Rect::default(), body)
    };
    let can_split = viewport.height >= 30
        && presentation.split
        && !presentation.zoomed
        && work.height > MIN_PANEL_HEIGHT * 2;
    let (content, separator, terminal) = if presentation.tab == WorkbenchTab::Pty {
        let [tabs, terminal] = Layout::vertical([
            Constraint::Length(tab_strip_height(work.height)),
            Constraint::Min(0),
        ])
        .areas(work);
        (tabs, Rect::default(), terminal)
    } else if can_split {
        let usable = work.height.saturating_sub(1);
        let percent = u16::from(presentation.terminal_percent.clamp(1, 99));
        let preferred_terminal = (u32::from(usable) * u32::from(percent) / 100) as u16;
        let terminal_height = preferred_terminal.clamp(MIN_PANEL_HEIGHT, usable - MIN_PANEL_HEIGHT);
        let content_height = usable - terminal_height;
        let [content, separator, terminal] = Layout::vertical([
            Constraint::Length(content_height),
            Constraint::Length(1),
            Constraint::Length(terminal_height),
        ])
        .areas(work);
        (content, separator, terminal)
    } else if presentation.zoomed && presentation.split {
        if focus == NavigationFocus::WorkbenchTerminal {
            (Rect::default(), Rect::default(), work)
        } else {
            (work, Rect::default(), Rect::default())
        }
    } else {
        (work, Rect::default(), Rect::default())
    };
    WorkbenchAreas {
        list,
        content,
        separator,
        terminal,
        header,
        footer,
        list_visible,
        split: can_split && presentation.tab != WorkbenchTab::Pty,
    }
}

/// Resize the PTY share from a pointer position, clamped to both 8-row minima.
pub fn resize_at(viewport: Rect, presentation: &mut WorkbenchPresentation, row: u16) -> bool {
    resize_areas(
        areas(viewport, presentation, NavigationFocus::WorkbenchContent),
        presentation,
        row,
    )
}

pub(in crate::lean::tui) fn resize_areas(
    current: WorkbenchAreas,
    presentation: &mut WorkbenchPresentation,
    row: u16,
) -> bool {
    if !current.split
        || current.content.height + current.separator.height + current.terminal.height == 0
    {
        return false;
    }
    let work_top = current.content.y;
    let work_bottom = current.terminal.bottom();
    let usable = work_bottom.saturating_sub(work_top).saturating_sub(1);
    let terminal = work_bottom
        .saturating_sub(row.saturating_add(1))
        .clamp(MIN_PANEL_HEIGHT, usable.saturating_sub(MIN_PANEL_HEIGHT));
    let percent = u32::from(terminal) * 100 / u32::from(usable.max(1));
    presentation.terminal_percent = percent.clamp(1, 99) as u8;
    true
}

fn tab_strip_height(height: u16) -> u16 {
    match height {
        10.. => 3,
        3..=9 => 2,
        _ => 1,
    }
}

/// Keep the same tab strip height when switching between Workbench surfaces.
pub(super) fn tab_strip_and_body(areas: WorkbenchAreas) -> (Rect, Rect) {
    let area = areas.content;
    if area.is_empty() {
        return (area, area);
    }
    let height = area.height + areas.separator.height + areas.terminal.height;
    let panel = area.inner(ratatui::layout::Margin::new(
        u16::from(area.width >= 80) * 2,
        0,
    ));
    let tabs = Rect {
        height: tab_strip_height(height).min(panel.height),
        ..panel
    };
    let remaining = panel.bottom().saturating_sub(tabs.bottom());
    let body = Rect {
        y: tabs.bottom(),
        height: remaining.saturating_sub(u16::from(tabs.height == 3)),
        ..panel
    };
    (tabs, body)
}

pub fn tabs_for(_key: &str, delivers_changes: bool) -> Vec<WorkbenchTab> {
    let mut tabs = vec![WorkbenchTab::Summary, WorkbenchTab::Pty];
    if delivers_changes {
        tabs.push(WorkbenchTab::Diff);
    }
    tabs.push(WorkbenchTab::Conversation);
    tabs
}

pub fn default_tab(_key: &str, _delivers_changes: bool) -> WorkbenchTab {
    WorkbenchTab::Summary
}

pub fn neighbour_tab(
    key: &str,
    delivers_changes: bool,
    current: WorkbenchTab,
    direction: isize,
) -> WorkbenchTab {
    let tabs = tabs_for(key, delivers_changes);
    let at = tabs.iter().position(|tab| *tab == current).unwrap_or(0) as isize;
    tabs[(at + direction).rem_euclid(tabs.len() as isize) as usize]
}

pub(super) fn tab_line(
    area: Rect,
    key: &str,
    delivers: bool,
    active: WorkbenchTab,
    theme: &super::Theme,
) -> (ratatui::text::Line<'static>, Vec<(Rect, WorkbenchTab)>) {
    use ratatui::text::Span;
    let mut spans = Vec::new();
    let mut hits = Vec::new();
    let mut x = area.x;
    for (index, tab) in tabs_for(key, delivers).into_iter().enumerate() {
        let label = format!(" {} {} ", index + 1, tab_label(tab));
        let width = label.len() as u16;
        let hit = Rect::new(
            x,
            area.y,
            width.min(area.right().saturating_sub(x)),
            area.height,
        );
        if !hit.is_empty() {
            hits.push((hit, tab));
        }
        x = x.saturating_add(width);
        spans.push(Span::styled(
            label,
            if tab == active {
                theme.accent()
            } else {
                theme.dim()
            },
        ));
    }
    (ratatui::text::Line::from(spans), hits)
}

fn tab_label(tab: WorkbenchTab) -> &'static str {
    match tab {
        WorkbenchTab::Summary => "Summary",
        WorkbenchTab::Conversation => "Conversation",
        WorkbenchTab::Pty => "PTY",
        WorkbenchTab::Checks => "Checks",
        WorkbenchTab::Diff => "Diff",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_threshold_split_and_small_viewport_focus_are_bounded() {
        let presentation = WorkbenchPresentation {
            split: true,
            ..Default::default()
        };
        let below = areas(
            Rect::new(0, 0, 119, 29),
            &presentation,
            NavigationFocus::WorkbenchContent,
        );
        assert!(!below.list_visible);
        assert!(!below.split);
        let at = areas(
            Rect::new(0, 0, 120, 30),
            &presentation,
            NavigationFocus::WorkbenchContent,
        );
        assert!(at.list_visible);
        assert!(at.split);
        assert!(at.content.height >= MIN_PANEL_HEIGHT);
        assert!(at.terminal.height >= MIN_PANEL_HEIGHT);
        let short = areas(
            Rect::new(0, 0, 80, 24),
            &presentation,
            NavigationFocus::WorkbenchTerminal,
        );
        assert!(!short.split);
        assert!(short.terminal.is_empty());
        assert_eq!(short.content.height, short.footer.y - short.header.bottom());
    }

    #[test]
    fn split_resize_and_zoom_keep_a_valid_preference() {
        let mut presentation = WorkbenchPresentation {
            split: true,
            ..Default::default()
        };
        let viewport = Rect::new(0, 0, 120, 40);
        assert!(resize_at(viewport, &mut presentation, 12));
        assert!(presentation.terminal_percent > 40);
        let before = presentation.terminal_percent;
        presentation.zoomed = true;
        let zoom = areas(viewport, &presentation, NavigationFocus::WorkbenchTerminal);
        assert!(zoom.content.is_empty());
        assert_eq!(zoom.terminal.height, 33);
        assert_eq!(presentation.terminal_percent, before);
    }

    #[test]
    fn tab_policy_keeps_one_conversation_and_shows_diff_for_deliveries() {
        assert_eq!(
            tabs_for("conversation", false),
            [
                WorkbenchTab::Summary,
                WorkbenchTab::Pty,
                WorkbenchTab::Conversation
            ]
        );
        assert_eq!(
            tabs_for("worker:t1", true),
            [
                WorkbenchTab::Summary,
                WorkbenchTab::Pty,
                WorkbenchTab::Diff,
                WorkbenchTab::Conversation
            ]
        );
    }

    #[test]
    fn context_identifies_target_role_round_and_focus() {
        let presentation = WorkbenchPresentation {
            round: Some(3),
            focus: NavigationFocus::WorkbenchTerminal,
            ..WorkbenchPresentation::default()
        };
        let context = context(
            &WorkbenchTarget::Agent("reviewer:task-1".into()),
            &presentation,
        );
        assert_eq!(context.role, WorkbenchRole::Reviewer);
        assert_eq!(context.round, Some(3));
        assert_eq!(context.focus, NavigationFocus::WorkbenchTerminal);
    }
}
