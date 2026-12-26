use super::*;
use crate::lean::store::mail_and_events::plan_events::{
    AUDIT_RECORDED, CODE_REVIEW_RECORDED, PROPOSAL_UNPUBLISHED, QUEUED_AUDIT_RECORDED,
};

struct CompletedAssignment {
    assignment: WorkflowAssignment,
    turn: String,
    floor: i64,
    conversation: String,
}

pub(super) fn record_completed_workflow_assignments(tx: &Transaction<'_>) -> Result<()> {
    for completed in completed_assignments(tx)? {
        let CompletedAssignment {
            assignment, turn, ..
        } = &completed;
        let (owner_kind, owner_id) = (&assignment.owner_kind, &assignment.owner_id);
        if Store::cancellation_exists_tx(tx, owner_kind, owner_id)?
            || Store::cancellation_exists_tx(tx, "turn", turn)?
        {
            continue;
        }
        if assignment_applied(tx, &completed)? {
            settle_applied(tx, owner_kind, turn)?;
            continue;
        }
        let details = turn_details(tx, turn)?;
        insert_interruption_claim(
            tx,
            details.claim(turn, owner_kind, owner_id, Some(assignment)),
        )?;
    }
    Ok(())
}

fn completed_assignments(tx: &Transaction<'_>) -> Result<Vec<CompletedAssignment>> {
    let mut statement = tx.prepare(
        "SELECT a.owner_kind,a.owner_id,a.payload,a.request_key,a.binding,a.turn_id,a.event_floor,
                t.conversation_id
         FROM turn_assignments a JOIN turns t ON t.id=a.turn_id
         WHERE t.status='done'
               -- The result of a turn that parked is applied by its continuation.
               AND NOT EXISTS(SELECT 1 FROM parked_turns p WHERE p.turn_id=t.id)
           AND a.owner_kind IN ('proposal','audit','queued_review','queued_audit','code_review','manual_review','repair')",
    )?;
    Ok(statement
        .query_map([], |row| {
            Ok(CompletedAssignment {
                assignment: decode_assignment(row)?,
                turn: row.get(5)?,
                floor: row.get(6)?,
                conversation: row.get(7)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?)
}

fn assignment_applied(tx: &Transaction<'_>, completed: &CompletedAssignment) -> Result<bool> {
    let CompletedAssignment {
        assignment,
        turn,
        floor,
        conversation,
    } = completed;
    let owner = &assignment.owner_id;
    let holds =
        |sql: &str, values: &[&dyn ToSql]| tx.query_row(sql, values, |row| row.get::<_, bool>(0));
    Ok(match assignment.owner_kind.as_str() {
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
    deliver_assignment_requests(tx, turn)?;
    if [
        "queued_review",
        "queued_audit",
        "code_review",
        "manual_review",
    ]
    .contains(&owner_kind)
    {
        settle_claims(tx, "origin_turn_id=?2 AND disposition='pending'", &[&turn])?;
    }
    Ok(())
}
