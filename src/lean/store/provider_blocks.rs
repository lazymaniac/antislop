use super::agent_exchange::{invalidate_open_questions_tx, turn_result_tx};
use super::mail_and_events::log_turn_event;
use super::review_risks::{ReviewPin, ReviewTurnOrigin};
use super::sessions_and_plans::recovery::close_open_approvals;
use super::*;
use crate::lean::agent::persisted_error;
use crate::lean::native::blocks::{BlockCause, ProviderBlock};
use crate::lean::task_role;
use crate::require;
use rusqlite::{Transaction, TransactionBehavior};
use serde_json::json;
#[cfg(test)]
use std::cell::Cell;
use std::collections::HashMap;
use std::time::Duration;

/// How long a block that announced no reset time is remembered.
pub(in crate::lean) const UNKNOWN_RESET_WAIT: Duration = Duration::from_secs(5 * 60);

/// SQL that holds for a turn `t` that started no CLI: it was passed over before
/// a launch, or it took over a turn and has not started its own CLI yet.
macro_rules! started_no_cli {
    () => {
        "(EXISTS(SELECT 1 FROM events p WHERE p.conversation_id=t.conversation_id
            AND p.turn_id=t.id AND p.kind='agent_switched'
            AND json_extract(p.payload,'$.launched')=0)
          OR NOT EXISTS(SELECT 1 FROM events s WHERE s.conversation_id=t.conversation_id
              AND s.turn_id=t.id AND s.kind='turn_started')
            AND EXISTS(SELECT 1 FROM events w WHERE w.conversation_id=t.conversation_id
              AND w.kind='agent_switched' AND json_extract(w.payload,'$.to_turn')=t.id))"
    };
}
pub(in crate::lean) use started_no_cli;

pub(in crate::lean) const ANOTHER_PROFILE_RAN_SINCE: &str = concat!(
    "
    WITH last AS (
      SELECT started_ms,rowid AS id FROM turns
      WHERE conversation_id=?1 AND role=?2 AND session_id=?3
      ORDER BY started_ms DESC,rowid DESC LIMIT 1
    )
    SELECT EXISTS(SELECT 1 FROM last, turns t
      JOIN events e ON e.conversation_id=t.conversation_id AND e.turn_id=t.id
        AND e.kind='turn_queued'
      WHERE t.conversation_id=?1 AND t.role=?2
        AND (t.started_ms,t.rowid)>(last.started_ms,last.id)
        AND json_extract(e.payload,'$.profile') IS NOT ?4
        AND NOT ",
    started_no_cli!(),
    ")"
);

#[derive(Debug, Clone, Copy)]
pub(in crate::lean) struct Learned<'a> {
    pub(in crate::lean) signature: &'a str,
    pub(in crate::lean) at_ms: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::lean) enum SwitchOutcome {
    /// The blocked turn is failed and this successor is running.
    Switched(Turn),
    /// The blocked turn already recorded this encoded result; nothing changed.
    ResultRecorded(String),
}

pub(in crate::lean) struct SwitchRequest<'a> {
    pub(in crate::lean) blocked_turn: &'a str,
    pub(in crate::lean) role: &'a str,
    pub(in crate::lean) from_profile: &'a str,
    pub(in crate::lean) from_provider: &'a str,
    pub(in crate::lean) to_profile: &'a str,
    pub(in crate::lean) to_provider: &'a str,
    pub(in crate::lean) block: &'a ProviderBlock,
    pub(in crate::lean) learned: Option<Learned<'a>>,
    /// Whether the blocked CLI was started before it was found blocked.
    pub(in crate::lean) launched: bool,
    pub(in crate::lean) prompt_bytes: Option<usize>,
    pub(in crate::lean) upto_message: u64,
    pub(in crate::lean) plan_id: Option<&'a str>,
}

struct BlockedTurn {
    conversation: String,
    role: String,
    status: String,
    upto_message: u64,
    plan_id: Option<String>,
}

pub(in crate::lean) fn steered_requeued(role: &str, ids: &[u64]) -> Value {
    json!({
        "recipient": role,
        "ids": ids,
        "reason": "typed into a turn that ended without a result; it goes again with the next turn",
        "state": "queued",
    })
}

pub(super) fn refuse_switched_turn_tx(db: &Connection, turn: &str) -> Result<()> {
    require(
        !has_switch_tx(db, turn, "turn_id=?1")?,
        "this turn was switched to another agent; its successor records the result",
    )
}

