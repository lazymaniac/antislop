use super::*;
use rusqlite::Transaction;

#[path = "session.rs"]
mod session;

impl Store {
    /// Preserve the original transcript while excluding a verified preflight
    /// fallback from future interpretation as a user instruction.
    pub(in crate::lean) fn classify_preflight_failure(
        &self,
        conversation: &str,
        message: u64,
        reason: &str,
    ) -> Result<Value> {
        crate::require(
            message <= i64::MAX as u64,
            "message sequence is out of range",
        )?;
        crate::require(
            !reason.trim().is_empty() && reason.len() <= 8192,
            "classification requires a bounded failure reason",
        )?;
        let mut db = self.db();
        let tx = db.transaction()?;
        let (author, text): (String, String) = tx.query_row(
            "SELECT author,text FROM messages WHERE seq=?1 AND conversation_id=?2",
            params![message as i64, conversation],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let text = self.content.decode(&text)?;
        crate::require(
            author == "user" && text.starts_with("__runtime_preflight "),
            "message is not an internal preflight command accidentally submitted to chat",
        )?;
        let changed=tx.execute("INSERT INTO message_classifications(message,kind,reason) VALUES(?1,'runtime_failure_artifact',?2) ON CONFLICT(message) DO NOTHING",params![message as i64,reason])?;
        let result = serde_json::json!({"message":message,"kind":"runtime_failure_artifact","reason":reason});
        if changed == 1 {
            tx.execute("INSERT INTO events(conversation_id,kind,payload,created_ms) VALUES(?1,'message_classified',?2,?3)",params![conversation,result.to_string(),now_ms()])?;
        }
        tx.commit()?;
        Ok(result)
    }

    pub fn messages_after(&self, conversation: &str, after: u64) -> Result<Vec<Message>> {
        self.read_messages_after(conversation, after, false)
    }

    pub(in crate::lean) fn orchestration_messages_after(
        &self,
        conversation: &str,
        after: u64,
    ) -> Result<Vec<Message>> {
        self.read_messages_after(conversation, after, true)
    }

    fn read_messages_after(
        &self,
        conversation: &str,
        after: u64,
        orchestration: bool,
    ) -> Result<Vec<Message>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT seq,author,text FROM messages WHERE conversation_id=?1 AND seq>?2
               AND seq NOT IN (SELECT message FROM message_classifications)
               AND (NOT ?3 OR seq NOT IN (
                 SELECT message FROM comments
                 WHERE conversation_id=?1 AND message>?2 AND target LIKE 'diff:%'))
             ORDER BY seq",
        )?;
        let rows =
            statement.query_map(params![conversation, after as i64, orchestration], |row| {
                Ok(Message {
                    seq: row.get::<_, i64>(0)? as u64,
                    author: row.get(1)?,
                    text: self.content.sql_text(row, 2)?,
                })
            })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// One author's messages after `after`.
    pub fn messages_by(
        &self,
        conversation: &str,
        author: &str,
        after: u64,
    ) -> Result<Vec<Message>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT seq,author,text FROM messages
             WHERE conversation_id=?1 AND author=?2 AND seq>?3 AND seq NOT IN (SELECT message FROM message_classifications) ORDER BY seq",
        )?;
        let rows = statement.query_map(params![conversation, author, after as i64], |row| {
            Ok(Message {
                seq: row.get::<_, i64>(0)? as u64,
                author: row.get(1)?,
                text: self.content.sql_text(row, 2)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// How many messages `author` wrote since the user's last message.
    pub fn count_since_user(&self, conversation: &str, author: &str) -> Result<usize> {
        let count: i64 = self.db().query_row(
            "SELECT COUNT(*) FROM messages WHERE conversation_id=?1 AND author=?2
               AND seq > COALESCE((SELECT MAX(seq) FROM messages
                                   WHERE conversation_id=?1 AND author='user'), 0)",
            params![conversation, author],
            |row| row.get(0),
        )?;
        Ok(count as usize)
    }

    pub fn start_turn(
        &self,
        conversation: &str,
        role: &str,
        provider: &str,
        upto_message: u64,
        plan_id: Option<&str>,
    ) -> Result<Turn> {
        self.start_turn_with_assignment(
            conversation,
            role,
            provider,
            upto_message,
            plan_id,
            None,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_turn_with_assignment(
        &self,
        conversation: &str,
        role: &str,
        provider: &str,
        upto_message: u64,
        plan_id: Option<&str>,
        assignment: Option<WorkflowAssignment>,
        recovery_origin: Option<&str>,
    ) -> Result<Turn> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let resolved_plan = Self::resolve_turn_plan(&tx, role, plan_id)?;
        let turn = Self::insert_turn(
            &tx,
            conversation,
            role,
            provider,
            upto_message,
            resolved_plan,
            assignment.as_ref(),
            recovery_origin,
        )?;
        tx.commit()?;
        Ok(turn)
    }

    /// The position of the newest turn of `conversation`; later turns follow it.
    pub(in crate::lean) fn newest_turn_position(&self, conversation: &str) -> Result<i64> {
        Ok(self.db().query_row(
            "SELECT coalesce(max(rowid),0) FROM turns WHERE conversation_id=?1",
            [conversation],
            |row| row.get(0),
        )?)
    }

    pub(in crate::lean) fn turn_started_after(&self, turn: &str, position: i64) -> Result<bool> {
        Ok(self.db().query_row(
            "SELECT rowid>?2 FROM turns WHERE id=?1",
            params![turn, position],
            |row| row.get(0),
        )?)
    }

    pub(super) fn resolve_turn_plan(
        tx: &Transaction<'_>,
        role: &str,
        plan_id: Option<&str>,
    ) -> Result<Option<String>> {
        let resolved = match plan_id {
            Some(pid) => Some(pid.to_string()),
            None => {
                if let Some(task_uuid) = crate::lean::task_role(role).map(|(id, _)| id) {
                    tx.query_row(
                        "SELECT plan_id FROM tasks WHERE id=?1",
                        [task_uuid],
                        |row| row.get::<_, Option<String>>(0),
                    )
                    .optional()?
                    .flatten()
                } else {
                    None
                }
            }
        };
        Ok(resolved)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn insert_turn(
        tx: &Transaction<'_>,
        conversation: &str,
        role: &str,
        provider: &str,
        upto_message: u64,
        resolved_plan: Option<String>,
        assignment: Option<&WorkflowAssignment>,
        recovery_origin: Option<&str>,
    ) -> Result<Turn> {
        let turn = new_turn(role, upto_message, resolved_plan, recovery_origin);
        persist_turn(tx, conversation, provider, &turn)?;
        persist_turn_scope(tx, conversation, &turn)?;
        if let Some(assignment) = assignment {
            Self::record_assignment(tx, &turn, assignment)?;
        }
        if let Some(origin) = recovery_origin {
            Self::claim_interruption(tx, origin, &turn)?;
        }
        Ok(turn)
    }

    fn record_assignment(
        tx: &Transaction<'_>,
        turn: &Turn,
        assignment: &WorkflowAssignment,
    ) -> Result<()> {
        Self::clear_workflow_cancellation_tx(tx, &assignment.owner_kind, &assignment.owner_id)?;
        if assignment.owner_kind == "audit" {
            Self::settle_unstarted_audit_claim_tx(tx, &assignment.owner_id)?;
        }
        tx.execute(
            "INSERT INTO turn_assignments(turn_id,owner_kind,owner_id,payload,request_key,binding,event_floor) VALUES(?1,?2,?3,?4,?5,?6,(SELECT coalesce(max(seq),0) FROM events))",
            params![turn.id, assignment.owner_kind, assignment.owner_id, assignment.payload, assignment.request_key, assignment.binding],
        )?;
        Ok(())
    }

    fn claim_interruption(tx: &Transaction<'_>, origin: &str, turn: &Turn) -> Result<()> {
        let claimed = tx.execute(
            "UPDATE interruption_claims SET disposition='successor',successor_turn_id=?2
             WHERE origin_turn_id=?1 AND disposition='pending' AND successor_turn_id IS NULL",
            params![origin, turn.id],
        )?;
        crate::require(
            claimed > 0,
            &format!("the interruption claim of turn {origin} is not pending"),
        )
    }

    pub fn set_session(&self, turn: &str, session: &str) -> Result<()> {
        crate::require(!session.is_empty(), "provider session id is empty")?;
        let mut db = self.db();
        let tx = db.transaction()?;
        Self::validate_session_identity(&tx, turn, session)?;
        Self::update_session_identity(&tx, turn, session)?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_turn_pid(&self, turn: &str, pid: u32) -> Result<()> {
        self.db()
            .execute("UPDATE turns SET pid=?2 WHERE id=?1", params![turn, pid])?;
        Ok(())
    }

    /// The CLIs of turns still marked running: (process group, turn start,
    /// provider). Read before those turns become interrupted.
    pub fn running_processes(&self) -> Result<Vec<(u32, i64, String)>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT pid, started_ms, provider FROM turns
             WHERE status IN ('running','parked') AND pid IS NOT NULL",
        )?;
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn recorded_processes(&self) -> Result<Vec<(u32, i64, String)>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT pid,started_ms,provider FROM native_processes
             UNION
             SELECT pid,started_ms,provider FROM turns
             WHERE status IN ('running','parked') AND pid IS NOT NULL",
        )?;
        Ok(statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<std::result::Result<_, _>>()?)
    }

    pub fn finish_turn(&self, turn: &str, status: TurnStatus, error: Option<&str>) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        if parked_turns::settled_or_unowned(&tx, turn)? {
            return Ok(());
        }
        Self::finish_turn_tx(&tx, turn, status, error, now_ms())?;
        tx.commit()?;
        Ok(())
    }

    /// Leaves a turn alone that ended already or that a stop interrupted.
    pub(super) fn finish_turn_tx(
        db: &Connection,
        turn: &str,
        status: TurnStatus,
        error: Option<&str>,
        finished_ms: i64,
    ) -> Result<()> {
        db.execute(
            "UPDATE turns SET status=?2,error=?3,finished_ms=?4
             WHERE id=?1 AND status='running' AND NOT EXISTS(
               SELECT 1 FROM interruption_claims WHERE origin_turn_id=?1)",
            params![turn, status.as_str(), error, finished_ms],
        )?;
        Ok(())
    }

    /// The latest turn of `role`, which carries the session to resume and the
    /// last message it answered.
    pub fn last_turn(&self, conversation: &str, role: &str) -> Result<Option<Turn>> {
        self.last_turn_for_roles(conversation, [role; 3])
    }

    pub fn last_orchestration_turn(&self, conversation: &str) -> Result<Option<Turn>> {
        self.last_turn_for_roles(conversation, crate::lean::ORCHESTRATION_ROLES)
    }
}

fn new_turn(
    role: &str,
    upto_message: u64,
    plan_id: Option<String>,
    recovery_origin: Option<&str>,
) -> Turn {
    Turn {
        id: crate::id(),
        role: role.into(),
        status: TurnStatus::Running,
        session_id: None,
        error: None,
        upto_message,
        plan_id,
        recovery_origin: recovery_origin.map(str::to_owned),
    }
}

fn persist_turn(
    tx: &Transaction<'_>,
    conversation: &str,
    provider: &str,
    turn: &Turn,
) -> Result<()> {
    tx.execute(
        "INSERT INTO turns(id,conversation_id,plan_id,role,provider,status,upto_message,started_ms,recovery_origin)
         VALUES(?1,?2,?3,?4,?5,'running',?6,?7,?8)",
        params![
            turn.id,
            conversation,
            turn.plan_id,
            turn.role,
            provider,
            turn.upto_message as i64,
            now_ms(),
            turn.recovery_origin
        ],
    )?;
    Ok(())
}

fn persist_turn_scope(tx: &Transaction<'_>, conversation: &str, turn: &Turn) -> Result<()> {
    let scope = crate::lean::task_role(&turn.role).map(|(task, _)| task);
    tx.execute("INSERT INTO turn_inputs(turn_id,generation) SELECT ?1,coalesce(i.generation,0) FROM tasks t LEFT JOIN task_inputs i ON i.task_id=t.id WHERE t.id=?2 AND t.conversation_id=?3",params![turn.id,scope,conversation])?;
    tx.execute(
        "INSERT INTO turn_scopes(turn_id,task_id,round)
         SELECT ?1,id,round FROM tasks WHERE id=?2 AND conversation_id=?3 AND plan_id=?4",
        params![turn.id, scope, conversation, turn.plan_id],
    )?;
    Ok(())
}
