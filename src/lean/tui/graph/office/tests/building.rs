//! Where everything stands: rooms, tubes, the frame, bubbles and the view.

use super::building::{WALL, strip};
use super::*;

const VIEWPORTS: [(u16, u16); 5] = [(54, 24), (70, 40), (118, 44), (170, 60), (240, 80)];

/// The pixels and words of the whole building.
fn stage(graph: &Graph, view: &View, selected: &str, tick: u64) -> Stage {
    let canvas = Canvas::new(graph.width, graph.height);
    let relations = Relations::default();
    Room::new(graph, view, &office(), tick, selected.into()).stage(&canvas, relations)
}

#[test]
fn arrows_reach_the_room_next_door() {
    let view = team();
    for viewport in [(70, 40), (118, 44), (170, 60), (240, 80)] {
        let graph = graph(&view, viewport);
        let go = |from: &str, dx, dy| graph.neighbour(from, dx, dy);
        let rooms: Vec<&Node> = graph.nodes.iter().filter(|node| node.visible).collect();
        let overlap = |a: (u16, u16), b: (u16, u16)| a.0.max(b.0) < a.1.min(b.1);
        for from in &rooms {
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let Some(to) = go(&from.key, dx, dy) else {
                    continue;
                };
                let to = graph.node(&to).unwrap();
                // Nobody works between here and there.
                for other in &rooms {
                    if [&from.key, &to.key].contains(&&other.key) {
                        continue;
                    }
                    let skipped = if dx == 0 {
                        other.y > from.y.min(to.y) && other.y < from.y.max(to.y)
                    } else {
                        other.x > from.x.min(to.x)
                            && other.x < from.x.max(to.x)
                            && overlap(
                                (from.y, from.y + from.height),
                                (other.y, other.y + other.height),
                            )
                    };
                    assert!(!skipped, "{viewport:?}: {} skips {}", from.key, other.key);
                }
            }
        }
    }
    let graph = graph(&view, (118, 44));
    let go = |from: &str, dx, dy| graph.neighbour(from, dx, dy);
    assert_eq!(
        go(ORCHESTRATOR, 1, 0).as_deref(),
        Some(crate::lean::PLANNER)
    );
    assert_eq!(go(ORCHESTRATOR, 0, 1).as_deref(), Some("worker:map"));
    assert_eq!(go("worker:office", 1, 0).as_deref(), Some("worker:checks"));
    assert_eq!(go("worker:checks", -1, 0).as_deref(), Some("worker:office"));
    assert_eq!(go("worker:checks", 0, -1).as_deref(), Some("worker:map"));
    assert_eq!(go("worker:checks", 0, 1).as_deref(), Some("worker:docs"));
}

#[test]
fn rooms_stand_on_the_floors_of_one_building_and_no_place_is_left_empty() {
    for view in tangled() {
        for viewport in VIEWPORTS {
            let graph = graph(&view, viewport);
            let building = &graph.building;
            for node in graph.nodes.iter().filter(|node| node.visible) {
                let case = format!("{viewport:?} {}", node.key);
                let mut places = (0..building.slots).map(|slot| building.column(slot));
                assert!(places.any(|x| x == node.x), "{case}");
                assert_eq!(node.width, building.room, "{case}");
                assert!(
                    node.x >= WALL && node.right() + WALL <= graph.width,
                    "{case}"
                );
            }
            for floor in &building.floors {
                let on_it = |node: &&Node| node.visible && node.y == floor.y;
                let own = graph.nodes.iter().filter(on_it).count();
                assert_eq!(own + floor.vacant.len(), usize::from(building.slots));
            }
            assert!(building.street <= graph.height);
        }
    }
}

fn plan(tasks: &[(&str, &[&str])]) -> View {
    let mut view = View::default();
    let tasks: Vec<_> = tasks
        .iter()
        .map(|(id, deps)| {
            json!({"id": id, "title": id, "goal": id, "kind": "implementation",
                "depends_on": deps, "change_kind": "code"})
        })
        .collect();
    view.apply(&json!({"seq": 1, "kind": "plan_proposed", "plan_id": "p",
        "payload": {"tasks": tasks}}));
    view.plan = Some("p".into());
    view
}

/// One chain, one branch that joins again and a row too wide for one line.
fn tangled() -> Vec<View> {
    vec![
        team(),
        plan(&[("a", &[]), ("b", &["a"]), ("c", &["b"])]),
        plan(&[
            ("a", &[]),
            ("b", &["a"]),
            ("c", &["a"]),
            ("d", &["a"]),
            ("e", &["a"]),
            ("f", &["b", "c", "d", "e"]),
            ("g", &["a", "f"]),
        ]),
    ]
}

