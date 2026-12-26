//! What a check agent reports and a confirm agent decides, saved in the
//! transaction of the tool call that delivers it. A check with findings has
//! no result until they are decided.

use super::*;
use crate::lean::code_review::brief::Candidate;
use crate::lean::code_review::{CheckResult, CheckStatus, FindingState, NewFinding, Part};
use crate::lean::code_review::{finding_label, rechecked_finding, role_position};
use crate::lean::prompts;
use crate::lean::store::code_reviews::{read::part_rows, scope_files};
use crate::lean::store::turn_results::keep_first_result;
use crate::lean::tasks::{DETAIL_LIMIT, bound};
use crate::lean::turn_result::{Decision, TurnResult};
use std::collections::HashSet;

/// The part that the agent of a turn works on.
struct Address {
    review: String,
    position: u32,
}

impl Store {
    /// Saves a check report or a confirmation with the turn that gave it.
    pub(in crate::lean) fn save_judged_result(
        &self,
        turn: &str,
        result: &TurnResult,
    ) -> Result<()> {
        // Keeps cleanup away from new content until its references commit.
        let _content_write = self.content_write.lock().expect("content write mutex");
        let mut db = self.db();
        let tx = db.transaction()?;
        if keep_first_result(&tx, turn, result)? {
            // A recheck stores the outcome itself; its turn only keeps the answer.
            if !rechecks(&tx, turn)? {
                self.save_judged(&tx, &address(&tx, turn)?, result)?;
            }
            tx.commit()?;
        }
        Ok(())
    }

    fn save_judged(
        &self,
        tx: &Transaction<'_>,
        address: &Address,
        result: &TurnResult,
    ) -> Result<()> {
        require_unfinished(tx, &address.review, address.position)?;
        let part = Finished {
            review: &address.review,
            position: address.position,
            revision: bump(tx, &address.review)?,
        };
        match result {
            TurnResult::CheckReport { checks, findings } => {
                save_clear_checks(tx, &part, checks)?;
                self.insert_findings(tx, &part, findings)
            }
            TurnResult::Confirmation { decisions } => self.save_decisions(tx, &part, decisions),
            _ => Err(Error::Invalid("not a result of a code review".into())),
        }
    }

    fn save_decisions(
        &self,
        tx: &Transaction<'_>,
        part: &Finished<'_>,
        decisions: &[Decision],
    ) -> Result<()> {
        let scope = scope_paths(tx, part.review)?;
        for decision in decisions {
            self.decide(tx, part, decision, &scope)?;
        }
        conclude_checks(tx, part)
    }

    /// Makes a candidate a finding or a rejected one with the reason.
    fn decide(
        &self,
        tx: &Transaction<'_>,
        part: &Finished<'_>,
        decision: &Decision,
        scope: &HashSet<String>,
    ) -> Result<()> {
        let (state, reason) = match decision.holds {
            true => (confirmed_state(tx, part, &decision.finding, scope)?, ""),
            false => (FindingState::Rejected, decision.reason.as_str()),
        };
        let short = bound(reason, DETAIL_LIMIT);
        let long = (short != reason).then(|| self.write_reference(reason));
        let changed = tx.execute(
            "UPDATE code_review_findings SET state=?4,outcome_note=?5,outcome_note_ref=?6,revision=?7
             WHERE review=?1 AND part=?2 AND 'F'||number=?3 AND state='candidate'",
            params![part.review, part.position, decision.finding, word(state)?, short, long.transpose()?, part.revision],
        )?;
        require(
            changed == 1,
            &format!("{} is not a candidate of this part", decision.finding),
        )
    }

