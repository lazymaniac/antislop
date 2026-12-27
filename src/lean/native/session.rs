use super::*;
use crate::config::ProviderKind;
use crate::lean::native::blocks::{BlockCause, ProviderBlock};
use std::cell::LazyCell;
mod detection;
pub(super) mod kept;

pub(crate) mod fallback {
    use super::*;
    use crate::lean::doctor::{self, LaunchObstacle};

    impl Session {
        /// Turns block detection on or off; it is off for a new session. Set
        /// it for every attempt of a turn whose profile chain has more than
        /// one profile, the attempt on the last profile included, and leave it
        /// off for a chain of one. It does not say that an untried profile
        /// remains. While off, a run behaves as without detection and stores
        /// no block.
        pub(crate) fn set_fallback_available(&self, available: bool) {
            self.fallback_available.store(available, Ordering::SeqCst);
        }

        /// Why the provider blocked the last run, if it did.
        pub(crate) fn take_block(&self) -> Option<ProviderBlock> {
            self.block.lock().ok()?.take()
        }
    }

    /// What refuses a launch of `provider`'s CLI: an executable that cannot be
    /// found, or a missing setup. `setup` is [`launch::setup_ready`].
    fn launch_refusal(
        provider: ProviderKind,
        binary: &Path,
        setup: &dyn Fn(ProviderKind) -> Result<()>,
    ) -> Option<(BlockCause, Error)> {
        match doctor::launch_obstacle(provider, binary, setup) {
            Err(LaunchObstacle::Executable(missing)) => {
                let refusal = invalid(format!("cannot launch {missing}"));
                Some((BlockCause::CliMissing, refusal))
            }
            Err(LaunchObstacle::Setup(refusal)) => Some((BlockCause::StartFailed, refusal)),
            Ok(_) => Some((BlockCause::StartFailed, setup(provider).err()?)),
        }
    }

    /// Why a CLI could not be spawned: an executable that cannot be found, or a
    /// missing setup when that is what refused the launch. Any other error is
    /// not a block.
    pub(crate) fn spawn_block(
        provider: ProviderKind,
        binary: &Path,
        error: &Error,
        setup: &dyn Fn(ProviderKind) -> Result<()>,
    ) -> Option<ProviderBlock> {
        let (cause, refusal) = launch_refusal(provider, binary, setup)?;
        let (refusal, launch) = (refusal.to_string(), error.to_string());
        if refusal == launch {
            return Some(ProviderBlock::new(cause, &launch));
        }
        (cause == BlockCause::CliMissing)
            .then(|| ProviderBlock::new(cause, &format!("{refusal}: {launch}")))
    }

    /// Refuses, ahead of a launch, what [`spawn_block`] would name a block.
    pub(crate) fn require_startable(provider: ProviderKind, binary: &Path) -> Result<()> {
        match launch_refusal(provider, binary, &launch::setup_ready) {
            Some((_, refusal)) => Err(refusal),
            None => Ok(()),
        }
    }

    /// Why a CLI that failed at startup could not be started a second time.
    pub(crate) fn restart_block(
        provider: ProviderKind,
        binary: &Path,
        error: &Error,
    ) -> ProviderBlock {
        spawn_block(provider, binary, error, &launch::setup_ready)
            .unwrap_or_else(|| ProviderBlock::new(BlockCause::StartFailed, &error.to_string()))
    }
}
impl Session {
    pub(super) fn start(
        core: &Core,
        conversation: String,
        spec: agent::Spec,
        signature: String,
        role: &str,
    ) -> Result<Self> {
        Self::build(core, conversation, spec, signature, role)
    }