fn has_switch_tx(db: &Connection, turn: &str, linked_by: &str) -> Result<bool> {
    Ok(db.query_row(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id=(SELECT conversation_id FROM turns WHERE id=?1)
               AND kind='agent_switched' AND {linked_by})"
        ),
        [turn],
        |row| row.get(0),
    )?)
}

impl Store {
    /// The encoded result `turn` recorded through its tool, if it did.
    pub(in crate::lean) fn recorded_turn_result(&self, turn: &str) -> Result<Option<String>> {
        turn_result_tx(&self.db(), turn)
    }

    pub(in crate::lean) fn switch_turn(&self, request: SwitchRequest<'_>) -> Result<SwitchOutcome> {
        let mut db = self.db();
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(result) = turn_result_tx(&tx, request.blocked_turn)? {
            return Ok(SwitchOutcome::ResultRecorded(result));
        }
        let blocked = blocked_turn_tx(&tx, &request)?;
        let now = now_ms();
        let reason = persisted_error(&request.block.reason);
        Self::finish_turn_tx(
            &tx,
            request.blocked_turn,
            TurnStatus::Failed,
            Some(&reason),
            now,
        )?;
        let steered = Self::requeue_steered_tx(&tx, request.blocked_turn)?;
        invalidate_open_questions_tx(&tx, request.blocked_turn)?;
        close_open_approvals(&tx, Some(request.blocked_turn), "agent_switched")?;
        let successor = Self::successor_turn_tx(&tx, &blocked, &request)?;
        let successor = hand_over_work_tx(&tx, request.blocked_turn, successor)?;
        if let Some(learned) = request.learned {
            refresh_unlifted_block_on(&tx, learned, request.block)?;
        }

        let event = |kind: &str, payload: Value| {
            log_turn_event(
                &tx,
                &blocked.conversation,
                request.blocked_turn,
                blocked.plan_id.as_deref(),
                kind,
                &payload,
                now,
            )
        };
        if !steered.is_empty() {
            event(
                "mail_delivery_failed",
                steered_requeued(&blocked.role, &steered),
            )?;
        }
        event(
            "turn_finished",
            json!({
                "role": blocked.role,
                "status": TurnStatus::Failed,
                "error": reason,
                "prompt_bytes": request.prompt_bytes,
                "switched_to": successor.id,
            }),
        )?;
        event(
            "agent_switched",
            json!({
                "role": blocked.role,
                "from_profile": request.from_profile,
                "from_provider": request.from_provider,
                "to_profile": request.to_profile,
                "to_provider": request.to_provider,
                "cause": request.block.cause.name(),
                "reason": reason,
                "resets_at_ms": request.block.resets_at_ms,
                "from_turn": request.blocked_turn,
                "to_turn": successor.id,
                "launched": request.launched,
            }),
        )?;
        tx.commit()?;
        Ok(SwitchOutcome::Switched(successor))
    }

    pub(in crate::lean) fn save_provider_block(
        &self,
        learned: Learned<'_>,
        block: &ProviderBlock,
    ) -> Result<()> {
        save_provider_block_on(&self.db(), learned, block)
    }

    pub(in crate::lean) fn remembered_block(
        &self,
        signature: &str,
        now_ms: i64,
    ) -> Result<Option<ProviderBlock>> {
        let row: Option<(String, String, i64, i64)> = self
            .db()
            .query_row(
                "SELECT cause,reason,blocked_ms,expires_ms FROM provider_blocks
                 WHERE signature=?1 AND expires_ms>?2",
                params![signature, now_ms],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        row.map(|(cause, reason, blocked_ms, expires_ms)| {
            let cause = BlockCause::parse(&cause)
                .ok_or_else(|| Error::Invalid(format!("unknown block cause {cause}")))?;
            let announced = expires_ms != unannounced_expiry(blocked_ms);
            Ok(ProviderBlock {
                cause,
                reason,
                resets_at_ms: announced.then_some(expires_ms),
            })
        })
        .transpose()
    }

    pub(in crate::lean) fn lift_provider_block(
        &self,
        signature: &str,
        before_ms: i64,
    ) -> Result<()> {
        self.db().execute(
            "DELETE FROM provider_blocks WHERE signature=?1 AND blocked_ms<?2",
            params![signature, before_ms],
        )?;
        Ok(())
    }

    pub(in crate::lean) fn is_switch_successor(&self, turn: &str) -> Result<bool> {
        has_switch_tx(&self.db(), turn, "json_extract(payload,'$.to_turn')=?1")
    }

    /// Whether the role's last turn that started a CLI had taken over a turn
    /// and was interrupted.
    pub(in crate::lean) fn fallback_was_cut_off(
        &self,
        conversation: &str,
        role: &str,
    ) -> Result<bool> {
        let query = concat!(
            "SELECT t.id,t.status FROM turns t WHERE t.conversation_id=?1 AND t.role=?2 AND NOT ",
            started_no_cli!(),
            " ORDER BY t.started_ms DESC,t.rowid DESC LIMIT 1"
        );
        let last: Option<(String, String)> = self
            .db()
            .query_row(query, [conversation, role], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .optional()?;
        match last {
            Some((turn, status)) if status == TurnStatus::Interrupted.as_str() => {
                self.is_switch_successor(&turn)
            }
            _ => Ok(false),
        }
    }

    pub(in crate::lean) fn fell_back(&self, conversation: &str, role: &str) -> Result<bool> {
        Ok(self.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id=?1 AND kind='agent_switched'
               AND json_extract(payload,'$.role')=?2)",
            [conversation, role],
            |row| row.get(0),
        )?)
    }

