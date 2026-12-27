use super::outcomes::NEWEST;
use super::*;
use crate::lean::code_review::{Outcome, markable};
use crate::lean::content::Reference;
use crate::lean::tasks::{DETAIL_LIMIT, bound};

/// The columns [`decode_finding`] reads, then the references of the long texts.
/// The newest fix of the finding and whether its recheck may be repeated are
/// read with them.
fn columns() -> String {
    let newest = "FROM code_review_fixes x WHERE x.finding=code_review_findings.id
         ORDER BY x.rowid DESC LIMIT 1";
    let unchecked = format!(
        "outcome='left' AND EXISTS(SELECT 1 FROM code_review_unchecked u
         JOIN code_review_fixes x ON x.finding=u.finding AND x.conversation_id=u.conversation_id
         WHERE u.finding=code_review_findings.id AND {NEWEST})"
    );
    format!(
        "id,number,part,check_id,origin,severity,state,path,line,end_line,function_name,problem,
         marked,outcome,outcome_note,revision,content_ref,outcome_note_ref,
         (SELECT x.conversation_id {newest}),(SELECT x.rowid {newest}),({unchecked})"
    )
}

/// A finding row and where its long texts are.
struct StoredFinding {
    finding: ReviewFinding,
    text: Option<Reference>,
    note: Option<Reference>,
}

