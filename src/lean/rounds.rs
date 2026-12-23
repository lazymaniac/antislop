//! Durable round boundaries and the explicit context carried across them.
use super::*;
use rusqlite::{OptionalExtension, params};

#[path = "rounds/handoff.rs"]
mod handoff;

#[path = "rounds/session.rs"]
mod session;

#[cfg(test)]
#[path = "rounds/tests.rs"]
mod tests;

/// How a launch treats an earlier provider session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResumeDecision {
    Reuse { session: String },
    Fresh { reason: String },
}

impl ResumeDecision {
    pub(super) fn fresh(reason: impl Into<String>) -> Self {
        Self::Fresh {
            reason: reason.into(),
        }
    }

    pub(super) fn session(&self) -> Option<&str> {
        match self {
            Self::Reuse { session } => Some(session),
            Self::Fresh { .. } => None,
        }
    }
}

/// The live launch an interrupted turn's session is compared against.
pub(super) struct RecoveryScope<'a> {
    pub conversation: &'a str,
    pub role: &'a str,
    pub provider: &'a str,
    pub plan_id: Option<&'a str>,
    pub policy: &'a SessionPolicy,
    pub assignment: Option<&'a store::WorkflowAssignment>,
    pub profile: Option<&'a ResolvedProfile>,
    pub cwd: &'a Path,
    pub add_dirs: &'a [PathBuf],
}

#[derive(Debug)]
pub(crate) struct RoundHandoff {
    pub round: u32,
    pub change_kind: tasks::ChangeKind,
    pub report: Option<(u32, String)>,
    pub verdict: Option<serde_json::Value>,
    pub files: Vec<String>,
    pub base: Option<String>,
    pub result: Option<String>,
    pub interrupted: bool,
    pub interruptions: Vec<RoundInterruption>,
    pub comments: Vec<Comment>,
    pub protected_paths: Vec<String>,
    pub primary: PathBuf,
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct RoundInterruption {
    pub round: u32,
    pub role: String,
    pub status: String,
    pub reason: Option<String>,
}

/// Hash only provider execution settings, never repository contents or secrets in logs.
/// Keeping this in turn metadata avoids a second session archive or schema change.
pub(super) fn execution_signature(profile: &ResolvedProfile) -> Result<String> {
    execution_signature_fields(
        &profile.profile,
        profile.provider,
        &profile.binary,
        &profile.args,
        profile.model.as_deref(),
        profile.native_effort.as_deref(),
        profile.effort,
    )
}

pub(super) fn spec_signature(
    profile: &str,
    effort: crate::config::Effort,
    spec: &agent::Spec,
) -> Result<String> {
    execution_signature_fields(
        profile,
        spec.provider,
        &spec.binary,
        &spec.args,
        spec.model.as_deref(),
        spec.effort.as_deref(),
        effort,
    )
}

fn execution_signature_fields(
    profile: &str,
    provider: crate::config::ProviderKind,
    binary: &Path,
    args: &[String],
    model: Option<&str>,
    effort: Option<&str>,
    configured_effort: crate::config::Effort,
) -> Result<String> {
    use sha2::Digest;
    let encoded = serde_json::to_vec(&json!({"profile":profile,"provider":provider,
        "binary":binary,"args":args,"model":model,"effort":effort,"configured_effort":configured_effort}))?;
    Ok(sha2::Sha256::digest(encoded)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

impl Core {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn session_for_turn(
        &self,
        conversation: &str,
        role: &str,
        provider: &str,
        policy: &SessionPolicy,
        profile: Option<&ResolvedProfile>,
        cwd: &Path,
        add_dirs: &[PathBuf],
    ) -> Result<Option<String>> {
        if matches!(policy, SessionPolicy::Independent) {
            return Ok(None);
        }
        let SessionPolicy::TaskRound { task, round } = policy else {
            let Some(session) = self.store.last_session(conversation, role, provider)? else {
                return Ok(None);
            };
            // A resume keeps the recorded conversation active, so a changed
            // model or effort must not reuse a session built for the old
            // settings: only carry the session while the signature recorded
            // by the turn that produced it still matches the live profile.
            let Some(profile) = profile else {
                return Ok(Some(session));
            };
            let expected = execution_signature(profile)?;
            let recorded = self.role_session_signature(conversation, role, &session)?;
            return Ok((recorded.as_deref() == Some(expected.as_str())).then_some(session));
        };
        self.matching_round_session(
            conversation,
            role,
            provider,
            task,
            *round,
            profile,
            cwd,
            add_dirs,
        )
    }

    pub(super) fn round_handoff(&self, id: &str, round: u32, cwd: &Path) -> Result<RoundHandoff> {
        let task = self
            .store
            .task_by_id(id)?
            .ok_or_else(|| Error::Invalid(format!("task {id} does not exist")))?;
        let spec: tasks::TaskContract = serde_json::from_value(task.spec.clone())?;
        let mut handoff = self.new_handoff(id, round, &task)?;
        self.add_handoff_comments(&task, &mut handoff)?;
        self.add_protected_paths(&task, &spec, &mut handoff)?;
        handoff.interruptions = self.round_interruptions(id, round)?;
        self.recover_previous_rounds(id, round, cwd, &mut handoff)?;
        Ok(handoff)
    }
}
