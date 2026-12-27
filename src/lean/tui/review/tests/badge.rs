//! The project's attention badge on the screen's header.

use super::*;
use crate::lean::tui::input_owner::{InputKind, InputOwner};
use crate::lean::tui::palette::Command;
use crate::lean::tui::tests::send_mouse;
use crossterm::event::{MouseButton, MouseEventKind};
use ratatui::layout::Rect;

/// Delivers one stopped item of another session.
fn something_waits(app: &mut App) {
    let project = Path::new("/project/alpha");
    let scope = app.attention.register(Path::new("/dev/null"), project);
    let item = json!({
        "conversation": "other", "project": "/owner/shop", "label": "Checkout",
        "kind": "session_stop", "role": "planner", "identity": "session:planner:a",
        "arrival_seq": 1, "created_ms": 1, "title": "planner", "status": "failed"
    });
    app.apply_update(Update::Attention {
        daemon: scope.daemon.clone(),
        generation: 1,
        serial: 1,
        reply: Ok(json!({"items": [item], "watermark": 1, "complete": true})),
    });
}

fn badge(app: &App) -> Option<Rect> {
    let badges = app.brand_actions.iter();
    let mut found = badges.filter(|(_, command)| *command == Command::Attention);
    found.next().map(|(area, _)| *area)
}

#[test]
fn something_waiting_shows_and_opens_at_every_size() {
    for size in [(12, 5), (40, 24), (80, 24), (99, 30), (120, 40)] {
        let mut app = opened();
        something_waits(&mut app);
        let header = rendering::lines(&mut app, size).remove(0);
        assert!(header.contains("F9 Att"), "{size:?}: {header}");
        let area = badge(&app).unwrap();
        let click = MouseEventKind::Down(MouseButton::Left);
        send_mouse(&mut app, click, (area.x, area.y));
        let owner = app.input_owner(InputKind::Key);
        assert_eq!(owner, InputOwner::Attention, "{size:?}");
        assert!(app.review_visible(), "{size:?}");
    }
}

#[test]
fn a_wide_header_keeps_its_words_beside_the_badge() {
    let mut app = opened();
    something_waits(&mut app);
    let header = rendering::lines(&mut app, (80, 24)).remove(0);
    for part in ["Code review / scope", "marked 0", "F9 Attn:1"] {
        assert!(header.contains(part), "{part:?}: {header}");
    }
}

#[test]
fn a_badge_with_nothing_to_report_leaves_a_narrow_header_alone() {
    let mut app = opened();
    let header = rendering::lines(&mut app, (80, 24)).remove(0);
    assert!(header.contains("F9 Attn:0"), "{header}");
    for size in [(12, 5), (40, 24)] {
        let header = rendering::lines(&mut app, size).remove(0);
        assert!(
            header.contains("marked 0") && badge(&app).is_none(),
            "{header}"
        );
    }
}
