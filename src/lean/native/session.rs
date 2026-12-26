use super::*;
mod detection;

pub(crate) mod fallback {
    use super::*;
    use crate::config::ProviderKind;
    use crate::lean::doctor::{self, LaunchObstacle};
    use crate::lean::native::blocks::{BlockCause, ProviderBlock};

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

    /// Why a CLI could not be spawned: an executable that cannot be found, or a
    /// missing setup when that is what refused the launch. Any other error is
    /// not a block. `setup` is [`launch::setup_ready`].
    pub(crate) fn spawn_block(
        provider: ProviderKind,
        binary: &Path,
        error: &Error,
        setup: &dyn Fn(ProviderKind) -> Result<()>,
    ) -> Option<ProviderBlock> {
        let launch = error.to_string();
        let refusal = match doctor::launch_obstacle(provider, binary, setup) {
            Err(LaunchObstacle::Executable(missing)) => {
                let reason = format!("cannot launch {missing}: {launch}");
                return Some(ProviderBlock::new(BlockCause::CliMissing, &reason));
            }
            Err(LaunchObstacle::Setup(refusal)) => refusal,
            Ok(_) => setup_outside_launch_check(provider, setup)?,
        };
        (refusal.to_string() == launch)
            .then(|| ProviderBlock::new(BlockCause::StartFailed, &launch))
    }

    fn setup_outside_launch_check(
        provider: ProviderKind,
        setup: &dyn Fn(ProviderKind) -> Result<()>,
    ) -> Option<Error> {
        setup(provider).err()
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
            pi: launch.pi,
            started_ms: store::now_ms(),
            stop: AtomicBool::new(false),
            executing: AtomicBool::new(false),
            primed: AtomicBool::new(false),
            finished_pi_turn: Mutex::new(None),
            startup_failed: AtomicBool::new(false),
            stop_baseline: Mutex::new(None),
            fallback_available: AtomicBool::new(false),
            block: Mutex::new(None),
            prompt_lines: Mutex::new(None),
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

    /// Fails with the CLI's exit status and last screen lines once it ended.
    pub(crate) fn check_alive(&self) -> Result<()> {
        if self.stop.load(Ordering::SeqCst) {
            return Err(StopCause::Cancelled.diagnostic("the agent session was stopped"));
        }
        let screen = self.redacted_tail();
        if let Some(pi) = &self.pi {
            pi.poll()?;
            pi.check_transport(&screen)?;
        }
        let baseline = self.stop_baseline.lock().map_err(invalid)?;
        let stop = stops::fresh_stop(self.spec.provider, &screen, baseline.as_ref(), || {
            terminal::buffer(&self.screen)
        });
        drop(baseline);
        if let Some(cause) = stop
            && !(cause == StopCause::UnexpectedDialog && self.approval().is_some())
        {
            return Err(cause.diagnostic(screen));
        }
        let mut terminal = self.terminal.lock().map_err(invalid)?;
        if let Some(status) = terminal.exited() {
            return Err(StopCause::ProcessExit.diagnostic(format!(
                "{} exited ({status}): {screen}",
                agent::name(self.spec.provider)
            )));
        }
        Ok(())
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
            self.check_alive()?;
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
            self.check_alive()?;
            self.serve_approval(cancel)?;
            if terminal::quiet_for(&self.screen) >= SETTLE || Instant::now() >= settle_until {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Runs one turn: types the prompt into the CLI and waits for it to end
    /// the turn through the gateway.
    pub(crate) fn run(
        &self,
        registry: &Registry,
        turn: &str,
        prompt: &str,
        cancel: &AtomicBool,
    ) -> Result<agent::Outcome> {
        // For Pi, classify exits before the first prompt in the startup path.
        if (self.pi.is_none() || self.primed.load(Ordering::SeqCst))
            && let Err(error) = self.check_alive()
        {
            self.record_early_block(&error, cancel);
            return Err(error);
        }
        require(
            self.executing
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok(),
            "the agent session already has an executing turn",
        )?;
        self.forget_block();
        let result = self.execute(registry, turn, prompt, cancel);
        match &result {
            Ok(_) => self.forget_block(),
            Err(error) => self.record_block(error, cancel),
        }
        // A failed/cancelled turn must never spawn provider history queries.
        if result.is_err()
            && self.identity().is_none()
            && let Some(id) = self.gateway.session()
        {
            *self.identity.lock().map_err(invalid)? = Some(id);
        }
        self.executing.store(false, Ordering::SeqCst);
        self.touch();
        // No failover after the CLI accepted a prompt: a failed session is
        // dropped so the next turn starts a clean one that resumes it.
        match result {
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

    /// Types `text` into the turn running now, first stopping what the CLI
    /// does when `interrupt`. Returns that turn, or `None` when no turn runs
    /// or a dialog waits for an answer.
    pub(crate) fn steer(&self, text: &str, interrupt: bool) -> Result<Option<String>> {
        self.check_alive()?;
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

    fn execute(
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
            if error.to_string() != mcp::CANCELLED {
                self.startup_failed.store(true, Ordering::SeqCst);
            }
        })?;
        self.gateway.begin(turn)?;
        let transmitted = self.turn_prompt(turn, prompt)?;
        let core = self.core.upgrade();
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
            // Pi already knows its JSONL path at launch, but a failed startup
            // must not bind a path from a process that never took the turn.
            // Persist the ready process's identity before any prompt is sent.
            if self.pi.is_some()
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
        *self.stop_baseline.lock().map_err(invalid)? = Some(stops::stop_lines(
            self.spec.provider,
            &terminal::buffer(&self.screen),
        ));
        self.mark_prompt()?;
        terminal::Session::submit(&self.screen, &transmitted)?;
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
                if recorded {
                    self.record_pi_activity(turn, &activity)?;
                }
                self.check_alive()?;
                self.serve_approval(cancel)
                    .and_then(|()| self.remind_if_ready(turn, cancel, &readiness))
            })
            .and_then(|finish| {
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
        if cancel.load(Ordering::SeqCst) || self.approval().is_some() {
            return Ok(());
        }
        let core = self
            .core
            .upgrade()
            .ok_or_else(|| invalid("agent session lost its core"))?;
        if !core.execution.active(turn) {
            return Ok(());
        }
        let paused = core.store.paused(&self.conversation)?;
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
            (self.spec.provider == crate::config::ProviderKind::Opencode)
                .then(|| self.opencode_session(&registry.claimed()))
                .flatten()
        });
        if let Some(id) = found
            && let Ok(mut identity) = self.identity.lock()
        {
            identity.get_or_insert(id);
        }
    }

    /// OpenCode does not announce its session. The one created in this
    /// directory since the process started, and not owned by another live
    /// session, is ours; with several candidates none is guessed.
    fn opencode_session(&self, claimed: &[String]) -> Option<String> {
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
            if Instant::now() >= deadline || self.stop.load(Ordering::SeqCst) {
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
