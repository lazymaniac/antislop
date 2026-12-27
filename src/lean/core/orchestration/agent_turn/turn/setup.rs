use super::*;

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
    let start = TurnStart::new(core, setup)?;
    let (inbox, history_mail) =
        pending_inbox(core, start.conversation, &start.role, start.upto_message)?;
    let comments = pending_comments(core, start.conversation, &start.role, start.upto_message)?;
    let turn = register_turn(core, &start)?;
    attribute_inbox(core, start.conversation, &inbox, &turn.id)?;
    Ok(start.finish(turn, inbox, history_mail, comments))
}

struct TurnStart<'a> {
    session_policy: SessionPolicy,
    conversation: &'a str,
    plan_id: Option<String>,
    role: String,
    profile: Result<ProfileChain>,
    cwd: PathBuf,
    add_dirs: Vec<PathBuf>,

    upto_message: u64,
    provider: String,
    resume: Option<String>,
    review_generation: Option<i64>,
    handoff: bool,
    replace_session: bool,
}

/// Register reviewer turns against the generation pinned by the caller.
fn register_turn(core: &Core, start: &TurnStart<'_>) -> Result<store::Turn> {
    let Some((task_id, true)) = task_role(&start.role) else {
        return core.store.start_turn(
            start.conversation,
            &start.role,
            &start.provider,
            start.upto_message,
            start.plan_id.as_deref(),
        );
    };
    let request = |expected_generation| store::ReviewTurnRequest {
        conversation: start.conversation,
        task: task_id,
        provider: &start.provider,
        upto_message: start.upto_message,
        plan_id: start.plan_id.as_deref(),
        expected_generation,
    };
    if let Some(generation) = start.review_generation {
        return core.store.start_review_turn_marked(request(generation));
    }
    let task = core
        .store
        .task_by_id(task_id)?
        .ok_or_else(|| Error::Invalid(format!("task {task_id} no longer exists")))?;
    let spec: TaskContract = serde_json::from_value(task.spec.clone())?;
    let candidate = core.review_risk_candidate(&spec)?;
    core.store
        .start_review_turn(request(task.input_generation), &candidate)
}

impl<'a> TurnStart<'a> {
    fn new(core: &Core, setup: TurnSetup<'a>) -> Result<Self> {
        let parts = SetupParts::from_setup(setup);
        let provider = profile_provider(&parts.profile);
        let (resume, handoff, replace_session) = resume_session(core, &parts, &provider)?;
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
            resume,
            review_generation: parts.review_generation,
            handoff,
            replace_session,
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
            handoff: self.handoff,
            replace_session: self.replace_session,
            inbox,
            history_mail,
            comments,
            blocked: Vec::new(),
            upto_message: self.upto_message,
            turn,
        }
    }
}

/// Reads the pending mail and comments again for a successor turn, so that
/// each item is in the prompt that succeeds once and is delivered once.
pub(super) fn take_over_pending(core: &Core, state: &mut TurnState<'_>) -> Result<()> {
    let upto = state.turn.upto_message;
    let (inbox, history_mail) = pending_inbox(core, state.conversation, &state.role, upto)?;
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
) -> Result<(Vec<store::Mail>, std::collections::HashSet<u64>)> {
    let inbox = core.store.pending_mail(conversation, role)?;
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
    profile: Result<ProfileChain>,
    cwd: PathBuf,
    add_dirs: Vec<PathBuf>,

    upto_message: u64,
    review_generation: Option<i64>,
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
            review_generation,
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
            review_generation,
        }
    }
}

fn profile_provider(profile: &Result<ProfileChain>) -> String {
    profile
        .as_ref()
        .map_or("unconfigured", |chain| agent::name(chain.primary.provider))
        .to_string()
}

fn resume_session(
    core: &Core,
    setup: &SetupParts<'_>,
    provider: &str,
) -> Result<(Option<String>, bool, bool)> {
    let query = SessionQuery {
        conversation: setup.conversation,
        role: &setup.role,
        provider,
        policy: &setup.session_policy,
        chain: setup.profile.as_ref().ok(),
        cwd: &setup.cwd,
        add_dirs: &setup.add_dirs,
    };
    resumable_session(core, &query)
}

/// What selects the session a turn continues.
pub(super) struct SessionQuery<'a> {
    pub(super) conversation: &'a str,
    pub(super) role: &'a str,
    pub(super) provider: &'a str,
    pub(super) policy: &'a SessionPolicy,
    pub(super) chain: Option<&'a ProfileChain>,
    pub(super) cwd: &'a Path,
    pub(super) add_dirs: &'a [PathBuf],
}

/// The session a turn resumes, whether it continues a pending handoff, and
/// whether the live CLI must be replaced first.
pub(super) fn resumable_session(
    core: &Core,
    query: &SessionQuery<'_>,
) -> Result<(Option<String>, bool, bool)> {
    let recorded = core.session_for_turn(
        query.conversation,
        query.role,
        query.provider,
        query.policy,
        query.chain,
        query.cwd,
        query.add_dirs,
    )?;
    core.interview_session(query.conversation, query.role, recorded)
}
