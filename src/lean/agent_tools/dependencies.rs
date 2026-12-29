use super::*;

impl Core {
    /// Result access follows current task inputs, never arbitrary session history.
    pub(super) fn read_dependency_result(
        &self,
        conversation: &str,
        role: &str,
        turn: &str,
        args: &Value,
    ) -> Result<Value> {
        let reader = task_role(role).map(|(id, _)| id);
        let normalized = self.source_arguments(reader, args)?;
        let args = normalized.as_ref().unwrap_or(args);
        let source = args["source"].as_str();
        let (requested, view) = match source {
            None => (
                required_text(args, "dependency")?,
                args["view"].as_str().unwrap_or("report"),
            ),
            Some(source) => {
                let id = reader.ok_or_else(|| crate::invalid("source: requires a task turn"))?;
                match source {
                    "current_worker_report" => ("self".into(), "report"),
                    "previous_review" => {
                        return self.read_previous_review(conversation, role, turn, id, args);
                    }
                    _ => {
                        return Err(crate::invalid(
                            "source: expected current_worker_report or previous_review",
                        ));
                    }
                }
            }
        };
        require(
            matches!(view, "report" | "review"),
            "view: expected report or review",
        )?;
        let coordinating = can_read_plan(role);
        let scope = if let Some(id) = reader {
            let task = self.store.require_task(id)?;
            require(
                self.store.plan_conversation(&task.plan_id)? == conversation,
                "task belongs to another conversation",
            )?;
            let spec: TaskContract = serde_json::from_value(task.spec.clone())?;
            if source.is_none()
                && let Some(input) = spec
                    .result_inputs
                    .iter()
                    .find(|input| input.alias == requested)
            {
                require(
                    view == "report",
                    "view: an explicit result input exposes only its exact worker report",
                )?;
                let reference = self
                    .store
                    .historical_result(conversation, &input.result_ref)?;
                require(
                    args["result_ref"].is_null() || args["result_ref"] == input.result_ref,
                    "result_ref: must match the exact explicit input reference",
                )?;
                require(
                    args["round"].is_null()
                        || args["round"].as_u64() == Some(u64::from(reference.round)),
                    "round: does not match explicit input result_ref",
                )?;
                let output = self.store.referenced_worker_report(&reference)?;
                let report = dependency_report_text(&output)?;
                let binding =
                    crate::hash_json(&(conversation, role, turn, task.input_generation, input))?;
                let (report, cursor) = page_text(&report, &binding, args)?;
                let evidence = self.store.result_evidence(&input.result_ref)?;
                return Ok(
                    json!({"dependency":requested,"result_ref":input.result_ref,"result_type":reference.result_type,
                    "result_id":reference.producer_task,"round":reference.round,"input_generation":reference.input_generation,
                    "explicit_input":true,"historical":true,"task_approved":false,"grants_approval":false,
                    "evidence":evidence,"report":report,"complete":cursor.is_none(),"cursor":cursor}),
                );
            }
            self.task_dependency_scope(task, spec)?
        } else {
            require(coordinating, "tool unavailable for this role")?;
            let (tasks, generation) = self.store.plan_dependency_scope(conversation, role, turn)?;
            DependencyScope {
                tasks,
                generation,
                selected_for: None,
            }
        };
        let task = scope.resolve(&self.store, reader, &requested, source.is_some())?;
        let own_history = reader == Some(task.id.as_str());
        require(
            task.status == status::APPROVED || coordinating || own_history,
            "dependency is not approved",
        )?;
        let requested_round = Option::<u32>::deserialize(&args["round"])
            .map_err(|_| crate::invalid("round: expected a non-negative integer"))?;
        let history = self.store.dependency_reports(task)?;
        let result_ref = Option::<&str>::deserialize(&args["result_ref"])
            .map_err(|_| crate::invalid("result_ref: expected a report reference"))?;
        let selected = if let Some(reference) = result_ref {
            Some(
                history
                    .reports
                    .iter()
                    .find(|r| r.result_ref == reference)
                    .ok_or_else(|| {
                        self.report_reference_error(conversation, reference, &history)
                    })?,
            )
        } else {
            let current = history.reports.iter().find(|r| {
                r.current_inputs
                    && (r.result_type == "completed" || own_history || coordinating)
                    && requested_round.is_none_or(|round| r.round == round)
            });
            if requested_round.is_some() || source.is_some() {
                current
            } else {
                current.or_else(|| {
                    let retained = history.retained.as_ref()?;
                    history.reports.iter().find(|r| &r.result_ref == retained)
                })
            }
        };
        if let Some(selected) = selected {
            require(
                requested_round.is_none_or(|round| round == selected.round),
                "round: does not match result_ref",
            )?;
        }
        if view == "review" || selected.is_none() && requested_round.is_some() && own_history {
            let producer = selected.map_or(task.id.as_str(), |r| r.producer_task.as_str());
            let round = selected.map_or(requested_round.unwrap_or(task.round), |r| r.round);
            let record = self.store.task_round(producer, round)?;
            let report = if view == "review" {
                if !record["verdict"].is_object() {
                    return self.no_review(producer, Some(round));
                }
                crate::lean::prompt_context::markdown(&review_for_role(
                    record["verdict"].clone(),
                    role,
                ))
            } else {
                record["report"]
                    .as_str()
                    .ok_or_else(|| {
                        Error::Invalid("no retained worker report for this round".into())
                    })?
                    .to_owned()
            };
            let binding = crate::hash_json(&(
                conversation,
                role,
                turn,
                task.input_generation,
                producer,
                round,
                view,
                crate::hash(report.as_bytes()),
            ))?;
            let (report, cursor) = page_text(&report, &binding, args)?;
            return Ok(
                json!({"dependency":requested,"view":view,"round":round,"result_id":producer,
                "historical":true,"grants_approval":false,"report":report,"complete":cursor.is_none(),"cursor":cursor}),
            );
        }
        let mut available_rounds = history
            .reports
            .iter()
            .filter(|r| r.current_inputs && r.result_type == "completed")
            .map(|r| r.round)
            .collect::<Vec<_>>();
        available_rounds.dedup();
        let round = selected.map_or(history.producer.round, |r| r.round);
        let generation = selected.map_or(history.producer.input_generation, |r| r.input_generation);
        let historical = selected.is_some_and(|r| !r.current_inputs);
        let selected_producer = selected.map(|r| &r.producer_task);
        let result_type = selected.map_or("completed", |r| r.result_type.as_str());
        let selected_ref = selected.map(|r| &r.result_ref);
        let producer = &history.producer.id;
        let output = if let Some(reference) = selected {
            self.store.referenced_worker_report(reference)?
        } else {
            require(
                requested_round
                    .is_none_or(|r| r == history.producer.round && available_rounds.is_empty()),
                "round: no completed worker report for these dependency inputs",
            )?;
            match history.current {
                Some(output) => output,
                None => {
                    return Ok(
                        json!({"state":"no_current_result","result_id":producer,"report":"","complete":true,"available_rounds":available_rounds,"report_history":history.reports}),
                    );
                }
            }
        };
        if result_type == "completed"
            && available_rounds.is_empty()
            && generation == history.producer.input_generation
        {
            available_rounds.push(round);
        }
        let evidence = selected_ref
            .map(|id| self.store.result_evidence(id))
            .transpose()?
            .unwrap_or_default();
        let report = dependency_report_text(&output)?;
        let binding = crate::hash_json(&(
            conversation,
            role,
            turn,
            scope.generation,
            task.input_generation,
            &task.id,
            producer,
            round,
            generation,
            &selected_ref,
            crate::hash(report.as_bytes()),
        ))?;
        let (page, cursor) = page_text(&report, &binding, args)?;
        Ok(
            json!({"dependency":requested,"task_status":task.status,"task_approved":task.status == status::APPROVED,"result_type":result_type,"result_id":producer,"round":round,"available_rounds":available_rounds,"report_history":history.reports,"result_ref":selected_ref,"input_generation":generation,"historical":historical,"retained_for_review":history.retained.is_some(),"compatibility_reviewed":result_type == "completed" && history.retained.is_some() && task.status == status::APPROVED,"report_producer":selected_producer,"evidence":evidence,"report":page,"complete":cursor.is_none(),"cursor":cursor}),
        )
    }

