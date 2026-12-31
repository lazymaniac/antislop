use super::*;

fn options_test_task(id: &str, writes: bool) -> TaskContract {
    serde_json::from_value(serde_json::json!({
            "id": id, "title": "Change storage", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Preserve storage behavior",
            "change_kind": if writes { "code" } else { "none" }, "kind": "implementation",
              "reviewer": {"summary": "Check storage"},
        }))
        .unwrap()
}

#[test]
fn options_inherit_writer_context_and_precede_it() {
    let context = options_test_task("context", false);
    let mut writer = options_test_task("writer", true);
    writer.depends_on.push(context.id.clone());
    let full = with_options(vec![context, writer.clone()]);
    validate(&full).unwrap();
    let options = &full[1];
    assert_eq!(options.kind, WorkKind::Options);
    assert!(!options.change_kind.has_delivery());
    assert_eq!(options.section.as_deref(), Some("Options"));
    assert!(
        serde_json::to_value(options)
            .unwrap()
            .get("scope")
            .is_none()
    );
    assert_eq!(options.depends_on, writer.depends_on);
    assert_eq!(options.acceptance_criteria, writer.acceptance_criteria);
    assert_eq!(full[2].depends_on, ["context", "writer-options"]);
    assert!(
        options
            .goal
            .contains("Explain if only one variant is feasible")
    );
    assert!(options.goal.contains(&format!("owner task {}", writer.id)));
    let worker = worker_prompt("project", options);
    assert!(worker.contains("do not run builds, tests, or other validation commands"));
    assert!(worker.contains("End with select:"));
}

#[test]
fn options_cover_code_writers_but_exclude_quality_gates_deterministically() {
    let mut second = options_test_task("second", true);
    second.depends_on.push("first".into());
    let input = default_gates(vec![options_test_task("first", true), second]);
    let full = with_options(input.clone());
    assert_eq!(full, with_options(input));
    assert_eq!(full.len(), 7); // Two authored writers, three gates and two options tasks.
    validate(&full).unwrap(); // Also proves no cycles or forward references.
    assert_eq!(with_options(default_gates(full.clone())), full);
    for (index, writer) in full
        .iter()
        .enumerate()
        .filter(|(_, task)| task.change_kind.has_delivery() && !task.quality_gate)
    {
        let options = &full[index - 1];
        assert_eq!(options.kind, WorkKind::Options);
        assert!(writer.depends_on.contains(&options.id));
        assert_eq!(
            options.depends_on,
            writer.depends_on[..writer.depends_on.len() - 1]
        );
    }
    for gate in full.iter().filter(|task| task.quality_gate) {
        assert!(!gate.depends_on.iter().any(|dependency| {
            full.iter()
                .any(|task| task.id == *dependency && task.options_for.is_some())
        }));
        assert!(
            !full
                .iter()
                .any(|task| task.options_for.as_deref() == Some(&gate.id))
        );
    }
    let restored: Vec<TaskContract> =
        serde_json::from_str(&serde_json::to_string(&full).unwrap()).unwrap();
    assert_eq!(with_options(restored), full);
}

#[test]
fn options_with_multiple_producers_remain_acyclic_after_repeated_finalization() {
    let first = options_test_task("capture", true);
    let second = options_test_task("adapter", true);
    let mut writer = options_test_task("capture-adapter", true);
    writer.depends_on = vec![first.id.clone(), second.id.clone()];
    let plan = with_options(vec![first, second, writer]);
    validate(&plan).unwrap();

    let owner = plan
        .iter()
        .find(|task| task.id == "capture-adapter")
        .unwrap();
    let options = plan
        .iter()
        .find(|task| task.options_for.as_deref() == Some("capture-adapter"))
        .unwrap();
    assert_eq!(options.depends_on, ["capture", "adapter"]);
    assert_eq!(
        owner.depends_on,
        ["capture", "adapter", options.id.as_str()]
    );
    assert!(!options.depends_on.contains(&options.id));

    let finalized = with_options(plan.clone());
    assert_eq!(finalized, plan);
    validate(&finalized).unwrap();
}