    fn build(
        core: &Core,
        conversation: String,
        spec: agent::Spec,
        signature: String,
        role: &str,
    ) -> Result<Self> {
        let gateway = mcp::Gateway::start()?;
        gateway.set_role(role)?;
        // Every role that lists get_images gets it exactly when the provider
        // reads MCP images and the conversation retains one; the planning
        // consultants additionally need their required reports.
        let reports = if role.starts_with("planning-") {
            core.planning_has_prerequisites(&conversation, role)?
        } else if role == crate::lean::PLANNER {
            core.store.team(&conversation)?.planning_consultations()
        } else {
            false
        };
        let images = agent::supports_mcp_images(agent::name(spec.provider))
            && !core.store.linked_images(&conversation)?.is_empty();
        let mut planning_reports = reports;
        if role == crate::lean::AUDITOR {
            // The auditor's plan tools exist only for a bound plan; its
            // planning reports exist only when the plan cites them, and
            // `read_audit` only once a prior audit of that plan was retained.
            let plan = core
                .store
                .latest_plan(&conversation)?
                .first()
                .map(|task| task.plan_id.clone());
            planning_reports = plan.as_deref().is_some_and(|plan| {
                core.store
                    .plan_specs(plan)
                    .unwrap_or_default()
                    .iter()
                    .any(|spec| {
                        spec.get("planning_inputs")
                            .and_then(serde_json::Value::as_array)
                            .is_some_and(|inputs| !inputs.is_empty())
                    })
            });
            let prior = core.store.latest_audit_event(&conversation)?;
            let has_prior_audit = prior.as_ref().is_some_and(|event| {
                plan.as_deref()
                    .is_some_and(|plan| event.payload["plan"].as_str() == Some(plan))
            });
            gateway.set_audit_inputs(plan.is_some(), has_prior_audit)?;
        }
        gateway.set_capability_inputs(planning_reports, images)?;
        configure_tool_phase(core, &conversation, &gateway)?;
        let reframing = core.reframing_eligible(&conversation)?;
        if let Some((id, reviewer)) = super::super::task_role(role)
            && let Some(task) = core.store.task_by_id(id)?
        {
            gateway.set_task_contract(serde_json::from_value(task.spec.clone())?)?;
            if reviewer {
                let contract: super::super::tasks::TaskContract =
                    serde_json::from_value(task.spec.clone())?;
                // The turn was registered before this session built, so
                // its generation pin (or legacy defaults) is available.
                // A genuinely unreviewed generation previews the named
                // shipped defaults; production registration pins first.
                let selection = match core
                    .store
                    .review_risk_binding(&task.id, task.input_generation)?
                {
                    crate::lean::store::ReviewRiskBinding::Pinned(risks)
                    | crate::lean::store::ReviewRiskBinding::Legacy(risks) => {
                        risks.into_iter().map(Into::into).collect::<Vec<_>>()
                    }
                    crate::lean::store::ReviewRiskBinding::Unreviewed => {
                        crate::lean::risks::default_for_task(&contract)
                    }
                };
                gateway.set_review_selection(selection)?;
            }
        }
        let launch = launch::command(&spec, &gateway)?;
        let weak = core.weak.get().expect("core weak").clone();
        let terminal =
            terminal::Session::spawn(launch.command, &weak, agent::name(spec.provider), 120, 40)?;
        let screen = terminal.shared();
        let resumed = spec.resume.is_some();
        let launch_identity = launch.session.clone();
        let submission = Arc::new(Mutex::new(transport::SubmissionTracker::new(
            "",
            agent::PromptOrigin::Original,
        )));
        let acknowledgement_submission = submission.clone();
        gateway.set_acknowledgement_observer(Arc::new(move |turn, event| {
            let mut tracker = acknowledgement_submission.lock().map_err(invalid)?;
            if tracker.record().turn == turn {
                tracker.accepted(&transport::Acknowledgement::Gateway {
                    tool: event["tool"].as_str().unwrap_or("tool").to_owned(),
                })?;
            }
            Ok(())
        }))?;
        Ok(Self {
            conversation,
            core: weak,
            spec,
            signature,
            reframing,
            gateway,
            terminal: Mutex::new(terminal),
            screen,
            identity: Mutex::new(launch.session),
            launch_identity,
            pi: launch.pi,
            started_ms: store::now_ms(),
            stop: AtomicBool::new(false),
            executing: AtomicBool::new(false),
            pulse: Arc::default(),
            primed: AtomicBool::new(false),
            finished_pi_turn: Mutex::new(None),
            startup_failed: AtomicBool::new(false),
            parked: AtomicBool::new(false),
            dormant: AtomicBool::new(false),
            hold_on_pause: AtomicBool::new(false),
            invocation: crate::id(),
            next_submission: Mutex::new(None),
            stop_baseline: Mutex::new(None),
            fallback_available: AtomicBool::new(false),
            block: Mutex::new(None),
            prompted: Mutex::new(None),
            kept_rows: Mutex::default(),
            startup: Mutex::new(startup::StartupTracker::new(resumed)),
            limit_block: Mutex::new(None),
            limit_reported: AtomicBool::new(false),
            submission,
            durable_submit_hook: Mutex::new(None),
            approver: Mutex::new(None),
            touched: Mutex::new(Instant::now()),
        })
    }

    pub(crate) fn identity(&self) -> Option<String> {
        self.identity.lock().ok()?.clone()
    }

    pub(crate) fn touch(&self) {
        if let Ok(mut touched) = self.touched.lock() {
            *touched = Instant::now();
        }
    }

    /// Observe liveness and classify a startup refusal without turning a
    /// parked session into a generic startup failure.
    pub(crate) fn check_alive(&self) -> Result<Alive> {
        if self.stop.load(Ordering::SeqCst) {
            return Err(StopCause::Cancelled.diagnostic("the agent session was stopped"));
        }
        // Before the screen is read: a CLI that prints its error and exits in
        // between would otherwise be reported without its cause.
        let exit = self.terminal.lock().map_err(invalid)?.exit();
        if let Some((_, seen)) = &exit {
            terminal::drain(&self.screen, *seen);
        }
        let screen = self.redacted_tail();
        let buffer = LazyCell::new(|| self.scrollback_buffer());
        if let Some(pi) = &self.pi {
            pi.poll()?;
            pi.check_transport(&screen)?;
        }
        let exited = exit.map(|(status, _)| {
            StopCause::ProcessExit.diagnostic(format!(
                "{} exited ({status}): {screen}",
                agent::name(self.spec.provider)
            ))
        });
        let record = self.submission_record()?;
        // A limit printed after the terminal result does not undo that result.
        // With a fallback the next turn must still know about it.
        let completed = record.state == agent::SubmissionState::Completed && !self.detects_blocks();

        let baseline = self.stop_baseline.lock().map_err(invalid)?;
        if baseline.is_some() {
            let stop = stops::fresh_stop(self.spec.provider, &screen, baseline.as_ref(), || {
                buffer.clone()
            });
            let limit = (stop == Some(StopCause::ProviderLimit) && !completed)
                .then(|| {
                    stops::fresh_limit(self.spec.provider, &screen, baseline.as_ref(), || {
                        buffer.clone()
                    })
                })
                .flatten();
            let found = (stop, limit);
            let (stop, limit) = self.heed_limit(record.state, &screen, found, baseline.as_ref());
            drop(baseline);
            // A process that exited cannot be parked: its quota line reports
            // the exit. Login and dialog causes keep their own marker.
            if let Some(cause) = stop
                && cause != StopCause::ProviderLimit
                && !(cause == StopCause::UnexpectedDialog && self.approval().is_some())
            {
                return Err(cause.diagnostic(screen));
            }
            if let Some(error) = exited {
                return Err(error);
            }
            if let Some(limit) = limit {
                let block = self.parked_from_limit(limit, screen, Vec::new())?;
                return Ok(Alive::Parked(block));
            }
            if stop == Some(StopCause::ProviderLimit) && !completed {
                return Err(StopCause::ProviderLimit.diagnostic(screen));
            }
            // An active limit menu would take the keys of a prompt not yet
            // typed, however often its line was already reported.
            if (record.state == agent::SubmissionState::ProvenUnsubmitted
                || self.between_turns_with_fallback(record.state))
                && self.menu_may_count(&screen)
                && let Some((limit, status)) = stops::live_limit(
                    self.spec.provider,
                    &screen,
                    || buffer.clone(),
                    store::now_ms(),
                )
            {
                let evidence = vec![format!("live provider quota menu: {status}")];
                let block = self.parked_from_limit(limit, screen, evidence)?;
                return Ok(Alive::Parked(block));
            }
            return Ok(Alive::Ready);
        }
        drop(baseline);

        let pi_boundary = self
            .pi
            .as_ref()
            .and_then(|pi| pi.startup_boundary().ok().flatten())
            .map(startup::HistoryBoundary::PiAdapter);
        let settled = self.gateway.connected() && terminal::quiet_for(&self.screen) >= SETTLE;
        let observation = self.startup.lock().map_err(invalid)?.observe(
            self.spec.provider,
            &buffer,
            &screen,
            store::now_ms(),
            pi_boundary,
            settled,
        );
        // Before a prompt only the startup observation may call a limit live;
        // a login or dialog is always the live startup screen.
        let stop = stops::fresh_stop(self.spec.provider, &screen, None, String::new);
        if let Some(cause) = stop
            && !(cause == StopCause::UnexpectedDialog && self.approval().is_some())
        {
            return Err(cause.diagnostic(screen));
        }
        if let Some(error) = exited {
            return Err(error);
        }
        // With another profile to move to, only an open quota menu keeps the
        // prompt back: any other limit shown here may be replayed history, and
        // the prompt finds out.
        if let Some(limit) = observation.limit
            && self.menu_may_count(&screen)
        {
            let block = self.parked_from_limit(limit, screen, observation.evidence)?;
            return Ok(Alive::Parked(block));
        }
        Ok(Alive::Ready)
    }