    fn read_previous_review(
        &self,
        conversation: &str,
        role: &str,
        turn: &str,
        id: &str,
        args: &Value,
    ) -> Result<Value> {
        let task = self.store.require_task(id)?;
        let Some((round, verdict)) = self.store.previous_task_review(conversation, &task, turn)?
        else {
            return self.no_review(&task.id, None);
        };
        let verdict = review_for_role(serde_json::to_value(verdict)?, role);
        let report = crate::lean::prompt_context::markdown(&verdict);
        let binding = crate::hash_json(&(turn, "previous_review", round, &verdict))?;
        let (report, cursor) = page_text(&report, &binding, args)?;
        Ok(
            json!({"source":"previous_review","round":round,"report":report,
                            "complete":cursor.is_none(),"cursor":cursor}),
        )
    }

    /// `source` names one report of the reader's own task. Arguments that
    /// repeat it are dropped, and an explicit round selects that round of the
    /// same report; only a contradiction is refused.
    fn source_arguments(&self, reader: Option<&str>, args: &Value) -> Result<Option<Value>> {
        let Some(source) = args["source"].as_str() else {
            return Ok(None);
        };
        let own = match (args["dependency"].as_str(), reader) {
            (None, _) | (Some("self"), _) => {
                args["dependency"].is_null() || args["dependency"].is_string()
            }
            (Some(name), Some(id)) => {
                name == id
                    || self
                        .store
                        .task_by_id(id)?
                        .is_some_and(|task| task.spec["id"] == name)
            }
            (Some(_), None) => false,
        };
        let view = match source {
            "previous_review" => "review",
            _ => "report",
        };
        require(
            own && args["result_ref"].is_null()
                && (view == "review" || args["view"].is_null() || args["view"] == view),
            "source: it reads only your own task's report; for another task pass dependency and view without source, for an exact report pass dependency and result_ref without source",
        )?;
        let mut normalized = json!({"cursor":args["cursor"]});
        if args["round"].is_null() {
            normalized["source"] = json!(source);
        } else {
            normalized["dependency"] = json!("self");
            normalized["view"] = json!(view);
            normalized["round"] = args["round"].clone();
        }
        Ok(Some(normalized))
    }

