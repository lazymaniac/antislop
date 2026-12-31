//! Shared spacing and flat surfaces from the approved Canvas/Workbench references.
use super::super::input_owner::Mode;
use super::super::*;
use unicode_width::UnicodeWidthStr;

pub(in crate::lean::tui) fn inset(area: Rect) -> Rect {
    area.inner(ratatui::layout::Margin::new(
        if area.width >= 100 {
            2
        } else {
            u16::from(area.width >= 40)
        },
        u16::from(area.height >= 30),
    ))
}

/// The narrowest area that takes the badge's long form.
pub(super) const LONG_BADGE_FROM: u16 = 60;
/// Columns left of the attention badge from which the review badge is written
/// out, and from which there is room for it at all.
const REVIEW_BADGE_FROM: u16 = 110;
const SHORT_REVIEW_BADGE_FROM: u16 = 12;

/// The count of what needs the user, or that it is not known, always shown and
/// always clickable.
pub(super) fn attention_badge(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) -> Rect {
    let queue = app.attention_queue();
    let label = if area.width >= LONG_BADGE_FROM {
        format!("[J Attention: {}]", queue.mark(true))
    } else {
        format!("J Attn:{}", queue.mark(false))
    };
    let style = if queue.uncertain() {
        theme.warning()
    } else if queue.count() > 0 {
        theme.decision()
    } else {
        theme.dim()
    };
    let label = theme.fit(&label, usize::from(area.width));
    let width = label.width() as u16;
    let hit = Rect::new(area.right() - width, area.y, width, 1);
    frame.render_widget(Paragraph::new(label).style(style), hit);
    app.brand_actions.push((hit, Command::Attention));
    hit
}

/// The key of the code review at the right end of `area`, which returns what is
/// left of it. A narrow header has no room for it.
fn review_badge(frame: &mut Frame, area: Rect, app: &mut App, theme: &Theme) -> Rect {
    let label = match area.width {
        REVIEW_BADGE_FROM.. => "[R Code review]",
        SHORT_REVIEW_BADGE_FROM.. => "R Review",
        _ => return area,
    };
    let width = label.width() as u16;
    let hit = Rect::new(area.right() - width, area.y, width, 1);
    frame.render_widget(Paragraph::new(label).style(theme.accent()), hit);
    app.brand_actions.push((hit, Command::CodeReview));
    Rect {
        width: area.width - width - 1,
        ..area
    }
}

/// Terminals too short for the header keep the count in a corner without
/// hiding compact titles on minimum-width terminals.
pub(super) fn compact_attention_badge(frame: &mut Frame, app: &mut App, theme: &Theme) {
    let shown = |(_, command): &(Rect, Command)| *command == Command::Attention;
    if !app.brand_actions.iter().any(shown) {
        overlay_attention_badge(frame, app, theme);
    }
}

/// The dock's prompt can share the badge's row at minimum width. A badge that
/// reports a problem is painted over it, so its mark and warning stay whole.
pub(super) fn keep_attention_mark(frame: &mut Frame, app: &mut App, dock: Rect, theme: &Theme) {
    let shared = app
        .brand_actions
        .iter()
        .any(|(hit, command)| *command == Command::Attention && hit.intersects(dock));
    if shared && app.attention_queue().uncertain() {
        overlay_attention_badge(frame, app, theme);
    }
}

/// The settings paint over the header, so the badge returns on top of them.
/// The narrowest layout needs every row for the settings themselves: there it
/// takes the `shared` row, and only while it has something to report.
pub(super) fn settings_attention_badge(
    frame: &mut Frame,
    app: &mut App,
    shared: Option<u16>,
    theme: &Theme,
) {
    app.brand_actions
        .retain(|(_, command)| *command != Command::Attention);
    let screen = frame.area();
    if screen.is_empty() {
        return;
    }
    let shared = shared.filter(|_| screen.width < 24);
    if shared.is_some() && app.attention_queue().quiet() {
        return;
    }
    let row = Rect::new(screen.x, shared.unwrap_or(screen.y), screen.width, 1);
    attention_badge(frame, row, app, theme);
}

/// Keeps the badge in a corner without hiding compact titles on minimum-width
/// terminals.
pub(super) fn overlay_attention_badge(frame: &mut Frame, app: &mut App, theme: &Theme) {
    app.brand_actions
        .retain(|(_, command)| *command != Command::Attention);
    let screen = frame.area();
    if screen.is_empty() {
        return;
    }
    let y = if screen.width < 24 && screen.height >= 4 {
        screen.bottom() - 2
    } else {
        screen.y
    };
    attention_badge(frame, Rect::new(screen.x, y, screen.width, 1), app, theme);
}

