use super::*;
use crate::lean::git;
mod history_view;
#[cfg(test)]
mod moved_tests;
use history_view::restore_directory;

impl Registry {
    pub(crate) fn reap_idle(&self) -> Result<()> {
        {
            let mut sessions = self.sessions.lock().map_err(invalid)?;
            let keys = sessions
                .iter()
                .filter(|(_, session)| {
                    Arc::strong_count(session) == 1
                        && !session.protected()
                        && !session.executing.load(Ordering::SeqCst)
                        && session
                            .pi
                            .as_ref()
                            .is_none_or(|pi| pi.idle_confirmed().unwrap_or(false))
                        && session.touched.lock().is_ok_and(|at| at.elapsed() > IDLE)
                        && session
                            .terminal
                            .lock()
                            .is_ok_and(|mut terminal| !terminal.attached())
                })
                .map(|(key, _)| key.clone())
                .collect::<Vec<_>>();
            for key in keys {
                drop(sessions.remove(&key));
            }
        }
        Ok(())
    }

    /// Starts the role's CLI again from its recorded run, resuming the
    /// provider's own session. This is how an idle or earlier session is
    /// looked at: the provider's history is the only history. `role#rN` names
    /// the session of round N, which is resumed read-only.
    pub(crate) fn restore(
        &self,
        core: &Core,
        conversation: &str,
        role_key: &str,
    ) -> Result<Arc<Session>> {
        let operation = core.operation(conversation)?;
        let _graph = core.locks.graph();
        let (role, round) = parse_role_key(role_key)?;
        let turn_id = recorded_turn(core, conversation, role, round)?;
        let context = core
            .store
            .run_context(conversation, &turn_id)?
            .ok_or_else(|| invalid("this run recorded no working directory to resume in"))?;
        let ended = turn_ended(core, &turn_id)?;
        let restored = restored_spec(core, &context, ended)?;
        let spec = &restored.spec;
        require(
            spec.resume.is_some(),
            "the provider has not reported this session's identifier yet",
        )?;
        let same = restored.signature.is_some()
            && (round.is_some()
                || (!ended && super::super::task_role(role).is_none())
                || ran_with(core, &turn_id, role, restored.signature.as_deref())?);
        require(
            same || ended,
            "the execution profile changed; start a fresh task turn before attaching",
        )?;
        // Rounds may share one provider session. A second CLI on it would
        // write the same history, so show the one that is running.
        if let Some(live) = self.get(conversation, role)?
            && live.identity() == spec.resume
            && live.check_alive().is_ok()
        {
            return Ok(live);
        }
        let scope = match (turn_scope(core, &turn_id)?, &restored.signature) {
            // The settings changed since. No later turn uses this scope, so
            // none continues a session it would have started afresh.
            _ if !same => format!("ended:{turn_id}"),
            (Some((task, round)), Some(signature)) => format!(
                "{:?}:{}:{}",
                super::super::SessionPolicy::TaskRound { task, round },
                context.profile,
                signature
            ),
            // Match the per-phase scope the launch used, so attaching
            // finds the live session instead of replacing it.
            _ => super::role_session_scope(core, conversation, role, &context.profile),
        };
        let _pin = core.try_pin_worktree(&context.cwd).ok_or_else(|| {
            Error::Invalid("worktree cleanup is in progress; retry native restore".into())
        })?;
        drop(_graph);
        let _context = git::cancelled_by(&operation.cancel, || {
            recorded_context(core, conversation, &turn_id)
        })?;
        let session = self.prepare_scoped(core, conversation, role_key, spec, &scope);
        match core.store.cwd_moved_from(&turn_id, &spec.cwd)? {
            Some(former) => report_moved(core, conversation, role_key, &former, spec, session),
            None => session,
        }
    }