#[test]
fn dependencies_reach_their_room_and_cross_no_other() {
    for view in tangled() {
        for viewport in VIEWPORTS {
            let graph = graph(&view, viewport);
            let mut arrows = 0;
            for edge in graph.edges.iter().filter(|edge| edge.kind == Kind::Depends) {
                // The first room of the unit the line leads to.
                let Some(room) = graph.node(&edge.to) else {
                    continue;
                };
                let path = edge.path.as_ref().unwrap();
                let &(x, y) = path.last().unwrap();
                let case = format!("{viewport:?} {} -> {}", edge.from, edge.to);
                assert_eq!((x, y + 1), (room.x + PORT_X, room.y), "{case}");
                assert!(path[path.len() - 2].1 < y, "{case} points down");
                for pair in path.windows(2) {
                    let ((ax, ay), (bx, by)) = (pair[0], pair[1]);
                    for node in graph.nodes.iter().filter(|node| node.visible) {
                        let misses = ax.max(bx) < node.x
                            || ax.min(bx) >= node.right()
                            || ay.max(by) < node.y
                            || ay.min(by) >= node.y + node.height;
                        assert!(misses, "{case} crosses {}", node.key);
                    }
                }
                arrows += 1;
            }
            assert!(arrows >= 2, "{viewport:?}");
        }
    }
    // A chain is one straight line from room to room.
    let chain = graph(&tangled()[1], (118, 44));
    for edge in chain.edges.iter().filter(|edge| edge.kind == Kind::Depends) {
        let path = edge.path.as_ref().unwrap();
        assert!(path.iter().all(|point| point.0 == path[0].0), "{path:?}");
    }
}

/// The cells of a vertical run shared by dependencies with neither end in
/// common, which would read as a dependency between the other two ends.
fn joined_runs(graph: &Graph) -> Vec<(&str, &str, u16)> {
    let runs: Vec<_> = graph
        .edges
        .iter()
        .filter(|edge| edge.kind == Kind::Depends)
        .flat_map(|edge| {
            let path = edge.path.as_ref().unwrap();
            path.windows(2)
                .filter(|pair| pair[0].0 == pair[1].0 && pair[0].1 != pair[1].1)
                .map(move |pair| {
                    let (top, bottom) = (pair[0].1.min(pair[1].1), pair[0].1.max(pair[1].1));
                    (edge, pair[0].0, top, bottom)
                })
        })
        .collect();
    let mut joined = Vec::new();
    for &(a, x, top, bottom) in &runs {
        for &(b, other, first, last) in &runs {
            if a.from != b.from && a.to != b.to && x == other && top.max(first) <= bottom.min(last)
            {
                joined.push((a.from.as_str(), b.to.as_str(), x));
            }
        }
    }
    joined
}

#[test]
fn unrelated_dependencies_never_share_a_vertical_line() {
    let ids = ["t0", "t1", "t2", "t3", "t4", "t5", "t6", "t7"];
    let crowded: &[(&str, &[&str])] = &[
        ("t0", &[]),
        ("t1", &["t0"]),
        ("t2", &[]),
        ("t3", &[]),
        ("t4", &[]),
        ("t5", &["t3"]),
    ];
    for viewport in VIEWPORTS.into_iter().chain([(160, 44)]) {
        let view = plan(crowded);
        let graph = graph(&view, viewport);
        assert_eq!(joined_runs(&graph), [], "{viewport:?}");
    }
    // Random graphs, from a fixed seed.
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut roll = |limit: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % limit
    };
    for case in 0..1500 {
        let count = 4 + roll(5) as usize;
        let parents: Vec<Vec<&str>> = (0..count)
            .map(|child| {
                (0..child)
                    .filter(|_| roll(4) == 0)
                    .map(|parent| ids[parent])
                    .collect()
            })
            .collect();
        let tasks: Vec<(&str, &[&str])> = ids
            .iter()
            .copied()
            .zip(parents.iter().map(Vec::as_slice))
            .collect();
        let view = plan(&tasks);
        for viewport in [(160, 44), (118, 44)] {
            let graph = graph(&view, viewport);
            assert_eq!(joined_runs(&graph), [], "{case} {viewport:?} {tasks:?}");
        }
    }
}

