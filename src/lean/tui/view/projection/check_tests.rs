use super::*;
use serde_json::json;

fn view() -> View {
    let mut view = View {
        plan: Some("p".into()),
        ..View::default()
    };
    view.tasks.push(TaskRow {
        id: "t1".into(),
        status: "working".into(),
        round: 1,
        ..TaskRow::default()
    });
    view
}

fn event(seq: u64, kind: &str, plan: &str, payload: Value) -> Value {
    json!({"seq": seq, "kind": kind, "plan_id": plan, "created_ms": 7, "payload": payload})
}

fn running() -> Value {
    json!({"id":"t1","task":"uuid","state":"running","command":"make\u{1b}[31m test",
        "position":1,"total":2,"at_base":false})
}

#[test]
fn a_check_shows_until_it_finishes_or_its_task_stops_working() {
    let mut view = view();
    view.apply(&event(1, "project_check", "other", running()));
    assert_eq!(view.tasks[0].check, None, "a replaced plan stays silent");
    view.apply(&event(2, "project_check", "p", running()));
    let check = view.tasks[0].check.clone().unwrap();
    assert_eq!(check.since_ms, Some(7));
    let CheckStep::Running { command, .. } = check.step else {
        panic!("a running step");
    };
    assert!(!command.contains('\u{1b}'), "{command}");
    view.apply(&event(
        3,
        "project_check",
        "p",
        json!({"id":"t1","state":"finished"}),
    ));
    assert_eq!(view.tasks[0].check, None);

    // A daemon that stops mid-check never reports the end; the task does.
    view.apply(&event(4, "project_check", "p", running()));
    view.apply(&event(
        5,
        "task",
        "p",
        json!({"id":"t1","task":"uuid","status":"queued","round":1}),
    ));
    assert_eq!(view.tasks[0].check, None);
}

#[test]
fn the_results_of_a_review_stay_while_the_next_round_repairs_them() {
    let mut view = view();
    view.apply(&event(
        1,
        "task",
        "p",
        json!({"id":"t1","task":"uuid","status":"reviewing","round":1}),
    ));
    let check = |seq, round, id: &str, status: Option<&str>| {
        let state = status.map_or("checking", |_| "settled");
        let payload = json!({"task":"uuid","id":"t1","round":round,"check":id,
            "state":state,"status":status});
        event(seq, "check", "p", payload)
    };
    view.apply(&check(2, 1, "C1", Some("ok")));
    view.apply(&check(3, 1, "C2", None));
    assert_eq!(view.review_checks["t1"].current(), Some("C2"));
    view.apply(&check(4, 1, "C2", Some("ISSUE")));
    let checks = &view.review_checks["t1"];
    assert_eq!((checks.ok(), checks.known), (1, 2));
    assert_eq!(checks.rejected().collect::<Vec<_>>(), ["C2"]);

    view.apply(&check(5, 2, "C1", Some("ok")));
    view.apply(&check(6, 1, "C2", Some("ok")));
    let checks = &view.review_checks["t1"];
    assert_eq!((checks.round, checks.ok(), checks.known), (2, 1, 2));
}
