//! One defect that several agents reported: the finding with the lowest number
//! is kept, and the others stand behind it. They are listed no more, but their
//! checks stay failed.

use super::rulings::Scope;
use super::*;
use crate::lean::code_review::{FindingState, Severity, finding_number};

/// A finding that others may stand behind.
struct Kept {
    id: String,
    state: FindingState,
    severity: Severity,
    path: Option<String>,
}

fn kept(row: &Row<'_>) -> rusqlite::Result<Kept> {
    Ok(Kept {
        id: row.get(0)?,
        state: named(row, 1)?,
        severity: named(row, 2)?,
        path: row.get(3)?,
    })
}

/// Puts `finding`, which holds, behind the one labelled `same`. That one may
/// stand behind another itself, may wait for its own decision, or may have
/// been rejected, and then `finding` stands on its own.
pub(super) fn join(
    tx: &Transaction<'_>,
    part: &Finished<'_>,
    (finding, same): (&str, &str),
    scope: &Scope,
) -> Result<()> {
    let found = tx
        .query_row(
            "SELECT k.id,k.state,k.severity,k.path FROM code_review_findings f
             JOIN code_review_findings k ON k.id=COALESCE(f.same_as,f.id)
             WHERE f.review=?1 AND f.number=?2",
            params![part.review, finding_number(same)],
            kept,
        )
        .optional()?;
    let missing = || Error::Invalid(format!("{same} is not a finding of this review"));
    let mut found = found.ok_or_else(missing)?;
    if found.state == FindingState::Rejected {
        return Ok(());
    }
    tx.execute(
        "UPDATE code_review_findings SET state=?2,same_as=?3 WHERE id=?1",
        params![finding, word(FindingState::Repeated)?, found.id],
    )?;
    if found.state == FindingState::NotChecked {
        // The agent of `finding` reproduced what could not be tested before.
        found.state = scope.held(found.path.as_deref());
    }
    stand_for(tx, part, &found, finding)
}

/// `finding` was rejected: the first of those behind it takes its place.
pub(super) fn release(
    tx: &Transaction<'_>,
    part: &Finished<'_>,
    finding: &str,
    scope: &Scope,
) -> Result<()> {
    let first = tx
        .query_row(
            "SELECT id,state,severity,path FROM code_review_findings
             WHERE same_as=?1 ORDER BY number LIMIT 1",
            [finding],
            kept,
        )
        .optional()?;
    let Some(mut first) = first else {
        return Ok(());
    };
    first.state = scope.held(first.path.as_deref());
    stand_for(tx, part, &first, finding)
}

/// Moves those behind `former` behind `kept`, and saves `kept` as the finding
/// that all of them are seen by, as bad as the worst of them.
fn stand_for(tx: &Transaction<'_>, part: &Finished<'_>, kept: &Kept, former: &str) -> Result<()> {
    tx.execute(
        "UPDATE code_review_findings SET same_as=?2 WHERE same_as=?1 AND id<>?2",
        [former, &kept.id],
    )?;
    let worst = worst_repeat(tx, &kept.id)?;
    let severity = worst.map_or(kept.severity, |other| kept.severity.min(other));
    // Before a fix the note only says why the finding could not be tested.
    tx.execute(
        "UPDATE code_review_findings SET state=?2,severity=?3,same_as=NULL,revision=?4,
         outcome_note=IIF(outcome IS NULL,'',outcome_note),
         outcome_note_ref=IIF(outcome IS NULL,NULL,outcome_note_ref) WHERE id=?1",
        params![kept.id, word(kept.state)?, word(severity)?, part.revision],
    )?;
    Ok(())
}

/// The severity of the worst finding behind `finding`; none when it stands for
/// itself alone.
pub(super) fn worst_repeat(tx: &Transaction<'_>, finding: &str) -> Result<Option<Severity>> {
    let mut statement =
        tx.prepare_cached("SELECT severity FROM code_review_findings WHERE same_as=?1")?;
    let rows = statement.query_map([finding], |row| named::<Severity>(row, 0))?;
    let severities = rows.collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(severities.into_iter().min())
}
