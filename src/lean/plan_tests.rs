use super::*;
use crate::lean::core::plan::helpers::*;
use crate::lean::tasks::{AgentSet, OptionalAgent};

/// A read-only task for tests that exercise the lifecycle of a plan.
pub(super) fn analysis_spec(id: &str, title: &str, goal: &str) -> serde_json::Value {
    json!({
        "id": id, "title": title, "goal": goal,
        "kind": "analysis", "change_kind": "none",
        "acceptance_criteria": [{"id":"C1","text":"The task goal is verified"}],
    })
}

fn test_tempdir() -> crate::test_resources::TestDir {
    crate::test_resources::tempdir()
}

#[test]
fn task_role_recognizes_only_explicit_worker_and_reviewer_addresses() {
    assert_eq!(task_role("worker:task-1"), Some(("task-1", false)));
    assert_eq!(task_role("reviewer:task-1"), Some(("task-1", true)));
    for key in ["task-1", "orchestrator", "review:task-1"] {
        assert_eq!(task_role(key), None, "unexpected task role for {key:?}");
    }
}

/// The plan as the runtime runs it, with none of its work done yet.
fn finalized(specs: Vec<TaskContract>, agents: &AgentSet) -> Vec<TaskContract> {
    finalize_plan(specs, agents, &Default::default(), &Default::default())
}

fn code_writer() -> TaskContract {
    serde_json::from_value(json!({
        "id":"writer", "title":"Write", "goal":"Deliver behavior",
        "kind":"implementation", "change_kind":"code",
        "acceptance_criteria":[{"id":"C1","text":"Behavior works"}],
    }))
    .unwrap()
}

/// The usual agents, all but one of them, only one, and nobody.
fn selections() -> Vec<AgentSet> {
    let usual = AgentSet::default();
    let missing = OptionalAgent::SHIPPED.map(|agent| usual.clone().without(&agent));
    let single = OptionalAgent::SHIPPED.map(|agent| AgentSet::NONE.with(agent));
    missing
        .into_iter()
        .chain(single)
        .chain([usual, AgentSet::NONE])
        .collect()
}

#[test]
fn a_plan_gets_exactly_the_options_and_gates_that_were_chosen() {
    for agents in selections() {
        let plan = finalized(vec![code_writer()], &agents);
        tasks::validate(&plan).unwrap();
        assert_eq!(plan, finalized(plan.clone(), &agents), "{agents}");
        let gates: Vec<_> = plan.iter().filter(|task| task.quality_gate).collect();
        let kinds: Vec<_> = gates.iter().map(|gate| gate.kind).collect();
        let chosen = tasks::GATES
            .iter()
            .filter(|gate| agents.includes(gate.kind));
        assert_eq!(kinds, chosen.map(|gate| gate.kind).collect::<Vec<_>>());
        assert!(
            gates
                .iter()
                .all(|gate| gate.depends_on.contains(&"writer".to_owned()))
        );
        // Options belong to the writer alone, and only the writer waits for them.
        let options: Vec<_> = plan
            .iter()
            .filter(|task| task.kind == WorkKind::Options)
            .collect();
        assert_eq!(
            options.len(),
            usize::from(agents.has(&OptionalAgent::Options))
        );
        for option in options {
            assert_eq!(option.options_for.as_deref(), Some("writer"));
            let waits = |task: &&TaskContract| task.depends_on.contains(&option.id);
            let waiting: Vec<_> = plan.iter().filter(waits).map(|task| &task.id).collect();
            assert_eq!(waiting, ["writer"]);
        }
    }
}

#[test]
fn another_choice_replaces_the_gates_and_options_of_a_plan() {
    for before in selections() {
        let plan = finalized(vec![code_writer()], &before);
        for after in selections() {
            let fresh = finalized(vec![code_writer()], &after);
            assert_eq!(
                finalized(plan.clone(), &after),
                fresh,
                "{before} to {after}"
            );
        }
    }
}

