-- Additive, generation-scoped review-risk binding storage. Installed on
-- fresh and existing schema-17 databases without rewriting historical rows.
-- The binding marker and the pin payload are independent rows, both keyed
-- by task and input generation; neither cascades from the other, only from
-- the task (or, for turn bindings, the turn/task) they belong to.
CREATE TABLE IF NOT EXISTS task_review_risk_bindings(
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    generation INTEGER NOT NULL CHECK (generation >= 0),
    format TEXT NOT NULL,
    PRIMARY KEY(task_id, generation));
CREATE TABLE IF NOT EXISTS task_review_risks(
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    generation INTEGER NOT NULL CHECK (generation >= 0),
    risks TEXT NOT NULL CHECK (json_valid(risks)),
    PRIMARY KEY(task_id, generation));
CREATE TABLE IF NOT EXISTS turn_review_risk_bindings(
    turn_id TEXT PRIMARY KEY REFERENCES turns(id) ON DELETE CASCADE,
    task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    generation INTEGER NOT NULL CHECK (generation >= 0),
    format TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS idx_turn_review_risk_bindings_task_generation ON turn_review_risk_bindings(task_id, generation);
