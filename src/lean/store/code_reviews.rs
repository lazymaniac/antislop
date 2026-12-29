//! The durable state of a code review: its parts, check results, findings and
//! marks. SQLite holds locations and references; long text is in the content
//! store. A change raises the review's revision by one and stamps the rows it
//! changed with it; a call that changes nothing leaves the revision alone.
use super::*;
use crate::require;
use rusqlite::{Params, Row, Transaction, types::Type};
use serde::de::DeserializeOwned;

mod create;
mod findings;
mod fixes;
mod model;
mod offers;
mod outcomes;
mod parts;
mod read;
mod rechecks;
mod restart;
mod summary;
#[cfg(test)]
mod tests;
mod texts;
mod work;

pub(in crate::lean) use fixes::NewFix;
pub use model::*;
pub(in crate::lean::store) use outcomes::advance_fix_in;
pub(in crate::lean) use outcomes::{FixEnd, FixStep};
pub use read::PartResults;
pub(in crate::lean) use read::not_reached;
pub(in crate::lean) use rechecks::Rechecked;
pub use summary::{FailingPlace, FindingCounts};

/// Raises the revision of a review and returns it. Dropping the transaction
/// without a commit takes the raise back.
fn bump(tx: &Transaction<'_>, review: &str) -> Result<i64> {
    tx.query_row(
        "UPDATE code_reviews SET revision=revision+1,updated_ms=?2 WHERE id=?1 RETURNING revision",
        params![review, now_ms()],
        |row| row.get(0),
    )
    .optional()?
    .ok_or_else(|| Error::Invalid(format!("no code review {review}")))
}

fn commit_if(
    db: &mut Connection,
    save: impl FnOnce(&Transaction<'_>) -> Result<bool>,
) -> Result<bool> {
    let tx = db.transaction()?;
    let keep = save(&tx)?;
    if keep {
        tx.commit()?;
    }
    Ok(keep)
}

impl Store {
    /// A no-op must also roll back the new revision and update timestamp.
    fn update_review(
        &self,
        review: &str,
        change: impl FnOnce(&Transaction<'_>, i64) -> Result<bool>,
    ) -> Result<()> {
        commit_if(&mut self.db(), |tx| change(tx, bump(tx, review)?)).map(drop)
    }

    /// Writes `text` to the content store and returns the reference as JSON.
    /// The caller holds `content_write` until the reference commits.
    fn write_reference(&self, text: &str) -> Result<String> {
        Ok(serde_json::to_string(&self.content.write(text)?)?)
    }

    /// The rows of a query for two texts.
    fn pairs(&self, sql: &str, values: impl Params) -> Result<Vec<(String, String)>> {
        let db = self.db();
        let mut statement = db.prepare(sql)?;
        let rows = statement.query_map(values, |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }
}

/// The word a unit enum is stored as; `None` is stored as NULL.
fn word(value: impl Serialize) -> Result<Option<String>> {
    Ok(serde_json::to_value(value)?.as_str().map(str::to_owned))
}

/// Reads a column written by [`word`].
fn named<T: DeserializeOwned>(row: &Row<'_>, column: usize) -> rusqlite::Result<T> {
    let text: Option<String> = row.get(column)?;
    converted(serde_json::from_value(Value::from(text)), column)
}

/// Reads a JSON column; NULL reads as JSON `null`.
fn json<T: DeserializeOwned>(row: &Row<'_>, column: usize) -> rusqlite::Result<T> {
    let text: Option<String> = row.get(column)?;
    let text = text.as_deref().unwrap_or("null");
    converted(serde_json::from_str(text), column)
}

fn converted<T>(value: serde_json::Result<T>, column: usize) -> rusqlite::Result<T> {
    value.map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(column, Type::Text, Box::new(error))
    })
}
