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
CREATE TABLE IF NOT EXISTS verification_checks(
    tree TEXT NOT NULL, command TEXT NOT NULL, exit INTEGER, log TEXT NOT NULL,
    finished_ms INTEGER NOT NULL, PRIMARY KEY(tree,command));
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
CREATE TABLE IF NOT EXISTS interview_reframings(
    entry_seq INTEGER PRIMARY KEY REFERENCES events(seq) ON DELETE CASCADE,
    conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
    event_seq INTEGER NOT NULL UNIQUE REFERENCES events(seq) ON DELETE CASCADE,
    origin_turn TEXT NOT NULL REFERENCES turns(id) ON DELETE CASCADE,
    source_seq INTEGER NOT NULL REFERENCES messages(seq) ON DELETE CASCADE,
    state TEXT NOT NULL CHECK(state IN ('pending','claimed','completed')),
    claimed_turn TEXT REFERENCES turns(id) ON DELETE CASCADE,
    claimed_session TEXT,
    completed_turn TEXT REFERENCES turns(id) ON DELETE CASCADE,
    completed_session TEXT,
    created_ms INTEGER NOT NULL, updated_ms INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS interview_reframings_by_conversation ON interview_reframings(conversation_id, state);
CREATE INDEX IF NOT EXISTS review_dispositions_by_destination
 ON review_finding_dispositions(destination_task,revision_request) WHERE destination_task IS NOT NULL;

-- Durable registry of generated runtime names (checkouts, sessions, plans).
-- Deliberately has no foreign key to conversations, plans or tasks: rows are
-- kept when a session is deleted because the checkout or branch may still
-- exist; keeping the row reserves the name permanently and lets cleanup
-- identify the resource.
CREATE TABLE IF NOT EXISTS runtime_names(
 namespace TEXT NOT NULL CHECK(namespace IN ('checkout','session','plan')),
 identity TEXT NOT NULL,  -- full, length-framed
 name TEXT NOT NULL,      -- effective now
 target TEXT,             -- planned compact name while migration is pending
 legacy TEXT,             -- former name, kept for reverse lookup
 detail TEXT,             -- last migration error
 PRIMARY KEY(namespace,identity), UNIQUE(namespace,name));
CREATE UNIQUE INDEX IF NOT EXISTS runtime_names_target ON runtime_names(namespace,target) WHERE target IS NOT NULL;
CREATE INDEX IF NOT EXISTS runtime_names_legacy ON runtime_names(namespace,legacy) WHERE legacy IS NOT NULL;

-- Paths that moved, so that citations of a former path still match.
-- `done` = 1 is a completed move; writers of a completed move set it
-- explicitly. 0 means only that the directory has moved but its Git link
-- still needs repair, which only a rename of the project directory writes.
-- Such a rename also has a row for the state directory itself, by which
-- deleting a session finds the view histories below former ones.
CREATE TABLE IF NOT EXISTS runtime_moves(
 former TEXT PRIMARY KEY, current TEXT NOT NULL, repository TEXT,
 done INTEGER NOT NULL DEFAULT 0);
-- Turns that ran in a directory that has since moved. Their provider sessions
-- are not resumed.
CREATE TABLE IF NOT EXISTS moved_contexts(
 turn_id TEXT PRIMARY KEY REFERENCES turns(id) ON DELETE CASCADE,
 former_cwd TEXT NOT NULL);

-- One row per turn that ever parked. Unsettled rows own their (conversation, role)
-- scope; a settled row is the turn's terminal receipt.
CREATE TABLE IF NOT EXISTS parked_turns(
 turn_id TEXT PRIMARY KEY REFERENCES turns(id) ON DELETE CASCADE,
 conversation_id TEXT NOT NULL, plan_id TEXT, role TEXT NOT NULL,
 task_id TEXT, round INTEGER, generation INTEGER, prior_task_status TEXT,
 stage TEXT NOT NULL CHECK(stage IN ('parked','claimed','settled')),
 claim TEXT, reset_at_ms INTEGER, raw_line TEXT NOT NULL, raw_screen TEXT NOT NULL,
 attempts INTEGER NOT NULL, context TEXT NOT NULL CHECK(json_valid(context)),
 receipt TEXT CHECK(receipt IS NULL OR json_valid(receipt)), updated_ms INTEGER NOT NULL);
CREATE UNIQUE INDEX IF NOT EXISTS parked_turns_owner
 ON parked_turns(conversation_id,role) WHERE stage<>'settled';
CREATE INDEX IF NOT EXISTS parked_turns_by_task
 ON parked_turns(task_id) WHERE stage<>'settled';
-- A settled park whose result its caller has not applied yet, recorded with the
-- receipt and removed once applied. `touched_ms` tells which daemon owns it.
CREATE TABLE IF NOT EXISTS parked_continuations(
 turn_id TEXT PRIMARY KEY REFERENCES turns(id) ON DELETE CASCADE,
 touched_ms INTEGER NOT NULL);
-- Attempt 0 is the original prompt; later attempts are continuations.
CREATE TABLE IF NOT EXISTS turn_submissions(
 turn_id TEXT NOT NULL REFERENCES turns(id) ON DELETE CASCADE, attempt INTEGER NOT NULL,
 phase INTEGER NOT NULL CHECK(phase BETWEEN 0 AND 3), prompt TEXT NOT NULL,
 evidence TEXT NOT NULL, receipt TEXT, updated_ms INTEGER NOT NULL,
 PRIMARY KEY(turn_id,attempt));
CREATE TABLE IF NOT EXISTS turn_launches(
 turn_id TEXT NOT NULL REFERENCES turns(id) ON DELETE CASCADE,
 evidence TEXT NOT NULL CHECK(json_valid(evidence)), recorded_ms INTEGER NOT NULL,
 UNIQUE(turn_id,evidence));

-- Marks a pause that a daemon restart set; a pause without a marker is the
-- user's. The cascade also removes the marker when an older binary, which does
-- not know this table, deletes the pause.
CREATE TABLE IF NOT EXISTS restart_holds(
 conversation_id TEXT PRIMARY KEY REFERENCES pauses(conversation_id) ON DELETE CASCADE);
