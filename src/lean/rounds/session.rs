use super::*;
use crate::lean::store::provider_blocks::started_no_cli;

impl Core {
    pub(in crate::lean) fn session_for_turn(
        &self,
        query: &SessionQuery<'_>,
    ) -> Result<Option<String>> {
        match query.policy {
            SessionPolicy::Independent => Ok(None),
            SessionPolicy::Role => self.role_session(query),
            SessionPolicy::TaskRound { task, round } => self.round_session(query, task, *round),
        }
    }

    fn role_session(&self, query: &SessionQuery<'_>) -> Result<Option<String>> {
        let (conversation, role) = (query.conversation, query.role);
        if self.store.fallback_was_cut_off(conversation, role)? {
            return Ok(None);
        }
        let last = self
            .store
            .last_session(conversation, role, query.provider)?;
        let (Some(session), Some(chain)) = (&last, query.chain) else {
            return Ok(last);
        };
        let name = &chain.primary.profile;
        if chain.has_fallback
            && self
                .store
                .another_profile_ran_since(conversation, role, session, name)?
        {
            return Ok(None);
        }
        // A resume keeps the recorded conversation active, so a changed
        // model or effort must not reuse a session built for the old
        // settings: only carry the session while the signature recorded
        // by the turn that produced it still matches the live profile.
        let expected = execution_signature(&chain.primary)?;
        let recorded = self.role_session_signature(conversation, role, session)?;
        Ok(last.filter(|_| recorded == Some(expected)))
    }

    fn round_session(
        &self,
        query: &SessionQuery<'_>,
        task: &str,
        round: u32,
    ) -> Result<Option<String>> {
        let (conversation, role) = (query.conversation, query.role);
        let recorded = match self.scoped_turn(conversation, role, task, round)? {
            Some(recorded) => Some(recorded),
            None => self.previous_round_turn(conversation, role, task, round)?,
        };
        let Some((turn, Some(session))) = recorded else {
            return Ok(None);
        };
        if self.store.turn_moved_from(&turn)?.is_some() {
            return Ok(None);
        }
        let Some(context) = self.store.run_context(conversation, &turn)? else {
            return Ok(None);
        };
        let matches = self.session_matches_context(query, &turn, &context)?;
        Ok(matches.then_some(session))
    }

    /// Whether `role` already took a turn in this round of the task.
    pub(in crate::lean) fn has_round_turn(
        &self,
        conversation: &str,
        role: &str,
        task: &Task,
    ) -> Result<bool> {
        Ok(self
            .scoped_turn(conversation, role, &task.id, task.round)?
            .is_some())
    }

    fn scoped_turn(
        &self,
        conversation: &str,
        role: &str,
        task: &str,
        round: u32,
    ) -> Result<Option<(String, Option<String>)>> {
        let query = concat!(
            "SELECT t.id,t.session_id FROM turns t JOIN turn_scopes s ON s.turn_id=t.id
             WHERE t.conversation_id=?1 AND t.role=?2
             AND s.task_id=?3 AND s.round=?4 AND NOT ",
            started_no_cli!(),
            " ORDER BY t.started_ms DESC,t.rowid DESC LIMIT 1"
        );
        Ok(self
            .store
            .db()
            .query_row(query, params![conversation, role, task, round], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?)
    }

    /// The role's last turn on this task when the round it belongs to ended
    /// normally: a review sent the work back or a question was answered. The
    /// next round then continues that conversation instead of learning the
    /// task again. Changed inputs, a turn that failed or was stopped since, a
    /// retry or restart somebody asked for, and work reopened after its
    /// approval all begin a fresh one.
    fn previous_round_turn(
        &self,
        conversation: &str,
        role: &str,
        task: &str,
        round: u32,
    ) -> Result<Option<(String, Option<String>)>> {
        Ok(self
            .store
            .db()
            .query_row(
                "SELECT t.id,t.session_id FROM turns t
             JOIN turn_scopes s ON s.turn_id=t.id
             JOIN turn_inputs i ON i.turn_id=t.id
             WHERE t.conversation_id=?1 AND t.role=?2 AND s.task_id=?3 AND s.round<?4
             AND t.status='done' AND i.generation=coalesce((SELECT generation FROM task_inputs WHERE task_id=?3),0)
             AND NOT EXISTS(SELECT 1 FROM turns n JOIN turn_scopes ns ON ns.turn_id=n.id
                 WHERE ns.task_id=?3 AND n.rowid>t.rowid
                 AND (n.role=t.role OR n.status IN ('failed','interrupted','cancelled')))
             AND NOT EXISTS(SELECT 1 FROM events e
                 WHERE e.conversation_id=?1 AND e.kind='task_recovery'
                 AND json_extract(e.payload,'$.task')=?3
                 AND e.seq>(SELECT max(o.seq) FROM events o
                     WHERE o.turn_id=t.id AND o.kind='turn_started'))
             AND NOT EXISTS(SELECT 1 FROM agent_results r JOIN turns n ON n.id=r.turn_id
                 WHERE n.role='reviewer:'||?3 AND n.rowid>=t.rowid
                 AND json_extract(r.result,'$.verdict.approved')=1)
             ORDER BY t.rowid DESC LIMIT 1",
                params![conversation, role, task, round],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    fn session_matches_context(
        &self,
        query: &SessionQuery<'_>,
        turn: &str,
        context: &store::RunContext,
    ) -> Result<bool> {
        let signature = self.execution_signature(query.conversation, turn)?;
        let profile = query.chain.map(|chain| &chain.primary);
        let expected = profile.map(execution_signature).transpose()?;
        Ok(signature.is_some()
            && signature == expected
            && context.provider == query.provider
            && profile.is_some_and(|profile| profile.profile == context.profile)
            && context.cwd == query.cwd
            && context.add_dirs == query.add_dirs)
    }

    /// The execution signature recorded by the latest turn that produced `session`.
    fn role_session_signature(
        &self,
        conversation: &str,
        role: &str,
        session: &str,
    ) -> Result<Option<String>> {
        Ok(self
            .store
            .db()
            .query_row(
                "SELECT json_extract(e.payload,'$.execution_signature') FROM events e
             JOIN turns t ON t.id=e.turn_id
             WHERE t.conversation_id=?1 AND t.role=?2 AND t.session_id=?3
               AND e.kind='turn_started'
             ORDER BY e.seq DESC LIMIT 1",
                params![conversation, role, session],
                |row| row.get(0),
            )
            .optional()?)
    }

    fn execution_signature(&self, conversation: &str, turn: &str) -> Result<Option<String>> {
        Ok(self.store.db().query_row(
            "SELECT json_extract(payload,'$.execution_signature') FROM events
             WHERE conversation_id=?1 AND turn_id=?2 AND kind='turn_started' ORDER BY seq DESC LIMIT 1",
            params![conversation, turn],
            |row| row.get(0),
        ).optional()?.flatten())
    }
}
