//! What a session is listed as working on.

use super::*;

impl Store {
    /// The latest recorded work goal, falling back to the first user request
    /// and then to the code review the session holds.
    pub fn conversation_goal(&self, conversation: &str) -> Result<String> {
        let db = self.db();
        let goal = recorded_goal(&db, conversation)?;
        if let Some(goal) = goal.filter(|goal| !goal.trim().is_empty()) {
            return Ok(goal);
        }
        if let Some(request) = self.first_request(&db, conversation)? {
            return Ok(request);
        }
        Ok(Store::review_goal(&db, conversation)?.unwrap_or_default())
    }

    fn first_request(&self, db: &Connection, conversation: &str) -> Result<Option<String>> {
        Ok(db.query_row(
            "SELECT text FROM messages WHERE conversation_id=?1 AND author='user' ORDER BY seq LIMIT 1",
            [conversation],
            |row| self.content.sql_text(row, 0),
        ).optional()?)
    }
}

/// The scope of the latest plan, else the latest scope of the session.
fn recorded_goal(db: &Connection, conversation: &str) -> Result<Option<String>> {
    let planned: Option<String> = db.query_row(
        "SELECT s.summary FROM plan_scopes b JOIN scopes s ON s.id=b.scope_id JOIN plans p ON p.id=b.plan_id WHERE p.conversation_id=?1 ORDER BY p.created_ms DESC,p.rowid DESC,b.revision DESC LIMIT 1",
        [conversation],
        |row| row.get(0),
    ).optional()?;
    if planned.is_some() {
        return Ok(planned);
    }
    Ok(db.query_row(
        "SELECT summary FROM scopes WHERE conversation_id=?1 ORDER BY created_ms DESC,rowid DESC LIMIT 1",
        [conversation],
        |row| row.get(0),
    ).optional()?)
}