    fn parked_from_limit(
        &self,
        limit: stops::LimitBlock,
        screen: String,
        evidence: Vec<String>,
    ) -> Result<agent::ParkedBlock> {
        let record = self.submission_record()?;
        let timing = reset_time::ParkTiming::from_env();
        let mut submission_evidence = record.evidence;
        submission_evidence.push(format!(
            "park timing: grace={}s poll={}s",
            timing.grace_secs(),
            timing.poll_secs()
        ));
        if stops::limit_showing(self.spec.provider, &screen) {
            submission_evidence.push("provider limit still showing in the terminal tail".into());
        }
        submission_evidence.extend(evidence);
        if self.detects_blocks() && record.state == agent::SubmissionState::ProvenUnsubmitted {
            let block = ProviderBlock::new(BlockCause::Quota, &limit.raw_line);
            self.store_block(block.with_reset_as_of(store::now_ms()));
        }
        let block = agent::ParkedBlock {
            reset_at_ms: limit.reset_at_ms,
            raw_line: limit.raw_line,
            raw_screen: screen,
            submission_state: record.state,
            submission_evidence,
            prompt_origin: record.origin,
        };
        *self.limit_block.lock().map_err(invalid)? = Some(block.clone());
        self.parked.store(true, Ordering::SeqCst);
        Ok(block)
    }

    /// Convert a parked observation to the legacy internal error used by the
    /// wait loops.  `Session::run` converts it back to the typed outcome.
    fn check_alive_for_wait(&self) -> Result<()> {
        match self.check_alive()? {
            Alive::Ready => Ok(()),
            Alive::Parked(block) => Err(limit_error(block)),
        }
    }

    /// The approval dialog the CLI shows now, if it is one this runtime
    /// recognizes.
    fn approval(&self) -> Option<approvals::Approval> {
        approvals::detect(
            self.spec.provider,
            &terminal::tail(&self.screen, APPROVAL_LINES),
        )
    }

    /// Settles the approval dialog on screen, if any: asks whoever decides and
    /// presses the chosen answer. Returns once the dialog is gone.
    fn serve_approval(&self, cancel: &AtomicBool) -> Result<()> {
        let Some(approval) = self.approval() else {
            return Ok(());
        };
        let approver = self
            .approver
            .lock()
            .map_err(invalid)?
            .clone()
            .ok_or_else(|| {
                StopCause::UnexpectedDialog.diagnostic(format!(
                    "no one is set to answer this approval dialog:\n{}",
                    terminal::tail(&self.screen, SCREEN_LINES)
                ))
            })?;
        let shown = || {
            self.approval()
                .is_some_and(|now| now.fingerprint == approval.fingerprint)
        };
        match approver(&approval, cancel, &shown)? {
            approvals::Verdict::AnsweredInTerminal => Ok(()),
            approvals::Verdict::Choose(id) => {
                let choice = approval
                    .choice(&id)
                    .ok_or_else(|| invalid(format!("approval dialog has no choice {id}")))?;
                // The keys must make the dialog disappear; if it is still
                // there they are pressed once more, then the failure is
                // reported with the screen as it is.
                for attempt in 0..2 {
                    for key in &choice.keys {
                        if cancel.load(Ordering::SeqCst) {
                            return Err(invalid(mcp::CANCELLED));
                        }
                        if !terminal::Session::press_for_approval(
                            &self.screen,
                            self.spec.provider,
                            &approval.fingerprint,
                            *key,
                        )? {
                            // The old decision is stale. The caller's polling
                            // loop will recognize and route the replacement.
                            return Ok(());
                        }
                        std::thread::sleep(Duration::from_millis(80));
                    }
                    if self.dialog_gone(&approval, cancel)? {
                        return Ok(());
                    }
                    if attempt == 1 {
                        return Err(StopCause::UnexpectedDialog.diagnostic(format!(
                            "the approval dialog did not accept the answer:\n{}",
                            terminal::tail(&self.screen, SCREEN_LINES)
                        )));
                    }
                }
                Ok(())
            }
        }
    }

