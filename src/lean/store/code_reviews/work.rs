//! Who works on what in a review. An agent of a review stays while its work
//! changes, so each thing it takes up is a row: the newest row of a role says
//! what it works on now, and all of them whose findings are its own.

use super::*;
use crate::lean::code_review::{Check, Choices, Topic, Work};

/// What the agent of a role works on now, and in which review.
pub(super) struct Taken {
    pub review: String,
    pub work: Work,
}

impl Store {
    /// Notes what the agent of `role` works on from now on.
    pub(in crate::lean) fn take_up_review_work(
        &self,
        review: &str,
        role: &str,
        work: Work,
    ) -> Result<()> {
        let (part, finding) = match work {
            Work::Part(position) => (Some(position), None),
            Work::Finding(number) => (None, Some(number)),
        };
        self.db().execute(
            "INSERT INTO code_review_work(review,role,part,finding) VALUES(?1,?2,?3,?4)",
            params![review, role, part, finding],
        )?;
        Ok(())
    }

    /// The listed findings of the agent of `role`, by number: those of the parts
    /// it was the last of its kind to work on, and those it checked again.
    pub fn code_review_agent_findings(
        &self,
        review: &str,
        role: &str,
    ) -> Result<Vec<ReviewFinding>> {
        let db = self.db();
        let kind = role.split_inclusive(':').next().unwrap_or(role);
        query_rows(
            &db,
            &format!(
                "SELECT {} FROM code_review_findings
             WHERE review=?1 AND state NOT IN ('candidate','rejected','repeated')
             AND (part IN (SELECT w.part FROM code_review_work w WHERE w.review=?1 AND w.role=?2
                  AND NOT EXISTS(SELECT 1 FROM code_review_work later WHERE later.review=?1
                      AND later.part=w.part AND later.id>w.id AND later.role LIKE ?3||'%'))
               OR number IN (SELECT finding FROM code_review_work WHERE review=?1 AND role=?2))
             ORDER BY number",
                findings::columns()
            ),
            params![review, role, kind],
            findings::decode_finding,
        )
    }

    pub fn code_review_choices(&self, review: &str) -> Result<Choices> {
        let choices = self.db().query_row(
            "SELECT reviewers,trifles,inventory FROM code_reviews WHERE id=?1",
            [review],
            |row| {
                Ok(Choices {
                    reviewers: row.get(0)?,
                    trifles: row.get(1)?,
                    topic: Topic::of(&json::<Vec<Check>>(row, 2)?),
                })
            },
        );
        let missing = || Error::Invalid(format!("no code review {review}"));
        choices.optional()?.ok_or_else(missing)
    }

    /// What the review looks for stays as it is.
    pub fn set_code_review_choices(&self, review: &str, choices: Choices) -> Result<()> {
        require(
            choices.reviewers > 0,
            "a review needs at least one reviewer",
        )?;
        self.transaction(|tx| {
            bump(tx, review)?;
            tx.execute(
                "UPDATE code_reviews SET reviewers=?2,trifles=?3 WHERE id=?1",
                params![review, choices.reviewers, choices.trifles],
            )?;
            Ok(())
        })
    }
}

/// What the agent of `role` works on in the review of a session.
pub(super) fn taken(db: &Connection, conversation: &str, role: &str) -> Result<Option<Taken>> {
    let found = db.query_row(
        "SELECT w.review,w.part,w.finding FROM code_review_work w
         JOIN code_reviews r ON r.id=w.review
         WHERE r.conversation_id=?1 AND w.role=?2 ORDER BY w.id DESC LIMIT 1",
        params![conversation, role],
        |row| {
            let part: Option<u32> = row.get(1)?;
            Ok(Taken {
                review: row.get(0)?,
                work: match part {
                    Some(position) => Work::Part(position),
                    None => Work::Finding(row.get(2)?),
                },
            })
        },
    );
    Ok(found.optional()?)
}
