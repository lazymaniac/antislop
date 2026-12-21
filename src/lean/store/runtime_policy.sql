CREATE TABLE IF NOT EXISTS agent_answer_waits(
    request TEXT PRIMARY KEY REFERENCES agent_questions(id),
    disposition TEXT NOT NULL, target TEXT NOT NULL,
    released INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS task_result_sources(
    task_id TEXT NOT NULL REFERENCES tasks(id), generation INTEGER NOT NULL,
    producer_task_id TEXT NOT NULL REFERENCES tasks(id),
    PRIMARY KEY(task_id,generation));
CREATE TABLE IF NOT EXISTS task_source_revisions(
    task_id TEXT NOT NULL REFERENCES tasks(id), generation INTEGER NOT NULL,
    revision TEXT NOT NULL, PRIMARY KEY(task_id,generation));
CREATE TABLE IF NOT EXISTS replan_blockers(
    conversation_id TEXT NOT NULL REFERENCES conversations(id),
    basis TEXT NOT NULL, resume_condition TEXT NOT NULL,
    PRIMARY KEY(conversation_id,basis));
CREATE TABLE IF NOT EXISTS artifact_deliveries(
    conversation_id TEXT NOT NULL REFERENCES conversations(id), path TEXT NOT NULL,
    task_id TEXT NOT NULL REFERENCES tasks(id), generation INTEGER NOT NULL, result_commit TEXT NOT NULL,
    PRIMARY KEY(conversation_id,path));
CREATE TABLE IF NOT EXISTS session_documents (
    id TEXT PRIMARY KEY,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    producer_task TEXT NOT NULL REFERENCES tasks(id),
    path TEXT NOT NULL,
    source_commit TEXT NOT NULL,
    content_ref TEXT NOT NULL CHECK (json_valid(content_ref)),
    created_ms INTEGER NOT NULL,
    UNIQUE(producer_task, path, source_commit)
);
CREATE INDEX IF NOT EXISTS session_documents_by_conversation
    ON session_documents(conversation_id, created_ms, id);
CREATE TABLE IF NOT EXISTS task_artifact_inputs(
    task_id TEXT NOT NULL REFERENCES tasks(id), generation INTEGER NOT NULL, path TEXT NOT NULL,
    source_task TEXT REFERENCES tasks(id), source_generation INTEGER, source_commit TEXT,
    PRIMARY KEY(task_id,generation,path));
CREATE TABLE IF NOT EXISTS agent_evidence(
 id TEXT PRIMARY KEY, turn_id TEXT NOT NULL REFERENCES turns(id), label TEXT NOT NULL,
 bytes INTEGER NOT NULL CHECK(bytes>0 AND bytes<=262144), sha256 TEXT NOT NULL,
 UNIQUE(turn_id,label));
CREATE TABLE IF NOT EXISTS result_evidence(
 turn_id TEXT NOT NULL REFERENCES agent_results(turn_id), evidence_id TEXT NOT NULL REFERENCES agent_evidence(id),
 PRIMARY KEY(turn_id,evidence_id));
CREATE INDEX IF NOT EXISTS result_evidence_by_record ON result_evidence(evidence_id);
CREATE TABLE IF NOT EXISTS task_resume_results(
 task_id TEXT NOT NULL REFERENCES tasks(id), generation INTEGER NOT NULL,
 source_task TEXT NOT NULL REFERENCES tasks(id), result_turn TEXT REFERENCES agent_results(turn_id),
 PRIMARY KEY(task_id,generation));
CREATE TABLE IF NOT EXISTS approval_modes(
 conversation_id TEXT PRIMARY KEY REFERENCES conversations(id),
 mode TEXT NOT NULL CHECK(mode IN ('supervised','autonomous','automatic')));
CREATE TABLE IF NOT EXISTS teams(
 conversation_id TEXT PRIMARY KEY REFERENCES conversations(id),
 team TEXT NOT NULL, reason TEXT NOT NULL, version INTEGER NOT NULL, updated_ms INTEGER NOT NULL,
 user_selected INTEGER NOT NULL DEFAULT 0 CHECK(user_selected IN (0,1)),
 origin TEXT NOT NULL CHECK(origin IN ('user','planner')));
CREATE TABLE IF NOT EXISTS approvals(
 id TEXT PRIMARY KEY, conversation_id TEXT NOT NULL REFERENCES conversations(id),
 turn_id TEXT NOT NULL, role TEXT NOT NULL, provider TEXT NOT NULL,
 kind TEXT NOT NULL, summary TEXT NOT NULL, options TEXT NOT NULL, fingerprint TEXT NOT NULL,
 decider TEXT NOT NULL CHECK(decider IN ('user','orchestrator')),
 state TEXT NOT NULL CHECK(state IN ('open','answered','closed')),
 choice TEXT, answered_by TEXT, created_ms INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS approvals_by_conversation ON approvals(conversation_id,state);
CREATE TABLE IF NOT EXISTS request_operations(
 conversation_id TEXT NOT NULL REFERENCES conversations(id),
 operation_id TEXT NOT NULL, kind TEXT NOT NULL, result TEXT NOT NULL,
 created_ms INTEGER NOT NULL,
 PRIMARY KEY(conversation_id,operation_id));
CREATE TABLE IF NOT EXISTS completion_action_receipts(
 conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
 operation_id TEXT NOT NULL,
 completion_seq INTEGER NOT NULL REFERENCES events(seq) ON DELETE CASCADE,
 action TEXT NOT NULL,
 message_seq INTEGER NOT NULL REFERENCES messages(seq) ON DELETE CASCADE,
 PRIMARY KEY(conversation_id,operation_id));
CREATE TABLE IF NOT EXISTS runtime_activations(
 id TEXT PRIMARY KEY, signature TEXT NOT NULL, executable TEXT NOT NULL, build TEXT NOT NULL,
 project TEXT NOT NULL, config TEXT NOT NULL, launch_path TEXT NOT NULL,
 task TEXT, conversation TEXT, generation INTEGER, config_revision TEXT NOT NULL,
 state TEXT NOT NULL CHECK(state IN ('validating','waiting_for_idle','switching','applied','failed','cancelled','interrupted')),
 error TEXT, log TEXT, diagnostic_tail TEXT, created_ms INTEGER NOT NULL);
CREATE UNIQUE INDEX IF NOT EXISTS runtime_activation_active ON runtime_activations((1))
 WHERE state IN ('validating','waiting_for_idle','switching');
CREATE TABLE IF NOT EXISTS runtime_activation_conversations(
 operation TEXT NOT NULL REFERENCES runtime_activations(id), conversation TEXT NOT NULL,
 plan TEXT, cancelled INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(operation,conversation));
CREATE TABLE IF NOT EXISTS runtime_activation_events(
 seq INTEGER PRIMARY KEY, operation TEXT NOT NULL REFERENCES runtime_activations(id),
 state TEXT NOT NULL, error TEXT, created_ms INTEGER NOT NULL);

CREATE TABLE IF NOT EXISTS agent_answer_receipts(
 request TEXT PRIMARY KEY REFERENCES agent_questions(id) ON DELETE CASCADE, conversation TEXT NOT NULL,
 signature TEXT NOT NULL, result TEXT NOT NULL, resume_pending INTEGER NOT NULL DEFAULT 1);
CREATE TABLE IF NOT EXISTS agent_answer_history(
 receipt TEXT PRIMARY KEY,
 request TEXT NOT NULL REFERENCES agent_questions(id) ON DELETE CASCADE,
 answer TEXT NOT NULL, result TEXT NOT NULL);

CREATE TABLE IF NOT EXISTS session_titles(
 conversation TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
 title TEXT NOT NULL);

CREATE TABLE IF NOT EXISTS session_branch_names(
 conversation TEXT PRIMARY KEY REFERENCES conversations(id) ON DELETE CASCADE,
 branch TEXT NOT NULL);

CREATE TABLE IF NOT EXISTS message_classifications(
 message INTEGER PRIMARY KEY REFERENCES messages(seq) ON DELETE CASCADE,
 kind TEXT NOT NULL, reason TEXT NOT NULL);

CREATE TABLE IF NOT EXISTS runtime_validation_processes(
 operation TEXT NOT NULL REFERENCES runtime_activations(id) ON DELETE CASCADE,
 phase TEXT NOT NULL, pid INTEGER NOT NULL, started_ms INTEGER NOT NULL, executable TEXT NOT NULL,
 PRIMARY KEY(operation,phase));
CREATE TABLE IF NOT EXISTS message_images(
  message_seq INTEGER NOT NULL REFERENCES messages(seq) ON DELETE CASCADE,
  image_id TEXT NOT NULL, mime_type TEXT NOT NULL, bytes INTEGER NOT NULL,
  name TEXT NOT NULL, PRIMARY KEY(message_seq,image_id));

CREATE TABLE IF NOT EXISTS review_finding_dispositions(
 task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
 generation INTEGER NOT NULL, finding_id TEXT NOT NULL,
 review_turn TEXT NOT NULL REFERENCES turns(id) ON DELETE CASCADE,
 revision_request TEXT NOT NULL, reason TEXT NOT NULL,
 destination_task TEXT, destination_criterion TEXT,
 PRIMARY KEY(task_id,generation,finding_id)
);
CREATE INDEX IF NOT EXISTS review_dispositions_by_destination
 ON review_finding_dispositions(destination_task,revision_request) WHERE destination_task IS NOT NULL;

-- Runtime-owned, immutable evidence for the H001–H004 task-review checks.
-- This is an additive runtime table: databases already at SCHEMA keep their
-- version and acquire only these tables on the next Store::open.
CREATE TABLE IF NOT EXISTS task_review_evidence(
 id TEXT PRIMARY KEY,
 version INTEGER NOT NULL CHECK(version=1),
 kind TEXT NOT NULL CHECK(kind IN ('capture','section')),
 parent_id TEXT REFERENCES task_review_evidence(id) ON DELETE CASCADE,
 bundle_id TEXT,
 task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
 input_generation INTEGER NOT NULL,
 round INTEGER NOT NULL,
 phase TEXT NOT NULL CHECK(phase IN ('baseline','pre_commit','post_commit','remaining')),
 base TEXT NOT NULL,
 result TEXT,
 reviewer_turn TEXT REFERENCES turns(id) ON DELETE CASCADE,
 status TEXT NOT NULL CHECK(status IN ('ok','empty','binary','blocked','error','denied_read','non_utf8','overflow','stale','ambiguous')),
 error TEXT,
 label TEXT NOT NULL,
 bytes INTEGER NOT NULL CHECK(bytes>=0 AND bytes<=262144),
 sha256 TEXT NOT NULL,
 content_id TEXT NOT NULL,
 content_bytes INTEGER NOT NULL,
 created_ms INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS task_review_evidence_capture_phase
 ON task_review_evidence(task_id,input_generation,round,phase)
 WHERE kind='capture' AND phase IN ('baseline','pre_commit','post_commit');
CREATE UNIQUE INDEX IF NOT EXISTS task_review_evidence_section_label
 ON task_review_evidence(parent_id,label) WHERE kind='section';
CREATE UNIQUE INDEX IF NOT EXISTS task_review_evidence_remaining_turn
 ON task_review_evidence(task_id,input_generation,round,phase,reviewer_turn)
 WHERE kind='capture' AND phase='remaining';
CREATE INDEX IF NOT EXISTS task_review_evidence_bundle
 ON task_review_evidence(bundle_id,kind,label);
CREATE INDEX IF NOT EXISTS task_review_evidence_task_generation
 ON task_review_evidence(task_id,input_generation,round,phase);

-- A bundle is a binding, not a mutable copy of an early capture. Early capture
-- rows keep result/reviewer_turn NULL; this table binds them to the exact
-- result and reviewer turn only when the remaining capture is attached.
CREATE TABLE IF NOT EXISTS task_review_evidence_bundles(
 bundle_id TEXT NOT NULL,
 capture_id TEXT NOT NULL REFERENCES task_review_evidence(id) ON DELETE CASCADE,
 task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
 input_generation INTEGER NOT NULL,
 round INTEGER NOT NULL,
 base TEXT NOT NULL,
 result TEXT NOT NULL,
 reviewer_turn TEXT NOT NULL REFERENCES turns(id) ON DELETE CASCADE,
 PRIMARY KEY(bundle_id,capture_id)
);
CREATE INDEX IF NOT EXISTS task_review_evidence_bundles_turn
 ON task_review_evidence_bundles(reviewer_turn,bundle_id);
CREATE INDEX IF NOT EXISTS task_review_evidence_bundles_task
 ON task_review_evidence_bundles(task_id,input_generation,round,reviewer_turn);
-- A capture may be referenced by more than one exact reviewer-turn bundle
-- (for example, a reviewer retry); the bundle/turn pair remains the binding.
-- Drop the index name used by early development schemas before recreating it
-- as a lookup index, without changing any manifest rows.
DROP INDEX IF EXISTS task_review_evidence_bundles_capture;
CREATE INDEX IF NOT EXISTS task_review_evidence_bundles_capture
 ON task_review_evidence_bundles(capture_id);

CREATE TABLE IF NOT EXISTS task_review_evidence_retention(
 task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
 input_generation INTEGER NOT NULL,
 reason TEXT NOT NULL,
 retained_ms INTEGER NOT NULL,
 PRIMARY KEY(task_id,input_generation)
);

-- A later manual-review round may reference an earlier valid baseline without
-- copying its bodies or mistaking a dirty checkout for new provenance. The
-- target rows are immutable and share the source content references; the
-- mapping also keeps the source alive until the target is collected.
CREATE TABLE IF NOT EXISTS task_review_evidence_carry(
 target_capture_id TEXT PRIMARY KEY REFERENCES task_review_evidence(id) ON DELETE CASCADE,
 source_capture_id TEXT NOT NULL,
 task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
 input_generation INTEGER NOT NULL,
 source_round INTEGER NOT NULL,
 target_round INTEGER NOT NULL,
 base TEXT NOT NULL,
 created_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS task_review_evidence_carry_source
 ON task_review_evidence_carry(source_capture_id);

-- Exact reviewer-facing input ids are metadata only. The referenced body still
-- lives in Content and in the immutable capture/section row.
CREATE TABLE IF NOT EXISTS task_review_evidence_inputs(
 turn_id TEXT NOT NULL REFERENCES turns(id) ON DELETE CASCADE,
 input_id TEXT NOT NULL,
 bundle_id TEXT NOT NULL,
 record_id TEXT NOT NULL REFERENCES task_review_evidence(id) ON DELETE CASCADE,
 label TEXT NOT NULL,
 PRIMARY KEY(turn_id,input_id)
);
CREATE INDEX IF NOT EXISTS task_review_evidence_inputs_bundle
 ON task_review_evidence_inputs(bundle_id,turn_id,input_id);