#[test]
fn a_plan_that_changes_no_code_gets_neither_gates_nor_options() {
    let mut report = code_writer();
    report.kind = WorkKind::Writing;
    report.change_kind = tasks::ChangeKind::None;
    assert_eq!(
        finalized(vec![report.clone()], &AgentSet::default()),
        [report]
    );
}

#[test]
fn static_checks_leave_the_structure_of_the_code_alone() {
    let goal = |agent| {
        let plan = finalized(vec![code_writer()], &AgentSet::NONE.with(agent));
        plan.into_iter()
            .find(|task| task.quality_gate)
            .unwrap()
            .goal
    };
    let light = goal(OptionalAgent::StaticChecks);
    assert!(light.contains("without structural refactoring"), "{light}");
    let full = goal(OptionalAgent::CodeQuality);
    assert!(full.contains("simplifying touched modules"), "{full}");
}

#[test]
fn writer_base_through_options_includes_both_dependency_chains_and_local_user_changes() {
    let project = test_tempdir();
    let root = project.path();
    crate::test_resources::git_output(root, &["init", "--quiet", "-b", "main"]);
    std::fs::write(root.join("user.txt"), "committed\n").unwrap();
    let head = git::commit_all(root, git::CommitPurpose::TestFixture).unwrap();
    let core = Core::open_example(&root.join(".antislop"));
    let conversation = core.start(root).unwrap();
    let specs: Vec<_> = [
        ("t1", vec![]),
        ("t2", vec!["t1"]),
        ("t3", vec![]),
        ("t4", vec!["t3"]),
        ("t5", vec!["t2", "t4"]),
    ]
    .into_iter()
    .map(|(id, deps)| {
        json!({
            "id": id, "title": id, "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "test", "change_kind": "code", "kind": "implementation",
             "depends_on": deps, "reviewer": {"summary": "inspect diff"}})
    })
    .collect();
    let specs = finalized(
        specs
            .into_iter()
            .map(|spec| serde_json::from_value(spec).unwrap())
            .collect(),
        &AgentSet::default(),
    );
    let values: Vec<_> = specs
        .iter()
        .map(|spec| serde_json::to_value(spec).unwrap())
        .collect();
    let stored = core.store.add_plan(&conversation.id, &values).unwrap();
    for mut options in stored
        .iter()
        .filter(|task| task.spec["kind"] == "options")
        .cloned()
    {
        assert_eq!(options.spec["change_kind"], "none");
        assert!(options.base.is_none() && options.result.is_none());
        options.status = status::APPROVED.into();
        core.store.update_task(&options).unwrap();
    }
    let mut tasks: Vec<_> = stored
        .into_iter()
        .filter(|task| {
            task.spec["change_kind"]
                .as_str()
                .is_some_and(|kind| kind != "none")
        })
        .collect();
    for index in 0..4 {
        let base = if index % 2 == 0 {
            head.clone()
        } else {
            tasks[index - 1].result.clone().unwrap()
        };
        let path = root
            .join(".antislop/worktrees")
            .join(format!("input-{index}"));
        let branch = format!("test/input-{index}");
        git::add_worktree(root, &path, &branch, &base).unwrap();
        let name = if index < 2 { "config.txt" } else { "ui.txt" };
        std::fs::write(path.join(name), format!("revision {index}\n")).unwrap();
        tasks[index].base = Some(base);
        tasks[index].result =
            Some(git::commit_all(&path, git::CommitPurpose::TestFixture).unwrap());
        tasks[index].status = status::APPROVED.into();
        tasks[index].round = 1;
        core.store.update_task(&tasks[index]).unwrap();
        git::remove_worktree(root, &path, &branch).unwrap();
    }
    std::fs::write(root.join("user.txt"), "local edit\n").unwrap();
    std::fs::write(root.join("draft.txt"), "untracked\n").unwrap();
    let spec: TaskContract = serde_json::from_value(tasks[4].spec.clone()).unwrap();
    let dependencies = core.dependency_tasks(&tasks[4].plan_id, &spec).unwrap();
    assert!(
        dependencies
            .iter()
            .any(|task| task.spec["kind"] == "options")
    );
    for writer in &tasks[..4] {
        assert!(dependencies.iter().any(|task| task.id == writer.id));
    }
    let base = core.writer_base(&tasks[4].plan_id, &spec, root).unwrap();
    let output = std::process::Command::new("git")
        .args(["show", &format!("{base}:config.txt")])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"revision 1\n");
    for (file, expected) in [("ui.txt", "revision 3\n"), ("user.txt", "committed\n")] {
        let output = std::process::Command::new("git")
            .args(["show", &format!("{base}:{file}")])
            .current_dir(root)
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, expected.as_bytes());
    }
    let output = std::process::Command::new("git")
        .args(["cat-file", "-e", &format!("{base}:draft.txt")])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        !output.status.success(),
        "uncommitted user files stay out of the session base"
    );
    assert_eq!(git::head(root).unwrap(), head);
    assert_eq!(
        std::fs::read_to_string(root.join("user.txt")).unwrap(),
        "local edit\n"
    );
    assert!(!root.join("config.txt").exists());
    let scratch = writer_base_scratch(
        &core.store,
        &root.join(".antislop"),
        root,
        &tasks[4].plan_id,
        "t5",
    )
    .unwrap();
    assert!(!scratch.exists());
    assert!(!scratch.with_extension("patch").exists());

    // The baseline is fixed for the plan: an edit the user makes afterwards
    // does not change it, and clashes with the results only on integration,
    // which protects it. Every task of the plan starts from one commit.
    std::fs::write(root.join("config.txt"), "user conflict\n").unwrap();
    let again = core.writer_base(&tasks[4].plan_id, &spec, root).unwrap();
    assert_eq!(
        git::tree_identity(root, &again).unwrap(),
        git::tree_identity(root, &base).unwrap()
    );
    assert!(!scratch.exists());
    assert_eq!(git::head(root).unwrap(), head);
}

