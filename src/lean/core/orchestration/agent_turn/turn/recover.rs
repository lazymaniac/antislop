use super::super::finish::finish;
use super::*;
use crate::lean::core::execution::Lease;
use crate::lean::core::orchestration::RecoveredReply;
use crate::lean::core::state::{RecoveredResult, ScopedOperation};
use crate::lean::mcp::CANCELLED;
use crate::lean::native::TurnDirectory;
use crate::lean::store::parked_turns::{
    Continuation, LaunchAuthority, ParkPolicy, ParkStage, ParkedTask, ParkedTurn,
};
use crate::lean::turn_result::TurnResult;
use std::collections::BTreeSet;
use std::sync::Mutex;

#[path = "recover/held.rs"]
mod held;

pub(super) struct Wait {
    core: Arc<Core>,
    turn: String,
    task: Option<String>,
    cancel: Arc<AtomicBool>,
}

impl Wait {
    pub(super) fn register(core: &Arc<Core>, parked: &ParkedTurn) -> Option<Self> {
        let turn = parked.context.turn_id.clone();
        let conversation = parked.context.conversation.clone();
        let task = parked.task.as_ref().map(|task| task.id.clone());
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut recovered = core.activity.recovered.lock().expect("recovered parks");
            if recovered.contains_key(&turn) {
                return None;
            }
            recovered.insert(
                turn.clone(),
                (conversation.clone(), parked.context.role.clone()),
            );
        }
        core.activity
            .operations
            .lock()
            .expect("operation leases")
            .insert(
                operation_id(&turn),
                ScopedOperation {
                    conversation: conversation.clone(),
                    task: task.clone(),
                    cancel: cancel.clone(),
                },
            );
        if let Some(task) = &task {
            core.activity
                .task_cancels
                .lock()
                .expect("task cancel mutex")
                .insert(task.clone(), (conversation, cancel.clone()));
        }
        Some(Self {
            core: core.clone(),
            turn,
            task,
            cancel,
        })
    }

    /// Lets the owner's role and task start turns again. The wait stays
    /// registered as an operation, so a cancellation still reaches it.
    fn release_role(&self) {
        let activity = &self.core.activity;
        if let Some(task) = &self.task {
            let mut active = activity.task_cancels.lock().expect("task cancel mutex");
            if active
                .get(task)
                .is_some_and(|(_, flag)| Arc::ptr_eq(flag, &self.cancel))
            {
                active.remove(task);
            }
        }
        activity
            .recovered
            .lock()
            .expect("recovered parks")
            .remove(&self.turn);
    }
}

impl Drop for Wait {
    fn drop(&mut self) {
        self.release_role();
        self.core
            .activity
            .operations
            .lock()
            .expect("operation leases")
            .remove(&operation_id(&self.turn));
    }
}

const OPERATION: &str = "park:";

fn operation_id(turn: &str) -> String {
    format!("{OPERATION}{turn}")
}

impl Core {
    fn any_recovering(&self, matches: impl Fn(&str, &str) -> bool) -> bool {
        self.activity
            .recovered
            .lock()
            .expect("recovered parks")
            .values()
            .any(|(conversation, role)| matches(conversation, role))
    }

    pub(in crate::lean) fn park_recovering(&self, conversation: &str, role: &str) -> bool {
        self.any_recovering(|owner, parked| owner == conversation && parked == role)
    }

    pub(in crate::lean) fn task_park_recovering(&self, task: &str) -> bool {
        self.any_recovering(|_, role| task_role(role).is_some_and(|(id, _)| id == task))
    }

    pub(in crate::lean) fn recovered_park_holds_orchestration(&self, conversation: &str) -> bool {
        self.any_recovering(|owner, role| owner == conversation && Self::holds_orchestration(role))
    }

    /// Whether orchestration waits for a parked turn of `role`.
    pub(in crate::lean) fn holds_orchestration(role: &str) -> bool {
        ORCHESTRATION_ROLES.contains(&role)
            || role == PLAN_REVIEWER
            || role.starts_with("planning-")
    }

    pub(in crate::lean::core::orchestration::agent_turn) fn take_recovered_result(
        &self,
        setup: &TurnSetup<'_>,
    ) -> Result<Option<Option<String>>> {
        let key = (setup.conversation.to_owned(), setup.role.clone());
        let Some(result) = self
            .activity
            .recovered_results
            .lock()
            .expect("recovered results")
            .remove(&key)
        else {
            return Ok(None);
        };
        let current = match task_role(&setup.role) {
            Some((task, _)) => self
                .store
                .task_by_id(task)?
                .map(|task| task.input_generation),
            None => None,
        };
        if result.cancel.load(Ordering::SeqCst) {
            return Ok(Some(None));
        }
        Ok((result.plan == setup.plan_id && result.generation == current).then_some(result.answer))
    }

