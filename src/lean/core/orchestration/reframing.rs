//! The interview reframing gate and its handoff to a fresh orchestrator
//! session. The durable state lives with the store's reframing record.
use crate::lean::store::InterviewReframingRecord;
use crate::lean::*;
use rusqlite::OptionalExtension;

impl Core {
    /// Whether `turn` is at a work entry that has not reframed yet.
    pub(in crate::lean) fn reframing_eligible_turn(
        &self,
        conversation: &str,
        turn: &str,
    ) -> Result<bool> {
        Ok(self
            .store
            .interview_reframing_boundary(conversation, turn)?
            .is_some_and(|boundary| !boundary.already_recorded))
    }

    /// The same for the orchestrator turn running now, if any.
    pub(in crate::lean) fn reframing_eligible(&self, conversation: &str) -> Result<bool> {
        match self.store.last_turn(conversation, ORCHESTRATOR)? {
            Some(turn) if turn.status == TurnStatus::Running => {
                self.reframing_eligible_turn(conversation, &turn.id)
            }
            _ => Ok(false),
        }
    }

    /// The recorded reframing that no fresh session has completed yet.
    pub(in crate::lean) fn reframing_handoff(
        &self,
        conversation: &str,
    ) -> Result<Option<InterviewReframingRecord>> {
        Ok(self
            .store
            .active_interview_reframing(conversation)?
            .filter(|record| record.state != "completed"))
    }

    /// The boundary a pending handoff runs at even without a new message. A
    /// failed or cancelled attempt waits for the user instead of spinning.
    pub(in crate::lean) fn reframing_handoff_due(&self, conversation: &str) -> Result<Option<u64>> {
        let Some(record) = self.reframing_handoff(conversation)? else {
            return Ok(None);
        };
        let Some(last) = self.store.last_orchestration_turn(conversation)? else {
            return Ok(None);
        };
        if !matches!(last.status, TurnStatus::Done | TurnStatus::Interrupted) {
            return Ok(None);
        }
        let boundary = record.payload["source_boundary"]
            .as_u64()
            .ok_or_else(|| crate::invalid("recorded reframing has no source boundary"))?;
        Ok(Some(boundary.max(last.upto_message)))
    }

    /// The session a turn of `role` resumes, whether it continues a pending
    /// handoff, and whether the live CLI must be replaced first. The CLI that
    /// reframed stays out of every later turn; a pending handoff resumes only
    /// the fresh session an earlier attempt of it already claimed.
    pub(in crate::lean) fn interview_session(
        &self,
        conversation: &str,
        role: &str,
        recorded: Option<String>,
    ) -> Result<(Option<String>, bool, bool)> {
        if !matches!(role, ORCHESTRATOR | COMMENT_ORCHESTRATOR) {
            return Ok((recorded, false, false));
        }
        if let Some(record) = self.reframing_handoff(conversation)? {
            let resume =
                recorded.filter(|session| record.claimed_session.as_ref() == Some(session));
            return Ok((resume, true, true));
        }
        match recorded {
            Some(session) if self.is_reframing_session(conversation, &session)? => {
                Ok((None, false, true))
            }
            resume => Ok((resume, false, false)),
        }
    }

    /// Whether `session` belongs to a CLI that reframed, which is never resumed.
    pub(in crate::lean) fn is_reframing_session(
        &self,
        conversation: &str,
        session: &str,
    ) -> Result<bool> {
        Ok(self.store.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM interview_reframings h JOIN turns t ON t.id=h.origin_turn
             WHERE h.conversation_id=?1 AND t.session_id=?2)",
            rusqlite::params![conversation, session],
            |row| row.get(0),
        )?)
    }

    /// Associates a pending handoff with the fresh turn that took its prompt.
    /// A provider that reports no identifier is identified by the turn.
    pub(in crate::lean) fn bind_reframing_handoff(
        &self,
        conversation: &str,
        turn: &str,
        session: Option<&str>,
    ) -> Result<()> {
        let Some(record) = self.reframing_handoff(conversation)? else {
            return Ok(());
        };
        if record.origin_turn == turn || record.claimed_turn.as_deref() == Some(turn) {
            return Ok(());
        }
        let row: Option<(String, Option<String>)> = self
            .store
            .db()
            .query_row(
                "SELECT role,session_id FROM turns WHERE id=?1 AND conversation_id=?2",
                rusqlite::params![turn, conversation],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let Some((role, recorded)) = row else {
            return Ok(());
        };
        if !matches!(role.as_str(), ORCHESTRATOR | COMMENT_ORCHESTRATOR) {
            return Ok(());
        }
        let session = session
            .map(str::to_owned)
            .or(recorded)
            .unwrap_or_else(|| format!("turn:{turn}"));
        self.store
            .bind_interview_reframing(conversation, record.entry_seq, turn, &session)?;
        Ok(())
    }

    /// Retires the handoff once the fresh turn's result was applied.
    pub(in crate::lean) fn complete_reframing_handoff(
        &self,
        conversation: &str,
        turn: &str,
    ) -> Result<()> {
        for record in self.store.pending_interview_reframings(conversation)? {
            if record.claimed_turn.as_deref() == Some(turn)
                && let Some(session) = &record.claimed_session
            {
                self.store.complete_interview_reframing(
                    conversation,
                    record.entry_seq,
                    turn,
                    session,
                )?;
            }
        }
        Ok(())
    }
}
