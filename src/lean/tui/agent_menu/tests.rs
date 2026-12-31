use super::*;
use crate::lean::tui::decision_queue::{QueueId, Submit};
use crate::lean::tui::tests::{drawn_app, key_press, painted_at, send_mouse};
use crate::lean::tui::{Focus, NavigationFocus};
use ratatui::{Terminal, backend::TestBackend};
use serde_json::json;

const LEFT: MouseEventKind = MouseEventKind::Down(MouseButton::Left);
const RIGHT: MouseEventKind = MouseEventKind::Down(MouseButton::Right);

/// A worker in round 2 of `parser` and `docs`, which waits for it.
fn app() -> App {
    let mut app = App::test_app();
    let task = |id: &str, title: &str, deps: &[&str]| {
        json!({"id": id, "title": title, "goal": title, "kind": "implementation",
            "depends_on": deps, "change_kind": "code", "acceptance_criteria": [
                {"id": "C1", "text": "It reads every file"},
                {"id": "C2", "text": "It names the bad line"}]})
    };
    app.view = View::default();
    let event = |view: &mut View, kind: &str, payload| {
        view.apply(&json!({"seq": 1, "kind": kind, "plan_id": "p", "payload": payload}));
    };
    let tasks = [
        task("parser", "Write the parser", &[]),
        task("docs", "Describe the parser", &["parser"]),
    ];
    event(&mut app.view, "plan_proposed", json!({"tasks": tasks}));
    app.view.plan = Some("p".into());
    let worker = json!({"role": "worker:parser", "provider": "claude"});
    event(&mut app.view, "turn_started", worker);
    for (round, checks) in [(1, vec![("C1", "ok"), ("C2", "issue")]), (2, vec![])] {
        let task = json!({"id": "parser", "task": "uuid", "status": "working", "round": round});
        event(&mut app.view, "task", task);
        for (check, status) in checks {
            let check = json!({"id": "parser", "task": "uuid", "check": check, "status": status});
            event(&mut app.view, "check", check);
        }
    }
    app.scene_clock = None;
    app.set_focus(Focus::Graph);
    app.selected = "worker:parser".into();
    app
}

fn ask(app: &mut App) {
    app.view.apply(
        &json!({"seq": 90, "kind": "approval_requested", "plan_id": "p", "payload": {
            "request": "r", "role": "worker:parser", "provider": "claude",
            "summary": "cargo test", "decider": "user", "options": [
                {"id": "yes", "label": "Yes, run it", "decision": "allow"},
                {"id": "no", "label": "No", "decision": "deny"}]}}),
    );
}

fn labels(app: &App) -> Vec<(&'static str, Vec<String>)> {
    let groups = app.agent_menu_groups();
    let labels = |group: &Group| {
        group
            .entries
            .iter()
            .map(|entry| entry.label.clone())
            .collect()
    };
    groups
        .iter()
        .map(|group| (group.title, labels(group)))
        .collect()
}

fn titles(app: &App) -> Vec<&'static str> {
    labels(app).into_iter().map(|(title, _)| title).collect()
}

fn shown(terminal: &Terminal<TestBackend>) -> String {
    let buffer = terminal.backend().buffer();
    let width = usize::from(buffer.area.width);
    let symbols: Vec<&str> = buffer.content().iter().map(|cell| cell.symbol()).collect();
    symbols
        .chunks(width)
        .map(|row| row.concat() + "\n")
        .collect()
}

