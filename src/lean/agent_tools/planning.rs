//! Planner-owned preparation. Reports are retained once as ordinary agent turns.
use super::dependencies::page_text;
use super::turn_inputs::ReadFor;
use super::*;
use crate::lean::prompts;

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
        WorkKind::Architecture => &[WorkKind::Analysis],
        _ => &[],
    }
}

fn report_requirements(kind: WorkKind) -> Result<&'static str> {
    Ok(match kind {
        WorkKind::Analysis => prompts::PLANNING_ANALYSIS_REPORT,
        WorkKind::Architecture => prompts::PLANNING_ARCHITECTURE_REPORT,
        WorkKind::UiDesign => prompts::PLANNING_UI_DESIGN_REPORT,
        _ => {
            return Err(Error::Invalid(
                "unsupported planning consultation kind".into(),
            ));
        }
    })
}

/// Assembles one consultation prompt: the shared skeleton, the per-kind
/// goal/output, and only non-empty input blocks in the fixed order
/// (requirements, scope, question, prerequisites).
fn consultation_prompt(
    inputs: &mut turn_inputs::TurnInputs,
    kind: WorkKind,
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
        report_requirements(kind)?,
        prompts::CLEAR_TEXT_RULES,
        blocks.join("\n\n")
    ))
}

/// `kinds` in groups that can work side by side, because what they need is
/// done by an earlier group.
fn planning_waves(kinds: &[WorkKind]) -> Vec<Vec<WorkKind>> {
    let (first, second): (Vec<_>, Vec<_>) = kinds
        .iter()
        .partition(|kind| prerequisites(**kind).is_empty());
    let waves = [first, second].into_iter();
    waves.filter(|wave| !wave.is_empty()).collect()
}

