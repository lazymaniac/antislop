use super::super::input_owner::InputOwner;
use super::super::*;

mod editor;
mod modal;

pub(super) fn draw_remaining(
    app: &mut App,
    frame: &mut Frame,
    theme: &Theme,
    head: Option<&super::direction::Head>,
) {
    draw_selection(app, frame);
    if app.graph_area.is_none() {
        app.agent_menu = None;
    }
    if editor::draw_editor(app, frame, theme, head) {
        return;
    }
    let held = app.is_held(InputOwner::Flow);
    if let Some(flow_editor) = &mut app.flow_editor {
        flow_editor.held = held;
        flow_editor.draw(frame, theme, head.is_some());
        draw_foreground(app, frame, theme);
        return;
    }
    super::direction::draw(app, frame, theme, head);
    draw_interview(app, frame, theme);
    modal::draw_unblock(app, frame, theme);
    modal::draw_graph_filters(app, frame, theme);
    draw_foreground(app, frame, theme);
}

/// A recovery consent arrives on its own and takes keys ahead of the review
/// screen, so it is drawn over it.
pub(super) fn draw_over_review(app: &mut App, frame: &mut Frame, theme: &Theme) {
    draw_selection(app, frame);
    modal::draw_unblock(app, frame, theme);
    draw_foreground(app, frame, theme);
}

// These layers can be opened over configuration and flow/comment editors.
pub(super) fn draw_foreground(app: &mut App, frame: &mut Frame, theme: &Theme) {
    app.draw_attention(frame, theme);
    if let Some(choice) = &mut app.agent_choice {
        choice.draw(frame, theme);
    }
    draw_picker(app, frame, theme);
    draw_help(app, frame, theme);
}

fn draw_selection(app: &mut App, frame: &mut Frame) {
    let area = (!app.selection_blocked())
        .then_some(app.text_area)
        .flatten();
    app.text_selection.draw_scrolled(
        frame.buffer_mut(),
        area,
        app.selection_context(),
        app.text_origin,
    );
}

fn draw_interview(app: &mut App, frame: &mut Frame, theme: &Theme) {
    if !app.direction_area.is_empty() {
        return;
    }
    if app.editor.is_some() || app.foreground_open() || !app.interview_visible() {
        return;
    }
    let area = if app.view.scope_confirmation_summary.is_some() {
        let screen = frame.area();
        let horizontal = (screen.width / 20)
            .max(1)
            .min(screen.width.saturating_sub(view::MIN_TERM_WIDTH) / 2);
        let vertical = (screen.height / 20)
            .max(1)
            .min(screen.height.saturating_sub(view::MIN_TERM_HEIGHT) / 2);
        screen.inner(ratatui::layout::Margin::new(horizontal, vertical))
    } else {
        app.chat_area
    };
    let height = area
        .height
        .min(super::direction::max_interview_height(frame.area()));
    let area = Rect::new(
        area.x,
        area.y + (area.height - height) / 2,
        area.width,
        height,
    );
    let active = app.active_conversation_key();
    if let Some(form) = app.interview_forms.get_mut(&active) {
        form.draw(frame, area, theme);
    }
}

fn draw_picker(app: &mut App, frame: &mut Frame, theme: &Theme) {
    if let Some(picker) = &mut app.picker {
        picker.draw_themed(frame, &app.view, app.help.is_none(), theme);
    }
}

fn draw_help(app: &mut App, frame: &mut Frame, theme: &Theme) {
    if let Some(help) = app.help {
        app.help_scroll = app
            .help_scroll
            .min(help.max_scroll_of(app.help_page, frame.area()));
        help.draw_themed(frame, (app.help_page, app.help_scroll), theme);
    }
}
