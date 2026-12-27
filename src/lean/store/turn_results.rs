//! The result a turn ended with, saved once.
use super::agent_exchange::turn_result_tx;
use super::provider_blocks::refuse_switched_turn_tx;
use super::*;
use crate::lean::turn_result::TurnResult;
use crate::require;
use rusqlite::Transaction;

impl Store {
    pub(in crate::lean) fn save_turn_result(&self, turn: &str, result: &TurnResult) -> Result<()> {
        self.save_turn_result_with_evidence(turn, result, &[])
    }

    pub(in crate::lean) fn save_turn_result_with_evidence(
        &self,
        turn: &str,
        result: &TurnResult,
        evidence: &[EvidenceReference],
    ) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        keep_first_result(&tx, turn, result)?;
        if turn_interrupted(&tx, turn)? {
            return Ok(());
        }
        for reference in evidence {
            tx.execute(
                "INSERT OR IGNORE INTO result_evidence(turn_id,evidence_id) VALUES(?1,?2)",
                params![turn, reference.id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}

/// Saves the result of `turn` and says whether it is new; a repeat must be
/// the same result. A turn that was interrupted gets no new one.
pub(super) fn keep_first_result(
    tx: &Transaction<'_>,
    turn: &str,
    result: &TurnResult,
) -> Result<bool> {
    refuse_switched_turn_tx(tx, turn)?;
    let encoded = serde_json::to_string(result)?;
    let previous = turn_result_tx(tx, turn)?;
    require(
        previous.as_ref() == Some(&encoded) || !turn_interrupted(tx, turn)?,
        "turn was interrupted; its result was not recorded",
    )?;
    if let Some(previous) = previous {
        require(previous == encoded, "turn already has a different result")?;
        return Ok(false);
    }
    // Its history event and handoff must commit with the result.
    require(
        !matches!(result, TurnResult::Reframing { .. }),
        "a reframing is saved only through record_interview_reframing",
    )?;
    tx.execute(
        "INSERT INTO agent_results(turn_id,result) VALUES(?1,?2)",
        params![turn, encoded],
    )?;
    Ok(true)
}
