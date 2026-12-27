//! Durable, generation-scoped reviewer risk selections.
//!
//! A selection is an ordered list of `(id, rendered text)` pairs taken from
//! the risk catalog. It is pinned once per task input generation: the first
//! insertion wins and later candidates for the same generation return the
//! original. An explicitly empty selection is a real pin, distinct from
//! having no selection at all.
//!
//! A `task_review_risk_bindings` marker records that a generation is bound
//! to the `v1` pin format. The marker and the `task_review_risks` payload
//! are independent rows created atomically; a marker without a payload (or
//! a payload without a marker) is invalid, never a silent fallback. Turn
//! bindings record the exact turn/task/generation a marked review turn was
//! registered under, in the same transaction as `turn_scopes`/`turn_inputs`.

use super::*;

pub const REVIEW_RISK_BINDING_FORMAT: &str = "v1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewRiskSelection {
    pub id: String,
    pub text: String,
}

impl ReviewRiskSelection {
    pub fn new(id: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
        }
    }
}

impl From<(String, String)> for ReviewRiskSelection {
    fn from((id, text): (String, String)) -> Self {
        Self { id, text }
    }
}

impl From<ReviewRiskSelection> for (String, String) {
    fn from(risk: ReviewRiskSelection) -> Self {
        (risk.id, risk.text)
    }
}

/// Typed outcome of looking up a generation's risk selection.
///
/// `Unreviewed` means the generation has never been reviewed and has no
/// binding. `Legacy` means an unmarked pre-activation reviewer registration
/// exists and the original shipped defaults are derived from the retained
/// source spec. `Pinned` means a binding marker and a payload exist; an
/// empty list is a pinned selection, not an absence. A marked generation
/// or turn with a missing, unpaired or malformed binding is an `Err`,
/// never a fallback to defaults or active configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewRiskBinding {
    Unreviewed,
    Legacy(Vec<ReviewRiskSelection>),
    Pinned(Vec<ReviewRiskSelection>),
}

impl ReviewRiskBinding {
    pub fn risks(&self) -> Option<&[ReviewRiskSelection]> {
        match self {
            Self::Unreviewed => None,
            Self::Legacy(risks) | Self::Pinned(risks) => Some(risks),
        }
    }
}

fn validate_candidate(candidate: &[ReviewRiskSelection]) -> Result<()> {
    crate::config::review_risks::validate_admission(
        candidate
            .iter()
            .map(|risk| (risk.id.as_str(), risk.text.as_str())),
    )
    .map(|_| ())
    .map_err(|error| {
        Error::Invalid(format!(
            "invalid new review risk selection: {error}; use unique R-plus-digits IDs, nonblank control-free rendered text, and the documented byte limits"
        ))
    })
}

fn encode_risks(risks: &[ReviewRiskSelection]) -> Result<String> {
    crate::config::review_risks::encode_selection(
        risks
            .iter()
            .map(|risk| (risk.id.as_str(), risk.text.as_str())),
    )
}

fn decode_risks(raw: &str) -> Result<Vec<ReviewRiskSelection>> {
    // Use the duplicate-key-rejecting JSON decoder as well as the structural
    // checks below. Historical size limits are intentionally not applied
    // here: old pins remain readable without rewriting their obligations.
    let parsed: Value = crate::transport::decode(raw.as_bytes()).map_err(|error| {
        Error::Invalid(format!("malformed retained review risk selection: {error}"))
    })?;
    let Some(items) = parsed.as_array() else {
        return Err(Error::Invalid(
            "malformed retained review risk selection: expected a JSON array of {id,text} pairs"
                .into(),
        ));
    };
    let mut risks = Vec::with_capacity(items.len());
    for item in items {
        let Some(object) = item.as_object() else {
            return Err(Error::Invalid(
                "malformed retained review risk selection: entries must be objects".into(),
            ));
        };
        crate::require(
            object.len() == 2 && object.contains_key("id") && object.contains_key("text"),
            "malformed retained review risk selection: entries need exactly id and text",
        )?;
        let (Some(id), Some(text)) = (object["id"].as_str(), object["text"].as_str()) else {
            return Err(Error::Invalid(
                "malformed retained review risk selection: id and text must be strings".into(),
            ));
        };
        risks.push(ReviewRiskSelection {
            id: id.to_owned(),
            text: text.to_owned(),
        });
    }
    crate::config::review_risks::validate_selection_structure(
        risks
            .iter()
            .map(|risk| (risk.id.as_str(), risk.text.as_str())),
    )
    .map_err(|error| {
        Error::Invalid(format!("malformed retained review risk selection: {error}"))
    })?;
    Ok(risks)
}

