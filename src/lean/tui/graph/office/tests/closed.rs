//! Floors where nothing goes on, what opens them, and what just happened.

use super::super::building::is_closed;
use super::*;
use crate::lean::store::now_ms;

const VIEWPORT: (u16, u16) = (118, 44);

/// Who of the plan has an open room while `selected` is in focus.
fn open(view: &View, selected: &str, toggled: &[&str]) -> Vec<String> {
    let scope = Scope {
        office: true,
        focus: Some(selected.to_owned()),
        ..Scope::default()
    };
    let graph = Graph::new_with_viewport(
        view,
        &scope,
        &toggled.iter().map(|id| (*id).to_owned()).collect(),
        GroupingMode::Dependency,
        Some(VIEWPORT),
    );
    let tasks = graph.nodes.iter().filter(|node| node.visible);
    tasks
        .filter(|node| !is_closed(node.height))
        .filter_map(|node| Some(node.key.strip_prefix("worker:")?.to_owned()))
        .collect()
}

/// The task `id` gets to `status` in `round`, `ago` milliseconds ago.
fn goes(view: &mut View, id: &str, (status, round): (&str, u64), ago: i64) {
    view.apply(
        &json!({"seq": 9, "kind": "task", "plan_id": "p", "created_ms": now_ms() - ago,
        "payload": {"id": id, "task": format!("uuid-{id}"), "status": status, "round": round}}),
    );
}

/// The reviewer of the task `id` settles a check.
fn judges(view: &mut View, id: &str, round: u64, check: &str, status: &str) {
    view.apply(
        &json!({"seq": 9, "kind": "check", "plan_id": "p", "payload": {
        "id": id, "task": format!("uuid-{id}"), "round": round, "check": check,
        "status": status}}),
    );
}

#[test]
fn a_floor_is_closed_where_nothing_goes_on_and_opens_for_whoever_looks() {
    let mut view = team();
    // Who works and who failed share a floor; done and queued ones rest.
    assert_eq!(open(&view, ORCHESTRATOR, &[]), ["office", "checks"]);
    assert_eq!(open(&view, "worker:map", &[]), ["map", "office", "checks"]);
    // The reviewer is in the same room.
    let reviewer = view.agents["worker:office"].clone();
    let running = false;
    let reviewer = Agent {
        running,
        ..reviewer
    };
    view.agents.insert("reviewer:map".into(), reviewer);
    let looks = open(&view, "reviewer:map", &[]);
    assert_eq!(looks, ["map", "office", "checks"]);
    // The user can pin a room open, or close one while people work in it.
    let pinned = open(&view, ORCHESTRATOR, &["map"]);
    assert_eq!(pinned, ["map", "office", "checks"]);
    view.tasks[2].status = "queued".into();
    assert_eq!(open(&view, ORCHESTRATOR, &["office"]), [""; 0]);
    assert_eq!(open(&view, "worker:office", &["office"]), [""; 0]);
    // Whoever needs the user is seen in any case.
    ask(&mut view);
    let asks = open(&view, ORCHESTRATOR, &["office"]);
    assert_eq!(asks, ["office", "checks"]);
}

#[test]
fn who_works_but_is_held_up_is_not_behind_closed_windows() {
    let mut view = team();
    view.tasks[2].status = "queued".into();
    for (status, paused) in [("waiting", false), ("working", true)] {
        view.tasks[1].status = status.into();
        view.paused = paused;
        view.agents.get_mut("worker:office").unwrap().running = paused;
        let shown = open(&view, ORCHESTRATOR, &[]);
        assert_eq!(shown, ["office", "checks"], "{status}");
    }
}

#[test]
fn an_approval_keeps_the_room_open_until_the_cheers_are_over() {
    let mut view = team();
    view.tasks[2].status = "queued".into();
    goes(&mut view, "office", ("reviewing", 2), 9_000);
    goes(&mut view, "office", ("approved", 2), 500);
    view.agents.get_mut("worker:office").unwrap().running = false;
    assert_eq!(open(&view, ORCHESTRATOR, &[]), ["office", "checks"]);
    // The layout is not kept for longer than that.
    let left = view.moment_ends_in().unwrap().as_millis() as i64;
    assert!((1..=Moment::LASTS_MS - 500).contains(&left), "{left}");
    // What happened before the screen was opened is history.
    let mut later = team();
    later.tasks[2].status = "queued".into();
    goes(&mut later, "office", ("reviewing", 2), 90_000);
    goes(&mut later, "office", ("approved", 2), 60_000);
    later.agents.get_mut("worker:office").unwrap().running = false;
    assert_eq!(open(&later, ORCHESTRATOR, &[]), [""; 0]);
    assert_eq!(later.moment_ends_in(), None);
}