    /// The part a check or confirm agent of `role` is to work on and, for a
    /// gate, the reviewed commit. A recheck works on its one finding.
    pub(in crate::lean) fn judged_part(
        &self,
        conversation: &str,
        role: &str,
    ) -> Result<Option<(Part, Option<String>)>> {
        if let Some(number) = rechecked_finding(role) {
            let part = rechecked_part(&self.db(), conversation, number)?;
            return Ok(part.map(|part| (part, None)));
        }
        let Some(position) = role_position(role) else {
            return Ok(None);
        };
        let db = self.db();
        let Some(mut found) = part_row(&db, conversation, position)? else {
            return Ok(None);
        };
        let candidates = candidate_rows(&db, &found.review, position)?;
        found.part.candidates = candidates.into_iter().map(|(_, id)| id).collect();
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

/// Whether `turn` is one that checks a finding again after its fix.
fn rechecks(tx: &Transaction<'_>, turn: &str) -> Result<bool> {
    let role: String = tx.query_row("SELECT role FROM turns WHERE id=?1", [turn], |row| {
        row.get(0)
    })?;
    Ok(rechecked_finding(&role).is_some())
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
        "SELECT p.review,p.checks,p.files,p.kind,r.snapshot FROM code_review_parts p
         JOIN code_reviews r ON r.id=p.review WHERE r.conversation_id=?1 AND p.position=?2",
        params![conversation, position],
        |row| {
            let gate = named::<PartKind>(row, 3)? == PartKind::Gate;
            Ok(PartRow {
                review: row.get(0)?,
                part: Part {
                    checks: json(row, 1)?,
                    files: json(row, 2)?,
                    ..Part::default()
                },
                gate_commit: gate.then(|| row.get(4)).transpose()?,
            })
        },
    );
    Ok(found.optional()?)
}

fn scope_paths(tx: &Transaction<'_>, review: &str) -> Result<HashSet<String>> {
    let parts = part_rows(tx, review)?;
    Ok(scope_files(&parts).map(|file| file.path.clone()).collect())
}

/// The state a candidate takes when it holds.
fn confirmed_state(
    tx: &Transaction<'_>,
    part: &Finished<'_>,
    label: &str,
    scope: &HashSet<String>,
) -> Result<FindingState> {
    let path: Option<Option<String>> = tx
        .query_row(
            "SELECT path FROM code_review_findings WHERE review=?1 AND part=?2 AND 'F'||number=?3",
            params![part.review, part.position, label],
            |row| row.get(0),
        )
        .optional()?;
    let inside = path.flatten().is_some_and(|path| scope.contains(&path));
    Ok(FindingState::open_or_outside(inside))
}

fn address(tx: &Transaction<'_>, turn: &str) -> Result<Address> {
    let found: Option<(String, String)> = tx
        .query_row(
            "SELECT r.id,t.role FROM turns t JOIN code_reviews r ON r.conversation_id=t.conversation_id
             WHERE t.id=?1",
            [turn],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let unknown = || Error::Invalid("this turn works on no part of a code review".into());
    let (review, role) = found.ok_or_else(unknown)?;
    let position = role_position(&role).ok_or_else(unknown)?;
    Ok(Address { review, position })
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

/// Saves the checks without findings as reported.
fn save_clear_checks(
    tx: &Transaction<'_>,
    part: &Finished<'_>,
    checks: &[CheckResult],
) -> Result<()> {
    let clear = checks.iter();
    for result in clear.filter(|result| result.status != CheckStatus::Failed) {
        insert_result(tx, part, result)?;
    }
    Ok(())
}

/// A check with a confirmed finding failed; one whose findings were all
/// rejected passed.
fn conclude_checks(tx: &Transaction<'_>, part: &Finished<'_>) -> Result<()> {
    let mut statement = tx.prepare(
        "SELECT check_id,SUM(state<>'rejected'),COUNT(*) FROM code_review_findings
         WHERE review=?1 AND part=?2 GROUP BY check_id",
    )?;
    let rows = statement.query_map(params![part.review, part.position], |row| {
        Ok(concluded(row.get(0)?, row.get(1)?, row.get(2)?))
    })?;
    for result in rows {
        insert_result(tx, part, &result?)?;
    }
    Ok(())
}

fn concluded(check: String, confirmed: i64, reported: i64) -> CheckResult {
    let (status, note) = match confirmed {
        0 => (
            CheckStatus::Passed,
            format!(prompts::template!(CANDIDATES_REJECTED), count = reported),
        ),
        _ => (CheckStatus::Failed, String::new()),
    };
    CheckResult {
        check,
        status,
        note,
    }
}