    pub(in crate::lean) fn another_profile_ran_since(
        &self,
        conversation: &str,
        role: &str,
        session: &str,
        profile: &str,
    ) -> Result<bool> {
        Ok(self.db().query_row(
            ANOTHER_PROFILE_RAN_SINCE,
            [conversation, role, session, profile],
            |row| row.get(0),
        )?)
    }

    fn successor_turn_tx(
        tx: &Transaction<'_>,
        blocked: &BlockedTurn,
        request: &SwitchRequest<'_>,
    ) -> Result<Turn> {
        let Some((task, true)) = task_role(&blocked.role) else {
            return Self::insert_turn(
                tx,
                &blocked.conversation,
                &blocked.role,
                request.to_provider,
                blocked.upto_message,
                blocked.plan_id.clone(),
                None,
                None,
            );
        };
        let reviewed_generation = tx.query_row(
            "SELECT generation FROM turn_inputs WHERE turn_id=?1",
            [request.blocked_turn],
            |row| row.get(0),
        )?;
        Self::register_review_turn_tx(
            tx,
            ReviewTurnRequest {
                conversation: &blocked.conversation,
                task,
                provider: request.to_provider,
                upto_message: blocked.upto_message,
                plan_id: blocked.plan_id.as_deref(),
                expected_generation: reviewed_generation,
            },
            ReviewPin::RequirePinned,
            ReviewTurnOrigin::default(),
        )
    }
}

/// Gives `successor` what the blocked turn worked for and the interruption it
/// continued, so that a later stop or restart finds them under the live turn.
fn hand_over_work_tx(tx: &Transaction<'_>, blocked: &str, successor: Turn) -> Result<Turn> {
    tx.execute(
        "INSERT INTO turn_assignments(turn_id,owner_kind,owner_id,payload,request_key,binding,event_floor)
         SELECT ?2,owner_kind,owner_id,payload,request_key,binding,event_floor
         FROM turn_assignments WHERE turn_id=?1",
        [blocked, &successor.id],
    )?;
    tx.execute(
        "UPDATE interruption_claims SET successor_turn_id=?2
         WHERE successor_turn_id=?1 AND disposition='successor'",
        [blocked, &successor.id],
    )?;
    let recovery_origin = tx.query_row(
        "UPDATE turns SET recovery_origin=(SELECT recovery_origin FROM turns WHERE id=?1)
         WHERE id=?2 RETURNING recovery_origin",
        [blocked, &successor.id],
        |row| row.get(0),
    )?;
    Ok(Turn {
        recovery_origin,
        ..successor
    })
}

fn unannounced_expiry(blocked_ms: i64) -> i64 {
    blocked_ms.saturating_add(UNKNOWN_RESET_WAIT.as_millis() as i64)
}

fn save_provider_block_on(
    db: &Connection,
    learned: Learned<'_>,
    block: &ProviderBlock,
) -> Result<()> {
    write_provider_block_on(
        db,
        "INSERT INTO provider_blocks(signature,cause,reason,blocked_ms,expires_ms)
         VALUES(?1,?2,?3,?4,?5)
         ON CONFLICT(signature) DO UPDATE SET cause=excluded.cause,reason=excluded.reason,
           blocked_ms=excluded.blocked_ms,expires_ms=excluded.expires_ms
           WHERE excluded.blocked_ms>=provider_blocks.blocked_ms",
        learned,
        block,
    )
}