    /// Ends the continuation of a recovered result once the caller that took
    /// it stored its effects. A result nobody took stays owed.
    pub(in crate::lean) fn finish_recovered(&self, conversation: &str, role: &str) {
        let kept = self
            .activity
            .recovered_results
            .lock()
            .expect("recovered results")
            .contains_key(&(conversation.to_owned(), role.to_owned()));
        if !kept
            && !self.fenced()
            && let Err(error) = self.store.finish_role_continuations(conversation, role)
        {
            self.notice(
                conversation,
                &format!("could not record the applied {role} result: {error}"),
            );
        }
    }

    /// The published report used the audit saved before the restart, so nobody
    /// took the recovered result it came from.
    pub(in crate::lean) fn drop_published_audit(&self, conversation: &str, plan: &str) {
        self.activity
            .recovered_results
            .lock()
            .expect("recovered results")
            .retain(|(owner, role), result| {
                owner != conversation || role != AUDITOR || result.plan.as_deref() != Some(plan)
            });
    }

    /// The event at which `turn` settled; what a restart continues for it was
    /// left to do then.
    fn settlement_event(&self, turn: &str) -> Result<Option<u64>> {
        Ok(self.store.park_receipt(turn)?.map(|receipt| receipt.event))
    }

    /// Leaves a result whose effects could not be stored to the next start.
    pub(in crate::lean) fn release_recovered(&self, conversation: &str, role: &str) {
        if let Err(error) =
            self.store
                .release_role_continuations(conversation, role, self.opened_ms)
        {
            self.notice(
                conversation,
                &format!("could not keep the {role} result for the next start: {error}"),
            );
        }
    }

    fn keep_recovered_result(
        &self,
        parked: &ParkedTurn,
        answer: Option<String>,
        cancel: &Arc<AtomicBool>,
    ) {
        let context = &parked.context;
        self.activity
            .recovered_results
            .lock()
            .expect("recovered results")
            .insert(
                (context.conversation.clone(), context.role.clone()),
                RecoveredResult {
                    plan: parked.plan_id.clone(),
                    generation: parked.task.as_ref().map(|task| task.generation),
                    answer,
                    cancel: cancel.clone(),
                    turn: context.turn_id.clone(),
                },
            );
    }

    pub(in crate::lean) fn restore_parks(self: &Arc<Self>) -> Result<()> {
        if self.require_accepting().is_err() {
            return Ok(());
        }
        for (conversation, turn, mail) in self.store.undelivered_parked_mail()? {
            self.store.mark_delivered(&conversation, &[mail], &turn)?;
        }
        for turn in self.store.unsettled_parks(None, None, None)? {
            self.restore_park(&turn)?;
        }
        for turn in self.unapplied_parks()? {
            self.restore_park(&turn)?;
        }
        Ok(())
    }

    /// Settled parks whose results still have to be applied. Those the
    /// conversation moved past are ended here instead.
    pub(in crate::lean) fn unapplied_parks(&self) -> Result<Vec<String>> {
        let mut unapplied = Vec::new();
        for turn in self.store.pending_continuations(None, self.opened_ms)? {
            if self.store.continuation_superseded(&turn)? {
                self.store.finish_continuation(&turn)?;
            } else {
                unapplied.push(turn);
            }
        }
        Ok(unapplied)
    }

    pub(in crate::lean) fn restore_park(self: &Arc<Self>, turn: &str) -> Result<bool> {
        let _lifecycle = self
            .locks
            .session_lifecycle
            .lock()
            .expect("session lifecycle mutex");
        self.require_accepting()?;
        let Some(parked) = self.store.parked_turn(turn)? else {
            return Ok(false);
        };
        let lock = self.turn_lock(&parked.context.conversation, &parked.context.role);
        if lock.try_lock().is_err() {
            return Ok(false);
        }
        if parked.stage == ParkStage::Settled
            && !self.store.take_over_continuation(turn, self.opened_ms)?
        {
            return Ok(false);
        }
        let Some(wait) = Wait::register(self, &parked) else {
            return Ok(false);
        };
        std::thread::spawn(move || run(wait, parked));
        Ok(true)
    }

    /// Cancels results owed to the next start. A cancellation repeats this
    /// after its flags are set, for a caller that released its result meanwhile.
    pub(in crate::lean) fn cancel_released_results(&self, conversation: &str) {
        if let Err(error) = self.cancel_owed_continuations(conversation) {
            self.notice(
                conversation,
                &format!("could not cancel a kept result: {error}"),
            );
        }
    }

