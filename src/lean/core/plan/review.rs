use crate::lean::agent_tools::turn_inputs::TurnInputs;
use crate::lean::prompt_context::SessionContext;
use crate::lean::*;

pub(in crate::lean) struct ReviewOutcome {
    pub report: String,
    pub verdict: Verdict,
}

pub(in crate::lean) struct ReviewRecovery {
    pub origin: String,
    pub upto_message: Option<u64>,
}

impl Core {
    /// An independent reviewer's verdict (a reviewer profile, its own
    /// session per role), or why there is none. `prompt` gets whether this is
    /// the session's first turn and the user's messages it has not seen.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::lean) fn review_with_assignment(
        self: &Arc<Self>,
        conversation: &str,
        role: &str,
        plan_id: Option<&str>,
        project: &Path,
        cancel: &AtomicBool,
        assignment: Option<store::WorkflowAssignment>,
        prompt: impl FnMut(bool, &str, &mut TurnInputs) -> String,
    ) -> Result<std::result::Result<Verdict, String>> {
        self.review_with_report_assignment(
            conversation,
            role,
            plan_id,
            project,
            cancel,
            assignment,
            prompt,
        )
        .map(|result| result.map(|outcome| outcome.verdict))
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::lean) fn review_with_report_assignment(
        self: &Arc<Self>,
        conversation: &str,
        role: &str,
        plan_id: Option<&str>,
        project: &Path,
        cancel: &AtomicBool,
        assignment: Option<store::WorkflowAssignment>,
        prompt: impl FnMut(bool, &str, &mut TurnInputs) -> String,
    ) -> Result<std::result::Result<ReviewOutcome, String>> {
        self.review_with_recovery_assignment(
            conversation,
            role,
            plan_id,
            project,
            cancel,
            assignment,
            None,
            prompt,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::lean) fn review_with_recovery_assignment(
        self: &Arc<Self>,
        conversation: &str,
        role: &str,
        plan_id: Option<&str>,
        project: &Path,
        cancel: &AtomicBool,
        assignment: Option<store::WorkflowAssignment>,
        recovery: Option<ReviewRecovery>,
        mut prompt: impl FnMut(bool, &str, &mut TurnInputs) -> String,
    ) -> Result<std::result::Result<ReviewOutcome, String>> {
        let config = self.config_snapshot();
        let answered = self.store.last_answered(conversation, role)?;
        let all = self.store.messages_by(conversation, "user", 0)?;
        let upto = recovery
            .as_ref()
            .and_then(|item| item.upto_message)
            .unwrap_or_else(|| all.last().map_or(0, |message| message.seq));
        let visible: Vec<_> = all
            .into_iter()
            .filter(|message| message.seq <= upto)
            .collect();
        let mut setup = review_setup(conversation, role, plan_id, project, &config, upto);
        setup.recovery_origin = recovery.map(|item| item.origin);
        setup.assignment = assignment;
        let answer = self.turn(setup, cancel, |session, inputs| {
            let first = session.introduce();
            let initial = first || answered == 0 || role == AUDITOR;
            prompt(
                initial,
                &review_request(&visible, if initial { 0 } else { answered }),
                inputs,
            )
        })?;
        self.review_outcome(conversation, role, answer)
    }

    /// Runs one agent turn and records it. `Ok(None)` means the turn failed
    /// or was cancelled; that is recorded on the turn and blocks nothing.
    pub(in crate::lean) fn turn(
        &self,
        setup: TurnSetup<'_>,
        cancel: &AtomicBool,
        prompt: impl FnMut(SessionContext, &mut TurnInputs) -> String,
    ) -> Result<Option<String>> {
        self.turn_inner(setup, cancel, prompt)
    }

    fn review_outcome(
        self: &Arc<Self>,
        conversation: &str,
        role: &str,
        answer: Option<String>,
    ) -> Result<std::result::Result<ReviewOutcome, String>> {
        Ok(match answer {
            Some(answer) => crate::lean::turn_result::TurnResult::parse_turn_review(&answer)
                .map(|(report, verdict)| ReviewOutcome { report, verdict })
                .ok_or_else(|| format!("the {role} ended its turn without a review")),
            None => Err(self
                .store
                .last_turn(conversation, role)?
                .and_then(|turn| turn.error)
                .unwrap_or_else(|| "no reason recorded".into())),
        })
    }
}

fn review_request(messages: &[Message], after: u64) -> String {
    messages
        .iter()
        .filter(|message| message.seq > after)
        .map(|message| message.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn review_setup<'a>(
    conversation: &'a str,
    role: &str,
    plan_id: Option<&str>,
    project: &Path,
    config: &Config,
    upto: u64,
) -> TurnSetup<'a> {
    TurnSetup {
        session_policy: if role == AUDITOR {
            SessionPolicy::Independent
        } else {
            SessionPolicy::Role
        },
        conversation,
        plan_id: plan_id.map(str::to_string),
        role: role.into(),
        profile: config.resolve(WorkKind::Orchestration, RoleKind::Reviewer),
        cwd: project.to_path_buf(),
        add_dirs: vec![],

        upto_message: upto,
        recovery_origin: None,
        assignment: None,
    }
}
