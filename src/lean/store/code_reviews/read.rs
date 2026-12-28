use super::*;
use crate::lean::code_review::{CheckResult, CheckStatus, Choices, Scope, Skipped, fold};
use crate::lean::tasks::{DETAIL_LIMIT, bound};
use std::collections::BTreeMap;

impl Store {
    /// The review of a session with its parts and one result per check.
    pub fn code_review(&self, conversation: &str) -> Result<Option<CodeReview>> {
        let db = self.db();
        let Some(mut review) = review_row(&db, conversation)? else {
            return Ok(None);
        };
        review.parts = part_rows(&db, &review.id)?;
        review.results = folded_results(&db, &review.id, &review.parts)?;
        review.unanswered = rechecks::repeatable_rechecks(&db, &review.id)?;
        Ok(Some(review))
    }

    /// The results of a review as its parts saved them, not yet joined.
    pub fn code_review_part_results(&self, review: &str) -> Result<PartResults> {
        saved_results(&self.db(), review)
    }

    pub fn review_head(&self, review: &str) -> Result<ReviewHead> {
        let db = self.db();
        let head = db.query_row(
            "SELECT conversation_id,state,revision FROM code_reviews WHERE id=?1",
            [review],
            |row| {
                Ok(ReviewHead {
                    conversation: row.get(0)?,
                    state: named(row, 1)?,
                    revision: row.get::<_, i64>(2)? as u64,
                })
            },
        );
        let missing = || Error::Invalid(format!("no code review {review}"));
        head.optional()?.ok_or_else(missing)
    }

    /// The goal of a session that holds a review. Takes the locked connection.
    pub(in crate::lean::store) fn review_goal(
        db: &Connection,
        conversation: &str,
    ) -> Result<Option<String>> {
        let scope: Option<Scope> = db
            .query_row(
                "SELECT scope FROM code_reviews WHERE conversation_id=?1",
                [conversation],
                |row| json(row, 0),
            )
            .optional()?;
        Ok(scope.map(|scope| format!("Code review: {scope}")))
    }

    /// Up to `limit` skipped files whose path sorts after `after`; start with "".
    pub fn code_review_skipped(
        &self,
        review: &str,
        after: &str,
        limit: usize,
    ) -> Result<Vec<Skipped>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT path,reason,unreadable FROM code_review_skipped
             WHERE review=?1 AND path>?2 ORDER BY path LIMIT ?3",
        )?;
        let rows = statement.query_map(params![review, after, limit as i64], |row| {
            Ok(Skipped {
                path: row.get(0)?,
                reason: row.get(1)?,
                unreadable: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}

fn review_row(db: &Connection, conversation: &str) -> Result<Option<CodeReview>> {
    Ok(db
        .query_row(
            "SELECT id,conversation_id,scope,snapshot,base,state,reason,inventory,limits,revision,created_ms,updated_ms,
             EXISTS(SELECT 1 FROM pauses p WHERE p.conversation_id=code_reviews.conversation_id),
             reviewers,trifles
             FROM code_reviews WHERE conversation_id=?1",
            [conversation],
            decode_review,
        )
        .optional()?)
}

fn decode_review(row: &Row<'_>) -> rusqlite::Result<CodeReview> {
    Ok(CodeReview {
        id: row.get(0)?,
        conversation: row.get(1)?,
        scope: json(row, 2)?,
        snapshot: row.get(3)?,
        base: row.get(4)?,
        state: named(row, 5)?,
        reason: row.get(6)?,
        inventory: json(row, 7)?,
        limits: json(row, 8)?,
        choices: Choices {
            reviewers: row.get(13)?,
            trifles: row.get(14)?,
        },
        revision: row.get::<_, i64>(9)? as u64,
        created_ms: row.get(10)?,
        updated_ms: row.get(11)?,
        paused: row.get(12)?,
        parts: Vec::new(),
        results: Vec::new(),
        unanswered: Vec::new(),
    })
}

pub(super) fn part_rows(db: &Connection, review: &str) -> Result<Vec<ReviewPart>> {
    let mut statement = db.prepare(
        "SELECT position,kind,files,checks,state,turn_id,reason,content_ref,revision,reviewer
         FROM code_review_parts WHERE review=?1 ORDER BY position",
    )?;
    let rows = statement.query_map([review], decode_part)?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

fn decode_part(row: &Row<'_>) -> rusqlite::Result<ReviewPart> {
    Ok(ReviewPart {
        position: row.get(0)?,
        kind: named(row, 1)?,
        files: json(row, 2)?,
        checks: json(row, 3)?,
        state: named(row, 4)?,
        turn: row.get(5)?,
        reason: row.get(6)?,
        text: json(row, 7)?,
        revision: row.get::<_, i64>(8)? as u64,
        reviewer: json(row, 9)?,
    })
}

/// One result per check over every part that lists it. A part that saved no
/// result for a check has not reached it, whatever the part's state; the
/// part's reason says why.
fn folded_results(db: &Connection, review: &str, parts: &[ReviewPart]) -> Result<Vec<CheckResult>> {
    let mut results = saved_results(db, review)?;
    for part in parts {
        for check in &part.checks {
            let listed = (check.clone(), part.position);
            results
                .entry(listed)
                .or_insert_with(|| not_reached(check, part.reason.as_deref()));
        }
    }
    let results: Vec<_> = results.into_values().collect();
    let checks = results.chunk_by(|left, right| left.check == right.check);
    Ok(checks.filter_map(fold).collect())
}

/// What each part saved for a check, by check and position of the part.
pub type PartResults = BTreeMap<(String, u32), CheckResult>;

/// The saved results, ordered by check and then part.
fn saved_results(db: &Connection, review: &str) -> Result<PartResults> {
    let mut statement =
        db.prepare("SELECT check_id,status,note,part FROM code_review_results WHERE review=?1")?;
    let rows = statement.query_map([review], |row| {
        let result = CheckResult {
            check: row.get(0)?,
            status: named(row, 1)?,
            note: row.get(2)?,
        };
        Ok(((result.check.clone(), row.get(3)?), result))
    })?;
    Ok(rows.collect::<std::result::Result<_, _>>()?)
}

/// A check that a part has no result for.
pub(in crate::lean) fn not_reached(check: &str, reason: Option<&str>) -> CheckResult {
    CheckResult {
        check: check.to_owned(),
        status: CheckStatus::NotReached,
        note: bound(reason.unwrap_or_default(), DETAIL_LIMIT),
    }
}
