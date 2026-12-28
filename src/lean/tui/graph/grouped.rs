//! Flat work cards. The existing layout and viewport-bounded canvas own geometry.
use super::*;
use crate::lean::tui::work_units::WorkUnit;

pub(super) fn draw(
    view: &View,
    canvas: &mut Canvas,
    node: &Node,
    unit: &WorkUnit,
    selected: bool,
    theme: &Theme,
) {
    let fill = if selected {
        theme.selected()
    } else {
        theme.card()
    };
    // Clip before painting: even an enormous graph only touches viewport cells.
    let left = node.x.max(canvas.origin_x);
    let right = node
        .right()
        .min(canvas.origin_x.saturating_add(canvas.width));
    let top = node.y.max(canvas.origin_y);
    let bottom = node
        .y
        .saturating_add(node.height)
        .min(canvas.origin_y.saturating_add(canvas.height));
    if left >= right || top >= bottom {
        return;
    }
    for y in top..bottom {
        for x in left..right {
            canvas.put(x, y, ' ', fill);
        }
    }
    let health = unit.health(view);
    let stage = unit.active_stage(view);
    let text_x = node.x + 2;
    let width = usize::from(node.width.saturating_sub(4));
    let kind = unit
        .task
        .as_deref()
        .and_then(|id| view.tasks.iter().find(|task| task.id == id))
        .map(|task| task.kind.as_str());
    let label = if health == Health::Working {
        kind.filter(|kind| !kind.is_empty()).unwrap_or("working")
    } else {
        health.name()
    };
    let glyph = if health == Health::Waiting && view.queued_position(&stage.id.0).is_some() {
        health::stage_glyph(view, &stage.id.0, theme)
    } else {
        theme.status_glyph(health.name()).into()
    };
    let state = format!("{glyph} {label}");
    let elapsed = super::super::flow_editor::format_clock_mm_ss(unit.elapsed_ms(view));
    let state_width = width.saturating_sub(elapsed.width() + 1);
    canvas.text(
        text_x,
        node.y + 1,
        &theme.fit(&state, state_width),
        fill.patch(theme.status(health.name())),
    );
    if elapsed.width() < width {
        canvas.text(
            node.right().saturating_sub(elapsed.width() as u16 + 2),
            node.y + 1,
            &elapsed,
            fill.patch(theme.dim()),
        );
    }
    if node.height > 3 {
        canvas.text(
            text_x,
            node.y + if node.height > 4 { 3 } else { 2 },
            &theme.fit(&clean(&unit.title), width),
            fill.patch(theme.text()),
        );
    }
    if node.collapsed || node.height <= 4 {
        return;
    }
    let failure = failure(view, unit);
    let deferred = unit
        .task
        .as_deref()
        .and_then(|id| view.task_meta.get(id))
        .is_some_and(|meta| meta.deferred);
    let activity = if deferred && failure.is_none() {
        theme.chrome("⏸ HELD")
    } else {
        activity(view, unit, &stage.id.0, health)
    };
    let activity_style = if deferred && failure.is_none() {
        theme.warning()
    } else {
        theme.dim()
    };
    canvas.text(
        text_x,
        node.y + 4,
        &theme.fit(&activity, width),
        fill.patch(activity_style),
    );
    let mut x = node.x + 2;
    for stage in &unit.stages {
        let health = health::health(view, &stage.id.0);
        let label = format!(
            "{} {}  ",
            if health == Health::Working {
                if theme.ascii {
                    ">".into()
                } else {
                    "›".into()
                }
            } else {
                health::stage_glyph(view, &stage.id.0, theme)
            },
            stage.label.to_lowercase()
        );
        let remaining = node.right().saturating_sub(x + 2);
        if remaining == 0 {
            break;
        }
        let shown = theme.fit(&label, usize::from(remaining));
        let style = if matches!(health, Health::Done | Health::Working) {
            theme.accent()
        } else {
            theme.dim()
        };
        canvas.text(x, node.y + 6, &shown, fill.patch(style));
        x += shown.width() as u16;
    }
    let decisions = unit.decisions(view);
    if decisions > 0 {
        canvas.text(
            text_x,
            node.y + 5,
            &theme.fit(
                &theme.chrome(&format!("{decisions} pending decision(s) · answer below")),
                width,
            ),
            fill.patch(theme.decision()),
        );
    }
}

fn failure<'a>(view: &'a View, unit: &WorkUnit) -> Option<&'a str> {
    unit.stages
        .iter()
        .filter_map(|stage| stage.id.0.split_once(':').map(|(_, id)| id))
        .filter_map(|id| view.tasks.iter().find(|task| task.id == id))
        .find_map(|task| task.reason.as_deref())
}

fn task_activity<'a>(view: &'a View, unit: &WorkUnit) -> Option<&'a str> {
    let id = unit.task.as_deref()?;
    let task = view.tasks.iter().find(|task| task.id == id)?;
    Some(task.activity.as_str()).filter(|text| !text.is_empty())
}

/// What the unit reports: why it failed, else what its active stage does.
pub(super) fn activity(view: &View, unit: &WorkUnit, stage: &str, health: Health) -> String {
    if let Some(failure) = failure(view, unit) {
        return clean(failure);
    }
    if let Some(activity) = unit.review_activity(view) {
        return activity;
    }
    view.agents
        .get(stage)
        .map(|agent| agent.activity.as_str())
        .filter(|text| !text.is_empty())
        .or_else(|| {
            (unit.card == ORCHESTRATOR)
                .then_some(view.activity.as_deref())
                .flatten()
        })
        .or_else(|| task_activity(view, unit))
        .map(clean)
        .unwrap_or_else(|| {
            if health == Health::Problem {
                "cause not reported".into()
            } else {
                "Waiting for work".into()
            }
        })
}