fn refresh_unlifted_block_on(
    db: &Connection,
    learned: Learned<'_>,
    block: &ProviderBlock,
) -> Result<()> {
    write_provider_block_on(
        db,
        "UPDATE provider_blocks SET cause=?2,reason=?3,blocked_ms=?4,expires_ms=?5
         WHERE signature=?1 AND blocked_ms<=?4",
        learned,
        block,
    )
}

fn write_provider_block_on(
    db: &Connection,
    statement: &str,
    learned: Learned<'_>,
    block: &ProviderBlock,
) -> Result<()> {
    db.execute(
        statement,
        params![
            learned.signature,
            block.cause.name(),
            persisted_error(&block.reason),
            learned.at_ms,
            block
                .resets_at_ms
                .unwrap_or_else(|| unannounced_expiry(learned.at_ms)),
        ],
    )?;
    Ok(())
}

#[derive(Default)]
pub(in crate::lean) struct SwitchedTurn {
    profile: Option<String>,
    switched_to: Option<String>,
}

impl SwitchedTurn {
    pub(in crate::lean) fn name(
        &self,
        profile: &mut Option<String>,
        switched_to: &mut Option<String>,
    ) {
        *profile = profile.take().or_else(|| self.profile.clone());
        switched_to.clone_from(&self.switched_to);
    }
}

pub(in crate::lean) type SwitchedTurns = HashMap<String, SwitchedTurn>;

#[cfg(test)]
thread_local! {
    pub(in crate::lean) static SWITCH_READS: Cell<usize> = const { Cell::new(0) };
}

pub(in crate::lean) fn switched_turns(
    db: &Connection,
    conversation: &str,
) -> Result<SwitchedTurns> {
    #[cfg(test)]
    SWITCH_READS.set(SWITCH_READS.get() + 1);
    let mut statement = db.prepare(
        "SELECT payload FROM events WHERE conversation_id=?1 AND kind='agent_switched' ORDER BY seq",
    )?;
    let mut rows = statement.query([conversation])?;
    let mut turns = HashMap::<String, SwitchedTurn>::new();
    while let Some(row) = rows.next()? {
        let payload: Value = serde_json::from_str(&row.get::<_, String>(0)?)?;
        let text = |field: &str| payload[field].as_str().map(str::to_owned);
        if let Some(from) = text("from_turn") {
            let turn = turns.entry(from).or_default();
            turn.profile = text("from_profile");
            turn.switched_to = text("to_turn");
        }
        if let Some(to) = text("to_turn") {
            turns.entry(to).or_default().profile = text("to_profile");
        }
    }
    Ok(turns)
}

pub(super) fn name_switched_turns(
    db: &Connection,
    conversation: &str,
    sessions: &mut [SessionInfo],
) -> Result<()> {
    apply_switched_turns(&switched_turns(db, conversation)?, sessions);
    Ok(())
}

pub(super) fn apply_switched_turns(switched: &SwitchedTurns, sessions: &mut [SessionInfo]) {
    for session in sessions {
        if let Some(turn) = switched.get(&session.turn_id) {
            turn.name(&mut session.profile, &mut session.switched_to);
        }
    }
}

fn blocked_turn_tx(tx: &Transaction<'_>, request: &SwitchRequest<'_>) -> Result<BlockedTurn> {
    let blocked = tx
        .query_row(
            "SELECT conversation_id,role,status,upto_message,plan_id FROM turns WHERE id=?1",
            [request.blocked_turn],
            |row| {
                Ok(BlockedTurn {
                    conversation: row.get(0)?,
                    role: row.get(1)?,
                    status: row.get(2)?,
                    upto_message: row.get::<_, i64>(3)? as u64,
                    plan_id: row.get(4)?,
                })
            },
        )
        .optional()?
        .ok_or_else(|| Error::Invalid(format!("no turn {}", request.blocked_turn)))?;
    require(
        blocked.status == TurnStatus::Running.as_str(),
        &format!(
            "cannot switch turn {}: it is {}, not running",
            request.blocked_turn, blocked.status
        ),
    )?;
    require(
        blocked.role == request.role
            && blocked.upto_message == request.upto_message
            && request
                .plan_id
                .is_none_or(|plan| blocked.plan_id.as_deref() == Some(plan)),
        "switch request does not match the blocked turn's role, message and plan",
    )?;
    Ok(blocked)
}
