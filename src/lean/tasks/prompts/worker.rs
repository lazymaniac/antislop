use super::*;
use crate::lean::{build_turn, prompts};

// Preserve visible text byte-for-byte, including combining marks and quotes.
// Escape only controls and Unicode line/paragraph separators in metadata so
// they cannot introduce another line or terminal control sequence.
pub(super) fn dependency_metadata(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}') {
            escaped.extend(ch.escape_default());
        } else {
            escaped.push(ch);
        }
    }
    escaped
}

#[derive(Debug)]
pub(crate) struct DependencyReport {
    pub id: String,
    pub title: String,
    pub report: String,
}

pub(crate) fn dependency_reports_note(reports: &[DependencyReport]) -> String {
    let records: Vec<_> = reports
        .iter()
        .map(|entry| {
            (
                entry.id.as_str(),
                entry.title.as_str(),
                entry.report.as_str(),
            )
        })
        .collect();
    upstream_note(&records)
}

/// What the tasks this one depends on concluded. Their results live only in
/// the runtime's store, out of reach of an agent reading files, so the short
/// summary of each approved dependency is handed over, never its rounds or its
/// full report; a task with no dependency gets nothing.
pub fn upstream_note(done: &[(&str, &str, &str)]) -> String {
    if done.is_empty() {
        return String::new();
    }
    let marker = dependency_marker(done);
    let mut note = dependency_header(&marker);
    for (index, (id, title, report)) in done.iter().enumerate() {
        note.push_str(&format!(
            prompts::template!(DEPENDENCY_REPORT),
            dependency_metadata(id),
            dependency_metadata(title),
            marker = marker,
            index = index,
            report = report
        ));
    }
    note.push_str(&format!(
        prompts::template!(DEPENDENCY_DATA_END),
        marker = marker
    ));
    note
}

fn dependency_marker(done: &[(&str, &str, &str)]) -> String {
    let mut marker = String::from(crate::lean::prompts::DEPENDENCY_DATA_MARKER);
    while done.iter().any(|(id, title, report)| {
        [*id, *title, *report]
            .iter()
            .any(|text| text.contains(&marker))
    }) {
        marker.push('_');
    }
    marker
}

fn dependency_header(marker: &str) -> String {
    format!(prompts::template!(DEPENDENCY_HEADER), marker = marker)
}

pub fn worker_prompt(project: &str, task: &TaskContract) -> String {
    worker_turn_prompt(project, task, None, "")
}

fn worker_prompt_opening(
    project: &str,
    task: &TaskContract,
    continuation: &str,
    criteria: &str,
    binding: &str,
    change_rules: &str,
) -> String {
    format!(
        prompts::template!(WORKER_PROMPT_OPENING),
        task.title,
        task.id,
        work_kind_name(task.kind),
        task.goal,
        change_rules,
        project = project,
        continuation = continuation,
        explanation = explanation(task),
        criteria = criteria,
        binding = binding
    )
}

/// How the plan tells the user about `task`: the worker goes on from there.
fn explanation(task: &TaskContract) -> String {
    let summary = task.summary.as_deref().unwrap_or_default().trim();
    if summary.is_empty() {
        return String::new();
    }
    format!(prompts::template!(WORKER_EXPLANATION), summary)
}

fn worker_prompt_closing(task: &TaskContract, continued: bool) -> String {
    let options = task.kind == WorkKind::Options;
    let closing: &str = if options {
        prompts::OPTIONS_PROMPT_CLOSING
    } else if !task.change_kind.has_delivery() {
        prompts::WORKER_READ_ONLY_CLOSING
    } else {
        prompts::WORKER_PROMPT_CLOSING
    };
    if continued {
        // Only a task with an earlier round can point at its own report.
        return format!(
            "{closing}\n{}",
            if options {
                prompts::OPTIONS_CONTINUED_EVIDENCE
            } else {
                prompts::WORKER_CONTINUED_EVIDENCE
            }
        );
    }
    closing.to_owned()
}

fn worker_criteria(task: &TaskContract) -> String {
    if task.acceptance_criteria.is_empty() {
        return String::new();
    }
    let criteria = task
        .acceptance_criteria
        .iter()
        .map(|criterion| (criterion.id.clone(), criterion.text.clone()))
        .collect::<Vec<_>>();
    format!(
        prompts::template!(WORKER_ACCEPTANCE_CRITERIA),
        obligations_text(&criteria)
    )
}

fn worker_change_rules(task: &TaskContract) -> &'static str {
    if task.changes_code() {
        prompts::WRITER_CHANGE_RULES
    } else if task.change_kind() == ChangeKind::Artifact {
        ""
    } else if task.kind == WorkKind::Options {
        prompts::OPTIONS_WORKER_RULES
    } else {
        prompts::ANALYSIS_WORKER_RULES
    }
}