    /// Waits a few seconds for `approval` to leave the screen.
    fn dialog_gone(&self, approval: &approvals::Approval, cancel: &AtomicBool) -> Result<bool> {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            let shown = self
                .approval()
                .is_some_and(|now| now.fingerprint == approval.fingerprint);
            if !shown {
                return Ok(true);
            }
            if cancel.load(Ordering::SeqCst) {
                return Err(invalid(mcp::CANCELLED));
            }
            if Instant::now() >= until {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Require MCP tool discovery, then briefly let startup drawing settle.
    /// Output silence is a courtesy, not a readiness signal: interactive CLIs
    /// may redraw a spinner continuously, including between completed turns.
    fn wait_ready(&self, cancel: &AtomicBool) -> Result<()> {
        self.wait_for_connection(cancel)?;
        self.wait_for_settle(cancel)
    }

    fn wait_for_connection(&self, cancel: &AtomicBool) -> Result<()> {
        if let Some(pi) = &self.pi {
            let mut finished = self.finished_pi_turn.lock().map_err(invalid)?;
            if let Some(turn) = finished.as_deref() {
                pi.request_idle(turn, false)?;
                *finished = None;
            }
        }
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(invalid(mcp::CANCELLED));
            }
            let extension_ready = self.pi.as_ref().map_or(Ok(true), |pi| pi.poll())?;
            let idle = self
                .pi
                .as_ref()
                .map_or(Ok(true), |pi| pi.idle_confirmed())?;
            if self.gateway.connected() && extension_ready && idle {
                return Ok(());
            }
            self.check_alive_for_wait()?;
            self.end_at_login_screen()?;
            self.serve_approval(cancel)?;
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn wait_for_settle(&self, cancel: &AtomicBool) -> Result<()> {
        let settle_until = Instant::now() + SETTLE_LIMIT;
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(invalid(mcp::CANCELLED));
            }
            // Decided before the check, so the last check saw the settled screen.
            let settled =
                terminal::quiet_for(&self.screen) >= SETTLE || Instant::now() >= settle_until;
            self.check_alive_for_wait()?;
            self.serve_approval(cancel)?;
            if settled {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Whether the last turn parked on a fresh provider limit.
    pub(crate) fn parked(&self) -> bool {
        self.parked.load(Ordering::SeqCst)
    }

    /// Starts the transport record of `turn`'s next prompt.
    fn begin_submission(&self, turn: &str) -> Result<()> {
        let mut submission = self.submission.lock().map_err(invalid)?;
        let previous = submission.record();
        // A turn that parked before anything was written still has its original
        // prompt to send.
        let continues = previous.turn == turn
            && (previous.origin == agent::PromptOrigin::Continuation
                || previous.state != agent::SubmissionState::ProvenUnsubmitted);
        let derived = if continues {
            agent::PromptOrigin::Continuation
        } else {
            agent::PromptOrigin::Original
        };
        let (origin, attempt) = self
            .next_submission
            .lock()
            .map_err(invalid)?
            .take()
            .unwrap_or((derived, 0));
        *submission = transport::SubmissionTracker::new(turn, origin);
        submission.set_attempt(attempt);
        submission.set_durable_hook(self.durable_submit_hook.lock().map_err(invalid)?.clone());
        drop(submission);
        *self.limit_block.lock().map_err(invalid)? = None;
        // The caller already got the last limit and chose to try again: what
        // is on screen no longer stops the turn, only a new refusal does.
        if self.limit_reported.swap(false, Ordering::SeqCst) {
            *self.stop_baseline.lock().map_err(invalid)? = Some(stops::stop_lines(
                self.spec.provider,
                &terminal::buffer(&self.screen),
            ));
            self.parked.store(false, Ordering::SeqCst);
        }
        Ok(())
    }

    /// Runs one turn: types the prompt into the CLI and waits for it to end
    /// the turn through the gateway. A fresh provider limit returns
    /// `RunOutcome::Parked` instead of an error, leaving the session live.
    pub(crate) fn run(
        &self,
        registry: &Registry,
        turn: &str,
        prompt: &str,
        cancel: &AtomicBool,
    ) -> Result<agent::RunOutcome> {
        require(
            !self.executing.load(Ordering::SeqCst),
            "the agent session already has an executing turn",
        )?;
        self.begin_submission(turn)?;
        // An exit before the first prompt is a failed startup, which is started
        // again; `submit_turn` finds and classifies it.
        let pre = if self.primed.load(Ordering::SeqCst) {
            self.check_alive()
        } else {
            Ok(Alive::Ready)
        };
        let result = match pre {
            // The turn moves to another profile instead of waiting here.
            Ok(Alive::Parked(block)) if self.detects_blocks() => return Err(limit_error(block)),
            Ok(Alive::Parked(block)) => Ok(agent::RunOutcome::Parked(block)),
            Ok(Alive::Ready) => {
                require(
                    self.executing
                        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                        .is_ok(),
                    "the agent session already has an executing turn",
                )?;
                if let Ok(mut pulse) = self.pulse.lock() {
                    *pulse = doing::Pulse::default();
                }
                self.forget_block();
                let result = self.execute(registry, turn, prompt, cancel);
                match &result {
                    Ok(_) => self.forget_block(),
                    Err(error) => self.record_block(error, cancel),
                }
                result
            }
            Err(error) => {
                self.record_early_block(&error, cancel);
                return Err(error);
            }
        };
        // A turn that did not complete never spawns provider history queries,
        // but the gateway may already have named its session.
        if !matches!(result, Ok(agent::RunOutcome::Completed(_))) {
            self.remember_identity(self.gateway.session());
        }
        self.executing.store(false, Ordering::SeqCst);
        self.hold_on_pause.store(false, Ordering::SeqCst);
        self.dormant.store(false, Ordering::SeqCst);
        self.touch();
        // No failover after the CLI accepted a prompt: a failed session is
        // dropped so the next turn starts a clean one that resumes it.
        // A parked turn is not a failure: the session stays live.
        match result {
            Ok(outcome @ agent::RunOutcome::Parked(_)) => {
                self.parked.store(true, Ordering::SeqCst);
                self.limit_reported.store(true, Ordering::SeqCst);
                Ok(outcome)
            }
            Ok(outcome @ agent::RunOutcome::Completed(_)) => {
                self.parked.store(false, Ordering::SeqCst);
                Ok(outcome)
            }
            Err(error) if error.to_string() != mcp::CANCELLED => {
                self.stop.store(true, Ordering::SeqCst);
                Err(invalid(format!(
                    "{EXECUTION_FAILED}{}",
                    error
                        .to_string()
                        .replace(self.gateway.token(), "[REDACTED]")
                )))
            }
            other => other,
        }
    }

    /// Test convenience for the many pre-existing completed-turn assertions.
    /// New transport tests use `run` directly so they can inspect `Parked`.
    #[cfg(test)]
    pub(crate) fn run_completed(
        &self,
        registry: &Registry,
        turn: &str,
        prompt: &str,
        cancel: &AtomicBool,
    ) -> Result<agent::Outcome> {
        match self.run(registry, turn, prompt, cancel)? {
            agent::RunOutcome::Completed(outcome) => Ok(outcome),
            agent::RunOutcome::Parked(block) => {
                Err(invalid(format!("unexpected Parked outcome: {block:?}")))
            }
        }
    }

    /// Types `text` into the turn running now, first stopping what the CLI
    /// does when `interrupt`. Returns that turn, or `None` when no turn runs
    /// or a dialog waits for an answer.
    pub(crate) fn steer(&self, text: &str, interrupt: bool) -> Result<Option<String>> {
        if self.parked.load(Ordering::SeqCst) {
            return Ok(None);
        }
        match self.check_alive()? {
            Alive::Ready => {}
            Alive::Parked(_) => {
                self.parked.store(true, Ordering::SeqCst);
                return Ok(None);
            }
        }
        if !self.executing.load(Ordering::SeqCst) || self.approval().is_some() {
            return Ok(None);
        }
        let core = self
            .core
            .upgrade()
            .ok_or_else(|| invalid("agent session lost its core"))?;
        self.gateway.while_open(|turn| {
            core.execution
                .while_active(turn, || {
                    if interrupt {
                        require(
                            self.pi.is_none(),
                            "Pi interrupt steering requires cancelling the current turn first",
                        )?;
                        terminal::Session::interrupt(&self.screen)?;
                    }
                    terminal::Session::submit(&self.screen, &steering_prompt(turn, text))
                })
                .transpose()
                .map(|submitted| submitted.is_some())
        })
    }

    /// Whether the last run failed before the CLI took its prompt.
    pub(crate) fn failed_before_start(&self) -> bool {
        self.startup_failed.load(Ordering::SeqCst)
    }

    pub(crate) fn set_tool_handler(&self, handler: Arc<mcp::Handler>) -> Result<()> {
        self.gateway.set_handler(handler)
    }

    pub(crate) fn set_approver(&self, approver: Arc<approvals::Approver>) -> Result<()> {
        *self.approver.lock().map_err(invalid)? = Some(approver);
        Ok(())
    }

    pub(crate) fn set_protocol_observer(&self, observer: Arc<mcp::ProtocolObserver>) -> Result<()> {
        self.gateway.set_protocol_observer(observer)
    }

    /// Names the prompt `run` types next, as the caller's durable record has it.
    pub(crate) fn set_next_submission(
        &self,
        origin: agent::PromptOrigin,
        attempt: u32,
    ) -> Result<()> {
        *self.next_submission.lock().map_err(invalid)? = Some((origin, attempt));
        Ok(())
    }

    pub(crate) fn set_dormant(&self, dormant: bool) {
        self.dormant.store(dormant, Ordering::SeqCst);
    }

    pub(crate) fn set_hold_on_pause(&self, hold: bool) {
        self.hold_on_pause.store(hold, Ordering::SeqCst);
    }

    /// A suspended session that could not be recovered by resuming it: it
    /// has no identity yet, never took its prompt, or is paused right before
    /// typing its waking prompt. Nothing may end it.
    pub(crate) fn protected(&self) -> bool {
        self.dormant.load(Ordering::SeqCst)
            && !self.stop.load(Ordering::SeqCst)
            && (self.identity().is_none()
                || !self.primed.load(Ordering::SeqCst)
                || self.hold_on_pause.load(Ordering::SeqCst))
    }

    /// Whether this process can no longer take a prompt.
    pub(crate) fn exited(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
            || self
                .terminal
                .lock()
                .is_ok_and(|mut terminal| terminal.exited().is_some())
    }

    pub(crate) fn connected(&self) -> bool {
        self.gateway.connected()
    }

    /// Whether the menu of an active limit would take a prompt's keys.
    pub(crate) fn limit_menu_showing(&self) -> bool {
        let screen = terminal::tail(&self.screen, SCREEN_LINES);
        stops::live_limit(
            self.spec.provider,
            &screen,
            || screen.clone(),
            store::now_ms(),
        )
        .is_some()
    }

    pub(crate) fn invocation(&self) -> &str {
        &self.invocation
    }

    pub(crate) fn started_ms(&self) -> i64 {
        self.started_ms
    }

    pub(crate) fn pid(&self) -> Option<u32> {
        self.terminal.lock().ok()?.pid()
    }

    /// The identity the provider can be resumed by. A launch-allocated id
    /// (such as Claude's `--session-id` or a fresh Pi JSONL path) has no
    /// conversation on disk until that process took a prompt.
    pub(crate) fn verified_identity(&self) -> Option<String> {
        let allocated_only = self.launch_identity.is_some()
            && self.spec.resume.is_none()
            && !self.primed.load(Ordering::SeqCst);
        self.identity().filter(|_| !allocated_only)
    }

    /// Looks for the identity of a suspended session, without writing to it.
    /// Provider history is consulted only once a prompt may have created it.
    pub(crate) fn discover_identity(
        &self,
        registry: &Registry,
        turn: &str,
        submitted: bool,
        cancel: &AtomicBool,
    ) -> Option<String> {
        if self.identity().is_none() {
            let found = self.gateway.session().or_else(|| {
                if !submitted {
                    return None;
                }
                match self.spec.provider {
                    ProviderKind::Opencode => {
                        self.opencode_session(&registry.claimed(), Some(cancel))
                    }
                    ProviderKind::Codex => {
                        let ran_in = TurnDirectory::unmoved(&self.spec.cwd);
                        registry.codex_rollout(ran_in, turn, self.started_ms)
                    }
                    _ => None,
                }
            });
            self.remember_identity(found);
        }
        self.verified_identity()
    }

    /// Install the caller's durable park-context hook.  The current record is
    /// updated as well as future prompt records.
    pub(crate) fn set_durable_submit_hook(
        &self,
        hook: Option<Arc<transport::DurableSubmitHook>>,
    ) -> Result<()> {
        *self.durable_submit_hook.lock().map_err(invalid)? = hook.clone();
        self.submission
            .lock()
            .map_err(invalid)?
            .set_durable_hook(hook);
        Ok(())
    }

    pub(crate) fn submission_record(&self) -> Result<transport::SubmissionRecord> {
        Ok(self.submission.lock().map_err(invalid)?.record())
    }

    #[cfg_attr(not(test), expect(dead_code, reason = "only tests read it"))]
    /// Report a verified identity or an explicitly unbound one, with the
    /// independent evidence sources that led to that state.
    pub(crate) fn identity_discovery(&self) -> Result<transport::IdentityDiscovery> {
        let provider_metadata = self
            .pi
            .as_ref()
            .and_then(|pi| pi.startup_boundary().ok().flatten());
        Ok(transport::identity_discovery(
            self.identity(),
            self.launch_identity.clone(),
            self.gateway.session(),
            provider_metadata,
        ))
    }

    fn execute(
        &self,
        registry: &Registry,
        turn: &str,
        prompt: &str,
        cancel: &AtomicBool,
    ) -> Result<agent::RunOutcome> {
        match self.execute_inner(registry, turn, prompt, cancel) {
            Ok(outcome) => Ok(agent::RunOutcome::Completed(outcome)),
            Err(error) if is_limit_stop(&error) && !self.detects_blocks() => {
                match self.limit_block.lock().map_err(invalid)?.clone() {
                    Some(block) => Ok(agent::RunOutcome::Parked(block)),
                    None => Err(error),
                }
            }
            Err(error) => Err(error),
        }
    }

    fn execute_inner(
        &self,
        registry: &Registry,
        turn: &str,
        prompt: &str,
        cancel: &AtomicBool,
    ) -> Result<agent::Outcome> {
        let recorded = self.submit_turn(turn, prompt, cancel)?;
        let finish = self.wait_for_result(turn, cancel, recorded)?;
        if self.pi.is_some() {
            *self.finished_pi_turn.lock().map_err(invalid)? = Some(turn.to_owned());
        }
        if self
            .core
            .upgrade()
            .is_some_and(|core| core.config_snapshot().policy.single_agent)
        {
            // A serial successor must wait for Pi's explicit idle acknowledgement.
            self.wait_ready(cancel)?;
        }
        self.learn_identity(registry);
        Ok(agent::Outcome {
            session: self.identity(),
            text: finish.text,
        })
    }

    fn submit_turn(&self, turn: &str, prompt: &str, cancel: &AtomicBool) -> Result<bool> {
        self.wait_ready(cancel).inspect_err(|error| {
            if error.to_string() != mcp::CANCELLED && !is_limit_stop(error) {
                self.startup_failed.store(true, Ordering::SeqCst);
            }
        })?;
        let core = self.core.upgrade();
        if cancel.load(Ordering::SeqCst) {
            return Err(invalid(mcp::CANCELLED));
        }
        if self.hold_on_pause.load(Ordering::SeqCst)
            && let Some(core) = core.as_ref()
        {
            if core.store.paused_by_user(&self.conversation)? {
                // Protected until the slot is back: an agent queued ahead
                // must neither end this session nor fail on it. A cancelled
                // hold stays protected until `run` stops executing it.
                self.set_dormant(true);
                core.execution.hold_until(
                    turn,
                    || Ok(!core.store.paused_by_user(&self.conversation)?),
                    || cancel.load(Ordering::SeqCst),
                    Duration::from_millis(100),
                )?;
                self.set_dormant(false);
            }
            if cancel.load(Ordering::SeqCst) {
                return Err(invalid(mcp::CANCELLED));
            }
            self.check_alive_for_wait()?;
            self.hold_on_pause.store(false, Ordering::SeqCst);
        }
        self.gateway.begin(turn)?;
        let transmitted = self.turn_prompt(turn, prompt)?;
        let recorded = core
            .as_ref()
            .map(|core| {
                core.store.db().query_row(
                    "SELECT EXISTS(SELECT 1 FROM turns WHERE id=?1)",
                    [turn],
                    |row| row.get::<_, bool>(0),
                )
            })
            .transpose()?
            .unwrap_or(false);
        if let Some(core) = core.filter(|_| recorded) {
            // Pi and Claude allocate a session id at launch, before startup
            // succeeds or any prompt is sent. A failed or parked startup must
            // not bind an unused id; persist it only once this process is
            // ready to receive the prompt.
            if self.launch_identity.is_some()
                && self.spec.resume.is_none()
                && let Some(identity) = self.identity()
            {
                core.store.set_session(turn, &identity)?;
            }
            core.store.append_event(&self.conversation, Some(turn), None, "prompt_transport", &serde_json::json!({"body_bytes":prompt.len(),"footer_bytes":transmitted.len() - prompt.len(),"measurement":"UTF-8 transport bytes; excludes provider context and billed tokens"}))?;
        }
        if let Some(pi) = &self.pi {
            pi.track_submission(turn)?;
        }
        // A resumed CLI replays its history, including any limit it hit then.
        let prompt_buffer = terminal::buffer(&self.screen);
        *self.stop_baseline.lock().map_err(invalid)? =
            Some(stops::stop_lines(self.spec.provider, &prompt_buffer));
        self.mark_prompt()?;
        // The durable transition is deliberately before the PTY closure:
        // partial writes and write errors remain PossiblySubmitted.
        self.submission
            .lock()
            .map_err(invalid)?
            .write("before PTY paste and Enter", || {
                terminal::Session::submit(&self.screen, &transmitted)
            })?;
        self.primed.store(true, Ordering::SeqCst);
        // The fresh CLI now holds the recorded reframing; a restart from here
        // may resume it.
        if recorded
            && let Some(core) = self.core.upgrade()
            && let Some(identity) = self.identity()
        {
            core.bind_reframing_handoff(&self.conversation, turn, Some(&identity))?;
        }
        Ok(recorded)
    }

    fn turn_prompt(&self, turn: &str, prompt: &str) -> Result<String> {
        let pi_alias = self.pi.as_ref().map(|pi| pi.alias());
        let core = self
            .core
            .upgrade()
            .ok_or_else(|| invalid("agent session lost its core"))?;
        // Update the gateway schema for the next reviewer turn under the
        // existing session guards: the exact turn binding, not live
        // configuration, decides the required checks.
        update_review_selection(&core, turn, &self.gateway)?;
        configure_tool_phase(&core, &self.conversation, &self.gateway)?;
        let footer = self.gateway.completion_footer(pi_alias, turn)?;
        Ok(turn_text(prompt, &footer))
    }

    fn observe_transport(&self) -> Result<()> {
        if let Some(pi) = &self.pi
            && pi.submission_acknowledged()?
        {
            self.submission
                .lock()
                .map_err(invalid)?
                .accepted(&transport::Acknowledgement::PiGeneration)?;
        }
        Ok(())
    }

    fn complete_submission(&self, receipt: String) -> Result<()> {
        self.submission.lock().map_err(invalid)?.completed(receipt)
    }

    fn wait_for_result(
        &self,
        turn: &str,
        cancel: &AtomicBool,
        recorded: bool,
    ) -> Result<mcp::Finish> {
        let readiness = Mutex::new(readiness::Tracker::default());
        let activity = std::cell::Cell::new(0);
        let result = self
            .gateway
            .wait(turn, cancel, || {
                self.observe_transport()?;
                if recorded {
                    self.record_pi_activity(turn, &activity)?;
                }
                self.check_alive_for_wait()?;
                self.serve_approval(cancel)
                    .and_then(|()| self.remind_if_ready(turn, cancel, &readiness))
            })
            .and_then(|finish| {
                let receipt = self
                    .gateway
                    .completion_receipt(turn)
                    .map(|receipt| receipt.to_string())
                    .unwrap_or_else(|| finish.text.clone());
                self.complete_submission(receipt)?;
                if recorded {
                    self.record_pi_activity(turn, &activity)?;
                }
                Ok(finish)
            })
            .map_err(|error| self.describe_result_error(error));
        if result
            .as_ref()
            .is_err_and(|error| error.to_string() == mcp::CANCELLED)
        {
            if let Some(pi) = &self.pi {
                pi.request_idle(turn, true)?;
            } else {
                terminal::Session::interrupt(&self.screen)?;
            }
        }
        result
    }

    fn record_pi_activity(&self, turn: &str, seen: &std::cell::Cell<u64>) -> Result<()> {
        let (Some(pi), Some(core)) = (&self.pi, self.core.upgrade()) else {
            return Ok(());
        };
        for (state, event) in pi.submitted_activity()? {
            let Some(sequence) = event["sequence"].as_u64().filter(|seq| *seq > seen.get()) else {
                continue;
            };
            let error = event["error"].as_str().map(|error| {
                agent::persisted_error(&error.replace(self.gateway.token(), "[REDACTED]"))
            });
            let text = match state {
                "error" => format!(
                    "Pi provider error: {}",
                    error.as_deref().unwrap_or_default()
                ),
                "retrying" => format!("Pi retrying: {}", error.as_deref().unwrap_or_default()),
                "recovered" => "Pi resumed after a provider error".into(),
                _ => "Pi reported progress".into(),
            };
            core.store.append_event(
                &self.conversation,
                Some(turn),
                None,
                "provider_activity",
                &serde_json::json!({"provider":"pi","state":state,"error":error,"text":text,
                    "generation":event["generation"],"sequence":sequence,"at_ms":event["at_ms"]}),
            )?;
            seen.set(sequence);
        }
        Ok(())
    }

    fn remind_if_ready(
        &self,
        turn: &str,
        cancel: &AtomicBool,
        readiness: &Mutex<readiness::Tracker>,
    ) -> Result<()> {
        if self.parked.load(Ordering::SeqCst)
            || cancel.load(Ordering::SeqCst)
            || self.approval().is_some()
        {
            return Ok(());
        }
        let core = self
            .core
            .upgrade()
            .ok_or_else(|| invalid("agent session lost its core"))?;
        if !core.execution.active(turn) {
            return Ok(());
        }
        let paused = core.store.paused_by_user(&self.conversation)?;
        let ready = self.ready_unless_gave_up(&mut *readiness.lock().map_err(invalid)?, paused)?;
        if ready && !cancel.load(Ordering::SeqCst) {
            self.type_reminder(&core, turn, cancel)?;
        }
        Ok(())
    }

    /// Fails the turn of a CLI that gave up; otherwise whether it is due a
    /// reminder.
    fn ready_unless_gave_up(&self, tracker: &mut readiness::Tracker, paused: bool) -> Result<bool> {
        if let Some(pi) = &self.pi {
            let Some(report) = pi.submitted_turn()? else {
                return Ok(false);
            };
            self.end_if_pi_gave_up(report.final_error.as_deref())?;
            return Ok(tracker.observe_pi(report.idle, paused));
        }
        let screen = self.redacted_tail();
        let confirming = self.end_if_cli_gave_up(&screen)?;
        Ok(!confirming && tracker.observe(self.spec.provider, &screen, false, paused))
    }

    fn type_reminder(&self, core: &Core, turn: &str, cancel: &AtomicBool) -> Result<()> {
        let reminder = self
            .gateway
            .reminder(self.pi.as_ref().map(|pi| pi.alias()), turn)?;
        self.gateway.while_pending(turn, || {
            if cancel.load(Ordering::SeqCst) {
                return Ok(());
            }
            core.execution
                .while_active(turn, || terminal::Session::submit(&self.screen, &reminder))
                .transpose()?;
            Ok(())
        })?;
        Ok(())
    }

    fn describe_result_error(&self, error: Error) -> Error {
        if ["no accepted result", "result rejected"]
            .iter()
            .any(|cause| error.to_string().contains(cause))
        {
            invalid(format!(
                "{error}; the terminal shows:\n{}",
                terminal::tail(&self.screen, SCREEN_LINES)
            ))
        } else {
            error
        }
    }

    /// Records the CLI's session identifier once it has shown one. Nothing
    /// is held while the others' identifiers are read.
    fn learn_identity(&self, registry: &Registry) {
        if self.identity().is_some() {
            return;
        }
        let found = self.gateway.session().or_else(|| {
            (self.spec.provider == ProviderKind::Opencode)
                .then(|| self.opencode_session(&registry.claimed(), None))
                .flatten()
        });
        self.remember_identity(found);
    }

    /// Keeps the first identity learned: a later one never replaces it.
    fn remember_identity(&self, found: Option<String>) {
        if let Some(id) = found
            && let Ok(mut identity) = self.identity.lock()
        {
            identity.get_or_insert(id);
        }
    }

    /// OpenCode does not announce its session. The one created in this
    /// directory since the process started, and not owned by another live
    /// session, is ours; with several candidates none is guessed.
    fn opencode_session(&self, claimed: &[String], cancel: Option<&AtomicBool>) -> Option<String> {
        use std::io::{Read, Seek};
        let directory = self.spec.cwd.join(".antislop/sessions");
        std::fs::create_dir_all(&directory).ok()?;
        let mut capture = tempfile::tempfile_in(directory).ok()?;
        let mut child = std::process::Command::new(&self.spec.binary)
            .args(&self.spec.args)
            .args(["session", "list", "--format", "json", "-n", "40"])
            .current_dir(&self.spec.cwd)
            .stdin(std::process::Stdio::null())
            .stdout(capture.try_clone().ok()?)
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(_)) => return None,
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                Ok(None) => {}
            }
            if Instant::now() >= deadline
                || self.stop.load(Ordering::SeqCst)
                || cancel.is_some_and(|cancel| cancel.load(Ordering::SeqCst))
            {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        capture.rewind().ok()?;
        let mut output = Vec::new();
        capture.take(256 * 1024).read_to_end(&mut output).ok()?;
        let sessions: serde_json::Value = serde_json::from_slice(&output).ok()?;
        let cwd = self.spec.cwd.canonicalize().ok()?;
        let mut candidates = sessions.as_array()?.iter().filter(|session| {
            session["created"]
                .as_i64()
                .is_some_and(|at| at >= self.started_ms - 1_000)
                && session["directory"].as_str().is_some_and(|directory| {
                    Path::new(directory).canonicalize().ok().as_deref() == Some(&cwd)
                })
                && session["id"]
                    .as_str()
                    .is_some_and(|id| !claimed.iter().any(|known| known == id))
        });
        let first = candidates.next()?;
        candidates
            .next()
            .is_none()
            .then(|| first["id"].as_str().map(str::to_owned))
            .flatten()
    }
}

/// Refresh the gateway's reviewer selection from the exact turn
/// binding for `turn`. Non-reviewer turns clear it; reviewer turns
/// use the pinned (or legacy-derived) selection, erroring on a
/// missing/corrupt pin instead of rebuilding from live defaults.
fn update_review_selection(core: &Core, turn: &str, gateway: &mcp::Gateway) -> Result<()> {
    let role = core
        .store
        .db()
        .query_row("SELECT role FROM turns WHERE id=?1", [turn], |row| {
            row.get::<_, String>(0)
        })
        .optional()?;
    let Some(role) = role else {
        return gateway.clear_review_selection();
    };
    let Some((_, reviewer)) = super::super::task_role(&role) else {
        return gateway.clear_review_selection();
    };
    if !reviewer {
        return gateway.clear_review_selection();
    }
    match core.store.review_risk_binding_for_turn(turn)? {
        crate::lean::store::ReviewRiskBinding::Pinned(risks)
        | crate::lean::store::ReviewRiskBinding::Legacy(risks) => {
            gateway.set_review_selection(risks.into_iter().map(Into::into).collect())
        }
        crate::lean::store::ReviewRiskBinding::Unreviewed => Err(invalid(format!(
            "reviewer turn {turn} has no pinned review risk binding; register it with the risk-retention turn API before launch"
        ))),
    }
}

fn limit_error(block: agent::ParkedBlock) -> Error {
    StopCause::ProviderLimit.diagnostic(if block.raw_screen.is_empty() {
        block.raw_line
    } else {
        block.raw_screen
    })
}

/// Whether the wait loops stopped on a provider limit, as
/// `check_alive_for_wait` reports it.
fn is_limit_stop(error: &Error) -> bool {
    error
        .to_string()
        .starts_with(&format!("[{}]", StopCause::ProviderLimit.marker()))
}

fn configure_tool_phase(core: &Core, conversation: &str, gateway: &mcp::Gateway) -> Result<()> {
    let interviewing = core
        .store
        .find_workflow(conversation)?
        .is_some_and(|workflow| workflow.interviewing());
    let planner_revision = core.revisions.view(conversation).is_some();
    let plan_running = core.activity.plan_running(conversation);
    gateway.set_tool_phase(interviewing, planner_revision, plan_running)?;
    gateway.set_reframing_mode(core.reframing_eligible(conversation)?)?;
    gateway
        .set_planner_planning_reports(core.store.team(conversation)?.planning_consultations())?;
    gateway.set_session_actions(core.store.has_finished_goal(conversation)?)
}
