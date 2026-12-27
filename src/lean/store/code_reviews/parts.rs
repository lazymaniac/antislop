use super::*;

#[path = "parts/judged.rs"]
mod judged;
use crate::lean::code_review::{CheckResult, CheckStatus, NewFinding};
use crate::lean::tasks::{DETAIL_LIMIT, EFFECT_LIMIT, bound};

const INSERT_FINDING: &str = "INSERT INTO code_review_findings(id,review,number,part,check_id,origin,severity,state,path,line,end_line,function_name,problem,content_ref,revision)
    VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)";

/// The part being finished and the revision its rows are stamped with.
struct Finished<'a> {
    review: &'a str,
    position: u32,
    revision: i64,
}

impl Store {
    /// Records the results, findings and text of a part and marks it done.
    pub fn finish_code_review_part(
        &self,
        review: &str,
        position: u32,
        done: &PartDone,
    ) -> Result<()> {
        // Keeps cleanup away from new content until its references commit.
        let _content_write = self.content_write.lock().expect("content write mutex");
        let mut db = self.db();
        let tx = db.transaction()?;
        let part = Finished {
            review,
            position,
            revision: bump(&tx, review)?,
        };
        self.close_part(&tx, &part, done.text.as_deref())?;
        for result in &done.results {
            insert_result(&tx, &part, result)?;
        }
        self.insert_findings(&tx, &part, &done.findings)?;
        tx.commit()?;
        Ok(())
    }

    /// Moves an unfinished part to another state, with the raw reason.
    pub fn set_code_review_part(
        &self,
        review: &str,
        position: u32,
        change: &PartChange,
    ) -> Result<()> {
        require(
            change.state != PartState::Done,
            "a code review part is done only by finishing it",
        )?;
        let mut db = self.db();
        let tx = db.transaction()?;
        let revision = bump(&tx, review)?;
        require_unfinished(&tx, review, position)?;
        if change.state == PartState::Pending {
            forget_not_reached(&tx, review, position)?;
        }
        let changed = tx.execute(
            "UPDATE code_review_parts SET state=?3,turn_id=COALESCE(?4,turn_id),reason=?5,revision=?6
             WHERE review=?1 AND position=?2
             AND (state<>?3 OR turn_id IS NOT COALESCE(?4,turn_id) OR reason IS NOT ?5)",
            params![review, position, word(change.state)?, change.turn, change.reason, revision],
        )?;
        if changed > 0 {
            tx.commit()?;
        }
        Ok(())
    }

    /// Makes a written summary pending again, to be written anew.
    pub fn mark_summary_outdated(&self, review: &str) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        let revision = bump(&tx, review)?;
        let changed = tx.execute(
            "UPDATE code_review_parts SET state=?3,content_ref=NULL,revision=?4
             WHERE review=?1 AND kind=?2 AND state=?5",
            params![
                review,
                word(PartKind::Summary)?,
                word(PartState::Pending)?,
                revision,
                word(PartState::Done)?
            ],
        )?;
        if changed > 0 {
            tx.commit()?;
        }
        Ok(())
    }

    pub fn set_code_review_state(
        &self,
        review: &str,
        state: ReviewState,
        reason: Option<&str>,
    ) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        bump(&tx, review)?;
        let changed = tx.execute(
            "UPDATE code_reviews SET state=?2,reason=?3
             WHERE id=?1 AND (state<>?2 OR reason IS NOT ?3)",
            params![review, word(state)?, reason],
        )?;
        if changed > 0 {
            tx.commit()?;
        }
        Ok(())
    }

    fn close_part(
        &self,
        tx: &Transaction<'_>,
        part: &Finished<'_>,
        text: Option<&str>,
    ) -> Result<()> {
        require_unfinished(tx, part.review, part.position)?;
        let reference = text.map(|text| self.write_reference(text)).transpose()?;
        tx.execute(
            "UPDATE code_review_parts SET state='done',reason=NULL,content_ref=?3,revision=?4
             WHERE review=?1 AND position=?2",
            params![part.review, part.position, reference, part.revision],
        )?;
        Ok(())
    }

    fn insert_findings(
        &self,
        tx: &Transaction<'_>,
        part: &Finished<'_>,
        findings: &[NewFinding],
    ) -> Result<()> {
        let last: u32 = tx.query_row(
            "SELECT COALESCE(MAX(number),0) FROM code_review_findings WHERE review=?1",
            [part.review],
            |row| row.get(0),
        )?;
        for (number, finding) in (last + 1..).zip(findings) {
            self.insert_finding(tx, part, number, finding)?;
        }
        Ok(())
    }

    fn insert_finding(
        &self,
        tx: &Transaction<'_>,
        part: &Finished<'_>,
        number: u32,
        finding: &NewFinding,
    ) -> Result<()> {
        let problem = bound(&finding.problem, EFFECT_LIMIT);
        let reference = self.finding_reference(finding, &problem)?;
        tx.prepare_cached(INSERT_FINDING)?.execute(params![
            crate::id(),
            part.review,
            number,
            part.position,
            finding.check,
            word(finding.origin)?,
            word(finding.severity)?,
            word(finding.state)?,
            finding.path,
            finding.line.map(|line| line as i64),
            finding.end_line.map(|line| line as i64),
            finding.function,
            problem,
            reference,
            part.revision
        ])?;
        Ok(())
    }

    /// Stores the long text of a finding; none when `problem` already says all.
    fn finding_reference(&self, finding: &NewFinding, problem: &str) -> Result<Option<String>> {
        let short = problem == finding.problem;
        if short && finding.evidence.is_empty() && finding.suggestion.is_empty() {
            return Ok(None);
        }
        let text = serde_json::to_string(&FindingText {
            problem: finding.problem.clone(),
            evidence: finding.evidence.clone(),
            suggestion: finding.suggestion.clone(),
        })?;
        Ok(Some(self.write_reference(&text)?))
    }
}

/// A part that runs again drops what its agent said it could not run.
fn forget_not_reached(tx: &Transaction<'_>, review: &str, position: u32) -> Result<()> {
    tx.execute(
        "DELETE FROM code_review_results WHERE review=?1 AND part=?2 AND status=?3",
        params![review, position, word(CheckStatus::NotReached)?],
    )?;
    Ok(())
}

fn require_unfinished(tx: &Transaction<'_>, review: &str, position: u32) -> Result<()> {
    let done: Option<bool> = tx
        .query_row(
            "SELECT state='done' FROM code_review_parts WHERE review=?1 AND position=?2",
            params![review, position],
            |row| row.get(0),
        )
        .optional()?;
    match done {
        Some(false) => Ok(()),
        Some(true) => Err(Error::Invalid(format!(
            "code review part {position} is already done"
        ))),
        None => Err(Error::Invalid(format!("no code review part {position}"))),
    }
}

fn insert_result(tx: &Transaction<'_>, part: &Finished<'_>, result: &CheckResult) -> Result<()> {
    tx.execute(
        "INSERT INTO code_review_results(review,part,check_id,status,note,revision)
         VALUES(?1,?2,?3,?4,?5,?6)",
        params![
            part.review,
            part.position,
            result.check,
            word(result.status)?,
            bound(&result.note, DETAIL_LIMIT),
            part.revision
        ],
    )?;
    Ok(())
}
