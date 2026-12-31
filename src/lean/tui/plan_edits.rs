//! Changes of the plan that need no planner, because the graph alone says all
//! there is to know: hold a task, link two of them, or take one out and join
//! its neighbours.

use super::plan_order::downstream;
use super::view::{TaskRow, View};
use crate::config::WorkKind;
use crate::lean::TaskChange;
use crate::lean::store::PlanRevision;
use crate::lean::tasks::{ReviewerSpec, TaskContract, status};

fn contract_from_view(view: &View, row: &TaskRow) -> TaskContract {
    let meta = view.task_meta.get(&row.id).cloned().unwrap_or_default();
    let goal = if row.goal.trim().is_empty() {
        &row.title
    } else {
        &row.goal
    };
    let kind = match meta.own_agent {
        Some(_) => WorkKind::Custom,
        None => {
            serde_json::from_value(row.kind.as_str().into()).unwrap_or(WorkKind::Implementation)
        }
    };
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
        kind,
        own_agent: meta.own_agent,
        reviewer: ReviewerSpec {
            summary: Some(format!("Verify {}", row.title)),
        },
    }
}

/// A change that is ready to send, and what it does in words; or why it
/// cannot be made.
pub type Edit = Result<(PlanRevision, String), String>;

pub(super) fn is_locked(task: &TaskRow) -> bool {
    task.status == status::APPROVED
}

pub(super) fn locked_notice(id: &str) -> String {
    format!("✗ {}", TaskChange::locked(id))
}

fn revision(view: &View, reason: String) -> Result<PlanRevision, String> {
    let plan = view.plan.clone().ok_or("there is no plan to change")?;
    Ok(PlanRevision::new(plan, view.plan_head_revision, reason))
}

/// Holds the task, or releases it.
pub fn toggle_hold_revision(view: &View, task: &TaskRow) -> Edit {
    if is_locked(task) {
        return Err(TaskChange::locked(&task.id));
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
        return Err(TaskChange::locked(task_id));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::tui::tests::{key_press, terminal_text, two_task_view};
    use crate::lean::tui::{App, Focus};
    use crossterm::event::KeyCode;
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn a_retired_task_leaves_its_neighbours_joined() {
        let mut view = two_task_view();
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
        let mut view = two_task_view();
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
    fn a_held_task_still_belongs_to_the_agent_of_the_user() {
        let mut view = two_task_view();
        let name = "Accessibility";
        view.tasks[0].kind = name.into();
        view.task_meta.get_mut("t1").unwrap().own_agent = Some(name.into());
        let (held, _) = toggle_hold_revision(&view, &view.tasks[0]).unwrap();
        assert_eq!(held.tasks[0].kind, WorkKind::Custom);
        assert_eq!(held.tasks[0].own_agent.as_deref(), Some(name));
    }

    #[test]
    fn visual_edge_linking_toggles_dependencies_and_rejects_cycles() {
        let view = two_task_view();
        // t2 currently depends on t1: toggling (t1, t2) unlinks t1 ↛ t2
        let (rev_unlink, msg) = toggle_dependency_edge_revision(&view, "t1", "t2").unwrap();
        assert!(msg.contains("Unlinked"));
        assert!(rev_unlink.tasks[0].depends_on.is_empty());

        // Self-loop is rejected
        assert!(toggle_dependency_edge_revision(&view, "t1", "t1").is_err());

        // From the menu of the card, and Esc on the graph.
        let mut app = App::test_app();
        app.view = two_task_view();
        app.set_focus(Focus::Graph);
        app.selected = "worker:t1".into();

        app.key(key_press(KeyCode::Char('m')));
        app.key(key_press(KeyCode::Char('l')));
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
}