    fn recovered_wait_runs(&self, turn: &str) -> bool {
        self.activity
            .operations
            .lock()
            .expect("operation leases")
            .contains_key(&operation_id(turn))
    }

    /// Whether a parked review of `plan` is still being recovered. That recovery
    /// resubmits the plan's interrupted revision before its wait ends, but
    /// releases the role earlier, so `park_recovering` would miss the last part.
    pub(in crate::lean) fn plan_review_recovering(
        &self,
        conversation: &str,
        plan: &str,
    ) -> Result<bool> {
        let recovering: Vec<String> = self
            .activity
            .operations
            .lock()
            .expect("operation leases")
            .iter()
            .filter(|(_, operation)| operation.conversation == conversation)
            .filter_map(|(id, _)| id.strip_prefix(OPERATION).map(str::to_owned))
            .collect();
        let reviewed = Continuation::PlanReview { plan: plan.into() };
        for turn in recovering {
            let parked = self.store.parked_turn(&turn)?;
            if parked.is_some_and(|parked| parked.continuation == reviewed) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn cancel_owed_continuations(&self, conversation: &str) -> Result<()> {
        for turn in self
            .store
            .pending_continuations(Some(conversation), self.opened_ms)?
        {
            if !self.recovered_wait_runs(&turn) {
                self.store.cancel_continuation(&turn)?;
            }
        }
        Ok(())
    }

    pub(in crate::lean) fn cancel_unwaited_parks(&self, conversation: &str) {
        let mut dropped = Vec::new();
        self.activity
            .recovered_results
            .lock()
            .expect("recovered results")
            .retain(|(owner, _), result| {
                if owner != conversation {
                    return true;
                }
                result.cancel.store(true, Ordering::SeqCst);
                dropped.push(result.turn.clone());
                self.recovered_wait_runs(&result.turn)
            });
        let settle = || -> Result<()> {
            for turn in &dropped {
                self.store.cancel_continuation(turn)?;
            }
            self.cancel_owed_continuations(conversation)?;
            for turn in self.store.unsettled_parks(Some(conversation), None, None)? {
                let Some(parked) = self.store.parked_turn(&turn)? else {
                    continue;
                };
                let waited = self
                    .activity
                    .recovered
                    .lock()
                    .expect("recovered parks")
                    .contains_key(&turn);
                let lock = self.turn_lock(conversation, &parked.context.role);
                if !waited && lock.try_lock().is_ok() {
                    self.store.finish_parked(
                        &turn,
                        None,
                        TurnStatus::Cancelled,
                        Some(CANCELLED),
                    )?;
                }
            }
            Ok(())
        };
        if let Err(error) = settle() {
            self.notice(
                conversation,
                &format!("could not cancel a parked turn: {error}"),
            );
        }
    }
}

struct Settled {
    status: TurnStatus,
    answer: Option<String>,
    /// The receipt was already there when this start took the turn over.
    before_start: bool,
}

fn run(wait: Wait, parked: ParkedTurn) {
    let core = wait.core.clone();
    let Err(error) = git::cancelled_by(&wait.cancel, || recover(&wait, &parked)) else {
        return;
    };
    let cancelled = wait.cancel.load(Ordering::SeqCst);
    give_up(&core, &parked, cancelled, error);
    // A forced stop leaves what is still owed to the next start.
    if core.fenced() {
        return;
    }
    // Freed first: the wait's operation would refuse a restart of its task.
    drop(wait);
    if cancelled
        && let Some(owner) = &parked.task
        && let Err(error) = restart_task(&core, &parked.context.conversation, owner)
    {
        let notice = format!("agent restart failed: {error}");
        core.notice(&parked.context.conversation, &notice);
    }
}

/// Keeps the result for the next start, or drops it with its cancelled work.
fn give_up(core: &Core, parked: &ParkedTurn, cancelled: bool, mut error: Error) {
    core.release_recovered(&parked.context.conversation, &parked.context.role);
    if core.fenced() {
        return;
    }
    if cancelled && let Err(failed) = core.store.cancel_continuation(&parked.context.turn_id) {
        error = failed;
    }
    core.notice(
        &parked.context.conversation,
        &format!(
            "could not recover the parked {} turn: {error}",
            parked.context.role
        ),
    );
}

fn recover(wait: &Wait, parked: &ParkedTurn) -> Result<()> {
    let (core, cancel) = (&wait.core, &wait.cancel);
    let conversation = parked.context.conversation.as_str();
    let reply = prepare_reply(core, parked);
    let settled = {
        let lock = core.turn_lock(conversation, &parked.context.role);
        let _guard = mail::lock_cancellable(&lock, cancel);
        settle(core, parked, cancel)?
    };
    let Some(settled) = settled else {
        return Ok(());
    };
    let at_once = held::stores_at_once(core, parked, &settled)?;
    if !at_once {
        held::wait_for_continue(core, conversation, cancel)?;
    }
    if core.fenced() {
        core.release_recovered(conversation, &parked.context.role);
        return Ok(());
    }
    if settled.status == TurnStatus::Cancelled || cancel.load(Ordering::SeqCst) {
        wait.release_role();
        return continue_recovered(wait, parked, settled, false);
    }
    let ended = apply_and_finish(core, parked, &settled, reply, cancel)?;
    wait.release_role();
    if core.fenced() {
        core.release_recovered(conversation, &parked.context.role);
        return Ok(());
    }
    if at_once && core.store.paused(conversation)? {
        return held::answer_new_messages(core, conversation, cancel);
    }
    continue_recovered(wait, parked, settled, ended)
}

/// Applies the result and ends the continuation once nothing is left to apply.
/// Returns whether it did; otherwise `continue_recovered` hands the result on.
fn apply_and_finish(
    core: &Arc<Core>,
    parked: &ParkedTurn,
    settled: &Settled,
    reply: Result<Option<RecoveredReply<'_>>>,
    cancel: &Arc<AtomicBool>,
) -> Result<bool> {
    let reply_turn = parked.task.is_none()
        && matches!(
            parked.continuation,
            Continuation::Orchestration | Continuation::Planning
        );
    let ended = apply_owned(core, parked, settled, reply, cancel)? || reply_turn;
    // Nothing is stored once a forced stop began.
    if ended && !core.fenced() {
        core.store.finish_continuation(&parked.context.turn_id)?;
    }
    Ok(ended)
}

fn prepare_reply<'a>(
    core: &Arc<Core>,
    parked: &'a ParkedTurn,
) -> Result<Option<RecoveredReply<'a>>> {
    let conversation = parked.context.conversation.as_str();
    let upto = parked.attribution.upto_message;
    let turn = parked.context.turn_id.as_str();
    Ok(match parked.continuation {
        Continuation::Orchestration => {
            Some(core.recovered_orchestrator_turn(conversation, upto, turn)?)
        }
        Continuation::Planning => Some(core.recovered_planner_turn(conversation, upto, turn)?),
        _ => None,
    })
}

