use super::*;
use crate::config::ProviderKind;
use crate::lean::core::held::is_held_by_pause;
use crate::lean::launch::providers::pi;

pub(super) fn wait_until_resumed(
    core: &Core,
    conversation: &str,
    role: &str,
    cancel: &AtomicBool,
) -> Result<()> {
    if !is_held_by_pause(role) {
        return Ok(());
    }
    while !cancel.load(Ordering::SeqCst) && core.store.paused(conversation)? {
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    Ok(())
}

pub(super) fn begin<'a>(core: &Core, setup: TurnSetup<'a>) -> Result<TurnState<'a>> {
    let lifecycle = core
        .locks
        .session_lifecycle
        .lock()
        .expect("session lifecycle mutex");
    core.require_accepting()?;
    let start = TurnStart::new(core, setup)?;
    let (inbox, history_mail) = pending_inbox(
        core,
        start.setup.conversation,
        &start.setup.role,
        start.setup.upto_message,
        start.setup.recovery_origin.as_deref(),
    )?;
    let comments = pending_comments(
        core,
        start.setup.conversation,
        &start.setup.role,
        start.setup.upto_message,
    )?;
    let turn = register_turn(core, &start)?;
    if start.setup.recovery_origin.is_none() {
        core.store.supersede_interruptions(
            start.setup.conversation,
            &start.setup.role,
            start.setup.assignment.as_ref(),
        )?;
    }
    drop(lifecycle);
    let setup = start.setup;
    attribute_inbox(core, setup.conversation, &inbox, &turn.id)?;
    Ok(TurnState {
        session_policy: setup.session_policy,
        conversation: setup.conversation,
        role: setup.role,
        profile: setup.profile,
        cwd: setup.cwd,
        add_dirs: setup.add_dirs,

        provider: start.provider,
        resume: start.session.resume,
        decision: start.session.decision,
        handoff: start.session.handoff,
        replace_session: start.session.replace_session,
        inbox,
        history_mail,
        comments,
        blocked: Vec::new(),
        upto_message: setup.upto_message,
        turn,
    })
}

struct TurnStart<'a> {
    setup: TurnSetup<'a>,
    provider: String,
    session: StartSession,
}

impl<'a> TurnStart<'a> {
    fn new(core: &Core, mut setup: TurnSetup<'a>) -> Result<Self> {
        let session = match setup.recovery_origin.clone() {
            Some(origin) => interrupted_session(core, &mut setup, &origin)?,
            None => resumable_session(
                core,
                &rounds::SessionQuery {
                    conversation: setup.conversation,
                    role: &setup.role,
                    provider: chain_provider(setup.profile.as_ref().ok()),
                    policy: &setup.session_policy,
                    chain: setup.profile.as_ref().ok(),
                    cwd: &setup.cwd,
                    add_dirs: &setup.add_dirs,
                },
            )?,
        };
        Ok(Self {
            provider: chain_provider(setup.profile.as_ref().ok()).into(),
            setup,
            session,
        })
    }
}

/// Register reviewer turns against the generation pinned by the caller.
fn register_turn(core: &Core, start: &TurnStart<'_>) -> Result<store::Turn> {
    let setup = &start.setup;
    let Some((task_id, true)) = task_role(&setup.role) else {
        return core.store.start_turn_with_assignment(
            setup.conversation,
            &setup.role,
            &start.provider,
            setup.upto_message,
            setup.plan_id.as_deref(),
            setup.assignment.clone(),
            setup.recovery_origin.as_deref(),
        );
    };
    let request = |expected_generation| store::ReviewTurnRequest {
        conversation: setup.conversation,
        task: task_id,
        provider: &start.provider,
        upto_message: setup.upto_message,
        plan_id: setup.plan_id.as_deref(),
        expected_generation,
    };
    let origin = store::ReviewTurnOrigin {
        assignment: setup.assignment.as_ref(),
        recovery_origin: setup.recovery_origin.as_deref(),
    };
    if let Some(generation) = setup.review_generation {
        return core
            .store
            .start_review_turn_from(request(generation), None, origin);
    }
    let task = core
        .store
        .task_by_id(task_id)?
        .ok_or_else(|| Error::Invalid(format!("task {task_id} no longer exists")))?;
    let spec: TaskContract = serde_json::from_value(task.spec.clone())?;
    let candidate = core.review_risk_candidate(&spec)?;
    core.store
        .start_review_turn_from(request(task.input_generation), Some(&candidate), origin)
}

/// Reads the pending mail and comments again for a successor turn, so that
/// each item is in the prompt that succeeds once and is delivered once.
pub(super) fn take_over_pending(core: &Core, state: &mut TurnState<'_>) -> Result<()> {
    let upto = state.turn.upto_message;
    let origin = state.turn.recovery_origin.as_deref();
    let (inbox, history_mail) = pending_inbox(core, state.conversation, &state.role, upto, origin)?;
    state.comments = pending_comments(core, state.conversation, &state.role, upto)?;
    attribute_inbox(core, state.conversation, &inbox, &state.turn.id)?;
    state.inbox = inbox;
    state.history_mail = history_mail;
    Ok(())
}

