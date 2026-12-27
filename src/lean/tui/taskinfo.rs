//! One interpretation of a task row, shared by the graph cards and the
//! details screen. Round, activity, cause, next step,
//! effect, obligation coverage and integration are read here and only here,
//! so both views can never tell different stories about the same task.

use super::super::tasks::status;
use super::view::{TaskRow, View, clean, status_label};
use unicode_width::UnicodeWidthStr;

/// The round a card may show. `None` before the first round has started:
/// a task that never ran never claims a quiet `r1`.
pub fn round_shown(round: u64) -> Option<String> {
    (round >= 1).then(|| format!("r{round}"))
}

fn one_line(text: &str) -> String {
    clean(text)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Tasks this one waits on, by id: the named dependencies that are not
/// approved yet. An empty list on a queued task stays unexplained, because
/// the daemon reports a real reason when it has one and the frontend never
/// guesses a parallel limit or a write conflict.
pub fn waiting_on<'a>(view: &'a View, row: &TaskRow) -> Vec<&'a str> {
    awaited(view, row)
        .map(|parent| parent.id.as_str())
        .collect()
}

/// The same tasks by what people call them.
pub fn waiting_on_names<'a>(view: &'a View, row: &TaskRow) -> Vec<&'a str> {
    awaited(view, row).map(TaskRow::name).collect()
}

fn awaited<'a>(view: &'a View, row: &TaskRow) -> impl Iterator<Item = &'a TaskRow> {
    view.tasks
        .iter()
        .filter(|parent| row.depends_on.iter().any(|dep| dep == &parent.id))
        .filter(|parent| parent.status != status::APPROVED)
}

/// Why the task stopped short of approval; `None` while it still runs.
/// A stop the daemon did not explain says so instead of inventing a cause.
pub fn cause(row: &TaskRow) -> Option<String> {
    if !matches!(
        row.status.as_str(),
        status::FAILED | status::NEEDS_USER | status::WAITING | status::SKIPPED
    ) {
        return None;
    }
    let reason = row.reason.as_deref().map(one_line).unwrap_or_default();
    Some(if reason.is_empty() {
        "cause not reported".to_owned()
    } else {
        reason
    })
}

/// The worker's state word with its round, alone: what a card's state line
/// holds. The waiting reason and the stop cause get their own line
/// ([`worker_activity`]), so a long wait or a provider never crowds the
/// state out, and the state never has to repeat them.
pub fn worker_status(row: &TaskRow) -> String {
    let round = round_shown(row.round).map_or_default(|round| format!(" {round}"));
    match row.status.as_str() {
        status::REVIEWING => format!("awaiting verdict{round}"),
        _ => format!("{}{round}", state_label(row)),
    }
}

/// The reviewer's state word with its round, alone, for a card's state line.
pub fn reviewer_status(row: &TaskRow) -> String {
    let round = round_shown(row.round).map_or_default(|round| format!(" {round}"));
    match row.status.as_str() {
        status::REVIEWING => format!("checking{round}"),
        status::FAILED | status::NEEDS_USER => format!("rejected{round}"),
        status::WORKING if row.check.is_some() => format!("waits for project checks{round}"),
        status::PROPOSED | status::QUEUED | status::WORKING => format!("waits for worker{round}"),
        other => format!("{}{round}", status_label(other)),
    }
}

/// What one agent is really doing right now, cleaned to a single line:
/// only while its turn runs, and never the bare "starting turn" placeholder.
/// Every view that shows live activity asks here, so no view can show the
/// placeholder as work or carry activity its turn has already stopped.
pub fn doing(view: &View, key: &str) -> Option<String> {
    let agent = view.agents.get(key)?;
    if !agent.running {
        return None;
    }
    let text = clean(&agent.activity)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!text.is_empty() && text != "starting turn").then_some(text)
}

fn parked(view: &View, role: &str, row: &TaskRow) -> Option<String> {
    view.agents
        .get(&format!("{role}:{}", row.id))?
        .parked
        .clone()
}

/// Live activity for the task card follows the currently executing phase.
pub fn task_activity(view: &View, row: &TaskRow) -> Option<String> {
    if row.status == status::REVIEWING {
        reviewer_activity(view, row)
    } else {
        worker_activity(view, row)
    }
}