    /// Releases completed, unattached CLIs before their directory is removed.
    pub(crate) fn retire_directory(&self, path: &std::path::Path) -> Result<bool> {
        {
            let mut sessions = match self.sessions.try_lock() {
                Ok(sessions) => sessions,
                Err(std::sync::TryLockError::WouldBlock) => return Ok(false),
                Err(error) => return Err(invalid(error)),
            };
            let matching = sessions
                .iter()
                .filter(|(_, session)| session.spec.cwd == path)
                .collect::<Vec<_>>();
            for (_, session) in &matching {
                if Arc::strong_count(session) != 1
                    || session.protected()
                    || session.executing.load(Ordering::SeqCst)
                    || match session.terminal.try_lock() {
                        Ok(mut terminal) => terminal.attached(),
                        Err(std::sync::TryLockError::WouldBlock) => return Ok(false),
                        Err(error) => return Err(invalid(error)),
                    }
                {
                    return Ok(false);
                }
            }
            let keys = matching
                .into_iter()
                .map(|(key, _)| key.clone())
                .collect::<Vec<_>>();
            for key in keys {
                drop(sessions.remove(&key));
            }
        }
        Ok(true)
    }

    /// End an interrupted CLI while keeping its recorded provider session for resumption.
    pub(crate) fn retire_role(&self, conversation: &str, role: &str) -> Result<()> {
        let mut sessions = self.sessions.lock().map_err(invalid)?;
        let key = (conversation.to_owned(), role.to_owned());
        if let Some(session) = sessions.get(&key) {
            session.stop.store(true, Ordering::SeqCst);
            session.terminal.lock().map_err(invalid)?.terminate()?;
            sessions.remove(&key);
        }
        Ok(())
    }

    /// Whether the role's live CLI names `session`; one that names none holds
    /// `None`, as [`Self::prepare_scoped`] reuses it.
    pub(crate) fn holds_session(
        &self,
        conversation: &str,
        role: &str,
        session: Option<&str>,
    ) -> Result<bool> {
        let holds = |live: Arc<Session>| live.identity().as_deref() == session;
        Ok(self.get(conversation, role)?.is_some_and(holds))
    }

    /// Whether the role's live CLI has taken a prompt, so has the conversation.
    pub(crate) fn was_prompted(&self, conversation: &str, role: &str) -> Result<bool> {
        let prompted = |live: Arc<Session>| live.primed.load(Ordering::SeqCst);
        Ok(self.get(conversation, role)?.is_some_and(prompted))
    }

    /// Completion releases only this conversation's idle CLIs, including attached terminals.
    pub(crate) fn retire_conversation(&self, conversation: &str) -> Result<bool> {
        {
            let mut sessions = self.sessions.lock().map_err(invalid)?;
            if sessions.iter().any(|((owner, _), session)| {
                owner == conversation
                    && (session.executing.load(Ordering::SeqCst) || Arc::strong_count(session) != 1)
            }) {
                return Ok(false);
            }
            let keys = sessions
                .keys()
                .filter(|(owner, _)| owner == conversation)
                .cloned()
                .collect::<Vec<_>>();
            for key in keys {
                if let Some(session) = sessions.remove(&key) {
                    session.stop.store(true, Ordering::SeqCst);
                }
            }
        }
        Ok(true)
    }

    pub(crate) fn shutdown(&self) -> Result<()> {
        let retired = {
            let mut sessions = self.sessions.lock().map_err(invalid)?;
            self.generation.fetch_add(1, Ordering::SeqCst);
            for session in sessions.values() {
                session.stop.store(true, Ordering::SeqCst);
            }
            std::mem::take(&mut *sessions)
        };
        // Another thread may still be reading a session, so dropping it here
        // could leave its CLI to outlive the daemon.
        let mut result = Ok(());
        for session in retired.values() {
            let terminal = session.terminal.lock().map_err(invalid);
            result = result.and(terminal.and_then(|mut terminal| terminal.terminate()));
        }
        result
    }

