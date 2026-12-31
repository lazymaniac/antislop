use super::super::super::app::jump_guard::move_hint;
use super::super::super::input_owner::InputOwner;
use super::super::super::task_change::{ChangeTarget, Drawn, Window};
use super::super::super::*;

pub(super) fn draw_editor(
    app: &mut App,
    frame: &mut Frame,
    theme: &Theme,
    head: Option<&super::super::direction::Head>,
) -> bool {
    let Some(editor) = &app.editor else {
        return false;
    };
    // The keys below the editor are not the ones it takes.
    app.chrome_keys.clear();
    if let Some(change) = ChangeTarget::parse(&editor.target) {
        draw_change(app, frame, theme, head, &change);
        return false;
    }
    let area = frame.area();
    let inner_width = usize::from(area.width.saturating_sub(3).max(1));
    app.editor_width = inner_width;
    let lines = visual_text_lines(&editor.input.text, inner_width);
    let comments: Vec<String> = app
        .view
        .comments_on(&editor.target)
        .into_iter()
        .take(4)
        .map(|comment| format!("#{} [{}] {}", comment.id, comment.status, comment.text))
        .collect();
    let comment_rows = comments.len().min(4);
    let height = (lines.len().clamp(1, 6) + comment_rows + 1).min(9) as u16 + 2;
    if area.height >= 3
        && let Some(head) = head
    {
        // The editor covers the dock's rows and the footer, so the queued head
        // keeps the frame's last row: the only sign a decision waits while the
        // editor is open.
        super::super::direction::paint_head_line(
            frame,
            Rect::new(area.x, area.bottom().saturating_sub(1), area.width, 1),
            head,
            theme,
        );
    }
    if area.height < height + 1 {
        return true;
    }
    let visible = usize::from(height.saturating_sub(2))
        .saturating_sub(comment_rows)
        .saturating_sub(1)
        .max(1);
    let (column, row) = editor.input.visual_cursor(inner_width);
    let shown = row
        .saturating_sub(visible.saturating_sub(1))
        .min(lines.len().saturating_sub(visible));
    let end = (shown + visible).min(lines.len());
    let box_area = Rect::new(area.x, area.bottom() - 1 - height, area.width, height);
    frame.render_widget(Clear, box_area);
    frame.render_widget(
        editor_box(
            editor,
            &comments,
            &lines[shown..end],
            theme,
            app.is_held(InputOwner::Editor)
                .then(|| move_hint(theme, usize::from(area.width.saturating_sub(3)), true)),
        ),
        box_area,
    );
    draw_editor_cursor(
        app,
        frame,
        box_area,
        (column, row),
        (shown, visible),
        comment_rows as u16,
    );
    false
}

fn draw_change(
    app: &mut App,
    frame: &mut Frame,
    theme: &Theme,
    head: Option<&super::super::direction::Head>,
    target: &ChangeTarget,
) {
    let (area, head_row) = super::super::direction::reserve_head_row(frame.area(), head.is_some());
    if let Some(head) = head {
        super::super::direction::paint_head_line(frame, head_row, head, theme);
    }
    let Some(editor) = &app.editor else {
        return;
    };
    let window = Window {
        target,
        view: &app.view,
        input: &editor.input,
        problem: app.notice.as_deref().filter(|text| text.starts_with('✗')),
        theme,
    };
    let send = window.send_label();
    let Drawn {
        field_width,
        cursor,
        keys,
    } = window.draw(frame, area);
    app.editor_width = field_width;
    if !app.foreground_open() {
        frame.set_cursor_position(cursor);
    }
    if app.is_held(InputOwner::Editor) {
        let hint = move_hint(theme, usize::from(keys.width), true);
        frame.render_widget(Paragraph::new(hint).style(theme.accent()), keys);
        return;
    }
    let actions = [
        (send, KeyCode::Enter, KeyModifiers::NONE),
        ("Esc close", KeyCode::Esc, KeyModifiers::NONE),
        ("Alt+Enter new line", KeyCode::Enter, KeyModifiers::ALT),
    ];
    super::super::chrome::keybar(app, frame, keys, &actions, theme);
}