#[test]
fn refreshing_a_legacy_gate_options_task_removes_it_and_its_edges() {
    let mut gate = options_test_task("static-analysis", true);
    let legacy = super::super::with_options(vec![gate.clone()]);
    let mut plan = legacy;
    plan.iter_mut()
        .find(|task| task.id == "static-analysis")
        .unwrap()
        .quality_gate = true;
    gate.quality_gate = true;
    plan.push(options_test_task("consumer", false));
    plan.iter_mut()
        .find(|task| task.id == "consumer")
        .unwrap()
        .depends_on
        .push("static-analysis-options".into());

    let refreshed = super::super::refresh_existing_options(plan);

    assert!(
        !refreshed
            .iter()
            .any(|task| task.id == "static-analysis-options")
    );
    assert!(
        !refreshed
            .iter()
            .any(|task| task.options_for.as_deref() == Some("static-analysis"))
    );
    let consumer = refreshed.iter().find(|task| task.id == "consumer").unwrap();
    assert!(consumer.depends_on.is_empty());
    assert_eq!(
        refreshed.iter().find(|task| task.id == "static-analysis"),
        Some(&gate)
    );
}

#[test]
fn options_reuse_existing_dependency_and_resolve_id_collisions() {
    let mut existing = options_test_task("existing", false);
    existing.kind = WorkKind::Options;
    let mut writer = options_test_task("writer", true);
    writer.depends_on.push(existing.id.clone());
    let input = vec![existing, writer];
    assert_eq!(with_options(input.clone()).len(), input.len() + 1);
    let input = vec![
        options_test_task("writer-options", false),
        options_test_task("writer-options-2", false),
        options_test_task("writer", true),
    ];
    let full = with_options(input);
    validate(&full).unwrap();
    assert_eq!(full[2].id, "writer-options-3");
    let read_only = vec![options_test_task("read", false)];
    assert_eq!(with_options(read_only.clone()), read_only);
}

#[test]
fn required_gates_resolve_id_collisions_and_remain_idempotent() {
    let input = vec![
        options_test_task("code-quality", false),
        options_test_task("code-quality-2", false),
        options_test_task("writer", true),
    ];
    let full = default_gates(input);
    validate(&full).unwrap();
    let code_quality = full
        .iter()
        .find(|task| task.kind == WorkKind::CodeQuality)
        .unwrap();
    assert_eq!(code_quality.id, "code-quality-3");
    for task in full
        .iter()
        .filter(|task| matches!(task.kind, WorkKind::Testing | WorkKind::SecurityPerformance))
    {
        assert!(task.depends_on.contains(&code_quality.id));
    }
    assert_eq!(default_gates(full.clone()), full);
}

#[test]
fn options_choice_is_binding_in_prompts_without_silent_reopening() {
    let tasks = with_options(vec![options_test_task("writer", true)]);
    // This unit test checks instructions only. Runtime delivery to both roles
    // is exercised by tests/lean_options.rs through Core and mod.rs upstream.
    let worker = worker_prompt("project", &tasks[1]);
    assert!(worker.contains("selected_approach"));
    assert!(!worker.contains("read_planning_result"));
    assert!(worker.contains("ask the orchestrator with ask"));
    assert!(worker.contains("Never silently switch variants"));
    let reviewer = reviewer_prompt(
        "project",
        &tasks[1],
        "report",
        None,
        &crate::lean::risks::default_for_task(&tasks[1]),
    );
    assert!(reviewer.contains("independently compare actual files and recorded checks"));
    assert!(reviewer.contains("the worker's declaration is not proof"));
    let plan = with_options(default_gates(vec![options_test_task("writer", true)]));
    for gate in plan
        .iter()
        .filter(|task| task.quality_gate && task.changes_code())
    {
        let fresh = reviewer_prompt(
            "project",
            gate,
            "report",
            None,
            &crate::lean::risks::default_for_task(gate),
        );
        let resumed = reviewer_followup(
            gate,
            "updated report",
            None,
            &crate::lean::risks::default_for_task(gate),
        );
        assert!(!fresh.contains("selected_approach"), "{fresh}");
        assert!(!resumed.contains("selected_approach"), "{resumed}");
        assert!(fresh.contains("Quality-gate review"), "{fresh}");
        assert!(fresh.contains("recorded evidence"), "{fresh}");
    }
}

