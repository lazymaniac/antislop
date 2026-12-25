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