pub(crate) fn task_exists_tx(tx: &Connection, task: &str) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM tasks WHERE id=?1)",
        [task],
        |row| row.get(0),
    )?)
}

pub(crate) fn task_belongs_tx(tx: &Connection, task: &str, conversation: &str) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM tasks WHERE id=?1 AND conversation_id=?2)",
        params![task, conversation],
        |row| row.get(0),
    )?)
}

pub(crate) fn current_generation_tx(tx: &Connection, task: &str) -> Result<i64> {
    Ok(tx.query_row(
        "SELECT coalesce((SELECT generation FROM task_inputs WHERE task_id=?1), 0)",
        [task],
        |row| row.get(0),
    )?)
}

pub(crate) fn marker_format_tx(
    tx: &Connection,
    task: &str,
    generation: i64,
) -> Result<Option<String>> {
    Ok(tx
        .query_row(
            "SELECT format FROM task_review_risk_bindings WHERE task_id=?1 AND generation=?2",
            params![task, generation],
            |row| row.get(0),
        )
        .optional()?)
}

pub(crate) fn pin_json_tx(tx: &Connection, task: &str, generation: i64) -> Result<Option<String>> {
    Ok(tx
        .query_row(
            "SELECT risks FROM task_review_risks WHERE task_id=?1 AND generation=?2",
            params![task, generation],
            |row| row.get(0),
        )
        .optional()?)
}

fn require_format(format: &str, task: &str, generation: i64) -> Result<()> {
    crate::require(
        format == REVIEW_RISK_BINDING_FORMAT,
        &format!(
            "invalid review risk binding format {format:?} for task {task} generation {generation}; expected {REVIEW_RISK_BINDING_FORMAT:?}"
        ),
    )?;
    Ok(())
}

/// Shared marker/pin pairing rule: both present (decoded, format-checked)
/// is a pin; exactly one present is an unpaired-data error; neither is
/// `Ok(None)` for the caller to classify (legacy vs unreviewed vs marked
/// by a surviving turn binding).
fn paired_binding(
    format: Option<String>,
    pin: Option<String>,
    task: &str,
    generation: i64,
) -> Result<Option<Vec<ReviewRiskSelection>>> {
    match (format, pin) {
        (Some(format), Some(pin)) => {
            require_format(&format, task, generation)?;
            Ok(Some(decode_risks(&pin)?))
        }
        (Some(_), None) => Err(Error::Invalid(format!(
            "review risk binding for task {task} generation {generation} is marked but its pin is missing; restore the pin or repair the binding instead of falling back to defaults"
        ))),
        (None, Some(_)) => Err(Error::Invalid(format!(
            "review risk pin for task {task} generation {generation} has no binding marker; unpaired retained data must be repaired, not used"
        ))),
        (None, None) => Ok(None),
    }
}

fn paired_binding_tx(
    tx: &Connection,
    task: &str,
    generation: i64,
) -> Result<Option<Vec<ReviewRiskSelection>>> {
    paired_binding(
        marker_format_tx(tx, task, generation)?,
        pin_json_tx(tx, task, generation)?,
        task,
        generation,
    )
}