    /// A round without a verdict is an answer, not a mistake of the caller.
    fn no_review(&self, producer: &str, round: Option<u32>) -> Result<Value> {
        let mut reviewed = Vec::new();
        for summary in self.store.task_rounds(producer)? {
            let candidate: u32 = serde_json::from_value(summary["round"].clone())?;
            if summary["history_unavailable"] != true
                && self.store.task_round(producer, candidate)?["verdict"].is_object()
            {
                reviewed.push(candidate);
            }
        }
        Ok(
            json!({"state":"no_review","result_id":producer,"round":round,"report":"","complete":true,"reviewed_rounds":reviewed}),
        )
    }

    fn task_dependency_scope(&self, task: Task, spec: TaskContract) -> Result<DependencyScope> {
        let inputs = self.store.dependency_inputs(&task.plan_id, &spec)?;
        let mut tasks = self.store.plan(&task.plan_id)?;
        let by_id: std::collections::HashMap<_, _> = tasks
            .iter()
            .rev()
            .filter_map(|task| Some((task.spec["id"].as_str()?, &task.spec)))
            .collect();
        let direct = spec
            .depends_on
            .iter()
            .chain(inputs.iter().map(|input| &input.id));
        let allowed: std::collections::HashSet<_> =
            tasks::reachable(direct.map(String::as_str), |id| {
                by_id
                    .get(id)
                    .and_then(|spec| spec["depends_on"].as_array())
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
            })
            .into_iter()
            .map(str::to_owned)
            .collect();
        // The selected_approach alias covers only this task's own local options.
        tasks.retain(|candidate| {
            candidate.spec["id"]
                .as_str()
                .is_some_and(|id| allowed.contains(id))
                || candidate.spec["options_for"] == spec.id
        });
        let generation = task.input_generation;
        tasks.push(task);
        Ok(DependencyScope {
            tasks,
            generation,
            selected_for: Some(spec.id),
        })
    }
}

