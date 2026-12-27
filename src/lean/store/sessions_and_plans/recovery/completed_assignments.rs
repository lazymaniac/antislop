use super::*;
use crate::lean::store::mail_and_events::plan_events::{
    AUDIT_RECORDED, CODE_REVIEW_RECORDED, PROPOSAL_UNPUBLISHED, QUEUED_AUDIT_RECORDED,
};

// Closes, unexamined, what no later turn state can make recoverable. An
// interrupted turn that committed a result can still be completed.
pub(in crate::lean::store) const CLOSE_UNEXAMINED: &str = "UPDATE turn_assignments SET closed=1
     WHERE closed=0 AND EXISTS(SELECT 1 FROM turns t
         WHERE t.id=turn_assignments.turn_id AND t.status NOT IN ('running','parked')
           AND (turn_assignments.owner_kind IN ('task','revision_job')
               -- The result of a turn that parked is applied by its continuation.
               OR EXISTS(SELECT 1 FROM parked_turns p WHERE p.turn_id=t.id)
               OR t.status<>'done' AND NOT (t.status='interrupted'
                   AND EXISTS(SELECT 1 FROM agent_results r WHERE r.turn_id=t.id))))";

pub(in crate::lean::store) const OPEN_ASSIGNMENTS: &str =
    "SELECT a.owner_kind,a.owner_id,a.turn_id,a.event_floor,t.conversation_id
     FROM turn_assignments a JOIN turns t ON t.id=a.turn_id
     WHERE a.closed=0 AND t.status='done'";

struct CompletedAssignment {
    owner_kind: String,
    owner_id: String,
    turn: String,
    floor: i64,
    conversation: String,
}

pub(super) fn record_completed_workflow_assignments(tx: &Transaction<'_>) -> Result<()> {
    tx.execute(CLOSE_UNEXAMINED, [])?;
    for completed in open_assignments(tx)? {
        if !recover_assignment(tx, &completed)? {
            tx.execute(
                "UPDATE turn_assignments SET closed=1 WHERE turn_id=?1",
                [&completed.turn],
            )?;
        }
    }
    Ok(())
}

/// True while a later pass still has to check the assignment.
fn recover_assignment(tx: &Transaction<'_>, completed: &CompletedAssignment) -> Result<bool> {
    let CompletedAssignment {
        owner_kind,
        owner_id,
        turn,
        ..
    } = completed;
    if Store::cancellation_exists_tx(tx, owner_kind, owner_id)?
        || Store::cancellation_exists_tx(tx, "turn", turn)?
    {
        return Ok(false);
    }
    if assignment_applied(tx, completed)? {
        settle_applied(tx, owner_kind, turn)?;
        return Ok(false);
    }
    claim_completed(tx, completed)
}

/// Claims the result once. An unsettled claim needs a later pass, which settles
/// it if the result was applied in the meantime.
fn claim_completed(tx: &Transaction<'_>, completed: &CompletedAssignment) -> Result<bool> {
    let CompletedAssignment {
        owner_kind,
        owner_id,
        turn,
        ..
    } = completed;
    let key = interruption_key(owner_kind, owner_id, Some(turn));
    if let Some(settled) = claim_settled(tx, &key)? {
        return Ok(!settled);
    }
    let assignment = assignment_of(tx, turn)?;
    let details = turn_details(tx, turn)?;
    let claim = details.claim(turn, owner_kind, owner_id, assignment.as_ref());
    insert_interruption_claim(tx, claim)?;
    Ok(true)
}

fn claim_settled(tx: &Transaction<'_>, key: &str) -> Result<Option<bool>> {
    Ok(tx
        .query_row(
            "SELECT disposition='settled' FROM interruption_claims WHERE claim_key=?1",
            [key],
            |row| row.get(0),
        )
        .optional()?)
}

fn open_assignments(tx: &Transaction<'_>) -> Result<Vec<CompletedAssignment>> {
    let mut statement = tx.prepare(OPEN_ASSIGNMENTS)?;
    Ok(statement
        .query_map([], |row| {
            Ok(CompletedAssignment {
                owner_kind: row.get(0)?,
                owner_id: row.get(1)?,
                turn: row.get(2)?,
                floor: row.get(3)?,
                conversation: row.get(4)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?)
}

fn assignment_applied(tx: &Transaction<'_>, completed: &CompletedAssignment) -> Result<bool> {
    let CompletedAssignment {
        owner_kind,
        owner_id: owner,
        turn,
        floor,
        conversation,
    } = completed;
    let holds =
        |sql: &str, values: &[&dyn ToSql]| tx.query_row(sql, values, |row| row.get::<_, bool>(0));
    Ok(match owner_kind.as_str() {
        "proposal" => !holds(PROPOSAL_UNPUBLISHED, params![conversation, owner])?,
        "audit" => holds(AUDIT_RECORDED, params![conversation, owner, floor])?,
        "queued_audit" => holds(QUEUED_AUDIT_RECORDED, params![conversation, owner, floor])?,
        "code_review" => holds(
            CODE_REVIEW_RECORDED,
            params![conversation, owner, floor, turn],
        )?,
        "manual_review" => !manual_review_unapplied(tx, owner, turn, *floor)?,
        "queued_review" => true,
        _ => repair_persisted(tx, owner, turn)?,
    })
}

fn settle_applied(tx: &Transaction<'_>, owner_kind: &str, turn: &str) -> Result<()> {
    if matches!(owner_kind, "queued_review" | "queued_audit") {
        deliver_assignment_requests(tx, turn)?;
    }
    if matches!(
        owner_kind,
        "queued_review" | "queued_audit" | "code_review" | "manual_review"
    ) {
        settle_claims(tx, "origin_turn_id=?2 AND disposition='pending'", &[&turn])?;
    }
    Ok(())
}