    /// The role's running session, or a new one when its specification
    /// (apart from resume) differs or its CLI has ended.
    pub(crate) fn prepare_scoped(
        &self,
        core: &Core,
        conversation: &str,
        role: &str,
        spec: &agent::Spec,
        scope: &str,
    ) -> Result<Arc<Session>> {
        if let Some((id, _)) = super::super::task_role(role)
            && let Some(task) = core.store.task_by_id(id)?
        {
            let contract: super::super::tasks::TaskContract =
                serde_json::from_value(task.spec.clone())?;
            contract.require_not_deferred()?;
        }
        let operation = core.operation(conversation)?;
        let launch_lock = core
            .locks
            .turn(conversation, &format!("native-launch:{role}"));
        let _launch = launch_lock.lock().map_err(invalid)?;
        let serial = core.config_snapshot().policy.single_agent;
        let _serial = serial
            .then(|| self.serial_launch.lock().map_err(invalid))
            .transpose()?;
        let signature = session_signature(role, spec, scope);
        let key = (conversation.to_owned(), role.to_owned());
        if serial {
            let mut sessions = self.sessions.lock().map_err(invalid)?;
            for (other, session) in sessions
                .iter()
                .filter(|(other, session)| *other != &key && !session.protected())
            {
                require(
                    !session.executing.load(Ordering::SeqCst),
                    &format!("single-agent execution: {} is still active", other.1),
                )?;
                session.stop.store(true, Ordering::SeqCst);
                session.terminal.lock().map_err(invalid)?.terminate()?;
            }
            sessions.retain(|other, session| other == &key || session.protected());
        }
        let (existing, generation) = {
            let mut sessions = self.sessions.lock().map_err(invalid)?;
            // An earlier round opened for reading may hold the session this
            // launch continues.
            if spec.resume.is_some() {
                let history = format!("{role}#r");
                sessions.retain(|(owner, name), session| {
                    let superseded = owner == conversation
                        && name.starts_with(&history)
                        && session.identity() == spec.resume;
                    if superseded {
                        session.stop.store(true, Ordering::SeqCst);
                    }
                    !superseded
                });
            }
            (
                sessions.get(&key).cloned(),
                self.generation.load(Ordering::SeqCst),
            )
        };
        if let Some(session) = existing
            && session.serves(core, role, spec, scope)?
        {
            return Ok(session);
        }
        require(
            self.get(conversation, role)?
                .is_none_or(|session| !session.protected() || session.exited()),
            "this agent is parked on a provider limit in a session that cannot be replaced",
        )?;
        if let Some(session) = self.get(conversation, role)?
            && session.spec.provider == crate::config::ProviderKind::Pi
            && session.signature == signature
            && session.primed.load(Ordering::SeqCst)
            && spec.resume.is_none()
        {
            return Err(invalid(
                "Pi session already has context; resume its recorded JSONL explicitly",
            ));
        }
        {
            let mut sessions = self.sessions.lock().map_err(invalid)?;
            if serial && let Some(session) = sessions.get(&key) {
                require(
                    !session.executing.load(Ordering::SeqCst),
                    "single-agent execution: this agent is still active",
                )?;
                session.stop.store(true, Ordering::SeqCst);
                session.terminal.lock().map_err(invalid)?.terminate()?;
            }
            drop(sessions.remove(&key));
        }
        require(
            !operation.cancel.load(Ordering::SeqCst),
            "native session launch cancelled",
        )?;
        let session = Arc::new(Session::start(
            core,
            conversation.to_owned(),
            spec.clone(),
            signature,
            role,
        )?);
        let mut sessions = self.sessions.lock().map_err(invalid)?;
        if generation != self.generation.load(Ordering::SeqCst)
            || operation.cancel.load(Ordering::SeqCst)
        {
            drop(sessions);
            session.stop.store(true, Ordering::SeqCst);
            drop(session);
            return Err(invalid("native session launch cancelled during shutdown"));
        }
        sessions.insert(key, session.clone());
        Ok(session)
    }

    pub(crate) fn get(&self, conversation: &str, role: &str) -> Result<Option<Arc<Session>>> {
        Ok(self
            .sessions
            .lock()
            .map_err(invalid)?
            .get(&(conversation.into(), role.into()))
            .cloned())
    }

