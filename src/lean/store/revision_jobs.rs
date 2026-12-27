//! Durable revision submission receipts; a daemon restart never loses a proposal.
use super::*;
use rusqlite::Transaction;
use serde_json::json;

type RevisionJobRow = (
    String,
    String,
    Option<String>,
    String,
    String,
    Option<String>,
);

impl Store {
    pub fn reserve_revision_job(
        &self,
        conversation: &str,
        key: &str,
        revision: &PlanRevision,
    ) -> Result<(String, bool)> {
        self.reserve_revision_job_with_comments(conversation, key, revision, &[])
    }

    pub fn reserve_revision_job_with_comments(
        &self,
        conversation: &str,
        key: &str,
        revision: &PlanRevision,
        claims: &[(u64, u64)],
    ) -> Result<(String, bool)> {
        self.reserve_job(conversation, key, revision, claims, true)
    }

    pub(in crate::lean) fn resume_interrupted_revision_job(
        &self,
        conversation: &str,
        key: &str,
        revision: &PlanRevision,
    ) -> Result<(String, bool)> {
        self.reserve_job(conversation, key, revision, &[], false)
    }

    fn reserve_job(
        &self,
        conversation: &str,
        key: &str,
        revision: &PlanRevision,
        claims: &[(u64, u64)],
        supersede: bool,
    ) -> Result<(String, bool)> {
        crate::require(
            !key.is_empty() && key.len() <= 128,
            "request_key must contain 1–128 bytes",
        )?;
        let payload = serde_json::to_string(revision)?;
        let mut db = self.db();
        let tx = db.transaction()?;
        if let Some(result) = resume_revision_job(&tx, conversation, key, &payload)? {
            Self::clear_workflow_cancellation_tx(&tx, "revision_job", &result.0)?;
            if result.1 && supersede {
                self.settle_workflow_interruption_tx(&tx, "revision_job", &result.0)?;
            }
            tx.commit()?;
            return Ok(result);
        }
        require_no_review(&tx, conversation)?;
        let id = insert_revision_job(&tx, conversation, key, revision, &payload)?;
        if !claims.is_empty() {
            tx.execute(
                "INSERT INTO events(conversation_id,plan_id,kind,payload,created_ms) VALUES(?1,?2,'revision_comments_addressed',?3,?4)",
                params![conversation,revision.plan,json!({"request":id,"claims":claims}).to_string(),now_ms()],
            )?;
        }
        tx.commit()?;
        Ok((id, true))
    }

