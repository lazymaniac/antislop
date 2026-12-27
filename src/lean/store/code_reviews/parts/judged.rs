//! What a check agent reports and a confirm agent decides, saved in the
//! transaction of the tool call that delivers it. A check with findings has
//! no result until they are decided.

use super::*;
use crate::lean::code_review::{CheckResult, CheckStatus, FindingState, NewFinding};
use crate::lean::code_review::{rechecked_finding, role_position};
use crate::lean::content::{Bundle, Slice};
use crate::lean::prompts;
use crate::lean::store::code_reviews::texts::Written;
use crate::lean::store::code_reviews::{read::part_rows, scope_files};
use crate::lean::store::turn_results::keep_first_result;
use crate::lean::tasks::{DETAIL_LIMIT, bound};
use crate::lean::turn_result::{Decision, TurnResult};
use std::collections::HashSet;

#[path = "judged/reads.rs"]
mod reads;

/// A finding with the number in the label of parameter 3; the number is what
/// the index finds it by.
const LABELLED: &str = "number=CAST(substr(?3,2) AS INTEGER) AND 'F'||number=?3";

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

/// A decision of a confirm agent as the finding's row holds it.
struct Ruling<'a> {
    decision: &'a Decision,
    reason: String,
    long: Option<Slice>,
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

/// A candidate that holds keeps no reason.
fn ruling<'a>(decision: &'a Decision, bundle: &mut Bundle) -> Result<Ruling<'a>> {
    let reason = match decision.holds {
        true => "",
        false => decision.reason.as_str(),
    };
    let short = bound(reason, DETAIL_LIMIT);
    let long = (short != reason).then(|| bundle.add(&reason));
    Ok(Ruling {
        decision,
        reason: short,
        long: long.transpose()?,
    })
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
            save_clear_checks(tx, &part, checks)?;
            insert_findings(tx, &part, findings)
        }
        Judged::Confirmation(rulings) => save_rulings(tx, &part, rulings),
    }
}

fn save_rulings(tx: &Transaction<'_>, part: &Finished<'_>, rulings: &[Ruling<'_>]) -> Result<()> {
    let scope = scope_paths(tx, part.review)?;
    for ruling in rulings {
        decide(tx, part, ruling, &scope)?;
    }
    conclude_checks(tx, part)
}

/// Makes a candidate a finding or a rejected one with the reason.
fn decide(
    tx: &Transaction<'_>,
    part: &Finished<'_>,
    ruling: &Ruling<'_>,
    scope: &HashSet<String>,
) -> Result<()> {
    let label = &ruling.decision.finding;
    let state = match ruling.decision.holds {
        true => confirmed_state(tx, part, label, scope)?,
        false => FindingState::Rejected,
    };
    let sql = format!(
        "UPDATE code_review_findings SET state=?4,outcome_note=?5,outcome_note_ref=?6,revision=?7
         WHERE review=?1 AND part=?2 AND {LABELLED} AND state='candidate'"
    );
    let changed = tx.prepare_cached(&sql)?.execute(params![
        part.review,
        part.position,
        label,
        word(state)?,
        ruling.reason,
        part.texts.column(ruling.long)?,
        part.revision
    ])?;
    require(
        changed == 1,
        &format!("{label} is not a candidate of this part"),
    )
}

/// Whether `turn` is one that checks a finding again after its fix.
fn rechecks(db: &Connection, turn: &str) -> Result<bool> {
    let role: String = db.query_row("SELECT role FROM turns WHERE id=?1", [turn], |row| {
        row.get(0)
    })?;
    Ok(rechecked_finding(&role).is_some())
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
    let sql =
        format!("SELECT path FROM code_review_findings WHERE review=?1 AND part=?2 AND {LABELLED}");
    let path: Option<Option<String>> = tx
        .query_row(&sql, params![part.review, part.position, label], |row| {
            row.get(0)
        })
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
