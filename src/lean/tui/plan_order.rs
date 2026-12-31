//! What the graph says about the order of the work that is not finished: which
//! tasks wait for another one, and which chain of them is the longest.

use super::view::{TaskRow, View};
use crate::lean::tasks::Dependents;
use std::collections::{BTreeSet, HashMap};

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

#[cfg(test)]
mod tests {
    use crate::lean::tui::tests::{terminal_text, two_task_view};
    use crate::lean::tui::{App, Focus};
    use ratatui::{Terminal, backend::TestBackend};

    #[test]
    fn critical_path_bottleneck_and_live_timer_render_on_graph() {
        let mut app = App::test_app();
        app.view = two_task_view();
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
