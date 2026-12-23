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
    let _lifecycle = core
        .locks
        .session_lifecycle
        .lock()
        .expect("session lifecycle mutex");
    core.require_accepting()?;
    let start = TurnStart::new(core, setup)?;
    let (inbox, history_mail) = pending_inbox(
        core,
        start.conversation,
        &start.role,
        start.upto_message,
        start.recovery_origin.as_deref(),
    )?;
    let comments = pending_comments(core, start.conversation, &start.role, start.upto_message)?;
    let turn = core.store.start_turn_inner(
        start.conversation,
        &start.role,
        &start.provider,
        start.upto_message,
        start.plan_id.as_deref(),
        start.assignment.clone(),
        start.recovery_origin.as_deref(),
    )?;
    if start.recovery_origin.is_none() {
        core.store.supersede_interruptions(
            start.conversation,
            &start.role,
            start.assignment.as_ref(),
        )?;
    }
    drop(_lifecycle);
    attribute_inbox(core, start.conversation, &inbox, &turn.id)?;
    Ok(start.finish(turn, inbox, history_mail, comments))
}

struct TurnStart<'a> {
    session_policy: SessionPolicy,
    conversation: &'a str,
    plan_id: Option<String>,
    role: String,
    profile: Result<ResolvedProfile>,
    cwd: PathBuf,
    add_dirs: Vec<PathBuf>,

    upto_message: u64,
    provider: String,
    decision: Option<rounds::ResumeDecision>,
    resume: Option<String>,
    recovery_origin: Option<String>,
    assignment: Option<store::WorkflowAssignment>,
}

impl<'a> TurnStart<'a> {
    fn new(core: &Core, setup: TurnSetup<'a>) -> Result<Self> {
        let parts = SetupParts::from_setup(setup);
        let provider = profile_provider(&parts.profile);
        let (resume, decision) = resume_session(core, &parts, &provider)?;
        Ok(Self {
            session_policy: parts.session_policy,
            conversation: parts.conversation,
            plan_id: parts.plan_id,
            role: parts.role,
            profile: parts.profile,
            cwd: parts.cwd,
            add_dirs: parts.add_dirs,

            upto_message: parts.upto_message,
            provider,
            decision,
            resume,
            recovery_origin: parts.recovery_origin,
            assignment: parts.assignment,
        })
    }

    fn finish(
        self,
        turn: store::Turn,
        inbox: Vec<store::Mail>,
        history_mail: std::collections::HashSet<u64>,
        comments: Vec<u64>,
    ) -> TurnState<'a> {
        TurnState {
            session_policy: self.session_policy,
            conversation: self.conversation,
            role: self.role,
            profile: self.profile,
            cwd: self.cwd,
            add_dirs: self.add_dirs,

            provider: self.provider,
            resume: self.resume,
            decision: self.decision,
            inbox,
            history_mail,
            comments,
            turn,
        }
    }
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

struct SetupParts<'a> {
    session_policy: SessionPolicy,
    conversation: &'a str,
    plan_id: Option<String>,
    role: String,
    profile: Result<ResolvedProfile>,
    cwd: PathBuf,
    add_dirs: Vec<PathBuf>,

    upto_message: u64,
    recovery_origin: Option<String>,
    assignment: Option<store::WorkflowAssignment>,
}

impl<'a> SetupParts<'a> {
    fn from_setup(setup: TurnSetup<'a>) -> Self {
        let TurnSetup {
            session_policy,
            conversation,
            plan_id,
            role,
            profile,
            cwd,
            add_dirs,

            upto_message,
            recovery_origin,
            assignment,
        } = setup;
        Self {
            session_policy,
            conversation,
            plan_id,
            role,
            profile,
            cwd,
            add_dirs,

            upto_message,
            recovery_origin,
            assignment,
        }
    }
}

fn profile_provider(profile: &Result<ResolvedProfile>) -> String {
    profile
        .as_ref()
        .map_or("unconfigured", |profile| agent::name(profile.provider))
        .to_string()
}

fn resume_session(
    core: &Core,
    setup: &SetupParts<'_>,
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