impl Store {
    /// Up to `limit` findings changed after the `(revision, number)` pair of
    /// the last row a reader got, in that order; start with `(0, 0)`.
    /// Candidates and rejected candidates are no findings.
    pub fn code_review_findings(
        &self,
        review: &str,
        after: (u64, u32),
        limit: usize,
    ) -> Result<Vec<ReviewFinding>> {
        let db = self.db();
        let mut statement = db.prepare(&format!(
            "SELECT {} FROM code_review_findings
             WHERE review=?1 AND (revision,number)>(?2,?3) AND state NOT IN ('candidate','rejected')
             ORDER BY revision,number LIMIT ?4",
            columns()
        ))?;
        let page = params![review, after.0 as i64, after.1, limit as i64];
        let rows = statement.query_map(page, decode_finding)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// The marked findings of a review, in the order of their numbers.
    pub fn fix_candidates(&self, review: &str) -> Result<Vec<ReviewFinding>> {
        let db = self.db();
        let mut statement = db.prepare(&format!(
            "SELECT {} FROM code_review_findings
             WHERE review=?1 AND marked=1 ORDER BY number",
            columns()
        ))?;
        let rows = statement.query_map([review], decode_finding)?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn code_review_finding(&self, review: &str, id: &str) -> Result<FindingDetail> {
        let stored =
            stored_finding(&self.db(), review, id)?.ok_or_else(|| Error::Invalid(unknown(id)))?;
        Ok(FindingDetail {
            text: self.finding_text(&stored)?,
            outcome_note: self.outcome_note(&stored)?,
            finding: stored.finding,
        })
    }

    /// Records what a fix made of a finding. A long note is cut in the row and
    /// kept whole in the content store.
    pub fn set_code_review_outcome(
        &self,
        review: &str,
        id: &str,
        outcome: Outcome,
        note: &str,
    ) -> Result<()> {
        // Keeps cleanup away from new content until its reference commits.
        let _content_write = self.content_write.lock().expect("content write mutex");
        let mut db = self.db();
        let tx = db.transaction()?;
        if self.recorded_outcome(&tx, review, id)? == (Some(outcome), note.to_owned()) {
            return Ok(());
        }
        self.write_outcome(&tx, review, id, (outcome, note))?;
        tx.commit()?;
        Ok(())
    }

    /// Writes an outcome that differs from the recorded one. The caller holds
    /// `content_write` until the transaction commits.
    pub(super) fn write_outcome(
        &self,
        tx: &Transaction<'_>,
        review: &str,
        id: &str,
        (outcome, note): (Outcome, &str),
    ) -> Result<()> {
        let revision = bump(tx, review)?;
        let short = bound(note, DETAIL_LIMIT);
        let long = (short != note).then(|| self.write_reference(note));
        tx.execute(
            "UPDATE code_review_findings SET outcome=?3,outcome_note=?4,outcome_note_ref=?5,revision=?6
             WHERE review=?1 AND id=?2",
            params![review, id, word(outcome)?, short, long.transpose()?, revision],
        )?;
        Ok(())
    }

    /// The outcome of a finding and its whole note.
    fn recorded_outcome(
        &self,
        tx: &Transaction<'_>,
        review: &str,
        id: &str,
    ) -> Result<(Option<Outcome>, String)> {
        let stored = stored_finding(tx, review, id)?
            .ok_or_else(|| Error::Invalid(format!("cannot set outcome: {}", unknown(id))))?;
        let note = self.outcome_note(&stored)?;
        Ok((stored.finding.outcome, note))
    }

    /// Sets or removes the mark of each finding. One id that is not of this
    /// review, or that may not be marked, refuses the whole list.
    pub fn mark_code_review_findings(
        &self,
        review: &str,
        ids: &[String],
        marked: bool,
    ) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let revision = bump(&tx, review)?;
        require_all(&tx, review, ids, marked)?;
        let mut changed = 0;
        for id in ids {
            changed += tx.execute(
                "UPDATE code_review_findings SET marked=?3,revision=?4
                 WHERE review=?1 AND id=?2 AND marked<>?3",
                params![review, id, marked, revision],
            )?;
        }
        if changed > 0 {
            tx.commit()?;
        }
        Ok(())
    }

    fn finding_text(&self, stored: &StoredFinding) -> Result<FindingText> {
        match &stored.text {
            Some(reference) => Ok(serde_json::from_str(&self.content.read(reference)?)?),
            None => Ok(FindingText {
                problem: stored.finding.problem.clone(),
                evidence: String::new(),
                suggestion: String::new(),
            }),
        }
    }

    fn outcome_note(&self, stored: &StoredFinding) -> Result<String> {
        match &stored.note {
            Some(reference) => self.content.read(reference),
            None => Ok(stored.finding.outcome_note.clone()),
        }
    }
}

fn stored_finding(db: &Connection, review: &str, id: &str) -> Result<Option<StoredFinding>> {
    let sql = format!(
        "SELECT {} FROM code_review_findings WHERE review=?1 AND id=?2",
        columns()
    );
    let row = db.query_row(&sql, params![review, id], |row| {
        Ok(StoredFinding {
            finding: decode_finding(row)?,
            text: json(row, 16)?,
            note: json(row, 17)?,
        })
    });
    Ok(row.optional()?)
}

fn unknown(id: &str) -> String {
    format!("{id} is not a finding of this review")
}

fn require_all(tx: &Transaction<'_>, review: &str, ids: &[String], marking: bool) -> Result<()> {
    let mut refused = Vec::new();
    for id in ids {
        refused.extend(refusal(tx, review, id, marking)?);
    }
    require(
        refused.is_empty(),
        &format!("cannot change marks: {}", refused.join(", ")),
    )
}

/// Why `id` cannot be changed; `marking` also asks whether it may be marked.
fn refusal(tx: &Transaction<'_>, review: &str, id: &str, marking: bool) -> Result<Option<String>> {
    let Some(StoredFinding { finding, .. }) = stored_finding(tx, review, id)? else {
        return Ok(Some(unknown(id)));
    };
    if !marking || markable(finding.state, finding.outcome) {
        return Ok(None);
    }
    let state = word(finding.state)?.unwrap_or_default();
    let outcome = word(finding.outcome)?.map(|outcome| format!(", {outcome}"));
    let outcome = outcome.unwrap_or_default();
    Ok(Some(format!(
        "F{} may not be marked ({state}{outcome})",
        finding.number
    )))
}

fn decode_finding(row: &Row<'_>) -> rusqlite::Result<ReviewFinding> {
    let line = |column| -> rusqlite::Result<Option<usize>> {
        Ok(row.get::<_, Option<i64>>(column)?.map(|line| line as usize))
    };
    Ok(ReviewFinding {
        id: row.get(0)?,
        number: row.get(1)?,
        part: row.get(2)?,
        check: row.get(3)?,
        origin: named(row, 4)?,
        severity: named(row, 5)?,
        state: named(row, 6)?,
        path: row.get(7)?,
        line: line(8)?,
        end_line: line(9)?,
        function: row.get(10)?,
        problem: row.get(11)?,
        marked: row.get(12)?,
        outcome: named(row, 13)?,
        outcome_note: row.get(14)?,
        fix: fix_ref(row)?,
        unchecked: row.get::<_, Option<bool>>(20)?.unwrap_or(false),
        revision: row.get::<_, i64>(15)? as u64,
    })
}

fn fix_ref(row: &Row<'_>) -> rusqlite::Result<Option<FixRef>> {
    let conversation: Option<String> = row.get(18)?;
    let order: Option<i64> = row.get(19)?;
    let found = conversation.zip(order);
    Ok(found.map(|(conversation, order)| FixRef {
        conversation,
        order,
    }))
}
