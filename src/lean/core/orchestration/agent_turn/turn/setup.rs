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
    profile: Result<ResolvedProfile>,
    cwd: PathBuf,
    add_dirs: Vec<PathBuf>,

    upto_message: u64,
    provider: String,
    resume: Option<String>,
    review_selection: Option<Vec<(String, String)>>,
}

/// Register a turn, pinning a reviewer generation before launch.
/// Reviewer turns use the exact risk-retention registration API: a
/// supplied selection pins (first insertion wins, legacy generations
/// pin shipped defaults); without one, an already-pinned generation
/// is required and a legacy-reviewed generation is upgraded. A
/// missing/corrupt pin or a stale generation errors here, before any
/// native CLI connects.
fn register_turn(core: &Core, start: &TurnStart<'_>) -> Result<store::Turn> {
    let Some((task_id, reviewer)) = task_role(&start.role) else {
        return core.store.start_turn(
            start.conversation,
            &start.role,
            &start.provider,
            start.upto_message,
            start.plan_id.as_deref(),
        );
    };
    if !reviewer {
        return core.store.start_turn(
            start.conversation,
            &start.role,
            &start.provider,
            start.upto_message,
            start.plan_id.as_deref(),
        );
    }
    let task = core
        .store
        .task_by_id(task_id)?
        .ok_or_else(|| Error::Invalid(format!("task {task_id} no longer exists")))?;
    let expected_generation = task.input_generation;
    // A supplied selection (pinned by the caller before launch) wins;
    // otherwise select from the active project Config here, before any
    // native CLI connects. First insertion wins for the generation.
    let selection = match &start.review_selection {
        Some(selection) => selection.clone(),
        None => {
            let spec: crate::lean::tasks::TaskContract = serde_json::from_value(task.spec.clone())?;
            crate::lean::risks::effective_for_task(&core.config_snapshot(), &spec)
        }
    };
    let candidate: Vec<store::ReviewRiskSelection> = selection
        .into_iter()
        .map(|(id, text)| store::ReviewRiskSelection::new(id, text))
        .collect();
    core.store.start_review_turn(
        start.conversation,
        task_id,
        &start.provider,
        start.upto_message,
        start.plan_id.as_deref(),
        expected_generation,
        &candidate,
    )
}

impl<'a> TurnStart<'a> {
    fn new(core: &Core, setup: TurnSetup<'a>) -> Result<Self> {
        let parts = SetupParts::from_setup(setup);
        let provider = profile_provider(&parts.profile);
        let resume = resume_session(core, &parts, &provider)?;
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
            review_selection: parts.review_selection,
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
    profile: Result<ResolvedProfile>,
    cwd: PathBuf,
    add_dirs: Vec<PathBuf>,

    upto_message: u64,
    review_selection: Option<Vec<(String, String)>>,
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
            review_selection,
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
            review_selection,
        }
    }
}

fn profile_provider(profile: &Result<ResolvedProfile>) -> String {
    profile
        .as_ref()
        .map_or("unconfigured", |profile| agent::name(profile.provider))
        .to_string()
}

fn resume_session(core: &Core, setup: &SetupParts<'_>, provider: &str) -> Result<Option<String>> {
    core.session_for_turn(
        setup.conversation,
        &setup.role,
        provider,
        &setup.session_policy,
        setup.profile.as_ref().ok(),
        &setup.cwd,
        &setup.add_dirs,
    )
}
