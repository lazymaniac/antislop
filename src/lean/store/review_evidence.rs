//! Runtime-owned review evidence. SQLite stores small immutable manifest rows;
//! every body is an opaque reference into the existing content store.
use super::*;
use crate::require;

pub(in crate::lean) const MAX_REVIEW_SECTION_BYTES: usize = 256 * 1024;
pub(in crate::lean) const MAX_REVIEW_BUNDLE_RECORDS: usize = 64;

#[derive(Debug, Clone)]
pub(in crate::lean) struct ReviewSection {
    pub label: String,
    pub status: String,
    pub error: Option<String>,
    pub body: String,
}

#[derive(Debug, Clone)]
pub(in crate::lean) struct ReviewCapture {
    pub task_id: String,
    pub input_generation: i64,
    pub round: u32,
    pub phase: String,
    pub base: String,
    pub result: Option<String>,
    pub reviewer_turn: Option<String>,
    pub bundle_id: Option<String>,
    pub status: String,
    pub error: Option<String>,
    pub sections: Vec<ReviewSection>,
}

#[derive(Debug, Clone)]
pub(in crate::lean) struct ReviewRow {
    pub id: String,
    pub version: u32,
    pub kind: String,
    pub parent_id: Option<String>,
    pub bundle_id: Option<String>,
    pub task_id: String,
    pub input_generation: i64,
    pub round: u32,
    pub phase: String,
    pub base: String,
    pub result: Option<String>,
    pub reviewer_turn: Option<String>,
    pub status: String,
    pub error: Option<String>,
    pub label: String,
    pub bytes: u64,
    pub sha256: String,
    pub content_id: String,
    pub content_bytes: u64,
    pub created_ms: i64,
}

#[derive(Debug, Clone)]
pub(in crate::lean) struct ReviewBundle {
    pub id: String,
    pub task_id: String,
    pub input_generation: i64,
    pub round: u32,
    pub base: String,
    pub result: String,
    pub reviewer_turn: String,
    pub captures: Vec<ReviewRow>,
    pub sections: Vec<ReviewRow>,
}

const REVIEW_COLUMNS: &str = "id,version,kind,parent_id,bundle_id,task_id,input_generation,round,phase,base,result,reviewer_turn,status,error,label,bytes,sha256,content_id,content_bytes,created_ms";

