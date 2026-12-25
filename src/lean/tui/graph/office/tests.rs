use super::*;
use crate::lean::tui::view::Agent;
use serde_json::json;

fn office() -> Theme {
    Theme::new(true, false).with_office(true)
}

/// A team at work: one task done, one in progress, one in review, one that
/// waits for them, one that failed.
fn team() -> View {
    let mut view = View::default();
    let task = |id: &str, title: &str, kind: &str, deps: &[&str]| {
        json!({"id": id, "title": title, "goal": title, "kind": kind,
            "depends_on": deps, "change_kind": "code"})
    };
    view.apply(
        &json!({"seq": 1, "kind": "plan_proposed", "plan_id": "p", "payload": {
        "tasks": [
            task("map", "Map the module", "research", &[]),
            task("office", "Draw the office", "implementation", &["map"]),
            task("checks", "Test the kitchen", "testing", &["map"]),
            task("docs", "Describe the look", "writing", &["office", "checks"]),
        ]}}),
    );
    view.plan = Some("p".into());
    for (id, status, round) in [
        ("map", "approved", 1),
        ("office", "working", 2),
        ("checks", "failed", 1),
        ("docs", "queued", 0),
    ] {
        let task = view.tasks.iter_mut().find(|task| task.id == id).unwrap();
        task.status = status.into();
        task.round = round;
    }
    let mut agent = |key: &str, running: bool, activity: &str| {
        view.agents.insert(
            key.into(),
            Agent {
                running,
                activity: activity.into(),
                turns: 1,
                provider: "claude".into(),
                model: Some("opus".into()),
                ..Agent::default()
            },
        );
    };
    agent(ORCHESTRATOR, true, "starting turn");
    agent(crate::lean::PLANNER, false, "plan accepted");
    agent("worker:office", true, "starting turn");
    view.doing.insert("worker:office".into(), Doing::Editing);
    view
}

fn graph(view: &View, viewport: (u16, u16)) -> Graph {
    let scope = Scope {
        office: true,
        ..Scope::default()
    };
    Graph::new_with_viewport(
        view,
        &scope,
        &Default::default(),
        GroupingMode::Dependency,
        Some(viewport),
    )
}

fn paint(view: &View, viewport: (u16, u16), selected: &str, tick: u64) -> Canvas {
    let graph = graph(view, viewport);
    let mut canvas = Canvas::new_window(0, 0, viewport.0, viewport.1.max(graph.height));
    graph.render_with(
        view,
        &mut canvas,
        Relations::default(),
        selected,
        &office(),
        tick,
    );
    canvas
}

fn text(view: &View, viewport: (u16, u16), tick: u64) -> String {
    paint(view, viewport, ORCHESTRATOR, tick).lines().join("\n")
}

/// The colors of a station's sprite: what moves there, moves here.
fn sprite(view: &View, key: &str, tick: u64) -> String {
    let viewport = (170, 60);
    let graph = graph(view, viewport);
    let node = graph.node(key).unwrap();
    let mut canvas = paint(view, viewport, ORCHESTRATOR, tick);
    let mut cells = String::new();
    for y in node.y..node.y + node.height {
        for x in node.x..node.x + BUBBLE_X as u16 {
            cells += &format!("{:?}", canvas.cell(x, y));
        }
    }
    cells
}

#[test]
fn every_line_fits_the_narrowest_bubble_and_every_title_its_plate() {
    for desk_width in MIN_DESK_WIDTH..=MAX_DESK_WIDTH {
        let width = desk::bubble_columns(desk_width);
        assert!(BUBBLE_X as usize + width + 2 <= usize::from(desk_width));
        for line in quips::all() {
            let rows = wrap(line, width);
            assert!(rows.len() <= 3, "{line:?} takes {rows:?}");
            assert!(rows.iter().all(|row| row.width() <= width), "{rows:?}");
        }
    }
    for job in Job::ALL {
        assert!(job.title().width() + 2 <= BUBBLE_X as usize);
    }
}

