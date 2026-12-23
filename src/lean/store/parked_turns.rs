//! Durable ownership of turns parked on a provider limit, and the write-ahead
//! record of every prompt typed into a CLI. Rows hold identifiers and content
//! references only. Recorded run context, turn scope, task generation and
//! session identity stay where they already live and are read from there.
//!
//! Consumer protocol: `prepare_submission` and `record_launch` before a CLI
//! starts, `record_submission` from the transport's durable hook, `park`,
//! `claim_parked`, then `park` again or `finish_parked`.
#![cfg_attr(
    not(test),
    expect(dead_code, reason = "consumed by the parking runtime")
)]

use super::*;
use crate::lean::agent::{PromptOrigin, SubmissionState};
use crate::lean::agent_tools::turn_inputs::ParkedInput;
use crate::lean::content::Reference;
use crate::lean::native::transport::SubmissionRecord;
use crate::lean::tasks::status;
use rusqlite::Transaction;
use std::path::PathBuf;

#[cfg(test)]
#[path = "parked_turns/tests.rs"]
mod tests;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "policy", rename_all = "snake_case")]
pub(in crate::lean) enum ParkPolicy {
    Role,
    Independent,
    TaskRound { task: String, round: u32 },
}

/// Which caller owns the turn's continuation and settles its result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(in crate::lean) enum Continuation {
    Orchestration,
    Planning,
    Consultation { consultation: String },
    PlanReview { plan: String },
    RevisionReview { job: String },
    Audit { plan: String },
    CodeReview { plan: String },
    TaskWorker { task: String, round: u32 },
    TaskReview { task: String, round: u32 },
}

/// The resolved launch settings. Provider, profile, working directory and
/// additional directories are in the turn's `RunContext`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(in crate::lean) struct ParkedSpec {
    pub signature: String,
    pub binary: PathBuf,
    pub args: Vec<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub runtime: PathBuf,
    pub resume: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(in crate::lean) struct Attribution {
    pub upto_message: u64,
    pub inbox: Vec<u64>,
    pub history_mail: Vec<u64>,
    pub comments: Vec<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Saved<B> {
    policy: ParkPolicy,
    session_scope: String,
    spec: ParkedSpec,
    attribution: Attribution,
    continuation: Continuation,
    inputs: Vec<ParkedInput<B>>,
}

pub(in crate::lean) struct ParkRequest {
    pub turn: String,
    /// The token of the claim being given up; `None` for a first or repeated park.
    pub claim: Option<String>,
    pub policy: ParkPolicy,
    pub session_scope: String,
    pub spec: ParkedSpec,
    pub attribution: Attribution,
    pub continuation: Continuation,
    pub inputs: Vec<ParkedInput>,
    pub reset_at_ms: Option<i64>,
    pub raw_line: String,
    pub raw_screen: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::lean) enum ParkStage {
    Parked,
    Claimed,
    Settled,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::lean) struct ParkedTask {
    pub id: String,
    pub round: u32,
    pub generation: i64,
    pub prior_status: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::lean) struct Submission {
    pub attempt: u32,
    pub state: SubmissionState,
    pub prompt: Reference,
    pub evidence: Vec<String>,
    pub receipt: Option<String>,
}

/// Correlates one CLI process with its turn. `metadata` holds provider session
/// identifiers and other candidates; none of them binds the turn's identity.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(in crate::lean) struct LaunchEvidence {
    pub invocation: String,
    pub resume: Option<String>,
    pub pid: Option<u32>,
    pub started_ms: i64,
    pub metadata: Vec<String>,
}

/// What may still be done with a turn's original prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::lean) enum LaunchAuthority {
    /// Nothing was written: it may be typed, into a resume of the bound
    /// session, or with no identity bound into any CLI.
    OriginalPrompt {
        identity: Option<String>,
    },
    /// It may have arrived: only this session may be resumed, without it.
    ResumeOnly {
        identity: String,
    },
    /// It may have arrived and the session is unknown: launch nothing.
    Blocked,
    Settled,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::lean) struct ParkedTurn {
    pub context: RunContext,
    pub plan_id: Option<String>,
    pub task: Option<ParkedTask>,
    pub stage: ParkStage,
    pub policy: ParkPolicy,
    pub session_scope: String,
    pub spec: ParkedSpec,
    pub attribution: Attribution,
    pub continuation: Continuation,
    pub inputs: Vec<ParkedInput<Reference>>,
    pub reset_at_ms: Option<i64>,
    pub raw_line: String,
    pub raw_screen: Reference,
    /// How many times the turn has parked.
    pub attempts: u32,
    pub identity: Option<String>,
    pub original: Submission,
    /// The latest continuation prompt, if one was prepared.
    pub resumed: Option<Submission>,
    pub launches: Vec<LaunchEvidence>,
}