impl Store {
    /// Insert one immutable capture and its section rows. Repeating an identical
    /// capture is idempotent; changing its provenance is never an update.
    pub(in crate::lean) fn record_task_review_capture(
        &self,
        capture: &ReviewCapture,
        bundle: Option<(&str, &str, &str)>,
    ) -> Result<String> {
        validate_review_capture(capture)?;
        if let Some((bundle_id, result, reviewer)) = bundle {
            require(
                capture.phase == "remaining"
                    && capture.bundle_id.as_deref() == Some(bundle_id)
                    && capture.result.as_deref() == Some(result)
                    && capture.reviewer_turn.as_deref() == Some(reviewer),
                "review evidence: remaining capture and bundle binding disagree",
            )?;
        } else {
            require(
                capture.phase != "remaining",
                "review evidence: remaining capture needs a bundle",
            )?;
        }

        let _content_write = self.content_write.lock().expect("content write mutex");
        let mut db = self.db();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let existing = tx
            .prepare(&format!(
                "SELECT {REVIEW_COLUMNS} FROM task_review_evidence
                 WHERE kind='capture' AND task_id=?1 AND input_generation=?2 AND round=?3
                   AND phase=?4 AND reviewer_turn IS ?5"
            ))?
            .query_map(
                params![
                    capture.task_id,
                    capture.input_generation,
                    capture.round as i64,
                    capture.phase,
                    capture.reviewer_turn
                ],
                review_row,
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        require(
            existing.len() <= 1,
            "review evidence: ambiguous duplicate capture rows",
        )?;
        if let Some(old) = existing.first() {
            require(
                old.base == capture.base
                    && old.result == capture.result
                    && old.bundle_id == capture.bundle_id
                    && old.status == capture.status
                    && old.error == capture.error,
                "review evidence: stale or ambiguous capture provenance; refusing to replace immutable rows",
            )?;
            require(
                old.version == 1 && old.parent_id.is_none() && old.label == "manifest",
                "review evidence: malformed immutable capture manifest",
            )?;
            let old_sections = review_sections_on(&tx, &old.id)?;
            require(
                same_review_sections(&old_sections, &capture.sections),
                "review evidence: capture body changed; immutable rows cannot be replaced",
            )?;
            require(
                old_sections.iter().all(|old| {
                    old.phase == capture.phase
                        && old.result == capture.result
                        && old.reviewer_turn == capture.reviewer_turn
                        && old.bundle_id == capture.bundle_id
                }),
                "review evidence: section provenance changed; immutable rows cannot be replaced",
            )?;
            return Ok(old.id.clone());
        }

        let mut written = Vec::with_capacity(capture.sections.len());
        for section in &capture.sections {
            let reference = self.content.write(&section.body)?;
            written.push((section, reference));
        }
        let manifest = review_manifest(capture, &written);
        require(
            manifest.len() <= MAX_REVIEW_SECTION_BYTES,
            &format!(
                "review evidence: overflow: capture manifest exceeds {MAX_REVIEW_SECTION_BYTES} bytes"
            ),
        )?;
        let manifest_reference = self.content.write(&manifest)?;
        let capture_id = crate::id();
        insert_review_row(
            &tx,
            &ReviewRow {
                id: capture_id.clone(),
                version: 1,
                kind: "capture".into(),
                parent_id: None,
                bundle_id: capture.bundle_id.clone(),
                task_id: capture.task_id.clone(),
                input_generation: capture.input_generation,
                round: capture.round,
                phase: capture.phase.clone(),
                base: capture.base.clone(),
                result: capture.result.clone(),
                reviewer_turn: capture.reviewer_turn.clone(),
                status: capture.status.clone(),
                error: capture.error.clone(),
                label: "manifest".into(),
                bytes: manifest.len() as u64,
                sha256: crate::hash(manifest.as_bytes()),
                content_id: manifest_reference.id,
                content_bytes: manifest_reference.bytes,
                created_ms: now_ms(),
            },
        )?;
        for (section, reference) in written {
            insert_review_row(
                &tx,
                &ReviewRow {
                    id: crate::id(),
                    version: 1,
                    kind: "section".into(),
                    parent_id: Some(capture_id.clone()),
                    bundle_id: capture.bundle_id.clone(),
                    task_id: capture.task_id.clone(),
                    input_generation: capture.input_generation,
                    round: capture.round,
                    phase: capture.phase.clone(),
                    base: capture.base.clone(),
                    result: capture.result.clone(),
                    reviewer_turn: capture.reviewer_turn.clone(),
                    status: section.status.clone(),
                    error: section.error.clone(),
                    label: section.label.clone(),
                    bytes: section.body.len() as u64,
                    sha256: crate::hash(section.body.as_bytes()),
                    content_id: reference.id,
                    content_bytes: reference.bytes,
                    created_ms: now_ms(),
                },
            )?;
        }

        if let Some((bundle_id, result, reviewer)) = bundle {
            bind_review_bundle(&tx, capture, bundle_id, result, reviewer)?;
        }
        tx.commit()?;
        Ok(capture_id)
    }

    /// Carry a valid earlier baseline into a new manual-review round. The
    /// target manifest and section rows are immutable, while their bodies are
    /// the exact source content references. The mapping is deliberately
    /// separate from the reviewer bundle: early rows still have no result or
    /// reviewer turn, and no future result hash is needed for this operation.
    pub(in crate::lean) fn carry_task_review_baseline(
        &self,
        task: &Task,
        source_round: u32,
        current_head: &str,
    ) -> Result<String> {
        require(
            source_round < task.round,
            "review evidence: carried baseline must come from an earlier round",
        )?;
        let stored = self
            .task_by_id(&task.id)?
            .ok_or_else(|| Error::Invalid("review evidence: task disappeared".into()))?;
        require(
            stored.input_generation == task.input_generation
                && (stored.round == task.round || stored.round.checked_add(1) == Some(task.round))
                && stored.base == task.base
                && stored.result == task.result,
            "review evidence: stale task identity during baseline carry",
        )?;
        let sources = self.task_review_capture_for_phase(
            &task.id,
            task.input_generation,
            source_round,
            "baseline",
            None,
        )?;
        require(
            sources.len() == 1,
            "review evidence: missing or ambiguous earlier baseline",
        )?;
        let source = &sources[0];
        require(
            source.round == source_round
                && source.base == task.base.clone().unwrap_or_default()
                && source.result.is_none()
                && source.reviewer_turn.is_none()
                && source.bundle_id.is_none()
                && !review_blocking_status(&source.status),
            "review evidence: earlier baseline is stale, blocked, or ambiguously bound",
        )?;
        let provenance = self.task_review_section_text(&source.id, "provenance", None)?;
        let source_head = provenance
            .lines()
            .find_map(|line| line.strip_prefix("head="))
            .ok_or_else(|| {
                Error::Invalid("review evidence: earlier baseline has no checkout identity".into())
            })?;
        require(
            source_head.len() == 40 && source_head.bytes().all(|byte| byte.is_ascii_hexdigit()),
            "review evidence: earlier baseline checkout identity is malformed",
        )?;
        require(
            current_head == source_head
                || task
                    .result
                    .as_deref()
                    .is_some_and(|result| result == current_head),
            "review evidence: checkout identity changed after the earlier baseline",
        )?;

        let _content_write = self.content_write.lock().expect("content write mutex");
        let mut db = self.db();
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // Recheck the immutable source while holding the write transaction;
        // a concurrent GC or malformed row must never be silently carried.
        let source = tx
            .query_row(
                &format!(
                    "SELECT {REVIEW_COLUMNS} FROM task_review_evidence
                     WHERE id=?1 AND kind='capture'"
                ),
                [&source.id],
                review_row,
            )
            .map_err(|error| {
                Error::Invalid(format!(
                    "review evidence: source baseline disappeared: {error}"
                ))
            })?;
        require(
            source.round == source_round
                && source.task_id == task.id
                && source.input_generation == task.input_generation
                && source.base == task.base.clone().unwrap_or_default()
                && source.result.is_none()
                && source.reviewer_turn.is_none()
                && source.bundle_id.is_none()
                && !review_blocking_status(&source.status),
            "review evidence: source baseline changed during carry",
        )?;
        let sections = review_sections_on(&tx, &source.id)?;
        require(
            sections.len() == 8,
            "review evidence: earlier baseline is missing required sections",
        )?;
        for label in [
            "diff",
            "uncommitted",
            "paths",
            "context",
            "imports",
            "whitespace",
            "inventory",
            "provenance",
        ] {
            require(
                sections.iter().any(|section| section.label == label),
                "review evidence: earlier baseline is missing a required section",
            )?;
        }
        let mut bodies = Vec::new();
        for section in &sections {
            require(
                !review_blocking_status(&section.status),
                "review evidence: earlier baseline contains a blocking section",
            )?;
            require(
                section.parent_id.as_deref() == Some(source.id.as_str())
                    && section.task_id == source.task_id
                    && section.input_generation == source.input_generation
                    && section.round == source.round
                    && section.phase == "baseline"
                    && section.base == source.base
                    && section.result.is_none()
                    && section.reviewer_turn.is_none()
                    && section.bundle_id.is_none(),
                "review evidence: earlier baseline section provenance is ambiguous",
            )?;
            let text = self.content.read(&crate::lean::content::Reference {
                id: section.content_id.clone(),
                bytes: section.content_bytes,
            })?;
            require(
                text.len() as u64 == section.bytes
                    && crate::hash(text.as_bytes()) == section.sha256,
                "review evidence: earlier baseline content changed",
            )?;
            bodies.push(ReviewSection {
                label: section.label.clone(),
                status: section.status.clone(),
                error: section.error.clone(),
                body: text,
            });
        }
        let target = ReviewCapture {
            task_id: task.id.clone(),
            input_generation: task.input_generation,
            round: task.round,
            phase: "baseline".into(),
            base: source.base.clone(),
            result: None,
            reviewer_turn: None,
            bundle_id: None,
            status: source.status.clone(),
            error: source.error.clone(),
            sections: bodies,
        };
        validate_review_capture(&target)?;
        let references = target
            .sections
            .iter()
            .zip(sections.iter())
            .map(|(section, row)| {
                (
                    section,
                    crate::lean::content::Reference {
                        id: row.content_id.clone(),
                        bytes: row.content_bytes,
                    },
                )
            })
            .collect::<Vec<_>>();
        let mut manifest = review_manifest(&target, &references);
        manifest.push_str(&format!("carried_from={}\n", source.id));
        require(
            manifest.len() <= MAX_REVIEW_SECTION_BYTES,
            "review evidence: overflow: carried capture manifest exceeds 256 KiB",
        )?;
        let manifest_reference = self.content.write(&manifest)?;
        let target_id = crate::id();
        insert_review_row(
            &tx,
            &ReviewRow {
                id: target_id.clone(),
                version: 1,
                kind: "capture".into(),
                parent_id: None,
                bundle_id: None,
                task_id: target.task_id.clone(),
                input_generation: target.input_generation,
                round: target.round,
                phase: target.phase.clone(),
                base: target.base.clone(),
                result: None,
                reviewer_turn: None,
                status: target.status.clone(),
                error: target.error.clone(),
                label: "manifest".into(),
                bytes: manifest.len() as u64,
                sha256: crate::hash(manifest.as_bytes()),
                content_id: manifest_reference.id,
                content_bytes: manifest_reference.bytes,
                created_ms: now_ms(),
            },
        )?;
        for old in sections {
            insert_review_row(
                &tx,
                &ReviewRow {
                    id: crate::id(),
                    version: 1,
                    kind: "section".into(),
                    parent_id: Some(target_id.clone()),
                    bundle_id: None,
                    task_id: target.task_id.clone(),
                    input_generation: target.input_generation,
                    round: target.round,
                    phase: target.phase.clone(),
                    base: target.base.clone(),
                    result: None,
                    reviewer_turn: None,
                    status: old.status,
                    error: old.error,
                    label: old.label,
                    bytes: old.bytes,
                    sha256: old.sha256,
                    content_id: old.content_id,
                    content_bytes: old.content_bytes,
                    created_ms: now_ms(),
                },
            )?;
        }
        tx.execute(
            "INSERT INTO task_review_evidence_carry(
               target_capture_id,source_capture_id,task_id,input_generation,
               source_round,target_round,base,created_ms)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                target_id,
                source.id,
                task.id,
                task.input_generation,
                source_round as i64,
                task.round as i64,
                source.base,
                now_ms()
            ],
        )?;
        tx.commit()?;
        Ok(target_id)
    }

    pub(in crate::lean) fn task_review_capture(
        &self,
        capture_id: &str,
    ) -> Result<Option<ReviewRow>> {
        Ok(self
            .db()
            .query_row(
                &format!("SELECT {REVIEW_COLUMNS} FROM task_review_evidence WHERE id=?1 AND kind='capture'"),
                [capture_id],
                review_row,
            )
            .optional()?)
    }

    pub(in crate::lean) fn task_review_capture_for_phase(
        &self,
        task: &str,
        generation: i64,
        round: u32,
        phase: &str,
        reviewer_turn: Option<&str>,
    ) -> Result<Vec<ReviewRow>> {
        let db = self.db();
        let mut statement = db.prepare(&format!(
            "SELECT {REVIEW_COLUMNS} FROM task_review_evidence
             WHERE kind='capture' AND task_id=?1 AND input_generation=?2 AND round=?3
               AND phase=?4 AND reviewer_turn IS ?5"
        ))?;
        Ok(statement
            .query_map(
                params![task, generation, round as i64, phase, reviewer_turn],
                review_row,
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub(in crate::lean) fn task_review_section_text(
        &self,
        capture_id: &str,
        label: &str,
        reviewer_turn: Option<&str>,
    ) -> Result<String> {
        let row = self
            .db()
            .query_row(
                &format!(
                    "SELECT {REVIEW_COLUMNS} FROM task_review_evidence
                     WHERE parent_id=?1 AND label=?2 AND kind='section'"
                ),
                params![capture_id, label],
                review_row,
            )
            .optional()?
            .ok_or_else(|| Error::Invalid("review evidence: required section is missing".into()))?;
        if let Some(turn) = reviewer_turn {
            // A reviewer turn is authorized only through the immutable bundle
            // mapping. The section's own provenance must agree with its parent
            // capture; a forged reviewer_turn column is not an authorization.
            let bound = self.db().query_row(
                "SELECT EXISTS(
                   SELECT 1 FROM task_review_evidence_bundles b
                   JOIN task_review_evidence p ON p.id=b.capture_id
                   JOIN task_review_evidence s ON s.parent_id=p.id AND s.id=?3
                   WHERE b.reviewer_turn=?2 AND p.id=?1
                     AND s.task_id=p.task_id AND s.input_generation=p.input_generation
                     AND s.round=p.round AND s.base=p.base AND s.phase=p.phase
                     AND s.result IS p.result AND s.reviewer_turn IS p.reviewer_turn
                     AND s.bundle_id IS p.bundle_id)",
                params![capture_id, turn, row.id],
                |r| r.get::<_, bool>(0),
            )?;
            require(
                bound,
                "review evidence: section is not bound to this reviewer turn",
            )?;
        }
        require(
            review_status_valid(&row.status),
            "review evidence: invalid section status",
        )?;
        require(
            row.bytes <= MAX_REVIEW_SECTION_BYTES as u64 && row.content_bytes == row.bytes,
            "review evidence: section content bound or size is ambiguous",
        )?;
        let text = self.content.read(&super::super::content::Reference {
            id: row.content_id.clone(),
            bytes: row.content_bytes,
        })?;
        require(
            text.len() as u64 == row.bytes,
            "review evidence: content size changed",
        )?;
        require(
            crate::hash(text.as_bytes()) == row.sha256,
            "review evidence: content checksum changed",
        )?;
        // Reading an immutable row is not a retention decision. Retention is
        // recorded explicitly when an approved round/history view needs it;
        // otherwise an old generation could never be collected by normal GC.
        Ok(text)
    }

    pub(in crate::lean) fn record_task_review_input(
        &self,
        turn: &str,
        bundle: &str,
        input: &str,
        record: &str,
        label: &str,
    ) -> Result<()> {
        let db = self.db();
        let bound: bool = db.query_row(
            "SELECT EXISTS(
               SELECT 1 FROM task_review_evidence_bundles b
               JOIN task_review_evidence e ON e.id=?4
               WHERE b.bundle_id=?2 AND b.reviewer_turn=?1
                 AND e.task_id=b.task_id AND e.input_generation=b.input_generation
                 AND e.round=b.round AND e.base=b.base
                 AND ((b.capture_id=?4 AND e.kind='capture')
                   OR (e.kind='section' AND e.parent_id=b.capture_id)))",
            rusqlite::params![turn, bundle, input, record],
            |row| row.get(0),
        )?;
        require(
            bound,
            "review evidence: input record is outside the exact bundle",
        )?;
        let existing: Option<(String, String)> = db
            .query_row(
                "SELECT bundle_id,record_id FROM task_review_evidence_inputs
                 WHERE turn_id=?1 AND input_id=?2",
                rusqlite::params![turn, input],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((old_bundle, old_record)) = existing {
            require(
                old_bundle == bundle && old_record == record,
                "review evidence: ambiguous reviewer input id",
            )?;
            return Ok(());
        }
        db.execute(
            "INSERT INTO task_review_evidence_inputs(
               turn_id,input_id,bundle_id,record_id,label)
             VALUES(?1,?2,?3,?4,?5)",
            rusqlite::params![turn, input, bundle, record, label],
        )?;
        Ok(())
    }

    pub(in crate::lean) fn task_review_input_belongs_to_bundle(
        &self,
        turn: &str,
        bundle: &str,
        input: &str,
    ) -> Result<bool> {
        Ok(self.db().query_row(
            "SELECT EXISTS(
               SELECT 1 FROM task_review_evidence_inputs i
               JOIN task_review_evidence_bundles b ON b.bundle_id=i.bundle_id
               JOIN task_review_evidence e ON e.id=i.record_id
               WHERE i.turn_id=?1 AND i.input_id=?3 AND b.reviewer_turn=?1
                 AND b.bundle_id=?2
                 AND e.task_id=b.task_id AND e.input_generation=b.input_generation
                 AND e.round=b.round AND e.base=b.base
                 AND ((b.capture_id=i.record_id AND e.kind='capture')
                   OR (e.kind='section' AND e.parent_id=b.capture_id)))",
            rusqlite::params![turn, bundle, input],
            |row| row.get(0),
        )?)
    }

    /// Bundle ids bound to exactly this task identity. Landing and recovery
    /// revalidation use this instead of a reviewer turn, which may be gone
    /// after a daemon restart; a missing or ambiguous result is a stale
    /// verdict, never a reason to land on a guess.
    pub(in crate::lean) fn task_review_bundle_ids_for_current(
        &self,
        task: &str,
        generation: i64,
        round: u32,
        base: &str,
        result: &str,
    ) -> Result<Vec<String>> {
        let db = self.db();
        let mut statement = db.prepare(
            "SELECT DISTINCT bundle_id FROM task_review_evidence_bundles
             WHERE task_id=?1 AND input_generation=?2 AND round=?3 AND base=?4 AND result=?5",
        )?;
        Ok(statement
            .query_map(
                rusqlite::params![task, generation, round as i64, base, result],
                |row| row.get::<_, String>(0),
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?)
    }

    pub(in crate::lean) fn task_review_bundle_for_turn(
        &self,
        turn: &str,
    ) -> Result<Option<ReviewBundle>> {
        let ids = self
            .db()
            .prepare("SELECT DISTINCT bundle_id FROM task_review_evidence_bundles WHERE reviewer_turn=?1")?
            .query_map([turn], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        require(
            ids.len() <= 1,
            "review evidence: ambiguous bundles for reviewer turn",
        )?;
        let Some(id) = ids.first() else {
            return Ok(None);
        };
        self.task_review_bundle(id, Some(turn))
    }

    pub(in crate::lean) fn task_review_bundle(
        &self,
        bundle_id: &str,
        reviewer_turn: Option<&str>,
    ) -> Result<Option<ReviewBundle>> {
        let bindings = {
            let db = self.db();
            db.prepare(
                "SELECT DISTINCT task_id,input_generation,round,base,result,reviewer_turn
                 FROM task_review_evidence_bundles WHERE bundle_id=?1",
            )?
            .query_map([bundle_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)? as u32,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?
        };
        require(
            bindings.len() <= 1,
            "review evidence: ambiguous bundle provenance",
        )?;
        let Some((task_id, generation, round, base, result, turn)) = bindings.first() else {
            return Ok(None);
        };
        let (task_id, generation, round, base, result, turn) = (
            task_id.clone(),
            *generation,
            *round,
            base.clone(),
            result.clone(),
            turn.clone(),
        );
        if let Some(expected) = reviewer_turn {
            require(expected == turn, "review evidence: reviewer turn mismatch")?;
        }
        let task = self
            .task_by_id(&task_id)?
            .ok_or_else(|| Error::Invalid("review evidence: bound task disappeared".into()))?;
        let current = task.input_generation == generation
            && task.round == round
            && task.base.as_deref() == Some(base.as_str())
            && task.result.as_deref() == Some(result.as_str());
        // Integration may advance task.result after the reviewer has finished.
        // Active work must still be exact; settled tasks retain the immutable
        // bundle for round/history views instead of making it unreadable.
        require(
            current || !matches!(task.status.as_str(), "queued" | "working" | "reviewing"),
            "review evidence: stale task/result/reviewer binding",
        )?;
        let db = self.db();
        let captures = db
            .prepare(&format!(
                "SELECT {REVIEW_COLUMNS} FROM task_review_evidence
                 WHERE kind='capture' AND id IN
                   (SELECT capture_id FROM task_review_evidence_bundles WHERE bundle_id=?1)
                 ORDER BY phase,id"
            ))?
            .query_map([bundle_id], review_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for row in &captures {
            require(
                row.version == 1 && row.parent_id.is_none() && row.label == "manifest",
                "review evidence: malformed capture manifest",
            )?;
            require(
                review_status_valid(&row.status),
                "review evidence: invalid capture status",
            )?;
            require(
                row.task_id == task_id
                    && row.input_generation == generation
                    && row.round == round
                    && row.base == base,
                "review evidence: bundle contains a stale capture manifest",
            )?;
            match row.phase.as_str() {
                "baseline" | "pre_commit" => require(
                    row.result.is_none() && row.reviewer_turn.is_none() && row.bundle_id.is_none(),
                    "review evidence: early bundle row has a future binding",
                )?,
                "post_commit" => require(
                    row.result.as_deref() == Some(result.as_str())
                        && row.reviewer_turn.is_none()
                        && row.bundle_id.is_none(),
                    "review evidence: post-commit bundle row is stale",
                )?,
                "remaining" => require(
                    row.result.as_deref() == Some(result.as_str())
                        && row.reviewer_turn.as_deref() == Some(turn.as_str())
                        && row.bundle_id.as_deref() == Some(bundle_id),
                    "review evidence: remaining bundle row is stale or ambiguous",
                )?,
                _ => {
                    return Err(Error::Invalid(
                        "review evidence: unknown capture phase".into(),
                    ));
                }
            }
        }
        for phase in ["baseline", "pre_commit", "post_commit", "remaining"] {
            require(
                captures.iter().filter(|row| row.phase == phase).count() == 1,
                &format!("review evidence: bundle requires exactly one {phase} capture"),
            )?;
        }
        let sections = db
            .prepare(&format!(
                "SELECT {REVIEW_COLUMNS} FROM task_review_evidence
                 WHERE kind='section' AND parent_id IN
                   (SELECT capture_id FROM task_review_evidence_bundles WHERE bundle_id=?1)
                 ORDER BY parent_id,label"
            ))?
            .query_map([bundle_id], review_row)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for section in &sections {
            let parent = captures
                .iter()
                .find(|capture| Some(capture.id.as_str()) == section.parent_id.as_deref())
                .ok_or_else(|| {
                    Error::Invalid("review evidence: section has no parent capture".into())
                })?;
            require(
                section.version == 1
                    && section.parent_id.is_some()
                    && !section.label.is_empty()
                    && section.label.len() <= 160
                    && !section.label.chars().any(char::is_control)
                    && review_status_valid(&section.status)
                    && section
                        .error
                        .as_deref()
                        .is_none_or(|error| error.len() <= 8192),
                "review evidence: malformed section manifest",
            )?;
            require(
                section.task_id == task_id
                    && section.input_generation == generation
                    && section.round == round
                    && section.base == base
                    && section.phase == parent.phase
                    && section.result == parent.result
                    && section.reviewer_turn == parent.reviewer_turn
                    && section.bundle_id == parent.bundle_id,
                "review evidence: section manifest is outside its exact capture",
            )?;
        }
        for capture in &captures {
            for label in [
                "diff",
                "uncommitted",
                "paths",
                "context",
                "imports",
                "whitespace",
                "inventory",
                "provenance",
            ] {
                require(
                    sections.iter().any(|section| {
                        section.parent_id.as_deref() == Some(capture.id.as_str())
                            && section.label == label
                    }),
                    &format!(
                        "review evidence: bundle capture {} lacks required section {label}",
                        capture.id
                    ),
                )?;
            }
        }
        for section in &sections {
            require(
                review_blocking_status(&section.status)
                    == section
                        .error
                        .as_deref()
                        .is_some_and(|error| !error.is_empty()),
                "review evidence: section status/error is ambiguous",
            )?;
        }
        require(
            captures.len() + sections.len() < MAX_REVIEW_BUNDLE_RECORDS,
            &format!(
                "review evidence: overflow: bundle has {} records; maximum is {}",
                captures.len() + sections.len() + 1,
                MAX_REVIEW_BUNDLE_RECORDS
            ),
        )?;
        for capture in &captures {
            let same_status = sections
                .iter()
                .filter(|section| section.parent_id.as_deref() == Some(capture.id.as_str()))
                .all(|section| section.status == capture.status);
            let expected = if sections.iter().any(|section| {
                section.parent_id.as_deref() == Some(capture.id.as_str())
                    && section.status == "error"
            }) {
                "error"
            } else if sections.iter().any(|section| {
                section.parent_id.as_deref() == Some(capture.id.as_str())
                    && review_blocking_status(&section.status)
            }) {
                "blocked"
            } else {
                "ok"
            };
            require(
                (capture.status == expected
                    || (review_blocking_status(&capture.status) && same_status))
                    && ((expected == "ok") == capture.error.is_none())
                    && (expected == "ok"
                        || capture
                            .error
                            .as_deref()
                            .is_some_and(|error| !error.is_empty())),
                "review evidence: capture status/error does not match its sections",
            )?;
        }
        for row in captures.iter().chain(sections.iter()) {
            require(
                row.bytes <= MAX_REVIEW_SECTION_BYTES as u64 && row.content_bytes == row.bytes,
                "review evidence: content bound or size is ambiguous",
            )?;
            let text = self.content.read(&crate::lean::content::Reference {
                id: row.content_id.clone(),
                bytes: row.content_bytes,
            })?;
            require(
                text.len() as u64 == row.bytes && crate::hash(text.as_bytes()) == row.sha256,
                "review evidence: content size or checksum changed",
            )?;
        }
        drop(db);
        Ok(Some(ReviewBundle {
            id: bundle_id.into(),
            task_id,
            input_generation: generation,
            round,
            base,
            result,
            reviewer_turn: turn,
            captures,
            sections,
        }))
    }

    pub(in crate::lean) fn retain_task_review_generation(
        &self,
        task: &str,
        generation: i64,
        reason: &str,
    ) -> Result<()> {
        self.db().execute(
            "INSERT INTO task_review_evidence_retention(task_id,input_generation,reason,retained_ms)
             VALUES(?1,?2,?3,?4) ON CONFLICT(task_id,input_generation) DO NOTHING",
            params![task, generation, reason, now_ms()],
        )?;
        Ok(())
    }

    /// Remove obsolete manifest rows before the ordinary content GC. A body
    /// referenced by any other runtime table is retained even when its capture
    /// generation is obsolete; this is what retained round/history views need.
    pub(in crate::lean) fn prune_obsolete_task_review_evidence(
        &self,
        task: &str,
        current_generation: i64,
    ) -> Result<usize> {
        let _guard = self.content_write.lock().expect("content write mutex");
        let mut db = self.db();
        let (removed, content) = prune_obsolete_review_rows(&mut db, task, current_generation)?;
        for reference in content {
            self.content.remove(&reference)?;
        }
        Ok(removed)
    }

    pub(in crate::lean) fn prune_all_task_review_evidence(&self) -> Result<usize> {
        let tasks = {
            let db = self.db();
            let mut statement = db.prepare(
                "SELECT t.id,coalesce(i.generation,0) FROM tasks t
                 LEFT JOIN task_inputs i ON i.task_id=t.id",
            )?;
            statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?
        };
        let mut removed = 0;
        for (task, generation) in tasks {
            removed += self.prune_obsolete_task_review_evidence(&task, generation)?;
        }
        Ok(removed)
    }
}

fn review_status_valid(status: &str) -> bool {
    matches!(
        status,
        "ok" | "empty"
            | "binary"
            | "blocked"
            | "error"
            | "denied_read"
            | "non_utf8"
            | "overflow"
            | "stale"
            | "ambiguous"
    )
}

fn review_blocking_status(status: &str) -> bool {
    matches!(
        status,
        "blocked" | "error" | "denied_read" | "non_utf8" | "overflow" | "stale" | "ambiguous"
    )
}

fn validate_review_capture(capture: &ReviewCapture) -> Result<()> {
    require(
        !capture.task_id.is_empty(),
        "review evidence: task id is empty",
    )?;
    require(!capture.phase.is_empty(), "review evidence: phase is empty")?;
    require(
        matches!(
            capture.phase.as_str(),
            "baseline" | "pre_commit" | "post_commit" | "remaining"
        ),
        "review evidence: unknown phase",
    )?;
    require(capture.round > 0, "review evidence: round must be positive")?;
    require(
        capture.sections.len() < MAX_REVIEW_BUNDLE_RECORDS,
        "review evidence: too many sections",
    )?;
    let mut labels = std::collections::BTreeSet::new();
    for required in [
        "diff",
        "uncommitted",
        "paths",
        "context",
        "imports",
        "whitespace",
        "inventory",
        "provenance",
    ] {
        require(
            capture
                .sections
                .iter()
                .any(|section| section.label == required),
            &format!("review evidence: required section {required} is missing"),
        )?;
    }
    for section in &capture.sections {
        require(
            !section.label.is_empty()
                && section.label.len() <= 160
                && !section.label.chars().any(char::is_control)
                && labels.insert(section.label.clone()),
            "review evidence: duplicate or invalid section label",
        )?;
        require(
            section.body.len() <= MAX_REVIEW_SECTION_BYTES,
            "review evidence: section overflow",
        )?;
        require(
            review_status_valid(&section.status),
            "review evidence: invalid section status",
        )?;
        require(
            section
                .error
                .as_deref()
                .is_none_or(|error| error.len() <= 8192),
            "review evidence: error reason is too large",
        )?;
        require(
            review_blocking_status(&section.status)
                == section
                    .error
                    .as_deref()
                    .is_some_and(|error| !error.is_empty()),
            "review evidence: section status/error is ambiguous",
        )?;
    }
    let blocking = review_blocking_status;
    let expected_status = if capture
        .sections
        .iter()
        .any(|section| section.status == "error")
    {
        "error"
    } else if capture
        .sections
        .iter()
        .any(|section| blocking(&section.status))
    {
        "blocked"
    } else {
        "ok"
    };
    require(
        (capture.status == expected_status
            || (review_blocking_status(&capture.status)
                && capture
                    .sections
                    .iter()
                    .all(|section| section.status == capture.status)))
            && ((expected_status == "ok") == capture.error.is_none())
            && (expected_status == "ok"
                || capture
                    .error
                    .as_deref()
                    .is_some_and(|error| !error.is_empty())),
        "review evidence: capture status/error does not match its sections",
    )?;
    match capture.phase.as_str() {
        "baseline" | "pre_commit" => {
            require(
                capture.result.is_none(),
                "review evidence: early capture requires a null result",
            )?;
            require(
                capture.reviewer_turn.is_none(),
                "review evidence: early capture cannot name a reviewer turn",
            )?;
            require(
                capture.bundle_id.is_none(),
                "review evidence: early capture cannot own a bundle",
            )?;
        }
        "post_commit" => {
            require(
                capture.result.is_some(),
                "review evidence: post-commit capture requires a result",
            )?;
            require(
                capture.reviewer_turn.is_none(),
                "review evidence: post-commit capture cannot name a reviewer turn",
            )?;
            require(
                capture.bundle_id.is_none(),
                "review evidence: post-commit capture cannot own a bundle",
            )?;
        }
        "remaining" => {
            require(
                capture.result.is_some(),
                "review evidence: remaining capture requires a result",
            )?;
            require(
                capture.reviewer_turn.is_some(),
                "review evidence: remaining capture requires its reviewer turn",
            )?;
            require(
                capture.bundle_id.is_some(),
                "review evidence: remaining capture requires a bundle id",
            )?;
        }
        _ => unreachable!(),
    }
    require(
        capture
            .error
            .as_deref()
            .is_none_or(|error| error.len() <= 8192),
        "review evidence: capture error reason is too large",
    )?;
    Ok(())
}

fn same_review_sections(old: &[ReviewRow], new: &[ReviewSection]) -> bool {
    old.len() == new.len()
        && new.iter().all(|new| {
            old.iter().any(|old| {
                old.label == new.label
                    && old.status == new.status
                    && old.error == new.error
                    && old.bytes == new.body.len() as u64
                    && old.sha256 == crate::hash(new.body.as_bytes())
            })
        })
}

fn manifest_error(error: Option<&str>) -> String {
    error.map_or_else(
        || "none".to_owned(),
        |error| error.chars().flat_map(char::escape_default).collect(),
    )
}

fn review_manifest(
    capture: &ReviewCapture,
    sections: &[(&ReviewSection, crate::lean::content::Reference)],
) -> String {
    let error = manifest_error(capture.error.as_deref());
    let mut text = format!(
        "version=1\ntask={}\ngeneration={}\nround={}\nphase={}\nbase={}\nresult={}\nreviewer_turn={}\nbundle={}\nstatus={}\nerror={}\n",
        capture.task_id,
        capture.input_generation,
        capture.round,
        capture.phase,
        capture.base,
        capture.result.as_deref().unwrap_or("absent"),
        capture.reviewer_turn.as_deref().unwrap_or("absent"),
        capture.bundle_id.as_deref().unwrap_or("absent"),
        capture.status,
        error
    );
    for (section, reference) in sections {
        let error = manifest_error(section.error.as_deref());
        text.push_str(&format!(
            "section={} status={} bytes={} sha256={} content={} error={}\n",
            section.label,
            section.status,
            section.body.len(),
            crate::hash(section.body.as_bytes()),
            reference.id,
            error
        ));
    }
    text
}

fn insert_review_row(tx: &rusqlite::Transaction<'_>, row: &ReviewRow) -> Result<()> {
    tx.execute(
        "INSERT INTO task_review_evidence(
           id,version,kind,parent_id,bundle_id,task_id,input_generation,round,phase,base,result,
           reviewer_turn,status,error,label,bytes,sha256,content_id,content_bytes,created_ms)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)",
        params![
            row.id,
            row.version,
            row.kind,
            row.parent_id,
            row.bundle_id,
            row.task_id,
            row.input_generation,
            row.round as i64,
            row.phase,
            row.base,
            row.result,
            row.reviewer_turn,
            row.status,
            row.error,
            row.label,
            row.bytes as i64,
            row.sha256,
            row.content_id,
            row.content_bytes as i64,
            row.created_ms
        ],
    )?;
    Ok(())
}

fn review_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ReviewRow> {
    Ok(ReviewRow {
        id: row.get(0)?,
        version: row.get::<_, i64>(1)? as u32,
        kind: row.get(2)?,
        parent_id: row.get(3)?,
        bundle_id: row.get(4)?,
        task_id: row.get(5)?,
        input_generation: row.get(6)?,
        round: row.get::<_, i64>(7)? as u32,
        phase: row.get(8)?,
        base: row.get(9)?,
        result: row.get(10)?,
        reviewer_turn: row.get(11)?,
        status: row.get(12)?,
        error: row.get(13)?,
        label: row.get(14)?,
        bytes: row.get::<_, i64>(15)? as u64,
        sha256: row.get(16)?,
        content_id: row.get(17)?,
        content_bytes: row.get::<_, i64>(18)? as u64,
        created_ms: row.get(19)?,
    })
}

fn review_sections_on(tx: &rusqlite::Transaction<'_>, capture: &str) -> Result<Vec<ReviewRow>> {
    Ok(tx
        .prepare(&format!(
            "SELECT {REVIEW_COLUMNS} FROM task_review_evidence
             WHERE kind='section' AND parent_id=?1 ORDER BY label"
        ))?
        .query_map([capture], review_row)?
        .collect::<std::result::Result<Vec<_>, _>>()?)
}

fn bind_review_bundle(
    tx: &rusqlite::Transaction<'_>,
    remaining: &ReviewCapture,
    bundle_id: &str,
    result: &str,
    reviewer: &str,
) -> Result<()> {
    let captures = tx
        .prepare(&format!(
            "SELECT {REVIEW_COLUMNS} FROM task_review_evidence
             WHERE kind='capture' AND task_id=?1 AND input_generation=?2 AND round=?3 AND base=?4
               AND (phase<>'remaining' OR reviewer_turn IS ?5)"
        ))?
        .query_map(
            params![
                remaining.task_id,
                remaining.input_generation,
                remaining.round as i64,
                remaining.base,
                remaining.reviewer_turn
            ],
            review_row,
        )?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    require(!captures.is_empty(), "review evidence: no captures to bind")?;
    for phase in ["baseline", "pre_commit", "post_commit", "remaining"] {
        require(
            captures.iter().filter(|row| row.phase == phase).count() == 1,
            &format!("review evidence: bundle requires exactly one {phase} capture"),
        )?;
    }
    for capture in &captures {
        match capture.phase.as_str() {
            "baseline" | "pre_commit" => require(
                capture.result.is_none() && capture.reviewer_turn.is_none(),
                "review evidence: early rows must retain null result and reviewer turn",
            )?,
            "post_commit" => require(
                capture.result.as_deref() == Some(result) && capture.reviewer_turn.is_none(),
                "review evidence: post-commit result is stale",
            )?,
            "remaining" => require(
                capture.result.as_deref() == Some(result)
                    && capture.reviewer_turn.as_deref() == Some(reviewer),
                "review evidence: ambiguous remaining capture for bundle",
            )?,
            _ => {
                return Err(Error::Invalid(
                    "review evidence: unknown capture phase".into(),
                ));
            }
        }
    }
    let capture_ids = captures
        .iter()
        .map(|row| row.id.clone())
        .collect::<Vec<_>>();
    let placeholders = capture_ids
        .iter()
        .map(|_| "?")
        .collect::<Vec<_>>()
        .join(",");
    let count: i64 = tx.query_row(
        &format!(
            "SELECT count(*) FROM task_review_evidence
             WHERE id IN ({placeholders}) OR parent_id IN ({placeholders})"
        ),
        rusqlite::params_from_iter(capture_ids.iter().chain(capture_ids.iter())),
        |r| r.get(0),
    )?;
    // The attached bundle manifest is one record in addition to each capture
    // and its section rows.
    let records = count as usize + 1;
    require(
        records <= MAX_REVIEW_BUNDLE_RECORDS,
        &format!(
            "review evidence: overflow: bundle has {records} records; maximum is {MAX_REVIEW_BUNDLE_RECORDS}"
        ),
    )?;
    for capture in captures {
        tx.execute(
            "INSERT INTO task_review_evidence_bundles(
               bundle_id,capture_id,task_id,input_generation,round,base,result,reviewer_turn)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                bundle_id,
                capture.id,
                capture.task_id,
                capture.input_generation,
                capture.round as i64,
                capture.base,
                result,
                reviewer
            ],
        )?;
    }
    Ok(())
}

