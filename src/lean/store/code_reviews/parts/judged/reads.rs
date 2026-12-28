//! What the runner of a judged part reads of it.

use super::*;
use crate::lean::code_review::brief::Candidate;
use crate::lean::code_review::{FindingState, Part, finding_label};
use crate::lean::store::code_reviews::findings::{columns, decode_finding};

impl Store {
    /// The part that the agent of `role` works on now and, for a gate, the
    /// reviewed commit. A recheck works on its one finding.
    pub(in crate::lean) fn judged_part(
        &self,
        conversation: &str,
        role: &str,
    ) -> Result<Option<(Part, Option<String>)>> {
        let db = self.db();
        let position = match taken(&db, conversation, role)? {
            None => return Ok(None),
            Some(taken) => match taken.work {
                Work::Part(position) => position,
                Work::Finding(number) => {
                    let part = rechecked_part(&db, conversation, number)?;
                    return Ok(part.map(|part| (part, None)));
                }
            },
        };
        let Some(mut found) = part_row(&db, conversation, position)? else {
            return Ok(None);
        };
        found.part.portion_checks = portion_checks(&db, &found.review, position)?;
        let candidates = candidate_rows(&db, &found.review, position)?;
        found.part.candidates = candidates.into_iter().map(|(_, id)| id).collect();
        let known = known_rows(&db, &found.review, position)?.into_iter();
        found.part.known = known.map(|row| finding_label(row.number)).collect();
        Ok(Some((found.part, found.gate_commit)))
    }

    /// Why a gate said that it could not run.
    pub(in crate::lean) fn judged_not_run(
        &self,
        review: &str,
        position: u32,
    ) -> Result<Option<String>> {
        let found = self.db().query_row(
            "SELECT note FROM code_review_results WHERE review=?1 AND part=?2 AND status=?3",
            params![review, position, word(CheckStatus::NotReached)?],
            |row| row.get(0),
        );
        Ok(found.optional()?)
    }

    /// Whether the check agent of a part has reported.
    pub(in crate::lean) fn judged_reported(&self, review: &str, position: u32) -> Result<bool> {
        Ok(self.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM code_review_results WHERE review=?1 AND part=?2)
             OR EXISTS(SELECT 1 FROM code_review_findings WHERE review=?1 AND part=?2)",
            params![review, position],
            |row| row.get(0),
        )?)
    }

    /// The findings of a part that wait for the confirm agent.
    pub(in crate::lean) fn judged_candidates(
        &self,
        review: &str,
        position: u32,
    ) -> Result<Vec<Candidate>> {
        let rows = candidate_rows(&self.db(), review, position)?;
        let candidates = rows.into_iter();
        candidates
            .map(|(row, id)| self.candidate(review, &row, id))
            .collect()
    }

    /// What agents of other parts reported in the files of the candidates of
    /// this part, unless it was rejected or stands behind another.
    pub(in crate::lean) fn judged_elsewhere(
        &self,
        review: &str,
        position: u32,
    ) -> Result<Vec<ReviewFinding>> {
        let mut rows = known_rows(&self.db(), review, position)?;
        rows.retain(|row| {
            let gone = [FindingState::Rejected, FindingState::Repeated];
            !gone.contains(&row.state)
        });
        Ok(rows)
    }

    /// The finding in row `row` as a candidate a confirm agent decides on.
    pub(in crate::lean) fn candidate(
        &self,
        review: &str,
        row: &str,
        id: String,
    ) -> Result<Candidate> {
        let FindingDetail { finding, text, .. } = self.code_review_finding(review, row)?;
        let finding = NewFinding {
            check: finding.check,
            origin: finding.origin,
            severity: finding.severity,
            state: finding.state,
            path: finding.path,
            line: finding.line,
            end_line: finding.end_line,
            function: finding.function,
            problem: text.problem,
            evidence: text.evidence,
            suggestion: text.suggestion,
        };
        Ok(Candidate { id, finding })
    }
}

fn rechecked_part(db: &Connection, conversation: &str, number: u32) -> Result<Option<Part>> {
    let check = db.query_row(
        "SELECT f.check_id FROM code_review_findings f JOIN code_reviews r ON r.id=f.review
         WHERE r.conversation_id=?1 AND f.number=?2",
        params![conversation, number],
        |row| row.get::<_, String>(0),
    );
    Ok(check.optional()?.map(|check| Part {
        checks: vec![check],
        candidates: vec![finding_label(number)],
        ..Part::default()
    }))
}

struct PartRow {
    review: String,
    part: Part,
    gate_commit: Option<String>,
}

/// The review of a session and what one of its parts is about.
fn part_row(db: &Connection, conversation: &str, position: u32) -> Result<Option<PartRow>> {
    let found = db.query_row(
        "SELECT p.review,p.checks,p.files,p.kind,r.snapshot,r.trifles FROM code_review_parts p
         JOIN code_reviews r ON r.id=p.review WHERE r.conversation_id=?1 AND p.position=?2",
        params![conversation, position],
        |row| {
            let gate = named::<PartKind>(row, 3)? == PartKind::Gate;
            Ok(PartRow {
                review: row.get(0)?,
                part: Part {
                    checks: json(row, 1)?,
                    files: json(row, 2)?,
                    no_trifles: !row.get::<_, bool>(5)?,
                    ..Part::default()
                },
                gate_commit: gate.then(|| row.get(4)).transpose()?,
            })
        },
    );
    Ok(found.optional()?)
}

/// The checks of all parts that one reviewer judges the same files by.
fn portion_checks(db: &Connection, review: &str, position: u32) -> Result<Vec<String>> {
    let mut statement = db.prepare(
        "SELECT other.checks FROM code_review_parts own JOIN code_review_parts other
         ON other.review=own.review AND other.kind=own.kind AND other.files=own.files
         AND other.reviewer IS own.reviewer
         WHERE own.review=?1 AND own.position=?2 AND own.kind='judged' ORDER BY other.position",
    )?;
    let lists = statement.query_map(params![review, position], |row| json(row, 0))?;
    let lists = lists.collect::<std::result::Result<Vec<Vec<String>>, _>>()?;
    Ok(lists.concat())
}

/// The findings of other parts that a candidate of this part may repeat. One
/// that is decided while the agent works stays among them.
fn known_rows(db: &Connection, review: &str, position: u32) -> Result<Vec<ReviewFinding>> {
    let own = "FROM code_review_findings c WHERE c.review=?1 AND c.part=?2 AND c.state='candidate'";
    let mut statement = db.prepare(&format!(
        "SELECT {} FROM code_review_findings
         WHERE review=?1 AND part<>?2 AND state<>'note'
         AND path IN (SELECT c.path {own}) AND number<(SELECT MAX(c.number) {own})
         ORDER BY number",
        columns()
    ))?;
    let rows = statement.query_map(params![review, position], decode_finding)?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

/// The row id and candidate id of every undecided finding of a part.
fn candidate_rows(db: &Connection, review: &str, position: u32) -> Result<Vec<(String, String)>> {
    let mut statement = db.prepare(
        "SELECT id,number FROM code_review_findings
         WHERE review=?1 AND part=?2 AND state='candidate' ORDER BY number",
    )?;
    let rows = statement.query_map(params![review, position], |row| {
        Ok((row.get(0)?, finding_label(row.get(1)?)))
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}