pub(in crate::lean) struct Claim {
    pub token: String,
    pub parked: ParkedTurn,
    pub authority: LaunchAuthority,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(in crate::lean) struct ParkReceipt {
    pub turn: String,
    pub status: TurnStatus,
    pub error: Option<String>,
    pub event: u64,
}

struct Owner {
    conversation: String,
    plan: Option<String>,
    role: String,
    task: Option<String>,
    generation: Option<i64>,
    prior: Option<String>,
    stage: ParkStage,
    claim: Option<String>,
    attempts: u32,
    receipt: Option<String>,
}

fn read_owner(db: &Connection, turn: &str) -> Result<Option<Owner>> {
    Ok(db
        .query_row(
            "SELECT conversation_id,plan_id,role,task_id,generation,prior_task_status,stage,claim,attempts,receipt
             FROM parked_turns WHERE turn_id=?1",
            [turn],
            |row| {
                Ok(Owner {
                    conversation: row.get(0)?,
                    plan: row.get(1)?,
                    role: row.get(2)?,
                    task: row.get(3)?,
                    generation: row.get(4)?,
                    prior: row.get(5)?,
                    stage: match row.get::<_, String>(6)?.as_str() {
                        "parked" => ParkStage::Parked,
                        "claimed" => ParkStage::Claimed,
                        _ => ParkStage::Settled,
                    },
                    claim: row.get(7)?,
                    attempts: row.get(8)?,
                    receipt: row.get(9)?,
                })
            },
        )
        .optional()?)
}

/// Guards the plain `finish_turn`: true when the turn's park already settled,
/// an error while a park still owns it.
pub(super) fn settled_or_unowned(tx: &Transaction<'_>, turn: &str) -> Result<bool> {
    let stage = read_owner(tx, turn)?.map(|owner| owner.stage);
    crate::require(
        matches!(stage, None | Some(ParkStage::Settled)),
        "a park owns this turn; finish it through its park record",
    )?;
    Ok(stage.is_some())
}

/// After a restart no claimant is alive: each claimed park waits again.
pub(super) fn release_claims(tx: &Transaction<'_>) -> Result<()> {
    let turns = tx
        .prepare("SELECT turn_id FROM parked_turns WHERE stage='claimed'")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for turn in turns {
        tx.execute(
            "UPDATE parked_turns SET stage='parked',claim=NULL,updated_ms=?2 WHERE turn_id=?1",
            params![turn, now_ms()],
        )?;
        tx.execute(
            "UPDATE turns SET status='parked',finished_ms=NULL WHERE id=?1",
            [&turn],
        )?;
        // A task that moved on meanwhile keeps its newer status.
        tx.execute(
            "UPDATE tasks SET status='waiting' WHERE id=(SELECT task_id FROM parked_turns WHERE turn_id=?1)
               AND status IN ('queued','working','reviewing')
               AND coalesce((SELECT generation FROM task_inputs WHERE task_id=tasks.id),0)
                 =(SELECT generation FROM parked_turns WHERE turn_id=?1)",
            [&turn],
        )?;
    }
    Ok(())
}

fn park_event(
    tx: &Transaction<'_>,
    owner: (&str, &str, Option<&str>),
    kind: &str,
    payload: Value,
) -> Result<u64> {
    let (turn, conversation, plan) = owner;
    tx.execute(
        "INSERT INTO events(conversation_id,turn_id,plan_id,kind,payload,created_ms) VALUES(?1,?2,?3,?4,?5,?6)",
        params![conversation, turn, plan, kind, payload.to_string(), now_ms()],
    )?;
    Ok(tx.last_insert_rowid() as u64)
}

fn require_running(tx: &Transaction<'_>, turn: &str, message: &str) -> Result<()> {
    let running: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM turns WHERE id=?1 AND status='running')",
        [turn],
        |row| row.get(0),
    )?;
    crate::require(running, message)
}