#[test]
fn only_the_room_in_focus_has_corners_around_it() {
    let view = team();
    for viewport in VIEWPORTS {
        let graph = graph(&view, viewport);
        let art = stage(&graph, &view, "worker:map", 0).art;
        let gold = |x, y| art.get(x, y) == Some(colors::FOCUS);
        for node in graph.nodes.iter().filter(|node| node.visible) {
            let case = format!("{viewport:?} {}", node.key);
            let sides = [i32::from(node.x) * 2 - 2, i32::from(node.right()) * 2 + 1];
            let (top, bottom) = (i32::from(node.y) * 4, i32::from(node.y + node.height) * 4);
            let corners = sides.iter().all(|&x| gold(x, top) && gold(x, bottom - 1));
            assert_eq!(corners, node.key == "worker:map", "{case}");
            // The sides between the corners stay open.
            let middle = (top + bottom) / 2;
            assert!(!sides.iter().any(|&x| gold(x, middle)), "{case}");
        }
    }
}

#[test]
fn only_who_needs_the_user_has_a_lit_floor_and_who_rests_steps_back() {
    let viewport = (170, 60);
    let shown = |selected: &str| {
        let mut view = team();
        ask(&mut view);
        let graph = graph(&view, viewport);
        let art = stage(&graph, &view, selected, 0).art;
        let light = |x: u16, y: u16| {
            let color = art
                .get(i32::from(x) * 2 + 40, i32::from(y) * 4 + 2)
                .unwrap();
            (color >> 16) + ((color >> 8) & 0xff) + (color & 0xff)
        };
        ["office", "checks", "map", "docs"].map(|id| {
            let node = graph.node(&format!("worker:{id}")).unwrap();
            let wall = (node.y..node.y + node.height - strip(node.height))
                .flat_map(|y| (0..20).map(move |x| (node.x + x, y)))
                .map(|(x, y)| light(x, y))
                .sum::<u32>();
            (
                light(node.x, node.y + node.height - strip(node.height)),
                wall,
            )
        })
    };
    let [asks, failed, done, waits] = shown(ORCHESTRATOR);
    // The sign of the one who asks and of the one who failed.
    assert!(asks.0 > 400 && failed.0 > 400, "{asks:?} {failed:?}");
    assert!(done.0 < 150 && waits.0 < 150, "{done:?} {waits:?}");
    // In focus, who rests is seen like anybody else.
    let [.., chosen, others] = shown("worker:map");
    assert!(chosen.1 > done.1 * 4 / 3, "{chosen:?} {done:?}");
    assert_eq!(others, waits);
}

#[test]
fn the_room_in_focus_is_marked_without_color_too() {
    let view = team();
    let pointer = office().glyphs().pointer;
    // An open card carries the selection itself: no room is marked then.
    let scope = Scope {
        office: true,
        ..Scope::default()
    };
    let open = Graph::new_with_expanded(
        &view,
        &scope,
        &Default::default(),
        GroupingMode::Dependency,
        Some((118, 44)),
        Some("worker:map".into()),
        0,
    );
    let mut canvas = Canvas::new(open.width, open.height);
    let relations = Relations::default();
    open.render_with(&view, &mut canvas, relations, "worker:map", &office(), 0);
    for node in open.nodes.iter().filter(|node| node.visible) {
        if node.key != "worker:map" {
            let row = node.y + node.height - strip(node.height);
            let at = canvas.cell(node.x, row).unwrap();
            assert_ne!(Canvas::glyph(at), pointer, "{}", node.key);
        }
    }
    let mut named = team();
    named.tasks[1].title = "Zażółć 東京 👩‍💻 office".into();
    for selected in ["worker:office", "worker:map"] {
        let (shown, _) = front(&named, selected);
        let marked = shown.starts_with(pointer);
        assert_eq!(marked, selected == "worker:office", "{shown}");
        // Wide cells are followed by a blank one.
        assert!(shown.replace(' ', "").contains("東京👩‍💻office"), "{shown}");
    }
}

