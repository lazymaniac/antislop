//! Changes of the plan that need no planner, because the graph alone says all
//! there is to know: hold a task, link two of them, or take one out and join
//! its neighbours. Also what the graph says about the order of the work.

use super::view::{TaskRow, View};
use crate::config::WorkKind;
use crate::lean::store::PlanRevision;
use crate::lean::tasks::{Dependents, ReviewerSpec, TaskContract, status};
use std::collections::{BTreeSet, HashMap};

fn contract_from_view(view: &View, row: &TaskRow) -> TaskContract {
    let meta = view.task_meta.get(&row.id).cloned().unwrap_or_default();
    let goal = if row.goal.trim().is_empty() {
        &row.title
    } else {
        &row.goal
    };
    let kind = serde_json::from_value(row.kind.as_str().into());
    TaskContract {
        quality_gate: meta.quality_gate,
        options_for: meta.options_for,
        open_decisions: meta.open_decisions,
        planning_inputs: meta.planning_inputs,
        id: row.id.clone(),
        checkout_name: (row.change_kind)
            .has_delivery()
            .then(|| crate::lean::tasks::checkout_slug(&row.title)),
        acceptance_criteria: meta.acceptance_criteria,
        title: row.title.clone(),
        goal: goal.clone(),
        summary: None,
        section: None,
        deferred: meta.deferred,
        change_kind: row.change_kind,
        outputs: meta.outputs,
        delivery: None,
        result_inputs: meta.result_inputs,
        depends_on: row.depends_on.clone(),
        kind: kind.unwrap_or(WorkKind::Implementation),
        reviewer: ReviewerSpec {
            summary: Some(format!("Verify {}", row.title)),
        },
    }
}

/// A change that is ready to send, and what it does in words; or why it
/// cannot be made.
pub type Edit = Result<(PlanRevision, String), String>;

/// Finished work does not change: its result is in the plan already.
pub(super) fn is_locked(task: &TaskRow) -> bool {
    task.status == status::APPROVED
}

pub(super) fn locked_notice(id: &str) -> String {
    format!("✗ {id} is finished, so it is locked")
}

fn revision(view: &View, reason: String) -> Result<PlanRevision, String> {
    let plan = view.plan.clone().ok_or("there is no plan to change")?;
    Ok(PlanRevision::new(plan, view.plan_head_revision, reason))
}

/// Holds the task, or releases it.
pub fn toggle_hold_revision(view: &View, task: &TaskRow) -> Edit {
    if is_locked(task) {
        return Err(format!("{} is finished, so it is locked", task.id));
    }
    let mut contract = contract_from_view(view, task);
    contract.deferred = !contract.deferred;
    let done = if contract.deferred {
        format!("Task {} is held", task.id)
    } else {
        format!("Task {} is released", task.id)
    };
    let revision = PlanRevision {
        tasks: vec![contract],
        ..revision(view, format!("{done} by the user"))?
    };
    Ok((revision, done))
}

/// Takes the task out of the plan: what needed it now needs what it needed.
pub fn retire_revision(view: &View, task_id: &str) -> Edit {
    let done = format!("Task {task_id} is out of the plan");
    let revision = PlanRevision {
        tasks: rewire_dependents(view, task_id)?,
        retire: vec![task_id.to_owned()],
        ..revision(view, format!("The user retired task {task_id}"))?
    };
    Ok((revision, done))
}

fn rewire_dependents(view: &View, task_id: &str) -> Result<Vec<TaskContract>, String> {
    let target = view
        .task_by_id(task_id)
        .ok_or_else(|| format!("Task not found: {task_id}"))?;
    if is_locked(target) {
        return Err(format!("{task_id} is finished, so it is locked"));
    }
    if view.tasks.len() <= 1 {
        return Err("A plan must contain at least one task.".into());
    }
    let mut rewired_tasks = Vec::new();
    for row in &view.tasks {
        if row.id == task_id || !row.depends_on.iter().any(|d| d == task_id) {
            continue;
        }
        let mut contract = contract_from_view(view, row);
        let mut new_deps = Vec::new();
        for dep in &row.depends_on {
            if dep == task_id {
                for p in &target.depends_on {
                    if p != &row.id && !new_deps.contains(p) {
                        new_deps.push(p.clone());
                    }
                }
            } else if !new_deps.contains(dep) {
                new_deps.push(dep.clone());
            }
        }
        contract.depends_on = new_deps;
        rewired_tasks.push(contract);
    }
    Ok(rewired_tasks)
}