fn phase(state: SubmissionState) -> u8 {
    match state {
        SubmissionState::ProvenUnsubmitted => 0,
        SubmissionState::PossiblySubmitted => 1,
        SubmissionState::Accepted => 2,
        SubmissionState::Completed => 3,
    }
}

fn state_of(phase: u8) -> SubmissionState {
    match phase {
        0 => SubmissionState::ProvenUnsubmitted,
        1 => SubmissionState::PossiblySubmitted,
        2 => SubmissionState::Accepted,
        _ => SubmissionState::Completed,
    }
}

impl Store {
    /// Keeps the original prompt before anything can be written. It may be
    /// replaced only while it is proven unsubmitted.
    pub(in crate::lean) fn prepare_submission(&self, turn: &str, prompt: &str) -> Result<()> {
        let _content_write = self.content_write.lock().expect("content write mutex");
        let mut db = self.db();
        let tx = db.transaction()?;
        self.insert_submission(&tx, turn, 0, prompt)?;
        tx.commit()?;
        Ok(())
    }

    /// Keeps a continuation prompt and returns its attempt number. An attempt
    /// that was never written is reused.
    pub(in crate::lean) fn prepare_continuation(&self, turn: &str, prompt: &str) -> Result<u32> {
        let _content_write = self.content_write.lock().expect("content write mutex");
        let mut db = self.db();
        let tx = db.transaction()?;
        let (attempt, latest): (u32, Option<u8>) = tx.query_row(
            "SELECT coalesce(max(attempt),0),
                (SELECT phase FROM turn_submissions WHERE turn_id=?1 ORDER BY attempt DESC LIMIT 1)
             FROM turn_submissions WHERE turn_id=?1",
            [turn],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        crate::require(latest.is_some(), "turn has no original submission")?;
        let attempt = if attempt > 0 && latest == Some(0) {
            attempt
        } else {
            attempt + 1
        };
        self.insert_submission(&tx, turn, attempt, prompt)?;
        tx.commit()?;
        Ok(attempt)
    }

    fn insert_submission(
        &self,
        tx: &Transaction<'_>,
        turn: &str,
        attempt: u32,
        prompt: &str,
    ) -> Result<()> {
        require_running(tx, turn, "a prompt belongs to a running turn")?;
        let changed = tx.execute(
            "INSERT INTO turn_submissions(turn_id,attempt,phase,prompt,evidence,updated_ms)
             VALUES(?1,?2,0,?3,'[]',?4)
             ON CONFLICT(turn_id,attempt) DO UPDATE SET prompt=excluded.prompt,updated_ms=excluded.updated_ms
             WHERE phase=0",
            params![turn, attempt, self.content.encode(prompt)?, now_ms()],
        )?;
        crate::require(changed == 1, "the prompt may already have been written")
    }

    /// The transport's durable hook. Phases advance one step at a time and
    /// never go back. Success at the write-ahead phase authorizes a write, so
    /// only the call that stores it succeeds; repeating `PossiblySubmitted`
    /// is an error, not an idempotent authorization for another PTY write.
    /// The immediate transaction also serializes independent Store connections,
    /// so a parked or finished turn is never authorized to write. Later signals
    /// about a write already made are still kept.
    pub(in crate::lean) fn record_submission(&self, record: &SubmissionRecord) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        crate::require(
            (record.origin == PromptOrigin::Original) == (record.attempt == 0),
            "a submission record must name its prompt's attempt",
        )?;
        let current: u8 = tx
            .query_row(
                "SELECT phase FROM turn_submissions WHERE turn_id=?1 AND attempt=?2",
                params![record.turn, record.attempt],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| Error::Invalid("persist the prompt before writing it".into()))?;
        let next = phase(record.state);
        if next == current {
            return crate::require(
                record.state != SubmissionState::PossiblySubmitted,
                "the prompt may already have been written",
            );
        }
        crate::require(
            next == current + 1,
            "submission phase must advance one step",
        )?;
        if record.state == SubmissionState::PossiblySubmitted {
            require_running(&tx, &record.turn, "only a running turn may write a prompt")?;
        }
        crate::require(
            record.state != SubmissionState::Completed || record.completion_receipt.is_some(),
            "a completed submission needs its receipt",
        )?;
        tx.execute(
            "UPDATE turn_submissions SET phase=?3,evidence=?4,receipt=?5,updated_ms=?6
             WHERE turn_id=?1 AND attempt=?2",
            params![
                record.turn,
                record.attempt,
                next,
                serde_json::to_string(&record.evidence)?,
                record.completion_receipt,
                now_ms()
            ],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(in crate::lean) fn submission(
        &self,
        turn: &str,
        original: bool,
    ) -> Result<Option<Submission>> {
        read_submission(&self.db(), turn, original)
    }

    /// Binds the turn's verified provider session once. Repeating it is
    /// harmless; another identity is refused.
    pub(in crate::lean) fn bind_turn_identity(&self, turn: &str, identity: &str) -> Result<()> {
        crate::require(!identity.is_empty(), "provider session id is empty")?;
        let mut db = self.db();
        // Serialize the check and the immutable binding across connections.
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let bound: Option<String> =
            tx.query_row("SELECT session_id FROM turns WHERE id=?1", [turn], |row| {
                row.get(0)
            })?;
        crate::require(
            bound.as_deref().is_none_or(|bound| bound == identity),
            "run is already bound to another provider session",
        )?;
        Self::validate_session_identity(&tx, turn, identity)?;
        Self::update_session_identity(&tx, turn, identity)?;
        tx.commit()?;
        Ok(())
    }

    pub(in crate::lean) fn launch_authority(&self, turn: &str) -> Result<LaunchAuthority> {
        launch_authority(&self.db(), turn)
    }

    /// Records a launch before its process is spawned, refusing one that could
    /// repeat or lose work: anything but a resume of the bound session, or a
    /// launch after the prompt may have reached an unknown one.
    pub(in crate::lean) fn record_launch(
        &self,
        turn: &str,
        evidence: &LaunchEvidence,
    ) -> Result<()> {
        let mut db = self.db();
        // Serialize the authority check and its correlation evidence across
        // independent Store connections.
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let allowed = match launch_authority(&tx, turn)? {
            // Another session could never bind to this turn.
            LaunchAuthority::OriginalPrompt { identity } => {
                identity.is_none() || identity == evidence.resume
            }
            LaunchAuthority::ResumeOnly { identity } => {
                evidence.resume.as_deref() == Some(identity.as_str())
            }
            LaunchAuthority::Blocked | LaunchAuthority::Settled => false,
        };
        crate::require(allowed, "this turn does not authorize that launch")?;
        require_running(&tx, turn, "only a running turn may launch")?;
        crate::require(
            !evidence.invocation.is_empty(),
            "launch needs an invocation",
        )?;
        crate::require(
            find_launch(&tx, turn, &evidence.invocation)?.is_none(),
            "this invocation already names a launched process",
        )?;
        tx.execute(
            "INSERT INTO turn_launches(turn_id,evidence,recorded_ms) VALUES(?1,?2,?3)",
            params![turn, serde_json::to_string(evidence)?, now_ms()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Adds what was learned about an already recorded process. The process
    /// must be the recorded one: same invocation, start time and resume, and
    /// the same pid once known (a launch is recorded before it has one).
    pub(in crate::lean) fn record_launch_metadata(
        &self,
        turn: &str,
        evidence: &LaunchEvidence,
    ) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (row, mut known) = find_launch(&tx, turn, &evidence.invocation)?
            .ok_or_else(|| Error::Invalid("no launch was recorded for this invocation".into()))?;
        crate::require(
            known.started_ms == evidence.started_ms
                && known.resume == evidence.resume
                && known.pid.is_none_or(|pid| evidence.pid == Some(pid)),
            "launch metadata belongs to another process",
        )?;
        known.pid = evidence.pid;
        for item in &evidence.metadata {
            if !known.metadata.contains(item) {
                known.metadata.push(item.clone());
            }
        }
        tx.execute(
            "UPDATE turn_launches SET evidence=?2 WHERE rowid=?1",
            params![row, serde_json::to_string(&known)?],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(in crate::lean) fn launches(&self, turn: &str) -> Result<Vec<LaunchEvidence>> {
        read_launches(&self.db(), turn)
    }

    /// Parks a running turn, or updates the park that already owns it. The
    /// turn becomes `parked` and its task `waiting` in the same transaction.
    pub(in crate::lean) fn park(&self, request: &ParkRequest) -> Result<()> {
        let _content_write = self.content_write.lock().expect("content write mutex");
        let inputs = request
            .inputs
            .iter()
            .map(|input| {
                Ok(ParkedInput {
                    id: input.id.clone(),
                    label: input.label.clone(),
                    body: self.content.write(&input.body)?,
                    required: input.required,
                    next: input.next.clone(),
                    served: input.served.clone(),
                    complete: input.complete,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let saved = serde_json::to_string(&Saved {
            policy: request.policy.clone(),
            session_scope: request.session_scope.clone(),
            spec: request.spec.clone(),
            attribution: request.attribution.clone(),
            continuation: request.continuation.clone(),
            inputs,
        })?;
        let raw_screen = self.content.encode(&request.raw_screen)?;
        let mut db = self.db();
        let tx = db.transaction()?;
        let turn = request.turn.as_str();
        let owner = read_owner(&tx, turn)?;
        let stage = owner.as_ref().map(|owner| owner.stage);
        match stage {
            Some(ParkStage::Settled) => crate::require(false, "the parked turn already settled")?,
            Some(ParkStage::Claimed) => crate::require(
                owner.as_ref().and_then(|owner| owner.claim.as_ref()) == request.claim.as_ref(),
                "another claim owns this parked turn",
            )?,
            Some(ParkStage::Parked) | None => {
                crate::require(request.claim.is_none(), "this claim is no longer held")?
            }
        }
        if stage == Some(ParkStage::Parked) {
            tx.execute(
                "UPDATE parked_turns SET context=?2,reset_at_ms=?3,raw_line=?4,raw_screen=?5,updated_ms=?6
                 WHERE turn_id=?1",
                params![turn, saved, request.reset_at_ms, request.raw_line, raw_screen, now_ms()],
            )?;
            tx.commit()?;
            return Ok(());
        }
        let (conversation, plan, role): (String, Option<String>, String) = tx
            .query_row(
                "SELECT t.conversation_id,t.plan_id,t.role FROM turns t
                 JOIN run_contexts r ON r.turn_id=t.id
                 JOIN turn_submissions s ON s.turn_id=t.id AND s.attempt=0
                 WHERE t.id=?1 AND t.status='running'",
                [turn],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?
            .ok_or_else(|| {
                Error::Invalid(
                    "parking needs a running turn with its run context and prompt".into(),
                )
            })?;
        let task = park_task(&tx, turn)?;
        tx.execute(
            "INSERT INTO parked_turns(turn_id,conversation_id,plan_id,role,task_id,round,generation,
                prior_task_status,stage,reset_at_ms,raw_line,raw_screen,attempts,context,updated_ms)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,'parked',?9,?10,?11,1,?12,?13)
             ON CONFLICT(turn_id) DO UPDATE SET stage='parked',claim=NULL,
                prior_task_status=excluded.prior_task_status,reset_at_ms=excluded.reset_at_ms,
                raw_line=excluded.raw_line,raw_screen=excluded.raw_screen,attempts=attempts+1,
                context=excluded.context,updated_ms=excluded.updated_ms",
            params![
                turn,
                conversation,
                plan,
                role,
                task.as_ref().map(|task| &task.id),
                task.as_ref().map(|task| task.round),
                task.as_ref().map(|task| task.generation),
                task.as_ref().map(|task| &task.prior_status),
                request.reset_at_ms,
                request.raw_line,
                raw_screen,
                saved,
                now_ms()
            ],
        )?;
        tx.execute("UPDATE turns SET status='parked' WHERE id=?1", [turn])?;
        park_event(
            &tx,
            (turn, &conversation, plan.as_deref()),
            "turn_parked",
            serde_json::json!({"role": role, "reset_at_ms": request.reset_at_ms,
                "raw": request.raw_line,
                "attempts": owner.as_ref().map_or(1, |owner| owner.attempts + 1)}),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Wakes a parked turn for exactly one caller, restoring its task's
    /// status. `None` when nothing waits: already claimed, settled or unknown.
    pub(in crate::lean) fn claim_parked(&self, turn: &str) -> Result<Option<Claim>> {
        let mut db = self.db();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let Some(owner) = read_owner(&tx, turn)? else {
            return Ok(None);
        };
        if owner.stage != ParkStage::Parked {
            return Ok(None);
        }
        if let Some(task) = &owner.task {
            let restored = tx.execute(
                "UPDATE tasks SET status=?2 WHERE id=?1 AND status='waiting'
                   AND coalesce((SELECT generation FROM task_inputs WHERE task_id=?1),0)=?3",
                params![task, owner.prior, owner.generation],
            )?;
            crate::require(
                restored == 1,
                "the task changed while its turn was parked; cancel the parked turn",
            )?;
        }
        let token = crate::id();
        tx.execute(
            "UPDATE parked_turns SET stage='claimed',claim=?2,updated_ms=?3 WHERE turn_id=?1",
            params![turn, token, now_ms()],
        )?;
        tx.execute("UPDATE turns SET status='running' WHERE id=?1", [turn])?;
        let (reset_at_ms, raw): (Option<i64>, String) = tx.query_row(
            "SELECT reset_at_ms,raw_line FROM parked_turns WHERE turn_id=?1",
            [turn],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        park_event(
            &tx,
            (turn, &owner.conversation, owner.plan.as_deref()),
            "turn_waking",
            serde_json::json!({"role": owner.role, "reset_at_ms": reset_at_ms,
                "raw": raw, "attempts": owner.attempts}),
        )?;
        let parked = self.load_parked(&tx, turn)?;
        let authority = launch_authority(&tx, turn)?;
        tx.commit()?;
        Ok(Some(Claim {
            token,
            parked,
            authority,
        }))
    }

    /// The one terminal transition of a parked turn: status, event and receipt
    /// commit together, and later calls return that receipt. `Done` needs the
    /// claim; a waiting turn can only be cancelled or failed, which also ends
    /// its task without approval. Cancellation overrides another's claim and
    /// ends a claimed turn's task too. A task under a newer generation is left.
    pub(in crate::lean) fn finish_parked(
        &self,
        turn: &str,
        claim: Option<&str>,
        outcome: TurnStatus,
        error: Option<&str>,
    ) -> Result<ParkReceipt> {
        self.finish_parked_with(turn, claim, outcome, error, Value::Null)
    }

    /// `finish_parked`, adding the caller's measurements to the event.
    pub(in crate::lean) fn finish_parked_with(
        &self,
        turn: &str,
        claim: Option<&str>,
        outcome: TurnStatus,
        error: Option<&str>,
        details: Value,
    ) -> Result<ParkReceipt> {
        let mut db = self.db();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let owner =
            read_owner(&tx, turn)?.ok_or_else(|| Error::Invalid("turn was never parked".into()))?;
        if let Some(receipt) = &owner.receipt {
            return Ok(serde_json::from_str(receipt)?);
        }
        crate::require(
            !matches!(outcome, TurnStatus::Running | TurnStatus::Parked),
            "a parked turn finishes with a terminal status",
        )?;
        if outcome != TurnStatus::Cancelled {
            if owner.stage == ParkStage::Claimed {
                crate::require(
                    owner.claim.as_deref() == claim,
                    "another claim owns this parked turn",
                )?;
            } else {
                crate::require(
                    claim.is_none() && outcome == TurnStatus::Failed,
                    "claim the parked turn before finishing it",
                )?;
            }
        }
        let claimed = owner.stage == ParkStage::Claimed;
        if let Some(task) = &owner.task
            && (!claimed || outcome == TurnStatus::Cancelled)
        {
            let ended = if outcome == TurnStatus::Cancelled {
                status::CANCELLED
            } else {
                status::FAILED
            };
            tx.execute(
                "UPDATE tasks SET status=?2 WHERE id=?1
                   AND (status='waiting' OR (?4 AND status IN ('queued','working','reviewing',?5)))
                   AND coalesce((SELECT generation FROM task_inputs WHERE task_id=?1),0)=?3",
                params![task, ended, owner.generation, claimed, owner.prior],
            )?;
        }
        tx.execute(
            "UPDATE turns SET status=?2,error=?3,finished_ms=?4 WHERE id=?1",
            params![turn, outcome.as_str(), error, now_ms()],
        )?;
        let mut payload = serde_json::json!({"role": owner.role, "status": outcome, "error": error, "parks": owner.attempts});
        if let (Some(payload), Value::Object(details)) = (payload.as_object_mut(), details) {
            payload.extend(details);
        }
        let event = park_event(
            &tx,
            (turn, &owner.conversation, owner.plan.as_deref()),
            "turn_finished",
            payload,
        )?;
        let receipt = ParkReceipt {
            turn: turn.into(),
            status: outcome,
            error: error.map(str::to_owned),
            event,
        };
        tx.execute(
            "UPDATE parked_turns SET stage='settled',claim=NULL,receipt=?2,updated_ms=?3 WHERE turn_id=?1",
            params![turn, serde_json::to_string(&receipt)?, now_ms()],
        )?;
        tx.commit()?;
        Ok(receipt)
    }

    pub(in crate::lean) fn park_receipt(&self, turn: &str) -> Result<Option<ParkReceipt>> {
        read_owner(&self.db(), turn)?
            .and_then(|owner| owner.receipt)
            .map(|receipt| serde_json::from_str(&receipt).map_err(Into::into))
            .transpose()
    }

    /// The park record of a turn, settled ones included.
    pub(in crate::lean) fn parked_turn(&self, turn: &str) -> Result<Option<ParkedTurn>> {
        let db = self.db();
        read_owner(&db, turn)?
            .map(|_| self.load_parked(&db, turn))
            .transpose()
    }

    /// The unsettled park owning a role in a conversation; a task role names
    /// its task, so this is the exact scope that must not start another turn.
    pub(in crate::lean) fn park_owner(
        &self,
        conversation: &str,
        role: &str,
    ) -> Result<Option<String>> {
        Ok(self
            .db()
            .query_row(
                "SELECT turn_id FROM parked_turns
                 WHERE conversation_id=?1 AND role=?2 AND stage<>'settled'",
                params![conversation, role],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// Unsettled parked turns, narrowed to a conversation, plan or task.
    pub(in crate::lean) fn unsettled_parks(
        &self,
        conversation: Option<&str>,
        plan: Option<&str>,
        task: Option<&str>,
    ) -> Result<Vec<String>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT turn_id FROM parked_turns WHERE stage<>'settled'
               AND (?1 IS NULL OR conversation_id=?1) AND (?2 IS NULL OR plan_id=?2)
               AND (?3 IS NULL OR task_id=?3) ORDER BY reset_at_ms,rowid",
        )?;
        let turns = statement
            .query_map(params![conversation, plan, task], |row| row.get(0))?
            .collect::<std::result::Result<_, _>>()?;
        Ok(turns)
    }

    fn load_parked(&self, db: &Connection, turn: &str) -> Result<ParkedTurn> {
        let owner =
            read_owner(db, turn)?.ok_or_else(|| Error::Invalid("turn was never parked".into()))?;
        let (saved, reset_at_ms, raw_line, raw_screen, round, identity): (
            String,
            Option<i64>,
            String,
            String,
            Option<u32>,
            Option<String>,
        ) = db.query_row(
            "SELECT p.context,p.reset_at_ms,p.raw_line,p.raw_screen,p.round,t.session_id
             FROM parked_turns p JOIN turns t ON t.id=p.turn_id WHERE p.turn_id=?1",
            [turn],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            },
        )?;
        let saved: Saved<Reference> = serde_json::from_str(&saved)?;
        let context = Self::read_run_context(db, &owner.conversation, turn)?
            .ok_or_else(|| Error::Invalid("parked turn lost its run context".into()))?;
        let original = read_submission(db, turn, true)?
            .ok_or_else(|| Error::Invalid("parked turn lost its prompt".into()))?;
        let task = owner.task.map(|id| ParkedTask {
            id,
            round: round.unwrap_or_default(),
            generation: owner.generation.unwrap_or_default(),
            prior_status: owner.prior.unwrap_or_default(),
        });
        Ok(ParkedTurn {
            context,
            plan_id: owner.plan,
            task,
            stage: owner.stage,
            policy: saved.policy,
            session_scope: saved.session_scope,
            spec: saved.spec,
            attribution: saved.attribution,
            continuation: saved.continuation,
            inputs: saved.inputs,
            reset_at_ms,
            raw_line,
            raw_screen: crate::lean::content::Content::reference(&raw_screen)?,
            attempts: owner.attempts,
            identity,
            original,
            resumed: read_submission(db, turn, false)?,
            launches: read_launches(db, turn)?,
        })
    }
}

/// Moves the turn's task to `waiting`, returning what a wake restores.
fn park_task(tx: &Transaction<'_>, turn: &str) -> Result<Option<ParkedTask>> {
    let task = tx
        .query_row(
            "SELECT k.id,s.round,i.generation,k.status,coalesce(x.generation,0)
             FROM turn_scopes s JOIN tasks k ON k.id=s.task_id
             JOIN turn_inputs i ON i.turn_id=s.turn_id
             LEFT JOIN task_inputs x ON x.task_id=k.id WHERE s.turn_id=?1",
            [turn],
            |row| {
                Ok((
                    ParkedTask {
                        id: row.get(0)?,
                        round: row.get(1)?,
                        generation: row.get(2)?,
                        prior_status: row.get(3)?,
                    },
                    row.get::<_, i64>(4)?,
                ))
            },
        )
        .optional()?;
    let Some((task, generation)) = task else {
        return Ok(None);
    };
    crate::require(
        task.generation == generation && !status::finished(&task.prior_status),
        "the task no longer accepts this turn",
    )?;
    tx.execute("UPDATE tasks SET status='waiting' WHERE id=?1", [&task.id])?;
    Ok(Some(task))
}

fn launch_authority(db: &Connection, turn: &str) -> Result<LaunchAuthority> {
    let (identity, phase, settled): (Option<String>, u8, bool) = db.query_row(
        "SELECT t.session_id,
            coalesce((SELECT phase FROM turn_submissions WHERE turn_id=t.id AND attempt=0),0),
            EXISTS(SELECT 1 FROM parked_turns WHERE turn_id=t.id AND stage='settled')
         FROM turns t WHERE t.id=?1",
        [turn],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    Ok(match (state_of(phase), identity) {
        _ if settled => LaunchAuthority::Settled,
        (SubmissionState::Completed, _) => LaunchAuthority::Settled,
        (SubmissionState::ProvenUnsubmitted, identity) => {
            LaunchAuthority::OriginalPrompt { identity }
        }
        (_, Some(identity)) => LaunchAuthority::ResumeOnly { identity },
        (_, None) => LaunchAuthority::Blocked,
    })
}

fn read_submission(db: &Connection, turn: &str, original: bool) -> Result<Option<Submission>> {
    let row: Option<(u32, u8, String, String, Option<String>)> = db
        .query_row(
            "SELECT attempt,phase,prompt,evidence,receipt FROM turn_submissions
             WHERE turn_id=?1 AND (attempt=0)=?2 ORDER BY attempt DESC LIMIT 1",
            params![turn, original],
            |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                ))
            },
        )
        .optional()?;
    row.map(|(attempt, phase, prompt, evidence, receipt)| {
        Ok(Submission {
            attempt,
            state: state_of(phase),
            prompt: crate::lean::content::Content::reference(&prompt)?,
            evidence: serde_json::from_str(&evidence)?,
            receipt,
        })
    })
    .transpose()
}

fn find_launch(
    db: &Connection,
    turn: &str,
    invocation: &str,
) -> Result<Option<(i64, LaunchEvidence)>> {
    db.query_row(
        "SELECT rowid,evidence FROM turn_launches
         WHERE turn_id=?1 AND json_extract(evidence,'$.invocation')=?2",
        params![turn, invocation],
        |row| Ok((row.get(0)?, row.get::<_, String>(1)?)),
    )
    .optional()?
    .map(|(row, evidence)| Ok((row, serde_json::from_str(&evidence)?)))
    .transpose()
}

fn read_launches(db: &Connection, turn: &str) -> Result<Vec<LaunchEvidence>> {
    db.prepare("SELECT evidence FROM turn_launches WHERE turn_id=?1 ORDER BY rowid")?
        .query_map([turn], |row| row.get::<_, String>(0))?
        .map(|row| Ok(serde_json::from_str(&row?)?))
        .collect()
}