#[test]
fn a_bubble_the_scroll_cuts_is_not_said_at_all() {
    let mut view = team();
    ask(&mut view);
    let viewport = (118, 44);
    let graph = graph(&view, viewport);
    let node = graph.node("worker:office").unwrap();
    // The rows with words in the columns of the room, but for its caption.
    let said = |origin: u16, height: u16| -> Vec<u16> {
        let mut canvas = Canvas::new_window(0, origin, viewport.0, height);
        let relations = Relations::default();
        graph.render_with(&view, &mut canvas, relations, &node.key, &office(), 0);
        (node.y - 3..node.y + 4)
            .filter(|&row| {
                (node.x..node.right()).any(|x| {
                    let cell = canvas.cell(x, row);
                    cell.is_some_and(|cell| Canvas::glyph(cell).chars().any(char::is_alphabetic))
                })
            })
            .collect()
    };
    assert_eq!(
        said(0, graph.height),
        [node.y - 2, node.y - 1],
        "above the room"
    );
    assert_eq!(
        said(node.y - 2, 20),
        [node.y - 2, node.y - 1],
        "at the top edge"
    );
    // With its first line cut off it is said on the wall of the room instead.
    assert_eq!(said(node.y - 1, 20), [node.y + 1, node.y + 2]);
    assert!(said(node.y + 2, 20).is_empty(), "no room for it at all");
    assert!(said(0, node.y - 1).is_empty(), "its last line cut off");
}

/// All words on `rows` of the columns that `node` takes, without the pixels
/// around them.
fn words(canvas: &mut Canvas, node: &Node, rows: std::ops::Range<u16>) -> String {
    let mut shown = String::new();
    for y in rows {
        for x in node.x..node.right() {
            let glyph = canvas.cell(x, y).map_or(" ", |cell| Canvas::glyph(cell));
            shown += if glyph.is_ascii() { glyph } else { " " };
        }
        shown.push(' ');
    }
    shown.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn who_is_in_focus_tells_the_whole_result_and_not_only_how_it_begins() {
    let told: Vec<String> = (1..=60).map(|word| format!("word{word}")).collect();
    let told = told.join(" ");
    let (effect, cut) = crate::lean::tasks::bound_cut(&told, 240);
    assert!(cut, "the card has only the beginning");
    let mut view = team();
    let handed_in = json!({"type": "completed", "summary": told, "report": "All of it."});
    for (kind, payload) in [
        (
            "turn_started",
            json!({"role": "worker:office", "provider": "claude"}),
        ),
        ("agent_final", json!({"text": handed_in.to_string()})),
        (
            "turn_finished",
            json!({"role": "worker:office", "status": "done"}),
        ),
    ] {
        view.apply(
            &json!({"seq": 60, "kind": kind, "turn_id": "w", "plan_id": "p",
            "payload": payload}),
        );
    }
    let settle = |view: &mut View, effect: &str| {
        view.apply(
            &json!({"seq": 61, "kind": "task", "plan_id": "p", "payload": {
            "id": "office", "task": "uuid", "status": "approved", "round": 3,
            "feedback": {"round": 3, "effect": effect, "effect_cut": true}}}),
        );
    };
    settle(&mut view, &effect);
    let viewport = (170, 60);
    let shown = |view: &View, selected: &str| {
        let graph = graph(view, viewport);
        let node = graph.node("worker:office").unwrap();
        let rows = node.y.saturating_sub(12)..node.y;
        words(&mut paint(view, viewport, selected, 0), node, rows)
    };
    let story = shown(&view, "worker:office");
    assert!(story.contains(&told), "{story}");
    assert!(!shown(&view, "").contains("word1"), "nobody asked");
    // Words of another result are not those of this one.
    settle(&mut view, "2 files changed");
    let story = shown(&view, "worker:office");
    assert!(story.contains("2 files changed"), "{story}");
    assert!(!story.contains("word1"), "{story}");
}

#[test]
fn a_long_story_hides_neither_another_one_nor_who_needs_the_user() {
    let mut view = team();
    let long = "This is how it came about and why nothing helped. ".repeat(12);
    for task in &mut view.tasks {
        task.status = "failed".into();
        task.title = format!("Title of {}", task.id);
        task.reason = Some(long.clone());
    }
    for agent in view.agents.values_mut() {
        agent.running = false;
    }
    let viewport = (118, 60);
    let graph = graph(&view, viewport);
    let rooms: Vec<&Node> = (graph.nodes.iter())
        .filter(|node| node.key.starts_with("worker:"))
        .collect();
    assert!(rooms.iter().any(|low| {
        let above = |high: &&&Node| high.x == low.x && high.y < low.y;
        rooms.iter().any(|high| above(&high))
    }));
    for focus in &rooms {
        let mut canvas = paint(&view, viewport, &focus.key, 0);
        for node in &rooms {
            let bottom = node.y + node.height;
            let title = format!("Title of {}", &node.key["worker:".len()..]);
            let front = words(&mut canvas, node, bottom - 2..bottom);
            assert!(front.contains(&title), "{} hides {front}", focus.key);
        }
    }
}

/// A left click on the first screen cell of `node`, if it is on screen.
fn click(app: &mut crate::lean::tui::App, node: &Node) -> bool {
    use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
    let area = app.graph_area.unwrap();
    let x = node.x.max(app.offset.0);
    let y = node.y.max(app.offset.1);
    if x >= node.right().min(app.offset.0 + area.width)
        || y >= (node.y + node.height).min(app.offset.1 + area.height)
    {
        return false;
    }
    app.mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: area.x + x - app.offset.0,
        row: area.y + y - app.offset.1,
        modifiers: KeyModifiers::NONE,
    });
    true
}

