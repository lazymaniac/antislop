use crate::lean::prompts;
use crate::lean::*;

/// What a comment's target is, in the orchestrator's words.
pub fn comment_label(target: &str, plan: &[Task]) -> String {
    if let Some(rest) = target.strip_prefix("plan:") {
        return plan_label(rest, plan);
    }
    if let Some(rest) = target.strip_prefix("task:") {
        return format!("specification of {}", task_label(rest, plan));
    }
    if let Some(rest) = target.strip_prefix("check:") {
        return check_label(rest, plan);
    }
    if let Some(rest) = target.strip_prefix("finding:") {
        return finding_label(rest, plan);
    }
    if let Some(rest) = target.strip_prefix("report:") {
        return format!("report of {}", task_label(rest, plan));
    }
    if let Some(rest) = target.strip_prefix("artifact:") {
        return artifact_label(rest, plan);
    }
    addressed_target_label(target, plan)
}

fn task_label(id: &str, plan: &[Task]) -> String {
    plan.iter()
        .find(|task| task.id == id || task.spec["id"] == id)
        .map(|task| {
            format!(
                "task {} \"{}\"",
                task.spec["id"].as_str().unwrap_or(id),
                task.spec["title"].as_str().unwrap_or_default()
            )
        })
        .unwrap_or_else(|| format!("task {id}"))
}

fn plan_label(rest: &str, tasks: &[Task]) -> String {
    if let Some((plan, line)) = rest.split_once(":line:") {
        return format!("line {line} of the plan {plan}");
    }
    match rest.split_once(":task:") {
        Some((plan, task)) => format!("{} of the plan {plan}", task_label(task, tasks)),
        None => format!("the plan {rest}"),
    }
}

fn check_label(rest: &str, plan: &[Task]) -> String {
    match rest.split_once(':') {
        Some((task, check)) => format!("check {check} of {}", task_label(task, plan)),
        None => format!("check {rest}"),
    }
}

fn finding_label(rest: &str, plan: &[Task]) -> String {
    match rest.split_once(':') {
        Some((task, finding)) => format!("finding #{finding} of {}", task_label(task, plan)),
        None => format!("finding {rest}"),
    }
}

fn artifact_label(rest: &str, plan: &[Task]) -> String {
    match rest.split_once(':') {
        Some((task, path)) => format!("artifact {path} of {}", task_label(task, plan)),
        None => format!("artifact {rest}"),
    }
}

fn addressed_target_label(target: &str, plan: &[Task]) -> String {
    match target.split_once(':') {
        Some(("worker", id)) => format!("the worker of {}", task_label(id, plan)),
        Some(("reviewer", id)) => format!("the reviewer of {}", task_label(id, plan)),
        Some(("diff", _)) => diff_label(target, plan),
        _ => named_target_label(target),
    }
}

fn diff_label(target: &str, plan: &[Task]) -> String {
    let Some(diff::Target { task, file, line }) = diff::target(target) else {
        return target.into();
    };
    let change = format!("the change of {}", task_label(task, plan));
    diff_location_label(file, line, &change)
}

fn diff_location_label(file: Option<&str>, line: Option<&str>, change: &str) -> String {
    match (file, line) {
        (Some(file), Some(line)) => match line.strip_prefix("old") {
            Some(old) => format!("removed line {old} of {file} in {change}"),
            None => format!("line {line} of {file} in {change}"),
        },
        (Some(file), None) => format!("{file} in {change}"),
        _ => change.to_owned(),
    }
}

fn named_target_label(target: &str) -> String {
    match target {
        ORCHESTRATOR => "your own work".into(),
        PLAN_REVIEWER => "the plan reviewer's review".into(),
        AUDITOR => "the auditor's report".into(),
        other => other.into(),
    }
}

/// Whether a comment target is the plan document: all of it, a line or a task.
pub(in crate::lean) fn is_plan_target(target: &str) -> bool {
    target == "plan" || target.starts_with("plan:")
}

#[derive(Default)]
pub(in crate::lean::core::orchestration) struct CommentContext {
    pub comments: Vec<Comment>,
    pub guidance: &'static str,
    pub(super) documents: Vec<(String, Vec<u64>, String)>,
}

impl CommentContext {
    pub(super) fn render(
        &self,
        inputs: &mut crate::lean::agent_tools::turn_inputs::TurnInputs,
    ) -> String {
        use crate::lean::agent_tools::turn_inputs::ReadFor;
        let mut text = String::new();
        for comment in &self.comments {
            let label = format!("{COMMENT_PREFIX}{} on {}]", comment.id, comment.label);
            text.push('\n');
            text.push_str(&inputs.block(&label, &comment.text, ReadFor::Plan));
        }
        for (plan, ids, document) in &self.documents {
            let ids = ids
                .iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(", ");
            text.push('\n');
            text.push_str(&inputs.reference(
                &format!("Referenced plan {plan} for comments {ids}"),
                document,
                ReadFor::Reference,
            ));
        }
        text.push_str(self.guidance);
        text
    }

    pub(super) fn other_messages<'a>(
        &self,
        asked: &'a [Message],
    ) -> std::borrow::Cow<'a, [Message]> {
        let is_comment = |message: &Message| {
            message.author == "user" && message.text.starts_with(COMMENT_PREFIX)
        };
        if !asked.iter().any(is_comment) {
            return std::borrow::Cow::Borrowed(asked);
        }
        std::borrow::Cow::Owned(
            asked
                .iter()
                .filter(|message| !is_comment(message))
                .cloned()
                .collect(),
        )
    }
}

pub(in crate::lean::core::orchestration) fn comment_context(
    core: &Core,
    conversation: &str,
    asked: &[Message],
    current_plan: Option<&str>,
    planner: bool,
) -> Result<CommentContext> {
    let handed_off = planner && asked.iter().any(|message| message.author == REPLAN);
    let comments: Vec<_> = core
        .store
        .comments_for_turn(conversation, asked)?
        .into_iter()
        .filter(|comment| {
            handed_off
                || is_plan_target(&comment.target) == planner
                || !planner && current_plan.is_none() && comment.plan_id.is_none()
        })
        .collect();
    let guidance = if comments.is_empty() && !super::unanswered::includes_comment(asked) {
        ""
    } else if planner {
        prompts::PLANNER_COMMENT_INSTRUCTIONS
    } else {
        prompts::APPEND_COMMENT_INSTRUCTIONS
    };
    let mut documents = std::collections::BTreeMap::<_, (String, Vec<u64>, String)>::new();
    for comment in &comments {
        let plan = comment.plan_id.as_deref().or_else(|| {
            comment
                .target
                .strip_prefix("plan:")
                .map(|rest| rest.split(':').next().unwrap_or(rest))
        });
        let Some(plan) = plan else { continue };
        if !is_plan_target(&comment.target) && Some(plan) == current_plan {
            continue;
        }
        let source = core
            .store
            .commented_plan_document(conversation, plan, comment.id)?;
        if let Some((version, document)) = source {
            documents
                .entry((plan, version))
                .or_insert_with(|| (plan.to_owned(), Vec::new(), document))
                .1
                .push(comment.id);
        } else if let Some(document) = core.store.plan_document(conversation, plan)? {
            documents
                .entry((plan, 0))
                .or_insert_with(|| (plan.to_owned(), Vec::new(), document))
                .1
                .push(comment.id);
        }
    }
    let documents = documents.into_values().collect();
    Ok(CommentContext {
        comments,
        guidance,
        documents,
    })
}
