use super::*;

const SCOPE: &str = "# Night office\n\n## Goal\n\nThe graph looks like an **office** at night. \
Whoever works there tells what for.\n\n## In scope\n\n- Lamps\n";

/// The team with a scope and a plan that tells what each task is for.
fn planned() -> View {
    let mut view = View::default();
    let task = |id: &str, title: &str, section: &str, summary: &str, deps: &[&str]| {
        json!({"id": id, "title": title, "goal": "Technical details.", "kind": "implementation",
            "section": section, "summary": summary, "depends_on": deps, "change_kind": "code"})
    };
    let gate = json!({"id": "quality", "title": "Quality of all", "goal": "g",
        "kind": "code_quality", "summary": "Checks the whole.", "quality_gate": true,
        "depends_on": ["map", "office", "lamps"], "change_kind": "none"});
    view.apply(
        &json!({"seq": 1, "kind": "plan_proposed", "plan_id": "p", "payload": {
        "scope": {"summary": SCOPE},
        "tasks": [
            task("map", "Map of the rooms", "Rooms",
                "We know where every room is. The walls are drawn after it.", &[]),
            task("office", "Draw the rooms", "Rooms",
                "Every room has walls and a door. Lamps need a wall to hang on.", &["map"]),
            task("lamps", "Hang the lamps", "Light", "It is not dark any more.", &["map", "office"]),
            task("glow", "Let them glow", "Light", "The lamps flicker.", &["lamps"]),
            gate,
        ]}}),
    );
    view.plan = Some("p".into());
    view
}

fn pages(view: &View, key: &str) -> Vec<String> {
    with_brief(view, key, |brief| {
        let pages = story::pages(brief).into_iter();
        pages.map(|page| page.join(" / ")).collect()
    })
}

/// The reviewer of the task `office` ends round `round` with `rejected`.
fn review(view: &mut View, round: u64, rejected: Option<&str>) {
    let mut apply = |kind: &str, payload: serde_json::Value| {
        view.apply(&json!({"seq": 60 + round, "kind": kind, "plan_id": "p",
            "turn_id": format!("r{round}"), "payload": payload}));
    };
    apply(
        "task",
        json!({"id": "office", "task": "uuid", "status": "reviewing", "round": round}),
    );
    apply(
        "turn_started",
        json!({"role": "reviewer:office", "provider": "claude"}),
    );
    let findings: Vec<_> = rejected
        .iter()
        .map(|issue| json!({"id": "f", "check": "C1", "severity": "high", "issue": issue}))
        .collect();
    let verdict = json!({"type": "review", "report": "r",
        "verdict": {"approved": rejected.is_none(), "findings": findings}});
    apply("agent_final", json!({"text": verdict.to_string()}));
    let status = if rejected.is_some() { "issue" } else { "ok" };
    apply(
        "check",
        json!({"id": "office", "task": "uuid", "round": round, "check": "C1", "status": status}),
    );
}

#[test]
fn a_story_goes_from_the_part_and_its_reason_to_what_was_there_before() {
    let mut view = planned();
    let part = "This is my part: / Every room has walls and a door. Lamps need a wall to hang on.";
    // What nobody finished yet is no basis.
    assert_eq!(pages(&view, "worker:office"), [part]);
    set(&mut view, "map", "approved", false);
    set(&mut view, "office", "working", true);
    let basis = "I build on what was ready before me: / \
        Map of the rooms: We know where every room is.";
    assert_eq!(pages(&view, "worker:office"), [part, basis]);
    // A plan that gives no reason leaves who waits for the task.
    let reason = "This is my part: / It is not dark any more. / \
        “Let them glow” cannot start without it.";
    assert_eq!(pages(&view, "worker:lamps")[0], reason);
    let gate = "This is my part: / Checks the whole. / \
        Every part was checked on its own. Together they can still go wrong.";
    assert_eq!(pages(&view, "worker:quality")[0], gate);
}

#[test]
fn a_story_tells_what_the_review_changed_once_it_holds() {
    let mut view = planned();
    set(&mut view, "map", "approved", false);
    let issue = "The door opens into the wall. Turn it around.";
    review(&mut view, 1, Some(issue));
    set(&mut view, "office", "working", true);
    // What does not hold yet is about now, and not told as past.
    assert!(
        !pages(&view, "worker:office")
            .join("\n")
            .contains("door opens")
    );
    review(&mut view, 2, None);
    let told = pages(&view, "worker:office");
    assert!(
        told.last().unwrap().ends_with(
            "sent it back for this, and it is right now: / The door opens into the wall."
        )
    );
}