#[test]
fn whoever_gets_the_work_back_says_what_it_is_about() {
    let mut view = team();
    let said = |view: &View| {
        let units = crate::lean::tui::work_units::WorkUnits::new(view);
        let unit = units.for_stage("worker:office").unwrap();
        talk::lines(&Brief::new(view, unit)).concat().join(" ")
    };
    goes(&mut view, "office", ("reviewing", 2), 20_000);
    judges(&mut view, "office", 2, "C1", "issue");
    judges(&mut view, "office", 2, "C2", "issue");
    goes(&mut view, "office", ("working", 3), 100);
    assert_eq!(said(&view), "These came back to me: C1, C2");
    goes(&mut view, "office", ("reviewing", 3), 90);
    judges(&mut view, "office", 3, "C1", "ok");
    judges(&mut view, "office", 3, "C2", "issue");
    goes(&mut view, "office", ("working", 4), 80);
    assert_eq!(said(&view), "Back again, for the 2nd time: check C2");
    let ordinals = [1, 2, 3, 4, 11, 12, 13, 21, 112].map(talk::ordinal);
    let expected = [
        "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "112th",
    ];
    assert_eq!(ordinals, expected);
}

#[test]
fn a_closed_room_says_in_one_row_what_became_of_it_or_what_comes_first() {
    let mut view = team();
    view.tasks[2].status = "queued".into();
    view.tasks[2].obligations = None;
    let row = |view: &View, key: &str| {
        let graph = graph(view, VIEWPORT);
        let node = graph.node(key).unwrap();
        assert!(is_closed(node.height), "{key}");
        let mut canvas = Canvas::new(graph.width, graph.height);
        let relations = Relations::default();
        graph.render_with(view, &mut canvas, relations, ORCHESTRATOR, &office(), 0);
        let row = node.y + node.height - 1;
        let mut shown = String::new();
        for x in node.x..node.right() {
            shown += Canvas::glyph(canvas.cell(x, row).unwrap());
        }
        shown
    };
    let docs = row(&view, "worker:docs");
    assert!(docs.contains("Describe the look"), "{docs}");
    assert!(docs.trim_end().ends_with("after office +1"), "{docs}");
    let map = row(&view, "worker:map");
    assert!(map.contains("✓ Map the module"), "{map}");
    // Nothing waits any more where the user said no.
    view.tasks[3].status = "cancelled".into();
    let docs = row(&view, "worker:docs");
    assert!(docs.trim_end().ends_with("cancelled"), "{docs}");
    let units = crate::lean::tui::work_units::WorkUnits::new(&view);
    let brief = Brief::new(&view, units.for_stage("worker:docs").unwrap());
    let said = talk::lines(&brief).concat().join(" ");
    assert_eq!(said, "Nobody needs this any more.");
}

#[test]
fn everybody_celebrates_once_the_plan_is_done() {
    let mut view = team();
    for task in &mut view.tasks {
        task.status = "approved".into();
    }
    for agent in view.agents.values_mut() {
        agent.running = false;
    }
    let shown = |view: &View| {
        let graph = graph(view, VIEWPORT);
        let canvas = Canvas::new(graph.width, graph.height);
        let relations = Relations::default();
        let art = Room::new(&graph, view, &office(), 0, ORCHESTRATOR)
            .stage(&canvas, relations)
            .art;
        let node = graph.node("worker:map").unwrap();
        // The windows of a closed room are lit.
        let windows = (0..i32::from(node.width) * 2)
            .filter_map(|x| art.get(i32::from(node.x) * 2 + x, i32::from(node.y) * 4 + 5));
        windows
            .map(|color| (color >> 16) + ((color >> 8) & 0xff) + (color & 0xff))
            .sum::<u32>()
    };
    let party = shown(&view);
    view.tasks[3].status = "queued".into();
    let evening = shown(&view);
    assert!(party > evening * 5 / 4, "{party} {evening}");
}
