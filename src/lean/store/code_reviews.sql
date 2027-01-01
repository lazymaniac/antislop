-- Additive code-review state, installed on fresh and existing schema-17
-- databases. Rows hold locations and references; long text is in the content
-- store. Everything cascades from the conversation that holds the review.
CREATE TABLE IF NOT EXISTS code_reviews(
    id TEXT PRIMARY KEY,
    conversation_id TEXT NOT NULL UNIQUE REFERENCES conversations(id) ON DELETE CASCADE,
    scope TEXT NOT NULL CHECK (json_valid(scope)),
    snapshot TEXT NOT NULL,
    base TEXT,
    state TEXT NOT NULL CHECK (state IN ('running','stopped','interrupted','complete')),
    reason TEXT,
    inventory TEXT NOT NULL CHECK (json_valid(inventory)),
    limits TEXT NOT NULL CHECK (json_valid(limits)),
    revision INTEGER NOT NULL,
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS code_review_skipped(
    review TEXT NOT NULL REFERENCES code_reviews(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    reason TEXT NOT NULL,
    unreadable INTEGER NOT NULL,
    PRIMARY KEY(review, path));
CREATE TABLE IF NOT EXISTS code_review_parts(
    review TEXT NOT NULL REFERENCES code_reviews(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('size','command','gate','judged','summary')),
    files TEXT NOT NULL CHECK (json_valid(files)),
    checks TEXT NOT NULL CHECK (json_valid(checks)),
    reviewer TEXT CHECK (reviewer IS NULL OR json_valid(reviewer)),
    state TEXT NOT NULL CHECK (state IN ('pending','running','done','failed','interrupted')),
    turn_id TEXT,
    reason TEXT,
    content_ref TEXT CHECK (content_ref IS NULL OR json_valid(content_ref)),
    revision INTEGER NOT NULL,
    PRIMARY KEY(review, position));
-- What each agent of a review took up, in order: a part, or a finding to check
-- again after its fix.
CREATE TABLE IF NOT EXISTS code_review_work(
    id INTEGER PRIMARY KEY,
    review TEXT NOT NULL REFERENCES code_reviews(id) ON DELETE CASCADE,
    role TEXT NOT NULL,
    part INTEGER,
    finding INTEGER,
    CHECK ((part IS NULL)<>(finding IS NULL)));
CREATE INDEX IF NOT EXISTS code_review_work_by_role ON code_review_work(review, role, id);
CREATE INDEX IF NOT EXISTS code_review_work_by_part ON code_review_work(review, part, id);
CREATE TABLE IF NOT EXISTS code_review_results(
    review TEXT NOT NULL,
    part INTEGER NOT NULL,
    check_id TEXT NOT NULL,
    status TEXT NOT NULL,
    note TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY(review, part, check_id),
    FOREIGN KEY(review, part) REFERENCES code_review_parts(review, position) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS code_review_findings(
    id TEXT PRIMARY KEY,
    review TEXT NOT NULL REFERENCES code_reviews(id) ON DELETE CASCADE,
    number INTEGER NOT NULL,
    part INTEGER NOT NULL,
    check_id TEXT NOT NULL,
    origin TEXT NOT NULL,
    severity TEXT NOT NULL,
    state TEXT NOT NULL,
    path TEXT,
    line INTEGER,
    end_line INTEGER,
    function_name TEXT,
    problem TEXT NOT NULL,
    content_ref TEXT CHECK (content_ref IS NULL OR json_valid(content_ref)),
    marked INTEGER NOT NULL DEFAULT 0,
    outcome TEXT,
    -- What a fix reported; a rejected finding holds why it was rejected.
    outcome_note TEXT NOT NULL DEFAULT '',
    outcome_note_ref TEXT CHECK (outcome_note_ref IS NULL OR json_valid(outcome_note_ref)),
    revision INTEGER NOT NULL,
    UNIQUE(review, number),
    FOREIGN KEY(review, part) REFERENCES code_review_parts(review, position) ON DELETE CASCADE);
CREATE INDEX IF NOT EXISTS code_review_findings_by_revision
    ON code_review_findings(review, revision, number);
CREATE INDEX IF NOT EXISTS code_review_findings_by_part
    ON code_review_findings(review, part);
-- Which session fixes a finding; the newest row of a finding names its fix. A
-- session can run several fixes, one after another; `started` is the event that
-- began this one.
CREATE TABLE IF NOT EXISTS code_review_fixes(
    review TEXT NOT NULL REFERENCES code_reviews(id) ON DELETE CASCADE,
    finding TEXT NOT NULL REFERENCES code_review_findings(id) ON DELETE CASCADE,
    conversation_id TEXT REFERENCES conversations(id) ON DELETE SET NULL,
    created_ms INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS code_review_fixes_by_finding ON code_review_fixes(finding);
CREATE INDEX IF NOT EXISTS code_review_fixes_by_conversation
    ON code_review_fixes(conversation_id);
-- Whether a repository was offered a review of the whole project, and the
-- answer. A row decides it for good.
CREATE TABLE IF NOT EXISTS review_offers(
    identity TEXT PRIMARY KEY,
    state TEXT NOT NULL CHECK (state IN ('open','accepted','declined','not_offered')),
    conversation_id TEXT REFERENCES conversations(id) ON DELETE SET NULL,
    files INTEGER,
    lines INTEGER,
    created_ms INTEGER NOT NULL,
    updated_ms INTEGER NOT NULL);
-- Deleting the session of an unanswered offer declines it.
CREATE TRIGGER IF NOT EXISTS review_offer_declined_with_its_session
    BEFORE DELETE ON conversations
BEGIN
    UPDATE review_offers
    SET state='declined',updated_ms=CAST(unixepoch('subsec')*1000 AS INTEGER)
    WHERE conversation_id=OLD.id AND state='open';
END;
-- A recheck of a finding that failed or was stopped, by the fix session it
-- checked; continuing the review repeats it.
CREATE TABLE IF NOT EXISTS code_review_unchecked(
    finding TEXT PRIMARY KEY REFERENCES code_review_findings(id) ON DELETE CASCADE,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE);
-- A review whose marked findings are fixed in rounds, one after another, until
-- none is marked. Without `agents` each round takes the recommended ones. `first`
-- is set until a round starts after the user asked for them in a free session.
CREATE TABLE IF NOT EXISTS code_review_rounds(
    review TEXT PRIMARY KEY REFERENCES code_reviews(id) ON DELETE CASCADE,
    agents TEXT CHECK (agents IS NULL OR json_valid(agents)),
    accept_plans INTEGER NOT NULL,
    first INTEGER NOT NULL);
