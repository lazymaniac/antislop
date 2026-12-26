use super::*;
use crate::lean::tui::tests::{key_press, send_mouse};
use crossterm::event::{KeyCode, MouseButton};
use ratatui::{Terminal, backend::TestBackend};
use serde_json::json;

const SIZE: (u16, u16) = (200, 40);

/// Six tasks that build on each other, all queued, with the orchestrator busy.
fn crew() -> App {
    let mut app = App::test_app();
    let tasks: Vec<_> = (0..6)
        .map(|index: usize| {
            let before = index.checked_sub(1).map(|before| format!("t{before}"));
            json!({"id": format!("t{index}"), "title": format!("Part {index}"), "goal": "g",
                "kind": "implementation", "change_kind": "code",
                "depends_on": Vec::from_iter(before)})
        })
        .collect();
    app.view.apply(
        &json!({"seq": 1, "kind": "plan_proposed", "plan_id": "p", "payload": {"tasks": tasks}}),
    );
    app.view.plan = Some("p".into());
    for task in &mut app.view.tasks {
        task.status = "queued".into();
    }
    run(&mut app, ORCHESTRATOR, true);
    app.navigation.background_focus = Focus::Graph;
    app
}

fn run(app: &mut App, role: &str, running: bool) {
    let agent = app.view.agents.entry(role.into()).or_default();
    (agent.running, agent.turns) = (running, 1);
}

/// The worker of the task `id` starts, or leaves it at `status`.
fn set(app: &mut App, id: &str, status: &str) {
    let task = app.view.tasks.iter_mut().find(|task| task.id == id);
    task.unwrap().status = status.into();
    run(app, &format!("worker:{id}"), status == "working");
}

/// The agent of the task `id` needs a decision.
fn ask(app: &mut App, id: &str, seq: u64) {
    app.view.apply(
        &json!({"seq": seq, "kind": "approval_requested", "plan_id": "p", "payload": {
            "request": format!("r{seq}"), "role": format!("worker:{id}"),
            "provider": "claude", "summary": "cargo test", "decider": "user",
            "options": [{"id": "yes", "label": "Yes", "decision": "allow"}]}}),
    );
}

/// Draws the app, long after the last key or move, and returns the screen.
fn later(app: &mut App) -> String {
    app.graph_follow.rests_until = None;
    draw(app)
}

fn draw(app: &mut App) -> String {
    let mut terminal = Terminal::new(TestBackend::new(SIZE.0, SIZE.1)).unwrap();
    let theme = Theme::new(true, false);
    // The first frame learns the viewport the layout then uses.
    for _ in 0..2 {
        let frame = terminal.draw(|frame| app.draw_with_theme(frame, &theme));
        frame.unwrap();
    }
    let cells = terminal.backend().buffer().content();
    let rows = cells.chunks(usize::from(SIZE.0));
    rows.map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>() + "\n")
        .collect()
}

fn press(app: &mut App, code: KeyCode) {
    app.key(key_press(code));
}

#[test]
fn the_graph_goes_to_the_first_at_work_and_on_when_that_one_is_through() {
    let mut app = crew();
    for id in ["t3", "t4"] {
        set(&mut app, id, "working");
    }
    for office in [false, true] {
        app.office_view = office;
        app.graph_follow = Follow::default();
        app.selected = ORCHESTRATOR.into();
        later(&mut app);
        assert_eq!(app.selected, "worker:t3", "office: {office}");
        // In the middle of the view, as far as the graph reaches.
        let graph = app.graph_for_key();
        let (_, height) = app.graph_viewport.unwrap();
        let node = graph.node("worker:t3").unwrap();
        let middle = node.mid_y() - app.offset.1;
        let from_middle = middle.abs_diff(height / 2);
        let at_an_end = [0, graph.height - height].contains(&app.offset.1);
        assert!(from_middle <= 1 || at_an_end, "{middle} of {height}");
    }
    // It stays while the work goes on, whoever else starts.
    set(&mut app, "t1", "working");
    later(&mut app);
    assert_eq!(app.selected, "worker:t3");
    set(&mut app, "t3", "approved");
    later(&mut app);
    assert_eq!(app.selected, "worker:t1");
    // Nobody but the orchestrator works; then nobody at all.
    for id in ["t1", "t4"] {
        set(&mut app, id, "approved");
    }
    later(&mut app);
    assert_eq!(app.selected, ORCHESTRATOR);
    run(&mut app, ORCHESTRATOR, false);
    set(&mut app, "t2", "needs_user");
    later(&mut app);
    assert_eq!(app.selected, "worker:t2");
}