#[test]
fn a_code_worker_is_told_to_implement_a_selection_only_when_options_exist() {
    let writer = options_test_task("writer", true);
    let without = without_options(with_options(vec![writer.clone()]), &BTreeSet::new());
    let prompt = worker_prompt("project", &without[0]);
    assert!(!prompt.contains("selected_approach"), "{prompt}");
    assert!(!prompt.contains("Never silently switch variants"));
    let fresh = reviewer_prompt(
        "project",
        &without[0],
        "report",
        None,
        &crate::lean::risks::default_for_task(&without[0]),
    );
    let resumed = reviewer_followup(
        &without[0],
        "report",
        None,
        &crate::lean::risks::default_for_task(&without[0]),
    );
    assert!(!fresh.contains("selected_approach"), "{fresh}");
    assert!(!resumed.contains("selected_approach"), "{resumed}");
    assert!(fresh.contains("writer chooses and justifies"), "{fresh}");
    assert!(
        !resumed.contains("writer chooses and justifies"),
        "{resumed}"
    );
    let with = with_options(vec![writer]);
    assert!(worker_prompt("project", &with[1]).contains("selected_approach"));
    assert!(!worker_prompt("project", &with[0]).contains("read_planning_result"));
}

#[test]
fn catalog_risks_are_failures_to_rule_out_and_light_code_quality_uses_static_subset() {
    let mut scout: TaskContract = serde_json::from_value(serde_json::json!({
        "id": "map", "title": "Map", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Map the storage code.",
        "change_kind": "none", "kind": "analysis", "reviewer": {"summary": "f"}}))
    .unwrap();
    let fresh = reviewer_prompt(
        "project",
        &scout,
        "report",
        None,
        &crate::lean::risks::default_for_task(&scout),
    );
    let resumed = reviewer_followup(
        &scout,
        "report",
        None,
        &crate::lean::risks::default_for_task(&scout),
    );
    assert!(fresh.contains("not extra deliverables"), "{fresh}");
    assert!(resumed.contains("Re-verify earlier findings"), "{resumed}");
    let worker = worker_prompt("project", &scout);
    assert!(!worker.contains("not extra deliverables"));
    for (id, risk) in crate::lean::risks::default_for_task(&scout) {
        assert!(!worker.contains(&format!("- {id}:")), "{worker}");
        assert!(fresh.contains(&risk), "{fresh}");
    }
    scout.kind = WorkKind::Implementation;
    let reviewer = reviewer_prompt(
        "project",
        &scout,
        "report",
        None,
        &crate::lean::risks::default_for_task(&scout),
    );
    assert!(reviewer.contains("not extra deliverables"));

    let writer: TaskContract = serde_json::from_value(serde_json::json!({
        "id": "t1", "title": "Fix bug",
        "acceptance_criteria":[{"id":"C1","text":"The bug is fixed"}],
        "goal": "Fix the bug.", "change_kind": "code", "kind": "implementation"
    }))
    .unwrap();
    let small = with_gates(
        vec![writer.clone()],
        &AgentSet::NONE.with(OptionalAgent::StaticChecks),
        &Default::default(),
    );
    let small_gate = small
        .iter()
        .find(|t| t.kind == WorkKind::CodeQuality)
        .unwrap();
    let small_ids: Vec<_> = crate::lean::risks::default_for_task(small_gate)
        .into_iter()
        .map(|(id, _)| id)
        .filter(|id| id.starts_with('R'))
        .collect();
    assert_eq!(small_ids, ["R181", "R183", "R184", "R186"]);
    let small_reviewer = reviewer_prompt(
        "project",
        small_gate,
        "report",
        None,
        &crate::lean::risks::default_for_task(small_gate),
    );
    assert!(small_reviewer.contains("R181"), "{small_reviewer}");
    assert!(!small_reviewer.contains("R173"), "{small_reviewer}");

    let feature = default_gates(vec![writer]);
    let full_gate = feature
        .iter()
        .find(|t| t.kind == WorkKind::CodeQuality)
        .unwrap();
    let full_ids: Vec<_> = crate::lean::risks::default_for_task(full_gate)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert!(full_ids.len() > small_ids.len());
    assert!(full_ids.iter().any(|id| id == "R173"));
    assert!(full_ids.iter().any(|id| id == "R181"));
}

