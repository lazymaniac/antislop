use super::super::{PanelFocus, dim, truncate};
use ratatui::text::Line;

/// Prioritizes action hints and notices by available footer width.
pub fn main_footer_hint(
    focus: PanelFocus,
    plan_proposed: bool,
    plan_resumable: bool,
    notice: Option<&str>,
    width: usize,
) -> String {
    if let Some(notice) = notice {
        return truncate(notice, width);
    }
    let plan = plan_hint(plan_proposed, plan_resumable);
    match focus {
        PanelFocus::Chat => chat_footer(plan, width),
        PanelFocus::Graph => graph_footer(plan, width),
    }
}

fn plan_hint(proposed: bool, resumable: bool) -> &'static str {
    if proposed {
        "Plan review · "
    } else if resumable {
        "R resume plan · "
    } else {
        ""
    }
}

fn chat_footer(plan: &str, width: usize) -> String {
    if width >= 115 {
        format!(
            "i type · ↑/↓ PgUp/PgDn scroll · {plan}: actions · ? help · Tab graph · Ctrl+C/q quit"
        )
    } else if width >= 75 {
        format!("i type · : actions · {plan}? help · Tab graph · q")
    } else if width >= 50 {
        format!("i type · : actions · {plan}Tab")
    } else {
        "i type · :".into()
    }
}

fn graph_footer(plan: &str, width: usize) -> String {
    // Named keys are the ones this surface answers: `v` opens the selected
    // stage's changes, `c` comments, `/` finds.
    if width >= 115 {
        format!(
            "arrows select · Enter details · i type · : actions · / find · v diff · c comment · {plan}? help · q quit"
        )
    } else if width >= 75 {
        "arrows · Enter details · i type · : actions · / find · v diff · ? help · q".into()
    } else if width >= 50 {
        "Enter details · i type · : actions · q".into()
    } else {
        "i type · : · q".into()
    }
}

/// Empty state displayed when transcript contains no messages.
pub fn transcript_empty_state(width: usize) -> Vec<Line<'static>> {
    vec![
        Line::styled("No messages in this conversation.", dim()),
        Line::styled(
            truncate(
                "Type a message to the orchestrator below or press : to open the command palette.",
                width,
            ),
            dim(),
        ),
    ]
}
