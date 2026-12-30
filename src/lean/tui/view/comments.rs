use super::*;
use crate::lean::tui::taskinfo;
use serde_json::Value;

impl View {
    pub fn check_comments(&self, task: &str, check: &str) -> Vec<&Comment> {
        let target = format!("check:{task}:{check}");
        self.comments
            .values()
            .filter(|comment| comment.status != "deleted" && comment.target == target)
            .collect()
    }

    pub fn comments_on(&self, key: &str) -> Vec<&Comment> {
        let diff = key
            .strip_prefix("worker:")
            .map(|task| format!("diff:{task}"));
        let reviewer = key
            .strip_prefix("worker:")
            .map(|task| format!("reviewer:{task}"));
        let checks = key
            .strip_prefix("reviewer:")
            .or_else(|| key.strip_prefix("worker:"))
            .map(|task| format!("check:{task}:"));
        self.comments
            .values()
            .rev()
            .filter(|comment| comment.status != "deleted")
            .filter(|comment| {
                role_belongs_to(&comment.target, key)
                    || reviewer
                        .as_ref()
                        .is_some_and(|target| comment.target == *target)
                    || checks
                        .as_ref()
                        .is_some_and(|checks| comment.target.starts_with(checks))
                    || diff.as_ref().is_some_and(|diff| {
                        comment.target == *diff || comment.target.starts_with(&format!("{diff}:"))
                    })
            })
            .collect()
    }

    /// Whether a comment was made on an earlier plan than the one shown.
    pub fn stale(&self, comment: &Comment) -> bool {
        comment.plan_id.is_some() && comment.plan_id != self.plan
    }

    pub(super) fn review(&mut self, key: &str, review: &Value) {
        self.agents.entry(key.into()).or_default().activity = review_word(review);
        self.reviews.insert(
            key.into(),
            crate::lean::cli::review_lines(&agent_name(key), review),
        );
    }

    /// The status bar follows the first step, in the same order as progress().
    fn progress_steps(&self) -> impl Iterator<Item = ProgressStep<'_>> {
        let tasks = self
            .tasks
            .iter()
            .filter_map(|task| match task.status.as_str() {
                "working" => Some(ProgressStep::Task(task, "worker")),
                "reviewing" => Some(ProgressStep::Task(task, "reviewer")),
                "waiting" => Some(ProgressStep::Waiting(&task.id)),
                _ => None,
            });
        let agents = [crate::lean::PLANNER, PLAN_REVIEWER, AUDITOR]
            .into_iter()
            .filter(|key| self.agents.get(*key).is_some_and(|agent| agent.running))
            .map(ProgressStep::Agent);
        self.paused
            .then_some(ProgressStep::Paused)
            .into_iter()
            .chain(self.orchestrator_activity().map(ProgressStep::Orchestrator))
            .chain(tasks)
            .chain(agents)
    }

    pub(in crate::lean::tui) fn progress_agent(&self) -> Option<String> {
        match self.progress_steps().next()? {
            ProgressStep::Paused | ProgressStep::Waiting(_) => None,
            ProgressStep::Orchestrator(_) => Some(ORCHESTRATOR.into()),
            ProgressStep::Task(task, role) => Some(format!("{role}:{}", task.id)),
            ProgressStep::Agent(key) => Some(key.into()),
        }
    }

    /// What is happening now, one line per active step.
    pub fn progress(&self) -> Vec<String> {
        let mut lines: Vec<_> = self
            .progress_steps()
            .map(|step| match step {
                ProgressStep::Paused => "⏸ paused: new steps wait".into(),
                ProgressStep::Orchestrator(activity) => clean(&activity),
                ProgressStep::Task(task, _) => {
                    let activity = if let Some(check) = taskinfo::check_activity(task) {
                        check
                    } else if task.activity.is_empty() {
                        "…".into()
                    } else {
                        clean(&task.activity)
                    };
                    format!("{} {}: {activity}", task.id, taskinfo::state_label(task))
                }
                ProgressStep::Waiting(id) => format!("{id} waiting"),
                ProgressStep::Agent(key) => {
                    let doing = taskinfo::doing(self, key).unwrap_or_else(|| "…".to_owned());
                    format!("{}: {doing}", agent_name(key))
                }
            })
            .collect();
        if lines.is_empty() {
            lines.push(self.waiting_progress());
        }
        lines
    }

    fn waiting_progress(&self) -> String {
        if !self.idle {
            if matches!(
                self.stage(),
                Stage::Interview | Stage::Planning | Stage::Review
            ) {
                "waiting for the orchestrator to start".into()
            } else {
                "tasks in progress…".into()
            }
        } else if self.plan_proposed() {
            "waiting for you: plan to accept".into()
        } else if self.plan_resumable() {
            "waiting for you: plan to resume".into()
        } else {
            "idle".into()
        }
    }
}

enum ProgressStep<'a> {
    Paused,
    Orchestrator(String),
    Task(&'a TaskRow, &'static str),
    Waiting(&'a str),
    Agent(&'static str),
}

fn review_word(review: &Value) -> String {
    if review["error"].is_string() {
        "✗ failed".into()
    } else if review["approved"] == true {
        "✓ approved".into()
    } else {
        "⚠ issues".into()
    }
}