#[test]
fn a_landed_result_releases_the_plan_base_for_later_tasks() {
    let project = test_tempdir();
    let root = project.path();
    crate::test_resources::git_output(root, &["init", "--quiet", "-b", "main"]);
    std::fs::write(root.join(".gitignore"), ".antislop/\n").unwrap();
    std::fs::write(root.join("a.txt"), "v0\n").unwrap();
    let head = git::commit_all(root, git::CommitPurpose::TestFixture).unwrap();
    let core = Core::open_example(&root.join(".antislop"));
    let conversation = core.start(root).unwrap();
    let specs: Vec<_> = [("t1", vec![]), ("t2", vec!["t1"])]
        .into_iter()
        .map(|(id, deps)| {
            json!({
                "id": id, "title": id, "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "test", "change_kind": "code", "kind": "implementation",
                 "depends_on": deps, "reviewer": {"summary": "inspect diff"}})
        })
        .collect();
    let mut tasks = core.store.add_plan(&conversation.id, &specs).unwrap();
    let first: TaskContract = serde_json::from_value(tasks[0].spec.clone()).unwrap();
    let base = core.writer_base(&tasks[0].plan_id, &first, root).unwrap();
    assert_eq!(base, head);

    // t1 changes a.txt and lands on the session branch.
    let path = root.join(".antislop/worktrees/t1");
    git::add_worktree(root, &path, "test/t1", &base).unwrap();
    std::fs::write(path.join("a.txt"), "v1\n").unwrap();
    let result = git::commit_all(&path, git::CommitPurpose::TestFixture).unwrap();
    git::remove_worktree(root, &path, "test/t1").unwrap();
    let session = core.session_worktree(&conversation.id, root).unwrap();
    assert!(matches!(
        git::integrate(&session, &base, &result, true).unwrap(),
        git::Integration::Committed(_)
    ));
    tasks[0].base = Some(base);
    tasks[0].result = Some(result.clone());
    tasks[0].status = status::APPROVED.into();
    core.store.update_task(&tasks[0]).unwrap();
    std::fs::write(root.join("a.txt"), "v2\n").unwrap();
    let moved = git::head(&session).unwrap();
    core.record_plan_landing(&tasks[0].plan_id, &tasks[0].id, &result)
        .unwrap();

    let second: TaskContract = serde_json::from_value(tasks[1].spec.clone()).unwrap();
    let base = core.writer_base(&tasks[1].plan_id, &second, root).unwrap();
    assert_eq!(
        base, moved,
        "starts from the session branch holding the landed result"
    );
    // A later edit on the user's checked-out branch does not move the session line.
    std::fs::write(root.join("a.txt"), "user edit\n").unwrap();
    assert_eq!(
        core.writer_base(&tasks[1].plan_id, &second, root).unwrap(),
        moved
    );
}