pub(super) fn brand(
    frame: &mut Frame,
    mut area: Rect,
    app: &mut App,
    theme: &Theme,
) -> Option<Rect> {
    if area.is_empty() {
        return None;
    }
    let lit = app.scenery.hang_name(area, theme);
    let mark = lit.unwrap_or("> antislop  ".len() as u16);
    // A narrow header has a third row free; a wide one has room beside the
    // session's status.
    if area.height > 2 {
        let row = Rect::new(area.x, area.y + 2, area.width, 1);
        let badge = attention_badge(frame, row, app, theme);
        let beside = badge.x.saturating_sub(row.x + 2);
        review_badge(
            frame,
            Rect {
                width: beside,
                ..row
            },
            app,
            theme,
        );
    } else {
        let badge = attention_badge(frame, area, app, theme);
        area.width = badge.x.saturating_sub(area.x + 2);
        area.width = review_badge(frame, area, app, theme)
            .width
            .saturating_sub(1);
    }
    let active_project = app.projects.get(app.active_project);
    let project = view::clean_line(active_project.map_or(app.project.as_str(), |p| &p.name));
    let branch = app
        .view
        .session_branch
        .as_deref()
        .or_else(|| active_project.and_then(|project| project.branch.as_deref()))
        .map(|branch| theme.clean(branch))
        .unwrap_or_else(|| theme.chrome("—"));
    let state = if app.view.paused {
        "paused"
    } else if app.view.idle {
        "ready"
    } else {
        "running"
    };
    let clock = super::super::flow_editor::format_clock_mm_ss(
        app.view
            .session_time
            .elapsed_ms(crate::lean::store::now_ms()),
    );
    let full_status = if app.observer {
        theme.chrome(&format!("observer · {state} · {clock}"))
    } else {
        theme.chrome(&format!("{state} · {clock}"))
    };
    let status = if area.width >= (full_status.width() as u16).saturating_add(13) {
        Some(full_status)
    } else if app.observer && area.width >= ("observer".len() as u16).saturating_add(13) {
        Some(theme.chrome("observer"))
    } else {
        None
    };
    let right = status.as_ref().map(|status| {
        let width = status.width() as u16;
        Rect::new(area.right() - width, area.y, width, 1)
    });
    let mut left_width = right.map_or(area.width, |right| right.x.saturating_sub(area.x + 2));
    let session = theme.clean(&app.session_subject(theme.glyphs().dot));
    let agents = theme.chrome(&app.view.agents_label());
    let labels_width = agents.width() + session.width() + 2;
    // Short names leave more of the row to the labels.
    let names_width = (project.width() + branch.width() + 16).min(48) as u16;
    let inline_width = usize::from(left_width.saturating_sub(names_width));
    let labels_area = if area.height > 2 {
        let reserved = if app.decisions_waiting() > 0 && area.width >= 60 {
            22
        } else {
            0
        };
        let width = labels_width.min(usize::from(area.width.saturating_sub(reserved))) as u16;
        Some(Rect::new(
            area.right() - reserved - width,
            area.y + 1,
            width,
            1,
        ))
    } else if inline_width >= 18 {
        let width = labels_width.min(inline_width) as u16;
        let x = area.x + left_width - width;
        left_width = left_width.saturating_sub(width + 2);
        Some(Rect::new(x, area.y, width, 1))
    } else {
        None
    };
    if let Some(labels_area) = labels_area.filter(|area| area.width >= 5) {
        let available = usize::from(labels_area.width - 2);
        let agents_width = agents
            .width()
            .min(available - session.width().min(available / 2));
        let agents = theme.fit(&agents, agents_width);
        let session = theme.fit(&session, available.saturating_sub(agents.width()));
        let agents_area = Rect::new(labels_area.x, labels_area.y, agents.width() as u16, 1);
        let session_area = Rect::new(
            agents_area.right() + 2,
            labels_area.y,
            session.width() as u16,
            1,
        );
        for (label, hit, command) in [
            (agents, agents_area, Command::ChooseAgents),
            (session, session_area, Command::SwitchConversation),
        ] {
            frame.render_widget(
                Paragraph::new(label).style(theme.text().add_modifier(Modifier::UNDERLINED)),
                hit,
            );
            app.brand_actions.push((hit, command));
        }
    }
    let available = usize::from(left_width.saturating_sub(mark));
    // Reserve room for both identities when possible, while short names leave
    // all remaining space for the other label.
    let project_width = if available >= 4 {
        available - 2 - branch.width().min((available - 2) / 2)
    } else {
        available
    };
    let project = theme.fit(&project, project_width);
    let branch_width = if project.is_empty() {
        available
    } else {
        available.saturating_sub(project.width() + 2)
    };
    let mut spans = vec![
        Span::styled("> ", theme.accent()),
        Span::styled("antislop", theme.text()),
    ];
    if lit.is_some() {
        // The name hangs there in lights.
        spans = vec![Span::raw(" ".repeat(usize::from(mark - 2)))];
    }
    if !project.is_empty() {
        spans.push(Span::raw("  "));
        spans.push(Span::styled(
            project.clone(),
            theme.text().add_modifier(Modifier::UNDERLINED),
        ));
        app.brand_actions.push((
            Rect::new(area.x + mark, area.y, project.width() as u16, 1),
            Command::Projects,
        ));
    }
    if branch_width > 0 {
        spans.push(Span::styled(
            format!("  {}", theme.fit(&branch, branch_width)),
            theme.dim(),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(spans)),
        Rect::new(area.x, area.y, left_width, 1),
    );
    if let (Some(status), Some(right)) = (status, right) {
        let style = if app.observer {
            theme.warning()
        } else {
            theme.accent()
        };
        frame.render_widget(Paragraph::new(status).style(style), right);
    }
    right
}

/// What the empty message field suggests writing.
pub(super) const DIRECTION_HINT: &str = "Give direction, change scope, ask a question…";

pub(super) fn direction(
    frame: &mut Frame,
    area: Rect,
    failure: Option<&str>,
    typing_to: Option<&str>,
    theme: &Theme,
) {
    if area.is_empty() {
        return;
    }
    frame.render_widget(Block::default().style(theme.raised()), area);
    let y = area.y + u16::from(area.height >= 3);
    let padding = u16::from(area.width >= 20) * 2;
    let width = area.width.saturating_sub(padding * 2);
    let line = if let Some(failure) = failure {
        let available = width.saturating_sub(if width >= 24 { 8 } else { 0 });
        Line::styled(
            theme.fit(&theme.clean(failure), usize::from(available)),
            theme.error(),
        )
    } else if let Some(agent) = typing_to {
        let keys = format!("Your keys go to {} · Ctrl+] return", theme.clean(agent));
        Line::styled(
            theme.fit(&theme.chrome(&keys), usize::from(width)),
            theme.accent(),
        )
    } else {
        Line::from(vec![
            Span::styled(":  ", theme.accent()),
            Span::styled(
                theme.fit(
                    &theme.chrome(DIRECTION_HINT),
                    usize::from(width.saturating_sub(12)),
                ),
                theme.dim(),
            ),
        ])
    };
    frame.render_widget(
        Paragraph::new(line),
        Rect::new(area.x + padding, y, width, 1),
    );
    if width >= 24 && typing_to.is_none() {
        frame.render_widget(
            Paragraph::new("i type").style(theme.text()),
            Rect::new(area.right().saturating_sub(padding + 6), y, 6, 1),
        );
    }
}

pub(super) fn keybar(
    app: &mut App,
    frame: &mut Frame,
    area: Rect,
    keys: &[(&str, KeyCode, KeyModifiers)],
    theme: &Theme,
) {
    let area = super::clear_of_mode_badge(area, frame.area());
    let mut x = area.x;
    for (label, code, modifiers) in keys {
        let mut label = theme.chrome(label);
        if x == area.x && label.width() > usize::from(area.width) {
            label = theme.fit(&label, usize::from(area.width));
        }
        let width = label.width() as u16;
        if x.saturating_add(width) > area.right() {
            break;
        }
        let hit = Rect::new(x, area.y, width, 1);
        app.scenery.name_key(hit, &label);
        frame.render_widget(Paragraph::new(label).style(theme.dim()), hit);
        let prints = matches!(code, KeyCode::Char(_))
            && !modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        if !prints || app.mode() == Mode::Navigation {
            app.chrome_keys.push((hit, *code, *modifiers));
        }
        x = x.saturating_add(width + 4);
    }
}

pub(super) fn notice_row(app: &App, frame: &mut Frame, area: Rect, theme: &Theme) -> Rect {
    let (area, row) = super::direction::reserve_head_row(area, app.notice.is_some());
    if let Some(notice) = &app.notice {
        frame.render_widget(
            Paragraph::new(theme.chrome(&theme.clean(notice))).style(theme.warning()),
            row,
        );
    }
    area
}

/// Keep live and historical plans in the same application shell as Canvas.
pub(super) fn branded_area(app: &mut App, frame: &mut Frame, theme: &Theme) -> Rect {
    let screen = frame.area();
    let body = inset(screen);
    let height = if body.height >= 10 && body.width < 88 {
        3
    } else if body.height >= 25 {
        2
    } else {
        u16::from(body.height >= 10)
    };
    brand(
        frame,
        Rect::new(body.x, body.y, body.width, height),
        app,
        theme,
    );
    let top = body.y + height;
    Rect::new(
        screen.x,
        top,
        screen.width,
        screen.bottom().saturating_sub(top),
    )
}