struct DependencyScope {
    tasks: Vec<Task>,
    generation: i64,
    selected_for: Option<String>,
}

impl DependencyScope {
    fn resolve(
        &self,
        store: &Store,
        reader: Option<&str>,
        requested: &str,
        own_only: bool,
    ) -> Result<&Task> {
        let found = self.tasks.iter().rev().find(|task| {
            let own = reader == Some(task.id.as_str());
            if own_only || own {
                return own && requested == "self";
            }
            task.id == requested
                || task.spec["id"].as_str() == Some(requested)
                || (requested == "selected_approach"
                    && self
                        .selected_for
                        .as_deref()
                        .is_some_and(|id| task.spec["options_for"] == id))
                || store
                    .completed_task_result(task)
                    .is_ok_and(|(producer, _)| producer == requested)
        });
        found.ok_or_else(|| {
            let available = self.tasks.iter().take(20).map(|task| {
                format!("{} [task id {}]", task.spec["id"].as_str().unwrap_or("?"), task.id)
            }).collect::<Vec<_>>().join(", ");
            Error::Invalid(format!("dependency {requested:?} is not an input of this task or is unknown in its bound scope; pass one of these names as dependency (its task id is also accepted): {available}. A dependency is a name or task id, never a result_ref; leave result_ref out to read its current report"))
        })
    }
}

fn review_for_role(mut verdict: Value, role: &str) -> Value {
    if task_role(role).is_some_and(|(_, reviewer)| !reviewer)
        && let Some(object) = verdict.as_object_mut()
    {
        object.remove("coverage");
    }
    verdict
}

fn dependency_report_text(output: &Value) -> Result<String> {
    let selection = output
        .get("selection")
        .filter(|v| v.is_object())
        .map(|v| serde_json::from_value::<turn_result::Selection>(v.clone()))
        .transpose()?;
    let report = output["report"]
        .as_str()
        .ok_or_else(|| Error::Invalid("dependency has no report".into()))?;
    Ok(turn_result::report_with_deliverables(
        report,
        selection.as_ref(),
    ))
}

/// Cursor leases include the reader turn and the immutable result identity.
pub(super) fn page_text<'a>(
    text: &'a str,
    binding: &str,
    args: &Value,
) -> Result<(&'a str, Option<String>)> {
    let offset = match args.get("cursor").filter(|v| !v.is_null()) {
        None => 0,
        Some(value) => {
            let (key, offset) = value
                .as_str()
                .and_then(|s| s.split_once(':'))
                .ok_or_else(|| Error::Invalid("cursor: expected continuation cursor".into()))?;
            require(
                key == binding,
                "cursor: belongs to another turn, input generation or result",
            )?;
            offset
                .parse::<usize>()
                .map_err(|_| Error::Invalid("cursor: invalid offset".into()))?
        }
    };
    require(
        offset <= text.len() && text.is_char_boundary(offset),
        "cursor: invalid boundary",
    )?;
    let mut end = offset.saturating_add(16 * 1024).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Ok((
        &text[offset..end],
        (end < text.len()).then(|| format!("{binding}:{end}")),
    ))
}