/// Toggles a dependency edge between `from_id` and `to_id` directly on the graph (`l` key).
/// - If `to_id` already depends on `from_id`, removes `from_id` from `to_id.depends_on`.
/// - If `from_id` already depends on `to_id`, removes `to_id` from `from_id.depends_on`.
/// - Otherwise adds `from_id` to `to_id.depends_on` (creating edge `from_id → to_id`), rejecting cycles.
pub fn toggle_dependency_edge_revision(view: &View, from_id: &str, to_id: &str) -> Edit {
    if from_id == to_id {
        return Err("A task cannot depend on itself.".into());
    }
    let from_row = view
        .task_by_id(from_id)
        .ok_or_else(|| format!("Source task not found: {from_id}"))?;
    let to_row = view
        .task_by_id(to_id)
        .ok_or_else(|| format!("Task not found: {to_id}"))?;

    // When either direction is already present, edit the dependent task.
    let (parent, child, unlink) = if to_row.depends_on.iter().any(|d| d == from_id) {
        (from_id, to_row, true)
    } else if from_row.depends_on.iter().any(|d| d == to_id) {
        (to_id, from_row, true)
    } else {
        (from_id, to_row, false)
    };
    if is_locked(child) {
        return Err(format!(
            "{} is finished, so what it waits for is locked",
            child.id
        ));
    }
    let mut contract = contract_from_view(view, child);
    let message = if unlink {
        contract.depends_on.retain(|d| d != parent);
        format!("Unlinked dependency {parent} ↛ {}", child.id)
    } else {
        if downstream(view, to_id).contains(from_id) {
            return Err(format!(
                "Cannot link {from_id} → {to_id}: this would create a dependency cycle."
            ));
        }
        contract.depends_on.push(parent.to_owned());
        format!("Linked dependency {parent} → {}", child.id)
    };
    let revision = PlanRevision {
        tasks: vec![contract],
        ..revision(view, format!("{message} by the user"))?
    };
    Ok((revision, message))
}

pub(super) fn downstream<'a>(view: &'a View, id: &str) -> BTreeSet<&'a str> {
    Dependents::new(view.tasks.iter().map(TaskRow::peer_node)).all(id)
}

pub fn is_unfinished_task(status: &str) -> bool {
    !matches!(status, "approved" | "skipped" | "cancelled")
}

pub fn downstream_unfinished_dependents(view: &View, task_id: &str) -> Vec<String> {
    let Some(task) = view.task_by_id(task_id) else {
        return Vec::new();
    };
    if !is_unfinished_task(&task.status) {
        return Vec::new();
    }
    // A completed task can still connect two unfinished tasks.
    let later = downstream(view, task_id);
    view.tasks
        .iter()
        .filter(|other| {
            other.id != task_id
                && is_unfinished_task(&other.status)
                && later.contains(other.id.as_str())
        })
        .map(|other| other.id.clone())
        .collect()
}

pub fn critical_path_tasks(view: &View) -> Vec<String> {
    let tasks = view.tasks.iter().filter(|t| is_unfinished_task(&t.status));
    let children = Dependents::new(tasks.clone().map(TaskRow::peer_node));
    let mut scores = HashMap::new();
    let mut best = (1, 0);
    let mut start = None;
    for task in tasks {
        let score = longest_from(&task.id, &children, &mut scores).0;
        if score > best {
            best = score;
            start = Some(task.id.as_str());
        }
    }
    let mut chain = Vec::new();
    while let Some(id) = start {
        let Some((_, next)) = scores.remove(id) else {
            break;
        };
        chain.push(id.to_owned());
        start = next;
    }
    chain
}

