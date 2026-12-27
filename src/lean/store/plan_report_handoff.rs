use super::setup_and_conversations::insert_message;
use super::*;
use crate::lean::turn_result::AuditReply;

pub(in crate::lean) struct PlanReportHandoff {
    pub message: u64,
    pub plan: String,
    pub audit: Option<u64>,
}

pub(in crate::lean) struct ReplanReferences<'a> {
    pub comments: &'a [(u64, u64)],
    pub audit: Option<(&'a str, &'a [u64])>,
}

impl Store {
    pub(in crate::lean) fn publish_plan_report(
        &self,
        conversation: &str,
        plan: &str,
        text: &str,
        audit: Option<u64>,
    ) -> Result<()> {
        let _content_write = self.content_write.lock().expect("content write mutex");
        let text = self.content.encode(text)?;
        let mut db = self.db();
        let tx = db.transaction()?;
        if let Some(audit_seq) = audit {
            let already: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM events
                 WHERE conversation_id=?1 AND plan_id=?2 AND kind='plan_report_published'
                   AND json_extract(payload,'$.audit')=?3)",
                params![conversation, plan, audit_seq as i64],
                |row| row.get(0),
            )?;
            if already {
                return Ok(());
            }
        }
        let message = insert_message(&tx, conversation, crate::lean::RUNTIME, &text)?;
        tx.execute(
            "INSERT INTO events(conversation_id,plan_id,kind,payload,created_ms)
             VALUES(?1,?2,'plan_report_published',?3,?4)",
            params![
                conversation,
                plan,
                serde_json::json!({"message":message,"audit":audit}).to_string(),
                now_ms()
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Whether all of `plan` is approved and its report followed event `floor`.
    /// Without a floor nothing counts as reported: a new report is due.
    pub(in crate::lean) fn plan_reported_since(
        &self,
        conversation: &str,
        plan: &str,
        floor: Option<u64>,
    ) -> Result<bool> {
        let Some(floor) = floor else {
            return Ok(false);
        };
        let published: bool = self.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id=?1 AND plan_id=?2
             AND kind='plan_report_published' AND seq>?3)",
            params![conversation, plan, floor as i64],
            |row| row.get(0),
        )?;
        Ok(published && Task::all_approved(&self.plan(plan)?))
    }

    pub(in crate::lean) fn plan_report_handoff(
        &self,
        conversation: &str,
        upto: u64,
    ) -> Result<Option<(PlanReportHandoff, bool)>> {
        Ok(self.db().query_row(
            "SELECT p.plan_id,json_extract(p.payload,'$.message'),json_extract(p.payload,'$.audit'),
               EXISTS(SELECT 1 FROM events r WHERE r.conversation_id=p.conversation_id
                 AND r.kind='plan_report_replied'
                 AND json_extract(r.payload,'$.report_message')=json_extract(p.payload,'$.message'))
             FROM events p WHERE p.conversation_id=?1 AND p.kind='plan_report_published'
               AND json_extract(p.payload,'$.message')<=?2 ORDER BY p.seq DESC LIMIT 1",
            params![conversation, upto as i64],
            |row| Ok((PlanReportHandoff {plan:row.get(0)?,message:row.get::<_,i64>(1)? as u64,audit:row.get::<_,Option<i64>>(2)?.map(|seq|seq as u64)},row.get(3)?)),
        ).optional()?)
    }

    pub(in crate::lean) fn reply_to_plan_report(
        &self,
        conversation: &str,
        turn: &str,
        handoff: &PlanReportHandoff,
        text: &str,
        reply: Option<&AuditReply>,
    ) -> Result<()> {
        let _content_write = self.content_write.lock().expect("content write mutex");
        let text = self.content.encode(text)?;
        let mut db = self.db();
        let tx = db.transaction()?;
        let replied: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id=?1 AND plan_id=?2
             AND kind='plan_report_replied' AND json_extract(payload,'$.report_message')=?3)",
            params![conversation, handoff.plan, handoff.message as i64],
            |row| row.get(0),
        )?;
        if replied {
            return Ok(());
        }
        let answer = insert_message(&tx, conversation, crate::lean::ORCHESTRATOR, &text)?;
        tx.execute(
            "INSERT INTO events(conversation_id,turn_id,plan_id,kind,payload,created_ms)
             VALUES(?1,?2,?3,'plan_report_replied',?4,?5)",
            params![conversation, turn, handoff.plan, serde_json::json!({
                "report_message":handoff.message,"audit":handoff.audit,"answer":answer,"audit_response":reply
            }).to_string(),now_ms()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(in crate::lean) fn retained_plan_report(
        &self,
        conversation: &str,
        message: u64,
    ) -> Result<String> {
        Ok(self.db().query_row(
            "SELECT text FROM messages WHERE conversation_id=?1 AND seq=?2 AND author='runtime'",
            params![conversation, message as i64],
            |row| self.content.sql_text(row, 0),
        )?)
    }

    pub(in crate::lean) fn audit_reply_received(
        &self,
        conversation: &str,
        plan: &str,
        audit: u64,
    ) -> Result<Option<bool>> {
        let (published, replied): (bool, bool) = self.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id=?1 AND plan_id=?2
                            AND kind='plan_report_published'),
                    EXISTS(SELECT 1 FROM events WHERE conversation_id=?1 AND plan_id=?2
                            AND kind='plan_report_replied' AND json_extract(payload,'$.audit')=?3)",
            params![conversation, plan, audit as i64],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok((published || replied).then_some(replied))
    }

    pub(in crate::lean) fn unpublished_automatic_plan_audit(
        &self,
        conversation: &str,
        plan: &str,
    ) -> Result<Option<Event>> {
        if self.workflow_cancellation_exists("audit", plan)? {
            return Ok(None);
        }
        let Some(event) = self.newest_audit_event(conversation, Some(plan))? else {
            return Ok(None);
        };
        if event.payload["automatic"] != true || event.payload["cancelled"] == true {
            return Ok(None);
        }
        let published: bool = self.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM events
             WHERE conversation_id=?1 AND plan_id=?2 AND kind='plan_report_published'
               AND (json_extract(payload,'$.audit')=?3 OR seq>?3))",
            params![conversation, plan, event.seq as i64],
            |row| row.get(0),
        )?;
        Ok((!published).then_some(event))
    }

    pub(in crate::lean) fn audit_handoffs(
        &self,
        conversation: &str,
        audit: &str,
    ) -> Result<std::collections::BTreeSet<u64>> {
        let db = self.db();
        let mut query = db.prepare(
            "SELECT f.value FROM events e,json_each(e.payload,'$.finding_ids') f
             WHERE e.conversation_id=?1 AND e.kind='audit_findings_forwarded'
               AND json_extract(e.payload,'$.audit_ref')=?2",
        )?;
        Ok(query
            .query_map(params![conversation, audit], |row| {
                Ok(row.get::<_, i64>(0)? as u64)
            })?
            .collect::<rusqlite::Result<_>>()?)
    }
}