#[test]
fn automatically_added_quality_gates_have_distinct_concise_summaries() {
    let task: TaskContract = serde_json::from_value(serde_json::json!({
        "id": "t1", "title": "Change storage", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Implement and document the change.",
        "change_kind": "code", "kind": "implementation",  "reviewer": {"summary": "Check the storage change."}}))
    .unwrap();
    let full = with_options(default_gates(vec![task]));
    assert_eq!(full.len(), 5);
    let options = full
        .iter()
        .filter(|task| task.options_for.is_some())
        .collect::<Vec<_>>();
    let writers = full
        .iter()
        .filter(|task| task.changes_code() && !task.quality_gate)
        .collect::<Vec<_>>();
    assert_eq!(options.len(), writers.len());
    for gate in full.iter().filter(|task| task.quality_gate) {
        assert!(
            options
                .iter()
                .all(|option| option.options_for.as_deref() != Some(gate.id.as_str()))
        );
        assert!(
            gate.depends_on
                .iter()
                .all(|dependency| options.iter().all(|option| option.id != *dependency))
        );
    }
    let light = AgentSet::NONE.with(OptionalAgent::StaticChecks);
    let static_checks = with_gates(vec![full[1].clone()], &light, &Default::default());
    for task in full
        .iter()
        .chain(static_checks.iter())
        .filter(|task| task.id != "t1")
    {
        let summary = task.summary.as_deref().unwrap();
        let reviewer_summary = task.reviewer.summary.as_deref().unwrap();
        assert!(!summary.is_empty() && summary.len() <= 80);
        assert!(!reviewer_summary.is_empty() && reviewer_summary.len() <= 80);
        assert_ne!(summary, reviewer_summary);
        assert_ne!(summary, task.goal);
    }
}

