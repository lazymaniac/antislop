use super::*;
use crate::lean::code_review::DEFAULT_REVIEWERS;
use crate::lean::prompts;

const BASE_TABLE_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS conversations(
               id TEXT PRIMARY KEY, project TEXT NOT NULL, created_ms INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS session_workflow(
               conversation_id TEXT PRIMARY KEY REFERENCES conversations(id),
               phase TEXT NOT NULL, summary TEXT NOT NULL DEFAULT '', upto_message INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE IF NOT EXISTS messages(
               seq INTEGER PRIMARY KEY AUTOINCREMENT,
               conversation_id TEXT NOT NULL REFERENCES conversations(id),
               author TEXT NOT NULL, text TEXT NOT NULL, created_ms INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS message_images(
               message_seq INTEGER NOT NULL REFERENCES messages(seq) ON DELETE CASCADE,
               image_id TEXT NOT NULL, mime_type TEXT NOT NULL, bytes INTEGER NOT NULL,
               name TEXT NOT NULL, PRIMARY KEY(message_seq,image_id));
             CREATE TABLE IF NOT EXISTS turns(
               id TEXT PRIMARY KEY,
               conversation_id TEXT NOT NULL REFERENCES conversations(id),
               plan_id TEXT,
               role TEXT NOT NULL, provider TEXT NOT NULL, session_id TEXT,
               status TEXT NOT NULL, error TEXT, upto_message INTEGER NOT NULL,
               started_ms INTEGER NOT NULL, finished_ms INTEGER, pid INTEGER);
             CREATE TABLE IF NOT EXISTS events(
               seq INTEGER PRIMARY KEY AUTOINCREMENT,
               conversation_id TEXT REFERENCES conversations(id),
               turn_id TEXT, plan_id TEXT, kind TEXT NOT NULL, payload TEXT NOT NULL,
               created_ms INTEGER NOT NULL DEFAULT 0);
             CREATE INDEX IF NOT EXISTS messages_by_conversation ON messages(conversation_id, seq);
             CREATE INDEX IF NOT EXISTS turns_by_conversation ON turns(conversation_id, role, started_ms);
             CREATE INDEX IF NOT EXISTS events_by_conversation ON events(conversation_id, seq);
             CREATE TABLE IF NOT EXISTS tasks(
                id TEXT PRIMARY KEY,
                conversation_id TEXT NOT NULL REFERENCES conversations(id),
                plan_id TEXT NOT NULL, position INTEGER NOT NULL, spec TEXT NOT NULL,
                status TEXT NOT NULL, round INTEGER NOT NULL DEFAULT 0,
                report TEXT, verdict TEXT, base TEXT, result TEXT, feedback TEXT,
                created_ms INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS tasks_by_plan ON tasks(conversation_id, plan_id, position);
             CREATE INDEX IF NOT EXISTS tasks_by_plan_position ON tasks(plan_id, position);
             CREATE TABLE IF NOT EXISTS mail(
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               conversation_id TEXT NOT NULL REFERENCES conversations(id),
               sender TEXT NOT NULL, recipient TEXT NOT NULL, kind TEXT NOT NULL,
               text TEXT NOT NULL, created_ms INTEGER NOT NULL,
               delivered_turn TEXT, delivered_ms INTEGER);
             CREATE INDEX IF NOT EXISTS mail_by_recipient
               ON mail(conversation_id, recipient, delivered_turn);
             CREATE TABLE IF NOT EXISTS comments(
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               conversation_id TEXT NOT NULL REFERENCES conversations(id),
               plan_id TEXT, target TEXT NOT NULL, label TEXT NOT NULL, text TEXT NOT NULL,
               status TEXT NOT NULL, message INTEGER NOT NULL,
               created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS comment_operations(
               conversation_id TEXT NOT NULL REFERENCES conversations(id),
               operation_id TEXT NOT NULL,
               comment_id INTEGER NOT NULL REFERENCES comments(id) ON DELETE CASCADE,
               PRIMARY KEY(conversation_id, operation_id), UNIQUE(comment_id));
             CREATE TABLE IF NOT EXISTS checks(
               task_id TEXT NOT NULL, round INTEGER NOT NULL, check_id TEXT NOT NULL,
               state TEXT NOT NULL, status TEXT, note TEXT NOT NULL DEFAULT '',
               updated_ms INTEGER NOT NULL,
               PRIMARY KEY(task_id, round, check_id));
             CREATE TABLE IF NOT EXISTS pauses(
               conversation_id TEXT PRIMARY KEY REFERENCES conversations(id));
             CREATE TABLE project_identities(
               project TEXT PRIMARY KEY,
               identity TEXT NOT NULL);";

const PLAN_TABLE_SCHEMA: &str = "CREATE TABLE IF NOT EXISTS plans(
               id TEXT PRIMARY KEY,
               conversation_id TEXT NOT NULL REFERENCES conversations(id),
               created_ms INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS plans_by_conversation ON plans(conversation_id, created_ms);
             CREATE INDEX IF NOT EXISTS events_by_plan ON events(conversation_id, plan_id, seq);
             CREATE INDEX IF NOT EXISTS turns_by_plan ON turns(conversation_id, plan_id, started_ms);
             ";

pub(super) fn initialize_base_tables(transaction: &rusqlite::Transaction<'_>) -> Result<()> {
    transaction.execute_batch(BASE_TABLE_SCHEMA)?;
    Ok(())
}

pub(super) fn initialize_plan_tables(transaction: &rusqlite::Transaction<'_>) -> Result<()> {
    transaction.execute_batch(PLAN_TABLE_SCHEMA)?;
    Ok(())
}

/// Creates the recovery tables and adds what a database from before lacks.
pub(super) fn initialize_recovery_tables(connection: &Connection) -> Result<()> {
    connection.execute_batch(include_str!("../interruption_schema.sql"))?;
    add_missing_column(connection, "turns", "recovery_origin", "TEXT")?;
    let closed = "INTEGER NOT NULL DEFAULT 0";
    add_missing_column(connection, "turn_assignments", "closed", closed)?;
    // Not in the schema file: an older table has this column only from here on.
    connection.execute(
        "CREATE INDEX IF NOT EXISTS turn_assignments_open
             ON turn_assignments(turn_id) WHERE closed=0",
        [],
    )?;
    Ok(())
}

/// Adds the finding that a repeated one stands behind.
pub(super) fn add_repeated_findings(connection: &Connection) -> Result<()> {
    let kept = "TEXT REFERENCES code_review_findings(id) ON DELETE CASCADE";
    add_missing_column(connection, "code_review_findings", "same_as", kept)?;
    connection.execute(
        "CREATE INDEX IF NOT EXISTS code_review_findings_by_kept
             ON code_review_findings(same_as)",
        [],
    )?;
    Ok(())
}

/// Adds what the user chose for a review. One from before reported every trifle.
pub(super) fn add_review_choices(connection: &Connection) -> Result<()> {
    let reviewers = format!("INTEGER NOT NULL DEFAULT {DEFAULT_REVIEWERS}");
    add_missing_column(connection, "code_reviews", "reviewers", &reviewers)?;
    let trifles = "INTEGER NOT NULL DEFAULT 1";
    add_missing_column(connection, "code_reviews", "trifles", trifles)
}

/// Adds which event began a fix. One from before had a session of its own, so
/// that session records the only one, and its findings name the session.
pub(super) fn add_fix_starts(connection: &Connection) -> Result<()> {
    if has_column(connection, "code_review_fixes", "started")? {
        return Ok(());
    }
    connection.execute_batch(
        "ALTER TABLE code_review_fixes ADD COLUMN started INTEGER;
         UPDATE code_review_fixes SET started=(SELECT MAX(seq) FROM events e
           WHERE e.conversation_id=code_review_fixes.conversation_id
             AND e.kind='code_review_fix_started');",
    )?;
    connection.execute(
        "UPDATE code_review_findings SET outcome_note=?1
         WHERE outcome='left' AND outcome_note='the fix session was cancelled'",
        [prompts::FIX_CANCELLED],
    )?;
    Ok(())
}

fn add_missing_column(
    connection: &Connection,
    table: &str,
    column: &str,
    definition: &str,
) -> Result<()> {
    if !has_column(connection, table, column)? {
        let alter = format!("ALTER TABLE {table} ADD COLUMN {column} {definition}");
        connection.execute(&alter, [])?;
    }
    Ok(())
}

fn has_column(connection: &Connection, table: &str, column: &str) -> Result<bool> {
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
        [table, column],
        |row| row.get(0),
    )?)
}

pub(super) fn widen_approval_modes(migration: &rusqlite::Transaction<'_>) -> Result<()> {
    let schema: String = migration.query_row(
        "SELECT sql FROM sqlite_schema WHERE name='approval_modes' AND type='table'",
        [],
        |row| row.get(0),
    )?;
    if !schema.contains("'automatic'") {
        // SQLite cannot widen an existing CHECK constraint in place.
        migration.execute_batch(
            "ALTER TABLE approval_modes RENAME TO previous_approval_modes;
             CREATE TABLE approval_modes(
               conversation_id TEXT PRIMARY KEY REFERENCES conversations(id),
               mode TEXT NOT NULL CHECK(mode IN ('supervised','autonomous','automatic')));
             INSERT INTO approval_modes SELECT conversation_id,mode FROM previous_approval_modes;
             DROP TABLE previous_approval_modes;",
        )?;
    }
    Ok(())
}