#[test]
fn hit_targets_follow_the_painted_layout_across_modes_and_sizes() {
    use crate::lean::tui::{App, contracts::Screen};
    use ratatui::{Terminal, backend::TestBackend};
    let themes = [
        office(),
        Theme::new(false, false),
        Theme::new(true, true),
        Theme::new(false, true),
    ];
    let sizes = [(11, 4), (12, 5), (53, 13), (54, 14), (80, 24), (160, 50)];
    for theme in themes {
        for (width, height) in sizes {
            for expanded in [false, true] {
                let mut app = App::test_app();
                app.view = team();
                app.office_view = true;
                app.navigation.screen = Screen::Graph;
                app.selected = "worker:office".into();
                app.graph_expanded = expanded.then(|| "worker:office".into());
                app.scene_clock = None;
                let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
                let mut draw = |app: &mut App| {
                    terminal
                        .draw(|frame| app.draw_with_theme(frame, &theme))
                        .unwrap();
                    terminal.backend().buffer().clone()
                };
                draw(&mut app);
                let first = draw(&mut app);
                let case = format!("{theme:?} {width}x{height} expanded {expanded}");
                assert_eq!(first, draw(&mut app), "{case}");
                // Below the minimum size nothing of the graph is shown.
                if app.graph_viewport.is_none() {
                    continue;
                }
                let graph = app.graph_for_key();
                let rooms = theme.with_office(true).office_cards()
                    && super::super::fits(app.graph_viewport);
                assert_eq!(graph.office, rooms, "{case}");
                // An open card keeps the selection to itself.
                if expanded {
                    let open = graph.node("worker:office").unwrap();
                    if click(&mut app, open) {
                        assert_eq!(app.selected, "worker:office", "{case}");
                    }
                    continue;
                }
                for node in graph.nodes.iter().filter(|node| node.visible) {
                    app.selected = "worker:office".into();
                    draw(&mut app);
                    if click(&mut app, node) {
                        assert_eq!(app.selected, node.key, "{case}");
                    }
                }
            }
        }
    }
}

#[test]
fn a_room_needs_exactly_the_smallest_office_viewport() {
    let view = team();
    for (viewport, rooms) in [((53, 14), false), ((54, 13), false), ((54, 14), true)] {
        assert_eq!(graph(&view, viewport).office, rooms, "{viewport:?}");
    }
}

#[test]
fn each_conversation_returns_to_its_own_view_after_a_resize() {
    use crate::lean::tui::{App, contracts::ConversationState, contracts::Screen};
    use ratatui::{Terminal, backend::TestBackend};
    let mut app = App::test_app();
    app.view = team();
    app.office_view = true;
    app.navigation.screen = Screen::Graph;
    app.selected = "worker:office".into();
    app.scene_clock = None;
    let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
    let mut draw = |app: &mut App, (width, height)| {
        terminal.backend_mut().resize(width, height);
        for _ in 0..2 {
            terminal
                .draw(|frame| app.draw_with_theme(frame, &office()))
                .unwrap();
        }
    };
    let (large, small) = ((160, 50), (80, 24));
    let pan_small = |app: &mut App, draw: &mut dyn FnMut(&mut App, (u16, u16))| {
        draw(app, small);
        let graph = app.graph_for_key();
        app.pan_graph(&graph, true, 3, false);
        draw(app, small);
        draw(app, large);
    };
    draw(&mut app, large);
    let saved = ConversationState::capture(&app);
    saved.restore(&mut app);
    draw(&mut app, small);
    let own = app.offset;

    // Another conversation is resized, panned and resized back.
    saved.restore(&mut app);
    draw(&mut app, large);
    pan_small(&mut app, &mut draw);
    let other = app.offset;
    saved.restore(&mut app);
    draw(&mut app, large);
    draw(&mut app, small);
    assert_eq!(app.offset, own, "took the scroll {other:?}");

    // A scroll from before the selection or the layout changed is not
    // brought back when the card or layout returns.
    saved.restore(&mut app);
    draw(&mut app, large);
    pan_small(&mut app, &mut draw);
    let panned = app.offset;
    draw(&mut app, small);
    app.pan_graph(&app.graph_for_key(), true, 3, false);
    draw(&mut app, small);
    draw(&mut app, large);
    for change in [
        (|app: &mut App| app.selected = "orchestrator".into()) as fn(&mut App),
        |app| app.office_view = false,
    ] {
        draw(&mut app, small);
        draw(&mut app, large);
        let (selected, office_view) = (app.selected.clone(), app.office_view);
        change(&mut app);
        draw(&mut app, large);
        app.selected = selected;
        app.office_view = office_view;
        draw(&mut app, large);
        assert!(!app.graph_resize_anchors.has_views(), "{panned:?}");
    }
}