/// True when a marked review turn was registered for this generation, so
/// its generation marker/pin are required rather than legacy-derivable.
pub(crate) fn marked_by_turn_tx(tx: &Connection, task: &str, generation: i64) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM turn_review_risk_bindings WHERE task_id=?1 AND generation=?2)",
        params![task, generation],
        |row| row.get(0),
    )?)
}

fn required_binding_missing_error(task: &str, generation: i64) -> Error {
    Error::Invalid(format!(
        "review risk binding for task {task} generation {generation} is required by a marked review turn but its marker and pin are missing; restore the binding instead of falling back to defaults"
    ))
}

pub(crate) fn has_legacy_reviewer_tx(tx: &Connection, task: &str, generation: i64) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM turns t JOIN turn_scopes s ON s.turn_id=t.id JOIN turn_inputs i ON i.turn_id=t.id WHERE s.task_id=?1 AND i.generation=?2 AND t.role='reviewer:'||?1)",
        params![task, generation],
        |row| row.get(0),
    )?)
}

pub(crate) fn retained_contract_tx(
    tx: &Connection,
    task: &str,
) -> Result<crate::lean::tasks::TaskContract> {
    let spec: Option<String> = tx
        .query_row(
            "SELECT spec FROM task_contracts WHERE task_id=?1 ORDER BY version DESC LIMIT 1",
            [task],
            |row| row.get(0),
        )
        .optional()?
        .or_else(|| {
            tx.query_row("SELECT spec FROM tasks WHERE id=?1", [task], |row| {
                row.get(0)
            })
            .optional()
            .ok()
            .flatten()
        });
    let Some(spec) = spec else {
        return Err(Error::Invalid(format!(
            "no retained source spec for task {task} to derive legacy review risks"
        )));
    };
    serde_json::from_str(&spec).map_err(|error| {
        Error::Invalid(format!(
            "malformed retained source spec for task {task}: {error}"
        ))
    })
}

pub(crate) fn legacy_defaults_tx(tx: &Connection, task: &str) -> Result<Vec<ReviewRiskSelection>> {
    let contract = retained_contract_tx(tx, task)?;
    Ok(crate::lean::risks::default_for_task(&contract)
        .into_iter()
        .map(Into::into)
        .collect())
}

fn insert_raw_marker_and_pin_tx(
    tx: &rusqlite::Transaction<'_>,
    task: &str,
    generation: i64,
    encoded: &str,
) -> Result<()> {
    tx.execute(
        "INSERT INTO task_review_risk_bindings(task_id,generation,format) VALUES(?1,?2,?3)",
        params![task, generation, REVIEW_RISK_BINDING_FORMAT],
    )?;
    tx.execute(
        "INSERT INTO task_review_risks(task_id,generation,risks) VALUES(?1,?2,?3)",
        params![task, generation, encoded],
    )?;
    Ok(())
}

fn insert_marker_and_pin_tx(
    tx: &rusqlite::Transaction<'_>,
    task: &str,
    generation: i64,
    risks: &[ReviewRiskSelection],
) -> Result<()> {
    let encoded = encode_risks(risks)?;
    insert_raw_marker_and_pin_tx(tx, task, generation, &encoded)
}

/// Admit a newly created pin only after the same candidate and encoding
/// checks used by the public pin API. Carry uses the raw insertion above so
/// a historical, structurally valid selection is copied without applying
/// new limits or normalizing its obligations.
fn insert_admitted_marker_and_pin_tx(
    tx: &rusqlite::Transaction<'_>,
    task: &str,
    generation: i64,
    risks: &[ReviewRiskSelection],
) -> Result<()> {
    validate_candidate(risks)?;
    insert_marker_and_pin_tx(tx, task, generation, risks)
}