/// The worker's own line under the state: what it is doing while it runs,
/// the concrete dependencies it waits for while queued, or the cause it
/// stopped with. Independent of the state word and the provider, and
/// `None` when there is nothing of the sort to say.
pub fn worker_activity(view: &View, row: &TaskRow) -> Option<String> {
    if let Some(parked) = parked(view, "worker", row) {
        return Some(parked);
    }
    if let Some(check) = check_activity(row) {
        return Some(check);
    }
    if row.status == status::WORKING
        && let Some(doing) = doing(view, &format!("worker:{}", row.id))
    {
        return Some(format!("doing: {doing}"));
    }
    match row.status.as_str() {
        status::QUEUED => {
            let waiting = waiting_on_names(view, row);
            (!waiting.is_empty()).then(|| format!("waits for {}", waiting.join("; ")))
        }
        status::FAILED | status::NEEDS_USER | status::WAITING | status::SKIPPED => cause(row),
        _ => None,
    }
}

/// The reviewer's own line under its state, read the same way: what its
/// check is doing while it runs, or the cause a rejection stopped with.
pub fn reviewer_activity(view: &View, row: &TaskRow) -> Option<String> {
    if let Some(parked) = parked(view, "reviewer", row) {
        return Some(parked);
    }
    if row.status == status::REVIEWING
        && let Some(doing) = doing(view, &format!("reviewer:{}", row.id))
    {
        return Some(format!("doing: {doing}"));
    }
    match row.status.as_str() {
        status::FAILED | status::NEEDS_USER => cause(row),
        _ => None,
    }
}

/// The one wording for a finished round that stated no effect.
mod effects;
mod project_check;
pub use effects::{
    coverage_full, coverage_short, effect_front, effect_line, integration_detail,
    integration_label, integration_line, settled_total,
};
pub use project_check::{check_activity, check_log, state_label, terminal_notice};

/// The bottom line of a task card: the reviewer shows the coverage it
/// accounts for, both roles show how the result landed, concrete
/// dependencies and the count of messages follow. Parts that do not fit
/// the card drop from the right, so the line never overlaps a card edge.
pub fn card_meta(
    role: &str,
    view: &View,
    row: &TaskRow,
    width: usize,
    theme: &super::Theme,
) -> String {
    let separator = format!(" {} ", theme.chrome("·"));
    let mut parts: Vec<String> = Vec::new();
    if role == "reviewer" {
        parts.push(coverage_short(row));
    }
    parts.push(integration_label(row));
    let waiting = waiting_on(view, row);
    if !waiting.is_empty() {
        parts.push(format!("D:{}", waiting.join("+")));
    }
    let mail: u32 = view
        .links
        .iter()
        .filter(|((from, to), _)| {
            from.ends_with(&format!(":{}", row.id)) || to.ends_with(&format!(":{}", row.id))
        })
        .map(|(_, link)| link.count)
        .sum();
    if mail > 0 {
        parts.push(format!("M{mail}"));
    }
    if let Some(meta) = view.task_meta.get(&row.id) {
        if meta.deferred {
            parts.push(theme.chrome("⏸ HELD"));
        }
        if !meta.acceptance_criteria.is_empty() {
            parts.push(format!(
                "C:{}",
                meta.acceptance_criteria
                    .iter()
                    .map(|c| c.id.as_str())
                    .collect::<Vec<_>>()
                    .join("+")
            ));
        }
    }
    while parts.len() > 1 && UnicodeWidthStr::width(parts.join(&separator).as_str()) > width {
        parts.pop();
    }
    parts.join(&separator)
}

/// What the viewer can do next, naming only keys the frontend really
/// handles: R resumes a settled plan, `u`
/// opens unblock, `c` comments, Enter opens details.
pub fn next_step(view: &View, row: &TaskRow) -> String {
    match row.status.as_str() {
        status::PROPOSED => "next: accept the reviewed plan to start execution".to_owned(),
        status::QUEUED => {
            let waiting = waiting_on_names(view, row);
            if waiting.is_empty() {
                "next: starts when its place in the queue comes; no reason reported".to_owned()
            } else {
                format!("next: waits for {}", waiting.join("; "))
            }
        }
        status::WORKING if row.check.is_some() => {
            "next: the worker has finished; the review starts after the project checks".to_owned()
        }
        status::WORKING => "next: the worker is running; Enter opens its details".to_owned(),
        status::REVIEWING => "next: the reviewer is checking; Enter opens its details".to_owned(),
        status::WAITING => {
            "next: finish the login or wait out the limit, then R resumes".to_owned()
        }
        status::FAILED | status::NEEDS_USER => {
            "next: u unblocks, c comments; R resumes once the plan settles".to_owned()
        }
        status::APPROVED => format!("done: {}", integration_label(row)),
        _ => "next: R resumes".to_owned(),
    }
}

#[cfg(test)]
#[cfg(test)]
#[path = "taskinfo/tests.rs"]
mod tests;
