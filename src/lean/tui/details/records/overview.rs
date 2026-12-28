use super::super::super::view::{Agent, TaskRow, clean_line, profile_label};
use super::*;
use crate::lean::same_task_agent;

pub(super) fn overview(details: &mut Details, view: &View, records: &mut Vec<Rc<DetailRecord>>) {
    if details.key == "conversation" {
        records.push(conversation_record(view));
        return;
    }
    if !details.show_info {
        return;
    }
    append_agent_records(details, view, records);
}

pub(super) fn task_brief(details: &Details, view: &View) -> Rc<DetailRecord> {
    let task = details
        .task_id()
        .and_then(|id| view.tasks.iter().find(|task| task.id == id));
    let snapshot = details.task.as_ref().map(|task| &task["spec"]);
    let live_task = task.filter(|_| details.selected_round.is_none());
    let brief = live_task
        .and_then(|task| brief_text(&task.kind, &task.title, &task.goal, task.summary.as_deref()))
        .or_else(|| {
            let task = snapshot?;
            brief_text(
                task["kind"].as_str().unwrap_or_default(),
                task["title"].as_str().unwrap_or_default(),
                task["goal"].as_str().unwrap_or_default(),
                task["summary"].as_str(),
            )
        });
    let separator = if brief.is_some() { "\n" } else { " " };
    let mut lines = match brief {
        Some(brief) => brief.lines().map(|line| plain(line.to_owned())).collect(),
        None => vec![(dim(), "No task description is available.".into())],
    };
    if let Some(task) = live_task
        && let Some(reason) = stop_reason(view, task).filter(|reason| !reason.trim().is_empty())
    {
        let mut stopped = reason_lines(reason);
        if task
            .uuid
            .as_ref()
            .is_some_and(|uuid| view.stop_reasons.contains_key(uuid))
        {
            // Work that needs attention says why before a goal of any length.
            stopped.push(plain(String::new()));
            lines.splice(0..0, stopped);
        } else {
            lines.push((dim(), String::new()));
            lines.extend(stopped);
        }
    }
    record(lines, separator)
}

/// The attention queue's full reason of a current stop, else the bounded line
/// of the task's last event.
fn stop_reason<'a>(view: &'a View, task: &'a TaskRow) -> Option<&'a str> {
    let full = task
        .uuid
        .as_ref()
        .and_then(|uuid| view.stop_reasons.get(uuid));
    full.or(task.reason.as_ref()).map(String::as_str)
}

fn reason_lines(reason: &str) -> Vec<(Style, String)> {
    let reason = format!("Reason: {reason}");
    reason.lines().map(|line| plain(line.to_owned())).collect()
}

pub(super) fn role_brief(details: &Details, view: &View) -> Rc<DetailRecord> {
    let key = details.key.as_str();
    let assignment = match key {
        view::ORCHESTRATOR => Some("Coordinate the session and deliver the requested work."),
        crate::lean::COMMENT_ORCHESTRATOR => {
            Some("Address the submitted comments on the plan or work.")
        }
        crate::lean::PLANNER => {
            Some("Turn the agreed scope into a plan with tasks and acceptance criteria.")
        }
        view::PLAN_REVIEWER => {
            Some("Review the proposed plan against the agreed scope and identify gaps.")
        }
        view::AUDITOR => {
            Some("Verify the completed work against the agreed scope and acceptance criteria.")
        }
        _ => super::found::assignment(key).or_else(|| {
            let specialist = view::planning_specialist(key)?;
            crate::lean::tasks::planning_role_summary(specialist.kind)
        }),
    };
    let mut lines: Vec<_> = assignment
        .into_iter()
        .flat_map(|text| text.lines().map(|line| plain(line.to_owned())))
        .collect();
    if details.selected_round.is_none() {
        let context = match key {
            "conversation"
            | view::ORCHESTRATOR
            | crate::lean::PLANNER
            | view::PLAN_REVIEWER
            | view::AUDITOR => session_scope(view),
            crate::lean::COMMENT_ORCHESTRATOR => view
                .open_plan_comments()
                .into_iter()
                .rev()
                .find(|comment| comment.status == "open")
                .map(|comment| comment.text.as_str()),
            _ => view
                .messages
                .iter()
                .rev()
                .find(|message| {
                    view.agent_key(&message.target) == key && !message.text.trim().is_empty()
                })
                .map(|message| message.text.as_str()),
        };
        if let Some(context) = context {
            if !lines.is_empty() {
                lines.push(plain(String::new()));
            }
            lines.extend(context.lines().map(|line| plain(line.to_owned())));
        }
    }
    if lines.is_empty() {
        lines.push((dim(), "No work description is available.".into()));
    }
    if details.selected_round.is_none()
        && let Some(reason) = view.stop_reasons.get(key)
    {
        let mut stopped = reason_lines(reason);
        stopped.push(plain(String::new()));
        lines.splice(0..0, stopped);
    }
    record(lines, "\n")
}