#[test]
fn a_resize_and_back_returns_to_the_same_view_of_the_same_room() {
    use crate::lean::tui::{App, contracts::Screen};
    use ratatui::{Terminal, backend::TestBackend};
    let mut app = App::test_app();
    app.view = team();
    app.office_view = true;
    app.navigation.screen = Screen::Graph;
    app.selected = "worker:office".into();
    app.scene_clock = None;
    let mut terminal = Terminal::new(TestBackend::new(160, 50)).unwrap();
    let mut draw = |app: &mut App, (width, height)| {
        terminal.backend_mut().resize(width, height);
        for _ in 0..2 {
            terminal
                .draw(|frame| app.draw_with_theme(frame, &office()))
                .unwrap();
        }
        terminal.backend().buffer().clone()
    };
    for (large, small) in [((160, 50), (40, 12)), ((120, 40), (80, 24))] {
        let before = draw(&mut app, large);
        let offset = app.offset;
        draw(&mut app, small);
        draw(&mut app, (12, 5));
        assert_eq!(draw(&mut app, large), before, "{large:?} {small:?}");
        assert_eq!(
            (app.offset, app.selected.as_str()),
            (offset, "worker:office")
        );
    }
    // State and animation updates move no room.
    let rects = |app: &App| {
        let graph = app.graph_for_key();
        let rect = |node: &Node| (node.key.clone(), node.x, node.y, node.width, node.height);
        graph.nodes.iter().map(rect).collect::<Vec<_>>()
    };
    let (still, offset) = (rects(&app), app.offset);
    app.tick += 100;
    app.view
        .doing
        .insert("worker:office".into(), Doing::Running);
    draw(&mut app, (120, 40));
    assert_eq!((rects(&app), app.offset), (still, offset));
    // A view the user moved is the one to return to.
    draw(&mut app, (160, 50));
    let graph = app.graph_for_key();
    let revealed = app.offset;
    app.pan_graph(&graph, true, 4, false);
    assert_ne!(app.offset, revealed);
    let panned = draw(&mut app, (160, 50));
    let offset = app.offset;
    draw(&mut app, (40, 12));
    assert_eq!(draw(&mut app, (160, 50)), panned);
    assert_eq!(app.offset, offset);
}

#[test]
fn a_card_comes_into_view_with_what_is_said_above_it() {
    let view = team();
    let graph = graph(&view, (118, 44));
    let lead = graph.node(ORCHESTRATOR).unwrap();
    let shown = |node: &Node, rows| graph.shown_around(&view, node, rows);
    let below = lead.y + lead.height + 1;
    assert_eq!(shown(lead, 44), (0, below), "the roof as well");
    // The longest page of the story counts, not what is said right now.
    assert_eq!(shown(lead, 24), (lead.y - 7, lead.height + 8));
    let node = graph.node("worker:office").unwrap();
    assert_eq!(shown(node, 44), (node.y - 5, node.height + 6));
    assert_eq!(shown(node, node.height), (node.y, node.height));
    // Who has more to say gets the rows for it, as far as they go.
    let mut view = view;
    let task = view.tasks.iter_mut().find(|task| task.id == "office");
    let task = task.unwrap();
    task.status = "failed".into();
    task.reason = Some("why it went wrong ".repeat(20));
    let (top, height) = graph.shown_around(&view, node, 44);
    assert!(top < node.y - 6, "{top}: {}", node.y);
    assert_eq!(top + height, node.y + node.height + 1);
    let tight = node.height + 6;
    assert_eq!(graph.shown_around(&view, node, tight), (node.y - 5, tight));
}
