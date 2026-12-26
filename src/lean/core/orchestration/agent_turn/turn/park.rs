//! Parking a turn on a provider limit and waking it in process. The turn
//! keeps its thread, scheduler reservation and locks, and gives up only the
//! execution slot. What may be typed on waking is decided by the durable
//! submission record, never by the screen.

use super::*;
use crate::lean::agent::PromptOrigin;
use crate::lean::core::orchestration::approvals::approver;
use crate::lean::mcp::{self, CANCELLED};
use crate::lean::native::transport::DurableSubmitHook;
use crate::lean::store::parked_turns::{
    Attribution, Continuation, LaunchAuthority, LaunchEvidence, ParkPolicy, ParkRequest, ParkedSpec,
};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(super) const TICK: Duration = Duration::from_millis(100);
const DISCOVERY_MIN: Duration = Duration::from_secs(1);
const DISCOVERY_MAX: Duration = Duration::from_secs(60);

pub(super) struct DiscoveryBackoff {
    looked: Option<Instant>,
    interval: Duration,
    reported: bool,
}

impl DiscoveryBackoff {
    pub(super) fn new(looked: Option<Instant>) -> Self {
        Self {
            looked,
            interval: DISCOVERY_MIN,
            reported: false,
        }
    }

    pub(super) fn due(&self) -> bool {
        self.looked.is_none_or(|at| at.elapsed() >= self.interval)
    }

    pub(super) fn looked(&mut self) {
        self.looked = Some(Instant::now());
    }

    pub(super) fn missed(&mut self) {
        self.interval = (self.interval * 2).min(DISCOVERY_MAX);
    }

    pub(super) fn first_report(&mut self) -> bool {
        !std::mem::replace(&mut self.reported, true)
    }

    pub(super) fn reported(&self) -> bool {
        self.reported
    }
}

/// The next prompt to type, as the durable record names it.
pub(super) struct Send {
    pub(super) text: String,
    pub(super) origin: PromptOrigin,
    pub(super) attempt: u32,
}

impl Send {
    pub(super) fn original(prompt: &str) -> Self {
        Self {
            text: prompt.into(),
            origin: PromptOrigin::Original,
            attempt: 0,
        }
    }
}

/// What a turn keeps while its CLI runs, parks and wakes.
#[derive(Clone, Copy)]
pub(super) struct ParkedRun<'a> {
    pub(super) core: &'a Core,
    pub(super) state: &'a TurnState<'a>,
    pub(super) inputs: &'a Arc<Mutex<TurnInputs>>,
    pub(super) handler: &'a Arc<mcp::Handler>,
    pub(super) cancel: &'a AtomicBool,
    pub(super) events: &'a TurnEvents<'a>,
    pub(super) prompt: &'a str,
    pub(super) caller: TurnCaller,
}