fn session_scope(view: &View) -> Option<&str> {
    [
        view.scope_confirmation_summary.as_deref(),
        Some(view.requirements_summary.as_str()),
    ]
    .into_iter()
    .flatten()
    .find(|text| !text.trim().is_empty())
    .or_else(|| {
        view.cards.iter().find_map(|card| match card {
            view::TranscriptCard::Message(message)
                if message.kind == "user" && !message.text.trim().is_empty() =>
            {
                Some(message.text.as_str())
            }
            _ => None,
        })
    })
}

fn brief_text<'a>(
    kind: &str,
    title: &str,
    goal: &'a str,
    summary: Option<&'a str>,
) -> Option<std::borrow::Cow<'a, str>> {
    if goal.trim().is_empty() {
        return summary
            .filter(|summary| !summary.trim().is_empty())
            .map(std::borrow::Cow::Borrowed);
    }
    Some(view::task_goal(kind, title, goal, None))
}

fn append_agent_records(details: &Details, view: &View, records: &mut Vec<Rc<DetailRecord>>) {
    let agent = view.agents.get(&details.key);
    if let Some(agent) = agent.filter(|agent| !agent.provider.is_empty()) {
        records.push(cli_record(agent));
    }
    records.extend(switched_turns_record(details, view));
    let task = details
        .task_id()
        .and_then(|id| view.tasks.iter().find(|task| task.id == id));
    if let Some(task) = task {
        records.push(task_record(
            view,
            task,
            details.key.starts_with("reviewer:"),
        ));
    }
    match agent {
        Some(agent) => records.push(activity_record(agent)),
        None if task.is_none() => records.push(record(
            vec![plain("This agent has not worked yet.".into())],
            " ",
        )),
        None => {}
    }
}

fn conversation_record(view: &View) -> Rc<DetailRecord> {
    let mut lines = vec![label("Conversation details")];
    lines.push(plain(format!("Status: {}", conversation_status(view))));
    if let Some(plan) = &view.plan {
        lines.push(plain(format!("Active plan: {plan}")));
    }
    let total = view.tasks.len();
    let done = view
        .tasks
        .iter()
        .filter(|task| status::finished(&task.status))
        .count();
    lines.push(plain(format!("Tasks: total {total}, completed {done}")));
    record(lines, " ")
}

fn conversation_status(view: &View) -> &'static str {
    if view.paused {
        "paused"
    } else if view.idle {
        "idle"
    } else {
        "active"
    }
}

fn cli_record(agent: &Agent) -> Rc<DetailRecord> {
    let mut cli = format!("CLI: {}", agent.provider);
    if let Some(model) = &agent.model {
        cli.push_str(&format!(" · model {model}"));
    }
    if let Some(effort) = &agent.effort {
        cli.push_str(&format!(" · effort {effort}"));
    }
    let mut lines = vec![plain(cli)];
    if let Some(profile) = &agent.profile {
        lines.push(plain(format!("Profile: {profile}")));
    }
    if agent.turns > 0 {
        lines.push(plain(format!("Tokens: {}", agent.tokens())));
    }
    if let Some(last) = agent.last_ms {
        lines.push(plain(format!(
            "Time in turns: {} (last {})",
            duration(agent.busy_ms),
            duration(last)
        )));
    }
    record(lines, " ")
}