#[test]
fn everybody_has_an_office_job_and_shows_what_the_agent_does() {
    let view = team();
    let shown = text(&view, (170, 60), 0);
    for expected in [
        "Regional Manager",
        "Project Manager",
        "Developer",
        "QA Tester",
        "Copywriter",
        "editing files",
        "claude · opus",
        // Who waits says for what, and who failed what to press.
        "queued · after office, checks",
        "u unblocks",
    ] {
        assert!(shown.contains(expected), "{expected}: {shown}");
    }
    // A reviewer's work does not read like a worker's.
    let mut review = team();
    set(&mut review, "office", "reviewing", false);
    let agent = review.agents.get("worker:office").unwrap().clone();
    let running = Agent {
        running: true,
        ..agent
    };
    review.agents.insert("reviewer:office".into(), running);
    review
        .doing
        .insert("reviewer:office".into(), Doing::Searching);
    let shown = text(&review, (170, 60), 0);
    let sign = office().glyphs().reviewer;
    let state = format!("{sign} reviewing · searching the code");
    assert!(shown.contains(&state), "{state}: {shown}");
    assert!(shown.contains("Quality Inspector"), "{shown}");
    // Another activity is another pose, at the same moment.
    let mut reading = team();
    reading.doing.insert("worker:office".into(), Doing::Reading);
    assert_ne!(
        sprite(&view, "worker:office", 0),
        sprite(&reading, "worker:office", 0)
    );
}

#[test]
fn who_works_moves() {
    let view = team();
    let moves = |key: &str| {
        let still = sprite(&view, key, 0);
        (1..8).any(|frame| sprite(&view, key, frame * TICKS_PER_FRAME) != still)
    };
    assert!(moves("worker:office"));
    assert!(moves(ORCHESTRATOR));
}

#[test]
fn lines_stay_long_enough_to_be_read() {
    let view = team();
    let bubble = |tick| {
        // Letters only: the pixel art around the bubbles moves all the time.
        let mut shown = text(&view, (170, 60), tick);
        shown.retain(|ch| ch.is_ascii_alphabetic());
        shown
    };
    // Six desks change their line at their own time, about every 30 seconds.
    let minute: Vec<_> = (0..60).map(|second| bubble(second * 10)).collect();
    let changes = minute.windows(2).filter(|pair| pair[0] != pair[1]).count();
    assert!((1..=12).contains(&changes), "{changes} changes in a minute");
}