#[test]
fn the_owner_goal_reaches_its_generated_options_task() {
    let mut writer: TaskContract = serde_json::from_value(json!({
        "id": "writer", "title": "Implement change",
        "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Keep the public API source compatible",
        "change_kind": "code", "kind": "implementation", }))
    .unwrap();
    let options_goal = |writer: &TaskContract| {
        finalized(vec![writer.clone()], &AgentSet::default())
            .into_iter()
            .find(|spec| spec.options_for.is_some())
            .unwrap()
            .goal
    };
    assert!(!options_goal(&writer).contains("source compatible"));
    assert!(options_goal(&writer).contains("owner task"));
    writer.goal = "Do a different thing entirely".into();
    let revised = finalized(vec![writer.clone()], &AgentSet::default());
    let owner = revised.iter().find(|task| task.id == writer.id).unwrap();
    assert_eq!(owner.goal, writer.goal);
    assert!(!options_goal(&writer).contains("different thing"));
}

/// Authored checks are ordinary work; the chosen gates examine the result.
#[test]
fn gates_follow_the_checks_that_the_planner_wrote() {
    let mut check = code_writer();
    check.id = "tests".into();
    check.kind = WorkKind::Testing;
    check.depends_on = vec!["writer".into()];
    let agents = AgentSet::NONE.with(OptionalAgent::Testing);
    let plan = finalized(vec![code_writer(), check], &agents);
    let ids: Vec<_> = plan.iter().map(|task| task.id.as_str()).collect();
    assert_eq!(ids, ["writer", "tests", "review-testing"]);
    assert_eq!(plan[2].depends_on, ["writer", "tests"]);
}

fn after_gates(id: &str, change_kind: &str, gates: &[&str]) -> TaskContract {
    let mut task = code_writer();
    task.id = id.into();
    task.kind = WorkKind::Analysis;
    task.change_kind = serde_json::from_value(json!(change_kind)).unwrap();
    task.depends_on = gates.iter().map(|gate| (*gate).to_owned()).collect();
    task
}

#[test]
fn a_task_that_waits_for_an_absent_gate_waits_for_the_remaining_ones() {
    use OptionalAgent::{CodeQuality, SecurityPerformance, Testing};
    let report = after_gates("report", "none", &["security-performance-audit"]);
    let authored = vec![code_writer(), report];
    let waits = |plan: &[TaskContract]| {
        let report = plan.iter().find(|task| task.id == "report");
        report.unwrap().depends_on.clone()
    };
    let checked = AgentSet::NONE.with(CodeQuality).with(Testing);
    for (agents, expected) in [
        (checked.clone(), vec!["code-quality", "review-testing"]),
        (
            checked.with(SecurityPerformance),
            vec!["security-performance-audit"],
        ),
        (AgentSet::NONE, vec!["writer"]),
    ] {
        let plan = finalized(authored.clone(), &agents);
        tasks::validate(&plan).unwrap();
        assert_eq!(waits(&plan), expected, "{agents}");
        assert_eq!(finalized(plan.clone(), &agents), plan);
    }
    // The gate was there when the plan was made and has been dropped since.
    let plan = finalized(authored, &AgentSet::default());
    let plan = finalized(plan, &AgentSet::default().without(&SecurityPerformance));
    assert_eq!(waits(&plan), ["code-quality", "review-testing"]);
}