fn switched_turns_record(details: &Details, view: &View) -> Option<Rc<DetailRecord>> {
    let listed = details.task.as_ref().map(|task| {
        let field = if details.task_id().is_some() {
            "turns"
        } else {
            "_runs"
        };
        task[field]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
    });
    let turns: Vec<(String, bool, &str)> = match listed {
        Some(turns) => turns
            .iter()
            .filter(|turn| {
                turn["role"]
                    .as_str()
                    .is_some_and(|role| same_task_agent(role, &details.key))
            })
            .map(|turn| {
                let text = |field: &str| turn[field].as_str().unwrap_or_default();
                (
                    profile_label(turn["profile"].as_str(), text("provider")),
                    turn["switched_to"].is_string(),
                    text("status"),
                )
            })
            .collect(),
        None => details
            .sessions
            .iter()
            .filter(|session| view.agent_key(&session.role) == details.key)
            .map(|session| {
                (
                    profile_label(session.profile.as_deref(), &session.provider),
                    session.switched_to.is_some(),
                    session.status.as_str(),
                )
            })
            .collect(),
    };
    if !turns.iter().any(|(_, switched, _)| *switched) {
        return None;
    }
    let mut lines = vec![label("Turns")];
    lines.extend(turns.into_iter().map(|(agent, switched, status)| {
        let outcome = if switched {
            "switched to another agent".to_owned()
        } else {
            clean_line(status)
        };
        plain(format!("{agent}: {outcome}"))
    }));
    Some(record(lines, " "))
}

fn task_record(view: &View, task: &TaskRow, reviewer: bool) -> Rc<DetailRecord> {
    let mut lines = task_summary_lines(view, task);
    lines.push(plain(format!("Task {}: {}", task.id, task.title)));
    lines.push(plain(format!(
        "Kind: {}{}",
        task.kind,
        if task.change_kind.has_delivery() {
            " · modifies files"
        } else {
            " · read-only"
        }
    )));
    append_list(&mut lines, "Depends on", &task.depends_on);
    lines.push(plain(String::new()));
    lines.push(label("Goal"));
    lines.push(plain(
        crate::lean::tui::view::task_goal(
            &task.kind,
            &task.title,
            &task.goal,
            task.summary.as_deref(),
        )
        .into_owned(),
    ));
    if task
        .summary
        .as_deref()
        .is_some_and(|summary| !summary.trim().is_empty())
        && !task.goal.trim().is_empty()
    {
        let context = readable_goal_context(&task.goal);
        if !context.is_empty() {
            lines.push(plain(String::new()));
            lines.push(label("Additional goal context"));
            lines.extend(context.lines().map(|line| plain(line.to_owned())));
        }
    }
    if let Some(criteria) = view
        .task_meta
        .get(&task.id)
        .map(|meta| &meta.acceptance_criteria)
        && !criteria.is_empty()
    {
        lines.push(plain(String::new()));
        lines.push(label("Acceptance criteria"));
        lines.extend(
            criteria
                .iter()
                .map(|criterion| plain(format!("{}: {}", criterion.id, criterion.text))),
        );
    }
    if reviewer || !task.focus.is_empty() {
        lines.push(plain(String::new()));
        lines.push(label("Review"));
        lines.push(plain(task.focus.clone()));
    }
    if !task.risks.is_empty() {
        lines.push(plain(String::new()));
        lines.push(label("Risks"));
        lines.extend(task.risks.iter().map(|risk| plain(format!("- {risk}"))));
    }
    record(lines, " ")
}

