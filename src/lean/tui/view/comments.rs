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

    /// What is happening now, one line per active step, for the progress
    /// overlay. Waiting and idle states are named, never shown as activity.
    pub fn progress(&self) -> Vec<String> {
        self.now_click_rows(usize::MAX)
            .into_iter()
            .map(|entry| entry.text)
            .collect()
    }

    pub(in crate::lean::tui) fn now_click_rows(&self, limit: usize) -> Vec<ProgressEntry> {
        let mut entries = initial_progress(self)
            .into_iter()
            .take(limit)
            .collect::<Vec<_>>();
        entries.extend(task_progress(
            &self.tasks,
            limit.saturating_sub(entries.len()),
        ));
        entries.extend(agent_progress(self, limit.saturating_sub(entries.len())));
        if entries.is_empty() {
            if limit == 0 {
                return entries;
            }
            entries.push(ProgressEntry {
                text: self.waiting_progress(),
                agent: None,
            });
        }
        entries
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

fn initial_progress(view: &View) -> Vec<ProgressEntry> {
    let mut lines = Vec::new();
    if view.paused {
        lines.push(ProgressEntry {
            text: "⏸ paused: new steps wait".into(),
            agent: None,
        });
    }
    if let Some(activity) = view.orchestrator_activity() {
        lines.push(ProgressEntry {
            text: clean(&activity),
            agent: Some(ORCHESTRATOR.into()),
        });
    }
    lines
}

fn task_progress(tasks: &[TaskRow], limit: usize) -> impl Iterator<Item = ProgressEntry> + '_ {
    tasks
        .iter()
        .filter_map(|task| match task.status.as_str() {
            "working" | "reviewing" => {
                let activity = if let Some(check) = taskinfo::check_activity(task) {
                    check
                } else if task.activity.is_empty() {
                    "…".into()
                } else {
                    clean(&task.activity)
                };
                let role = if task.status == "reviewing" {
                    "reviewer"
                } else {
                    "worker"
                };
                Some(ProgressEntry {
                    text: format!("{} {}: {activity}", task.id, taskinfo::state_label(task)),
                    agent: Some(format!("{role}:{}", task.id)),
                })
            }
            "waiting" => Some(ProgressEntry {
                text: format!("{} waiting", task.id),
                agent: None,
            }),
            _ => None,
        })
        .take(limit)
}

fn agent_progress(view: &View, limit: usize) -> impl Iterator<Item = ProgressEntry> + '_ {
    [crate::lean::PLANNER, PLAN_REVIEWER, AUDITOR]
        .into_iter()
        .filter_map(|key| {
            view.agents.get(key).filter(|agent| agent.running).map(|_| {
                let doing = taskinfo::doing(view, key).unwrap_or_else(|| "…".to_owned());
                ProgressEntry {
                    text: format!("{}: {doing}", agent_name(key)),
                    agent: Some((*key).into()),
                }
            })
        })
        .take(limit)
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
