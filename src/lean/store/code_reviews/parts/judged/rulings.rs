//! The decisions of a confirm agent on the findings of its part.

use super::repeats::{join, release, worst_repeat};
use super::*;
use crate::lean::code_review::{FindingState, Severity, UPGRADE_CHECKS};
use crate::lean::content::Slice;
use crate::lean::prompts;
use crate::lean::store::code_reviews::{read::part_rows, scope_files};
use crate::lean::tasks::{DETAIL_LIMIT, bound};
use crate::lean::turn_result::{Decision, Tested};
use std::collections::HashSet;

/// A decision as the finding's row holds it.
pub(super) struct Ruling<'a> {
    decision: &'a Decision,
    reason: String,
    long: Option<Slice>,
}

/// A candidate that holds keeps no reason.
pub(super) fn ruling<'a>(decision: &'a Decision, bundle: &mut Bundle) -> Result<Ruling<'a>> {
    let reason = match decision.verdict {
        Tested::Holds => "",
        Tested::Rejected | Tested::NotChecked => decision.reason.as_str(),
    };
    let short = bound(reason, DETAIL_LIMIT);
    let long = (short != reason).then(|| bundle.add(&reason));
    Ok(Ruling {
        decision,
        reason: short,
        long: long.transpose()?,
    })
}

/// Where the findings of a review may lie to count as inside its scope.
pub(super) struct Scope(HashSet<String>);

impl Scope {
    fn of(tx: &Transaction<'_>, review: &str) -> Result<Self> {
        let parts = part_rows(tx, review)?;
        let paths = scope_files(&parts).map(|file| file.path.clone());
        Ok(Self(paths.collect()))
    }

    /// The state of a finding that holds.
    pub(super) fn held(&self, path: Option<&str>) -> FindingState {
        FindingState::open_or_outside(path.is_some_and(|path| self.0.contains(path)))
    }
}

/// Repeats are joined last, because one may name a finding that this agent
/// decides on as well.
pub(super) fn save_rulings(
    tx: &Transaction<'_>,
    part: &Finished<'_>,
    rulings: &[Ruling<'_>],
) -> Result<()> {
    let scope = Scope::of(tx, part.review)?;
    let mut repeats = Vec::new();
    for ruling in rulings {
        let finding = decide(tx, part, ruling, &scope)?;
        let same = ruling.decision.same_as.as_deref();
        repeats.extend(same.map(|same| (finding, same)));
    }
    for (finding, same) in repeats {
        join(tx, part, (&finding, same), &scope)?;
    }
    mark_upgrades(tx, part)?;
    conclude_checks(tx, part)
}

/// Marks what asks for a newer version, so that a fix takes it unless the user
/// removes the mark: up-to-date dependencies are what a security review is
/// started for.
fn mark_upgrades(tx: &Transaction<'_>, part: &Finished<'_>) -> Result<()> {
    for check in UPGRADE_CHECKS {
        tx.execute(
            "UPDATE code_review_findings SET marked=1
             WHERE review=?1 AND part=?2 AND check_id=?3 AND state=?4 AND outcome IS NULL",
            params![part.review, part.position, check, word(FindingState::Open)?],
        )?;
    }
    Ok(())
}

/// A finding that waits for its decision.
struct Undecided {
    id: String,
    severity: Severity,
    path: Option<String>,
}

fn undecided(tx: &Transaction<'_>, part: &Finished<'_>, label: &str) -> Result<Undecided> {
    let found = tx.query_row(
        "SELECT id,severity,path FROM code_review_findings
         WHERE review=?1 AND part=?2 AND state='candidate'
         AND number=CAST(substr(?3,2) AS INTEGER) AND 'F'||number=?3",
        params![part.review, part.position, label],
        |row| {
            Ok(Undecided {
                id: row.get(0)?,
                severity: named(row, 1)?,
                path: row.get(2)?,
            })
        },
    );
    let missing = || Error::Invalid(format!("{label} is not a candidate of this part"));
    found.optional()?.ok_or_else(missing)
}

/// Gives a candidate the state and the severity that testing it showed.
/// Returns the id of its row.
fn decide(
    tx: &Transaction<'_>,
    part: &Finished<'_>,
    ruling: &Ruling<'_>,
    scope: &Scope,
) -> Result<String> {
    let decision = ruling.decision;
    let found = undecided(tx, part, &decision.finding)?;
    let repeated = worst_repeat(tx, &found.id)?;
    let state = match decision.verdict {
        Tested::Rejected => FindingState::Rejected,
        // Another agent has already reproduced the same defect.
        Tested::NotChecked if repeated.is_none() => FindingState::NotChecked,
        Tested::Holds | Tested::NotChecked => scope.held(found.path.as_deref()),
    };
    let own = decision.severity.unwrap_or(found.severity);
    let severity = repeated.map_or(own, |other| own.min(other));
    let unproven = matches!(state, FindingState::Rejected | FindingState::NotChecked);
    let reason = if unproven { &ruling.reason } else { "" };
    let long = ruling.long.filter(|_| unproven);
    tx.prepare_cached(
        "UPDATE code_review_findings
         SET state=?2,severity=?3,outcome_note=?4,outcome_note_ref=?5,revision=?6 WHERE id=?1",
    )?
    .execute(params![
        found.id,
        word(state)?,
        word(severity)?,
        reason,
        part.texts.column(long)?,
        part.revision
    ])?;
    if state == FindingState::Rejected {
        release(tx, part, &found.id, scope)?;
    }
    Ok(found.id)
}

/// A check failed unless every finding it reported was rejected.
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

fn concluded(check: String, left: i64, reported: i64) -> CheckResult {
    let (status, note) = match left {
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