fn pending_inbox(
    core: &Core,
    conversation: &str,
    role: &str,
    upto_message: u64,
    origin: Option<&str>,
) -> Result<(Vec<store::Mail>, std::collections::HashSet<u64>)> {
    let mut inbox = core.store.pending_mail(conversation, role)?;
    if let Some(origin) = origin {
        inbox.extend(core.store.unfinished_mail(conversation, role, origin)?);
        inbox.sort_by_key(|mail| mail.id);
    }
    if role != ORCHESTRATOR {
        return Ok((inbox, Default::default()));
    }
    let mut visible = Vec::with_capacity(inbox.len());
    let mut history_mail = std::collections::HashSet::new();
    for mail in inbox {
        if mail.kind == "agent_work"
            && let Some(message) = core.store.agent_mail_user_message(conversation, mail.id)?
        {
            if message > upto_message {
                continue;
            }
            history_mail.insert(mail.id);
        }
        visible.push(mail);
    }
    Ok((visible, history_mail))
}

fn pending_comments(
    core: &Core,
    conversation: &str,
    role: &str,
    upto_message: u64,
) -> Result<Vec<u64>> {
    if !matches!(role, ORCHESTRATOR | COMMENT_ORCHESTRATOR | PLANNER) {
        return Ok(Vec::new());
    }
    let answered = core.store.last_orchestration_answered(conversation)?;
    let asked = core.asked_since(conversation, answered, upto_message)?;
    let handed_off = role == PLANNER && asked.iter().any(|message| message.author == REPLAN);
    Ok(core
        .store
        .comments_for_turn(conversation, &asked)?
        .into_iter()
        .filter(|comment| {
            handed_off
                || crate::lean::core::orchestration::comment_helpers::is_plan_target(
                    &comment.target,
                ) == (role == PLANNER)
                || role != PLANNER && comment.plan_id.is_none()
        })
        .map(|comment| comment.id)
        .collect())
}

fn attribute_inbox(
    core: &Core,
    conversation: &str,
    inbox: &[store::Mail],
    turn: &str,
) -> Result<()> {
    let ids = inbox.iter().map(|mail| mail.id).collect::<Vec<_>>();
    core.store.attribute_mail(conversation, &ids, turn)
}

fn chain_provider(chain: Option<&ProfileChain>) -> &'static str {
    chain.map_or("unconfigured", |chain| agent::name(chain.primary.provider))
}

/// The session a turn starts with.
pub(super) struct StartSession {
    pub(super) resume: Option<String>,
    pub(super) decision: Option<rounds::ResumeDecision>,
    /// The turn continues a pending handoff.
    pub(super) handoff: bool,
    /// The live CLI must be replaced first.
    pub(super) replace_session: bool,
}

/// The session of a turn that continues the interrupted turn `origin`. It goes
/// on with the profile that ran it, also when that was a fallback; without a
/// session to resume the chain keeps its order.
fn interrupted_session(
    core: &Core,
    setup: &mut TurnSetup<'_>,
    origin: &str,
) -> Result<StartSession> {
    let mut chain = setup.profile.as_ref().ok().cloned();
    let context = core.store.run_context(setup.conversation, origin)?;
    if let (Some(chain), Some(context)) = (&mut chain, context) {
        put_first(chain, &context.profile);
    }
    let decision = core.interrupted_session(
        origin,
        &rounds::RecoveryScope {
            conversation: setup.conversation,
            role: &setup.role,
            provider: chain_provider(chain.as_ref()),
            plan_id: setup.plan_id.as_deref(),
            policy: &setup.session_policy,
            assignment: setup.assignment.as_ref(),
            profile: chain.as_ref().map(|chain| &chain.primary),
            cwd: &setup.cwd,
            add_dirs: &setup.add_dirs,
        },
    )?;
    let recorded = decision.session().map(str::to_owned);
    if let Some(chain) = chain.filter(|_| recorded.is_some()) {
        setup.profile = Ok(chain);
    }
    let provider = chain_provider(setup.profile.as_ref().ok());
    start_session(
        core,
        setup.conversation,
        &setup.role,
        provider,
        recorded,
        Some(decision),
    )
}

fn put_first(chain: &mut ProfileChain, profile: &str) {
    let position = chain
        .fallbacks
        .iter()
        .position(|fallback| fallback.profile == profile);
    if let Some(position) = position {
        let first = chain.fallbacks.remove(position);
        let passed = std::mem::replace(&mut chain.primary, first);
        chain.fallbacks.insert(0, passed);
    }
}

pub(super) fn resumable_session(
    core: &Core,
    query: &rounds::SessionQuery<'_>,
) -> Result<StartSession> {
    let recorded = core.session_for_turn(query)?;
    start_session(
        core,
        query.conversation,
        query.role,
        query.provider,
        recorded,
        None,
    )
}

fn start_session(
    core: &Core,
    conversation: &str,
    role: &str,
    provider: &str,
    mut recorded: Option<String>,
    mut decision: Option<rounds::ResumeDecision>,
) -> Result<StartSession> {
    if provider == agent::name(ProviderKind::Pi)
        && let Some(path) = &recorded
        && let Err(error) = pi::check_resume(path)
    {
        decision = Some(rounds::ResumeDecision::fresh(error.to_string()));
        recorded = None;
    }
    let (resume, handoff, replace_session) =
        core.interview_session(conversation, role, recorded)?;
    // The interview may refuse the session an interrupted turn recorded.
    let decision = decision.filter(|decision| {
        resume.is_some() || matches!(decision, rounds::ResumeDecision::Fresh { .. })
    });
    Ok(StartSession {
        resume,
        decision,
        handoff,
        replace_session,
    })
}