#[test]
fn a_finished_part_tells_what_it_brought_and_who_builds_on_it() {
    let mut view = planned();
    let summary = "You can walk through every room now.\nMind the step.\n\n\
        `Room::new(size)` in rooms.rs draws one.";
    let text = json!({"type": "completed", "summary": summary, "report": "r"}).to_string();
    for (kind, payload) in [
        (
            "turn_started",
            json!({"role": "worker:office", "provider": "claude"}),
        ),
        ("agent_final", json!({"text": text})),
        (
            "turn_finished",
            json!({"role": "worker:office", "status": "done"}),
        ),
        (
            "task",
            json!({"id": "office", "task": "uuid", "status": "approved", "round": 1,
            "feedback": {"round": 1, "effect": "You can walk through every room now."}}),
        ),
    ] {
        view.apply(
            &json!({"seq": 7, "kind": kind, "plan_id": "p", "turn_id": "w", "payload": payload}),
        );
    }
    // Nothing of what is meant for the next worker.
    assert_eq!(
        says(&view, "worker:office"),
        "You can walk through every room now. Mind the step. / “Hang the lamps” builds on it."
    );
}

#[test]
fn the_lead_tells_the_goal_the_way_there_and_what_is_ready() {
    let mut view = planned();
    set(&mut view, "map", "approved", false);
    let told = pages(&view, ORCHESTRATOR);
    assert!(told[0].starts_with("This is what we want to reach: / The graph looks"));
    assert_eq!(
        told[1],
        "4 tasks lead there: / - Rooms: 2 tasks, 1 done / - Light: 2 tasks"
    );
    assert_eq!(
        told[2],
        "This is what we have by now: / Map of the rooms: We know where every room is."
    );
}

#[test]
fn only_those_who_lead_the_session_tell_what_it_is_about() {
    let mut view = planned();
    // Also a task may be about planning; whoever has it leads nothing.
    view.tasks[0].kind = "planning".into();
    let started = |role: &str| {
        json!({"seq": 9, "kind": "turn_started", "turn_id": role,
            "payload": {"role": role, "provider": "claude"}})
    };
    let goal = "The graph looks like an office at night. Whoever works there tells what for.";
    for (role, tells) in [
        (crate::lean::PLANNER, true),
        (PLAN_REVIEWER, false),
        (AUDITOR, false),
        ("worker:map", false),
        ("worker:office", false),
        ("reviewer:office", false),
        ("worker:quality", false),
    ] {
        view.apply(&started(role));
        let told = pages(&view, role).join("\n");
        assert_eq!(told.contains(goal), tells, "{role}: {told}");
        // The others begin with their own part, whoever has one.
        let begins = told.is_empty() || told.starts_with("This is ");
        assert!(begins, "{role}: {told}");
        let finished = json!({"seq": 10, "kind": "turn_finished", "turn_id": role,
            "payload": {"role": role, "status": "done"}});
        view.apply(&finished);
    }
    assert!(pages(&view, ORCHESTRATOR)[0].ends_with(goal));
}

#[test]
fn where_much_comes_together_it_is_told_in_pages_and_then_by_name() {
    let many = |count: usize| {
        let mut view = View::default();
        let mut tasks: Vec<_> = (0..count)
            .map(|index| {
                json!({"id": format!("t{index}"), "title": format!("Part {index}"), "goal": "g",
                    "summary": "It is there.", "kind": "implementation", "change_kind": "code"})
            })
            .collect();
        let all: Vec<_> = (0..count).map(|index| format!("t{index}")).collect();
        tasks.push(
            json!({"id": "all", "title": "All", "goal": "g", "summary": "It is one.",
            "kind": "implementation", "change_kind": "code", "depends_on": all}),
        );
        view.apply(&json!({"seq": 1, "kind": "plan_proposed", "plan_id": "p",
            "payload": {"tasks": tasks}}));
        for id in all {
            set(&mut view, &id, "approved", false);
        }
        pages(&view, "worker:all")
    };
    let told = many(4);
    assert!(told[1].ends_with("- Part 2: It is there."), "{told:?}");
    assert_eq!(told[2], "And on this: / Part 3: It is there.");
    let told = many(7);
    assert_eq!(
        told[1],
        "7 parts are ready, and here they meet: / - Part 0 / - Part 1 / - Part 2 / and 4 more"
    );
}

#[test]
fn only_the_room_in_focus_shows_a_page_and_every_page_fits_its_bubble() {
    let mut view = planned();
    set(&mut view, "map", "approved", false);
    set(&mut view, "office", "working", true);
    let key = "worker:office";
    let viewport = (150, 60);
    let shown = |page| {
        let graph = focused(&view, viewport, key);
        let mut canvas = Canvas::new_window(0, 0, viewport.0, viewport.1.max(graph.height));
        let focus = InFocus { card: key, page };
        graph.render_with(
            &view,
            &mut canvas,
            Relations::default(),
            focus,
            &office(),
            0,
        );
        canvas.lines().join("\n")
    };
    let count = pages(&view, key).len() + 1;
    for (page, words) in ["This is my part", "I build on"].iter().enumerate() {
        let screen = shown(Some(page));
        assert!(screen.contains(words), "{page}: {screen}");
        assert!(
            screen.contains(&format!("{}/{count}   [.] next", page + 1)),
            "{screen}"
        );
        assert_eq!(screen.contains("[,] back"), page > 0);
    }
    // The last page is about now, however far one turned.
    let last = format!("{count}/{count}   [.] start over");
    assert!(shown(Some(count - 1)).contains(&last) && shown(Some(99)).contains(&last));
    assert!(!shown(None).contains("[.]"));
}