    /// What each executing role of `conversation` is busy with, and since when
    /// nothing new has come from it, as far as its screen tells.
    pub(crate) fn activity(&self, conversation: &str) -> Activity {
        let screens: Vec<_> = match self.sessions.lock() {
            Ok(sessions) => sessions
                .iter()
                .filter(|((owner, _), session)| {
                    owner == conversation && session.executing.load(Ordering::SeqCst)
                })
                .map(|((_, role), session)| {
                    let screen = Arc::clone(&session.screen);
                    (role.clone(), screen, Arc::clone(&session.pulse))
                })
                .collect(),
            Err(_) => return Activity::default(),
        };
        let mut activity = Activity::default();
        let now = store::now_ms();
        for (role, screen, pulse) in screens {
            let screen = terminal::tail(&screen, DOING_LINES);
            if let Ok(mut pulse) = pulse.lock() {
                let since = pulse.feel(&screen, now);
                // Short pauses are part of every work.
                if now - since >= QUIET_MS {
                    activity.quiet_since.insert(role.clone(), since);
                }
            }
            if let Some(doing) = doing::detect(&screen) {
                activity.doing.insert(role, doing);
            }
        }
        activity
    }

    /// Identifiers other live sessions already own.
    pub(super) fn claimed(&self) -> Vec<String> {
        self.sessions.lock().map_or_else(
            |_| vec![],
            |sessions| {
                sessions
                    .values()
                    .filter_map(|session| session.identity())
                    .collect()
            },
        )
    }
}

impl Session {
    /// Whether [`Registry::prepare_scoped`] runs `spec` on this live CLI.
    pub(crate) fn serves(
        &self,
        core: &Core,
        role: &str,
        spec: &agent::Spec,
        scope: &str,
    ) -> Result<bool> {
        // A CLI reads its tool list once: a turn that must reframe needs one
        // launched with that tool.
        let lists_tools = !matches!(role, ORCHESTRATOR | COMMENT_ORCHESTRATOR)
            || !core.reframing_eligible(&self.conversation)?;
        Ok((lists_tools || self.reframing)
            && self.signature == session_signature(role, spec, scope)
            && !self.stop.load(Ordering::SeqCst)
            && ((self.parked() && (spec.resume.is_none() || self.identity().is_none()))
                || spec.resume == self.identity()
                || !self.primed.load(Ordering::SeqCst))
            && self.check_alive().is_ok())
    }
}

fn report_moved(
    core: &Core,
    conversation: &str,
    role_key: &str,
    former: &Path,
    spec: &agent::Spec,
    session: Result<Arc<Session>>,
) -> Result<Arc<Session>> {
    let text = format!(
        "the {role_key} session ran in {}; that directory is now {}, and the provider \
         may not resume the session from there",
        former.display(),
        spec.cwd.display()
    );
    match session {
        Ok(session) => {
            core.notice(conversation, &text);
            Ok(session)
        }
        Err(error) => Err(invalid(format!("{error}; {text}"))),
    }
}

fn session_signature(role: &str, spec: &agent::Spec, scope: &str) -> String {
    let mut stable = spec.clone();
    stable.resume = None;
    if scope.is_empty() {
        format!("{role}:{stable:?}")
    } else {
        format!("{role}:{scope}:{stable:?}")
    }
}

fn parse_role_key(role_key: &str) -> Result<(&str, Option<u32>)> {
    match role_key.split_once("#r") {
        Some((role, round)) => Ok((
            role,
            Some(
                round
                    .parse()
                    .map_err(|_| invalid("invalid round in the session name"))?,
            ),
        )),
        None => Ok((role_key, None)),
    }
}

fn recorded_turn(
    core: &Core,
    conversation: &str,
    role: &str,
    round: Option<u32>,
) -> Result<String> {
    if let Some(round) = round {
        return recorded_round(core, conversation, role, round);
    }
    core.store
        .last_turn(conversation, role)?
        .map(|turn| turn.id)
        .ok_or_else(|| invalid("native session has not started"))
}

fn recorded_round(core: &Core, conversation: &str, role: &str, round: u32) -> Result<String> {
    core.store
        .db()
        .query_value(
            "SELECT t.id FROM turns t JOIN turn_scopes s ON s.turn_id=t.id
         WHERE t.conversation_id=?1 AND t.role=?2 AND s.round=?3 AND t.session_id IS NOT NULL
         ORDER BY t.started_ms DESC,t.rowid DESC LIMIT 1",
            rusqlite::params![conversation, role, round],
        )
        .optional()?
        .ok_or_else(|| invalid("no session was recorded for that round"))
}