/// Applies the result where its own caller would have. False when that is left
/// to the work `continue_recovered` starts.
fn apply_owned(
    core: &Arc<Core>,
    parked: &ParkedTurn,
    settled: &Settled,
    reply: Result<Option<RecoveredReply<'_>>>,
    cancel: &Arc<AtomicBool>,
) -> Result<bool> {
    let conversation = parked.context.conversation.as_str();
    let turn = parked.context.turn_id.as_str();
    if let Continuation::PlanReview { plan } = &parked.continuation
        && parked.attribution.inbox.is_empty()
        && core.store.interrupted_revision_job(plan)?.is_none()
    {
        core.resume_proposal_review(conversation, plan, settled.answer.clone(), cancel)?;
        return Ok(true);
    }
    if let Continuation::CodeReview { plan } = &parked.continuation
        && let Some((_, task_id)) = parked.context.role.split_once(':')
    {
        return core.recover_code_review(
            conversation,
            plan,
            task_id,
            turn,
            settled.answer.clone(),
            cancel,
        );
    }
    if let Continuation::Audit { .. } = parked.continuation
        && !parked.attribution.inbox.is_empty()
        && let Some(plan) = &parked.plan_id
    {
        if !core.store.recorded_since_settling(turn, "audit", None)? {
            core.keep_recovered_result(parked, settled.answer.clone(), cancel);
            core.plan_report(conversation, plan, cancel)?;
        }
        return Ok(true);
    }
    if let Some(owner) = &parked.task {
        return apply_owned_task(core, parked, owner, settled, cancel);
    }
    if settled.status != TurnStatus::Done {
        return Ok(false);
    }
    match (reply?, &settled.answer) {
        (Some(reply), Some(answer)) => {
            reply(answer, cancel)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn apply_owned_task(
    core: &Arc<Core>,
    parked: &ParkedTurn,
    owner: &ParkedTask,
    settled: &Settled,
    cancel: &Arc<AtomicBool>,
) -> Result<bool> {
    let conversation = parked.context.conversation.as_str();
    let turn = parked.context.turn_id.as_str();
    let current = {
        let _graph = core.locks.graph();
        core.store.task_by_id(&owner.id)?.filter(|task| {
            task.input_generation == owner.generation
                || matches!(parked.continuation, Continuation::ManualReview { .. })
        })
    };
    let Some(mut task) = current else {
        return Ok(true);
    };
    let approved = task.status == status::APPROVED;
    let done = settled.status == TurnStatus::Done;
    let answer = settled.answer.clone().filter(|_| done);
    match parked.continuation {
        Continuation::IntegrationRepair { .. } | Continuation::ManualReview { .. } if approved => {
            return Ok(true);
        }
        Continuation::IntegrationRepair { .. } => {
            core.recover_integration_repair(conversation, &mut task, turn, answer, cancel)?;
            return Ok(true);
        }
        Continuation::ManualReview { .. } => {
            core.recover_manual_review(conversation, &mut task, (owner, answer), cancel)?;
            return Ok(true);
        }
        _ if !done => {
            let _graph = core.locks.graph();
            core.stop_task(conversation, &mut task, &parked.context.role, cancel)?;
            return Ok(true);
        }
        _ if approved => return Ok(true),
        _ => {}
    }
    let accepted =
        core.store.accepted_plan(conversation)?.as_deref() == Some(task.plan_id.as_str());
    if accepted
        && owner.round > 0
        && task.round == owner.round
        && matches!(
            parked.continuation,
            Continuation::TaskWorker { .. } | Continuation::TaskReview { .. }
        )
        && let Some(answer) = answer
    {
        core.recover_task_execution(conversation, &mut task, parked, answer, cancel)?;
        return Ok(true);
    }
    Ok(false)
}

/// Hands the settled turn on. A cancellation that comes first drops what the
/// turn still owed; one that comes later reaches the work started here.
fn continue_recovered(
    wait: &Wait,
    parked: &ParkedTurn,
    settled: Settled,
    ended: bool,
) -> Result<()> {
    let (core, cancel) = (&wait.core, &wait.cancel);
    let conversation = parked.context.conversation.as_str();
    let kept = settled.status != TurnStatus::Cancelled
        && !cancel.load(Ordering::SeqCst)
        && hand_on(core, parked, settled, ended, cancel)?;
    if cancel.load(Ordering::SeqCst) {
        drop_result(core, &parked.context.turn_id)?;
        if parked.task.is_none() && kept {
            cancel_started_followups(core, conversation);
        }
    }
    match &parked.task {
        Some(owner) => restart_task(core, conversation, owner),
        None => Ok(()),
    }
}

/// Keeps a result for the work that takes it, or ends its continuation, and
/// starts what follows the turn. Returns whether the result was kept.
fn hand_on(
    core: &Arc<Core>,
    parked: &ParkedTurn,
    settled: Settled,
    ended: bool,
    cancel: &Arc<AtomicBool>,
) -> Result<bool> {
    let revision = match &parked.continuation {
        Continuation::PlanReview { plan } => core.store.interrupted_revision_job(plan)?,
        _ => None,
    };
    let kept = !ended
        && match (&parked.continuation, &parked.task) {
            (Continuation::Audit { plan }, _) => audit_left(core, parked, plan)?,
            (Continuation::PlanReview { .. }, _) => revision.is_some(),
            (_, Some(owner)) => continue_task(core, parked, owner, &settled, cancel)?,
            (_, None) => false,
        };
    if kept && parked.task.is_none() {
        core.keep_recovered_result(parked, settled.answer, cancel);
    }
    if !ended && !kept && !cancel.load(Ordering::SeqCst) {
        core.store.finish_continuation(&parked.context.turn_id)?;
    }
    start_followups(core, parked, revision, cancel)?;
    Ok(kept)
}

fn audit_left(core: &Core, parked: &ParkedTurn, plan: &str) -> Result<bool> {
    let floor = core.settlement_event(&parked.context.turn_id)?;
    let conversation = &parked.context.conversation;
    Ok(parked.attribution.inbox.is_empty()
        && !core.store.plan_reported_since(conversation, plan, floor)?)
}

fn drop_result(core: &Core, turn: &str) -> Result<()> {
    forget_result(core, turn);
    core.store.cancel_continuation(turn)?;
    Ok(())
}

fn forget_result(core: &Core, turn: &str) {
    core.activity
        .recovered_results
        .lock()
        .expect("recovered results")
        .retain(|_, result| result.turn != turn);
}

/// Reaches a review or revision that registered after the cancellation passed.
fn cancel_started_followups(core: &Core, conversation: &str) {
    core.cancel(conversation);
}

pub(super) fn start_followups(
    core: &Arc<Core>,
    parked: &ParkedTurn,
    revision: Option<(String, store::PlanRevision)>,
    cancel: &AtomicBool,
) -> Result<()> {
    let conversation = parked.context.conversation.as_str();
    if cancel.load(Ordering::SeqCst) {
        return Ok(());
    }
    let floor = core.settlement_event(&parked.context.turn_id)?;
    if let Continuation::Audit { plan } = &parked.continuation
        && parked.attribution.inbox.is_empty()
    {
        continue_audit(core, parked, (plan, floor), cancel)?;
    }
    if let Some((request_key, revision)) = revision {
        submit_followup_revision(core, conversation, &request_key, revision)?;
    }
    if let Some(plan) = core.store.accepted_plan(conversation)?
        && (core.has_runnable_dependents(&plan)?
            || (parked.task.is_some() && plan_ready_for_audit(core, &plan)?))
    {
        core.continue_plan_unless(conversation, &plan, floor, cancel)?;
    }
    wake_followups(core, conversation, cancel)
}

fn continue_audit(
    core: &Arc<Core>,
    parked: &ParkedTurn,
    (plan, floor): (&str, Option<u64>),
    cancel: &AtomicBool,
) -> Result<()> {
    let conversation = parked.context.conversation.as_str();
    let turn = parked.context.turn_id.as_str();
    if core.store.plan_reported_since(conversation, plan, floor)? {
        forget_result(core, turn);
        return core.store.finish_continuation(turn);
    }
    core.continue_plan_unless(conversation, plan, floor, cancel)
}

fn submit_followup_revision(
    core: &Arc<Core>,
    conversation: &str,
    request_key: &str,
    revision: store::PlanRevision,
) -> Result<()> {
    let from_planner = core
        .store
        .last_orchestration_turn(conversation)?
        .is_some_and(|turn| turn.role == PLANNER);
    core.submit_revision(conversation, request_key, revision, &[], from_planner)?;
    Ok(())
}

fn wake_followups(core: &Arc<Core>, conversation: &str, cancel: &AtomicBool) -> Result<()> {
    core.wake_unless(conversation, cancel);
    let reviews = [PLAN_REVIEWER, AUDITOR].into_iter().any(|role| {
        core.store
            .pending_mail(conversation, role)
            .is_ok_and(|mail| !mail.is_empty())
    });
    if reviews && !cancel.load(Ordering::SeqCst) {
        core.resume_agent_reviews(conversation)?;
    }
    Ok(())
}

/// Returns whether the task's next run takes the kept result.
fn continue_task(
    core: &Arc<Core>,
    parked: &ParkedTurn,
    owner: &ParkedTask,
    settled: &Settled,
    cancel: &Arc<AtomicBool>,
) -> Result<bool> {
    let conversation = parked.context.conversation.as_str();
    let _graph = core.locks.graph();
    let current = core
        .store
        .task_by_id(&owner.id)?
        .filter(|task| task.input_generation == owner.generation);
    let Some(mut task) = current else {
        return Ok(false);
    };
    if settled.status != TurnStatus::Done {
        core.stop_task(conversation, &mut task, &parked.context.role, cancel)?;
        return Ok(false);
    }
    let kept = needs_recovered_result(core, parked, &task, settled)?;
    if kept {
        core.keep_recovered_result(parked, settled.answer.clone(), cancel);
    }
    core.store.requeue_recovered_task(&owner.id)?;
    Ok(kept)
}

/// Starts the agent restart the user asked for while the turn was parked.
fn restart_task(core: &Arc<Core>, conversation: &str, owner: &ParkedTask) -> Result<()> {
    let restart = core
        .activity
        .task_restarts
        .lock()
        .expect("task restart mutex")
        .remove(&owner.id);
    if let Some(mut request) = restart {
        request.freshness_token =
            core.task_freshness_token(conversation, &request.plan, &request.task)?;
        core.recover_task(request)?;
    }
    Ok(())
}

fn needs_recovered_result(
    core: &Core,
    parked: &ParkedTurn,
    task: &Task,
    settled: &Settled,
) -> Result<bool> {
    let conversation = parked.context.conversation.as_str();
    Ok(match parked.continuation {
        Continuation::TaskReview { .. } => core
            .store
            .pending_mail(conversation, &format!("worker:{}", task.id))?
            .is_empty(),
        Continuation::TaskWorker { .. } => {
            let completed = settled.answer.as_deref().is_some_and(|answer| {
                matches!(TurnResult::decode(answer), TurnResult::Completed { .. })
            });
            let approved = task
                .verdict
                .as_ref()
                .is_some_and(|verdict| verdict["approved"] == true);
            !completed || approved
        }
        _ => false,
    })
}

/// A turn restored after its receipt: only its continuation is left.
fn settled_before_restart(core: &Core, parked: &ParkedTurn, status: TurnStatus) -> Result<Settled> {
    let id = parked.context.turn_id.as_str();
    let answer = match status {
        TurnStatus::Done => match core.store.submitted_result(id)? {
            Some(result) => Some(result),
            None => core
                .store
                .turn_final_answer(&parked.context.conversation, id)?,
        },
        _ => None,
    };
    Ok(Settled {
        status,
        answer,
        before_start: true,
    })
}

fn settle(core: &Arc<Core>, parked: &ParkedTurn, cancel: &AtomicBool) -> Result<Option<Settled>> {
    let id = parked.context.turn_id.as_str();
    if let Some(receipt) = core.store.park_receipt(id)? {
        return settled_before_restart(core, parked, receipt.status).map(Some);
    }
    let turn = core
        .store
        .turn_by_id(id)?
        .ok_or_else(|| Error::Invalid("the parked turn no longer exists".into()))?;
    let inbox = core
        .store
        .pending_mail(&parked.context.conversation, &parked.context.role)?
        .into_iter()
        .filter(|mail| parked.attribution.inbox.contains(&mail.id))
        .collect::<Vec<_>>();
    let context = &parked.context;
    let (_, handoff, _) = core.interview_session(&context.conversation, &context.role, None)?;
    let state = restored_state(parked, turn, inbox, handoff);
    let events = TurnEvents::new(core, &state);
    *events.park_claim.borrow_mut() = Some(None);
    let outcome = resume(core, parked, &state, &events, cancel).and_then(|outcome| {
        require(!cancel.load(Ordering::SeqCst), CANCELLED)?;
        Ok(outcome)
    });
    let answer = finish(core, outcome, events, cancel)?;
    Ok(core.store.park_receipt(id)?.map(|receipt| Settled {
        status: receipt.status,
        answer,
        before_start: false,
    }))
}

fn restored_state<'a>(
    parked: &'a ParkedTurn,
    turn: store::Turn,
    inbox: Vec<store::Mail>,
    handoff: bool,
) -> TurnState<'a> {
    let context = &parked.context;
    TurnState {
        session_policy: match &parked.policy {
            ParkPolicy::Role => SessionPolicy::Role,
            ParkPolicy::Independent => SessionPolicy::Independent,
            ParkPolicy::TaskRound { task, round } => SessionPolicy::TaskRound {
                task: task.clone(),
                round: *round,
            },
        },
        conversation: &context.conversation,
        role: context.role.clone(),
        profile: Err(Error::Invalid(
            "a parked turn keeps its launch settings".into(),
        )),
        cwd: context.cwd.clone(),
        add_dirs: context.add_dirs.clone(),
        provider: context.provider.clone(),
        resume: parked.identity.clone(),
        decision: None,
        handoff,
        // The parked session is the one that must go on.
        replace_session: false,
        inbox,
        history_mail: parked.attribution.history_mail.iter().copied().collect(),
        comments: parked.attribution.comments.clone(),
        blocked: Vec::new(),
        upto_message: parked.attribution.upto_message,
        turn,
    }
}

fn resume(
    core: &Arc<Core>,
    parked: &ParkedTurn,
    state: &TurnState<'_>,
    events: &TurnEvents<'_>,
    cancel: &AtomicBool,
) -> Result<agent::Outcome> {
    let id = state.turn.id.as_str();
    let restored = parked
        .inputs
        .iter()
        .map(|input| input.with_body(|body| core.store.content.read(body)))
        .collect::<Result<Vec<_>>>()?;
    let inputs = Arc::new(Mutex::new(TurnInputs::restore(restored)));
    let handler = tool_handler(core, state, inputs.clone());
    let prompt = core.store.content.read(&parked.original.prompt)?;
    let run = park::ParkedRun {
        core,
        state,
        inputs: &inputs,
        handler: &handler,
        cancel,
        events,
        prompt: &prompt,
        // A profile with a fallback never parks, so this prompt is complete.
        relies_on_live_cli: false,
        caller: caller_for(&parked.continuation),
    };
    let _execution = wait_until_due(&run, parked)?;
    let claim = core
        .store
        .claim_parked(id)?
        .ok_or_else(|| Error::Invalid("the parked turn was already woken".into()))?;
    *events.park_claim.borrow_mut() = Some(Some(claim.token));
    if let Some(text) = core.store.submitted_result(id)? {
        return Ok(agent::Outcome {
            session: claim.parked.identity,
            text,
        });
    }
    require(
        claim.authority != LaunchAuthority::Settled,
        "the turn completed but its result was not retained",
    )?;
    check_retained_inputs(core, state)?;
    let spec = restored_spec(core, parked, claim.parked.identity)?;
    let native = core.native.prepare_scoped(
        core,
        state.conversation,
        &state.role,
        &spec,
        &parked.session_scope,
    )?;
    let mut prepared = PreparedAgent {
        signature: parked.spec.signature.clone(),
        spec,
        scope: parked.session_scope.clone(),
        native,
    };
    run.attach(&prepared)?;
    let send = run.next_send(&claim.authority)?;
    run::drive(&run, &mut prepared, send).map_err(|failed| failed.error)
}

fn restored_spec(core: &Core, parked: &ParkedTurn, resume: Option<String>) -> Result<agent::Spec> {
    let provider = agent::provider(&parked.context.provider)?;
    let spec = &parked.spec;
    Ok(agent::Spec {
        provider,
        binary: spec.binary.clone(),
        args: spec.args.clone(),
        model: spec.model.clone(),
        effort: spec.effort.clone(),
        cwd: parked.context.cwd.clone(),
        runtime: core.state.clone(),
        add_dirs: parked.context.add_dirs.clone(),
        resume,
    })
}

fn wait_until_due(run: &park::ParkedRun<'_>, parked: &ParkedTurn) -> Result<Lease> {
    let core = run.core;
    let id = run.state.turn.id.as_str();
    let since = core.native.park_now_ms();
    let mut backoff = park::DiscoveryBackoff::new(None);
    loop {
        run.require_live()?;
        let finished = core.store.submitted_result(id)?.is_some();
        if !finished && core.store.launch_authority(id)? == LaunchAuthority::Blocked {
            if backoff.due() {
                let found = recorded_identity(core, parked)?;
                backoff.looked();
                if let Some(identity) = found {
                    core.store.bind_turn_identity(id, &identity)?;
                    continue;
                }
                backoff.missed();
                if backoff.first_report() {
                    let screen = core.store.content.read(&parked.raw_screen)?;
                    run.report_lost_session(&screen);
                }
            }
        } else if finished
            || core.native.park_now_ms() >= park::wake_due(&core.native, parked.reset_at_ms, since)
                && !run.paused()?
        {
            let lease =
                core.execution
                    .enter(id, run.state.conversation, &run.state.role, run.cancel)?;
            if finished || !run.paused()? {
                run.require_live()?;
                return Ok(lease);
            }
            continue;
        }
        std::thread::sleep(park::TICK);
    }
}

fn recorded_identity(core: &Core, parked: &ParkedTurn) -> Result<Option<String>> {
    let id = parked.context.turn_id.as_str();
    let launches = core.store.launches(id)?;
    let found = launches
        .iter()
        .flat_map(|launch| {
            launch.resume.as_deref().into_iter().chain(
                launch
                    .metadata
                    .iter()
                    .filter_map(|item| item.strip_prefix("session:")),
            )
        })
        .collect::<BTreeSet<_>>();
    if !found.is_empty() {
        return Ok((found.len() == 1)
            .then(|| found.into_iter().next().map(str::to_owned))
            .flatten());
    }
    let since = launches.iter().map(|launch| launch.started_ms).min();
    match since.filter(|_| parked.context.provider == "codex") {
        Some(since) => rollout_session(core, parked, since),
        None => Ok(None),
    }
}

fn rollout_session(core: &Core, parked: &ParkedTurn, since_ms: i64) -> Result<Option<String>> {
    let id = parked.context.turn_id.as_str();
    let former = core.store.cwd_moved_from(id, &parked.context.cwd)?;
    let ran_in = TurnDirectory {
        current: &parked.context.cwd,
        former: former.as_deref(),
    };
    Ok(core.native.codex_rollout(ran_in, id, since_ms))
}

fn caller_for(continuation: &Continuation) -> TurnCaller {
    match continuation {
        Continuation::IntegrationRepair { .. } => TurnCaller::IntegrationRepair,
        Continuation::ManualReview { .. } => TurnCaller::ManualReview,
        _ => TurnCaller::Role,
    }
}

fn plan_ready_for_audit(core: &Core, plan: &str) -> Result<bool> {
    let tasks = core.store.plan(plan)?;
    let active = tasks
        .iter()
        .filter(|task| task.spec["deferred"] != true)
        .collect::<Vec<_>>();
    Ok(!active.is_empty() && active.iter().all(|task| task.status == status::APPROVED))
}
