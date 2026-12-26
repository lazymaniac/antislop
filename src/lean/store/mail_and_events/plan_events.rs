use super::*;

pub(in crate::lean::store) const LANDING_REPORTED: &str = "SELECT EXISTS(SELECT 1 FROM events
     WHERE conversation_id=?1 AND plan_id=?2 AND kind='integration' AND json_extract(payload,'$.id')=?3
       AND json_extract(payload,'$.status')=?4 AND json_extract(payload,'$.result')=?5)";
pub(in crate::lean::store) const PLAN_PUBLISHED: &str = "SELECT EXISTS(SELECT 1 FROM events
     WHERE conversation_id=?1 AND plan_id=?2 AND kind='plan_proposed')";
pub(in crate::lean::store) const PROPOSAL_UNPUBLISHED: &str =
    "SELECT EXISTS(SELECT 1 FROM tasks WHERE plan_id=?2 AND status='proposed')
     AND NOT EXISTS(SELECT 1 FROM events
       WHERE conversation_id=?1 AND plan_id=?2 AND kind='plan_proposed')";
pub(in crate::lean::store) const AUDIT_RECORDED: &str = "SELECT EXISTS(SELECT 1 FROM events
     WHERE conversation_id=?1 AND plan_id=?2 AND kind='audit' AND seq>?3)";
pub(in crate::lean::store) const QUEUED_AUDIT_RECORDED: &str =
    "SELECT NOT EXISTS(SELECT 1 FROM plans WHERE id=?2)
     OR EXISTS(SELECT 1 FROM events
       WHERE conversation_id=?1 AND plan_id=?2 AND kind='audit' AND seq>?3)";
pub(in crate::lean::store) const CODE_REVIEW_RECORDED: &str = "SELECT EXISTS(SELECT 1 FROM events
     WHERE conversation_id=?1 AND plan_id=(SELECT plan_id FROM turns WHERE id=?4)
       AND seq>?3 AND kind='code_review' AND json_extract(payload,'$.status')='done'
       AND json_extract(payload,'$.id')=(SELECT json_extract(spec,'$.id') FROM tasks WHERE id=?2))";
pub(in crate::lean::store) const NEWEST_PLAN_AUDIT: &str =
    "SELECT seq,turn_id,plan_id,kind,payload,created_ms FROM events
     WHERE conversation_id=?1 AND plan_id=?2 AND kind='audit' ORDER BY seq DESC LIMIT 1";
const NEWEST_AUDIT: &str = "SELECT seq,turn_id,plan_id,kind,payload,created_ms FROM events
     WHERE conversation_id=?1 AND kind='audit' ORDER BY seq DESC LIMIT 1";

impl Store {
    pub(in crate::lean) fn landing_reported(
        &self,
        conversation: &str,
        task: &Task,
        id: &str,
    ) -> Result<bool> {
        Ok(self.db().query_row(
            LANDING_REPORTED,
            params![
                conversation,
                task.plan_id,
                id,
                status::APPROVED,
                task.result
            ],
            |row| row.get(0),
        )?)
    }

    pub(in crate::lean) fn plan_published(&self, conversation: &str, plan: &str) -> Result<bool> {
        Ok(self
            .db()
            .query_row(PLAN_PUBLISHED, [conversation, plan], |row| row.get(0))?)
    }

    pub(in crate::lean) fn latest_audit_event(&self, conversation: &str) -> Result<Option<Event>> {
        self.newest_audit_event(conversation, None)
    }

    pub(in crate::lean::store) fn newest_audit_event(
        &self,
        conversation: &str,
        plan: Option<&str>,
    ) -> Result<Option<Event>> {
        let db = self.db();
        let row = match plan {
            Some(plan) => db.query_row(NEWEST_PLAN_AUDIT, [conversation, plan], encoded_event),
            None => db.query_row(NEWEST_AUDIT, [conversation], encoded_event),
        }
        .optional()?;
        row.map(|row| self.decode_event_row(row)).transpose()
    }
}