/// Resolve a generation's selection inside `tx`, pinning it if this is the
/// first insertion. Pinned generations return the original; legacy-reviewed
/// generations pin the derived defaults (never the candidate); genuinely
/// unreviewed generations pin the supplied candidate. Broken bindings error.
pub(crate) fn resolve_pin_tx(
    tx: &rusqlite::Transaction<'_>,
    task: &str,
    generation: i64,
    candidate: &[ReviewRiskSelection],
) -> Result<Vec<ReviewRiskSelection>> {
    crate::require(
        generation >= 0,
        "review risk generation must be non-negative",
    )?;
    crate::require(task_exists_tx(tx, task)?, &format!("no task {task}"))?;
    validate_candidate(candidate)?;
    if let Some(risks) = paired_binding_tx(tx, task, generation)? {
        return Ok(risks);
    }
    if marked_by_turn_tx(tx, task, generation)? {
        return Err(required_binding_missing_error(task, generation));
    }
    if has_legacy_reviewer_tx(tx, task, generation)? {
        let risks = legacy_defaults_tx(tx, task)?;
        insert_admitted_marker_and_pin_tx(tx, task, generation, &risks)?;
        return Ok(risks);
    }
    insert_admitted_marker_and_pin_tx(tx, task, generation, candidate)?;
    Ok(candidate.to_vec())
}

/// Require an already-pinned generation (upgrading a legacy-reviewed
/// generation by pinning its derived defaults first). Unreviewed generations
/// error: they need a supplied candidate.
pub(crate) fn require_pinned_tx(
    tx: &rusqlite::Transaction<'_>,
    task: &str,
    generation: i64,
) -> Result<Vec<ReviewRiskSelection>> {
    crate::require(
        generation >= 0,
        "review risk generation must be non-negative",
    )?;
    crate::require(task_exists_tx(tx, task)?, &format!("no task {task}"))?;
    if let Some(risks) = paired_binding_tx(tx, task, generation)? {
        return Ok(risks);
    }
    if marked_by_turn_tx(tx, task, generation)? {
        return Err(required_binding_missing_error(task, generation));
    }
    if has_legacy_reviewer_tx(tx, task, generation)? {
        let risks = legacy_defaults_tx(tx, task)?;
        insert_admitted_marker_and_pin_tx(tx, task, generation, &risks)?;
        return Ok(risks);
    }
    Err(Error::Invalid(format!(
        "no pinned review risk selection for task {task} generation {generation}; pin a selection before registering a marked review turn"
    )))
}

fn binding_from_db(db: &Connection, task: &str, generation: i64) -> Result<ReviewRiskBinding> {
    crate::require(
        generation >= 0,
        "review risk generation must be non-negative",
    )?;
    crate::require(task_exists_tx(db, task)?, &format!("no task {task}"))?;
    if let Some(risks) = paired_binding_tx(db, task, generation)? {
        return Ok(ReviewRiskBinding::Pinned(risks));
    }
    if marked_by_turn_tx(db, task, generation)? {
        return Err(required_binding_missing_error(task, generation));
    }
    if has_legacy_reviewer_tx(db, task, generation)? {
        return Ok(ReviewRiskBinding::Legacy(legacy_defaults_tx(db, task)?));
    }
    Ok(ReviewRiskBinding::Unreviewed)
}

/// Where and against which input generation a marked review turn registers.
#[derive(Debug, Clone, Copy)]
pub struct ReviewTurnRequest<'a> {
    pub conversation: &'a str,
    pub task: &'a str,
    pub provider: &'a str,
    pub upto_message: u64,
    pub plan_id: Option<&'a str>,
    pub expected_generation: i64,
}

/// The workflow a review turn works for and the interrupted turn it continues.
#[derive(Default)]
pub struct ReviewTurnOrigin<'a> {
    pub assignment: Option<&'a WorkflowAssignment>,
    pub recovery_origin: Option<&'a str>,
}

pub(super) enum ReviewPin<'a> {
    Candidate(&'a [ReviewRiskSelection]),
    RequirePinned,
}