impl ParkedRun<'_> {
    /// Connects a session to this turn and records its launch, before
    /// anything is typed into it.
    pub(super) fn attach(&self, prepared: &PreparedAgent) -> Result<()> {
        let native = &prepared.native;
        native.set_tool_handler(self.handler.clone())?;
        native.set_protocol_observer(protocol_observer(self.core, self.state))?;
        native.set_approver(approver(
            self.core,
            self.state.conversation,
            &self.state.role,
            &self.state.turn.id,
            &prepared.spec,
        ))?;
        native.set_durable_submit_hook(Some(self.submit_hook()))?;
        self.core.store.record_launch(
            &self.state.turn.id,
            &LaunchEvidence {
                invocation: native.invocation().into(),
                resume: native.verified_identity(),
                pid: native.pid(),
                started_ms: native.started_ms(),
                metadata: Vec::new(),
            },
        )
    }

    fn submit_hook(&self) -> Arc<DurableSubmitHook> {
        let weak = self.core.weak.get().expect("core weak reference").clone();
        Arc::new(move |record| {
            weak.upgrade()
                .ok_or_else(|| Error::Invalid("daemon stopped".into()))?
                .store
                .record_submission(&record)
        })
    }

    /// Parks the turn and returns once it holds the slot again with the
    /// prompt to type. An error leaves the park for the turn's settlement.
    pub(super) fn park_and_wake(
        &self,
        prepared: &mut PreparedAgent,
        block: &agent::ParkedBlock,
    ) -> Result<Send> {
        let turn = self.state.turn.id.as_str();
        prepared.native.set_dormant(true);
        let mut identified = self.discover(prepared)?;
        let request = self.request(prepared, block)?;
        self.core.store.park(&request)?;
        *self.events.park_claim.borrow_mut() = Some(None);
        let registry = &self.core.native;
        let due = wake_due(registry, block.reset_at_ms, registry.park_now_ms());
        let mut backoff = DiscoveryBackoff::new(Some(Instant::now()));
        let wakeable = || {
            self.require_live()?;
            if !identified && backoff.due() {
                identified = self.discover(prepared)?;
                backoff.looked();
                if !identified {
                    backoff.missed();
                }
            }
            if registry.park_now_ms() < due || self.paused()? {
                return Ok(false);
            }
            if !prepared.native.exited() {
                return Ok(prepared.native.connected());
            }
            if !identified && !backoff.reported() {
                identified = self.discover(prepared)?;
                backoff.looked();
            }
            let blocked = self.core.store.launch_authority(turn)? == LaunchAuthority::Blocked;
            if blocked && backoff.first_report() {
                self.report_lost_session(&block.raw_screen);
            }
            Ok(!blocked)
        };
        self.core.execution.hold_until(
            turn,
            wakeable,
            || self.cancel.load(Ordering::SeqCst),
            TICK,
        )?;
        self.wake(prepared)
    }

    pub(super) fn require_live(&self) -> Result<()> {
        require(!self.cancel.load(Ordering::SeqCst), CANCELLED)?;
        check_task_inputs(self.core, &self.state.role)
    }

    /// Only the user's pause keeps a parked turn asleep; a restart hold does
    /// not, as the turn keeps its launch settings.
    pub(super) fn paused(&self) -> Result<bool> {
        self.core.store.paused_by_user(self.state.conversation)
    }

    /// Binds the turn to its provider session once that is verified.
    /// Returns whether a verified identity is now known.
    fn discover(&self, prepared: &PreparedAgent) -> Result<bool> {
        let turn = self.state.turn.id.as_str();
        let store = &self.core.store;
        let submitted = store
            .submission(turn, true)?
            .is_some_and(|original| original.state != agent::SubmissionState::ProvenUnsubmitted);
        let native = &prepared.native;
        let Some(identity) =
            native.discover_identity(&self.core.native, turn, submitted, self.cancel)
        else {
            return Ok(false);
        };
        let known = store
            .launches(turn)?
            .into_iter()
            .find(|launch| launch.invocation == native.invocation());
        let found = format!("session:{identity}");
        if let Some(mut launch) = known
            && !launch.metadata.contains(&found)
        {
            store.bind_turn_identity(turn, &identity)?;
            launch.metadata.push(found);
            store.record_launch_metadata(turn, &launch)?;
        }
        Ok(true)
    }

    pub(super) fn report_lost_session(&self, screen: &str) {
        self.core.notice(
            self.state.conversation,
            &format!(
                "The parked {} turn cannot resume automatically: its CLI ended after the prompt \
                 may have been submitted, and the provider session could not be identified. The \
                 parked turn and prompt are preserved and no new session will be started. \
                 Read-only identity discovery will continue while parked; to recover manually, \
                 inspect the provider CLI's history for the original session id and any partial \
                 work, or cancel this turn. Last terminal output:\n{}",
                self.state.role,
                agent::persisted_error(screen)
            ),
        );
    }

    fn request(&self, prepared: &PreparedAgent, block: &agent::ParkedBlock) -> Result<ParkRequest> {
        let state = self.state;
        let spec = &prepared.spec;
        Ok(ParkRequest {
            turn: state.turn.id.clone(),
            claim: self.events.park_claim.borrow().clone().flatten(),
            policy: match &state.session_policy {
                SessionPolicy::Role => ParkPolicy::Role,
                SessionPolicy::Independent => ParkPolicy::Independent,
                SessionPolicy::TaskRound { task, round } => ParkPolicy::TaskRound {
                    task: task.clone(),
                    round: *round,
                },
            },
            session_scope: prepared.scope.clone(),
            spec: ParkedSpec {
                signature: prepared.signature.clone(),
                binary: spec.binary.clone(),
                args: spec.args.clone(),
                model: spec.model.clone(),
                effort: spec.effort.clone(),
                resume: spec.resume.clone(),
            },
            attribution: Attribution {
                upto_message: state.upto_message,
                inbox: state.inbox.iter().map(|mail| mail.id).collect(),
                history_mail: state.history_mail.iter().copied().collect(),
                comments: state.comments.clone(),
            },
            continuation: self.continuation()?,
            inputs: self.inputs.lock().expect("turn inputs mutex").snapshot(),
            reset_at_ms: block.reset_at_ms,
            raw_line: block.raw_line.clone(),
            raw_screen: block.raw_screen.clone(),
        })
    }

    fn continuation(&self) -> Result<Continuation> {
        let role = self.state.role.as_str();
        let plan = || self.state.turn.plan_id.clone().unwrap_or_default();
        let code_review = role
            .strip_prefix(CODE_REVIEW)
            .is_some_and(|task| task.starts_with(':'));
        if code_review {
            return Ok(Continuation::CodeReview { plan: plan() });
        }
        if let Some((task, reviewer)) = task_role(role) {
            let round: Option<u32> = self.core.store.db().query_row(
                "SELECT max(round) FROM turn_scopes WHERE turn_id=?1",
                [&self.state.turn.id],
                |row| row.get(0),
            )?;
            let (task, round) = (task.to_owned(), round.unwrap_or_default());
            return Ok(match self.caller {
                TurnCaller::IntegrationRepair => Continuation::IntegrationRepair { task, round },
                TurnCaller::ManualReview => Continuation::ManualReview { task, round },
                TurnCaller::Role if reviewer => Continuation::TaskReview { task, round },
                TurnCaller::Role => Continuation::TaskWorker { task, round },
            });
        }
        Ok(match role {
            PLANNER => Continuation::Planning,
            PLAN_REVIEWER => Continuation::PlanReview { plan: plan() },
            AUDITOR => Continuation::Audit { plan: plan() },
            role if role.starts_with("planning-") => Continuation::Consultation {
                consultation: role.into(),
            },
            _ => Continuation::Orchestration,
        })
    }

    /// Claims the park, restores a session able to take the prompt, and
    /// chooses that prompt from the submission record.
    fn wake(&self, prepared: &mut PreparedAgent) -> Result<Send> {
        let turn = self.state.turn.id.as_str();
        let store = &self.core.store;
        let claim = store
            .claim_parked(turn)?
            .ok_or_else(|| Error::Invalid("the parked turn was already woken".into()))?;
        *self.events.park_claim.borrow_mut() = Some(Some(claim.token));
        prepared.native.set_dormant(false);
        let identity = claim.parked.identity;
        // A menu that outlived the limit would take the keys; a session with
        // an established identity resumes it, and a proven-unsubmitted launch
        // starts fresh without inventing a resume.
        let can_relaunch = !matches!(claim.authority, LaunchAuthority::Blocked);
        if can_relaunch && (prepared.native.exited() || prepared.native.limit_menu_showing()) {
            prepared.spec.resume = identity;
            self.core
                .native
                .retire_role(self.state.conversation, &self.state.role)?;
            restart_native(self, prepared)?;
        }
        check_retained_inputs(self.core, self.state)?;
        self.next_send(&claim.authority)
    }

    /// The prompt the submission record allows typing into a woken turn.
    pub(super) fn next_send(&self, authority: &LaunchAuthority) -> Result<Send> {
        let turn = self.state.turn.id.as_str();
        match authority {
            LaunchAuthority::OriginalPrompt { .. } => {
                Ok(Send::original(&self.after_move(self.prompt)?))
            }
            // `Blocked` forbids only a launch: the live session that may
            // hold the prompt is asked to continue.
            LaunchAuthority::ResumeOnly { .. } | LaunchAuthority::Blocked => {
                let text = self.after_move(prompts::PARKED_CONTINUATION)?;
                Ok(Send {
                    attempt: self.core.store.prepare_continuation(turn, &text)?,
                    origin: PromptOrigin::Continuation,
                    text,
                })
            }
            LaunchAuthority::Settled => Err(Error::Invalid(
                "the parked turn already has its result".into(),
            )),
        }
    }

    /// `text`, preceded by where the working directory is now if it moved.
    fn after_move(&self, text: &str) -> Result<String> {
        let current = &self.state.cwd;
        let turn = &self.state.turn.id;
        Ok(match self.core.store.cwd_moved_from(turn, current)? {
            Some(former) => format!(
                prompts::template!(MOVED_DIRECTORY_TEXT),
                former = former.display(),
                current = current.display(),
                text = text
            ),
            None => text.to_owned(),
        })
    }
}

/// When a park may wake: its reset plus grace, or one poll after `since`
/// where the provider gave no reset.
pub(super) fn wake_due(registry: &native::Registry, reset_at_ms: Option<i64>, since: i64) -> i64 {
    let timing = registry.park_timing();
    let millis = |duration: Duration| duration.as_millis() as i64;
    reset_at_ms.map_or_else(
        || since + millis(timing.poll),
        |reset| reset + millis(timing.grace),
    )
}

#[cfg(test)]
#[path = "park/tests.rs"]
mod tests;
