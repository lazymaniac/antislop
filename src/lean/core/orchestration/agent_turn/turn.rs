use super::*;
use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::prompt_context::SessionContext;
use std::cell::{Cell, RefCell};
use std::sync::MutexGuard;

#[path = "turn/execute.rs"]
mod execute;
#[path = "turn/finish.rs"]
mod finish;
#[path = "turn/setup.rs"]
mod setup;
#[path = "turn/switch.rs"]
mod switch;

pub(super) struct TurnState<'a> {
    pub(super) session_policy: SessionPolicy,
    pub(super) conversation: &'a str,
    pub(super) role: String,
    pub(super) profile: Result<ProfileChain>,
    pub(super) cwd: PathBuf,
    pub(super) add_dirs: Vec<PathBuf>,

    pub(super) provider: String,
    pub(super) resume: Option<String>,
    /// Set for recovery launches and whenever an earlier session was dropped.
    pub(super) decision: Option<rounds::ResumeDecision>,
    /// This turn continues a recorded reframing in a new or its own session.
    pub(super) handoff: bool,
    /// The live CLI must not take this turn: its session is not resumed.
    pub(super) replace_session: bool,
    pub(super) inbox: Vec<store::Mail>,
    pub(super) history_mail: std::collections::HashSet<u64>,
    pub(super) comments: Vec<u64>,
    /// The profiles of the chain that their providers already refused, in the
    /// order tried; `profile` starts with the one trying now.
    pub(super) blocked: Vec<switch::BlockedProfile>,
    pub(super) upto_message: u64,
    pub(super) turn: store::Turn,
}

impl TurnState<'_> {
    fn profile_name(&self) -> Option<&str> {
        self.profile
            .as_ref()
            .ok()
            .map(|chain| chain.primary.profile.as_str())
    }

    /// Whether the chain has more than one profile, the one trying now
    /// included even when it is the last.
    fn has_fallback(&self) -> bool {
        self.profile.as_ref().is_ok_and(|chain| chain.has_fallback)
    }

    /// Why this turn starts a new session although an earlier one existed.
    fn fresh_reason(&self) -> Option<&str> {
        match &self.decision {
            Some(rounds::ResumeDecision::Fresh { reason }) => Some(reason),
            _ => None,
        }
    }

    /// Whether the live CLI must end before this turn's agent is prepared.
    fn replaces_cli(&self) -> bool {
        self.replace_session || self.fresh_reason().is_some()
    }
}

pub(super) struct TurnEvents<'a> {
    store: &'a store::Store,
    conversation: String,
    turn: store::Turn,
    inbox: Vec<store::Mail>,
    pub(super) persistence_error: RefCell<Option<Error>>,
    /// Size of the prompt sent, once it was built: frontends estimate cost
    /// from it when the CLI reports none.
    pub(super) prompt_bytes: Cell<Option<usize>>,
    /// Set once the turn parked: its park settles it, under this claim.
    pub(super) park_claim: RefCell<Option<Option<String>>>,
}

impl<'a> TurnEvents<'a> {
    fn new(core: &'a Core, state: &TurnState<'_>) -> Self {
        Self {
            store: &core.store,
            conversation: state.conversation.into(),
            turn: state.turn.clone(),
            inbox: state.inbox.clone(),
            persistence_error: RefCell::new(None),
            prompt_bytes: Cell::new(None),
            park_claim: RefCell::new(None),
        }
    }

    pub(super) fn announce(&self, kind: &str, payload: serde_json::Value) {
        match self.store.turn_interrupted(&self.turn.id) {
            Ok(false) => {}
            Ok(true) => return,
            Err(error) => {
                self.persistence_error.borrow_mut().get_or_insert(error);
                return;
            }
        }
        if let Err(error) = self.store.append_event(
            &self.conversation,
            Some(&self.turn.id),
            self.turn.plan_id.as_deref(),
            kind,
            &payload,
        ) {
            self.persistence_error.borrow_mut().get_or_insert(error);
        }
    }
}

impl Core {
    pub(in crate::lean) fn turn_inner(
        &self,
        setup: TurnSetup<'_>,
        cancel: &AtomicBool,
        prompt: impl FnMut(SessionContext, &mut TurnInputs) -> Result<String>,
    ) -> Result<Option<String>> {
        self.turn_as(TurnCaller::Role, setup, cancel, prompt)
    }