impl Store {
    /// First-insert-wins pin for `generation`, guarded by `expected_generation`.
    /// The generation must be the task's current input generation and the
    /// expected generation must match it. Returns the pinned selection
    /// (the original, when one already exists).
    pub fn get_or_pin_review_risks(
        &self,
        task: &str,
        generation: i64,
        expected_generation: i64,
        candidate: &[ReviewRiskSelection],
    ) -> Result<Vec<ReviewRiskSelection>> {
        let mut db = self.db();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        crate::require(
            expected_generation >= 0,
            "expected review risk generation must be non-negative",
        )?;
        crate::require(task_exists_tx(&tx, task)?, &format!("no task {task}"))?;
        let current = current_generation_tx(&tx, task)?;
        crate::require(
            expected_generation == current && generation == current,
            &format!(
                "review risk pin for task {task} is guarded by expected generation {expected_generation}, but the task is at generation {current} (requested {generation})"
            ),
        )?;
        let risks = resolve_pin_tx(&tx, task, generation, candidate)?;
        tx.commit()?;
        Ok(risks)
    }

    /// Typed binding lookup for a task generation. See `ReviewRiskBinding`.
    pub fn review_risk_binding(&self, task: &str, generation: i64) -> Result<ReviewRiskBinding> {
        binding_from_db(&self.db(), task, generation)
    }

