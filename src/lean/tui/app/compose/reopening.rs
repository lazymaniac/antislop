//! A message to a finished task is a correction: the task starts again, and so
//! does every task that builds on it. This counts the finished work that a
//! message would set back that way.

use super::*;
use crate::lean::mail::parse_mail_address;
use crate::lean::tasks::status;
use crate::lean::tui::flow_editor::downstream;
use crate::lean::tui::view::TaskRow;

/// How many finished tasks start again when `recipient` gets a message.
pub(super) fn reopened(view: &View, recipient: &str) -> usize {
    let (id, role) = parse_mail_address(recipient);
    let addressed = |task: &TaskRow| task.id == id || task.uuid.as_deref() == Some(id);
    let addressee = view.tasks.iter().find(|task| addressed(task));
    let finished = view
        .tasks
        .iter()
        .filter(|task| task.status == status::APPROVED);
    if recipient == "all" {
        return finished.count();
    }
    let Some(to) = addressee else { return 0 };
    // A question to the reviewer changes nothing for the others.
    let later = (role == "worker").then(|| downstream(view, &to.id));
    finished
        .filter(|task| {
            task.id == to.id
                || later
                    .as_ref()
                    .is_some_and(|ids| ids.contains(task.id.as_str()))
        })
        .count()
}
