//! Which reviews have their marked findings fixed in rounds.

use super::*;
use crate::lean::code_review::FixRounds;
use crate::lean::tasks::status;

/// A session whose review is fixed in rounds.
pub(in crate::lean) struct SessionRounds {
    pub conversation: String,
    pub rounds: FixRounds,
    /// The user asked for them while no fix ran, and none has started since.
    pub first: bool,
}

impl Store {
    /// Has the marked findings of a review fixed in rounds, or changes how. With
    /// `first` the next round is the one the user confirmed; a change leaves that.
    pub(in crate::lean) fn set_fix_rounds(
        &self,
        review: &str,
        rounds: &FixRounds,
        first: bool,
    ) -> Result<()> {
        let agents = rounds.agents.as_ref().map(serde_json::to_string);
        let agents = agents.transpose()?;
        self.transaction(|tx| {
            bump(tx, review)?;
            tx.execute(
                "INSERT INTO code_review_rounds(review,agents,accept_plans,first)
                 VALUES(?1,?2,?3,?4) ON CONFLICT(review) DO UPDATE
                 SET agents=excluded.agents,accept_plans=excluded.accept_plans",
                params![review, agents, rounds.accept_plans, first],
            )?;
            Ok(())
        })
    }

    /// Returns whether the review was fixed in rounds.
    pub(in crate::lean) fn end_fix_rounds(&self, review: &str) -> Result<bool> {
        self.transaction(|tx| {
            let sql = "DELETE FROM code_review_rounds WHERE review=?1";
            let ended = tx.execute(sql, [review])? > 0;
            if ended {
                bump(tx, review)?;
            }
            Ok(ended)
        })
    }

    /// The round that the user confirmed has started.
    pub(in crate::lean) fn note_first_round(&self, review: &str) -> Result<()> {
        let sql = "UPDATE code_review_rounds SET first=0 WHERE review=?1";
        self.db().execute(sql, [review])?;
        Ok(())
    }

    pub(in crate::lean) fn fix_rounds(&self, review: &str) -> Result<Option<FixRounds>> {
        let found = self.db().query_row(
            "SELECT agents,accept_plans FROM code_review_rounds WHERE review=?1",
            [review],
            |row| decode(row, 0),
        );
        Ok(found.optional()?)
    }

    pub(in crate::lean) fn sessions_in_fix_rounds(&self) -> Result<Vec<SessionRounds>> {
        self.db().query_rows(
            "SELECT r.conversation_id,x.first,x.agents,x.accept_plans FROM code_review_rounds x
             JOIN code_reviews r ON r.id=x.review ORDER BY r.created_ms",
            [],
            |row| {
                Ok(SessionRounds {
                    conversation: row.get(0)?,
                    first: row.get(1)?,
                    rounds: decode(row, 2)?,
                })
            },
        )
    }

    /// The plan of the session that waits to be accepted.
    pub(in crate::lean) fn proposed_plan(&self, conversation: &str) -> Result<Option<String>> {
        let plan = self.db().query_value(
            "SELECT plan_id FROM tasks WHERE conversation_id=?1 AND status=?2
             ORDER BY created_ms DESC,rowid DESC LIMIT 1",
            params![conversation, status::PROPOSED],
        );
        Ok(plan.optional()?)
    }
}

fn decode(row: &Row<'_>, at: usize) -> rusqlite::Result<FixRounds> {
    let agents: Option<String> = row.get(at)?;
    let agents = agents.map(|_| json(row, at)).transpose()?;
    Ok(FixRounds {
        agents,
        accept_plans: row.get(at + 1)?,
    })
}
