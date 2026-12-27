//! Durable, scoped question/answer exchange and submitted turn results.
use super::provider_blocks::refuse_switched_turn_tx;
use super::*;
use crate::lean::turn_result::TurnResult;

impl Store {
    pub(in crate::lean) fn ask_agent_question(
        &self,
        conversation: &str,
        turn: &str,
        key: &str,
        question: &str,
    ) -> Result<String> {
        crate::require(
            !key.trim().is_empty() && key.len() <= 128 && !question.trim().is_empty(),
            "request_key and question are required",
        )?;
        crate::require(question.len() <= 16384, "question exceeds 16 KiB")?;
        let mut db = self.db();
        let tx = db.transaction()?;
        let owns: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM turns WHERE id=?1 AND conversation_id=?2)",
            params![turn, conversation],
            |r| r.get(0),
        )?;
        crate::require(owns, "question turn belongs to another conversation")?;
        if let Some(id) = previous_question(&tx, turn, key, question)? {
            return Ok(id);
        }
        ensure_question_capacity(&tx, turn)?;
        let id = insert_agent_question(&tx, conversation, turn, key, question)?;
        tx.commit()?;
        Ok(id)
    }

    /// The first question asked in `turn` that still waits for an answer.
    pub(in crate::lean) fn open_question_of_turn(&self, turn: &str) -> Result<Option<String>> {
        Ok(self
            .db()
            .query_row(
                "SELECT id FROM agent_questions WHERE turn_id=?1 AND state IN ('pending','awaiting_user') ORDER BY rowid LIMIT 1",
                [turn],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub(in crate::lean) fn agent_question(
        &self,
        conversation: &str,
        request: &str,
        turn: Option<&str>,
    ) -> Result<Value> {
        let db = self.db();
        let (owner, state, answer): (String, String, Option<String>) = db.query_row(
            "SELECT turn_id,state,answer FROM agent_questions WHERE conversation_id=?1 AND id=?2",
            params![conversation, request],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).optional()?.ok_or_else(|| Error::Invalid("request: unknown question ID in this conversation; use the request ID the agent's question message names, not question text".into()))?;
        if let Some(current) = turn
            && current != owner
        {
            let same: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM turns old JOIN turn_scopes os ON os.turn_id=old.id JOIN turn_inputs oi ON oi.turn_id=old.id JOIN turns cur ON cur.id=?2 JOIN turn_scopes cs ON cs.turn_id=cur.id JOIN turn_inputs ci ON ci.turn_id=cur.id WHERE old.id=?1 AND old.role=cur.role AND os.task_id=cs.task_id AND oi.generation=ci.generation)",params![owner,current],|r|r.get(0))?;
            crate::require(
                same,
                "question belongs to another task, role or input version",
            )?;
        }
        let wait: Option<(String, String, bool)> = db
            .query_row(
                "SELECT disposition,target,released FROM agent_answer_waits WHERE request=?1",
                [request],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let (disposition, target, released) =
            wait.unwrap_or(("continue".into(), String::new(), true));
        let rejected = super::answer_waits::rejected_answer_receipt(&db, conversation, request)?
            .map(|(receipt, _)| receipt);
        Ok(
            serde_json::json!({"request":request,"state":state,"answer":answer,"disposition":disposition,"target":target,"released":released,"supersede_receipt":rejected}),
        )
    }

    pub(in crate::lean) fn agent_answer_recovery(
        &self,
        conversation: &str,
        request: &str,
    ) -> Result<Option<Value>> {
        Ok(
            super::answer_waits::rejected_answer_receipt(&self.db(), conversation, request)?.map(
                |(receipt, revision)| {
                    serde_json::json!({
                        "supersede_receipt":receipt,"rejected_revision":revision
                    })
                },
            ),
        )
    }

    #[cfg(test)]
    pub(in crate::lean) fn answer_agent_question(
        &self,
        conversation: &str,
        request: &str,
        answer: &str,
    ) -> Result<Value> {
        crate::require(!answer.trim().is_empty(), "answer is required")?;
        let mut db = self.db();
        let tx = db.transaction()?;
        answer_question_tx(&tx, conversation, request, answer)?;
        tx.commit()?;
        Ok(serde_json::json!({"request":request,"state":"answered"}))
    }

    pub(in crate::lean) fn save_turn_result(
        &self,
        turn: &str,
        result: &super::super::turn_result::TurnResult,
    ) -> Result<()> {
        self.save_turn_result_with_evidence(turn, result, &[])
    }

    pub(in crate::lean) fn save_turn_result_with_evidence(
        &self,
        turn: &str,
        result: &super::super::turn_result::TurnResult,
        evidence: &[EvidenceReference],
    ) -> Result<()> {
        let encoded = serde_json::to_string(result)?;
        let mut db = self.db();
        let tx = db.transaction()?;
        refuse_switched_turn_tx(&tx, turn)?;
        let previous = turn_result_tx(&tx, turn)?;
        if turn_interrupted(&tx, turn)? {
            crate::require(
                previous.as_ref() == Some(&encoded),
                "turn was interrupted; its result was not recorded",
            )?;
            return Ok(());
        }
        if let Some(previous) = previous {
            crate::require(previous == encoded, "turn already has a different result")?;
        } else {
            // Its history event and handoff must commit with the result.
            crate::require(
                !matches!(
                    result,
                    super::super::turn_result::TurnResult::Reframing { .. }
                ),
                "a reframing is saved only through record_interview_reframing",
            )?;
            tx.execute(
                "INSERT INTO agent_results(turn_id,result) VALUES(?1,?2)",
                params![turn, encoded],
            )?;
        }
        for reference in evidence {
            tx.execute(
                "INSERT OR IGNORE INTO result_evidence(turn_id,evidence_id) VALUES(?1,?2)",
                params![turn, reference.id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Latest completed task review on these inputs, even after a cancelled round.
    pub(in crate::lean) fn previous_task_review(
        &self,
        conversation: &str,
        task: &Task,
        turn: &str,
    ) -> Result<Option<(u32, crate::lean::tasks::Verdict)>> {
        Ok(self
            .previous_task_review_record(conversation, task, turn)?
            .map(|(_, round, verdict)| (round, verdict)))
    }

    pub(in crate::lean) fn previous_task_review_record(
        &self,
        conversation: &str,
        task: &Task,
        turn: &str,
    ) -> Result<Option<(String, u32, crate::lean::tasks::Verdict)>> {
        let previous: Option<(String, u32, String)> = self.db().query_row(
            "SELECT t.id,s.round,json_extract(r.result,'$.verdict') FROM agent_results r
             JOIN turns t ON t.id=r.turn_id
             JOIN turn_scopes s ON s.turn_id=t.id
             JOIN turn_inputs i ON i.turn_id=t.id
             WHERE t.conversation_id=?1 AND s.task_id=?2 AND i.generation=?3
               AND t.role=?4 AND t.id<>?5 AND t.status='done' AND json_extract(r.result,'$.type')='review'
             ORDER BY t.rowid DESC LIMIT 1",
            params![conversation,task.id,task.input_generation,format!("reviewer:{}",task.id),turn],
            |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
        ).optional()?;
        previous
            .map(|(id, round, verdict)| Ok((id, round, serde_json::from_str(&verdict)?)))
            .transpose()
    }

    pub(in crate::lean) fn turn_result(&self, turn: &str) -> Result<Option<TurnResult>> {
        turn_result_tx(&self.db(), turn)?
            .map(|encoded| serde_json::from_str(&encoded))
            .transpose()
            .map_err(Into::into)
    }

    /// The result the latest turn of `role` recorded through its tool.
    #[cfg(test)]
    pub(in crate::lean) fn latest_role_result(
        &self,
        conversation: &str,
        role: &str,
    ) -> Result<Option<super::super::turn_result::TurnResult>> {
        let encoded: Option<String> = self
            .db()
            .query_row(
                "SELECT r.result FROM agent_results r JOIN turns t ON t.id=r.turn_id WHERE t.conversation_id=?1 AND t.role=?2 ORDER BY t.started_ms DESC,t.rowid DESC LIMIT 1",
                params![conversation, role],
                |r| r.get(0),
            )
            .optional()?;
        Ok(encoded
            .map(|encoded| serde_json::from_str(&encoded))
            .transpose()?)
    }
}

pub(super) fn invalidate_open_questions_tx(db: &Connection, turn: &str) -> Result<usize> {
    Ok(db.execute(
        "UPDATE agent_questions SET state='invalidated'
         WHERE turn_id=?1 AND state IN ('pending','awaiting_user')",
        [turn],
    )?)
}

pub(super) fn turn_result_tx(db: &Connection, turn: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT result FROM agent_results WHERE turn_id=?1",
            [turn],
            |r| r.get(0),
        )
        .optional()?)
}

fn previous_question(
    tx: &rusqlite::Transaction<'_>,
    turn: &str,
    key: &str,
    question: &str,
) -> Result<Option<String>> {
    let previous: Option<(String, String)> = tx
        .query_row(
            "SELECT id,question FROM agent_questions WHERE turn_id=?1 AND request_key=?2",
            params![turn, key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    previous
        .map(|(id, text)| {
            crate::require(
                text == question,
                "request_key already used with another question",
            )?;
            Ok(id)
        })
        .transpose()
}

fn ensure_question_capacity(tx: &rusqlite::Transaction<'_>, turn: &str) -> Result<()> {
    let pending: i64 = tx.query_row(
        "SELECT count(*) FROM agent_questions q JOIN turns old ON old.id=q.turn_id JOIN turns cur ON cur.id=?1 WHERE old.role=cur.role AND old.conversation_id=cur.conversation_id AND q.state IN ('pending','awaiting_user')",
        [turn],
        |row| row.get(0),
    )?;
    crate::require(
        pending < 8,
        "resolve an outstanding question before asking more (limit 8)",
    )
}

fn insert_agent_question(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    turn: &str,
    key: &str,
    question: &str,
) -> Result<String> {
    let id = crate::id();
    let role: String = tx.query_row("SELECT role FROM turns WHERE id=?1", [turn], |row| {
        row.get(0)
    })?;
    tx.execute("INSERT INTO agent_questions(id,conversation_id,turn_id,request_key,question,state) VALUES(?1,?2,?3,?4,?5,'pending')", params![id,conversation,turn,key,question])?;
    let message = format!(
        "Agent question {id}, source {role}, turn {turn}: {question}\nAnswer with answer_agent, or hand it to the user with defer_to_user. An answer does not change the task contract or permissions."
    );
    tx.execute(
        "INSERT INTO messages(conversation_id,author,text,created_ms) VALUES(?1,'runtime',?2,?3)",
        params![conversation, message, now_ms()],
    )?;
    Ok(id)
}

pub(super) fn answer_question_tx(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    request: &str,
    answer: &str,
) -> Result<()> {
    let (state, previous) = question_answer(tx, conversation, request)?;
    crate::require(
        state != "invalidated",
        "question was invalidated; await a fresh task turn",
    )?;
    if state == "answered"
        && let Some(previous) = previous
    {
        crate::require(
            previous == answer,
            "question already has a different answer",
        )?;
        Ok(())
    } else {
        settle_agent_question(tx, conversation, request, answer)
    }
}

fn question_answer(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    request: &str,
) -> Result<(String, Option<String>)> {
    tx.query_row(
        "SELECT state,answer FROM agent_questions WHERE conversation_id=?1 AND id=?2",
        params![conversation, request],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()?.ok_or_else(|| Error::Invalid("request: unknown question ID in this conversation; use the request ID the agent's question message names".into()))
}

pub(super) fn settle_agent_question(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    request: &str,
    answer: &str,
) -> Result<()> {
    tx.execute("UPDATE tasks SET status='queued',feedback=json_set(coalesce(feedback,'{}'),'$.current_reason',NULL) WHERE id IN (SELECT task_id FROM turn_scopes WHERE turn_id=(SELECT turn_id FROM agent_questions WHERE id=?1)) AND status='waiting' AND json_extract(feedback,'$.waiting_request')=?1 AND NOT EXISTS(SELECT 1 FROM agent_answer_waits WHERE request=?1 AND released=0) AND NOT EXISTS(SELECT 1 FROM parked_turns p WHERE p.task_id=tasks.id AND p.stage<>'settled')", [request])?;
    tx.execute(
        "UPDATE agent_questions SET state='answered',answer=?3 WHERE conversation_id=?1 AND id=?2",
        params![conversation, request, answer],
    )?;
    tx.execute("INSERT INTO events(conversation_id,kind,payload,created_ms) VALUES(?1,'agent_question_answered',?2,?3)", params![conversation,serde_json::json!({"request":request}).to_string(),now_ms()])?;
    Ok(())
}

impl Store {
    pub(in crate::lean) fn pending_plan_questions(
        &self,
        conversation: &str,
        plan: &str,
    ) -> Result<Vec<Value>> {
        let db = self.db();
        let mut query = db.prepare(
            "SELECT q.id,q.state,q.question,t.id,json_extract(t.spec,'$.id')
             FROM agent_questions q JOIN turn_scopes s ON s.turn_id=q.turn_id
             JOIN tasks t ON t.id=s.task_id
             WHERE q.conversation_id=?1 AND t.plan_id=?2
               AND q.state IN ('pending','awaiting_user')
               AND t.status NOT IN ('approved','cancelled','superseded')
             ORDER BY q.rowid",
        )?;
        Ok(query
            .query_map(params![conversation, plan], |row| {
                Ok(serde_json::json!({
                    "request":row.get::<_,String>(0)?,
                    "state":row.get::<_,String>(1)?,
                    "question":row.get::<_,String>(2)?,
                    "runtime_id":row.get::<_,String>(3)?,
                    "task":row.get::<_,Option<String>>(4)?
                }))
            })?
            .collect::<std::result::Result<_, _>>()?)
    }

    /// Exact turn history, including settled questions from older input generations.
    pub(in crate::lean) fn turn_question_history(
        &self,
        conversation: &str,
        turn: &str,
    ) -> Result<Vec<Value>> {
        let db = self.db();
        let mut query = db.prepare("SELECT q.id,q.state,q.question,q.answer,
            COALESCE((SELECT m.created_ms FROM messages m WHERE m.conversation_id=q.conversation_id AND m.author='runtime' AND instr(m.text,'Agent question '||q.id||',')=1 ORDER BY m.rowid LIMIT 1),t.started_ms),
            (SELECT e.created_ms FROM events e WHERE e.conversation_id=q.conversation_id AND e.kind='agent_question_answered' AND json_extract(e.payload,'$.request')=q.id ORDER BY e.seq DESC LIMIT 1)
            FROM agent_questions q JOIN turns t ON t.id=q.turn_id WHERE q.conversation_id=?1 AND q.turn_id=?2 ORDER BY q.rowid")?;
        Ok(query
            .query_map(params![conversation, turn], |r| {
                Ok(serde_json::json!({
                    "request":r.get::<_,String>(0)?, "state":r.get::<_,String>(1)?,
                    "question":r.get::<_,String>(2)?, "answer":r.get::<_,Option<String>>(3)?,
                    "asked_ms":r.get::<_,i64>(4)?, "answered_ms":r.get::<_,Option<i64>>(5)?
                }))
            })?
            .collect::<std::result::Result<_, _>>()?)
    }

    pub(in crate::lean) fn local_questions(&self, turn: &str) -> Result<Vec<Value>> {
        let db = self.db();
        let mut query = db.prepare("SELECT q.id,q.state,q.question,q.answer FROM agent_questions q JOIN turns old ON old.id=q.turn_id JOIN turn_scopes os ON os.turn_id=old.id JOIN turn_inputs oi ON oi.turn_id=old.id JOIN turns cur ON cur.id=?1 JOIN turn_scopes cs ON cs.turn_id=cur.id JOIN turn_inputs ci ON ci.turn_id=cur.id WHERE old.role=cur.role AND os.task_id=cs.task_id AND oi.generation=ci.generation ORDER BY (q.state IN ('pending','awaiting_user')) DESC,q.rowid DESC LIMIT 32")?;
        Ok(query.query_map([turn],|r|Ok(serde_json::json!({"request":r.get::<_,String>(0)?,"state":r.get::<_,String>(1)?,"question":r.get::<_,String>(2)?,"answer":r.get::<_,Option<String>>(3)?})))?.collect::<std::result::Result<_,_>>()?)
    }
}

impl Store {
    /// Questions of `turn` still open when it ends without waiting for them:
    /// the turn that would take the answer is gone, so neither the
    /// orchestrator nor the user is asked any longer.
    pub(in crate::lean) fn invalidate_open_questions(&self, turn: &str) -> Result<usize> {
        invalidate_open_questions_tx(&self.db(), turn)
    }

    pub(in crate::lean) fn defer_question_to_user(
        &self,
        conversation: &str,
        request: &str,
        explanation: &str,
    ) -> Result<Value> {
        crate::require(!explanation.trim().is_empty(), "explanation is required")?;
        let mut db = self.db();
        let tx = db.transaction()?;
        let previous: Option<String> = tx
            .query_row(
                "SELECT state FROM agent_questions WHERE conversation_id=?1 AND id=?2",
                params![conversation, request],
                |row| row.get(0),
            )
            .optional()?;
        let changed = tx.execute("UPDATE agent_questions SET state='awaiting_user',answer=?3 WHERE conversation_id=?1 AND id=?2 AND state IN ('pending','awaiting_user')",params![conversation,request,explanation])?;
        crate::require(
            changed == 1,
            "question is not awaiting a decision; answered or invalidated worker questions cannot be reopened. Ask the user with ask_user instead",
        )?;
        // The event marks when the question first became the user's.
        if previous.as_deref() == Some("pending") {
            tx.execute("INSERT INTO events(conversation_id,kind,payload,created_ms) VALUES(?1,'agent_question_deferred',?2,?3)", params![conversation,serde_json::json!({"request":request}).to_string(),now_ms()])?;
        }
        tx.commit()?;
        Ok(serde_json::json!({"request":request,"state":"awaiting_user","answer":explanation}))
    }

    pub(in crate::lean) fn park_task_for_question(
        &self,
        task: &Task,
        request: &str,
    ) -> Result<String> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let question: String = tx.query_row("SELECT q.state FROM agent_questions q JOIN turn_scopes s ON s.turn_id=q.turn_id WHERE q.id=?1 AND s.task_id=?2",params![request,task.id],|r|r.get(0)).optional()?.ok_or_else(|| Error::Invalid("request: no question belongs to this task; use the request ID the agent's question message names".into()))?;
        crate::require(
            matches!(question.as_str(), "pending" | "awaiting_user" | "answered"),
            "question was invalidated",
        )?;
        let blocked: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM agent_answer_waits WHERE request=?1 AND released=0)",
            [request],
            |r| r.get(0),
        )?;
        let state = if question == "answered" && !blocked {
            "queued"
        } else {
            "waiting"
        };
        let changed = tx.execute("UPDATE tasks SET status=?2,feedback=json_set(coalesce(feedback,'{}'),'$.waiting_request',?4) WHERE id=?1 AND coalesce((SELECT generation FROM task_inputs WHERE task_id=?1),0)=?3",params![task.id,state,task.input_generation,request])?;
        crate::require(changed == 1, "task inputs changed while saving checkpoint")?;
        if state == "queued" {
            tx.execute(
                "UPDATE agent_answer_waits SET released=2 WHERE request=?1 AND released=1",
                [request],
            )?;
        }
        tx.commit()?;
        Ok(state.into())
    }
}
