use super::*;
use crate::lean::tui::tests::key_press;
use crossterm::event::KeyCode;
use ratatui::{Terminal, backend::TestBackend};
use serde_json::json;

fn tale(reading: &[u64]) -> Tale {
    Tale {
        reading: reading.to_vec(),
        urgent: false,
    }
}

#[test]
fn pages_turn_once_they_are_read_and_end_at_the_present() {
    let mut telling = Telling::default();
    let own = tale(&[10, 20]);
    let mut at = |card: &str, ticks: &[u64]| -> Vec<usize> {
        let ticks = ticks.iter();
        ticks.map(|tick| telling.page(card, &own, *tick)).collect()
    };
    assert_eq!(
        at("a", &[100, 109, 110, 129, 130, 9_000]),
        [0, 0, 1, 1, 2, 2]
    );
    assert_eq!(at("b", &[9_000, 9_009, 9_010, 9_030]), [0, 0, 1, 2]);
    // Whoever told everything talks about now, also after a visit elsewhere.
    assert_eq!(at("a", &[9_100]), [2]);
    // Whoever was left in the middle begins again.
    assert_eq!(at("c", &[9_200, 9_210]), [0, 1]);
    assert_eq!(at("a", &[9_211]), [2]);
    assert_eq!(at("c", &[9_300, 9_309]), [0, 0]);
}

#[test]
fn what_cannot_wait_is_told_instead_of_the_story_unless_the_user_reads_it() {
    let mut telling = Telling::default();
    let calm = tale(&[10, 20]);
    let urgent = Tale {
        urgent: true,
        ..calm.clone()
    };
    assert_eq!(telling.page("a", &urgent, 0), 2);
    assert_eq!(telling.page("a", &calm, 5), 0);
    telling.turn(0, 2, true);
    assert_eq!(telling.page("a", &urgent, 5_000), 1);
}

#[test]
fn the_user_turns_pages_and_begins_again_after_the_last() {
    let mut telling = Telling::default();
    let own = tale(&[10, 20]);
    let mut seen = vec![telling.page("a", &own, 0)];
    for forward in [true, true, true, false, true, true, false] {
        let page = *seen.last().unwrap();
        telling.turn(page, own.reading.len(), forward);
        // A page the user turned to stays.
        seen.push(telling.page("a", &own, 100_000));
    }
    assert_eq!(seen, [0, 1, 2, 0, 0, 1, 2, 1]);
}

#[test]
fn comma_and_dot_turn_the_pages_of_the_agent_in_focus_in_the_office_only() {
    let mut app = App::test_app();
    app.view.apply(
        &json!({"seq": 1, "kind": "plan_proposed", "plan_id": "p", "payload": {
        "scope": {"summary": "The lamps glow at night."},
        "tasks": [
            {"id": "wall", "title": "Wall", "goal": "g", "summary": "A wall stands.",
                "kind": "implementation", "change_kind": "code"},
            {"id": "t", "title": "Lamps", "goal": "g", "summary": "There are lamps.",
                "kind": "implementation", "change_kind": "code", "depends_on": ["wall"]}]}}),
    );
    app.view.plan = Some("p".into());
    app.view
        .apply(&json!({"seq": 2, "kind": "task", "plan_id": "p",
        "payload": {"id": "wall", "task": "wall", "status": "approved", "round": 1}}));
    app.navigation.background_focus = Focus::Graph;
    app.office_view = true;
    let screen = |app: &mut App, key: Option<char>| {
        if let Some(key) = key {
            app.key(key_press(KeyCode::Char(key)));
        }
        let mut terminal = Terminal::new(TestBackend::new(200, 50)).unwrap();
        for _ in 0..2 {
            let theme = Theme::new(true, false);
            let frame = terminal.draw(|frame| app.draw_with_theme(frame, &theme));
            frame.unwrap();
        }
        let cells = terminal.backend().buffer().content();
        cells.iter().map(|cell| cell.symbol()).collect::<String>()
    };
    screen(&mut app, None);
    app.select_node("worker:t".into());
    assert!(screen(&mut app, None).contains("There are lamps."));
    assert!(screen(&mut app, Some('.')).contains("A wall stands."));
    assert!(screen(&mut app, Some('.')).contains("3/3"));
    assert!(screen(&mut app, Some(',')).contains("A wall stands."));
    // The cards tell no story; the keys say where it is told, and turn nothing.
    app.office_view = false;
    screen(&mut app, Some(','));
    let notice = app.notice.take().unwrap();
    assert!(notice.contains("in the office"), "{notice}");
    app.office_view = true;
    assert!(screen(&mut app, None).contains("2/3"));
}

#[test]
fn without_a_plan_there_are_no_pages_to_turn() {
    let mut app = App::test_app();
    app.navigation.background_focus = Focus::Graph;
    app.office_view = true;
    let theme = Theme::new(true, false);
    let mut terminal = Terminal::new(TestBackend::new(200, 50)).unwrap();
    terminal
        .draw(|frame| app.draw_with_theme(frame, &theme))
        .unwrap();
    app.key(key_press(KeyCode::Char('.')));
    assert_eq!(
        app.notice.as_deref(),
        Some("There are no pages to turn here")
    );
}