    pub fn revision_job(&self, id: &str) -> Result<Value> {
        let (state, error): (String, Option<String>) = self.db().query_row(
            "SELECT status,error FROM plan_revision_jobs WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(json!({"request":id,"state":state,"error":error}))
    }

    pub fn retained_revision(&self, id: &str) -> Result<(String, PlanRevision)> {
        let (request_key, proposal): (String, String) = self.db().query_row(
            "SELECT request_key,proposal FROM plan_revision_jobs WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok((request_key, serde_json::from_str(&proposal)?))
    }

    pub(in crate::lean) fn previous_revision_findings(
        &self,
        plan: &str,
        base: i64,
    ) -> Result<Option<String>> {
        Ok(self
            .db()
            .query_row(
                "SELECT error FROM plan_revision_jobs
             WHERE plan_id=?1 AND status='rejected' AND json_extract(proposal,'$.base_revision')=?2
               AND error LIKE 'revision review rejected%'
             ORDER BY rowid DESC LIMIT 1",
                params![plan, base],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn finish_revision_job(&self, id: &str, result: &Result<()>) -> Result<()> {
        self.db().execute(
            "UPDATE plan_revision_jobs SET status=?2,error=?3
             WHERE id=?1 AND status='reviewing' AND NOT EXISTS(
               SELECT 1 FROM interruption_claims c
               WHERE c.owner_kind='revision_job' AND c.owner_id=?1 AND c.disposition='pending')",
            params![
                id,
                if result.is_ok() {
                    "applied"
                } else {
                    "rejected"
                },
                result.as_ref().err().map(ToString::to_string)
            ],
        )?;
        Ok(())
    }

    /// Revision reviews of this plan rejected since one was last applied.
    pub(in crate::lean) fn rejected_revisions_in_a_row(&self, plan: &str) -> Result<usize> {
        let count: i64 = self.db().query_row(
            "SELECT count(*) FROM plan_revision_jobs WHERE plan_id=?1 AND status='rejected' \
             AND error LIKE 'revision review rejected%' \
             AND rowid>coalesce((SELECT max(rowid) FROM plan_revision_jobs WHERE plan_id=?1 AND status='applied'),0)",
            [plan],
            |row| row.get(0),
        )?;
        Ok(count as usize)
    }

    pub(in crate::lean) fn interrupted_revision_job(
        &self,
        plan: &str,
    ) -> Result<Option<(String, PlanRevision)>> {
        let job: Option<(String, String)> = self
            .db()
            .query_row(
                "SELECT request_key,proposal FROM plan_revision_jobs
                 WHERE plan_id=?1 AND status='interrupted' ORDER BY rowid DESC LIMIT 1",
                [plan],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        job.map(|(key, proposal)| Ok((key, serde_json::from_str(&proposal)?)))
            .transpose()
    }

    pub fn interrupt_revision_jobs(&self) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let jobs: Vec<RevisionJobRow> = {
            let mut s = tx.prepare(
                "SELECT j.id,j.conversation_id,j.plan_id,j.request_key,j.proposal,
                   (SELECT a.turn_id FROM turn_assignments a
                    WHERE a.owner_kind='revision_job' AND a.owner_id=j.id
                    ORDER BY a.rowid DESC LIMIT 1)
            FROM plan_revision_jobs j WHERE j.status='reviewing'",
            )?;
            s.query_map([], |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            })?
            .collect::<std::result::Result<_, _>>()?
        };
        for (id, conversation, plan, request_key, payload, origin) in &jobs {
            if Self::cancellation_exists_tx(&tx, "revision_job", id)? {
                tx.execute(
                    "UPDATE plan_revision_jobs SET status='rejected',error='revision cancelled' WHERE id=?1 AND status='reviewing'",
                    [id],
                )?;
                continue;
            }
            tx.execute(
                "UPDATE plan_revision_jobs SET status='interrupted',error='daemon interrupted revision review' WHERE id=?1 AND status='reviewing'",
                [id],
            )?;
            Self::record_revision_interruption_tx(
                &tx,
                id,
                conversation,
                plan.as_deref(),
                origin.as_deref(),
                payload,
                request_key,
            )?;
            tx.execute(
                "UPDATE interruption_claims
                 SET request_key=?2, payload=coalesce(payload,?3)
                 WHERE owner_kind='revision_job' AND owner_id=?1 AND disposition='pending'",
                params![id, request_key, payload],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

fn resume_revision_job(
    tx: &Transaction<'_>,
    conversation: &str,
    key: &str,
    payload: &str,
) -> Result<Option<(String, bool)>> {
    let previous: Option<(String, String, String)> = tx.query_row(
        "SELECT id,proposal,status FROM plan_revision_jobs WHERE conversation_id=?1 AND request_key=?2",
        params![conversation,key],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional()?;
    let Some((id, previous, status)) = previous else {
        return Ok(None);
    };
    crate::require(
        previous == payload,
        "request_key already names a different revision",
    )?;
    let resume = status == "interrupted";
    if resume {
        require_no_review(tx, conversation)?;
        tx.execute(
            "UPDATE plan_revision_jobs SET status='reviewing',error=NULL WHERE id=?1",
            [&id],
        )?;
    }
    Ok(Some((id, resume)))
}

fn insert_revision_job(
    tx: &Transaction<'_>,
    conversation: &str,
    key: &str,
    revision: &PlanRevision,
    payload: &str,
) -> Result<String> {
    let id = crate::id();
    tx.execute(
        "INSERT INTO plan_revision_jobs(id,conversation_id,plan_id,request_key,proposal,status) VALUES(?1,?2,?3,?4,?5,'reviewing')",
        params![id,conversation,revision.plan,key,payload],
    )?;
    Ok(id)
}

fn require_no_review(tx: &Transaction<'_>, conversation: &str) -> Result<()> {
    let busy:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM plan_revision_jobs WHERE conversation_id=?1 AND status IN ('reviewing','awaiting_acceptance'))",[conversation],|r|r.get(0))?;
    crate::require(!busy, "another plan revision is still under review")
}
