use super::texts::Written;
use super::*;
use crate::lean::code_review::{CheckResult, CheckStatus, NewFinding};
use crate::lean::content::{Bundle, Slice};
use crate::lean::tasks::{DETAIL_LIMIT, EFFECT_LIMIT, bound};

#[path = "parts/judged.rs"]
mod judged;

const INSERT_FINDING: &str = "INSERT INTO code_review_findings(id,review,number,part,check_id,origin,severity,state,path,line,end_line,function_name,problem,content_ref,revision)
    VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)";

/// The part being finished, the revision its rows are stamped with and where
/// their long texts were written.
struct Finished<'a> {
    review: &'a str,
    position: u32,
    revision: i64,
    texts: Written<'a>,
}

/// A finding as its row holds it, with its long text set aside.
struct FindingRow<'a> {
    finding: &'a NewFinding,
    problem: String,
    long: Option<Slice>,
}

impl Store {
    /// Records the results, findings and text of a part and marks it done.
    pub fn finish_code_review_part(
        &self,
        review: &str,
        position: u32,
        done: &PartDone,
    ) -> Result<()> {
        let mut bundle = Bundle::default();
        let text = done.text.as_ref().map(|text| bundle.add(text));
        let text = text.transpose()?;
        let findings = finding_rows(&done.findings, &mut bundle)?;
        self.save_with_texts(&bundle, |tx, texts| {
            let part = Finished {
                review,
                position,
                revision: bump(tx, review)?,
                texts,
            };
            close_part(tx, &part, text)?;
            for result in &done.results {
                insert_result(tx, &part, result)?;
            }
            insert_findings(tx, &part, &findings)?;
            Ok(true)
        })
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
}

fn close_part(tx: &Transaction<'_>, part: &Finished<'_>, text: Option<Slice>) -> Result<()> {
    require_unfinished(tx, part.review, part.position)?;
    let reference = part.texts.column(text)?;
    tx.execute(
        "UPDATE code_review_parts SET state='done',reason=NULL,content_ref=?3,revision=?4
         WHERE review=?1 AND position=?2",
        params![part.review, part.position, reference, part.revision],
    )?;
    Ok(())
}

fn finding_rows<'a>(
    findings: &'a [NewFinding],
    bundle: &mut Bundle,
) -> Result<Vec<FindingRow<'a>>> {
    let findings = findings.iter();
    findings
        .map(|finding| finding_row(finding, bundle))
        .collect()
}

/// Sets the long text of a finding aside; none when `problem` already says all.
fn finding_row<'a>(finding: &'a NewFinding, bundle: &mut Bundle) -> Result<FindingRow<'a>> {
    let problem = bound(&finding.problem, EFFECT_LIMIT);
    let short = problem == finding.problem;
    let all_said = short && finding.evidence.is_empty() && finding.suggestion.is_empty();
    let long = (!all_said).then(|| {
        bundle.add(&FindingText {
            problem: finding.problem.clone(),
            evidence: finding.evidence.clone(),
            suggestion: finding.suggestion.clone(),
        })
    });
    Ok(FindingRow {
        finding,
        problem,
        long: long.transpose()?,
    })
}

fn insert_findings(
    tx: &Transaction<'_>,
    part: &Finished<'_>,
    findings: &[FindingRow<'_>],
) -> Result<()> {
    let last: u32 = tx.query_row(
        "SELECT COALESCE(MAX(number),0) FROM code_review_findings WHERE review=?1",
        [part.review],
        |row| row.get(0),
    )?;
    for (number, row) in (last + 1..).zip(findings) {
        insert_finding(tx, part, number, row)?;
    }
    Ok(())
}

fn insert_finding(
    tx: &Transaction<'_>,
    part: &Finished<'_>,
    number: u32,
    row: &FindingRow<'_>,
) -> Result<()> {
    let finding = row.finding;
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
        row.problem,
        part.texts.column(row.long)?,
        part.revision
    ])?;
    Ok(())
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
