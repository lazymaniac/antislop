use super::*;

impl Store {
    /// Resolve only plan feedback included in the successful revision.
    pub fn resolve_plan_comments(&self, conversation: &str, upto: u64) -> Result<()> {
        self.resolve_listed_plan_comments(conversation, upto, None)
    }

    /// Like [`Self::resolve_plan_comments`], but only the comments in `only`
    /// when given: the ones the comment agent said its plan took care of.
    pub fn resolve_listed_plan_comments(
        &self,
        conversation: &str,
        upto: u64,
        only: Option<&[u64]>,
    ) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let comments = self.comment_rows(
            &tx,
            "conversation_id=?1 AND status='open' AND message<=?2 AND (target='plan' OR target LIKE 'plan:%')",
            params![conversation, upto as i64],
        )?;
        resolve_comments(&tx, conversation, comments, only)?;
        tx.commit()?;
        Ok(())
    }

    /// A selective comment claim survives deferred options/requirements planning,
    /// but never a published plan or a subsequent user message.
    pub fn pending_plan_comment_ids(&self, conversation: &str) -> Result<Option<Vec<u64>>> {
        let encoded: Option<String> = self.db().query_row(
            "SELECT json_extract(e.payload,'$.ids') FROM events e
             WHERE e.conversation_id=?1 AND e.kind='plan_comments_addressed'
             AND NOT EXISTS(SELECT 1 FROM events p WHERE p.conversation_id=?1 AND p.kind='plan_proposed' AND p.seq>e.seq)
             AND NOT EXISTS(SELECT 1 FROM messages m WHERE m.conversation_id=?1 AND m.author='user' AND m.seq>json_extract(e.payload,'$.upto_message'))
             ORDER BY e.seq DESC LIMIT 1",
            params![conversation], |row| row.get(0),
        ).optional()?;
        encoded
            .map(|text| serde_json::from_str(&text).map_err(Error::from))
            .transpose()
    }

    pub(in crate::lean) fn comments_for_turn(
        &self,
        conversation: &str,
        asked: &[Message],
    ) -> Result<Vec<Comment>> {
        let messages: Vec<_> = asked
            .iter()
            .filter(|message| message.author == "user")
            .map(|message| message.seq)
            .collect();
        let replan_messages: Vec<_> = asked
            .iter()
            .filter(|message| message.author == crate::lean::REPLAN)
            .map(|message| message.seq)
            .collect();
        if messages.is_empty() && replan_messages.is_empty() {
            return Ok(Vec::new());
        }
        self.comment_rows(
            &self.db(),
            "conversation_id=?1 AND status='open' AND (
                message IN (SELECT value FROM json_each(?2)) OR EXISTS (
                  SELECT 1 FROM events e, json_each(e.payload,'$.claims') c
                   WHERE e.conversation_id=?1 AND e.kind='comment_forwarded'
                     AND json_extract(e.payload,'$.message') IN (SELECT value FROM json_each(?3))
                     AND json_extract(c.value,'$[0]')=comments.id
                     AND json_extract(c.value,'$[1]')=comments.message
                )
             ) AND target NOT LIKE 'diff:%'",
            params![
                conversation,
                serde_json::to_string(&messages)?,
                serde_json::to_string(&replan_messages)?
            ],
        )
    }

    /// The plan document as published when this comment was first saved.
    pub(in crate::lean) fn commented_plan_document(
        &self,
        conversation: &str,
        plan: &str,
        comment: u64,
    ) -> Result<Option<(i64, String)>> {
        Ok(self
            .db()
            .query_row(
                "SELECT seq,json_extract(payload,'$.document') FROM events
             WHERE conversation_id=?1 AND plan_id=?2
               AND kind IN ('plan_proposed','scope_revision_resolved')
               AND json_extract(payload,'$.document') IS NOT NULL AND seq<(
                 SELECT min(seq) FROM events WHERE conversation_id=?1 AND kind='comment'
                   AND json_extract(payload,'$.id')=?3)
             ORDER BY seq DESC LIMIT 1",
                params![conversation, plan, comment as i64],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?)
    }

    pub(in crate::lean) fn comment_claims(
        &self,
        conversation: &str,
        turn: &str,
        ids: &[u64],
        planning: bool,
    ) -> Result<Vec<(u64, u64)>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let db = self.db();
        let mut query = db.prepare(
            "SELECT c.id,c.message FROM comments c JOIN turns t ON t.id=?2 AND t.conversation_id=c.conversation_id
             WHERE c.conversation_id=?1 AND c.status='open' AND c.message>0 AND c.message<=t.upto_message
               AND c.id IN (SELECT value FROM json_each(?3))
               AND c.target NOT LIKE 'diff:%'
               AND (CASE WHEN ?4 THEN c.target='plan' OR c.target LIKE 'plan:%' OR EXISTS (
                 SELECT 1 FROM events e, json_each(e.payload,'$.claims') a
                 WHERE e.conversation_id=?1 AND e.kind='comment_forwarded'
                   AND json_extract(e.payload,'$.message')<=t.upto_message
                   AND json_extract(a.value,'$[0]')=c.id AND json_extract(a.value,'$[1]')=c.message
               ) ELSE c.target!='plan' AND c.target NOT LIKE 'plan:%' AND EXISTS (
                 SELECT 1 FROM events e, json_each(e.payload,'$.comments') a
                 WHERE e.conversation_id=?1 AND e.turn_id=t.id AND e.kind='turn_started'
                   AND a.value=c.id
               ) END)
             ORDER BY c.id",
        )?;
        let claims = query
            .query_map(
                params![conversation, turn, serde_json::to_string(ids)?, planning],
                |row| Ok((row.get::<_, i64>(0)? as u64, row.get::<_, i64>(1)? as u64)),
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        crate::require(
            claims.len() == ids.len(),
            "use distinct IDs of open comments assigned to this role",
        )?;
        Ok(claims)
    }

    pub(in crate::lean) fn record_replan(
        &self,
        conversation: &str,
        reason: &str,
        basis: &str,
        turn: Option<&str>,
        references: ReplanReferences<'_>,
        answered: u64,
    ) -> Result<bool> {
        let _content_write = self.content_write.lock().expect("content write mutex");
        let text = self.content.encode(reason)?;
        let mut db = self.db();
        let tx = db.transaction()?;
        let claims = references.comments;
        if references.audit.is_some() && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id=?1 AND kind='audit_findings_forwarded'
                 AND json_extract(payload,'$.basis')=?2)",
            params![conversation, basis], |row| row.get::<_,bool>(0),
        )? {
            return Ok(true);
        }
        if !claims.is_empty() && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id=?1 AND kind='comment_forwarded'
                  AND json_extract(payload,'$.basis')=?2 AND json_extract(payload,'$.message')>?3)",
            params![conversation, basis, answered as i64],
            |row| row.get::<_, bool>(0),
        )? {
            return Ok(true);
        }
        let fresh = tx.execute(
            "INSERT OR IGNORE INTO replan_blockers(conversation_id,basis,resume_condition) VALUES(?1,?2,?3)",
            params![conversation,basis,crate::lean::REPLAN_RESUME_CONDITION],
        )?;
        if fresh == 0 {
            return Ok(false);
        }
        let message = super::setup_and_conversations::insert_message(
            &tx,
            conversation,
            crate::lean::REPLAN,
            &text,
        )?;
        if !claims.is_empty() {
            let ids: Vec<_> = claims.iter().map(|(id, _)| id).collect();
            tx.execute(
                "INSERT INTO events(conversation_id,turn_id,kind,payload,created_ms) VALUES(?1,?2,'comment_forwarded',?3,?4)",
                params![conversation,turn,serde_json::json!({"message":message,"basis":basis,"claims":claims,"comments":ids}).to_string(),now_ms()],
            )?;
        }
        if let Some((audit_ref, finding_ids)) = references.audit {
            tx.execute(
                "INSERT INTO events(conversation_id,turn_id,kind,payload,created_ms) VALUES(?1,?2,'audit_findings_forwarded',?3,?4)",
                params![conversation,turn,serde_json::json!({"message":message,"basis":basis,"audit_ref":audit_ref,"finding_ids":finding_ids}).to_string(),now_ms()],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }

    pub(in crate::lean) fn plan_published(&self, plan: &str) -> Result<bool> {
        Ok(self.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE plan_id=?1 AND kind='plan_proposed')",
            [plan],
            |row| row.get(0),
        )?)
    }

    pub(in crate::lean) fn publish_reviewed_plan(
        &self,
        conversation: &str,
        plan: &str,
        payload: &Value,
        upto: u64,
        ids: &[u64],
    ) -> Result<()> {
        let _content_write = self.content_write.lock().expect("content write mutex");
        let payload = self.encode_event_payload("plan_proposed", payload)?;
        let mut db = self.db();
        let tx = db.transaction()?;
        if !ids.is_empty() {
            let comments = self.comment_rows(
                &tx,
                "conversation_id=?1 AND status='open' AND message>0 AND message<=?2
                 AND id IN (SELECT value FROM json_each(?3)) AND target NOT LIKE 'diff:%'",
                params![conversation, upto as i64, serde_json::to_string(ids)?],
            )?;
            resolve_comments(&tx, conversation, comments, None)?;
        }
        tx.execute(
            "INSERT INTO events(conversation_id,plan_id,kind,payload,created_ms) VALUES(?1,?2,'plan_proposed',?3,?4)",
            params![conversation,plan,payload.to_string(),now_ms()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(in crate::lean) fn resolve_revision_comments(
        &self,
        tx: &rusqlite::Transaction<'_>,
        conversation: &str,
        request: &str,
    ) -> Result<()> {
        let comments = self.comment_rows(
            tx,
            "conversation_id=?1 AND status='open' AND EXISTS (
               SELECT 1 FROM events e, json_each(e.payload,'$.claims') a
                WHERE e.conversation_id=?1 AND e.kind='revision_comments_addressed'
                  AND json_extract(e.payload,'$.request')=?2
                  AND json_extract(a.value,'$[0]')=comments.id
                  AND json_extract(a.value,'$[1]')=comments.message
             )",
            params![conversation, request],
        )?;
        resolve_comments(tx, conversation, comments, None)
    }

    /// The rendered plan document is runtime context, never repository contents.
    pub fn plan_document(&self, conversation: &str, plan: &str) -> Result<Option<String>> {
        let document = self.db().query_row(
            "SELECT json_extract(payload,'$.document') FROM events WHERE conversation_id=?1 AND plan_id=?2 AND kind='plan_proposed' ORDER BY seq DESC LIMIT 1",
            params![conversation, plan], |row| row.get::<_, Option<String>>(0),
        ).optional()?.flatten();
        if document.is_some() {
            return Ok(document);
        }
        // A rejected candidate has task rows but no published document yet.
        // Both orchestration sessions need its specs when revising it.
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT spec FROM tasks WHERE conversation_id=?1 AND plan_id=?2 ORDER BY position",
        )?;
        let specs = statement
            .query_map(params![conversation, plan], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if specs.is_empty() {
            Ok(None)
        } else {
            Ok(Some(format!("[{}]", specs.join(","))))
        }
    }

    /// Pauses or continues the conversation's plan work, with its event.
    pub fn set_paused(&self, conversation: &str, paused: bool) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let changed = if paused {
            tx.execute(
                "INSERT OR IGNORE INTO pauses(conversation_id) VALUES(?1)",
                [conversation],
            )?
        } else {
            tx.execute(
                "DELETE FROM pauses WHERE conversation_id=?1",
                [conversation],
            )?
        };
        if changed > 0 {
            tx.execute(
                "INSERT INTO events(conversation_id,turn_id,plan_id,kind,payload,created_ms) VALUES(?1,NULL,NULL,'paused',?2,CAST(unixepoch('subsec')*1000 AS INTEGER))",
                params![conversation, serde_json::json!({"paused": paused}).to_string()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn paused(&self, conversation: &str) -> Result<bool> {
        Ok(self
            .db()
            .query_row(
                "SELECT 1 FROM pauses WHERE conversation_id=?1",
                [conversation],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    /// The conversation's comments with that status, oldest first.
    pub fn comments(&self, conversation: &str, status: &str) -> Result<Vec<Comment>> {
        self.comment_rows(
            &self.db(),
            "conversation_id=?1 AND status=?2",
            params![conversation, status],
        )
    }

    pub(super) fn comment_payload(&self, comment: &Comment) -> Result<Value> {
        let mut payload = serde_json::to_value(comment)?;
        payload["text"] = self.content.encode(&comment.text)?.into();
        Ok(payload)
    }

    pub(super) fn comment_rows(
        &self,
        db: &Connection,
        filter: &str,
        values: impl rusqlite::Params,
    ) -> Result<Vec<Comment>> {
        let mut statement = db.prepare(&format!(
            "SELECT id,plan_id,target,label,text,status,message FROM comments
             WHERE {filter} ORDER BY id"
        ))?;
        let rows = statement.query_map(values, |row| {
            Ok(Comment {
                id: row.get::<_, i64>(0)? as u64,
                plan_id: row.get(1)?,
                target: row.get(2)?,
                label: row.get(3)?,
                text: self.content.sql_text(row, 4)?,
                status: row.get(5)?,
                message: row.get::<_, i64>(6)? as u64,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Messages for `role` not yet delivered, oldest first.
    pub fn pending_mail(&self, conversation: &str, role: &str) -> Result<Vec<Mail>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT id,sender,recipient,kind,text,created_ms FROM mail
             WHERE conversation_id=?1 AND recipient=?2 AND delivered_turn IS NULL ORDER BY id",
        )?;
        let rows = statement.query_map(params![conversation, role], |row| self.queued_mail(row))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Mail handed to the interrupted turn `origin` that no result confirmed.
    pub(in crate::lean) fn unfinished_mail(
        &self,
        conversation: &str,
        role: &str,
        origin: &str,
    ) -> Result<Vec<Mail>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT id,sender,recipient,kind,text,created_ms FROM mail
             WHERE conversation_id=?1 AND recipient=?2 AND delivered_turn=?3
               AND EXISTS(SELECT 1 FROM turns WHERE id=?3 AND status<>'done') ORDER BY id",
        )?;
        let rows = statement.query_map(params![conversation, role, origin], |row| {
            self.queued_mail(row)
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    fn queued_mail(&self, row: &rusqlite::Row<'_>) -> rusqlite::Result<Mail> {
        Ok(Mail {
            id: row.get::<_, i64>(0)? as u64,
            sender: row.get(1)?,
            recipient: row.get(2)?,
            kind: row.get(3)?,
            text: self.content.sql_text(row, 4)?,
            created_ms: row.get(5)?,
            delivered_turn: None,
            delivered_ms: None,
            state: "queued".into(),
        })
    }

    pub fn pending_mail_conversations(&self) -> Result<Vec<String>> {
        let db = self.db();
        let mut statement = db.prepare("SELECT DISTINCT conversation_id FROM mail WHERE delivered_turn IS NULL AND kind!='copy'")?;
        Ok(statement
            .query_map([], |row| row.get(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub fn pending_mail_targets(&self, conversation: &str) -> Result<Vec<MailTarget>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT m.recipient,MAX(m.id),t.id,t.plan_id FROM mail m LEFT JOIN tasks t
             ON t.conversation_id=m.conversation_id AND m.recipient IN ('worker:' || t.id,'reviewer:' || t.id,'code-review:' || t.id)
             WHERE m.conversation_id=?1 AND m.delivered_turn IS NULL AND m.kind!='copy'
             GROUP BY m.recipient ORDER BY MIN(m.id)")?;
        Ok(statement
            .query_map([conversation], |row| {
                Ok(MailTarget {
                    role: row.get(0)?,
                    newest: row.get::<_, i64>(1)? as u64,
                    task_id: row.get(2)?,
                    plan_id: row.get(3)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }
}

fn resolve_comments(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    comments: Vec<Comment>,
    only: Option<&[u64]>,
) -> Result<()> {
    for mut comment in comments {
        if only.is_some_and(|ids| !ids.contains(&comment.id)) {
            continue;
        }
        resolve_comment(tx, conversation, &mut comment)?;
    }
    Ok(())
}

fn resolve_comment(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    comment: &mut Comment,
) -> Result<()> {
    tx.execute(
        "UPDATE comments SET status='resolved',updated_ms=?1 WHERE id=?2",
        params![now_ms(), comment.id as i64],
    )?;
    comment.status = "resolved".into();
    tx.execute(
        "INSERT INTO events(conversation_id,plan_id,kind,payload,created_ms) VALUES(?1,?2,'comment',?3,?4)",
        params![conversation, comment.plan_id, serde_json::to_string(comment)?, now_ms()],
    )?;
    Ok(())
}