#[test]
fn a_gate_reference_follows_the_gate_when_its_usual_id_is_taken() {
    let mut context = after_gates("code-quality", "none", &[]);
    context.title = "Context".into();
    let report = after_gates("report", "none", &["review-testing"]);
    let mut taken = after_gates("review-testing-2", "none", &[]);
    taken.title = "Notes".into();
    let authored = vec![context, taken, code_writer(), report];
    let plan = finalized(authored, &AgentSet::default());
    tasks::validate(&plan).unwrap();
    let quality = plan.iter().find(|task| task.kind == WorkKind::CodeQuality);
    assert_eq!(quality.unwrap().id, "code-quality-2");
    let report = plan.iter().find(|task| task.id == "report").unwrap();
    assert_eq!(report.depends_on, ["review-testing"]);
}

/// Nothing would check the code that such a task changes.
#[test]
fn code_that_waits_for_a_gate_is_refused() {
    use crate::lean::core::plan::proposal::checked_plan;
    let late = after_gates("late", "code", &["code-quality"]);
    let authored = [code_writer(), late];
    let error = checked_plan(
        &authored,
        &AgentSet::default(),
        &Default::default(),
        &Default::default(),
    );
    assert!(error.unwrap_err().contains("cycle"));
}

#[test]
fn generated_gate_references_do_not_hide_unknown_dependencies() {
    let submitted = json!([
        {"id":"t1", "title":"Report", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Report", "change_kind": "none", "kind":"analysis", "depends_on":["code-quality", "typo"]}
    ]);
    assert!(
        tasks::planned_graph(serde_json::from_value(submitted).unwrap())
            .unwrap_err()
            .to_string()
            .contains("typo")
    );
}

#[test]
fn deferred_future_work_keeps_its_options_and_gates_held_across_finalization() {
    let planned: tasks::PlannedTask = serde_json::from_value(json!({"id":"future","title":"Future","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Preserve code work","change_kind": "code", "kind":"implementation","deferred":true,"open_decisions":["Choose how to retain old records"]})).unwrap();
    let writer = planned.into_contract();
    assert!(writer.deferred);
    let diagnostic: TaskContract = serde_json::from_value(analysis_spec(
        "diagnose",
        "Diagnose",
        "Read retained results",
    ))
    .unwrap();
    assert!(!diagnostic.deferred);
    assert!(
        serde_json::to_value(&diagnostic)
            .unwrap()
            .get("deferred")
            .is_none(),
        "legacy contracts retain their serialized form"
    );
    let graph = finalized(vec![writer, diagnostic], &AgentSet::default());
    tasks::validate(&graph).unwrap();
    for task in &graph {
        if task.id == "diagnose" {
            assert!(!task.deferred);
        } else {
            assert!(task.deferred, "{} must stay held", task.id);
        }
    }
    assert_eq!(finalized(graph.clone(), &AgentSet::default()), graph);
    let restored: Vec<TaskContract> =
        serde_json::from_value(serde_json::to_value(&graph).unwrap()).unwrap();
    assert_eq!(restored, graph, "holds survive persistence and restart");
}

#[test]
fn retired_kinds_of_work_are_refused() {
    for retired in [
        "context",
        "refactoring",
        "static_analysis",
        "security",
        "performance",
        "integration",
    ] {
        let mut task = serde_json::to_value(code_writer()).unwrap();
        task["kind"] = json!(retired);
        assert!(
            serde_json::from_value::<TaskContract>(task).is_err(),
            "{retired}"
        );
    }
}
