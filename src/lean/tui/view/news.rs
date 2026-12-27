//! What became of the tasks since a moment in the session, for a user who
//! was not there.

use super::super::unblock;
use super::{Stage, View};

/// How a task came out of its last step, where that is worth a word later.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    Approved,
    SentBack,
    Stopped,
}

/// Task titles by what became of them, in the order of the plan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct News<'a> {
    pub done: Vec<&'a str>,
    pub sent_back: Vec<&'a str>,
    pub stopped: Vec<&'a str>,
    /// The last task was done, too.
    pub finished: bool,
}

impl News<'_> {
    pub fn is_empty(&self) -> bool {
        self.done.is_empty() && self.sent_back.is_empty() && self.stopped.is_empty()
    }
}

impl View {
    /// `task` came to this with the event projected right now.
    pub(super) fn note_outcome(&mut self, task: &str, outcome: Outcome) {
        self.outcomes.insert(task.to_owned(), (self.after, outcome));
    }

    /// What happened after the event `seq`. Only the last outcome of a task
    /// counts, and a stop only while the task still stands.
    pub fn news_since(&self, seq: u64) -> News<'_> {
        let mut news = News::default();
        for task in &self.tasks {
            let last = self.outcomes.get(&task.id);
            match last.filter(|(at, _)| *at > seq) {
                Some((_, Outcome::Approved)) => news.done.push(task.name()),
                Some((_, Outcome::SentBack)) => news.sent_back.push(task.name()),
                Some((_, Outcome::Stopped)) if unblock::is_blocked(&task.status) => {
                    news.stopped.push(task.name());
                }
                _ => {}
            }
        }
        news.finished = !news.done.is_empty() && self.stage() == Stage::Done;
        news
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_the_last_outcome_of_each_task_is_news() {
        let mut view = View::default();
        let tasks = ["a", "b", "c", "d"]
            .map(|id| json!({"id": id, "title": format!("Task {id}"), "change_kind": "code"}));
        view.apply(&json!({"seq": 1, "kind": "plan_proposed", "plan_id": "p",
            "payload": {"tasks": tasks}}));
        view.plan = Some("p".into());
        let mut seq = 1;
        let mut task = |view: &mut View, id: &str, status: &str, round: u64| {
            seq += 1;
            view.apply(
                &json!({"seq": seq, "kind": "task", "plan_id": "p", "created_ms": seq,
                "payload": {"id": id, "status": status, "round": round}}),
            );
            seq
        };
        task(&mut view, "a", "working", 1);
        let left = task(&mut view, "a", "approved", 1);
        assert!(view.news_since(left).is_empty());
        assert_eq!(view.news_since(0).done, ["Task a"]);
        for (id, status) in [("b", "failed"), ("c", "needs_user"), ("d", "working")] {
            task(&mut view, id, status, 1);
        }
        // It goes on again, so the stop is over.
        task(&mut view, "b", "working", 1);
        let news = view.news_since(left);
        assert_eq!(news.stopped, ["Task c"]);
        assert!(news.done.is_empty() && news.sent_back.is_empty() && !news.finished);
        task(&mut view, "c", "approved", 1);
        let news = view.news_since(left);
        assert_eq!((news.done, news.stopped), (vec!["Task c"], vec![]));
    }
}
