use super::recovery::settle_claims;
use super::*;
use rusqlite::{Connection, ToSql};

impl Store {
    pub(in crate::lean) fn settle_task_interruptions(&self, task: &str) -> Result<()> {
        settle_task_claims(&self.db(), "?2", &[&task], true)
    }

    /// The claims of the task's attempts; its held reviews stay.
    pub(in crate::lean) fn settle_attempt_interruptions(&self, task: &str) -> Result<()> {
        settle_task_claims(&self.db(), "?2", &[&task], false)
    }

    pub(in crate::lean) fn advance_task_generation(db: &Connection, task: &str) -> Result<()> {
        db.execute(
            "UPDATE task_inputs SET generation=generation+1 WHERE task_id=?1",
            [task],
        )?;
        settle_task_claims(db, "?2", &[&task], false)
    }
}

pub(super) fn settle_replaced_plan_claims(
    db: &Connection,
    conversation: &str,
    replacement: &str,
) -> Result<()> {
    let tasks = "SELECT id FROM tasks WHERE conversation_id=?2 AND plan_id<>?3";
    settle_task_claims(db, tasks, &[&conversation, &replacement], false)?;
    settle_claims(
        db,
        "conversation_id=?2 AND disposition='pending' AND (owner_kind='audit' AND owner_id<>?3
           OR origin_turn_id IN (SELECT origin_turn_id FROM interruption_claims
              WHERE conversation_id=?2 AND owner_kind='audit' AND owner_id<>?3))",
        &[&conversation, &replacement],
    )?;
    Ok(())
}

fn settle_task_claims(
    db: &Connection,
    task_ids_sql: &str,
    values: &[&dyn ToSql],
    include_reviews: bool,
) -> Result<()> {
    let (owners, kept) = if include_reviews {
        ("'task','repair','code_review'", "")
    } else {
        (
            "'task','repair'",
            "AND owner_kind IN ('task','repair','turn') AND (origin_turn_id IS NULL
               OR origin_turn_id NOT IN (SELECT origin_turn_id FROM interruption_claims
                  WHERE owner_kind IN ('code_review','manual_review')
                    AND origin_turn_id IS NOT NULL))",
        )
    };
    let condition = format!(
        "disposition='pending' AND (task_id IN ({task_ids_sql})
           OR owner_kind IN ({owners}) AND owner_id IN ({task_ids_sql})
           OR origin_turn_id IN (SELECT origin_turn_id FROM interruption_claims
              WHERE owner_kind IN ({owners}) AND owner_id IN ({task_ids_sql}))) {kept}"
    );
    settle_claims(db, &condition, values)?;
    Ok(())
}
