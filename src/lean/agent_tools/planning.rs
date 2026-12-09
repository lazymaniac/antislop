//! Planner-owned preparation. Reports are retained once as ordinary agent turns.
use super::dependencies::page_text;
use super::turn_inputs::ReadFor;
use super::*;
use crate::lean::prompts;

/// The forced preparation kinds: the five consultations gated by
/// `require_planning_inputs` and collected wave-by-wave by
/// `collect_planning_reports`. Advisory kinds are deliberately absent.
fn planning_kinds() -> impl Iterator<Item = WorkKind> {
    tasks::FEATURE_SPECIALISTS
        .iter()
        .filter(|agent| agent.kind != WorkKind::Delivery)
        .filter(|agent| !tasks::ADVISORY_PLANNING_KINDS.contains(&agent.kind))
        .map(|agent| agent.kind)
}

/// The kinds `consult_planning` accepts: the forced five plus the advisory
/// kinds the planner may consult at its discretion.
fn consultable_kinds() -> impl Iterator<Item = WorkKind> {
    planning_kinds().chain(tasks::ADVISORY_PLANNING_KINDS.iter().copied())
}

/// Rejection message for unsupported kinds, generated from the consultable
/// set so the schema and the runtime cannot drift apart.
fn consultable_kinds_error() -> String {
    let names: Vec<String> = consultable_kinds()
        .map(|kind| tasks::work_kind_name(kind).to_owned())
        .collect();
    let (last, rest) = names
        .split_last()
        .expect("consultable kinds are never empty");
    format!("kind: expected {} or {}", rest.join(", "), last)
}

struct Consultation<'a> {
    conversation: &'a str,
    role: &'a str,
    kind: WorkKind,
    upto_message: u64,
    question: Option<&'a str>,
    inputs: &'a [Value],
}

fn prerequisites(kind: WorkKind) -> &'static [WorkKind] {
    match kind {
        WorkKind::Dependencies => &[WorkKind::Research],
        WorkKind::Architecture => &[WorkKind::Analysis, WorkKind::Dependencies],
        WorkKind::TestDesign => &[WorkKind::Analysis, WorkKind::Architecture],
        // Advisory: UI design can run at any time, before any other report.
        WorkKind::UiDesign => &[],
        _ => &[],
    }
}

fn report_requirements(kind: WorkKind) -> Result<&'static str> {
    Ok(match kind {
        WorkKind::Research => prompts::PLANNING_RESEARCH_REPORT,
        WorkKind::Analysis => prompts::PLANNING_ANALYSIS_REPORT,
        WorkKind::Dependencies => prompts::PLANNING_DEPENDENCIES_REPORT,
        WorkKind::Architecture => prompts::PLANNING_ARCHITECTURE_REPORT,
        WorkKind::TestDesign => prompts::PLANNING_TEST_DESIGN_REPORT,
        WorkKind::UiDesign => prompts::PLANNING_UI_DESIGN_REPORT,
        _ => {
            return Err(Error::Invalid(
                "unsupported planning consultation kind".into(),
            ));
        }
    })
}

/// Exactly one lens for the active rigor team; the catalogue is never emitted.
fn regime_lens(team: tasks::Team) -> &'static str {
    match team {
        tasks::Team::CodeReview => prompts::REGIME_LENS_CODE_REVIEW,
        tasks::Team::Research | tasks::Team::Document => prompts::REGIME_LENS_REPORT_DELIVERY,
        _ => prompts::REGIME_LENS_CODE_CHANGE,
    }
}

/// Assembles one consultation prompt: the shared skeleton, the per-kind
/// goal/output, the single active regime lens, and only non-empty input
/// blocks in the fixed order (requirements, scope, question, prerequisites).
fn consultation_prompt(
    inputs: &mut turn_inputs::TurnInputs,
    kind: WorkKind,
    team: tasks::Team,
    requirements: &str,
    scope: &str,
    question: Option<&str>,
    prerequisite_inputs: &[Value],
) -> Result<String> {
    let blocks: Vec<String> = [
        (!requirements.trim().is_empty()).then(|| {
            inputs.block(
                prompts::CONFIRMED_REQUIREMENTS_LABEL,
                requirements,
                ReadFor::Reference,
            )
        }),
        (!scope.trim().is_empty())
            .then(|| inputs.block(prompts::SCOPE_AND_SOURCES_LABEL, scope, ReadFor::Reference)),
        question
            .filter(|question| !question.trim().is_empty())
            .map(|question| {
                inputs.block(
                    prompts::PLANNER_QUESTION_LABEL,
                    question,
                    ReadFor::Reference,
                )
            }),
        (!prerequisite_inputs.is_empty()).then(|| {
            format!(
                prompts::template!(PLANNING_PREREQUISITE_REPORTS),
                references = crate::lean::prompt_context::untrusted(
                    prompts::PLANNING_PREREQUISITES_LABEL,
                    &crate::lean::prompt_context::markdown(&prerequisite_inputs)
                )
            )
        }),
    ]
    .into_iter()
    .flatten()
    .filter(|block| !block.is_empty())
    .collect();
    Ok(format!(
        prompts::template!(RUN_PLANNING_CONSULTATION),
        tasks::work_kind_name(kind),
        team.name(),
        report_requirements(kind)?,
        regime_lens(team),
        blocks.join("\n\n")
    ))
}

/// The runtime runs the consultation DAG in waves; every wave's members may
/// run in parallel because their prerequisites finished in earlier waves.
fn planning_waves() -> [&'static [WorkKind]; 4] {
    [
        &[WorkKind::Research, WorkKind::Analysis],
        &[WorkKind::Dependencies],
        &[WorkKind::Architecture],
        &[WorkKind::TestDesign],
    ]
}