#[test]
fn arrows_reach_the_desk_next_door() {
    let view = team();
    for viewport in [(70, 40), (118, 44), (170, 60), (240, 80)] {
        let graph = graph(&view, viewport);
        let go = |from: &str, dx, dy| graph.neighbour(from, dx, dy);
        let desks: Vec<&Node> = graph.nodes.iter().filter(|node| node.visible).collect();
        let overlap = |a: (u16, u16), b: (u16, u16)| a.0.max(b.0) < a.1.min(b.1);
        for from in &desks {
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let Some(to) = go(&from.key, dx, dy) else {
                    continue;
                };
                let to = graph.node(&to).unwrap();
                // Nobody sits between here and there.
                for other in &desks {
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
fn a_viewport_without_room_for_a_desk_keeps_the_cards() {
    let view = team();
    let graph = graph(&view, (40, 12));
    assert!(!graph.office);
    let shown = text(&view, (40, 12), 0);
    assert!(!shown.contains("Regional Manager"), "{shown}");
}

#[test]
fn what_an_agent_does_reaches_its_desk_only_in_its_own_conversation() {
    use crate::lean::tui::{App, contracts::Update};
    let mut app = App::test_app();
    let update = |app: &App, conversation: &str, doing| Update::Doing {
        conversation: conversation.into(),
        generation: app.generation,
        roles: [(ORCHESTRATOR.to_owned(), doing)].into(),
    };
    let own = update(&app, &app.conversation, Doing::Browsing);
    let other = update(&app, "other", Doing::Running);
    app.apply_update(own);
    app.apply_update(other);
    assert_eq!(app.view.doing.get(ORCHESTRATOR), Some(&Doing::Browsing));
}

#[test]
fn a_desk_says_that_project_checks_run_after_its_worker_finished() {
    use crate::lean::tui::view::{CheckStep, ProjectCheck};
    let mut view = team();
    let task = view.tasks.iter_mut().find(|task| task.id == "office");
    task.unwrap().check = Some(ProjectCheck {
        step: CheckStep::Running {
            command: "make test".into(),
            position: 2,
            total: 3,
            at_base: false,
            log: "check.log".into(),
        },
        since_ms: None,
    });
    view.agents.get_mut("worker:office").unwrap().running = false;
    let shown = text(&view, (118, 44), 0);
    assert!(shown.contains("project checks · check 2/3"), "{shown}");
}

#[test]
fn the_app_shows_the_office_in_its_graph_even_in_a_small_terminal() {
    use crate::lean::tui::{App, contracts::Screen};
    use ratatui::{Terminal, backend::TestBackend};
    for (width, height) in [(150, 50), (80, 24)] {
        let mut app = App::test_app();
        app.view = team();
        app.office_view = true;
        app.navigation.screen = Screen::Graph;
        app.selected = "worker:office".into();
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        // The first frame learns the viewport the layout then uses.
        for _ in 0..2 {
            terminal
                .draw(|frame| app.draw_with_theme(frame, &office()))
                .unwrap();
        }
        let shown: String = terminal
            .backend()
            .buffer()
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(shown.contains(" Developer "), "{width}x{height}: {shown}");
        assert!(shown.contains("editing files"), "{width}x{height}");
    }
}

const VIEWPORTS: [(u16, u16); 5] = [(54, 24), (70, 40), (118, 44), (170, 60), (240, 80)];

/// The pixels of a whole room, before they become cells.
fn stage(view: &View, viewport: (u16, u16), selected: &str, tick: u64) -> (Graph, Stage) {
    let graph = graph(view, viewport);
    let canvas = Canvas::new(graph.width, graph.height.max(viewport.1));
    let stage = Room::new(&graph, view, &office(), tick, selected).stage(&canvas);
    (graph, stage)
}

fn blank_stage((columns, rows): (i32, i32)) -> Stage {
    Stage::new(&Canvas::new(columns as u16, rows as u16))
}

fn painted(stage: &Stage, (columns, rows): (i32, i32)) -> Vec<Option<Rgb>> {
    let size = (columns as usize * 2, rows as usize * 4);
    (0..size.1)
        .flat_map(|y| (0..size.0).map(move |x| (x, y)))
        .map(|(x, y)| stage.back.get(x, y))
        .collect()
}

/// Every decoration at one moment, each on a stage of its own.
fn decorations(tick: u64) -> Vec<(String, Vec<Option<Rgb>>)> {
    let mut shown = Vec::new();
    for scene in Scene::ALL {
        let mut stage = blank_stage(Scene::SIZE);
        scene.draw(&mut stage, (0, 0), tick);
        shown.push((format!("{scene:?}"), painted(&stage, Scene::SIZE)));
    }
    for corner in Corner::ALL {
        let mut stage = blank_stage(Corner::SIZE);
        corner.draw(&mut stage, (0, 0), tick);
        shown.push((format!("{corner:?}"), painted(&stage, Corner::SIZE)));
    }
    let hall = (100, 12);
    for passer in Passer::ALL {
        let mut stage = blank_stage(hall);
        passer.draw(&mut stage, 30, hall.0 * 2, 60, tick);
        shown.push((format!("{passer:?}"), painted(&stage, hall)));
    }
    shown
}

fn linear(rgb: Rgb) -> [f64; 3] {
    [16, 8, 0].map(|shift| {
        let part = f64::from((rgb >> shift) & 0xff) / 255.0;
        if part <= 0.04045 {
            part / 12.92
        } else {
            ((part + 0.055) / 1.055).powf(2.4)
        }
    })
}

fn luminance([r, g, b]: [f64; 3]) -> f64 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

/// WCAG contrast.
fn contrast(a: Rgb, b: Rgb) -> f64 {
    let (a, b) = (luminance(linear(a)), luminance(linear(b)));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// CIE L*a*b* of a linear color.
fn lab([r, g, b]: [f64; 3]) -> [f64; 3] {
    let curve = |part: f64| {
        if part > 0.008856 {
            part.cbrt()
        } else {
            7.787 * part + 16.0 / 116.0
        }
    };
    let x = curve((0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047);
    let y = curve(luminance([r, g, b]));
    let z = curve((0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883);
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    let squares = a.into_iter().zip(b).map(|(a, b)| (a - b).powi(2));
    squares.sum::<f64>().sqrt()
}

/// What people without one kind of cone see (Machado et al. 2009).
fn simulated(rgb: Rgb, kind: usize) -> [f64; 3] {
    const MATRIX: [[[f64; 3]; 3]; 3] = [
        [
            [0.152286, 1.052583, -0.204868],
            [0.114503, 0.786281, 0.099216],
            [-0.003882, -0.048116, 1.051998],
        ],
        [
            [0.367322, 0.860646, -0.227968],
            [0.280085, 0.672501, 0.047413],
            [-0.011820, 0.042940, 0.968881],
        ],
        [
            [1.255528, -0.076749, -0.178779],
            [-0.078411, 0.930809, 0.147602],
            [0.004733, 0.691367, 0.303900],
        ],
    ];
    let color = linear(rgb);
    MATRIX[kind].map(|row| {
        let parts = row.into_iter().zip(color);
        parts.map(|(a, b)| a * b).sum::<f64>().clamp(0.0, 1.0)
    })
}

const DESKS: [(&str, colors::Desk); 5] = [
    ("needs me", colors::NEEDS_ME_DESK),
    ("failed", colors::FAILED_DESK),
    ("working", colors::WORKING_DESK),
    ("waiting", colors::WAITING_DESK),
    ("done", colors::DONE_DESK),
];

#[test]
fn everything_behind_the_desks_uses_a_small_dim_palette() {
    assert!(colors::ROOM.len() <= 24);
    let allowed: std::collections::HashSet<Rgb> = colors::ROOM.into();
    let check = |what: &str, pixels: Vec<Option<Rgb>>| {
        for color in pixels.into_iter().flatten() {
            assert!(allowed.contains(&color), "{what} uses {color:06x}");
        }
    };
    for tick in 0..100 {
        for (name, pixels) in decorations(tick) {
            check(&name, pixels);
        }
    }
    let view = team();
    for viewport in VIEWPORTS {
        // No selection: its outline is not part of the room.
        let (graph, stage) = stage(&view, viewport, "", 0);
        let size = (graph.width.into(), graph.height.max(viewport.1).into());
        check("the room", painted(&stage, size));
    }
    // Whoever sits at a desk can always be told from the room.
    let loudest = colors::ROOM.map(|color| contrast(color, colors::FLOOR));
    let loudest = loudest.into_iter().fold(0.0, f64::max);
    for (name, desk) in DESKS {
        let desk = contrast(desk.text, desk.front).max(contrast(desk.front, colors::FLOOR));
        assert!(desk > loudest, "{name}: {desk:.1} against {loudest:.1}");
    }
}

/// How much the desk of the task `office` differs from the bare floor, in
/// steps of lightness, on average over a while.
fn pull(status: &str, selected: bool) -> f64 {
    let mut view = team();
    if status == "asking" {
        ask(&mut view);
    } else {
        let task = view.tasks.iter_mut().find(|task| task.id == "office");
        task.unwrap().status = status.into();
        let agent = view.agents.get_mut("worker:office").unwrap();
        agent.running = status == "working";
    }
    let selected = if selected { "worker:office" } else { "" };
    let bare = lab(linear(colors::FLOOR));
    let ticks = [0, 45, 230, 410, 770, 1150];
    let sum: f64 = ticks
        .into_iter()
        .map(|tick| {
            let (graph, stage) = stage(&view, (170, 60), selected, tick);
            let node = graph.node("worker:office").unwrap();
            // The frame of a selection stands one cell out.
            let (left, top) = (usize::from(node.x - 1) * 2, usize::from(node.y) * 4);
            let (width, height) = (usize::from(node.width + 2) * 2, 44);
            let pixels =
                (top..top + height).flat_map(|y| (left..left + width).map(move |x| (x, y)));
            let differences = pixels
                .filter_map(|(x, y)| stage.front.get(x, y).or_else(|| stage.back.get(x, y)))
                .map(|color| distance(lab(linear(color)), bare));
            differences.sum::<f64>() / (width * height) as f64
        })
        .sum();
    sum / ticks.len() as f64
}

/// Moves the task `id` to `status`, its worker running or not.
fn set(view: &mut View, id: &str, status: &str, running: bool) {
    let task = view.tasks.iter_mut().find(|task| task.id == id).unwrap();
    task.status = status.into();
    if let Some(agent) = view.agents.get_mut(&format!("worker:{id}")) {
        agent.running = running;
    }
}

/// What the desk of the task `office` says: its state row and its title row.
fn front(view: &View, selected: &str) -> (String, String) {
    let viewport = (170, 60);
    let graph = graph(view, viewport);
    let node = graph.node("worker:office").unwrap();
    let mut canvas = paint(view, viewport, selected, 0);
    let mut row = |y| {
        (node.x..node.right())
            .map(|x| Canvas::glyph(canvas.cell(x, y).unwrap()).to_owned())
            .collect::<String>()
    };
    let bottom = node.y + node.height;
    (row(bottom - 2), row(bottom - 1))
}

/// The agent of the task `office` waits for an answer.
fn ask(view: &mut View) {
    view.apply(
        &json!({"seq": 90, "kind": "approval_requested", "plan_id": "p", "payload": {
"request": "r", "role": "worker:office", "provider": "claude",
            "summary": "cargo test", "decider": "user",
            "options": [{"id": "yes", "label": "Yes", "decision": "allow"}]}}),
    );
}

#[test]
fn attention_goes_to_decisions_first_then_to_work_and_last_to_the_room() {
    let needs_me = pull("asking", false);
    let failed = pull("failed", false);
    let working = pull("working", false);
    let selected = pull("queued", true);
    let waiting = pull("queued", false);
    let done = pull("approved", false);
    let order = [needs_me, failed, working, selected, waiting, done];
    assert!(order.is_sorted_by(|a, b| a > b), "{order:.1?}");
    let bare = lab(linear(colors::FLOOR));
    for (name, pixels) in (0..90).step_by(9).flat_map(decorations) {
        let count = pixels.len() as f64;
        let differences = pixels.into_iter().flatten();
        let room = differences
            .map(|color| distance(lab(linear(color)), bare))
            .sum::<f64>()
            / count;
        assert!(room < done, "{name} {room:.1} against {done:.1}");
    }
}

#[test]
fn states_differ_without_color_and_for_color_blind_eyes() {
    // In words and signs.
    let mut asking = team();
    ask(&mut asking);
    let shown = text(&asking, (170, 60), 0) + &text(&team(), (170, 60), 0);
    let theme = office();
    let states = [
        ("!", "needs your decision"),
        (theme.status_glyph(Health::Working.name()), "editing files"),
        (theme.status_glyph(Health::Problem.name()), "failed"),
        (theme.status_glyph(Health::Idle.name()), "queued"),
        (theme.status_glyph(Health::Done.name()), "done"),
    ];
    let signs: std::collections::HashSet<_> = states.iter().map(|(sign, _)| *sign).collect();
    assert_eq!(signs.len(), states.len(), "{states:?}");
    for (sign, words) in states {
        let state = format!("{sign} {words}");
        assert!(shown.contains(&state), "{state}: {shown}");
    }
    // And in color, for people without one kind of cone. Waiting and done are
    // nearly the same to them: there the sign, the word and the person count.
    for kind in 0..3 {
        for (index, (name, desk)) in DESKS.iter().enumerate() {
            for (other_name, other) in &DESKS[index + 1..4.max(index + 1)] {
                let seen = |desk: &colors::Desk| {
                    [desk.plate.1, desk.front].map(|color| lab(simulated(color, kind)))
                };
                let (one, two) = (seen(desk), seen(other));
                let apart = distance(one[0], two[0]).max(distance(one[1], two[1]));
                assert!(apart >= 15.0, "{name}, {other_name}: {apart:.0}");
            }
        }
    }
}

#[test]
fn what_to_act_on_outranks_what_holds_the_work_back() {
    let theme = office();
    let paused = theme.glyphs().paused;
    let failed = theme.glyphs().failed;
    let mut view = team();
    let mut says = |change: &dyn Fn(&mut View), state: &str, aside: &str| {
        change(&mut view);
        let (first, second) = front(&view, "");
        assert!(first.contains(state), "{state}: {first}");
        assert!(second.contains(aside), "{state}, {aside}: {second}");
    };
    says(&|view| view.paused = true, &format!("{paused} paused"), "");
    says(
        &|view| {
            view.paused = false;
            view.execution_queue.insert("worker:office".into(), 2);
        },
        "2 ⏸ in line",
        "",
    );
    says(
        &|view| {
            view.execution_queue.clear();
            view.task_meta.entry("office".into()).or_default().deferred = true;
        },
        "⏸ held",
        "",
    );
    // A stopped task says so even when held.
    says(
        &|view| set(view, "office", "failed", false),
        &format!("{failed} failed"),
        "u unblocks",
    );
    says(
        &|view| set(view, "office", "needs_user", false),
        "! blocked · needs you",
        "u unblocks",
    );
    says(
        &|view| set(view, "office", "coordinating", false),
        &format!("{paused} blocked"),
        "with orchestrator",
    );
    says(&ask, "! needs your decision", "answer below");
    says(
        &|view| {
            view.approvals.clear();
            view.task_meta.get_mut("office").unwrap().deferred = false;
            set(view, "office", "waiting", false);
        },
        &format!("{paused} waiting"),
        "u unblocks",
    );
    says(
        &|view| set(view, "office", "cancelled", false),
        "– cancelled",
        "",
    );
    says(
        &|view| set(view, "office", "approved", false),
        &format!("{} done", theme.glyphs().done),
        "",
    );
}

#[test]
fn the_desk_offers_u_only_where_it_reaches_what_stopped() {
    use crate::lean::tui::view::TaskMeta;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let mut view = team();
    view.apply(
        &json!({"seq": 1, "kind": "plan_proposed", "plan_id": "p", "payload": {
        "tasks": [
            {"id": "opt", "title": "Weigh the looks", "goal": "g", "kind": "options",
                "depends_on": [], "change_kind": "none"},
            {"id": "office", "title": "Draw the office", "goal": "g", "kind": "implementation",
                "depends_on": ["opt"], "change_kind": "code"},
        ]}}),
    );
    view.task_meta.insert(
        "opt".into(),
        TaskMeta {
            options_for: Some("office".into()),
            ..TaskMeta::default()
        },
    );
    view.plan = Some("p".into());
    view.agents.clear();
    view.doing.clear();
    set(&mut view, "opt", "failed", false);
    set(&mut view, "office", "queued", false);
    let (first, second) = front(&view, "worker:office");
    assert!(first.contains("failed"), "{first}");
    // `u` would open the queued owner: say how to get to the failed stage.
    assert!(second.contains("Tab to Consultant · u"), "{second}");
    assert!(!second.contains("u unblocks"), "{second}");
    // Those keys do reach it.
    let mut app = crate::lean::tui::App::test_app();
    app.view = std::mem::take(&mut view);
    app.navigation.screen = crate::lean::tui::Screen::Graph;
    app.navigation.background_focus = crate::lean::tui::contracts::Focus::Graph;
    app.selected = "worker:office".into();
    for code in [KeyCode::Tab, KeyCode::Char('u')] {
        app.key(KeyEvent::new(code, KeyModifiers::NONE));
    }
    assert_eq!(app.unblock.take().map(|open| open.task), Some("opt".into()));
    view = std::mem::take(&mut app.view);

    set(&mut view, "opt", "approved", false);
    set(&mut view, "office", "failed", false);
    let (_, second) = front(&view, "worker:office");
    assert!(second.contains("u unblocks"), "{second}");
}

#[test]
fn a_stopped_final_audit_offers_its_retry() {
    let mut view = team();
    for id in ["map", "office", "checks", "docs"] {
        set(&mut view, id, "approved", false);
    }
    view.apply(
        &json!({"seq": 80, "kind": "turn_started", "plan_id": "p", "payload": {
        "role": "auditor", "provider": "claude"}}),
    );
    view.apply(
        &json!({"seq": 81, "kind": "turn_finished", "plan_id": "p", "payload": {
        "role": "auditor", "status": "failed", "error": "audit CLI crashed"}}),
    );
    assert!(view.audit_retryable());
    let viewport = (170, 60);
    let graph = graph(&view, viewport);
    let node = graph.node(AUDITOR).unwrap();
    let mut canvas = paint(&view, viewport, AUDITOR, 0);
    let row: String = (node.x..node.right())
        .map(|x| Canvas::glyph(canvas.cell(x, node.y + node.height - 1).unwrap()).to_owned())
        .collect();
    assert!(row.contains("u unblocks"), "{row}");
}

#[test]
fn everything_written_on_a_desk_is_readable() {
    for (name, desk) in DESKS {
        for (ink, paper) in [
            (desk.text, desk.front),
            (desk.dim, desk.front),
            (desk.state, desk.front),
            desk.plate,
        ] {
            let contrast = contrast(ink, paper);
            assert!(contrast >= 4.5, "{name}: {ink:06x} has {contrast:.1}");
        }
    }
}

#[test]
fn every_decoration_moves_and_stays_on_its_spot() {
    let start = decorations(0);
    let later: Vec<_> = (1..60).map(decorations).collect();
    for (index, (name, still)) in start.iter().enumerate() {
        let moves = later.iter().filter(|shown| &shown[index].1 != still);
        assert!(moves.count() > 5, "{name} stands still");
    }
    // Drawn far from the edges, nothing leaves the box it was given.
    let outside = |size: (i32, i32), draw: &dyn Fn(&mut Stage, u64)| {
        for tick in 0..100 {
            let hall = (size.0 + 20, size.1 + 10);
            let mut stage = blank_stage(hall);
            draw(&mut stage, tick);
            for y in 0..hall.1 * 4 {
                for x in 0..hall.0 * 2 {
                    let inside =
                        (20..20 + size.0 * 2).contains(&x) && (20..20 + size.1 * 4).contains(&y);
                    if !inside && stage.back.get(x as usize, y as usize).is_some() {
                        return Some((tick, x - 20, y - 20));
                    }
                }
            }
        }
        None
    };
    for scene in Scene::ALL {
        let left = outside(Scene::SIZE, &|stage, tick| {
            scene.draw(stage, (20, 20), tick)
        });
        assert_eq!(left, None, "{scene:?}");
    }
    for corner in Corner::ALL {
        let left = outside(Corner::SIZE, &|stage, tick| {
            corner.draw(stage, (20, 20), tick)
        });
        assert_eq!(left, None, "{corner:?}");
    }
}

#[test]
fn decoration_is_sparse_keeps_its_distance_and_differs_between_sessions() {
    let theme = office();
    let mut sessions = std::collections::HashSet::new();
    for (session, viewport) in ["alpha", "beta", "gamma"]
        .into_iter()
        .flat_map(|session| VIEWPORTS.map(|viewport| (session, viewport)))
    {
        let mut view = team();
        view.session_branch = Some(session.into());
        let graph = graph(&view, viewport);
        let room = |tick| Room::new(&graph, &view, &theme, tick, "").decoration();
        let shown = room(0);
        assert_eq!(shown, room(500));
        let desks: Vec<_> = graph.nodes.iter().filter(|node| node.visible).collect();
        let count = shown.scenes.len() + shown.corners.len() + shown.passers.len();
        assert!(count <= desks.len(), "{viewport:?}: {shown:?}");
        let areas = shown.scenes.iter().map(|(_, at)| (*at, Scene::SIZE));
        let areas = areas.chain(shown.corners.iter().map(|(_, at)| (*at, Corner::SIZE)));
        for area in areas {
            for desk in &desks {
                let at = (i32::from(desk.x), i32::from(desk.y));
                let size = (i32::from(desk.width), i32::from(desk.height));
                assert!(!overlap(area, (at, size)), "{viewport:?} {}", desk.key);
            }
        }
        if viewport == (240, 80) {
            sessions.insert(format!("{shown:?}"));
        }
    }
    assert_eq!(sessions.len(), 3);
}

#[test]
fn only_the_selected_desk_has_a_frame() {
    let view = team();
    let (graph, stage) = stage(&view, (118, 44), "worker:map", 0);
    for node in graph.nodes.iter().filter(|node| node.visible) {
        let corner = (
            usize::from(node.x) * 2 - 1,
            usize::from(node.y + node.height) * 4 - 1,
        );
        let framed = stage.back.get(corner.0, corner.1) == Some(colors::TEXT);
        assert_eq!(framed, node.key == "worker:map", "{}", node.key);
    }
    // An open card carries the selection itself: no desk is marked then.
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
    open.render_with(
        &view,
        &mut canvas,
        Relations::default(),
        "worker:map",
        &office(),
        0,
    );
    let pointer = office().glyphs().pointer;
    for node in open.nodes.iter().filter(|node| node.visible) {
        if node.key != "worker:map" {
            let at = canvas.cell(node.x, node.y + node.height - 2).unwrap();
            assert_ne!(Canvas::glyph(at), pointer, "{}", node.key);
        }
    }
    // And a mark beside the plate, for whoever cannot see it change color.
    let title = "Zażółć 東京 👩‍💻 office";
    let mut named = team();
    named.tasks[1].title = title.into();
    for selected in ["worker:office", "worker:map"] {
        let (state, shown) = front(&named, selected);
        let marked = state.starts_with(pointer);
        assert_eq!(marked, selected == "worker:office", "{state}");
        // Wide cells are followed by a blank one.
        assert!(shown.replace(' ', "").contains("東京👩‍💻office"), "{shown}");
    }
}

#[test]
fn a_selected_desk_covers_no_line_beside_or_below_it() {
    let view = team();
    for (viewport, key) in [((54, 24), "worker:map"), ((118, 44), "worker:map")] {
        let (graph, stage) = stage(&view, viewport, key, 0);
        let node = graph.node(key).unwrap();
        let below = usize::from(node.y + node.height);
        for column in usize::from(node.x) - 1..=usize::from(node.right()) {
            assert!(
                !stage.front.is_painted((column, below)),
                "{viewport:?}: column {column} below the desk"
            );
            let row =
                (below * 4..below * 4 + 4).flat_map(|y| [(column * 2, y), (column * 2 + 1, y)]);
            for (x, y) in row {
                assert_ne!(
                    stage.back.get(x, y),
                    Some(colors::TEXT),
                    "{viewport:?}: the outline leaves the desk at {x},{y}"
                );
            }
        }
        for row in usize::from(node.y)..below {
            for column in [usize::from(node.x) - 1, usize::from(node.right())] {
                assert!(
                    !stage.front.is_painted((column, row)),
                    "{viewport:?}: {column},{row}"
                );
            }
        }
    }
}

#[test]
fn a_bubble_the_scroll_cuts_is_not_said_at_all() {
    let view = team();
    let viewport = (118, 44);
    let graph = graph(&view, viewport);
    let node = graph.node("worker:office").unwrap();
    let top = node.y + 1;
    let said = |tick: u64, origin: u16, height: u16, row: u16| {
        let mut canvas = Canvas::new_window(0, origin, viewport.0, height);
        graph.render_with(
            &view,
            &mut canvas,
            Relations::default(),
            ORCHESTRATOR,
            &office(),
            tick,
        );
        (node.x + BUBBLE_X as u16..node.right()).any(|x| {
            canvas
                .cell(x, row)
                .is_some_and(|cell| Canvas::glyph(cell).chars().any(char::is_alphabetic))
        })
    };
    // A minute at which the developer needs a second line.
    let tick = (0..200)
        .map(|turn| turn * TICKS_PER_QUIP)
        .find(|&tick| said(tick, 0, 44, top + 1))
        .unwrap();
    assert!(said(tick, top, 20, top), "whole at the top edge");
    assert!(!said(tick, top + 1, 20, top + 1), "its first line cut off");
    assert!(!said(tick, 0, top + 1, top), "its last line cut off");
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
                let desks =
                    theme.with_office(true).office_cards() && super::fits(app.graph_viewport);
                assert_eq!(graph.office, desks, "{case}");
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
fn a_desk_needs_exactly_the_smallest_office_viewport() {
    let view = team();
    for (viewport, desks) in [((53, 14), false), ((54, 13), false), ((54, 14), true)] {
        assert_eq!(graph(&view, viewport).office, desks, "{viewport:?}");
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
fn dependencies_reach_their_desk_beside_the_bubble_and_cross_no_desk() {
    for view in tangled() {
        for viewport in VIEWPORTS {
            let graph = graph(&view, viewport);
            let mut arrows = 0;
            for edge in graph.edges.iter().filter(|edge| edge.kind == Kind::Depends) {
                // The first desk of the unit the line leads to.
                let Some(desk) = graph.node(&edge.to) else {
                    continue;
                };
                let path = edge.path.as_ref().unwrap();
                let &(x, y) = path.last().unwrap();
                let case = format!("{viewport:?} {} -> {}", edge.from, edge.to);
                assert_eq!((x, y + 1), (desk.x + PORT_X, desk.y), "{case}");
                assert!(i32::from(x - desk.x) < BUBBLE_X, "{case}");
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
    // A chain is one straight line from desk to desk.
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
fn a_resize_and_back_returns_to_the_same_view_of_the_same_desk() {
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
    // State and animation updates move no desk.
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
fn poses_and_desk_things_stay_within_their_space_in_every_frame() {
    use super::desk::{GADGETS_X, things};
    use super::gadgets::Gadget;
    use super::pixmap::Pixmap;
    let (columns, rows) = (60, 12);
    let reach = |picture: &Pixmap| {
        (0..rows * 4)
            .flat_map(|y| (0..columns * 2).map(move |x| (x, y)))
            .filter(|&(x, y)| picture.get(x, y).is_some())
            .collect::<Vec<_>>()
    };
    let (left, base) = (20, furniture::DESK);
    let bubble_headroom = 16;
    for gadget in Gadget::ALL {
        for (frame, awake) in (0..24).flat_map(|frame| [(frame, true), (frame, false)]) {
            let mut picture = Pixmap::new(columns, rows);
            gadget.draw(&mut picture, (left, base), frame, awake);
            for (x, y) in reach(&picture) {
                assert!(
                    (left..left + gadget.width()).contains(&(x as i32))
                        && (base - bubble_headroom..base).contains(&(y as i32)),
                    "{gadget:?} frame {frame} leaves its place or the room under a bubble at {x},{y}"
                );
            }
        }
    }
    for (seed, live) in (0..200).flat_map(|seed| [(seed, true), (seed, false)]) {
        for (gadget, x) in things(seed, i32::from(MAX_DESK_WIDTH) * 2, live) {
            assert_eq!(x % 2, 0, "{gadget:?} of seed {seed} straddles its cells");
        }
    }
    for pose in [
        Pose::Typing,
        Pose::Reading,
        Pose::Searching,
        Pose::Watching,
        Pose::Browsing,
        Pose::Noting,
        Pose::Phoning,
        Pose::Thinking,
        Pose::HandUp,
        Pose::Panicking,
        Pose::Sipping,
        Pose::Sleeping,
        Pose::Laughing,
        Pose::Yelling,
        Pose::Video,
    ] {
        for (seed, frame) in (0..12).flat_map(|seed| (0..24).map(move |frame| (seed, frame))) {
            let mut picture = Pixmap::new(columns, rows);
            people::seated(&mut picture, Job::Developer, pose, seed, frame);
            furniture::emote(&mut picture, pose, frame);
            for (x, y) in reach(&picture) {
                assert!(
                    (x as i32) < GADGETS_X,
                    "{pose:?} seed {seed} frame {frame} reaches the desk things at {x},{y}"
                );
            }
        }
    }
}
