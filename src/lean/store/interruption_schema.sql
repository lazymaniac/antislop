CREATE TABLE IF NOT EXISTS native_processes(
    pid INTEGER PRIMARY KEY,
    started_ms INTEGER NOT NULL,
    provider TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS workflow_cancellations(
    owner_kind TEXT NOT NULL,
    owner_id TEXT NOT NULL,
    conversation_id TEXT NOT NULL,
    created_ms INTEGER NOT NULL,
    PRIMARY KEY(owner_kind, owner_id)
);
-- owner_kind, and what owner_id names, in turn_assignments,
-- interruption_claims and workflow_cancellations:
--   turn           turns.id (claims and cancellations only)
--   task, repair,
--   code_review    tasks.id of the worked, repaired or reviewed task
--   proposal,audit plan id
--   revision_job   plan_revision_jobs.id
--   queued_review,
--   queued_audit   plan id, or the conversation id when there is no plan
-- event_floor is the last event before the assignment: only a later audit or
-- code_review event settles it.
CREATE TABLE IF NOT EXISTS turn_assignments(
    turn_id TEXT PRIMARY KEY REFERENCES turns(id),
    owner_kind TEXT NOT NULL,
    owner_id TEXT NOT NULL,
    payload TEXT,
    request_key TEXT,
    binding TEXT,
    event_floor INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS interruption_claims(
    id TEXT PRIMARY KEY,
    claim_key TEXT NOT NULL UNIQUE,
    owner_kind TEXT NOT NULL,
    owner_id TEXT NOT NULL,
    origin_turn_id TEXT,
    conversation_id TEXT NOT NULL,
    plan_id TEXT,
    task_id TEXT,
    round INTEGER,
    generation INTEGER,
    role TEXT,
    upto_message INTEGER,
    run_context_id TEXT,
    checkpoint_ref TEXT,
    payload TEXT,
    request_key TEXT,
    binding TEXT,
    pid INTEGER,
    process_started_ms INTEGER,
    provider TEXT,
    disposition TEXT NOT NULL CHECK(disposition IN ('pending','successor','settled')),
    successor_turn_id TEXT,
    created_ms INTEGER NOT NULL,
    settled_ms INTEGER
);
CREATE INDEX IF NOT EXISTS interruption_claims_pending
    ON interruption_claims(conversation_id, disposition);
CREATE INDEX IF NOT EXISTS interruption_claims_origin
    ON interruption_claims(origin_turn_id, disposition);
CREATE INDEX IF NOT EXISTS interruption_claims_owner
    ON interruption_claims(owner_kind, owner_id, disposition);