    pub(in crate::lean) fn turn_as(
        &self,
        caller: TurnCaller,
        setup: TurnSetup<'_>,
        cancel: &AtomicBool,
        mut prompt: impl FnMut(SessionContext, &mut TurnInputs) -> Result<String>,
    ) -> Result<Option<String>> {
        if let Some(answer) = self.take_recovered_result(&setup)? {
            return Ok(answer);
        }
        let lock = self.turn_lock(setup.conversation, &setup.role);
        let Some(_guard) = self.lock_role(&lock, &setup, cancel)? else {
            return Ok(None);
        };
        let Some(mut state) = TurnState::begin(self, setup, cancel)? else {
            return Ok(None);
        };
        let first = state.turn.id.clone();
        let mut passed_over = false;
        let answer = loop {
            let taken_over = succeed(self, &mut state, &first, passed_over);
            let events = TurnEvents::new(self, &state);
            if let Err(error) = taken_over {
                break finish::finish(self, Err(error), events, cancel)?;
            }
            announce_queued(&state, &events);
            let context = execute::AttemptContext {
                core: self,
                cancel,
                events: &events,
                caller,
            };
            let attempt = execute::execute(&context, &mut state, &mut prompt);
            let started_ms = attempt.started_ms;
            match switch::settle(self, &mut state, attempt, &events, cancel) {
                switch::Next::Attempt { launched } => passed_over = !launched,
                switch::Next::Finish(outcome) => {
                    let answer = finish::finish(self, outcome, events, cancel)?;
                    if answer.is_some() {
                        switch::clear_block_of(self, &state, started_ms);
                    }
                    break answer;
                }
                switch::Next::AllBlocked(error) => {
                    break finish::fail(self, &error, events, cancel)?;
                }
            }
        };
        if answer.is_none() || !reply_owed_until_stored(&state.role) {
            self.store.finish_continuation(&state.turn.id)?;
        }
        Ok(answer)
    }

    /// Takes the role for a new turn. The recovery of a parked turn is registered
    /// before its thread holds `lock`; a turn that comes in between lets it go first.
    fn lock_role<'a>(
        &self,
        lock: &'a Mutex<()>,
        setup: &TurnSetup<'_>,
        cancel: &AtomicBool,
    ) -> Result<Option<MutexGuard<'a, ()>>> {
        let (conversation, role) = (setup.conversation, setup.role.as_str());
        while let Some(guard) = mail::lock_cancellable(lock, cancel) {
            if self.store.park_owner(conversation, role)?.is_none() {
                return Ok(Some(guard));
            }
            require(
                self.park_recovering(conversation, role),
                "this agent has a turn parked on a provider limit; cancel it before starting another",
            )?;
            drop(guard);
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        Ok(None)
    }
}

impl TurnState<'_> {
    fn begin<'a>(
        core: &Core,
        setup: TurnSetup<'a>,
        cancel: &AtomicBool,
    ) -> Result<Option<TurnState<'a>>> {
        setup::wait_until_resumed(core, setup.conversation, &setup.role, cancel)?;
        setup::begin(core, setup).map(Some)
    }
}

/// What a successor turn takes over from the one it follows.
fn succeed(core: &Core, state: &mut TurnState<'_>, first: &str, passed_over: bool) -> Result<()> {
    if state.turn.id == first {
        return Ok(());
    }
    setup::take_over_pending(core, state)?;
    if passed_over {
        switch::continue_own_session(core, state)?;
    }
    Ok(())
}

fn announce_queued(state: &TurnState<'_>, events: &TurnEvents<'_>) {
    events.announce(
        "turn_queued",
        json!({"role":state.role,"provider":state.provider,"profile":state.profile_name()}),
    );
}

/// Orchestration callers store the reply themselves; every other caller runs
/// its turn again when the daemon stops first.
fn reply_owed_until_stored(role: &str) -> bool {
    matches!(role, ORCHESTRATOR | PLANNER)
}

fn announce_execution_started(state: &TurnState<'_>, events: &TurnEvents<'_>) -> Result<()> {
    let profile = state.profile.as_ref().ok().map(|chain| &chain.primary);
    events.announce(
        "turn_started",
        json!({
            "role": state.role,
            "provider": state.provider,
            "profile": profile.map(|profile| profile.profile.clone()),
            "model": profile.and_then(|profile| profile.model.clone()),
            "effort": profile.and_then(|profile| profile.native_effort.clone()),
            "comments": state.comments,
            "execution_signature": profile.map(rounds::execution_signature).transpose()?,
        }),
    );
    Ok(())
}
