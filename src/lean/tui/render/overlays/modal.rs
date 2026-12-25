use super::super::super::*;

pub(super) fn draw_unblock(app: &mut App, frame: &mut Frame) {
    let enter_held = app.enter_held();
    if let Some(consent) = &app.recovery_consent {
        // A queued decision paints its head below the dock. The consent box
        // stops above those rows so the queue stays indicated while it is open.
        let area = frame.area();
        let reserved = if app.direction_area.is_empty() {
            0
        } else {
            area.bottom().saturating_sub(app.direction_area.y)
        };
        if area.height > reserved + 8 {
            consent.draw_within(
                frame,
                Rect::new(area.x, area.y, area.width, area.height - reserved),
            );
        } else {
            consent.draw(frame);
        }
    } else if let Some(modal) = &mut app.unblock {
        modal.enter_held = enter_held;
        modal.draw(frame);
    }
}

pub(super) fn draw_graph_filters(app: &mut App, frame: &mut Frame) {
    let providers = graph::providers(&app.view);
    if let Some(menu) = &mut app.graph_filters {
        menu.draw(frame, &providers, app.relations, &app.graph_scope);
    }
}