impl Core {
    /// The work that specialists do before the planner of this goal drafts.
    fn preparing_kinds(&self, conversation: &str) -> Result<Vec<WorkKind>> {
        let agents = self.store.agents(conversation)?.iter();
        let preparing = agents.filter(|agent| agent.prepares_plan());
        Ok(preparing.filter_map(tasks::OptionalAgent::kind).collect())
    }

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
        let sources = store::query_column::<String>(
            &self.store.db(),
            "SELECT hash FROM conversation_sources WHERE conversation_id=?1 ORDER BY hash",
            [conversation],
        )?;
        crate::hash_json(&(
            &requirements,
            // Preserve the key used before the first draft in existing conversations.
            &requirements,
            sources,
        ))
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
        require(
            !self.config_snapshot().policy.single_agent,
            "the runtime collects planning reports before starting the planner in single-agent mode; an on-demand consultation cannot run beside the planner there, so draft the plan from the collected reports and put design questions to the user directly",
        )?;
        self.request_planning_consultation(conversation, turn, args, None)
    }

    /// Runs the chosen consultations before the planner's turn, side by side
    /// where they allow it and one at a time with `single_agent`. They are
    /// cached per `planning_basis`, so a correction reuses unchanged reports.
    pub(in crate::lean) fn collect_planning_reports(
        self: &Arc<Self>,
        conversation: &str,
        upto: u64,
        cancel: &AtomicBool,
    ) -> Result<String> {
        let kinds = self.preparing_kinds(conversation)?;
        let waves = if self.config_snapshot().policy.single_agent {
            kinds.into_iter().map(|kind| vec![kind]).collect()
        } else {
            planning_waves(&kinds)
        };
        let mut reports: Vec<Value> = Vec::new();
        for wave in waves {
            reports.extend(self.collect_wave(conversation, &wave, upto, cancel)?);
        }
        Ok(crate::lean::prompt_context::untrusted(
            prompts::PLANNING_REPORT_INDEX_LABEL,
            &crate::lean::prompt_context::markdown(&reports),
        ))
    }

    fn collect_wave(
        self: &Arc<Self>,
        conversation: &str,
        kinds: &[WorkKind],
        upto: u64,
        cancel: &AtomicBool,
    ) -> Result<Vec<Value>> {
        let collect = |kind| self.collect_one_planning_report(conversation, kind, upto, cancel);
        std::thread::scope(|scope| {
            let workers: Vec<_> = kinds
                .iter()
                .map(|kind| scope.spawn(move || collect(*kind)))
                .collect();
            let reports = workers.into_iter().map(|worker| {
                let panicked = || Error::Invalid("planning consultation worker panicked".into());
                worker.join().map_err(|_| panicked())?
            });
            reports.collect()
        })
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
        let chosen = self.preparing_kinds(conversation)?;
        require(
            chosen.contains(&kind),
            &format!(
                "kind: {} is not chosen for this goal; chosen: {}",
                tasks::work_kind_name(kind),
                self.store.agents(conversation)?
            ),
        )?;
        let question = if serial.is_some() {
            None
        } else {
            Some(required_text(args, "question")?)
        };
        let basis = self.planning_basis(conversation)?;
        let lock = self.locks.turn(
            conversation,
            &format!("consult:{basis}:{}", tasks::work_kind_name(kind)),
        );
        let _request = lock.lock().expect("planning consultation mutex");
        if let Some(request) = self.planning_request(conversation, &basis, kind)? {
            let result = self.consultation_result(conversation, turn, &request)?;
            if args["refresh"] != true
                || result["state"] == "running"
                || serial.is_some() && result["state"] == "done"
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
            let result = self.consultation_result(conversation, turn, &request)?;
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
                self.record_consultation_failure(conversation, parent, &reference, &error)?;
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
                let parent = Some(parent.as_str());
                let _ =
                    core.record_consultation_failure(&conversation, parent, &request_ref, &error);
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

    /// A forced stop cuts a consultation off; it has not failed, and its
    /// interrupted turn must stay what `read_planning_result` reports.
    fn record_consultation_failure(
        &self,
        conversation: &str,
        parent: Option<&str>,
        reference: &str,
        error: &Error,
    ) -> Result<()> {
        if !self.fenced() {
            self.store.append_event(
                conversation,
                parent,
                None,
                "planning_consultation_failed",
                &json!({"reference":reference,"error":error.to_string()}),
            )?;
        }
        Ok(())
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
            upto_message,
            ..TurnSetup::new(
                SessionPolicy::Independent,
                conversation,
                role.into(),
                config.resolve_chain(kind, RoleKind::Executor),
                project,
            )
        };
        let answer = self.turn(setup, cancel, |_, turn_inputs| {
            consultation_prompt(turn_inputs, kind, &requirements, &scope, question, inputs)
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

    fn consultation_result(
        &self,
        conversation: &str,
        turn: &str,
        request: &Value,
    ) -> Result<Value> {
        self.read_planning_result(
            conversation,
            PLANNER,
            turn,
            &json!({"reference":request["reference"]}),
        )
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
        let binding = crate::hash_json(&(conversation, role, turn, &reference))?;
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
        let basis = self.planning_basis(conversation)?;
        for kind in self.preparing_kinds(conversation)? {
            let request = self
                .planning_request(conversation, &basis, kind)?
                .ok_or_else(|| {
                    Error::Invalid(format!(
                        "before submit_plan call consult_planning for {} and use its findings",
                        tasks::work_kind_name(kind)
                    ))
                })?;
            let result = self.consultation_result(conversation, turn, &request)?;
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
    for kind in core.preparing_kinds(conversation).unwrap() {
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

    fn prompt_of(kind: WorkKind) -> String {
        let mut inputs = turn_inputs::TurnInputs::embedded();
        consultation_prompt(&mut inputs, kind, "Preserve drafts", "", None, &[]).unwrap()
    }

    #[test]
    fn planning_consultation_prompts_carry_the_role_the_limits_and_what_to_read() {
        for kind in [
            WorkKind::Analysis,
            WorkKind::Architecture,
            WorkKind::UiDesign,
        ] {
            let prompt = prompt_of(kind);
            for text in [
                "Goal:",
                "Output:",
                "Inspect the project read-only; do not modify files.",
                "Decisions belong to the Planner (or the user for scope changes).",
                "Missing input or ambiguity: do not guess silently; finish with finish_turn",
                "Report only read-only checks you actually ran, if any.",
                report_requirements(kind).unwrap(),
            ] {
                assert!(prompt.contains(text), "{kind:?} lacks {text}");
            }
            // Empty scope and planner question blocks are skipped, and no
            // coordinator execution rules leak into a consultant prompt.
            for text in [
                prompts::SCOPE_AND_SOURCES_LABEL,
                prompts::PLANNER_QUESTION_LABEL,
                "Route file changes",
            ] {
                assert!(!prompt.contains(text), "{kind:?} has {text}");
            }
        }
        // Only the design builds on a report that has to be read first.
        let architecture = prompt_of(WorkKind::Architecture);
        assert!(architecture.contains("prerequisite Analysis report"));
        assert!(architecture.contains("read_planning_result (follow cursor until complete=true)"));
        assert!(
            !prompt_of(WorkKind::UiDesign)
                .to_lowercase()
                .contains("prerequisite")
        );
        // An unsupported kind is rejected instead of guessing a prompt.
        let mut inputs = turn_inputs::TurnInputs::embedded();
        assert!(consultation_prompt(&mut inputs, WorkKind::Delivery, "", "", None, &[]).is_err());
    }

    #[test]
    fn consultation_inputs_keep_their_order() {
        let mut inputs = turn_inputs::TurnInputs::embedded();
        let prompt = consultation_prompt(
            &mut inputs,
            WorkKind::Architecture,
            "Preserve drafts",
            "docs/architecture.md",
            Some("Where do the gates land?"),
            &[json!({"kind":"analysis","reference":"planning:a"})],
        )
        .unwrap();
        let positions = [
            prompts::CONFIRMED_REQUIREMENTS_LABEL,
            prompts::SCOPE_AND_SOURCES_LABEL,
            prompts::PLANNER_QUESTION_LABEL,
            prompts::PLANNING_PREREQUISITES_LABEL,
        ]
        .map(|label| prompt.find(label).unwrap());
        assert!(positions.is_sorted(), "{positions:?}");
    }

    #[test]
    fn chosen_specialists_work_side_by_side_unless_one_needs_the_other() {
        use WorkKind::{Analysis, Architecture, UiDesign};
        assert_eq!(
            planning_waves(&[Analysis, Architecture, UiDesign]),
            [vec![Analysis, UiDesign], vec![Architecture]]
        );
        assert_eq!(planning_waves(&[UiDesign]), [[UiDesign]]);
        assert!(planning_waves(&[]).is_empty());
    }

    #[test]
    fn serial_planning_indexes_five_large_reports_and_reuses_them_for_corrections() {
        let directory = tempfile::tempdir().unwrap();
        let mut config = crate::config::Config::example();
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
        assert!(previous.len() > 50_000);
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

    /// Regression for the single-agent deadlock: the planner holds the only
    /// serial execution slot, so a specialist CLI must never start beside it.
    /// An on-demand ui_design consult under `policy.single_agent` is refused
    /// immediately with actionable guidance instead of hanging the daemon.
    #[test]
    fn single_agent_refuses_on_demand_consults_with_an_actionable_error() {
        let directory = tempfile::tempdir().unwrap();
        let config = crate::config::Config::from_toml(
            &crate::config::EXAMPLE_TOML.replace("single_agent = false", "single_agent = true"),
        )
        .unwrap();
        let core = crate::lean::Core::open(&directory.path().join("state"), config).unwrap();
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
        // Every kind, chosen for the goal or not, is refused with
        // the same clear error; nothing is scheduled and no CLI starts, so
        // the planner turn cannot stall behind the one serial execution slot.
        for kind in ["analysis", "ui_design"] {
            let error = core
                .agent_tool(
                    &conversation,
                    PLANNER,
                    &turn.id,
                    "consult_planning",
                    &json!({"kind": kind, "question": "Sketch the settings surface"}),
                )
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("collects planning reports before starting the planner"),
                "{error}"
            );
            assert!(error.contains("draft the plan"), "{error}");
        }
        assert!(
            core.store
                .events_since(&conversation, 0, 100)
                .unwrap()
                .iter()
                .all(|event| event.kind != "planning_consultation"),
            "no consultation may be scheduled in single-agent mode"
        );
    }

    #[test]
    fn parallel_planning_collects_two_reports_in_wave_order_and_reuses_the_cache() {
        let (_dir, core, conversation) = super::super::tests::core();
        assert!(!core.config_snapshot().policy.single_agent);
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
            2,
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
                .contains("analysis")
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
            2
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
        let mut new_analysis = requests[0].clone();
        new_analysis["reference"] = json!(format!("planning:{}", crate::id()));
        core.store
            .append_event(
                &conversation,
                Some(&turn.id),
                None,
                "planning_consultation",
                &new_analysis,
            )
            .unwrap();
        let basis = core.planning_basis(&conversation).unwrap();
        assert!(
            core.planning_request(&conversation, &basis, WorkKind::Analysis)
                .unwrap()
                .is_some()
        );
        assert!(
            core.planning_request(&conversation, &basis, WorkKind::Architecture)
                .unwrap()
                .is_none()
        );
        let old = core
            .agent_tool(
                &conversation,
                PLANNER,
                &turn.id,
                "read_planning_result",
                &json!({"reference":requests[1]["reference"]}),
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
    fn a_finished_ui_design_consultation_is_answered_from_the_cache() {
        let (_dir, core, conversation) = super::super::tests::core();
        core.store
            .choose_agents(&conversation, tasks::AgentSet::all())
            .unwrap();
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
        // consultable set and names every chosen kind.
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
            error.contains("ui_design") && error.contains("architecture"),
            "{error}"
        );
    }

    #[test]
    fn on_demand_ui_design_consult_records_its_kind_and_role_in_the_event_log() {
        // A provider binary that cannot exist: the specialist turn must fail
        // at launch instead of spawning a real agent, while the consultation
        // event written by the request path stays assertable.
        let toml = crate::config::EXAMPLE_TOML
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
            .choose_agents(&conversation, tasks::AgentSet::all())
            .unwrap();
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
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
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
        // The history carries the kind and the specialist role string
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
    fn submit_plan_needs_only_the_chosen_consultations() {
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
            .expect("the chosen consultations are enough");
        assert_eq!(submitted["recorded"], true);
        let kinds: Vec<String> = core
            .store
            .events_since(&conversation, 0, 100)
            .unwrap()
            .iter()
            .filter(|event| event.kind == "planning_consultation")
            .map(|event| event.payload["kind"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(kinds.len(), 2);
        assert!(!kinds.iter().any(|kind| kind == "ui_design"));
    }

    #[test]
    fn a_goal_without_specialists_is_planned_directly() {
        let (_dir, core, conversation) = super::super::tests::core();
        core.store
            .db()
            .execute(
                "UPDATE session_workflow SET phase='planning', summary='Fix typo in README' WHERE conversation_id=?1",
                [&conversation],
            )
            .unwrap();
        let agents = tasks::AgentSet::NONE.with(tasks::OptionalAgent::Testing);
        core.store.choose_agents(&conversation, agents).unwrap();
        let turn = core
            .store
            .start_turn(&conversation, PLANNER, "fixture", 0, None)
            .unwrap();
        let call = |tool: &str, args: Value| {
            core.agent_tool(&conversation, PLANNER, &turn.id, tool, &args)
        };
        let refused = call(
            "consult_planning",
            json!({"kind":"analysis","question":"What is affected?"}),
        );
        assert_eq!(
            refused.unwrap_err().to_string(),
            "kind: analysis is not chosen for this goal; chosen: testing"
        );
        call(
            "submit_plan",
            json!({
                "document": "# Fix typo\nSingle contained task.",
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
        )
        .unwrap();
    }
}