fn editor_box(
    editor: &Editor,
    comments: &[String],
    lines: &[String],
    theme: &Theme,
    held: Option<String>,
) -> Paragraph<'static> {
    let rows = comments
        .iter()
        .cloned()
        .map(Line::raw)
        .chain(std::iter::once(Line::raw(editor_prompt(&editor.target))))
        .chain(lines.iter().cloned().map(Line::raw))
        .collect::<Vec<_>>();
    Paragraph::new(rows).block(
        Block::default()
            .borders(Borders::ALL)
            .border_style(theme.frame())
            .border_set(theme.borders())
            .title(match held {
                Some(hint) => held_title(&editor.target, theme, &hint),
                None => editor_title(&editor.target, theme),
            }),
    )
}

fn editor_title(target: &str, theme: &Theme) -> String {
    let separator = theme.chrome("·");
    if let Some(rest) = target.strip_prefix("unblock:") {
        let mut parts = rest.splitn(3, ':');
        let action = parts.next().unwrap_or_default();
        let plan = parts.next().unwrap_or_default();
        let task = parts.next().unwrap_or_default();
        format!(
            " {} {separator} plan {plan} {separator} task {task} {separator} optional scoped text {separator} Enter send {separator} Alt+Enter newline {separator} Esc cancel ",
            action.replace('_', " "),
        )
    } else if let Some(plan) = target.strip_prefix("reject:") {
        format!(
            " reject plan {plan} {separator} optional reason {separator} Enter reject {separator} Alt+Enter newline {separator} Esc cancel "
        )
    } else {
        format!(
            " comment on {} {separator} Enter send {separator} Alt+Enter newline {separator} Esc cancel ",
            target_name(target)
        )
    }
}

/// The move comes first, so that a narrow box cuts the subject instead.
fn held_title(target: &str, theme: &Theme, hint: &str) -> String {
    let separator = theme.chrome("·");
    let subject = if let Some(rest) = target.strip_prefix("unblock:") {
        rest.split(':').next().unwrap_or_default().replace('_', " ")
    } else if let Some(plan) = target.strip_prefix("reject:") {
        format!("reject plan {plan}")
    } else {
        format!("comment on {}", target_name(target))
    };
    format!(" {hint} {separator} {subject} ")
}

fn editor_prompt(target: &str) -> String {
    if let Some(rest) = target.strip_prefix("unblock:") {
        let action = rest.split(':').next().unwrap_or_default();
        return match action {
            "retry_with_guidance" => "Hint for this worker (optional):".into(),
            "restart_agent" => "Context for the fresh agent session (optional):".into(),
            _ => "Additional context for this recovery action (optional):".into(),
        };
    }
    if let Some(plan) = target.strip_prefix("reject:") {
        return format!("Reason for rejecting plan {plan} (optional):");
    }
    let name = target_name(target);
    if crate::lean::diff::target(target).is_some() || target.starts_with("plan") {
        return format!("Comment on {name}:");
    }
    format!("Comment on {name}, for the orchestrator to decide on:")
}

fn draw_editor_cursor(
    app: &App,
    frame: &mut Frame,
    area: Rect,
    cursor: (u16, usize),
    window: (usize, usize),
    comment_rows: u16,
) {
    if app.foreground_open() || area.width < 3 || area.height < 3 {
        return;
    }
    let min_x = area.x + 1;
    let max_x = area.right().saturating_sub(2);
    let min_y = area.y + 1;
    let max_y = area.bottom().saturating_sub(2);
    let x = (area.x + 1 + cursor.0).clamp(min_x, max_x);
    let y = (area.y
        + 1
        + comment_rows
        + 1
        + cursor.1.saturating_sub(window.0).min(window.1 - 1) as u16)
        .clamp(min_y, max_y);
    frame.set_cursor_position((x, y));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_rejection_and_comment_prompts_name_their_target_and_purpose() {
        let target = "unblock:retry_with_guidance:plan-7:task-9";
        assert!(
            editor_title(target, &Theme::new(true, false)).contains("plan plan-7 · task task-9")
        );
        assert_eq!(editor_prompt(target), "Hint for this worker (optional):");
        assert!(editor_title("reject:plan-7", &Theme::from_env()).contains("reject plan plan-7"));
        assert_eq!(
            editor_prompt("reject:plan-7"),
            "Reason for rejecting plan plan-7 (optional):"
        );
        assert_eq!(
            editor_prompt("plan:plan-7:line:12"),
            "Comment on Plan plan-7 line 12:"
        );
    }
}
