//! A manual review restored after a restart: its turn settled, and its outcome
//! is stored under the same locks and checks as one that ran here.
use super::outcome::{self, Answer, Subject};
use super::*;
use crate::lean::store::parked_turns::ParkedTask;

impl Core {
    /// `parked` is what the turn was parked on and the answer it left.
    pub(in crate::lean) fn recover_manual_review(
        self: &Arc<Self>,
        conversation: &str,
        task: &mut Task,
        parked: (&ParkedTask, Option<String>),
        cancel: &Arc<AtomicBool>,
    ) -> Result<()> {
        let subject = restored_subject(task, parked.0)?;
        if applied(task, &subject) {
            return Ok(());
        }
        let mut work = restored_work(self, conversation, task, cancel)?;
        let source = self.locks.source(conversation);
        let primary = self.locks.primary(&work.project)?;
        let _held = match scope::both(&source, &primary, cancel) {
            Ok(held) => held,
            Err(error) => return restarting(self, &work.task.id, error),
        };
        let answer = Answer::decode(parked.1.as_deref())?;
        outcome::store(self, &mut work, &subject, answer)?;
        if self.fenced() {
            return Ok(());
        }
        *task = work.task;
        self.apply_review_mail(conversation, &task.plan_id, &task.id)
    }
}

fn applied(task: &Task, subject: &Subject) -> bool {
    task.status == status::NEEDS_USER
        && task
            .verdict
            .as_ref()
            .is_some_and(|verdict| verdict["result"] == subject.snapshot.as_str())
}

/// A restart asked for while waiting for the locks takes the task from the
/// review; any other cancellation is the caller's to record.
fn restarting(core: &Core, task: &str, error: Error) -> Result<()> {
    let restarts = core
        .activity
        .task_restarts
        .lock()
        .expect("task restart mutex");
    if restarts.contains_key(task) {
        Ok(())
    } else {
        Err(error)
    }
}

fn restored_subject(task: &Task, owner: &ParkedTask) -> Result<Subject> {
    let recorded = task
        .feedback
        .as_ref()
        .map(|feedback| &feedback["manual_review"])
        .filter(|review| review["round"] == owner.round)
        .and_then(|review| review["result"].as_str());
    let current = task.input_generation == owner.generation && task.round == owner.round;
    Ok(Subject {
        generation: owner.generation,
        round: owner.round,
        base: started_on(task.base.as_deref(), "base", current)?,
        snapshot: started_on(recorded.or(task.result.as_deref()), "snapshot", current)?,
        restored: true,
    })
}

/// A task that moved on may have lost what the review was started on; its
/// outcome is then discarded, not failed.
fn started_on(value: Option<&str>, name: &str, current: bool) -> Result<String> {
    require(
        value.is_some() || !current,
        &format!("manual recovery review has no recorded {name}"),
    )?;
    Ok(value.unwrap_or_default().to_owned())
}

fn restored_work(
    core: &Core,
    conversation: &str,
    task: &Task,
    cancel: &Arc<AtomicBool>,
) -> Result<RecoveryWork> {
    let token = core.task_freshness_token(conversation, &task.plan_id, &task.id)?;
    Ok(RecoveryWork {
        req: TaskRecoveryRequest {
            conversation: conversation.to_owned(),
            plan: task.plan_id.clone(),
            task: task.id.clone(),
            action: RecoveryAction::ReviewManualSnapshot,
            freshness_token: token.clone(),
            message: None,
            consent_files: None,
        },
        actor: "user".into(),
        project: PathBuf::from(core.store.conversation(conversation)?.project),
        config: core.config_snapshot(),
        spec: serde_json::from_value(task.spec.clone())?,
        task: task.clone(),
        token,
        integrated_files: Vec::new(),
        preserved_branch: None,
        notice: None,
        cancel: cancel.clone(),
        interrupted: None,
    })
}
