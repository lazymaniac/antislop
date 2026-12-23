//! Typed transport evidence shared by native sessions and the park context.
//!
//! This module intentionally has no database dependency.  The durable hook is
//! supplied by the caller: t1 records the state transitions and fixture
//! tests observe them, while t2 can persist the same records.

use crate::lean::agent::{PromptOrigin, SubmissionState};
use crate::{Result, invalid};
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SubmissionRecord {
    pub turn: String,
    pub origin: PromptOrigin,
    /// The persisted prompt this record is about: 0 for the original, else the
    /// continuation's attempt number. It never changes during a tracker's life,
    /// so a late signal cannot land on a newer prompt.
    pub attempt: u32,
    pub state: SubmissionState,
    pub evidence: Vec<String>,
    pub completion_receipt: Option<String>,
}

pub(crate) type DurableSubmitHook = dyn Fn(SubmissionRecord) -> Result<()> + Send + Sync + 'static;

/// A positive signal that the CLI took the prompt. Silence, a missing tool call
/// and a quota line have no variant, so they cannot settle a submission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Acknowledgement {
    /// The gateway answered this tool call for the prompt's turn.
    Gateway { tool: String },
    /// Pi's adapter reported a later agent generation than at the write.
    PiGeneration,
    /// The turn's terminal result arrived.
    TerminalResult,
}

/// A monotonic, per-prompt transport record.  `write` calls the durable hook
/// before invoking the PTY write closure.  A partial or failed write therefore
/// leaves the record at `PossiblySubmitted`, never back at
/// `ProvenUnsubmitted`.
pub(crate) struct SubmissionTracker {
    record: SubmissionRecord,
    hook: Option<Arc<DurableSubmitHook>>,
}

impl SubmissionTracker {
    pub(crate) fn new(turn: &str, origin: PromptOrigin) -> Self {
        Self {
            record: SubmissionRecord {
                turn: turn.into(),
                origin,
                attempt: 0,
                state: SubmissionState::ProvenUnsubmitted,
                evidence: vec!["no PTY write observed".into()],
                completion_receipt: None,
            },
            hook: None,
        }
    }

    /// Names the continuation attempt this tracker writes. A durable store
    /// refuses a continuation left unnamed.
    #[cfg_attr(not(test), expect(dead_code, reason = "set by the parking task"))]
    pub(crate) fn set_attempt(&mut self, attempt: u32) {
        self.record.attempt = attempt;
    }

    pub(crate) fn record(&self) -> SubmissionRecord {
        self.record.clone()
    }

    #[cfg(test)]
    pub(crate) fn state(&self) -> SubmissionState {
        self.record.state
    }

    pub(crate) fn set_durable_hook(&mut self, hook: Option<Arc<DurableSubmitHook>>) {
        self.hook = hook;
    }

    /// Moves to `next` once the hook has persisted it: the record in memory
    /// never claims a state the caller could not store.
    fn transition(&mut self, state: SubmissionState, evidence: String) -> Result<()> {
        let mut next = self.record.clone();
        next.state = state;
        next.evidence.push(evidence);
        self.commit(next)
    }

    fn commit(&mut self, next: SubmissionRecord) -> Result<()> {
        if let Some(hook) = &self.hook {
            hook(next.clone())?;
        }
        self.record = next;
        Ok(())
    }

    /// Persist `PossiblySubmitted` before the first write.  Subsequent writes
    /// for this prompt do not need another durable transition.
    pub(crate) fn before_write(&mut self, evidence: &str) -> Result<()> {
        match self.record.state {
            SubmissionState::ProvenUnsubmitted => {
                self.transition(SubmissionState::PossiblySubmitted, evidence.into())
            }
            SubmissionState::PossiblySubmitted => Ok(()),
            SubmissionState::Accepted | SubmissionState::Completed => Err(invalid(
                "cannot write a prompt after its transport was accepted or completed",
            )),
        }
    }

    /// Run a PTY write under the durable-submit hook.  The closure may perform
    /// a partial write and then fail; either outcome remains
    /// `PossiblySubmitted`.
    pub(crate) fn write<T>(
        &mut self,
        evidence: &str,
        write: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        self.before_write(evidence)?;
        let result = write();
        if let Err(error) = &result {
            self.record.evidence.push(format!(
                "PTY write failed after possible partial write: {error}"
            ));
        }
        result
    }

    /// Record a positive signal for a prompt that was written.
    pub(crate) fn accepted(&mut self, signal: &Acknowledgement) -> Result<()> {
        if self.record.state == SubmissionState::PossiblySubmitted {
            self.transition(SubmissionState::Accepted, format!("{signal:?}"))?;
        }
        Ok(())
    }

    /// Record the durable completion receipt when the terminal MCP result
    /// arrives.  A terminal result is itself positive acknowledgement; if the
    /// observer saw the write but not the earlier acknowledgement, settle
    /// through `Accepted` first.
    pub(crate) fn completed(&mut self, receipt: String) -> Result<()> {
        if self.record.state == SubmissionState::ProvenUnsubmitted {
            // Do not invent a write history from a stale gateway result.
            return Ok(());
        }
        self.accepted(&Acknowledgement::TerminalResult)?;
        if self.record.state == SubmissionState::Accepted {
            let mut next = self.record.clone();
            next.state = SubmissionState::Completed;
            next.completion_receipt = Some(receipt);
            self.commit(next)?;
        }
        Ok(())
    }
}