impl Core {
    pub(in crate::lean) fn planning_has_prerequisites(
        &self,
        conversation: &str,
        role: &str,
    ) -> Result<bool> {
        Ok(self.store.db().query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE conversation_id=?1 AND kind='planning_consultation' AND json_extract(payload,'$.role')=?2 AND json_array_length(payload,'$.inputs')>0)",
            rusqlite::params![conversation, role],
            |row| row.get(0),
        )?)
    }

    fn planning_basis(&self, conversation: &str) -> Result<String> {
        // Draft revisions can reword scope without changing confirmed requirements.
        let requirements = self.store.workflow(conversation)?.summary;
        let db = self.store.db();
        let sources = db
            .prepare(
                "SELECT hash FROM conversation_sources WHERE conversation_id=?1 ORDER BY hash",
            )?
            .query_map([conversation], |row| row.get::<_, String>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(crate::hash(serde_json::to_vec(&(
            &requirements,
            // Preserve the key used before the first draft in existing conversations.
            &requirements,
            sources,
        ))?))
    }

    fn planning_request(
        &self,
        conversation: &str,
        basis: &str,
        kind: WorkKind,
    ) -> Result<Option<Value>> {
        let encoded: Option<String> = self.store.db().query_row(
            "SELECT payload FROM events WHERE conversation_id=?1 AND kind='planning_consultation' AND json_extract(payload,'$.basis')=?2 AND json_extract(payload,'$.kind')=?3 ORDER BY seq DESC LIMIT 1",
            rusqlite::params![conversation, basis, tasks::work_kind_name(kind)], |row| row.get(0),
        ).optional()?;
        let Some(encoded) = encoded else {
            return Ok(None);
        };
        let request: Value = serde_json::from_str(&encoded)?;
        for input in prerequisites(kind) {
            let current = self.planning_request(conversation, basis, *input)?;
            if !current.is_some_and(|current| {
                request["inputs"].as_array().is_some_and(|inputs| {
                    inputs
                        .iter()
                        .any(|input| input["reference"] == current["reference"])
                })
            }) {
                return Ok(None);
            }
        }
        Ok(Some(request))
    }

    pub(super) fn consult_planning(
        self: &Arc<Self>,
        conversation: &str,
        role: &str,
        turn: &str,
        args: &Value,
    ) -> Result<Value> {
        require(
            role == PLANNER,
            "only the planner may call planning specialists",
        )?;
        require(
            !self.store.workflow(conversation)?.interviewing(),
            "confirm scope before consulting planning specialists",
        )?;
        let kind: WorkKind = serde_json::from_value(args["kind"].clone())
            .map_err(|_| Error::Invalid(consultable_kinds_error()))?;
        require(
            consultable_kinds().any(|candidate| candidate == kind),
            &consultable_kinds_error(),
        )?;
        // Forced kinds are always collected before the planner starts. In
        // single-agent mode only the on-demand advisory kinds stay available,
        // and they run serially through the same path the runtime's forced
        // collection uses, so no second CLI session starts beside the planner.
        let single_agent = self.config_snapshot().policy.single_agent;
        if single_agent {
            require(
                tasks::ADVISORY_PLANNING_KINDS.contains(&kind),
                "the runtime collects planning reports before starting the planner in single-agent mode",
            )?;
        }
        require(
            self.store.team(conversation)?.planning_consultations(),
            "planning specialist consultations are disabled for small-change; draft the plan directly",
        )?;
        if single_agent {
            let operation = self.operation(conversation)?;
            let upto_message = self
                .store
                .last_turn(conversation, PLANNER)?
                .map_or(0, |t| t.upto_message);
            return self.request_planning_consultation(
                conversation,
                turn,
                args,
                Some((upto_message, &operation.cancel)),
            );
        }
        self.request_planning_consultation(conversation, turn, args, None)
    }

    /// Runs the planning DAG before the Planner's turn in both modes: the
    /// five consultations run in prerequisite waves (parallel outside
    /// `single_agent`, serial inside), cached per `planning_basis` so a
    /// correction reuses unchanged reports.
    pub(in crate::lean) fn collect_planning_reports(
        self: &Arc<Self>,
        conversation: &str,
        upto: u64,
        cancel: &AtomicBool,
    ) -> Result<String> {
        let kinds: Vec<WorkKind> = planning_kinds().collect();
        let mut collected: Vec<Option<Value>> = (0..kinds.len()).map(|_| None).collect();
        if self.config_snapshot().policy.single_agent {
            for (index, kind) in kinds.iter().enumerate() {
                collected[index] =
                    Some(self.collect_one_planning_report(conversation, *kind, upto, cancel)?);
            }
        } else {
            for wave in planning_waves() {
                let entries: Vec<(usize, WorkKind)> = wave
                    .iter()
                    .filter_map(|kind| {
                        kinds
                            .iter()
                            .position(|k| k == kind)
                            .map(|index| (index, *kind))
                    })
                    .collect();
                if entries.len() < 2 {
                    for (index, kind) in entries {
                        collected[index] = Some(self.collect_one_planning_report(
                            conversation,
                            kind,
                            upto,
                            cancel,
                        )?);
                    }
                    continue;
                }
                let core = self.clone();
                let conversation = conversation.to_owned();
                let mut wave_error: Option<Error> = None;
                std::thread::scope(|scope| {
                    let handles: Vec<_> = entries
                        .iter()
                        .map(|(index, kind)| {
                            let core = core.clone();
                            let conversation = conversation.clone();
                            let index = *index;
                            scope.spawn(move || {
                                (
                                    index,
                                    core.collect_one_planning_report(
                                        &conversation,
                                        *kind,
                                        upto,
                                        cancel,
                                    ),
                                )
                            })
                        })
                        .collect();
                    for handle in handles {
                        match handle.join() {
                            Ok((index, Ok(entry))) => collected[index] = Some(entry),
                            Ok((_, Err(error))) => {
                                if wave_error.is_none() {
                                    wave_error = Some(error);
                                }
                            }
                            Err(_) => {
                                if wave_error.is_none() {
                                    wave_error = Some(Error::Invalid(
                                        "planning consultation worker panicked".into(),
                                    ));
                                }
                            }
                        }
                    }
                });
                if let Some(error) = wave_error {
                    return Err(error);
                }
            }
        }
        let reports: Vec<Value> = collected
            .into_iter()
            .enumerate()
            .map(|(index, entry)| {
                entry.ok_or_else(|| {
                    Error::Invalid(format!(
                        "{} planning report was not collected",
                        tasks::work_kind_name(kinds[index])
                    ))
                })
            })
            .collect::<Result<_>>()?;
        Ok(crate::lean::prompt_context::untrusted(
            prompts::PLANNING_REPORT_INDEX_LABEL,
            &crate::lean::prompt_context::markdown(&reports),
        ))
    }

    fn collect_one_planning_report(
        self: &Arc<Self>,
        conversation: &str,
        kind: WorkKind,
        upto: u64,
        cancel: &AtomicBool,
    ) -> Result<Value> {
        require(!cancel.load(Ordering::SeqCst), crate::lean::mcp::CANCELLED)?;
        let result = self.request_planning_consultation(
            conversation,
            "",
            &json!({
                "kind": kind,
                "refresh": true
            }),
            Some((upto, cancel)),
        )?;
        require(
            result["state"] == "done",
            &format!(
                "{} consultation is {}: {}",
                tasks::work_kind_name(kind),
                result["state"],
                result["error"].as_str().unwrap_or("no report was produced")
            ),
        )?;
        Ok(json!({"kind":kind,"reference":required_text(&result, "reference")?}))
    }

    fn request_planning_consultation(
        self: &Arc<Self>,
        conversation: &str,
        turn: &str,
        args: &Value,
        serial: Option<(u64, &AtomicBool)>,
    ) -> Result<Value> {
        let kind: WorkKind = serde_json::from_value(args["kind"].clone())?;
        require(
            consultable_kinds().any(|candidate| candidate == kind),
            &consultable_kinds_error(),
        )?;
        // The serial path serves the runtime's forced collection (which
        // passes no question) and the single-agent on-demand consult, whose
        // question carries the planner's or the user's feedback.
        let question = match serial {
            Some(_) => args
                .get("question")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|question| !question.is_empty())
                .map(str::to_owned),
            None => Some(required_text(args, "question")?),
        };
        let basis = self.planning_basis(conversation)?;
        let lock = self.locks.turn(
            conversation,
            &format!("consult:{basis}:{}", tasks::work_kind_name(kind)),
        );
        let _request = lock.lock().expect("planning consultation mutex");
        if let Some(request) = self.planning_request(conversation, &basis, kind)? {
            let result = self.read_planning_result(
                conversation,
                PLANNER,
                turn,
                &json!({"reference":request["reference"]}),
            )?;
            if args["refresh"] != true
                || result["state"] == "running"
                || serial.is_some()
                    && result["state"] == "done"
                    // Forced collection reuses its finished reports; an
                    // on-demand advisory refresh must produce a fresh one.
                    && !tasks::ADVISORY_PLANNING_KINDS.contains(&kind)
            {
                return Ok(result);
            }
        }
        let mut inputs = Vec::new();
        for input in prerequisites(kind) {
            let request = self
                .planning_request(conversation, &basis, *input)?
                .ok_or_else(|| {
                    Error::Invalid(format!("consult {} first", tasks::work_kind_name(*input)))
                })?;
            let result = self.read_planning_result(
                conversation,
                PLANNER,
                turn,
                &json!({"reference":request["reference"]}),
            )?;
            require(
                result["state"] == "done",
                &format!(
                    "{} consultation must finish first",
                    tasks::work_kind_name(*input)
                ),
            )?;
            inputs.push(json!({"kind":input,"reference":request["reference"]}));
        }
        let reference = format!("planning:{}", crate::id());
        let specialist = format!(
            "planning-{}:{}",
            tasks::work_kind_name(kind),
            reference.trim_start_matches("planning:")
        );
        let parent = (!turn.is_empty()).then_some(turn);
        self.store.append_event(conversation, parent, None, "planning_consultation", &json!({
            "reference":reference,"basis":basis,"kind":tasks::work_kind_name(kind),"role":specialist,"inputs":inputs
        }))?;
        if let Some((upto_message, cancel)) = serial {
            if let Err(error) = self.run_planning_consultation(
                Consultation {
                    conversation,
                    role: &specialist,
                    kind,
                    upto_message,
                    question: question.as_deref(),
                    inputs: &inputs,
                },
                cancel,
            ) {
                self.store.append_event(
                    conversation,
                    parent,
                    None,
                    "planning_consultation_failed",
                    &json!({"reference":reference,"error":error.to_string()}),
                )?;
                return Err(error);
            }
            return self.read_planning_result(
                conversation,
                PLANNER,
                turn,
                &json!({"reference":reference}),
            );
        }
        let core = self.clone();
        let conversation = conversation.to_owned();
        let parent = turn.to_owned();
        let request_ref = reference.clone();
        let upto_message = self
            .store
            .last_turn(&conversation, PLANNER)?
            .map_or(0, |t| t.upto_message);
        let (registered, ready) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let result = (|| -> Result<()> {
                let operation = match core.operation(&conversation) {
                    Ok(operation) => operation,
                    Err(error) => {
                        let _ = registered.send(Err(error.to_string()));
                        return Err(error);
                    }
                };
                let _ = registered.send(Ok(()));
                core.run_planning_consultation(
                    Consultation {
                        conversation: &conversation,
                        role: &specialist,
                        kind,
                        upto_message,
                        question: question.as_deref(),
                        inputs: &inputs,
                    },
                    &operation.cancel,
                )
            })();
            if let Err(error) = result {
                let _ = core.store.append_event(
                    &conversation,
                    Some(&parent),
                    None,
                    "planning_consultation_failed",
                    &json!({"reference":request_ref,"error":error.to_string()}),
                );
            }
        });
        ready
            .recv()
            .map_err(|_| {
                Error::Invalid("planning consultation worker stopped before registration".into())
            })?
            .map_err(Error::Invalid)?;
        Ok(json!({"reference":reference,"state":"running"}))
    }

    fn run_planning_consultation(
        self: &Arc<Self>,
        request: Consultation<'_>,
        cancel: &AtomicBool,
    ) -> Result<()> {
        let Consultation {
            conversation,
            role,
            kind,
            upto_message,
            question,
            inputs,
        } = request;
        let config = self.config_snapshot();
        let project = PathBuf::from(self.store.conversation(conversation)?.project);
        let requirements = self.store.workflow(conversation)?.summary;
        let scope = crate::lean::core::orchestration::planning_context::planning_scope_context(
            self,
            conversation,
            None,
            "",
        )?
        .unwrap_or_default();
        let setup = TurnSetup {
            session_policy: SessionPolicy::Independent,
            conversation,
            plan_id: None,
            role: role.into(),
            profile: config.resolve(kind, RoleKind::Executor),
            cwd: project,
            add_dirs: vec![],
            upto_message,
        };
        let team = self.store.team(conversation)?;
        let answer = self.turn(setup, cancel, |_, turn_inputs| {
            consultation_prompt(
                turn_inputs,
                kind,
                team,
                &requirements,
                &scope,
                question,
                inputs,
            )
            .unwrap_or_else(|error| {
                format!(
                    "Planning consultation {} is not supported: {error}",
                    tasks::work_kind_name(kind)
                )
            })
        })?;
        if answer.is_none() {
            let error = self
                .store
                .last_turn(conversation, role)?
                .and_then(|t| t.error)
                .unwrap_or_else(|| "planning consultation interrupted".into());
            return Err(Error::Invalid(error));
        }
        Ok(())
    }

    pub(super) fn read_planning_result(
        &self,
        conversation: &str,
        role: &str,
        turn: &str,
        args: &Value,
    ) -> Result<Value> {
        let reference = required_text(args, "reference")?;
        let (encoded, created): (String, i64) = self.store.db().query_row(
            "SELECT payload,created_ms FROM events WHERE conversation_id=?1 AND kind='planning_consultation' AND json_extract(payload,'$.reference')=?2",
            rusqlite::params![conversation, reference], |row| Ok((row.get(0)?,row.get(1)?)),
        ).optional()?.ok_or_else(|| Error::Invalid("unknown planning reference in this conversation".into()))?;
        let request: Value = serde_json::from_str(&encoded)?;
        let failed: Option<String> = self.store.db().query_row(
            "SELECT json_extract(payload,'$.error') FROM events WHERE conversation_id=?1 AND kind='planning_consultation_failed' AND json_extract(payload,'$.reference')=?2 ORDER BY seq DESC LIMIT 1",
            rusqlite::params![conversation, reference], |row| row.get(0),
        ).optional()?;
        if let Some(error) = failed {
            return Ok(json!({"reference":reference,"state":"failed","error":error}));
        }
        let specialist = required_text(&request, "role")?;
        let Some(result) = self.store.last_turn(conversation, &specialist)? else {
            return Ok(
                json!({"reference":reference,"state":if created < self.opened_ms { "interrupted" } else { "running" }}),
            );
        };
        if result.status != TurnStatus::Done {
            return Ok(json!({"reference":reference,"state":result.status,"error":result.error}));
        }
        let answer = self
            .store
            .turn_final_answer(conversation, &result.id)?
            .ok_or_else(|| Error::Invalid("planning report was not retained".into()))?;
        let report = TurnResult::decode(&answer).text();
        let kind: WorkKind = serde_json::from_value(request["kind"].clone())?;
        let basis = self.planning_basis(conversation)?;
        let current = self.planning_request(conversation, &basis, kind)?;
        let historical = current.is_none_or(|current| current["reference"] != reference);
        let binding = crate::hash(serde_json::to_vec(&(conversation, role, turn, &reference))?);
        let (report, cursor) = page_text(&report, &binding, args)?;
        Ok(
            json!({"reference":reference,"kind":request["kind"],"state":"done","historical":historical,"report":report,"complete":cursor.is_none(),"cursor":cursor}),
        )
    }

    pub(in crate::lean) fn check_planning_task_inputs(
        &self,
        conversation: &str,
        role: &str,
        turn: &str,
        task: &TaskContract,
    ) -> Result<()> {
        for reference in &task.planning_inputs {
            let result = self
                .read_planning_result(conversation, role, turn, &json!({"reference":reference}))
                .map_err(|error| {
                    Error::Invalid(format!(
                        "task {}: planning input {reference:?}: {error}",
                        task.id
                    ))
                })?;
            require(
                result["state"] == "done",
                &format!(
                    "task {}: planning input {reference:?} is {}: {}",
                    task.id, result["state"], result["error"]
                ),
            )?;
        }
        Ok(())
    }

    pub(super) fn require_planning_inputs(&self, conversation: &str, turn: &str) -> Result<()> {
        if !self.store.team(conversation)?.planning_consultations() {
            return Ok(());
        }
        let basis = self.planning_basis(conversation)?;
        for kind in planning_kinds() {
            let request = self
                .planning_request(conversation, &basis, kind)?
                .ok_or_else(|| {
                    Error::Invalid(format!(
                        "before submit_plan call consult_planning for {} and use its findings",
                        tasks::work_kind_name(kind)
                    ))
                })?;
            let result = self.read_planning_result(
                conversation,
                PLANNER,
                turn,
                &json!({"reference":request["reference"]}),
            )?;
            require(
                result["state"] == "done",
                &format!(
                    "{} preparation is {}; read_planning_result or refresh the failed consultation before submit_plan",
                    tasks::work_kind_name(kind),
                    result["state"]
                ),
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
pub(super) fn prepared(core: &Core, conversation: &str) -> Vec<Value> {
    prepared_with_report(
        core,
        conversation,
        "Established facts and concrete verification scenarios",
    )
}

#[cfg(test)]
fn prepared_with_report(core: &Core, conversation: &str, report: &str) -> Vec<Value> {
    let basis = core.planning_basis(conversation).unwrap();
    let mut requests: Vec<Value> = Vec::new();
    for kind in planning_kinds() {
        let reference = format!("planning:{}", crate::id());
        let role = format!("planning-{}:{}", tasks::work_kind_name(kind), reference);
        let inputs: Vec<_> = requests
            .iter()
            .filter(|r| {
                prerequisites(kind)
                    .iter()
                    .any(|kind| r["kind"] == tasks::work_kind_name(*kind))
            })
            .map(|r| json!({"reference":r["reference"]}))
            .collect();
        let request = json!({"reference":reference,"role":role,"kind":tasks::work_kind_name(kind),"basis":basis,"inputs":inputs});
        core.store
            .append_event(conversation, None, None, "planning_consultation", &request)
            .unwrap();
        let turn = core
            .store
            .start_turn(conversation, &role, "fixture", 0, None)
            .unwrap();
        core.store
            .append_event(
                conversation,
                Some(&turn.id),
                None,
                "agent_final",
                &json!({"text":report}),
            )
            .unwrap();
        core.store
            .finish_turn(&turn.id, TurnStatus::Done, None)
            .unwrap();
        requests.push(request);
    }
    requests
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn planning_consultation_prompts_match_role_inputs_and_active_regime() {
        // Every consultation P08-P12 carries goal, output, the read-only
        // boundary, the decision owner and the explicit missing-input action.
        for kind in planning_kinds() {
            let name = tasks::work_kind_name(kind);
            let mut inputs = turn_inputs::TurnInputs::embedded();
            let prompt = consultation_prompt(
                &mut inputs,
                kind,
                tasks::Team::Feature,
                "Preserve drafts",
                "",
                None,
                &[],
            )
            .unwrap();
            assert!(prompt.contains("Goal:"), "{name}: {prompt}");
            assert!(prompt.contains("Output:"), "{name}: {prompt}");
            assert!(prompt.contains("Active rigor: feature"), "{name}");
            assert!(
                prompt.contains("Inspect the project read-only; do not modify files."),
                "{name}"
            );
            assert!(
                prompt.contains("Decisions belong to the Planner (or the user for scope changes)."),
                "{name}"
            );
            assert!(
                prompt.contains(
                    "Missing input or ambiguity: do not guess silently; finish with finish_turn"
                ),
                "{name}"
            );
            assert!(
                prompt.contains("Report only read-only checks you actually ran, if any."),
                "{name}"
            );
            // Empty scope and planner question blocks are skipped, and no
            // coordinator execution rules leak into a consultant prompt.
            assert!(!prompt.contains(prompts::SCOPE_AND_SOURCES_LABEL), "{name}");
            assert!(!prompt.contains(prompts::PLANNER_QUESTION_LABEL), "{name}");
            assert!(!prompt.contains("Route file changes"), "{name}");
            // Exactly one regime lens, the active one, never a catalogue.
            assert_eq!(prompt.matches("Regime focus:").count(), 1, "{name}");
            assert!(prompt.contains(prompts::REGIME_LENS_CODE_CHANGE), "{name}");
            assert!(
                !prompt.contains(prompts::REGIME_LENS_CODE_REVIEW)
                    && !prompt.contains(prompts::REGIME_LENS_REPORT_DELIVERY),
                "{name}"
            );
        }
        // UI Design is advisory: after the split this loop covers the forced
        // five only, while the consultable set additionally accepts UiDesign.
        assert_eq!(
            planning_kinds().count(),
            5,
            "the forced set stays at five kinds"
        );
        assert!(consultable_kinds().any(|kind| kind == WorkKind::UiDesign));
        let mut inputs = turn_inputs::TurnInputs::embedded();
        let prompt = consultation_prompt(
            &mut inputs,
            WorkKind::UiDesign,
            tasks::Team::Feature,
            "Preserve drafts",
            "",
            None,
            &[],
        )
        .unwrap();
        assert!(prompt.contains("Goal:"), "{prompt}");
        assert!(prompt.contains("Output:"), "{prompt}");
        assert!(
            prompt.contains(prompts::PLANNING_UI_DESIGN_REPORT),
            "{prompt}"
        );
        assert!(
            !prompt.contains("prerequisite") && !prompt.contains("Prerequisite"),
            "UI design has no prerequisites: {prompt}"
        );
        assert_eq!(prompt.matches("Regime focus:").count(), 1, "UI design");
        assert!(
            prompt.contains(prompts::REGIME_LENS_CODE_CHANGE),
            "UI design"
        );
        // P10-P12 require the prerequisite reports read to completion.
        for (kind, expected) in [
            (WorkKind::Dependencies, "Research"),
            (WorkKind::Architecture, "Analysis and Dependencies"),
            (WorkKind::TestDesign, "Analysis and Architecture"),
        ] {
            let name = tasks::work_kind_name(kind);
            let mut inputs = turn_inputs::TurnInputs::embedded();
            let prompt = consultation_prompt(
                &mut inputs,
                kind,
                tasks::Team::Feature,
                "Preserve drafts",
                "",
                None,
                &[],
            )
            .unwrap();
            assert!(
                prompt.contains(&format!("prerequisite {expected} report"))
                    || prompt.contains(&format!("prerequisite {expected} reports")),
                "{name}: {prompt}"
            );
            assert!(
                prompt.contains("read_planning_result (follow cursor until complete=true)"),
                "{name}"
            );
        }
        // Non-empty blocks appear in the fixed order.
        let mut inputs = turn_inputs::TurnInputs::embedded();
        let prompt = consultation_prompt(
            &mut inputs,
            WorkKind::Architecture,
            tasks::Team::CodeReview,
            "Preserve drafts",
            "docs/architecture.md",
            Some("Where do the gates land?"),
            &[json!({"kind":"analysis","reference":"planning:a"})],
        )
        .unwrap();
        let positions: Vec<usize> = [
            prompts::CONFIRMED_REQUIREMENTS_LABEL,
            prompts::SCOPE_AND_SOURCES_LABEL,
            prompts::PLANNER_QUESTION_LABEL,
            prompts::PLANNING_PREREQUISITES_LABEL,
        ]
        .into_iter()
        .map(|label| {
            prompt
                .find(label)
                .unwrap_or_else(|| panic!("{label} missing"))
        })
        .collect();
        assert!(
            positions.windows(2).all(|pair| pair[0] < pair[1]),
            "{positions:?}"
        );
        // The active regime injects only its own lens for each team.
        for (team, lens) in [
            (tasks::Team::SmallChange, prompts::REGIME_LENS_CODE_CHANGE),
            (tasks::Team::Feature, prompts::REGIME_LENS_CODE_CHANGE),
            (tasks::Team::Refactoring, prompts::REGIME_LENS_CODE_CHANGE),
            (tasks::Team::SecurityFix, prompts::REGIME_LENS_CODE_CHANGE),
            (
                tasks::Team::NoQualityGates,
                prompts::REGIME_LENS_CODE_CHANGE,
            ),
            (tasks::Team::CodeReview, prompts::REGIME_LENS_CODE_REVIEW),
            (tasks::Team::Research, prompts::REGIME_LENS_REPORT_DELIVERY),
            (tasks::Team::Document, prompts::REGIME_LENS_REPORT_DELIVERY),
        ] {
            let mut inputs = turn_inputs::TurnInputs::embedded();
            let prompt =
                consultation_prompt(&mut inputs, WorkKind::Research, team, "Req", "", None, &[])
                    .unwrap();
            assert_eq!(prompt.matches("Regime focus:").count(), 1, "{team:?}");
            assert!(prompt.contains(lens), "{team:?}: {prompt}");
            for other in [
                prompts::REGIME_LENS_CODE_CHANGE,
                prompts::REGIME_LENS_CODE_REVIEW,
                prompts::REGIME_LENS_REPORT_DELIVERY,
            ] {
                if other != lens {
                    assert!(!prompt.contains(other), "{team:?}: {prompt}");
                }
            }
            assert!(
                prompt.contains(&format!("Active rigor: {}.", team.name())),
                "{team:?}"
            );
        }
        // An unsupported kind is rejected instead of guessing a prompt.
        let mut inputs = turn_inputs::TurnInputs::embedded();
        assert!(
            consultation_prompt(
                &mut inputs,
                WorkKind::Delivery,
                tasks::Team::Feature,
                "",
                "",
                None,
                &[]
            )
            .is_err()
        );
    }

    #[test]
    fn serial_planning_indexes_five_large_reports_and_reuses_them_for_corrections() {
        let directory = tempfile::tempdir().unwrap();
        let mut config =
            crate::config::Config::from_toml(include_str!("../../../examples/antislop.toml"))
                .unwrap();
        config.policy.single_agent = true;
        let core = std::sync::Arc::new(
            crate::lean::Core::open(&directory.path().join("state"), config).unwrap(),
        );
        let conversation = core
            .store
            .create_conversation(directory.path().to_str().unwrap())
            .unwrap()
            .id;
        let body = "Established fact e\u{301} 👩‍💻 and verification scenario.\n".repeat(700);
        let requests = prepared_with_report(&core, &conversation, &body);
        let collect = || {
            core.collect_planning_reports(&conversation, 0, &AtomicBool::new(false))
                .unwrap()
        };
        let index = collect();
        let old_reports: Vec<_> = requests
            .iter()
            .map(|request| {
                json!({
                    "kind":request["kind"], "reference":request["reference"], "report":body,
                })
            })
            .collect();
        let previous = crate::lean::prompt_context::untrusted(
            "Completed planning reports collected by the runtime",
            &crate::lean::prompt_context::markdown(&old_reports),
        );
        assert!(index.len() < 1024);
        assert!(previous.len() > 100_000);
        assert!(!index.contains("Established fact"));
        assert!(
            core.store
                .last_turn(&conversation, PLANNER)
                .unwrap()
                .is_none()
        );
        for scenario in ["draft", "correction"] {
            assert_eq!(collect(), index);
            let turn = core
                .store
                .start_turn(&conversation, PLANNER, "fixture", 0, None)
                .unwrap();
            let mut response_bytes = 0;
            for request in &requests {
                let reference = &request["reference"];
                assert!(index.contains(reference.as_str().unwrap()));
                let mut actual = String::new();
                let mut cursor = Value::Null;
                loop {
                    let page = core
                        .agent_tool(
                            &conversation,
                            PLANNER,
                            &turn.id,
                            "read_planning_result",
                            &json!({
                                "reference":reference, "cursor":cursor,
                            }),
                        )
                        .unwrap();
                    response_bytes += page.to_string().len();
                    assert_eq!(&page["reference"], reference);
                    actual.push_str(page["report"].as_str().unwrap());
                    if page["complete"] == true {
                        break;
                    }
                    cursor = page["cursor"].clone();
                }
                assert_eq!(actual, body);
            }
            core.store
                .finish_turn(&turn.id, TurnStatus::Done, None)
                .unwrap();
            eprintln!(
                "{scenario}: inline report index before={} after={} MCP response bytes={response_bytes}",
                previous.len(),
                index.len()
            );
        }
    }

    /// A core in single-agent mode whose planning executor is a fake codex
    /// CLI, so an on-demand consultation really runs without a provider. The
    /// ui_design consult falls back to the research route's executor profile.
    fn single_agent_fake_cli_core(directory: &tempfile::TempDir) -> std::sync::Arc<Core> {
        let script = directory.path().join("fake-codex");
        std::fs::write(
            &script,
            r#"#!/bin/sh
session="session-$$"
for arg; do
  case "$arg" in session-*) session="$arg" ;; esac
done
printf '{"type":"thread.started","thread_id":"%s"}\n' "$session"
echo '{"type":"item.completed","item":{"type":"agent_message","text":"complete report"}}'
echo '{"type":"turn.completed"}'
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        crate::lean::native::fixture::interactive(&script);
        let config = crate::config::Config::from_toml(
            &include_str!("../../../examples/antislop.toml")
                .replace("single_agent = false", "single_agent = true")
                .replace(
                    "binary = \"codex\"",
                    &format!("binary = {:?}", script.to_str().unwrap()),
                )
                .replace(
                    "[profiles.execution]\nprovider = \"agy\"",
                    "[profiles.execution]\nprovider = \"codex\"",
                ),
        )
        .unwrap();
        crate::lean::Core::open(&directory.path().join("state"), config).unwrap()
    }

    #[test]
    fn single_agent_on_demand_ui_design_consult_runs_serially_while_forced_kinds_stay_collected() {
        let directory = tempfile::tempdir().unwrap();
        let core = single_agent_fake_cli_core(&directory);
        let conversation = core
            .store
            .create_conversation(directory.path().to_str().unwrap())
            .unwrap()
            .id;
        core.store.db().execute(
            "UPDATE session_workflow SET phase='planning', summary='Redesign the settings surface' WHERE conversation_id=?1",
            [&conversation],
        ).unwrap();
        let turn = core
            .store
            .start_turn(&conversation, PLANNER, "fixture", 0, None)
            .unwrap();
        // Forced kinds keep their current behavior: the runtime collects them
        // before the planner starts, so the tool refuses them.
        let error = core
            .agent_tool(
                &conversation,
                PLANNER,
                &turn.id,
                "consult_planning",
                &json!({"kind":"research","question":"Which dependencies are current?"}),
            )
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("collects planning reports before starting the planner"),
            "{error}"
        );
        // The advisory kind runs on demand through the serial single-agent
        // path: the call returns the finished report inline instead of a
        // background "running" reference.
        let result = core
            .agent_tool(
                &conversation,
                PLANNER,
                &turn.id,
                "consult_planning",
                &json!({"kind":"ui_design","question":"Sketch the settings surface"}),
            )
            .unwrap();
        assert_eq!(result["state"], "done", "{result}");
        assert_eq!(result["kind"], "ui_design");
        // The fixture CLI answers planning consultations through the gateway.
        assert!(
            result["report"]
                .as_str()
                .unwrap()
                .contains("Fixture preparation (ui_design)"),
            "report: {}",
            result["report"]
        );
        // The consultation is retained like any other planning consultation.
        let kinds: Vec<String> = core
            .store
            .events_since(&conversation, 0, 100)
            .unwrap()
            .iter()
            .filter(|event| event.kind == "planning_consultation")
            .map(|event| event.payload["kind"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(kinds, vec!["ui_design".to_owned()]);
    }

    #[test]
    fn parallel_planning_collects_five_reports_in_wave_order_and_reuses_the_cache() {
        let (_dir, core, conversation) = super::super::tests::core();
        assert!(!core.config_snapshot().policy.single_agent);
        let waves: Vec<Vec<WorkKind>> = planning_waves().iter().map(|wave| wave.to_vec()).collect();
        assert_eq!(
            waves,
            vec![
                vec![WorkKind::Research, WorkKind::Analysis],
                vec![WorkKind::Dependencies],
                vec![WorkKind::Architecture],
                vec![WorkKind::TestDesign],
            ]
        );
        let requests = prepared_with_report(&core, &conversation, "Parallel wave evidence.");
        let index = core
            .collect_planning_reports(&conversation, 0, &AtomicBool::new(false))
            .unwrap();
        let again = core
            .collect_planning_reports(&conversation, 0, &AtomicBool::new(false))
            .unwrap();
        assert_eq!(
            index, again,
            "a repeated collect must reuse the cached reports"
        );
        let references: Vec<&str> = requests
            .iter()
            .map(|request| request["reference"].as_str().unwrap())
            .collect();
        let positions: Vec<usize> = references
            .iter()
            .map(|reference| index.find(reference).unwrap())
            .collect();
        // The index keeps the canonical kind order regardless of wave timing.
        assert!(positions.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(
            core.store
                .events_since(&conversation, 0, 100)
                .unwrap()
                .iter()
                .filter(|event| event.kind == "planning_consultation")
                .count(),
            5,
            "collecting twice must not schedule duplicate consultations"
        );
    }

    #[test]
    fn planning_requires_completed_inputs_and_reuses_them_across_corrections() {
        let (_dir, core, conversation) = super::super::tests::core();
        core.store.db().execute("UPDATE session_workflow SET phase='planning',summary='Preserve drafts' WHERE conversation_id=?1", [&conversation]).unwrap();
        let turn = core
            .store
            .start_turn(&conversation, PLANNER, "fixture", 0, None)
            .unwrap();
        assert!(
            core.require_planning_inputs(&conversation, &turn.id)
                .unwrap_err()
                .to_string()
                .contains("research")
        );
        let requests = prepared(&core, &conversation);
        core.require_planning_inputs(&conversation, &turn.id)
            .unwrap();
        for request in &requests {
            let result = core
                .agent_tool(
                    &conversation,
                    PLANNER,
                    &turn.id,
                    "consult_planning",
                    &json!({"kind":request["kind"],"question":"Use established findings"}),
                )
                .unwrap();
            assert_eq!(result["reference"], request["reference"]);
            assert_eq!(result["state"], "done");
            assert!(
                result["report"]
                    .as_str()
                    .unwrap()
                    .contains("Established facts")
            );
        }
        core.store
            .add_message(
                &conversation,
                REPLAN,
                "Rearrange tasks without redoing preparation",
            )
            .unwrap();
        core.store
            .add_message(&conversation, PLAN_REVIEWER, "Clarify acceptance criteria")
            .unwrap();
        core.require_planning_inputs(&conversation, &turn.id)
            .unwrap();
        assert_eq!(
            core.store
                .events_since(&conversation, 0, 100)
                .unwrap()
                .iter()
                .filter(|e| e.kind == "planning_consultation")
                .count(),
            5
        );
        let plan = core.store.add_plan(&conversation, &[json!({"id":"inspect","title":"Inspect","goal":"Report findings","kind":"analysis","change_kind":"none","acceptance_criteria":[{"id":"C1","text":"Findings are supported"}]})]).unwrap();
        let scope = core
            .store
            .create_scope(&conversation, "Preserve drafts")
            .unwrap();
        core.store
            .bind_plan_scope(&conversation, &plan[0].plan_id, &scope.id)
            .unwrap();
        core.require_planning_inputs(&conversation, &turn.id)
            .unwrap();
        core.store
            .register_source(&conversation, "Additional source evidence")
            .unwrap();
        assert!(
            core.require_planning_inputs(&conversation, &turn.id)
                .is_err()
        );
        let refreshed = prepared(&core, &conversation);
        core.require_planning_inputs(&conversation, &turn.id)
            .unwrap();
        let changed = core
            .store
            .create_scope(
                &conversation,
                "Preserve unsent drafts during conversation switching",
            )
            .unwrap();
        let next = core
            .store
            .add_plan(&conversation, &[plan[0].spec.clone()])
            .unwrap();
        core.store
            .bind_plan_scope(&conversation, &next[0].plan_id, &changed.id)
            .unwrap();
        core.require_planning_inputs(&conversation, &turn.id)
            .unwrap();
        let reports = core
            .collect_planning_reports(&conversation, 0, &AtomicBool::new(false))
            .unwrap();
        for request in refreshed {
            assert!(reports.contains(request["reference"].as_str().unwrap()));
        }
        core.store
            .db()
            .execute(
                "UPDATE session_workflow SET summary='New requirements' WHERE conversation_id=?1",
                [&conversation],
            )
            .unwrap();
        assert!(
            core.require_planning_inputs(&conversation, &turn.id)
                .is_err()
        );
    }

    #[test]
    fn refreshing_a_producer_invalidates_only_its_consumers_and_history_stays_readable() {
        let (_dir, core, conversation) = super::super::tests::core();
        let turn = core
            .store
            .start_turn(&conversation, PLANNER, "fixture", 0, None)
            .unwrap();
        let requests = prepared(&core, &conversation);
        let mut new_research = requests[0].clone();
        new_research["reference"] = json!(format!("planning:{}", crate::id()));
        core.store
            .append_event(
                &conversation,
                Some(&turn.id),
                None,
                "planning_consultation",
                &new_research,
            )
            .unwrap();
        let basis = core.planning_basis(&conversation).unwrap();
        assert!(
            core.planning_request(&conversation, &basis, WorkKind::Analysis)
                .unwrap()
                .is_some()
        );
        for kind in [
            WorkKind::Dependencies,
            WorkKind::Architecture,
            WorkKind::TestDesign,
        ] {
            assert!(
                core.planning_request(&conversation, &basis, kind)
                    .unwrap()
                    .is_none()
            );
        }
        let old = core
            .agent_tool(
                &conversation,
                PLANNER,
                &turn.id,
                "read_planning_result",
                &json!({"reference":requests[2]["reference"]}),
            )
            .unwrap();
        assert_eq!(old["state"], "done");
        assert_eq!(old["historical"], true);
        let other = core.store.create_conversation("other").unwrap();
        let foreign = core
            .store
            .start_turn(&other.id, PLANNER, "fixture", 0, None)
            .unwrap();
        assert!(
            core.agent_tool(
                &other.id,
                PLANNER,
                &foreign.id,
                "read_planning_result",
                &json!({"reference":requests[0]["reference"]})
            )
            .is_err()
        );
    }

    #[test]
    fn consultation_order_failures_and_paging_are_explicit() {
        let (_dir, core, conversation) = super::super::tests::core();
        core.store
            .db()
            .execute(
                "UPDATE session_workflow SET phase='planning' WHERE conversation_id=?1",
                [&conversation],
            )
            .unwrap();
        let turn = core
            .store
            .start_turn(&conversation, PLANNER, "fixture", 0, None)
            .unwrap();
        let error = core
            .agent_tool(
                &conversation,
                PLANNER,
                &turn.id,
                "consult_planning",
                &json!({"kind":"architecture","question":"Define interfaces"}),
            )
            .unwrap_err();
        assert!(
            error.to_string().contains("consult analysis first"),
            "{error}"
        );
        let requests = prepared(&core, &conversation);
        let research_role = requests[0]["role"].as_str().unwrap();
        let report_turn = core
            .store
            .last_turn(&conversation, research_role)
            .unwrap()
            .unwrap();
        let report = "界e\u{301}".repeat(9000);
        core.store
            .append_event(
                &conversation,
                Some(&report_turn.id),
                None,
                "agent_final",
                &json!({"text":report}),
            )
            .unwrap();
        let mut args = json!({"reference":requests[0]["reference"]});
        let mut read = String::new();
        loop {
            let page = core
                .agent_tool(
                    &conversation,
                    PLANNER,
                    &turn.id,
                    "read_planning_result",
                    &args,
                )
                .unwrap();
            let text = page["report"].as_str().unwrap();
            assert!(text.len() <= 16384);
            read.push_str(text);
            if page["complete"] == true {
                break;
            }
            args["cursor"] = page["cursor"].clone();
        }
        assert_eq!(read, report);
        core.store
            .append_event(
                &conversation,
                Some(&turn.id),
                None,
                "planning_consultation_failed",
                &json!({"reference":requests[0]["reference"],"error":"spawn: executable missing"}),
            )
            .unwrap();
        let failed = core
            .agent_tool(
                &conversation,
                PLANNER,
                &turn.id,
                "read_planning_result",
                &json!({"reference":requests[0]["reference"]}),
            )
            .unwrap();
        assert_eq!(failed["state"], "failed");
        assert_eq!(failed["error"], "spawn: executable missing");
        assert!(
            core.require_planning_inputs(&conversation, &turn.id)
                .is_err()
        );
    }

    #[test]
    fn ui_design_report_contract_covers_findings_sketch_coverage_and_no_ui() {
        let report = report_requirements(WorkKind::UiDesign).unwrap();
        assert!(report.starts_with("Goal:"), "{report}");
        // (a) findings on the current frontend, with files cited from the project.
        assert!(report.contains("stack and framework"), "{report}");
        assert!(report.contains("screens and components"), "{report}");
        assert!(
            report.contains("concrete affected files cited from the project"),
            "{report}"
        );
        // (b) at least one ASCII sketch, always ASCII regardless of frontend type.
        assert!(report.contains("at least one ASCII sketch"), "{report}");
        assert!(
            report.contains("plain ASCII characters regardless of the frontend type"),
            "{report}"
        );
        // (c) the sketch-coverage statement: layout/components/flow, not pixels.
        assert!(report.contains("the sketch covers"), "{report}");
        assert!(
            report.contains("layout, components or flow, not pixel fidelity"),
            "{report}"
        );
        // (d) the explicit no-UI-found branch lists what was inspected.
        assert!(report.contains("no user-facing surface exists"), "{report}");
        assert!(
            report.contains("listing what was inspected instead of an invented mockup"),
            "{report}"
        );
    }

    #[test]
    fn consult_planning_accepts_advisory_ui_design_kind() {
        let (_dir, core, conversation) = super::super::tests::core();
        core.store
            .db()
            .execute(
                "UPDATE session_workflow SET phase='planning', summary='Preserve drafts' WHERE conversation_id=?1",
                [&conversation],
            )
            .unwrap();
        let turn = core
            .store
            .start_turn(&conversation, PLANNER, "fixture", 0, None)
            .unwrap();
        // A finished advisory consultation is cached exactly like a forced one.
        let basis = core.planning_basis(&conversation).unwrap();
        let reference = format!("planning:{}", crate::id());
        let role = format!(
            "planning-ui_design:{}",
            reference.trim_start_matches("planning:")
        );
        let request =
            json!({"reference":reference,"role":role,"kind":"ui_design","basis":basis,"inputs":[]});
        core.store
            .append_event(&conversation, None, None, "planning_consultation", &request)
            .unwrap();
        let report_turn = core
            .store
            .start_turn(&conversation, &role, "fixture", 0, None)
            .unwrap();
        core.store
            .append_event(
                &conversation,
                Some(&report_turn.id),
                None,
                "agent_final",
                &json!({"text":"UI design findings and an ASCII sketch."}),
            )
            .unwrap();
        core.store
            .finish_turn(&report_turn.id, TurnStatus::Done, None)
            .unwrap();
        let result = core
            .agent_tool(
                &conversation,
                PLANNER,
                &turn.id,
                "consult_planning",
                &json!({"kind":"ui_design","question":"Sketch the settings surface"}),
            )
            .unwrap();
        assert_eq!(result["reference"], reference);
        assert_eq!(result["state"], "done");
        assert!(result["report"].as_str().unwrap().contains("ASCII sketch"));
        // The rejection for genuinely unsupported kinds is generated from the
        // consultable set and names the advisory kind.
        let error = core
            .agent_tool(
                &conversation,
                PLANNER,
                &turn.id,
                "consult_planning",
                &json!({"kind":"writing","question":"Which wording ships?"}),
            )
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("ui_design") && error.contains("test_design"),
            "{error}"
        );
    }

    #[test]
    fn on_demand_ui_design_consult_records_its_kind_and_role_in_the_event_log() {
        // A provider binary that cannot exist: the specialist turn must fail
        // at launch instead of spawning a real agent, while the consultation
        // event written by the request path stays assertable.
        let toml = include_str!("../../../examples/antislop.toml")
            .replace(
                "binary = \"agy\"",
                "binary = \"/nonexistent/antislop-test-agy\"",
            )
            .replace(
                "binary = \"codex\"",
                "binary = \"/nonexistent/antislop-test-codex\"",
            );
        let config = crate::config::Config::from_toml(&toml).unwrap();
        let directory = tempfile::tempdir().unwrap();
        let core = Core::open(&directory.path().join("state"), config).unwrap();
        let conversation = core
            .store
            .create_conversation(directory.path().to_str().unwrap())
            .unwrap()
            .id;
        core.store
            .db()
            .execute(
                "UPDATE session_workflow SET phase='planning', summary='Sketch the settings surface' WHERE conversation_id=?1",
                [&conversation],
            )
            .unwrap();
        let turn = core
            .store
            .start_turn(&conversation, PLANNER, "fixture", 0, None)
            .unwrap();
        // No cached consultation: this is the real on-demand request path.
        let result = core
            .agent_tool(
                &conversation,
                PLANNER,
                &turn.id,
                "consult_planning",
                &json!({"kind":"ui_design","question":"Sketch the settings surface"}),
            )
            .unwrap();
        // Release the specialist worker promptly; its launch failure only
        // closes the consultation and never changes the recorded request.
        core.cancel_operations();
        assert_eq!(result["state"], "running");
        let reference = result["reference"].as_str().unwrap().to_owned();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let events = loop {
            let events = core.store.events_since(&conversation, 0, 100).unwrap();
            let settled = events.iter().any(|event| {
                event.kind == "planning_consultation_failed"
                    && event.payload["reference"].as_str() == Some(reference.as_str())
            });
            if settled || std::time::Instant::now() >= deadline {
                break events;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        let consultation = events
            .iter()
            .find(|event| {
                event.kind == "planning_consultation"
                    && event.payload["reference"].as_str() == Some(reference.as_str())
            })
            .expect("the on-demand consult recorded its planning_consultation event");
        // The history carries the advisory kind and the specialist role string
        // exactly as every other surface reads them.
        assert_eq!(consultation.payload["kind"], json!("ui_design"));
        assert_eq!(
            consultation.payload["role"],
            json!(format!(
                "planning-ui_design:{}",
                reference.trim_start_matches("planning:")
            ))
        );
        assert_eq!(consultation.payload["inputs"], json!([]));
        // The failed launch is reported through the same history the planner
        // reads, and never as a completed ui_design report.
        let failed = events.iter().any(|event| {
            event.kind == "planning_consultation_failed"
                && event.payload["reference"].as_str() == Some(reference.as_str())
        });
        assert!(
            failed,
            "the worker must close the consultation before the deadline; events: {events:?}"
        );
    }

    #[test]
    fn submit_plan_succeeds_without_ui_design_consult() {
        let (_dir, core, conversation) = super::super::tests::core();
        core.store
            .db()
            .execute(
                "UPDATE session_workflow SET phase='planning', summary='Preserve drafts' WHERE conversation_id=?1",
                [&conversation],
            )
            .unwrap();
        let turn = core
            .store
            .start_turn(&conversation, PLANNER, "fixture", 0, None)
            .unwrap();
        let _requests = prepared(&core, &conversation);
        core.require_planning_inputs(&conversation, &turn.id)
            .unwrap();
        let submitted = core
            .agent_tool(
                &conversation,
                PLANNER,
                &turn.id,
                "submit_plan",
                &json!({
                    "document": "# Preserve drafts\nInspect and report findings without touching code.",
                    "tasks": [{
                        "id": "inspect",
                        "title": "Inspect",
                        "goal": "Report findings from the established preparation reports.",
                        "kind": "analysis",
                        "change_kind": "none",
                        "depends_on": [],
                        "acceptance_criteria": [{"id":"C1","text":"Findings are supported"}]
                    }]
                }),
            )
            .expect("the forced five consultations are enough; ui_design stays advisory");
        assert_eq!(submitted["recorded"], true);
        // No ui_design consultation was ever scheduled.
        let kinds: Vec<String> = core
            .store
            .events_since(&conversation, 0, 100)
            .unwrap()
            .iter()
            .filter(|event| event.kind == "planning_consultation")
            .map(|event| event.payload["kind"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(kinds.len(), 5);
        assert!(!kinds.iter().any(|kind| kind == "ui_design"));
    }

    #[test]
    fn small_change_skips_planning_consultations_and_allows_direct_plan_submission() {
        let (_dir, core, conversation) = super::super::tests::core();
        core.store
            .db()
            .execute(
                "UPDATE session_workflow SET phase='planning', summary='Fix typo in README' WHERE conversation_id=?1",
                [&conversation],
            )
            .unwrap();
        core.store
            .select_team(&conversation, tasks::Team::SmallChange, "Small fix")
            .unwrap();
        assert!(!tasks::Team::SmallChange.planning_consultations());
        for team in tasks::Team::ALL {
            assert_eq!(
                team.planning_consultations(),
                team != tasks::Team::SmallChange
            );
        }
        let turn = core
            .store
            .start_turn(&conversation, PLANNER, "fixture", 0, None)
            .unwrap();
        let consult = core.agent_tool(
            &conversation,
            PLANNER,
            &turn.id,
            "consult_planning",
            &json!({"kind":"research"}),
        );
        assert!(consult.is_err());
        assert!(
            consult
                .unwrap_err()
                .to_string()
                .contains("disabled for small-change")
        );
        core.require_planning_inputs(&conversation, &turn.id)
            .unwrap();
        let submitted = core.agent_tool(
            &conversation,
            PLANNER,
            &turn.id,
            "submit_plan",
            &json!({
                "document": "# Fix typo\nSingle contained task.",
                "team": "small-change",
                "team_reason": "Small fix",
                "tasks": [{
                    "id": "fix-typo",
                    "title": "Fix typo in README",
                    "goal": "Correct the spelling mistake in README.md.",
                    "kind": "implementation",
                    "change_kind": "code",
                    "depends_on": [],
                    "acceptance_criteria": [{"id":"C1","text":"Typo fixed and verified."}]
                }]
            }),
        );
        assert!(submitted.is_ok(), "{submitted:?}");
    }
}