fn task_summary_lines(view: &View, task: &TaskRow) -> Vec<(Style, String)> {
    let round = taskinfo::round_shown(task.round).map_or_else(
        || " (not started yet)".into(),
        |round| format!(" (round {round})"),
    );
    let mut lines = vec![plain(format!(
        "Task status: {}{round}",
        taskinfo::state_label(task)
    ))];
    if let Some(reason) = stop_reason(view, task) {
        lines.push(plain(format!("Reason: {reason}")));
    } else if let Some(why) = taskinfo::cause(task) {
        lines.push(plain(format!("Reason: {why}")));
    }
    if let Some(check) = taskinfo::check_activity(task) {
        lines.push(plain(format!("Now: {check}")));
    }
    append_task_status(&mut lines, view, task);
    lines
}

fn append_task_status(lines: &mut Vec<(Style, String)>, view: &View, task: &TaskRow) {
    if let Some(effect) = taskinfo::effect_line(task) {
        lines.push(plain(effect));
    }
    lines.push(plain(format!(
        "Obligations: {}",
        taskinfo::coverage_full(task)
    )));
    lines.push(plain(format!(
        "Integration: {}",
        taskinfo::integration_line(task)
    )));
    lines.push(plain(taskinfo::next_step(view, task)));
}

fn append_list(lines: &mut Vec<(Style, String)>, label: &str, values: &[String]) {
    if !values.is_empty() {
        lines.push(plain(format!("{label}: {}", values.join(", "))));
    }
}

fn activity_record(agent: &Agent) -> Rc<DetailRecord> {
    let state = if agent.running { "working" } else { "idle" };
    let mut lines = vec![
        plain(String::new()),
        label("Now"),
        plain(format!("{state} · {}", agent.activity)),
    ];
    if let (Some(start), Some(progress)) = (agent.started_ms, agent.last_provider_progress_ms) {
        let elapsed = progress.saturating_sub(start).max(0) as u64;
        lines.push(plain(format!(
            "Last provider progress at {} into this turn",
            crate::lean::tui::flow_editor::format_clock_mm_ss(elapsed)
        )));
    }
    record(lines, " ")
}

fn plain(text: String) -> (Style, String) {
    (Style::default(), text)
}

fn label(text: &str) -> (Style, String) {
    (
        Style::default().add_modifier(Modifier::BOLD),
        text.to_owned(),
    )
}

