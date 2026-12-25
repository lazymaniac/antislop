//! What the user reads while the runtime itself checks a finished result: the
//! agents are idle then, so "working" alone would be misleading.
use super::*;
use crate::lean::tui::view::{CheckStep, duration};

/// The task's state word: its status, unless project checks run right now.
pub fn state_label(row: &TaskRow) -> &str {
    match &row.check {
        Some(check) if check.step == CheckStep::Waiting => "waits for project checks",
        Some(_) => "project checks",
        None => status_label(&row.status),
    }
}

/// The current step in one line, the most important part first.
pub fn check_activity(row: &TaskRow) -> Option<String> {
    let check = row.check.as_ref()?;
    let elapsed = check.since_ms.map(|since| {
        duration(
            crate::lean::store::now_ms()
                .saturating_sub(since)
                .max(0)
                .unsigned_abs(),
        )
    });
    let (head, tail) = match &check.step {
        CheckStep::Waiting => ("another task's checks run first".to_owned(), None),
        CheckStep::Running {
            command,
            position,
            total,
            at_base,
            ..
        } => {
            let place = if *at_base {
                "failed; now on the code before this task"
            } else {
                "running"
            };
            (
                format!("check {position}/{total} {place}"),
                Some(command.clone()),
            )
        }
    };
    Some(
        [Some(head), elapsed, tail]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · "),
    )
}

/// Explains, in an agent's terminal, why this agent is not working now.
pub fn terminal_notice(view: &View, role: &str) -> Option<String> {
    let row = owned_task(view, role)?;
    Some(format!(
        "The worker has finished; antislop checks its result, then the review starts. {}",
        check_activity(row)?
    ))
}

/// The live output of the command that checks this agent's task right now.
pub fn check_log<'a>(view: &'a View, role: &str) -> Option<&'a std::path::Path> {
    match &owned_task(view, role)?.check.as_ref()?.step {
        CheckStep::Running { log, .. } => Some(log.as_path()),
        CheckStep::Waiting => None,
    }
}

/// The task of a worker or reviewer in its current round; `role#rN` names an
/// earlier round, which the present checks say nothing about.
fn owned_task<'a>(view: &'a View, role: &str) -> Option<&'a TaskRow> {
    let (_, owner) = role.split_once(':')?;
    view.tasks
        .iter()
        .find(|row| row.id == owner || row.uuid.as_deref() == Some(owner))
}