fn recorded_context(core: &Core, conversation: &str, turn: &str) -> Result<store::RunContext> {
    let context = core
        .store
        .run_context(conversation, turn)?
        .ok_or_else(|| invalid("this run recorded no working directory to resume in"))?;
    if !context.cwd.is_dir() {
        restore_directory(core, &context)?;
    }
    Ok(context)
}

struct Restored {
    spec: agent::Spec,
    /// `None` when the profile the session ran with is gone or has another
    /// provider now.
    signature: Option<String>,
}

/// How to start the recorded CLI again. A session that `ended` can always be
/// looked at: when its profile has another provider now, the provider it ran
/// with starts with its own defaults.
fn restored_spec(core: &Core, context: &store::RunContext, ended: bool) -> Result<Restored> {
    let config = core.config_snapshot();
    let profile = current_profile(&config, context);
    let (profile, current) = match profile {
        Ok(profile) => (profile.clone(), true),
        Err(_) if ended => (provider_defaults(context)?, false),
        Err(error) => return Err(error),
    };
    let provider = config
        .providers
        .get(&profile.provider)
        .ok_or_else(|| invalid("the session's provider is not configured"))?;
    let (binary, args) = crate::config::resolve_command(provider, &profile)?;
    let mut spec = restored_agent_spec(core, context, &profile, binary, args);
    if !current {
        spec.effort = None;
        return Ok(Restored {
            spec,
            signature: None,
        });
    }
    let signature = super::super::rounds::spec_signature(&context.profile, profile.effort, &spec)?;
    Ok(Restored {
        spec,
        signature: Some(signature),
    })
}

fn current_profile<'a>(
    config: &'a crate::config::Config,
    context: &store::RunContext,
) -> Result<&'a crate::config::Profile> {
    let profile = config
        .profiles
        .get(&context.profile)
        .ok_or_else(|| invalid("the session's profile no longer exists"))?;
    require(
        agent::name(profile.provider) == context.provider,
        "the session's provider changed; start a new turn before attaching",
    )?;
    Ok(profile)
}

fn provider_defaults(context: &store::RunContext) -> Result<crate::config::Profile> {
    Ok(crate::config::Profile {
        provider: agent::provider(&context.provider)?,
        binary: None,
        args: Vec::new(),
        command: None,
        model: None,
        effort: crate::config::Effort::Medium,
        fallback: Vec::new(),
    })
}

fn restored_agent_spec(
    core: &Core,
    context: &store::RunContext,
    profile: &crate::config::Profile,
    binary: std::path::PathBuf,
    args: Vec<String>,
) -> agent::Spec {
    agent::Spec {
        provider: profile.provider,
        binary,
        args,
        model: profile.model.clone(),
        effort: profile
            .provider
            .native_effort(profile.effort)
            .map(str::to_owned),
        cwd: context.cwd.clone(),
        runtime: core.state.clone(),
        add_dirs: context.add_dirs.clone(),
        resume: context
            .provider_thread_id
            .clone()
            .or(context.provider_session_id.clone()),
    }
}

/// Whether no turn can still be waiting for this session.
fn turn_ended(core: &Core, turn: &str) -> Result<bool> {
    let query = "SELECT status NOT IN ('running','parked') FROM turns WHERE id=?1";
    Ok(core.store.db().query_value(query, [turn])?)
}

/// Whether the turn ran with the settings `signature` stands for. Turns of
/// roles without a task may have recorded none, which says nothing.
fn ran_with(core: &Core, turn: &str, role: &str, signature: Option<&str>) -> Result<bool> {
    let recorded: Option<String> = core
        .store
        .db()
        .query_value(
            "SELECT json_extract(payload,'$.execution_signature') FROM events
         WHERE turn_id=?1 AND kind='turn_started' ORDER BY seq DESC LIMIT 1",
            [turn],
        )
        .optional()?
        .flatten();
    if recorded.is_none() && super::super::task_role(role).is_none() {
        return Ok(true);
    }
    Ok(recorded.as_deref() == signature)
}