/// Every worker turn carries current dependency data, even after a session reset
/// or when a continuation is delivered through the inbox.
pub fn worker_turn_prompt(
    project: &str,
    task: &TaskContract,
    continuation: Option<&str>,
    upstream: &str,
) -> String {
    let (change_rules, binding) = worker_prompt_parts(task);
    let mut prompt = worker_prompt_opening(
        project,
        task,
        continuation.unwrap_or_default(),
        &worker_criteria(task),
        binding,
        change_rules,
    );
    if task.kind == WorkKind::Delivery {
        push_paragraph(&mut prompt, prompts::DELIVERY_WORKER_RULES);
    }
    if task.change_kind() == ChangeKind::Artifact {
        push_paragraph(
            &mut prompt,
            &format!(
                prompts::template!(ARTIFACT_DELIVERY_RULES),
                task.outputs.join(", ")
            ),
        );
    }
    if task.changes_code() {
        let build = build_turn::prefix();
        push_paragraph(
            &mut prompt,
            &format!(prompts::template!(WORKER_BUILDS), build = build),
        );
    }
    push_paragraph(&mut prompt, prompts::CLEAR_TEXT_RULES);
    if !upstream.is_empty() {
        push_paragraph(&mut prompt, upstream);
    }
    if task.change_kind().has_delivery() {
        push_paragraph(&mut prompt, prompts::DELIVERY_COMMIT_MESSAGE_RULES);
    }
    push_paragraph(
        &mut prompt,
        &worker_prompt_closing(task, continuation.is_some()),
    );
    prompt
}

/// What an agent that the user added has to answer for.
pub(in crate::lean) fn own_agent_checks(checks: &[(String, String)]) -> String {
    if checks.is_empty() {
        return String::new();
    }
    format!(
        prompts::template!(OWN_AGENT_CHECKS),
        checks = obligations_text(checks)
    )
}

/// Appends one rule block, keeping exactly one blank line between paragraphs.
fn push_paragraph(prompt: &mut String, block: &str) {
    let block = block.trim();
    if block.is_empty() {
        return;
    }
    while prompt.ends_with('\n') {
        prompt.pop();
    }
    prompt.push_str("\n\n");
    prompt.push_str(block);
    prompt.push('\n');
}

/// The reason for resuming a task, alongside its explicit round handoff.
pub fn worker_resume(findings: &[Value]) -> String {
    if findings.is_empty() {
        prompts::INTERRUPTED_WORKER_CONTINUATION.into()
    } else {
        prompts::REVIEWED_WORKER_CONTINUATION.into()
    }
}

/// Marks a turn every profile of whose chain was refused by its provider.
pub const ALL_PROFILES_BLOCKED: &str = "[all_profiles_blocked]";

/// Whether a CLI's error means it waits for the user (a login, a usage or
/// rate limit) rather than that the task went wrong.
pub fn needs_user_action(error: &str) -> bool {
    let error = error.to_ascii_lowercase();
    [
        ALL_PROFILES_BLOCKED,
        "[provider_limit]",
        "[login_required]",
        "5-hour limit",
        "login",
        "log in",
        "logged in",
        "authenticat",
        "unauthorized",
        "api key",
        "credentials",
        "rate limit",
        "rate_limit",
        "usage limit",
        "quota",
        "too many requests",
        "credit balance",
    ]
    .iter()
    .any(|marker| error.contains(marker))
}

pub fn worker_followup(_findings: &[Value], is_options: bool) -> String {
    if is_options {
        prompts::OPTIONS_WORKER_FOLLOWUP.into()
    } else {
        prompts::WORKER_FOLLOWUP.into()
    }
}

/// How a reviewer finds a writer's changes: the commit range, not the diff.
pub fn changes_text(base: &str, result: &str, stat: &str) -> String {
    format!(
        prompts::template!(CHANGES_TEXT),
        base = base,
        result = result,
        stat = stat
    )
}

fn worker_prompt_parts(task: &TaskContract) -> (&'static str, &'static str) {
    let binding = if task.changes_code() && has_options_prerequisite(task) {
        OPTIONS_BINDING
    } else {
        ""
    };
    (worker_change_rules(task), binding)
}

pub(super) fn has_options_prerequisite(task: &TaskContract) -> bool {
    let base = format!("{}-options", task.id);
    let base = agents::task_id_base(&base);

    task.depends_on.iter().any(|dependency| {
        dependency == base.as_ref()
            || dependency
                .strip_prefix(base.as_ref())
                .and_then(|suffix| suffix.strip_prefix('-'))
                .is_some_and(|suffix| suffix.parse::<usize>().is_ok_and(|number| number >= 2))
    })
}