#[test]
fn the_menu_offers_what_can_be_done_with_the_card() {
    let mut app = app();
    // The side panel lists the checks, too.
    app.graph_inspector_visible = false;
    app.key(key_press(KeyCode::Char('m')));
    assert_eq!(titles(&app), ["AGENT", "GRAPH"]);
    let terminal = drawn_app(&mut app, 160, 44);
    let text = shown(&terminal);
    for expected in [
        "Write the parser",
        "claude",
        "round 2",
        "Terminal",
        "Changes",
        "Hold",
        "Retire task",
        "C2 It names the bad line",
        "C1 It reads every file",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    // What did not hold comes first.
    assert!(
        text.find("C2 It names") < text.find("C1 It reads"),
        "{text}"
    );
    // A stopped task can be restarted, and that is the first thing to do.
    app.view.tasks[0].status = "failed".into();
    assert_eq!(titles(&app), ["FIX", "AGENT", "GRAPH"]);
    ask(&mut app);
    let decide = labels(&app).remove(0);
    assert_eq!(decide, ("DECIDE", vec!["Yes, run it".into(), "No".into()]));
    // The orchestrator has no task to change.
    app.agent_menu = None;
    app.selected = "orchestrator".into();
    app.key(key_press(KeyCode::Char('m')));
    assert_eq!(titles(&app), ["AGENT"]);
}

/// What the open window changes.
fn asked(app: &mut App) -> String {
    app.editor.take().expect("a window").target
}

#[test]
fn an_entry_does_what_its_key_does_on_the_graph() {
    let mut app = app();
    // With the arrows and Enter, or with the letter.
    let graph = labels(&app);
    assert!(graph.is_empty(), "no menu is open");
    app.key(key_press(KeyCode::Char('m')));
    app.key(key_press(KeyCode::Right));
    app.key(key_press(KeyCode::Enter));
    assert!(app.agent_menu.is_none());
    assert_eq!(asked(&mut app), "change:edit:p:parser");
    for (letter, change) in [('A', "add"), ('S', "split"), ('D', "retire")] {
        app.key(key_press(KeyCode::Char('m')));
        app.key(key_press(KeyCode::Char(letter)));
        assert!(app.agent_menu.is_none(), "{letter}");
        assert_eq!(asked(&mut app), format!("change:{change}:p:parser"));
    }
    app.key(key_press(KeyCode::Char('m')));
    app.key(key_press(KeyCode::Char('c')));
    assert!(app.editor.take().is_some(), "Comment");
    app.set_focus(Focus::Graph);
    app.key(key_press(KeyCode::Char('m')));
    app.key(key_press(KeyCode::Char('l')));
    assert_eq!(app.graph_link_source.take().as_deref(), Some("parser"));
    // A letter without an entry leaves the menu open, the graph untouched.
    app.key(key_press(KeyCode::Char('m')));
    app.key(key_press(KeyCode::Char('g')));
    app.key(key_press(KeyCode::Char('u')));
    assert!(app.agent_menu.is_some() && app.unblock.is_none());
    assert_eq!(
        app.graph_grouping,
        crate::lean::tui::GroupingMode::Dependency
    );
    for close in [KeyCode::Esc, KeyCode::Char('m'), KeyCode::Char('q')] {
        app.key(key_press(close));
        assert!(app.agent_menu.is_none(), "{close:?}");
        app.key(key_press(KeyCode::Char('m')));
    }
}

#[test]
fn the_menu_answers_the_dialog_of_its_agent() {
    let mut app = app();
    ask(&mut app);
    app.key(key_press(KeyCode::Char('m')));
    app.key(key_press(KeyCode::Down));
    app.key(key_press(KeyCode::Enter));
    let sent = app.submission(&QueueId::Approval("r".into()));
    assert!(
        matches!(&sent, Submit::Sending { answer, .. } if answer == "no"),
        "{sent:?}"
    );
    assert!(app.agent_menu.is_none());
}

#[test]
fn the_pointer_opens_the_menu_on_a_card_and_picks_an_entry() {
    let mut app = app();
    drawn_app(&mut app, 160, 44);
    let terminal = drawn_app(&mut app, 160, 44);
    let area = app.graph_area.unwrap();
    let docs = painted_at(&terminal, area, "Describe the parser");
    send_mouse(&mut app, RIGHT, docs);
    assert_eq!(app.selected, "worker:docs");
    assert!(app.agent_menu.is_some());
    let terminal = drawn_app(&mut app, 160, 44);
    let place = painted_at(&terminal, area, "Edit task");
    // Neither an empty place of the menu nor another button does anything.
    send_mouse(&mut app, LEFT, (place.0, place.1 - 1));
    send_mouse(&mut app, RIGHT, place);
    assert!(app.agent_menu.is_some());
    send_mouse(&mut app, LEFT, place);
    assert!(app.agent_menu.is_none());
    assert_eq!(asked(&mut app), "change:edit:p:docs");
    // Outside of it a click only closes the menu.
    app.key(key_press(KeyCode::Char('m')));
    drawn_app(&mut app, 160, 44);
    send_mouse(&mut app, LEFT, (area.x, area.y));
    assert!(app.agent_menu.is_none());
    assert_eq!(app.selected, "worker:docs");
}

#[test]
fn the_card_stays_in_view_above_its_menu() {
    for office in [false, true] {
        for selected in ["orchestrator", "worker:parser", "worker:docs"] {
            let mut app = app();
            app.office_view = office;
            app.select_node(selected.into());
            drawn_app(&mut app, 160, 50);
            app.key(key_press(KeyCode::Char('m')));
            drawn_app(&mut app, 160, 50);
            let graph = app.graph_for_key();
            let node = graph.node(selected).unwrap();
            let menu = app.agent_menu.as_ref().unwrap().area;
            let top = app.graph_area.unwrap().y + node.y - app.offset.1;
            assert!(node.y >= app.offset.1, "office {office} {selected}");
            assert!(top + node.height <= menu.y, "office {office} {selected}");
            // Closing it leaves no empty rows behind.
            app.key(key_press(KeyCode::Esc));
            drawn_app(&mut app, 160, 50);
            let height = app.graph_viewport.unwrap().1;
            assert!(app.offset.1 <= graph.height.saturating_sub(height));
        }
    }
}

#[test]
fn the_menu_fits_every_terminal_and_theme() {
    let themes = [
        Theme::new(true, false),
        Theme::new(false, false),
        Theme::new(false, true),
    ];
    for theme in themes {
        for (width, height) in [(11, 4), (12, 5), (30, 9), (53, 13), (80, 24), (203, 56)] {
            for office in [false, true] {
                let mut app = app();
                app.office_view = office;
                let ascii = theme.chrome("·") != "·";
                let title = if ascii {
                    "Long title "
                } else {
                    "Zażółć 東京 👩‍💻 "
                };
                app.view.tasks[0].title = title.repeat(9);
                ask(&mut app);
                app.key(key_press(KeyCode::Char('m')));
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                let entries = app
                    .agent_menu_groups()
                    .iter()
                    .map(|group| group.entries.len())
                    .sum();
                terminal
                    .draw(|frame| app.draw_with_theme(frame, &theme))
                    .unwrap();
                for chosen in 0..entries {
                    // With room for all of them the first and the last do.
                    if height > 20 && chosen != 0 && chosen + 1 != entries {
                        app.key(key_press(KeyCode::Down));
                        continue;
                    }
                    terminal
                        .draw(|frame| app.draw_with_theme(frame, &theme))
                        .unwrap();
                    // Where the graph is not shown there is no menu either.
                    let Some(menu) = app.agent_menu.as_ref() else {
                        let area = app.graph_area.unwrap_or_default();
                        assert!(area.is_empty(), "{theme:?} {width}x{height}: {area}");
                        break;
                    };
                    assert_eq!(menu.cursor, chosen);
                    if app.graph_viewport.is_some() && menu.area.height > 5 {
                        let drawn = menu.rows.iter().any(|(number, _)| *number == chosen);
                        assert!(drawn, "{theme:?} {width}x{height}: entry {chosen}");
                    }
                    app.key(key_press(KeyCode::Down));
                }
                if ascii {
                    let text = shown(&terminal);
                    assert!(text.is_ascii(), "{width}x{height}: {text}");
                }
            }
        }
    }
}

#[test]
fn a_menu_nobody_sees_does_not_keep_the_keys() {
    // Its card is gone with the plan.
    let mut app = app();
    app.key(key_press(KeyCode::Char('m')));
    app.view.tasks.clear();
    app.view.agents.clear();
    drawn_app(&mut app, 160, 44);
    assert!(app.agent_menu.is_none());
    // The graph is hidden behind something else.
    app.selected = "orchestrator".into();
    app.key(key_press(KeyCode::Char('m')));
    drawn_app(&mut app, 160, 44);
    assert!(app.agent_menu.is_some());
    app.open_details("orchestrator".into());
    drawn_app(&mut app, 160, 44);
    assert!(app.agent_menu.is_none());
    // In a narrow terminal it takes the place of the inspector.
    let mut app = self::app();
    drawn_app(&mut app, 80, 24);
    app.key(key_press(KeyCode::Char('b')));
    app.key(key_press(KeyCode::Char('m')));
    drawn_app(&mut app, 80, 24);
    assert!(app.agent_menu.is_some());
}

#[test]
fn an_open_menu_keeps_drafts_and_ends_with_its_conversation() {
    let mut app = app();
    app.input.insert_str("draft");
    app.key(key_press(KeyCode::Char('m')));
    app.paste("ignored");
    assert_eq!(app.input.text, "draft");
    assert_eq!(app.navigation.focus, NavigationFocus::Graph);
    assert!(app.native_input_blocked());
    app.open("another".into());
    assert!(app.agent_menu.is_none());
}

#[test]
fn finished_work_is_locked_in_the_menu() {
    for on_plan in [false, true] {
        let mut app = app();
        app.view.tasks[0].status = "approved".into();
        if on_plan {
            app.run_workflow(Command::Plan);
        }
        app.key(key_press(KeyCode::Char('m')));
        let groups = labels(&app);
        let (title, entries) = groups.last().unwrap();
        assert_eq!((*title, entries.len()), (LOCKED, 6));
        let text = shown(&drawn_app(&mut app, 160, 44));
        assert!(text.contains(LOCKED), "{text}");
        for letter in ['e', 'A', 'S', 'l', 'H', 'D'] {
            app.notice = None;
            app.key(key_press(KeyCode::Char(letter)));
            let notice = app.notice.as_deref().unwrap_or_default();
            assert!(notice.contains("parser is finished"), "{letter}: {notice}");
            assert!(app.editor.is_none() && app.graph_link_source.is_none());
        }
    }
    // A finished task is not changed without its menu, either.
    let mut app = app();
    app.view.tasks[0].status = "approved".into();
    for command in [Command::EditTask, Command::RetireTask, Command::LinkTask] {
        app.run_workflow(command);
        assert!(app.editor.is_none() && app.graph_link_source.is_none());
    }
    // What still waits or is in work can be changed.
    for status in ["pending", "working", "reviewing", "failed", "proposed"] {
        app.view.tasks[0].status = status.into();
        app.run_workflow(Command::EditTask);
        assert_eq!(asked(&mut app), "change:edit:p:parser");
    }
}

#[test]
fn the_plan_has_the_menu_of_its_tasks() {
    let mut app = app();
    app.selected = "orchestrator".into();
    app.run_workflow(Command::Plan);
    app.key(key_press(KeyCode::Char('m')));
    // There are no agents to open there, only the plan to change.
    assert_eq!(titles(&app), ["GRAPH"]);
    let text = shown(&drawn_app(&mut app, 160, 44));
    assert!(app.agent_menu.is_some(), "it stays over the plan");
    assert!(text.contains("Split task"), "{text}");
    app.key(key_press(KeyCode::Char('S')));
    assert_eq!(asked(&mut app), "change:split:p:parser");
    assert_eq!(app.selected, "orchestrator");
    // With the other button on a task, too.
    drawn_app(&mut app, 160, 44);
    let place = app.plan_view.as_ref().unwrap().task_rects[1].0;
    send_mouse(&mut app, RIGHT, (place.x, place.y));
    app.key(key_press(KeyCode::Char('e')));
    assert_eq!(asked(&mut app), "change:edit:p:docs");
    // Links are made in the graph of the plan.
    app.key(key_press(KeyCode::Char('m')));
    app.key(key_press(KeyCode::Char('l')));
    let text = shown(&drawn_app(&mut app, 160, 44));
    assert!(text.contains("LINKING FROM docs"), "{text}");
    app.key(key_press(KeyCode::Esc));
    assert!(app.graph_link_source.is_none() && app.plan_view.is_some());
}