fn prune_obsolete_review_rows(
    db: &mut rusqlite::Connection,
    task: &str,
    current_generation: i64,
) -> Result<(usize, Vec<crate::lean::content::Reference>)> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    // Remove obsolete bundle bindings first. Otherwise shared early captures
    // would keep every old bundle alive forever and the capture pass below
    // could never collect them. A content reference from a history/round view
    // keeps the whole bundle intact; explicit retention does the same.
    let obsolete_bundles = tx
        .prepare(
            "SELECT DISTINCT b.bundle_id,b.input_generation
             FROM task_review_evidence_bundles b
             JOIN task_review_evidence e ON e.id=b.capture_id
             WHERE e.task_id=?1 AND e.input_generation<>?2
               AND NOT EXISTS(SELECT 1 FROM task_review_evidence_retention r
                 WHERE r.task_id=e.task_id AND r.input_generation=e.input_generation)",
        )?
        .query_map(params![task, current_generation], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for (bundle, generation) in obsolete_bundles {
        let binding_count: i64 = tx.query_row(
            "SELECT count(*) FROM (
               SELECT DISTINCT task_id,input_generation,round,base,result,reviewer_turn
               FROM task_review_evidence_bundles WHERE bundle_id=?1
             )",
            [&bundle],
            |row| row.get(0),
        )?;
        if binding_count != 1 {
            // Do not silently discard an ambiguous binding during GC.
            continue;
        }
        let contents = tx
            .prepare(
                "SELECT content_id,content_bytes FROM task_review_evidence
                 WHERE id IN (SELECT capture_id FROM task_review_evidence_bundles WHERE bundle_id=?1)
                    OR parent_id IN (SELECT capture_id FROM task_review_evidence_bundles WHERE bundle_id=?1)",
            )?
            .query_map([&bundle], |row| {
                Ok(crate::lean::content::Reference {
                    id: row.get(0)?,
                    bytes: row.get::<_, i64>(1)? as u64,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut referenced = false;
        for content in &contents {
            if review_content_referenced_elsewhere(&tx, &content.id)? {
                referenced = true;
                break;
            }
        }
        if referenced {
            continue;
        }
        // The generation check is repeated here to make the binding explicit
        // even if a malformed row was inserted by an older runtime.
        let bound_generation: i64 = tx.query_row(
            "SELECT input_generation FROM task_review_evidence_bundles
             WHERE bundle_id=?1 LIMIT 1",
            [&bundle],
            |row| row.get(0),
        )?;
        if bound_generation != generation {
            continue;
        }
        tx.execute(
            "DELETE FROM task_review_evidence_inputs WHERE bundle_id=?1",
            [&bundle],
        )?;
        tx.execute(
            "DELETE FROM task_review_evidence_bundles WHERE bundle_id=?1",
            [&bundle],
        )?;
    }
    let mut removed = 0;
    let mut candidates = Vec::new();
    loop {
        let obsolete = tx
            .prepare(
                "SELECT id FROM task_review_evidence
                  WHERE kind='capture' AND task_id=?1 AND input_generation<>?2
                    AND NOT EXISTS(SELECT 1 FROM task_review_evidence_retention r
                      WHERE r.task_id=task_review_evidence.task_id
                        AND r.input_generation=task_review_evidence.input_generation)
                    AND NOT EXISTS(SELECT 1 FROM task_review_evidence_bundles b
                      WHERE b.capture_id=task_review_evidence.id)
                    AND NOT EXISTS(SELECT 1 FROM task_review_evidence_carry c
                      WHERE c.source_capture_id=task_review_evidence.id)",
            )?
            .query_map(params![task, current_generation], |r| r.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut progressed = false;
        for capture in obsolete {
            // All section bodies are checked too: a history view may retain only a
            // section reference rather than the manifest reference.
            let contents = tx
            .prepare("SELECT content_id,content_bytes FROM task_review_evidence WHERE id=?1 OR parent_id=?1")?
            .query_map([&capture], |r| {
                Ok(crate::lean::content::Reference {
                    id: r.get(0)?,
                    bytes: r.get::<_, i64>(1)? as u64,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
            let mut referenced = false;
            for content in &contents {
                if review_content_referenced_elsewhere(&tx, &content.id)? {
                    referenced = true;
                    break;
                }
            }
            if referenced {
                continue;
            }
            tx.execute("DELETE FROM task_review_evidence WHERE id=?1", [&capture])?;
            removed += 1;
            candidates.extend(contents);
            progressed = true;
        }
        if !progressed {
            break;
        }
    }
    // Do not run the general content collector here. Existing round snapshots
    // contain nested session_content references that are not columns in SQLite;
    // a blanket GC can delete those bodies. Only the immutable evidence bodies
    // owned by rows deleted above are eligible for targeted removal.
    let mut cleanup = Vec::new();
    for reference in candidates {
        let still_referenced = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM task_review_evidence WHERE content_id=?1)",
            [&reference.id],
            |row| row.get::<_, bool>(0),
        )?;
        if !still_referenced && !review_content_referenced_elsewhere(&tx, &reference.id)? {
            cleanup.push(reference);
        }
    }
    tx.commit()?;
    Ok((removed, cleanup))
}

fn review_content_referenced_elsewhere(
    tx: &rusqlite::Transaction<'_>,
    content: &str,
) -> Result<bool> {
    let tables = tx
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")?
        .query_map([], |r| r.get::<_, String>(0))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    for table in tables {
        if matches!(
            table.as_str(),
            "task_review_evidence"
                | "task_review_evidence_bundles"
                | "task_review_evidence_retention"
                | "task_review_evidence_inputs"
        ) {
            continue;
        }
        let columns = tx
            .prepare(&format!(
                "PRAGMA table_info(\"{}\")",
                table.replace('"', "\"\"")
            ))?
            .query_map([], |r| r.get::<_, String>(1))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        for column in columns {
            let sql = format!(
                "SELECT EXISTS(SELECT 1 FROM \"{}\" WHERE CAST(\"{}\" AS TEXT) LIKE ?1)",
                table.replace('"', "\"\""),
                column.replace('"', "\"\"")
            );
            if tx.query_row(&sql, [format!("%{content}%")], |r| r.get::<_, bool>(0))? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
