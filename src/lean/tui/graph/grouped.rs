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
    tick: u64,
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
    // The office look puts a pixel-art worker left of the text; the stage
    // list moves to the card's last row so it keeps its full width.
    let office = match (theme.office_cards(), fill.bg) {
        (true, Some(background))
            if !node.collapsed
                && node.width >= avatar::MIN_CARD_WIDTH
                && node.height >= avatar::MIN_CARD_HEIGHT =>
        {
            Some(background)
        }
        _ => None,
    };
    let full_width = usize::from(node.width.saturating_sub(4));
    let (text_x, width) = if office.is_some() {
        (
            node.x + 2 + avatar::SPRITE_COLUMNS,
            full_width.saturating_sub(usize::from(avatar::SPRITE_COLUMNS)),
        )
    } else {
        (node.x + 2, full_width)
    };
    let persona = office.map(|background| {
        let round = unit
            .task
            .as_deref()
            .and_then(|id| view.tasks.iter().find(|task| task.id == id))
            .map_or(1, |task| task.round);
        let notes = unit
            .stages
            .iter()
            .flat_map(|stage| view.comments_on(&stage.id.0))
            .filter(|comment| comment.status == "open")
            .count();
        let persona = avatar::persona(view, &stage.id.0, health, round, notes);
        avatar::paint(
            canvas,
            (node.x + 2, node.y + 1),
            usize::from(node.height.saturating_sub(2)),
            &persona,
            tick,
            background,
        );
        persona
    });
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
    let glyph = if health == Health::Waiting && view.execution_queue.contains_key(&stage.id.0) {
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
    let failure = unit
        .stages
        .iter()
        .filter_map(|stage| stage.id.0.split_once(':').map(|(_, id)| id))
        .filter_map(|id| view.tasks.iter().find(|task| task.id == id))
        .find_map(|task| task.reason.as_deref());
    let deferred = unit
        .task
        .as_deref()
        .and_then(|id| view.task_meta.get(id))
        .is_some_and(|meta| meta.deferred);
    let activity = if let Some(failure) = failure {
        clean(failure)
    } else if deferred {
        theme.chrome("⏸ HELD")
    } else {
        view.agents
            .get(&stage.id.0)
            .map(|agent| agent.activity.as_str())
            .filter(|text| !text.is_empty())
            .or_else(|| {
                (unit.card == ORCHESTRATOR)
                    .then_some(view.activity.as_deref())
                    .flatten()
            })
            .or_else(|| {
                unit.task
                    .as_deref()
                    .and_then(|id| view.tasks.iter().find(|task| task.id == id))
                    .map(|task| task.activity.as_str())
                    .filter(|text| !text.is_empty())
            })
            .map(clean)
            .unwrap_or_else(|| {
                if health == Health::Problem {
                    "cause not reported".into()
                } else {
                    "Waiting for work".into()
                }
            })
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
    let stage_row = if office.is_some() { 7 } else { 6 };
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
        canvas.text(x, node.y + stage_row, &shown, fill.patch(style));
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
    // The one-liner fills the rows the decision notice leaves free: two when
    // there is nothing to decide, else the last one.
    if let Some(persona) = persona
        && width >= 8
    {
        let quote = format!("\"{}\"", avatar::quip(&persona, tick));
        let (first, rows) = if decisions == 0 { (5, 2) } else { (6, 1) };
        for (index, line) in wrap(&quote, width).iter().take(rows).enumerate() {
            canvas.text(
                text_x,
                node.y + first + index as u16,
                &theme.fit(line, width),
                fill.patch(theme.dim().add_modifier(Modifier::ITALIC)),
            );
        }
    }
}
