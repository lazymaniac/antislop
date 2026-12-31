//! What a check agent reports and a confirm agent decides, saved in the
//! transaction of the tool call that delivers it. A check with findings has
//! no result until they are decided.

use super::*;
use crate::lean::code_review::{CheckResult, CheckStatus, NewFinding, Work};
use crate::lean::content::Bundle;
use crate::lean::store::code_reviews::texts::Written;
use crate::lean::store::code_reviews::work::{Taken, taken};
use crate::lean::store::turn_results::keep_first_result;
use crate::lean::turn_result::{TurnResult, require_own_checks};
use rulings::{Ruling, ruling, save_rulings};

mod reads;
mod repeats;
mod rulings;

/// The part that the agent of a turn works on.
struct Address {
    review: String,
    position: u32,
}

/// What a result saves, with its long texts set aside.
enum Judged<'a> {
    Report {
        checks: &'a [CheckResult],
        findings: Vec<FindingRow<'a>>,
    },
    Confirmation(Vec<Ruling<'a>>),
}

impl Store {
    /// Saves a check report or a confirmation with the turn that gave it.
    pub(in crate::lean) fn save_judged_result(
        &self,
        turn: &str,
        result: &TurnResult,
    ) -> Result<()> {
        // A recheck stores the outcome itself; its turn only keeps the answer.
        let recheck = rechecks(&self.db(), turn)?;
        let mut bundle = Bundle::default();
        let judged = (!recheck).then(|| judged(result, &mut bundle));
        let judged = judged.transpose()?;
        self.save_with_texts(&bundle, |tx, texts| {
            let first = keep_first_result(tx, turn, result)?;
            if let Some(judged) = judged.filter(|_| first) {
                save_judged(tx, &address(tx, turn)?, &judged, texts)?;
            }
            Ok(first)
        })
    }
}

fn judged<'a>(result: &'a TurnResult, bundle: &mut Bundle) -> Result<Judged<'a>> {
    match result {
        TurnResult::CheckReport { checks, findings } => Ok(Judged::Report {
            checks,
            findings: finding_rows(findings, bundle)?,
        }),
        TurnResult::Confirmation { decisions } => {
            let rulings = decisions.iter().map(|decision| ruling(decision, bundle));
            Ok(Judged::Confirmation(rulings.collect::<Result<_>>()?))
        }
        _ => Err(Error::Invalid("not a result of a code review".into())),
    }
}

fn save_judged(
    tx: &Transaction<'_>,
    address: &Address,
    judged: &Judged<'_>,
    texts: Written<'_>,
) -> Result<()> {
    require_unfinished(tx, &address.review, address.position)?;
    let part = Finished {
        review: &address.review,
        position: address.position,
        revision: bump(tx, &address.review)?,
        texts,
    };
    match judged {
        Judged::Report { checks, findings } => {
            require_checks_of(tx, &part, checks, findings)?;
            save_clear_checks(tx, &part, checks)?;
            insert_findings(tx, &part, findings)
        }
        Judged::Confirmation(rulings) => save_rulings(tx, &part, rulings),
    }
}

/// Refuses the report on another list of checks: saved here it would finish
/// this part, although nobody judged the files by the checks of this one.
fn require_checks_of(
    tx: &Transaction<'_>,
    part: &Finished<'_>,
    checks: &[CheckResult],
    findings: &[FindingRow<'_>],
) -> Result<()> {
    let own: Vec<String> = tx.query_row(
        "SELECT checks FROM code_review_parts WHERE review=?1 AND position=?2",
        params![part.review, part.position],
        |row| json(row, 0),
    )?;
    let found = findings.iter().map(|row| &row.finding.check);
    require_own_checks(checks.iter().map(|entry| &entry.check).chain(found), &own)
}

/// Whether `turn` is one that checks a finding again after its fix.
fn rechecks(db: &Connection, turn: &str) -> Result<bool> {
    let taken = taken_by(db, turn)?;
    Ok(taken.is_some_and(|taken| matches!(taken.work, Work::Finding(_))))
}

fn address(tx: &Transaction<'_>, turn: &str) -> Result<Address> {
    match taken_by(tx, turn)? {
        Some(Taken {
            review,
            work: Work::Part(position),
        }) => Ok(Address { review, position }),
        _ => Err(Error::Invalid(
            "this turn works on no part of a code review".into(),
        )),
    }
}

/// What the agent of a turn works on.
fn taken_by(db: &Connection, turn: &str) -> Result<Option<Taken>> {
    let agent: (String, String) = db.query_row(
        "SELECT conversation_id,role FROM turns WHERE id=?1",
        [turn],
        |row| row.try_into(),
    )?;
    taken(db, &agent.0, &agent.1)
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