    /// Typed binding lookup for an exact review turn. A marked turn
    /// requires its generation marker and pin; an unmarked historical turn
    /// remains readable through the generation lookup (legacy defaults).
    pub fn review_risk_binding_for_turn(&self, turn: &str) -> Result<ReviewRiskBinding> {
        let db = self.db();
        let role: String = db
            .query_row("SELECT role FROM turns WHERE id=?1", [turn], |row| {
                row.get::<_, String>(0)
            })
            .optional()?
            .ok_or_else(|| Error::Invalid(format!("no turn {turn}")))?;
        let Some((task, is_reviewer)) = crate::lean::task_role(&role) else {
            return Err(Error::Invalid(format!(
                "turn {turn} is not a task turn and has no review risk binding"
            )));
        };
        crate::require(
            is_reviewer,
            &format!("turn {turn} is a {role} turn, not a review turn"),
        )?;
        let task = task.to_owned();
        let generation: i64 = db
            .query_row(
                "SELECT generation FROM turn_inputs WHERE turn_id=?1",
                [turn],
                |row| row.get(0),
            )
            .optional()?
            .ok_or_else(|| {
                Error::Invalid(format!(
                    "turn {turn} has no recorded input generation for its review risk binding"
                ))
            })?;
        let scoped_task: Option<String> = db
            .query_row(
                "SELECT task_id FROM turn_scopes WHERE turn_id=?1",
                [turn],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten();
        crate::require(
            scoped_task.as_deref() == Some(task.as_str()),
            &format!("turn {turn} scope does not match reviewer task {task}"),
        )?;
        if let Some((bound_task, bound_generation, format)) = db
            .query_row(
                "SELECT task_id,generation,format FROM turn_review_risk_bindings WHERE turn_id=?1",
                [turn],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?
        {
            crate::require(
                bound_task == task && bound_generation == generation,
                &format!(
                    "turn {turn} review risk binding does not match its exact task/generation"
                ),
            )?;
            require_format(&format, &task, generation)?;
            // A marked turn must have its generation marker and pin:
            // both rows gone is an error, never a legacy-default fallback.
            let Some(risks) = paired_binding_tx(&db, &task, generation)? else {
                return Err(required_binding_missing_error(&task, generation));
            };
            return Ok(ReviewRiskBinding::Pinned(risks));
        }
        // Unmarked historical turn: the generation lookup classifies it
        // as legacy from its own registration (or unreviewed/pinned).
        binding_from_db(&db, &task, generation)
    }

    /// Ordered obligation/selected-risk projection for one generation of
    /// `task`, composed with `review_obligations` against the supplied (saved)
    /// contract. Pinned generations use the retained selection exactly;
    /// genuine legacy and genuinely unreviewed generations use the
    /// shipped-default preview selection for the saved contract. A missing
    /// required pin or corrupt binding metadata is an error, never a
    /// rebuild against the default or the active project configuration.
    /// Returns a JSON array of `{id, text}` in obligation order.
    pub fn obligation_projection(
        &self,
        task: &str,
        generation: i64,
        contract: &crate::lean::tasks::TaskContract,
    ) -> Result<Value> {
        self.obligation_projection_with_preview(task, generation, contract, || {
            Ok(crate::lean::risks::default_for_task(contract))
        })
    }

    pub(in crate::lean) fn obligation_projection_with_preview(
        &self,
        task: &str,
        generation: i64,
        contract: &crate::lean::tasks::TaskContract,
        unreviewed: impl FnOnce() -> Result<Vec<(String, String)>>,
    ) -> Result<Value> {
        let selected: Vec<(String, String)> = match self.review_risk_binding(task, generation)? {
            ReviewRiskBinding::Pinned(risks) => risks.into_iter().map(Into::into).collect(),
            // Legacy derivations use the saved contract, independently of
            // project overrides or the preview supplied by the caller.
            ReviewRiskBinding::Legacy(_) => crate::lean::risks::default_for_task(contract),
            ReviewRiskBinding::Unreviewed => unreviewed()?,
        };
        Ok(serde_json::to_value(
            crate::lean::tasks::review_obligations(contract, &selected)
                .into_iter()
                .map(|(id, text)| serde_json::json!({"id": id, "text": text}))
                .collect::<Vec<_>>(),
        )?)
    }

    /// Shared marked-turn registration: guards the expected generation,
    /// resolves or requires the pin, then writes `turns`, `turn_inputs` /
    /// `turn_scopes` and the turn binding marker in this transaction.
    pub(super) fn register_review_turn_tx(
        tx: &rusqlite::Transaction<'_>,
        request: ReviewTurnRequest<'_>,
        pin: ReviewPin<'_>,
        origin: ReviewTurnOrigin<'_>,
    ) -> Result<Turn> {
        let ReviewTurnRequest {
            conversation,
            task,
            provider,
            upto_message,
            plan_id,
            expected_generation,
        } = request;
        let resolved_plan = Self::resolve_turn_plan(tx, &format!("reviewer:{task}"), plan_id)?;
        crate::require(
            task_belongs_tx(tx, task, conversation)?,
            &format!("no task {task} in conversation {conversation}"),
        )?;
        let current = current_generation_tx(tx, task)?;
        crate::require(
            expected_generation == current,
            &format!(
                "review turn for task {task} is guarded by expected generation {expected_generation}, but the task is at generation {current}"
            ),
        )?;
        match pin {
            ReviewPin::Candidate(candidate) => {
                let _pinned = resolve_pin_tx(tx, task, current, candidate)?;
            }
            ReviewPin::RequirePinned => {
                let _pinned = require_pinned_tx(tx, task, current)?;
            }
        }
        let turn = Self::insert_turn(
            tx,
            conversation,
            &format!("reviewer:{task}"),
            provider,
            upto_message,
            resolved_plan,
            origin.assignment,
            origin.recovery_origin,
        )?;
        tx.execute(
            "INSERT INTO turn_review_risk_bindings(turn_id,task_id,generation,format) VALUES(?1,?2,?3,?4)",
            params![turn.id, task, current, REVIEW_RISK_BINDING_FORMAT],
        )?;
        Ok(turn)
    }

    /// Register a marked review turn, pinning the selection first when it
    /// is the first upgraded review for the generation. Legacy-reviewed
    /// generations pin derived defaults (candidate ignored); unreviewed
    /// generations pin `candidate`. The turn binding marker is written in
    /// the same transaction as `turn_scopes`/`turn_inputs`.
    pub fn start_review_turn(
        &self,
        request: ReviewTurnRequest<'_>,
        candidate: &[ReviewRiskSelection],
    ) -> Result<Turn> {
        self.start_review_turn_from(request, Some(candidate), ReviewTurnOrigin::default())
    }

    /// The same for a turn that records its workflow or continues another
    /// turn; without a `candidate` the generation must be pinned already.
    pub(in crate::lean) fn start_review_turn_from(
        &self,
        request: ReviewTurnRequest<'_>,
        candidate: Option<&[ReviewRiskSelection]>,
        origin: ReviewTurnOrigin<'_>,
    ) -> Result<Turn> {
        let pin = candidate.map_or(ReviewPin::RequirePinned, ReviewPin::Candidate);
        let mut db = self.db();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let turn = Self::register_review_turn_tx(&tx, request, pin, origin)?;
        tx.commit()?;
        Ok(turn)
    }

    /// Register a marked review turn for an already pinned generation.
    /// Legacy-reviewed generations are upgraded by pinning derived
    /// defaults; unreviewed generations error instead of inventing a
    /// selection. The turn binding marker is written in the same
    /// transaction as `turn_scopes`/`turn_inputs`.
    pub fn start_review_turn_marked(&self, request: ReviewTurnRequest<'_>) -> Result<Turn> {
        self.start_review_turn_from(request, None, ReviewTurnOrigin::default())
    }
}

/// Carry a compatible source's risk selection to a destination task in the
/// same transaction. Returns the source generation when a selection was
/// carried, `None` when the source was never reviewed (nothing to carry).
/// A marked source with a missing or malformed pin fails closed.
/// `expected` is the `(pin payload, marker format)` captured before
/// preparation; the current source state must still match it, so a
/// concurrent binding change cannot silently change what is carried.
pub(crate) fn carry_review_risk_tx(
    tx: &rusqlite::Transaction<'_>,
    destination: &str,
    source: &str,
    compatible: bool,
    expected: Option<&(Option<String>, Option<String>)>,
) -> Result<Option<i64>> {
    if !compatible {
        return Ok(None);
    }
    let source_generation = current_generation_tx(tx, source)?;
    let destination_generation = current_generation_tx(tx, destination)?;
    if let Some(expected) = expected {
        let current = (
            pin_json_tx(tx, source, source_generation)?,
            marker_format_tx(tx, source, source_generation)?,
        );
        crate::require(
            &current == expected,
            &format!(
                "review risk binding for source {source} generation {source_generation} changed during carry preparation; approve the plan again"
            ),
        )?;
    }
    let (risks, retained) = match paired_binding_tx(tx, source, source_generation)? {
        Some(risks) => {
            // Preserve the original JSON payload as well as its decoded
            // values when carrying a historical pin.
            let raw = pin_json_tx(tx, source, source_generation)?
                .expect("a paired binding has a pin payload");
            (risks, Some(raw))
        }
        None => {
            if marked_by_turn_tx(tx, source, source_generation)? {
                return Err(required_binding_missing_error(source, source_generation));
            }
            if has_legacy_reviewer_tx(tx, source, source_generation)? {
                (legacy_defaults_tx(tx, source)?, None)
            } else {
                return Ok(None);
            }
        }
    };
    // First-insert-wins on the destination, with the same broken-binding
    // guards as a fresh pin; an existing destination pin is decoded and
    // verified rather than trusted sight-unseen.
    if paired_binding_tx(tx, destination, destination_generation)?.is_some() {
        return Ok(Some(source_generation));
    }
    if let Some(raw) = retained {
        insert_raw_marker_and_pin_tx(tx, destination, destination_generation, &raw)?;
    } else {
        insert_marker_and_pin_tx(tx, destination, destination_generation, &risks)?;
    }
    Ok(Some(source_generation))
}
