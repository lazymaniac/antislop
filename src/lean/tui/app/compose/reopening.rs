//! A message to a finished task is a correction: the task starts again, and so
//! does every task that builds on it. This counts the finished work that a
//! message would set back that way.

use super::*;
use crate::lean::mail::parse_mail_address;
use crate::lean::tasks::status;
use crate::lean::tui::flow_editor::depends_transitively;
use crate::lean::tui::view::TaskRow;

/// How many finished tasks start again when `recipient` gets a message.
pub(super) fn reopened(view: &View, recipient: &str) -> usize {
    let (id, role) = parse_mail_address(recipient);
    let addressed = |task: &TaskRow| task.id == id || task.uuid.as_deref() == Some(id);
    let addressee = view.tasks.iter().find(|task| addressed(task));
    let starts_again = |task: &&TaskRow| {
        recipient == "all"
            || addressee.is_some_and(|to| {
                // A question to the reviewer changes nothing for the others.
                task.id == to.id || role == "worker" && depends_transitively(view, &task.id, &to.id)
            })
    };
    let finished = |task: &&TaskRow| task.status == status::APPROVED;
    view.tasks
        .iter()
        .filter(finished)
        .filter(starts_again)
        .count()
}