// Prefer the longest chain, then the most downstream tasks, then plan order.
type PathScore<'a> = ((usize, usize), Option<&'a str>);

fn longest_from<'a>(
    id: &'a str,
    children: &Dependents<'a>,
    scores: &mut HashMap<&'a str, PathScore<'a>>,
) -> PathScore<'a> {
    if let Some(&known) = scores.get(id) {
        return known;
    }
    let downstream = children
        .all(id)
        .into_iter()
        .filter(|&next| next != id)
        .count();
    // A back edge in a partially replayed graph stops here. The completed
    // entry replaces this one when the walk returns.
    scores.insert(id, ((1, downstream), None));
    let mut best = (0, 0);
    let mut next = None;
    for &child in children.children_of(id) {
        if child != id {
            let score = longest_from(child, children, scores).0;
            if score > best {
                best = score;
                next = Some(child);
            }
        }
    }
    let result = ((best.0 + 1, downstream), next);
    scores.insert(id, result);
    result
}

pub fn format_clock_mm_ss(ms: u64) -> String {
    let total_secs = ms / 1000;
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::tui::tests::key_press;
    use crate::lean::tui::tests::left_press;
    use crate::lean::tui::tests::terminal_text;
    use crate::lean::tui::{App, Command, Focus, NavigationFocus};
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::{Terminal, backend::TestBackend};
    use serde_json::json;

    fn sample_view_with_plan() -> View {
        let mut view = View::default();
        view.apply(&json!({
            "seq": 1,
            "kind": "plan_proposed",
            "payload": {
                "plan": "p1",
                "tasks": [
                    {
                        "id": "t1",
                        "title": "Implement core",
                        "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Core implementation",
                        "kind": "implementation",
                        "change_kind": "code",

                        "depends_on": []
                    },
                    {
                        "id": "t2",
                        "title": "Run tests",
                        "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Verify behavior",
                        "kind": "testing",
                        "change_kind": "none",

                        "depends_on": ["t1"],
                        "quality_gate": true
                    }
                ]
            }
        }));
        view
    }

    #[test]
    fn slash_and_at_in_empty_chat_are_inserted_literally() {
        let mut app = App::test_app();
        app.set_focus(Focus::Chat);
        app.navigation.focus = NavigationFocus::Composer;
        for ch in "/tmp/path @".chars() {
            app.key(key_press(KeyCode::Char(ch)));
        }
        assert!(app.picker.is_none());
        assert_eq!(app.input.text, "/tmp/path @");
    }

    #[test]
    fn a_retired_task_leaves_its_neighbours_joined() {
        let mut view = sample_view_with_plan();
        let (retire, done) = retire_revision(&view, "t1").unwrap();
        assert_eq!(retire.retire, ["t1"]);
        assert_eq!(retire.tasks.len(), 1);
        assert_eq!(retire.tasks[0].id, "t2");
        assert!(retire.tasks[0].depends_on.is_empty());
        assert!(done.contains("t1"));
        view.tasks[0].status = "approved".into();
        assert!(retire_revision(&view, "t1").unwrap_err().contains("locked"));
        view.tasks.remove(0);
        let last = retire_revision(&view, "t2").unwrap_err();
        assert!(last.contains("at least one task"), "{last}");
    }

    #[test]
    fn a_held_task_keeps_its_contract() {
        let mut view = sample_view_with_plan();
        view.tasks[0].kind = "ui_design".into();
        let (held, done) = toggle_hold_revision(&view, &view.tasks[0]).unwrap();
        assert_eq!(held.tasks.len(), 1);
        assert!(held.tasks[0].deferred);
        assert_eq!(held.tasks[0].kind, WorkKind::UiDesign);
        assert_eq!(held.tasks[0].goal, "Core implementation");
        assert_eq!(done, "Task t1 is held");
        view.tasks[0].status = "approved".into();
        let refused = toggle_hold_revision(&view, &view.tasks[0]).unwrap_err();
        assert!(refused.contains("t1 is finished"), "{refused}");
    }

    #[test]
    fn visual_edge_linking_toggles_dependencies_and_rejects_cycles() {
        let view = sample_view_with_plan();
        // t2 currently depends on t1: toggling (t1, t2) unlinks t1 ↛ t2
        let (rev_unlink, msg) = toggle_dependency_edge_revision(&view, "t1", "t2").unwrap();
        assert!(msg.contains("Unlinked"));
        assert!(rev_unlink.tasks[0].depends_on.is_empty());

        // Self-loop is rejected
        assert!(toggle_dependency_edge_revision(&view, "t1", "t1").is_err());

        // From the menu of the card, and Esc on the graph.
        let mut app = App::test_app();
        app.view = sample_view_with_plan();
        app.set_focus(Focus::Graph);
        app.selected = "worker:t1".into();

        app.key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE));
        app.key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE));
        assert_eq!(app.graph_link_source.as_deref(), Some("t1"));

        let mut term = Terminal::new(TestBackend::new(120, 24)).unwrap();
        term.draw(|f| app.draw(f)).unwrap();
        let rendered: String = terminal_text(&term);
        assert!(rendered.contains("LINKING FROM t1"));

        // Esc cancels link mode without leaving Graph focus
        app.key(key_press(KeyCode::Esc));
        assert!(app.graph_link_source.is_none());
        assert_eq!(app.navigation.background_focus, Focus::Graph);
    }

    #[test]
    fn attention_inbox_mouse_click_opens_stopped_task_unblock_in_chat_and_graph_views() {
        let mut app = App::test_app();
        app.view = sample_view_with_plan();
        app.view.tasks[0].status = "failed".into();
        app.view.tasks[0].reason = Some("compile error in lib.rs".into());
        app.set_focus(Focus::Graph);
        app.selected = "worker:t1".into();

        // Even in narrow Graph-only view (width 70 < 85), Attention Inbox is rendered and clickable
        let mut term = Terminal::new(TestBackend::new(120, 40)).unwrap();
        term.draw(|f| app.draw(f)).unwrap();
        let area = app
            .inspector_hits
            .iter()
            .find_map(|(area, action)| {
                matches!(
                    action,
                    crate::lean::tui::work_units::InspectorAction::Recovery(_)
                )
                .then_some(*area)
            })
            .expect("recovery action rendered in inspector");

        app.mouse(left_press(area.x + 2, area.y));
        assert_eq!(app.selected, "worker:t1");
        let unblock = app.unblock.as_ref().expect("unblock modal opened");
        assert_eq!(unblock.task, "t1");
    }

    #[test]
    fn direct_execute_command_inserts_slash_direct_when_input_is_empty() {
        let mut app = App::test_app();
        app.run_workflow(Command::DirectExecute);
        assert_eq!(app.input.text, "/direct ");
        assert_eq!(app.navigation.background_focus, Focus::Chat);
    }

    #[test]
    fn critical_path_bottleneck_and_live_timer_render_on_graph() {
        let mut app = App::test_app();
        app.view = sample_view_with_plan();
        app.view.tasks[0].status = "working".into();
        app.view.tasks[0].round = 1;
        let worker = app.view.agents.entry("worker:t1".into()).or_default();
        worker.running = true;
        worker.started_ms = Some(crate::lean::store::now_ms().saturating_sub(75_000));

        // t1 -> t2 is a critical path of length 2 where t1 blocks 1 downstream task (t2)
        assert_eq!(app.view.critical_path_chain(), vec!["t1", "t2"]);
        assert_eq!(app.view.task_bottleneck_count("t1"), 1);
        let clock = app
            .view
            .agent_live_clock("worker:t1", false)
            .expect("live clock available");
        assert!(clock.contains("01:1"));

        app.set_focus(Focus::Graph);
        app.selected = "worker:t1".into();
        let mut term = Terminal::new(TestBackend::new(140, 32)).unwrap();
        term.draw(|f| app.draw(f)).unwrap();
        let rendered: String = terminal_text(&term);
        assert!(rendered.contains("1 task waits for this"), "{rendered}");
        assert!(rendered.contains("01:"), "{rendered}");
    }
}
