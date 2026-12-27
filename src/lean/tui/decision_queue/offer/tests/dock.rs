//! What the dock paints of the offer and what a click on it does.

use super::*;
use crate::lean::tui::Theme;
use crate::lean::tui::input_owner::{InputKind, InputOwner};
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::{Terminal, backend::TestBackend};

fn frame(app: &mut App, width: u16, height: u16, theme: &Theme) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
    let frame = terminal.draw(|frame| app.draw_with_theme(frame, theme));
    let buffer = frame.unwrap().buffer;
    let rows = buffer.content.chunks(usize::from(width));
    rows.map(|row| row.iter().map(|cell| cell.symbol()).collect())
        .collect()
}

fn click(app: &mut App, needle: &str) {
    let rows = frame(app, 80, 24, &Theme::new(true, false));
    let row = rows.iter().position(|row| row.contains(needle)).unwrap();
    let column = rows[row].find(needle).unwrap();
    app.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: column as u16,
        row: row as u16,
        modifiers: KeyModifiers::NONE,
    });
}

#[test]
fn a_proposed_plan_keeps_its_prompt_below_the_offer() {
    let (mut app, _updates) = offer_app();
    let task = json!({"id": "t1", "title": "Fix", "goal": "Fix it",
        "change_kind": "code"});
    let proposed = event(3, "plan_proposed", json!({"tasks": [task]}));
    apply_page(&mut app, vec![proposed]);
    app.plan_view = None;
    let screen = frame_text(&mut app);
    assert!(app.view.plan_proposed(), "the fixture proposed no plan");
    assert!(screen.contains("Review plan"), "{screen}");
    assert!(screen.contains("Review plan · p"), "{screen}");
    assert!(screen.contains("2. No"), "{screen}");
    press(&mut app, KeyCode::Tab);
    let screen = frame_text(&mut app);
    assert!(screen.contains("Review plan"), "{screen}");
    assert!(!screen.contains("Review plan · p"), "{screen}");
}

#[test]
fn a_first_click_focuses_and_a_second_one_answers() {
    let (mut app, updates) = offer_app();
    click(&mut app, "2. No");
    assert!(app.offer_holds_keys());
    assert_eq!(app.raised_offer_option(), 1);
    assert_no_dispatch(&updates);
    click(&mut app, "2. No");
    assert!(matches!(
        dispatched(&updates),
        Update::OfferAnswer { accept: false, .. }
    ));
}

#[test]
fn a_click_on_the_question_focuses_and_answers_nothing() {
    let (mut app, updates) = offer_app();
    click(&mut app, "Review the whole project?");
    click(&mut app, "Review the whole project?");
    assert!(app.offer_holds_keys());
    assert_no_dispatch(&updates);
}

#[test]
fn the_dock_reads_as_accepted() {
    let (mut app, _updates) = offer_app();
    let rows = frame(&mut app, 80, 24, &Theme::new(true, false));
    let start = rows.iter().position(|row| row.contains("Review the"));
    let start = start.expect("the offer is shown");
    let block: Vec<_> = rows[start..start + 4]
        .iter()
        .map(|row| row.trim())
        .collect();
    assert_eq!(
        block,
        [
            "Review the whole project? 531 files, 153,000 lines. A full run",
            "can take long. Nothing starts before you confirm the scope.",
            "> 1. Show the scope and checks first",
            "2. No, do not offer this again",
        ]
    );
    assert!(rows.iter().any(|row| row.contains("tab offer")));
    assert!(!rows.join("\n").contains("orchestrator question"));
}

#[test]
fn both_choices_are_reachable_in_every_terminal_and_glyph_set() {
    let sizes = [(12, 5, "Scope", "No"), (80, 24, "1. Show", "2. No")];
    let large = [(120, 40, "1. Show the scope", "2. No, do not")];
    for (width, height, first, second) in sizes.into_iter().chain(large) {
        for theme in [Theme::new(false, false), Theme::new(true, true)] {
            let (mut app, _updates) = offer_app();
            let rows = frame(&mut app, width, height, &theme).join("\n");
            assert!(rows.contains("Review"), "{width}x{height}: {rows}");
            assert!(rows.contains(&format!("> {first}")), "{rows}");
            assert!(rows.contains(second), "{width}x{height}: {rows}");
            press(&mut app, KeyCode::Tab);
            press(&mut app, KeyCode::Down);
            let rows = frame(&mut app, width, height, &theme).join("\n");
            assert!(rows.contains(&format!("> {second}")), "{rows}");
        }
    }
}

#[test]
fn a_surface_over_the_dock_does_not_mention_the_offer() {
    let (mut app, _updates) = offer_app();
    app.open_code_review();
    let screen = frame_text(&mut app);
    assert!(!screen.contains("Show the scope"), "{screen}");
}

#[test]
fn a_click_closes_the_workbench_message_field_and_keeps_its_text() {
    let (mut app, updates) = offer_app();
    app.open_live_steer();
    type_text(&mut app, "later");
    click(&mut app, "Review the whole project?");
    assert_eq!(app.input_owner(InputKind::Key), InputOwner::Decision);
    press(&mut app, KeyCode::Down);
    assert_eq!(app.raised_offer_option(), 1);
    assert_no_dispatch(&updates);
    app.open_live_steer();
    let details = app.details.as_ref().unwrap();
    let drafts = details.drafts.borrow();
    assert_eq!(drafts[&details.composer_key()].input.text, "later");
}