#[test]
fn a_new_question_takes_the_focus_once() {
    let mut app = crew();
    set(&mut app, "t1", "working");
    set(&mut app, "t4", "working");
    later(&mut app);
    assert_eq!(app.selected, "worker:t1");
    ask(&mut app, "t4", 20);
    later(&mut app);
    assert_eq!(app.selected, "worker:t4");
    // Whoever goes on from there is not brought back by the same question.
    press(&mut app, KeyCode::Char('a'));
    assert_eq!(app.selected, "worker:t1");
    later(&mut app);
    assert_eq!(app.selected, "worker:t1");
    ask(&mut app, "t4", 21);
    later(&mut app);
    assert_eq!(app.selected, "worker:t4");
}

#[test]
fn the_user_decides_what_to_look_at_until_a_brings_the_graph_back() {
    type Choice = (&'static str, fn(&mut App));
    let choices: [Choice; 4] = [
        ("arrow", |app| press(app, KeyCode::Down)),
        ("page", |app| press(app, KeyCode::PageUp)),
        ("stage", |app| press(app, KeyCode::Tab)),
        ("card", |app| app.select_node("worker:t0".into())),
    ];
    for (case, choose) in choices {
        let mut app = crew();
        set(&mut app, "t2", "working");
        set(&mut app, "t4", "working");
        later(&mut app);
        assert!(app.follows_work(), "{case}");
        choose(&mut app);
        assert!(!app.follows_work(), "{case}");
        draw(&mut app);
        let (chosen, offset) = (app.selected.clone(), app.offset);
        set(&mut app, "t2", "approved");
        let shown = later(&mut app);
        assert!(shown.contains("a follow agents"), "{case}: {shown}");
        assert_eq!((&app.selected, app.offset), (&chosen, offset), "{case}");
        press(&mut app, KeyCode::Char('a'));
        assert_eq!(app.selected, "worker:t4", "{case}");
        assert!(later(&mut app).contains("a next agent"), "{case}");
        set(&mut app, "t4", "approved");
        set(&mut app, "t5", "working");
        later(&mut app);
        assert_eq!(app.selected, "worker:t5", "{case}");
    }
}

#[test]
fn a_goes_round_everybody_who_matters_the_most_urgent_first() {
    let mut app = crew();
    later(&mut app);
    run(&mut app, ORCHESTRATOR, false);
    press(&mut app, KeyCode::Char('a'));
    assert!(app.notice.take().unwrap().contains("Nobody works"));
    run(&mut app, ORCHESTRATOR, true);
    for (id, status) in [
        ("t0", "approved"),
        ("t1", "working"),
        ("t2", "failed"),
        ("t3", "working"),
    ] {
        set(&mut app, id, status);
    }
    ask(&mut app, "t3", 20);
    app.select_node("worker:t5".into());
    let round: Vec<_> = (0..5)
        .map(|_| {
            press(&mut app, KeyCode::Char('a'));
            app.selected.clone()
        })
        .collect();
    let expected = [
        "worker:t3",
        "worker:t2",
        "worker:t1",
        ORCHESTRATOR,
        "worker:t3",
    ];
    assert_eq!(round, expected);
}

#[test]
fn nothing_moves_while_the_user_is_at_it() {
    let mut app = crew();
    set(&mut app, "t1", "working");
    later(&mut app);
    set(&mut app, "t1", "approved");
    set(&mut app, "t3", "working");
    // A key a moment ago, though it selected nothing.
    press(&mut app, KeyCode::Char('b'));
    draw(&mut app);
    assert_eq!(app.selected, "worker:t1");
    // A menu is open on the card, or the card itself.
    app.open_agent_menu();
    later(&mut app);
    assert_eq!(app.selected, "worker:t1");
    app.agent_menu = None;
    app.graph_expanded = Some("worker:t1".into());
    later(&mut app);
    assert_eq!(app.selected, "worker:t1");
    app.graph_expanded = None;
    later(&mut app);
    assert_eq!(app.selected, "worker:t3");
}

#[test]
fn a_card_that_goes_away_does_not_end_the_following() {
    let mut app = crew();
    set(&mut app, "t3", "working");
    later(&mut app);
    assert_eq!(app.selected, "worker:t3");
    app.set_graph_filter(Some("Part 5".into()));
    assert_eq!(app.selected, "worker:t5");
    // Hidden behind the back of the filter, too.
    app.graph_scope.query = Some("Part 1".into());
    app.graph_follow.rest();
    draw(&mut app);
    assert_eq!(app.selected, "worker:t1");
    app.set_graph_filter(None);
    later(&mut app);
    assert_eq!(app.selected, "worker:t3");
}

#[test]
fn every_session_remembers_whether_it_follows() {
    let mut app = crew();
    app.graph_follow.stop();
    let state = contracts::ConversationState::capture(&app);
    app.graph_follow = Follow::default();
    state.restore(&mut app);
    assert!(!app.follows_work());
}

#[test]
fn the_row_above_the_office_counts_who_matters_and_a_click_goes_there() {
    let mut app = crew();
    app.office_view = true;
    for (id, status) in [
        ("t0", "approved"),
        ("t1", "working"),
        ("t2", "failed"),
        ("t3", "working"),
    ] {
        set(&mut app, id, status);
    }
    ask(&mut app, "t3", 20);
    let shown = later(&mut app);
    let row = shown
        .lines()
        .find(|row| row.contains("1 needs you"))
        .unwrap();
    for part in ["1 failed", "1 working", "1 of 6 done"] {
        assert!(row.contains(part), "{part}: {row}");
    }
    // Who asks is counted there and in the dock, and nowhere else.
    assert!(!shown.contains("decision(s) waiting"), "{shown}");
    assert_eq!(app.selected, "worker:t3");
    // Every one of them is in sight or named beside a marker.
    let hint = shown
        .lines()
        .any(|row| row.contains("↓ ") || row.contains("↑ "));
    assert!(hint, "{shown}");
    let click = |app: &mut App, kind: Attention| {
        let wanted = Command::FocusNext(Some(kind));
        let mut actions = app.brand_actions.iter();
        let (area, _) = actions.find(|(_, command)| *command == wanted).unwrap();
        let at = (area.x, area.y);
        send_mouse(app, event::MouseEventKind::Down(MouseButton::Left), at);
    };
    click(&mut app, Attention::Failed);
    assert_eq!(
        (app.selected.as_str(), app.follows_work()),
        ("worker:t2", true)
    );
    click(&mut app, Attention::Done);
    assert_eq!(
        (app.selected.as_str(), app.follows_work()),
        ("worker:t0", false)
    );
}

/// The row on screen of the card of the task `id`.
fn on_screen(app: &App, id: &str) -> i32 {
    let graph = app.graph_for_key();
    let node = graph.node(&format!("worker:{id}")).unwrap();
    i32::from(node.y) - i32::from(app.offset.1)
}

#[test]
fn rooms_that_open_and_close_do_not_move_what_the_user_looks_at() {
    let mut app = crew();
    app.office_view = true;
    for id in ["t0", "t1", "t2", "t3"] {
        set(&mut app, id, "working");
    }
    later(&mut app);
    app.select_node("worker:t3".into());
    draw(&mut app);
    let before = on_screen(&app, "t3");
    // Three floors above are done: their rooms close.
    for id in ["t0", "t1", "t2"] {
        set(&mut app, id, "approved");
    }
    app.view.layout_revision += 1;
    draw(&mut app);
    assert_eq!(app.selected, "worker:t3");
    assert_eq!(on_screen(&app, "t3"), before);
    // Whoever is chosen next has an open room, all of it in view.
    for id in ["t4", "t2", "t1", "t5"] {
        app.select_node(format!("worker:{id}"));
        draw(&mut app);
        let graph = app.graph_for_key();
        let node = graph.node(&format!("worker:{id}")).unwrap();
        assert!(node.height > 4, "{id} is closed");
        let (top, height) = (on_screen(&app, id), app.graph_viewport.unwrap().1);
        let bottom = top + i32::from(node.height);
        assert!(top >= 0 && bottom <= i32::from(height), "{id}: {top}");
    }
}
