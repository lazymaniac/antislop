use super::super::super::input_owner::InputOwner;
use super::super::super::*;

pub(super) fn draw_unblock(app: &mut App, frame: &mut Frame, theme: &Theme) {
    let enter_held = app.enter_held();
    let held = app.is_held(InputOwner::Recovery);
    let consent_held = app.is_held(InputOwner::Consent);
    if let Some(consent) = &app.recovery_consent {
        // A queued decision paints its head below the dock. The consent box
        // stops above those rows so the queue stays indicated while it is open.
        let area = frame.area();
        let reserved = if app.direction_area.is_empty() {
            0
        } else {
            area.bottom().saturating_sub(app.direction_area.y)
        };
        let height = if area.height > reserved + 8 {
            area.height - reserved
        } else {
            area.height
        };
        let above = Rect::new(area.x, area.y, area.width, height);
        consent.draw_within(frame, above, consent_held, theme);
    } else if let Some(modal) = &mut app.unblock {
        modal.enter_held = enter_held;
        modal.held = held;
        modal.draw(frame, theme);
    }
}

pub(super) fn draw_graph_filters(app: &mut App, frame: &mut Frame, theme: &Theme) {
    let providers = graph::providers(&app.view);
    let held = app.is_held(InputOwner::Filters);
    if let Some(menu) = &mut app.graph_filters {
        menu.held = held;
        let shown = (app.relations, &app.graph_scope);
        menu.draw(frame, &providers, shown, theme);
    }
}