#[test]
fn parallel_peers_follow_dependencies() {
    let tasks = submitted(serde_json::json!({"tasks":[
        {"id":"t1","title":"Context","section":"1. Context","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"g","change_kind": "none", "kind":"analysis"},
        {"id":"t2","title":"Mod A","section":"2. Module A","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"g","depends_on":["t1"],"change_kind": "code", "kind":"implementation"},
        {"id":"t3","title":"Mod B","section":"3. Module B","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"g","depends_on":["t1"],"change_kind": "code", "kind":"implementation"},
        {"id":"t4","title":"Mod A2","section":"2. Module A","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"g","depends_on":["t1"],"change_kind": "code", "kind":"code_quality"}
    ]}))
    .unwrap();
    let peers = parallel_peers(&tasks);
    assert!(peers["t1"].is_empty());
    assert_eq!(peers["t2"], vec!["t3", "t4"]);
    assert_eq!(peers["t3"], vec!["t2", "t4"]);
    assert_eq!(peers["t4"], vec!["t2", "t3"]);
    let doc = render_plan_document("# Plan Overview", &tasks);
    assert!(doc.contains("[t2]"));
    assert!(doc.contains("Parallel with"));
}

#[test]
fn parallel_peers_follow_long_dependency_chains() {
    let task = |at: usize, deps: Vec<String>| {
        TaskContract {

        acceptance_criteria: Vec::new(),
        id: format!("t{at}"),
        depends_on: deps,
        ..serde_json::from_value(serde_json::json!({
            "id": "x", "title": "T", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "g",
            "change_kind": "none", "kind": "analysis", "reviewer": {"summary": "f"}}))
        .unwrap()
    }
    };
    // A chain of 400 plus one independent task: only the loner has peers,
    // and every chained task is ordered against every other.
    let mut tasks: Vec<TaskContract> = (0..400)
        .map(|at| {
            let deps = if at == 0 {
                vec![]
            } else {
                vec![format!("t{}", at - 1)]
            };
            task(at, deps)
        })
        .collect();
    tasks.push(task(400, vec![]));
    let peers = parallel_peers(&tasks);
    assert_eq!(peers["t400"].len(), 400);
    assert_eq!(peers["t399"], ["t400"]);
    assert_eq!(peers["t0"], ["t400"]);
}

#[test]
fn options_keep_writer_instructions_in_reference_data_only() {
    let mut writer = options_test_task("writer", true);
    writer.goal = "Edit src/store.rs.\nRun cargo test and cargo clippy. Return \"done\".".into();
    let tasks = with_options(vec![writer.clone()]);
    let options = &tasks[0];
    assert!(!options.goal.contains(&writer.goal));
    assert!(!options.goal.contains("Edit src/store.rs"));
    assert!(
        options
            .goal
            .contains("genuinely distinct feasible variants")
    );
    assert!(options.goal.contains(&format!("owner task {}", writer.id)));
    assert_eq!(tasks[1].goal, writer.goal);
    for prompt in [
        worker_prompt(".", options),
        reviewer_prompt(
            ".",
            options,
            "selection",
            None,
            &crate::lean::risks::default_for_task(options),
        ),
    ] {
        assert!(!prompt.contains("\nRun cargo test"));
    }
    let worker = worker_prompt(".", options);
    assert!(worker.contains("read_turn_input"));
    assert!(worker.contains("describe the writer"));
    assert!(worker.contains("do not run builds, tests, or other validation commands"));
}

#[test]
fn worker_completion_distinguishes_success_interruptions_and_external_prerequisites() {
    let tasks = with_options(vec![options_test_task("writer", true)]);
    let worker = worker_prompt("project", &tasks[1]);
    assert!(worker.contains("Complete the goal and verify each acceptance criterion"));
    assert!(worker.contains("preserve progress"));
    assert!(worker.contains("report_blocker"));
    assert!(worker.contains("resume condition"));
    // Round 1 has no earlier report, so it never points at dependency=self.
    assert!(!worker.contains("dependency=\"self\""));
    let continued = worker_turn_prompt("project", &tasks[1], Some("earlier round"), "");
    assert!(continued.contains("read_dependency_result(dependency=\"self\")"));
    assert!(continued.contains("complete.evidence"));
    assert!(!worker.contains("costs a round") && !worker.contains("no short limit"));
}

#[test]
fn artifact_analysis_never_grows_code_gates_on_refinalization() {
    for (change, writes, outputs) in [
        ("none", false, serde_json::json!([])),
        ("artifact", true, serde_json::json!(["report.md"])),
    ] {
        let task: PlannedTask = serde_json::from_value(serde_json::json!({"id":"analyze","title":"Analyze","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Report problems without repairing the project","kind":"analysis","change_kind":change,"outputs":outputs})).unwrap();
        let mut plan = planned_graph(vec![task]).unwrap();
        for _ in 0..3 {
            plan = with_options(default_gates(plan));
            assert_eq!(plan.len(), 1);
            assert_eq!(plan[0].id, "analyze");
        }
        if writes {
            assert!(plan[0].validate_change_paths(&["report.md".into()]).is_ok());
            assert!(
                plan[0]
                    .validate_change_paths(&["src/main.rs".into()])
                    .is_err()
            );
        }
    }
    let code = options_test_task("code", true);
    assert_eq!(code.change_kind(), ChangeKind::Code);
    assert!(default_gates(vec![code]).len() > 1);
    assert_eq!(
        options_test_task("read", false).change_kind(),
        ChangeKind::None
    );
}

#[test]
fn revision_refreshes_generated_objective_and_inserts_a_new_prerequisite_before_options() {
    let writer:TaskContract=serde_json::from_value(serde_json::json!({"id":"writer","title":"Writer","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Old absolute output","change_kind": "code", "kind":"implementation"})).unwrap();
    let first = super::super::with_options(vec![writer.clone()]);
    let mut updated = writer;
    updated.goal = "New relative output only".into();
    updated.depends_on = vec!["diagnosis".into(), "writer-options".into()];
    let diagnosis:TaskContract=serde_json::from_value(serde_json::json!({"id":"diagnosis","title":"Diagnosis","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Inspect prerequisite","change_kind": "none", "kind":"analysis"})).unwrap();
    let merged = super::super::refresh_existing_options(vec![first[0].clone(), updated, diagnosis]);
    let ordered = super::super::order_graph(merged).unwrap();
    let options = ordered
        .iter()
        .find(|s| s.options_for.as_deref() == Some("writer"))
        .unwrap();
    assert!(!options.goal.contains("New relative output only"));
    assert!(!options.goal.contains("Old absolute output"));
    assert!(options.goal.contains("owner task writer"));
    assert_eq!(ordered[2].goal, "New relative output only");
    assert_eq!(options.depends_on, ["diagnosis"]);
    assert_eq!(
        ordered.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        ["diagnosis", "writer-options", "writer"]
    );
}

#[test]
fn refreshing_options_keeps_each_owner_contract_and_dependency_pairing() {
    let mut first = options_test_task("writer-a", true);
    first.depends_on = vec!["prerequisite-a".into()];
    let mut second = options_test_task("writer-b", true);
    second.depends_on = vec!["prerequisite-b".into()];
    let prerequisite_a: TaskContract = serde_json::from_value(serde_json::json!({
        "id":"prerequisite-a",
        "title":"Prerequisite A",
        "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Inspect prerequisite A",
        "change_kind":"none",
        "kind":"analysis"
    }))
    .unwrap();
    let prerequisite_b: TaskContract = serde_json::from_value(serde_json::json!({
        "id":"prerequisite-b",
        "title":"Prerequisite B",
        "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Inspect prerequisite B",
        "change_kind":"none",
        "kind":"analysis"
    }))
    .unwrap();
    let mut revised =
        super::super::with_options(vec![first, second, prerequisite_a, prerequisite_b]);
    for task in &mut revised {
        match task.id.as_str() {
            "writer-a" => task.goal = "Updated objective for A".into(),
            "writer-b" => task.goal = "Updated objective for B".into(),
            _ => {}
        }
    }
    let revised = super::super::refresh_existing_options(revised);

    for (owner, goal, prerequisite) in [
        ("writer-a", "Updated objective for A", "prerequisite-a"),
        ("writer-b", "Updated objective for B", "prerequisite-b"),
    ] {
        let option = revised
            .iter()
            .find(|task| task.options_for.as_deref() == Some(owner))
            .unwrap();
        let writer = revised.iter().find(|task| task.id == owner).unwrap();
        assert!(!option.goal.contains(goal));
        assert_eq!(writer.goal, goal);
        assert!(option.goal.contains(&format!("owner task {owner}")));
        assert_eq!(option.depends_on, [prerequisite]);
        assert_eq!(writer.depends_on, [prerequisite, option.id.as_str()]);
    }
}

#[test]
fn refinalization_preserves_a_read_only_consumers_explicit_options_dependency() {
    for include_gates in [false, true] {
        let finish = |plan| {
            with_options(if include_gates {
                default_gates(plan)
            } else {
                plan
            })
        };
        let mut plan = finish(vec![options_test_task("writer", true)]);
        let options_id = plan
            .iter()
            .find(|task| task.options_for.as_deref() == Some("writer"))
            .unwrap()
            .id
            .clone();
        let mut consumer = options_test_task("construction", false);
        consumer.kind = WorkKind::Analysis;
        consumer.depends_on = vec![options_id.clone()];
        plan.push(consumer);
        for _ in 0..3 {
            plan = finish(plan);
            let construction = plan.iter().find(|task| task.id == "construction").unwrap();
            assert_eq!(
                construction.depends_on.as_slice(),
                std::slice::from_ref(&options_id),
                "finalization dropped an authored input edge"
            );
            assert_eq!(
                plan.iter()
                    .filter(|task| task.options_for.as_deref() == Some("writer"))
                    .count(),
                1
            );
            validate(&plan).unwrap();
        }
    }
}

#[test]
fn authored_options_follow_explicit_open_decisions() {
    let authored: Vec<PlannedTask> = serde_json::from_value(serde_json::json!([
        {"id":"simple","title":"Simple fix","goal":"Correct the wording","kind":"implementation",
         "change_kind":"code","acceptance_criteria":[{"id":"C1","text":"Correct wording"}]},
        {"id":"choose","title":"Select an implementation","goal":"Support retries","kind":"implementation",
         "change_kind":"code","depends_on":["simple"],"acceptance_criteria":[{"id":"C1","text":"Retry succeeds"}],
         "open_decisions":["Choose the owner of retry state"],"planning_inputs":["planning:architecture"]}
    ])).unwrap();
    let mut graph = with_options(planned_graph(authored).unwrap());
    assert_eq!(
        graph
            .iter()
            .map(|task| task.id.as_str())
            .collect::<Vec<_>>(),
        ["simple", "choose-options", "choose"]
    );
    assert_eq!(graph[1].open_decisions, graph[2].open_decisions);
    assert_eq!(graph[1].planning_inputs, graph[2].planning_inputs);
    assert_eq!(graph[2].depends_on, ["simple", "choose-options"]);
    graph[2].open_decisions = Some(Vec::new());
    let graph = refresh_existing_options(graph);
    assert_eq!(graph.len(), 2);
    assert_eq!(graph[1].depends_on, ["simple"]);
}