fn readable_goal_context(goal: &str) -> String {
    let mut output = String::with_capacity(goal.len());
    let mut cursor = 0;
    let bytes = goal.as_bytes();
    while cursor < bytes.len() {
        let Some(relative_start) = bytes[cursor..]
            .iter()
            .position(|byte| matches!(byte, b'{' | b'['))
        else {
            output.push_str(&goal[cursor..]);
            break;
        };
        let start = cursor + relative_start;
        output.push_str(&goal[cursor..start]);
        match json_value_end(goal, start) {
            Ok(end) => cursor = end,
            Err(end) => {
                // Keep malformed context verbatim and never rescan its suffix.
                output.push_str(&goal[start..end]);
                cursor = end;
            }
        }
    }
    output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn json_value_end(text: &str, start: usize) -> Result<usize, usize> {
    let bytes = text.as_bytes();
    let mut stack = Vec::new();
    let mut quoted = false;
    let mut escaped = false;
    for (offset, byte) in bytes.iter().copied().enumerate().skip(start) {
        if quoted {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
            }
            continue;
        }
        match byte {
            b'"' => quoted = true,
            b'{' | b'[' => stack.push(byte),
            b'}' | b']' => {
                let Some(opening) = stack.pop() else {
                    return Err(offset + 1);
                };
                if !matches!((opening, byte), (b'{', b'}') | (b'[', b']')) {
                    return Err(offset + 1);
                }
                if stack.is_empty() {
                    let end = offset + 1;
                    return serde_json::from_str::<serde_json::Value>(&text[start..end])
                        .map(|_| end)
                        .map_err(|_| end);
                }
            }
            _ => {}
        }
    }
    Err(bytes.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::prompts::PLANNING_UI_DESIGN_ROLE;

    #[test]
    fn malformed_json_goal_keeps_the_complete_unscanned_suffix() {
        for length in [2_000, 4_000, 8_000, 16_000, 100_000] {
            let text = format!("Goal 👩‍💻 {}", "[".repeat(length));
            assert_eq!(readable_goal_context(&text), text);
            assert_eq!(json_value_end(&text, "Goal 👩‍💻 ".len()), Err(text.len()));
        }
        assert_eq!(
            readable_goal_context("before {invalid} after [1,2] end"),
            "before {invalid} after  end"
        );
    }

    #[test]
    fn role_brief_names_the_ui_design_specialist_and_its_assignment() {
        // The workbench reads the specialist kind out of the agent key and
        // renders the shared role summary; the UI Design key must resolve
        // through the same path as the forced planning specialists.
        for key in ["planning-ui_design:consultation", "planning-ui_design"] {
            let details = Details::new(key.into());
            let brief = role_brief(&details, &View::default());
            let text: String = brief
                .lines
                .iter()
                .map(|(_, line)| line.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            assert_eq!(text, PLANNING_UI_DESIGN_ROLE, "{key}");
        }
    }

    #[test]
    fn role_brief_explains_what_every_planning_specialist_does_and_achieves() {
        for kind in [
            "analysis",
            "architecture",
            "ui_design",
            "analysis:consultation",
            "architecture:consultation",
            "ui_design:consultation",
        ] {
            let details = Details::new(format!("planning-{kind}"));
            let brief = role_brief(&details, &View::default());
            assert_eq!(
                brief.lines.len(),
                2,
                "{kind} summary should split cleanly into two lines"
            );
            let text: String = brief
                .lines
                .iter()
                .map(|(_, line)| line.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                text.contains("What it does:") && text.contains("What it achieves:"),
                "{kind} summary must explain what it does and achieves: {text}"
            );
            assert!(
                !text.starts_with("You are "),
                "{kind} summary must be user-facing, not an agent prompt: {text}"
            );
        }
    }

    #[test]
    fn current_and_historical_task_briefs_preserve_paragraphs_and_list_indent() {
        let goal = "Keep current data.\n\n1. Reopen the store.\n   Preserve 👩‍💻 and é.\n2. Rebuild the index.";
        let spec = serde_json::json!({
            "id": "t1",
            "title": "Storage",
            "kind": "implementation",
            "change_kind": "code",
            "goal": goal
        });
        let mut view = View::default();
        view.apply(&serde_json::json!({
            "seq":1,"kind":"plan_proposed","payload":{"plan":"p1","tasks":[&spec]}
        }));
        let mut details = Details::new("worker:t1".into());
        let current = task_brief(&details, &view);
        details.selected_round = Some(1);
        details.task = Some(serde_json::json!({"spec": spec}));
        let historical = task_brief(&details, &view);
        assert_eq!(current.lines, historical.lines);
        assert_eq!(
            current
                .lines
                .iter()
                .map(|(_, line)| line.as_str())
                .collect::<Vec<_>>(),
            goal.lines().collect::<Vec<_>>()
        );
    }

    #[test]
    fn task_record_formats_full_context_without_embedded_json() {
        let task = TaskRow {
            id: "t1".into(),
            title: "Storage".into(),
            kind: "implementation".into(),
            summary: Some("Improve the storage experience.".into()),
            goal: "Add a readable storage summary. Run cargo test afterwards. {\"runtime\":\"internal\"}".into(),
            ..Default::default()
        };
        let rendered = task_record(&View::default(), &task, false)
            .lines
            .iter()
            .map(|(_, line)| line.as_str())
            .collect::<Vec<_>>()
            .join("\n");

        assert!(rendered.contains("Add a readable storage summary."));
        assert!(rendered.contains("Run cargo test afterwards."));
        assert!(!rendered.contains("\"runtime\""));
        assert!(rendered.contains("Additional goal context"));
    }
}
