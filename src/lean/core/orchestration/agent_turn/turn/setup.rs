use super::*;
use crate::config::ProviderKind;
use crate::lean::launch::providers::pi;

pub(super) fn wait_until_resumed(
    core: &Core,
    conversation: &str,
    role: &str,
    cancel: &AtomicBool,
) -> Result<()> {
    if ORCHESTRATION_ROLES.contains(&role) || role == PLAN_REVIEWER {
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
        resume: start.resume,
        decision: start.decision,
        handoff: start.handoff,
        replace_session: start.replace_session,
        inbox,
        history_mail,
        comments,
        upto_message: setup.upto_message,
        turn,
    })
}

struct TurnStart<'a> {
    setup: TurnSetup<'a>,
    provider: String,
    resume: Option<String>,
    decision: Option<rounds::ResumeDecision>,
    handoff: bool,
    replace_session: bool,
}

impl<'a> TurnStart<'a> {
    fn new(core: &Core, setup: TurnSetup<'a>) -> Result<Self> {
        let provider = profile_provider(&setup.profile);
        let (recorded, decision) = resume_session(core, &setup, &provider)?;
        let (resume, handoff, replace_session) =
            core.interview_session(setup.conversation, &setup.role, recorded)?;
        // The interview may refuse the session an interrupted turn recorded.
        let decision = decision.filter(|decision| {
            resume.is_some() || matches!(decision, rounds::ResumeDecision::Fresh { .. })
        });
        Ok(Self {
            setup,
            provider,
            resume,
            decision,
            handoff,
            replace_session,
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

fn profile_provider(profile: &Result<ResolvedProfile>) -> String {
    profile
        .as_ref()
        .map_or("unconfigured", |profile| agent::name(profile.provider))
        .to_string()
}

fn resume_session(
    core: &Core,
    setup: &TurnSetup<'_>,
    provider: &str,
) -> Result<(Option<String>, Option<rounds::ResumeDecision>)> {
    let mut decision = None;
    let mut resume = match &setup.recovery_origin {
        Some(origin) => {
            let selected = core.interrupted_session(
                origin,
                &rounds::RecoveryScope {
                    conversation: setup.conversation,
                    role: &setup.role,
                    provider,
                    plan_id: setup.plan_id.as_deref(),
                    policy: &setup.session_policy,
                    assignment: setup.assignment.as_ref(),
                    profile: setup.profile.as_ref().ok(),
                    cwd: &setup.cwd,
                    add_dirs: &setup.add_dirs,
                },
            )?;
            let session = selected.session().map(str::to_owned);
            decision = Some(selected);
            session
        }
        None => core.session_for_turn(
            setup.conversation,
            &setup.role,
            provider,
            &setup.session_policy,
            setup.profile.as_ref().ok(),
            &setup.cwd,
            &setup.add_dirs,
        )?,
    };
    if provider == agent::name(ProviderKind::Pi)
        && let Some(path) = &resume
        && let Err(error) = pi::check_resume(path)
    {
        decision = Some(rounds::ResumeDecision::fresh(error.to_string()));
        resume = None;
    }
    Ok((resume, decision))
}
