use crate::lean::*;

/// What an agent that writes plans answered: its words and the plan it
/// submitted, if any.
pub(in crate::lean) struct PlanAnswer<'a> {
    pub(in crate::lean) keep: &'a [String],
    pub(in crate::lean) conversation: &'a str,
    pub(in crate::lean) project: &'a Path,
    pub(in crate::lean) config: &'a Config,
    pub(in crate::lean) text: &'a str,
    pub(in crate::lean) scope: Option<String>,
    pub(in crate::lean) plan: Result<Vec<TaskContract>>,
    pub(in crate::lean) addressed: Option<&'a [u64]>,
}

impl Core {
    /// A submitted plan is proposed; words alone only mark the comments they
    /// answered.
    pub(in crate::lean) fn handle_plan_answer(
        self: &Arc<Self>,
        answer: PlanAnswer<'_>,
        cancel: &AtomicBool,
    ) -> Result<()> {
        match answer.plan {
            Ok(specs) => self.propose(
                answer.conversation,
                answer.project,
                answer.text,
                PlanProposal {
                    keep: answer.keep,
                    scope: answer.scope.as_deref(),
                    config: answer.config,
                    specs: &specs,
                },
                answer.addressed,
                cancel,
            ),
            Err(error) => self.record_invalid_plan(answer.conversation, &error),
        }
    }

    /// `submit_plan` refuses a malformed plan within the turn, so this is only
    /// reached when no plan was submitted or a stored one no longer passes.
    fn record_invalid_plan(&self, conversation: &str, error: &Error) -> Result<()> {
        self.store.append_event(
            conversation,
            None,
            None,
            "plan_invalid",
            &json!({"error":error.to_string(),"retrying":false,"retry":"Send a message to retry; your requirements are preserved."}),
        )?;
        Ok(())
    }

    pub(in crate::lean) fn emit_comment_reply(
        &self,
        conversation: &str,
        comments: &[Comment],
        result: &turn_result::TurnResult,
    ) -> Result<()> {
        let turn_result::TurnResult::Report { .. } = result else {
            return Ok(());
        };
        if comments.is_empty() {
            return Ok(());
        }
        let Some(turn) = self.store.last_orchestration_turn(conversation)? else {
            return Ok(());
        };
        let text = result.text();
        let mentioned: Vec<u64> = text
            .split('#')
            .skip(1)
            .filter_map(|part| {
                let end = part
                    .find(|ch: char| !ch.is_ascii_digit())
                    .unwrap_or(part.len());
                part[..end].parse().ok()
            })
            .collect();
        let ids = result.addressed().unwrap_or(&mentioned);
        let mut replied: Vec<_> = comments
            .iter()
            .filter(|comment| ids.contains(&comment.id))
            .map(|comment| comment.id)
            .collect();
        if replied.is_empty() {
            return Ok(());
        }
        let db = self.store.db();
        let mut query = db.prepare(
            "SELECT value FROM events e, json_each(e.payload,'$.comments')
             WHERE e.conversation_id=?1 AND e.turn_id=?2 AND e.kind IN ('comment_forwarded','comment_replied')",
        )?;
        let answered = query
            .query_map(rusqlite::params![conversation, turn.id], |row| {
                row.get::<_, i64>(0)
            })?
            .collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
        drop(query);
        drop(db);
        replied.retain(|id| !answered.contains(&(*id as i64)));
        if !replied.is_empty() {
            self.store.append_event(
                conversation,
                Some(&turn.id),
                None,
                "comment_replied",
                &json!({"comments":replied}),
            )?;
        }
        Ok(())
    }
}