#[cfg_attr(not(test), expect(dead_code, reason = "read by the parking task"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum IdentityEvidence {
    Launch(String),
    Gateway(String),
    ProviderMetadata(String),
}

#[cfg_attr(not(test), expect(dead_code, reason = "read by the parking task"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum IdentityState {
    Unbound,
    Verified(String),
}

#[cfg_attr(not(test), expect(dead_code, reason = "read by the parking task"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IdentityDiscovery {
    pub state: IdentityState,
    pub evidence: Vec<IdentityEvidence>,
}

#[cfg_attr(not(test), expect(dead_code, reason = "read by the parking task"))]
impl IdentityDiscovery {
    pub(crate) fn verified_id(&self) -> Option<&str> {
        match &self.state {
            IdentityState::Verified(id) => Some(id),
            IdentityState::Unbound => None,
        }
    }
}

#[cfg_attr(not(test), expect(dead_code, reason = "read by the parking task"))]
/// Convert the session's verified identity and its independent evidence
/// sources into the public discovery shape.  A late gateway identity is added
/// only by the session's immutable `get_or_insert` path.
pub(crate) fn identity_discovery(
    verified: Option<String>,
    launch: Option<String>,
    gateway: Option<String>,
    provider_metadata: Option<String>,
) -> IdentityDiscovery {
    let mut evidence = Vec::new();
    if let Some(id) = launch {
        evidence.push(IdentityEvidence::Launch(id));
    }
    if let Some(id) = gateway {
        evidence.push(IdentityEvidence::Gateway(id));
    }
    if let Some(metadata) = provider_metadata {
        evidence.push(IdentityEvidence::ProviderMetadata(metadata));
    }
    IdentityDiscovery {
        state: verified.map_or(IdentityState::Unbound, IdentityState::Verified),
        evidence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn native_submission_state_orders_durable_transitions_and_partial_writes() {
        let records = Arc::new(Mutex::new(Vec::new()));
        let captured = records.clone();
        let mut tracker = SubmissionTracker::new("turn-1", PromptOrigin::Original);
        tracker.set_durable_hook(Some(Arc::new(move |record| {
            captured.lock().unwrap().push(record);
            Ok(())
        })));
        assert_eq!(tracker.state(), SubmissionState::ProvenUnsubmitted);
        let mut pty = Vec::new();
        let result: Result<()> = tracker.write("before first paste", || {
            pty.extend_from_slice(b"partial");
            Err(crate::invalid("injected PTY failure"))
        });
        assert!(result.is_err());
        assert_eq!(tracker.state(), SubmissionState::PossiblySubmitted);
        assert_eq!(pty, b"partial");
        assert_eq!(records.lock().unwrap().len(), 1);
        assert_eq!(
            records.lock().unwrap()[0].state,
            SubmissionState::PossiblySubmitted
        );
        tracker.accepted(&Acknowledgement::PiGeneration).unwrap();
        assert_eq!(tracker.state(), SubmissionState::Accepted);
        tracker.completed("receipt-1".into()).unwrap();
        assert_eq!(tracker.state(), SubmissionState::Completed);
        assert_eq!(
            tracker.record().completion_receipt.as_deref(),
            Some("receipt-1")
        );
        assert_eq!(
            records.lock().unwrap().last().unwrap().state,
            SubmissionState::Completed
        );
    }

    #[test]
    fn native_submission_state_needs_a_write_before_a_signal_counts() {
        let mut tracker = SubmissionTracker::new("turn-2", PromptOrigin::Continuation);
        tracker.accepted(&Acknowledgement::PiGeneration).unwrap();
        tracker.completed("stale receipt".into()).unwrap();
        assert_eq!(tracker.state(), SubmissionState::ProvenUnsubmitted);
        assert!(tracker.record().completion_receipt.is_none());
        tracker.before_write("before Enter").unwrap();
        assert_eq!(tracker.state(), SubmissionState::PossiblySubmitted);
    }

    #[test]
    fn native_submission_state_never_outruns_the_durable_record() {
        let mut tracker = SubmissionTracker::new("turn-3", PromptOrigin::Original);
        tracker.set_durable_hook(Some(Arc::new(|_| Err(invalid("disk full")))));
        let written: Result<()> = tracker.write("before paste", || panic!("must not be written"));
        assert!(written.is_err());
        assert_eq!(tracker.state(), SubmissionState::ProvenUnsubmitted);
        tracker.set_durable_hook(None);
        tracker.before_write("before paste").unwrap();
        tracker.set_durable_hook(Some(Arc::new(|_| Err(invalid("disk full")))));
        // An acknowledgement that was not stored is observed again later.
        assert!(tracker.accepted(&Acknowledgement::PiGeneration).is_err());
        assert_eq!(tracker.state(), SubmissionState::PossiblySubmitted);
    }

    #[test]
    fn native_submission_state_identity_discovery_distinguishes_unbound_and_immutable_id() {
        let unbound = identity_discovery(None, None, None, None);
        assert_eq!(unbound.state, IdentityState::Unbound);
        assert!(unbound.verified_id().is_none());
        let verified = identity_discovery(
            Some("session-1".into()),
            Some("launch-1".into()),
            Some("session-1".into()),
            Some("provider metadata".into()),
        );
        assert_eq!(verified.verified_id(), Some("session-1"));
        assert_eq!(verified.evidence.len(), 3);
    }
}
