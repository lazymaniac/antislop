use super::*;
use crate::lean::status;
use crate::lean::store::RevisionLease;
use crate::lean::tasks::TaskContract;
use serde_json::json;
use std::collections::BTreeSet;

pub(super) fn fixture() -> (tempfile::TempDir, Store, String, String, Vec<Task>) {
    fixture_for(false)
}

fn fixture_for(dependent: bool) -> (tempfile::TempDir, Store, String, String, Vec<Task>) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    let conversation = store
        .create_conversation(dir.path().to_str().unwrap())
        .unwrap()
        .id;
    let _message = store
        .add_message(&conversation, "user", "Deliver local behavior")
        .unwrap();
    let run = store
        .create_scope(&conversation, "Deliver local behavior")
        .unwrap();
    let tasks=store.add_plan(&conversation,&[json!({"id":"a","title":"A","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Inspect A","change_kind": "none", "kind":"analysis","reviewer":{"summary": "Check A"}}),json!({"id":"b","title":"B","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Inspect B","change_kind": "none", "kind":"analysis","depends_on":if dependent {vec!["a"]} else {vec![]},"reviewer":{"summary": "Check B"}})]).unwrap();
    store
        .bind_plan_scope(&conversation, &tasks[0].plan_id, &run.id)
        .unwrap();
    (dir, store, conversation, run.id, tasks)
}

#[test]
fn a_reworded_approved_task_takes_its_new_contract_and_keeps_its_result() {
    let (_dir, store, conversation, _, mut baseline) = fixture();
    baseline[0].status = "approved".into();
    store.update_task(&baseline[0]).unwrap();
    let mut specs: Vec<TaskContract> = baseline
        .iter()
        .map(|t| serde_json::from_value(t.spec.clone()).unwrap())
        .collect();
    specs[0].goal = "Inspect A; the /tmp socket fallback is allowed".into();
    let revision = PlanRevision {
        scope: None,
        plan: baseline[0].plan_id.clone(),
        base_revision: 0,
        reason: "Record an approved exception".into(),
        tasks: vec![specs[0].clone()],
        retire: vec![],
        redo: vec![],
        replacements: Default::default(),
        finding_actions: Vec::new(),
    };
    let (request, _) = store
        .reserve_revision_job(&conversation, "reword", &revision)
        .unwrap();
    store
        .apply_plan_revision(
            &conversation,
            &revision,
            &baseline,
            &specs,
            &BTreeSet::new(),
            &RevisionLease {
                accepted_scope: false,
                request: &request,
            },
        )
        .unwrap();
    let current = store.plan(&revision.plan).unwrap();
    assert_eq!(current[0].status, "approved");
    assert_eq!(current[0].input_generation, baseline[0].input_generation);
    assert_eq!(current[0].spec["goal"], specs[0].goal.as_str());
    store.assert_task_inputs(&current[0]).unwrap();
}

#[test]
fn revision_commits_contracts_generations_events_and_receipt_together() {
    let (dir, store, conversation, _, mut baseline) = fixture();
    baseline[1].status = "approved".into();
    store.update_task(&baseline[1]).unwrap();
    let mut specs: Vec<TaskContract> = baseline
        .iter()
        .map(|t| serde_json::from_value(t.spec.clone()).unwrap())
        .collect();
    specs[0].goal = "Inspect revised A".into();
    let revision = PlanRevision {
        scope: None,
        plan: baseline[0].plan_id.clone(),
        base_revision: 0,
        reason: "Clarify local contract".into(),
        tasks: vec![specs[0].clone()],
        retire: vec![],
        redo: vec![],
        replacements: Default::default(),
        finding_actions: Vec::new(),
    };
    let (request, fresh) = store
        .reserve_revision_job(&conversation, "rev1", &revision)
        .unwrap();
    assert!(fresh);
    let affected = BTreeSet::from([baseline[0].id.clone()]);
    let lease = RevisionLease {
        accepted_scope: false,
        request: &request,
    };
    store
        .apply_plan_revision(
            &conversation,
            &revision,
            &baseline,
            &specs,
            &affected,
            &lease,
        )
        .unwrap();
    let current = store.plan(&revision.plan).unwrap();
    assert_eq!(
        current[0].input_generation,
        baseline[0].input_generation + 1
    );
    assert_eq!(current[1].input_generation, baseline[1].input_generation);
    assert_eq!(current[1].status, "approved");
    assert_eq!(store.plan_revision(&revision.plan).unwrap(), 1);
    assert_eq!(store.revision_job(&request).unwrap()["state"], "applied");
    assert!(
        !store
            .reserve_revision_job(&conversation, "rev1", &revision)
            .unwrap()
            .1
    );
    assert!(
        store
            .apply_plan_revision(
                &conversation,
                &revision,
                &baseline,
                &specs,
                &affected,
                &lease
            )
            .is_err()
    );
    drop(store);
    let store = Store::open(&dir.path().join("core.db")).unwrap();
    store.interrupt_revision_jobs().unwrap();
    assert_eq!(store.revision_job(&request).unwrap()["state"], "applied");
    let versions: i64 = store
        .db()
        .query_row(
            "SELECT count(*) FROM task_contracts WHERE task_id=?1",
            [&baseline[0].id],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(versions, 2);
    assert!(
        store
            .events_since(&conversation, 0, 1000)
            .unwrap()
            .iter()
            .any(|e| e.kind == "graph_updated")
    );
}

#[test]
fn changed_inputs_rollback_revision_and_restart_preserves_proposal() {
    let (_dir, store, conversation, _scope, baseline) = fixture();
    let specs: Vec<TaskContract> = baseline
        .iter()
        .map(|t| serde_json::from_value(t.spec.clone()).unwrap())
        .collect();
    let revision = PlanRevision {
        scope: None,
        plan: baseline[0].plan_id.clone(),
        base_revision: 0,
        reason: "Review".into(),
        tasks: vec![],
        retire: vec![],
        redo: vec![],
        replacements: Default::default(),
        finding_actions: Vec::new(),
    };
    let (request, _) = store
        .reserve_revision_job(&conversation, "rev1", &revision)
        .unwrap();
    store
        .db()
        .execute(
            "UPDATE task_inputs SET generation=generation+1 WHERE task_id=?1",
            [&baseline[0].id],
        )
        .unwrap();
    let error = store
        .apply_plan_revision(
            &conversation,
            &revision,
            &baseline,
            &specs,
            &BTreeSet::new(),
            &RevisionLease {
                accepted_scope: false,
                request: &request,
            },
        )
        .unwrap_err();
    assert!(error.to_string().contains("task inputs changed"));
    assert_eq!(store.plan_revision(&revision.plan).unwrap(), 0);
    store.interrupt_revision_jobs().unwrap();
    assert_eq!(
        store.revision_job(&request).unwrap()["state"],
        "interrupted"
    );
    assert!(
        store
            .reserve_revision_job(&conversation, "rev1", &revision)
            .unwrap()
            .1
    );
    let mut conflicting = revision.clone();
    conflicting.reason = "Different proposal".into();
    assert!(
        store
            .reserve_revision_job(&conversation, "rev1", &conflicting)
            .is_err()
    );
    assert!(
        store
            .reserve_revision_job(&conversation, "parallel", &revision)
            .is_err()
    );
}

#[test]
fn reviewed_revision_can_retire_tasks_but_cannot_introduce_a_cycle() {
    let (_dir, store, conversation, _, baseline) = fixture();
    let revision = PlanRevision {
        scope: None,
        plan: baseline[0].plan_id.clone(),
        base_revision: 0,
        reason: "Retire".into(),
        tasks: vec![],
        retire: vec!["a".into()],
        redo: vec![],
        replacements: Default::default(),
        finding_actions: Vec::new(),
    };
    let specs = revision.merge(&baseline).unwrap();
    let (request, _) = store
        .reserve_revision_job(&conversation, "retire", &revision)
        .unwrap();
    assert!(
        store
            .apply_plan_revision(
                &conversation,
                &revision,
                &baseline,
                &specs,
                &BTreeSet::from([baseline[0].id.clone()]),
                &RevisionLease {
                    accepted_scope: false,
                    request: &request
                }
            )
            .is_ok()
    );
    assert_eq!(store.plan_revision(&revision.plan).unwrap(), 1);
    let mut cycle: TaskContract = serde_json::from_value(baseline[0].spec.clone()).unwrap();
    cycle.depends_on = vec!["a".into()];
    let revision = PlanRevision {
        scope: None,
        tasks: vec![cycle],
        retire: vec![],
        redo: vec![],
        replacements: Default::default(),
        finding_actions: Vec::new(),
        ..revision
    };
    assert!(revision.merge(&baseline).is_err());
}

#[test]
fn a_revision_cannot_keep_a_task_from_reading_the_project() {
    let (_dir, _store, _conversation, _, baseline) = fixture();
    let mut task: TaskContract = serde_json::from_value(baseline[0].spec.clone()).unwrap();
    task.goal = "Inventory the sources. Read-only inspection only: no commands.".into();
    let revision = PlanRevision {
        scope: None,
        plan: baseline[0].plan_id.clone(),
        base_revision: 0,
        reason: "Narrow access".into(),
        tasks: vec![task.clone()],
        retire: vec![],
        redo: vec![],
        replacements: Default::default(),
        finding_actions: Vec::new(),
    };
    let error = revision.merge(&baseline).unwrap_err().to_string();
    assert!(error.contains("nothing is pasted"), "{error}");
    task.goal = "Inventory the sources by reading them; no builds or tests.".into();
    let revision = PlanRevision {
        scope: None,
        tasks: vec![task],
        ..revision
    };
    assert!(revision.merge(&baseline).is_ok());
}

#[test]
fn changed_dependency_inputs_preserve_partial_commits_and_request_reassessment() {
    for state in ["working", "reviewing", "waiting", "failed"] {
        let (_dir, store, conversation, _, mut tasks) = fixture_for(true);
        tasks[1].round = 1;
        tasks[1].status = state.into();
        tasks[1].base = Some("old-base".into());
        tasks[1].result = Some("old-partial-result".into());
        tasks[1].report = Some("Partial work on previous inputs".into());
        store.update_task(&tasks[1]).unwrap();
        store
            .invalidate_task_dependents(&conversation, &tasks[0])
            .unwrap();
        let fresh = store.task_by_id(&tasks[1].id).unwrap().unwrap();
        assert_eq!(fresh.input_generation, tasks[1].input_generation + 1);
        assert_eq!(fresh.status, "queued");
        assert_eq!(fresh.base.as_deref(), Some("old-base"));
        assert_eq!(fresh.result.as_deref(), Some("old-partial-result"));
        assert_eq!(fresh.feedback.as_ref().unwrap()["resume_role"], "reviewer");
        let archived = store.task_round(&tasks[1].id, 1).unwrap();
        assert_eq!(archived["base"], "old-base");
        assert_eq!(archived["result"], "old-partial-result");
        assert!(
            store.update_task(&tasks[1]).is_err(),
            "late result from previous inputs must be rejected"
        );
    }
}

#[test]
fn retired_tasks_cannot_reenter_the_queue_through_dependency_corrections_or_mail() {
    let (_dir, store, conversation, _, mut tasks) = fixture_for(true);
    tasks[1].round = 1;
    tasks[1].status = "approved".into();
    store.update_task(&tasks[1]).unwrap();
    let revision = PlanRevision {
        scope: None,
        plan: tasks[0].plan_id.clone(),
        base_revision: 0,
        reason: "Retire supporting work without removing acceptance coverage".into(),
        tasks: vec![],
        retire: vec!["b".into()],
        redo: vec![],
        replacements: Default::default(),
        finding_actions: Vec::new(),
    };
    let specs = revision.merge(&tasks).unwrap();
    let (request, _) = store
        .reserve_revision_job(&conversation, "retire-support", &revision)
        .unwrap();
    store
        .apply_plan_revision(
            &conversation,
            &revision,
            &tasks,
            &specs,
            &BTreeSet::from([tasks[1].id.clone()]),
            &RevisionLease {
                accepted_scope: false,
                request: &request,
            },
        )
        .unwrap();
    let retired = store.task_by_id(&tasks[1].id).unwrap().unwrap();
    store
        .invalidate_task_dependents(&conversation, &tasks[0])
        .unwrap();
    let after = store.task_by_id(&retired.id).unwrap().unwrap();
    assert_eq!(after.status, "superseded");
    assert_eq!(after.input_generation, retired.input_generation);
    assert_eq!(store.plan(&revision.plan).unwrap().len(), 1);
    let error = store
        .enqueue_agent_message(&crate::lean::store::AgentMessage {
            conversation: conversation.clone(),
            plan: Some(revision.plan.clone()),
            recipient: format!("worker:{}", retired.id),
            operation_id: crate::id(),
            expected_round: Some(retired.round),
            expected_run: None,
            delivery: Default::default(),
            text: "Resume retired work".into(),
        })
        .unwrap_err();
    assert!(error.to_string().contains("retired"));
    assert_eq!(
        store.task_by_id(&retired.id).unwrap().unwrap().status,
        "superseded"
    );
    // Deliberate reintroduction is a new reviewed contract with its own UUID.
    let baseline = store.plan(&revision.plan).unwrap();
    let replacement: TaskContract = serde_json::from_value(tasks[1].spec.clone()).unwrap();
    let next = PlanRevision {
        scope: None,
        plan: revision.plan.clone(),
        base_revision: 1,
        reason: "Explicitly restore supporting work under a fresh execution identity".into(),
        tasks: vec![replacement],
        retire: vec![],
        redo: vec![],
        replacements: Default::default(),
        finding_actions: Vec::new(),
    };
    let specs = next.merge(&baseline).unwrap();
    let (request, _) = store
        .reserve_revision_job(&conversation, "restore-support", &next)
        .unwrap();
    store
        .apply_plan_revision(
            &conversation,
            &next,
            &baseline,
            &specs,
            &BTreeSet::new(),
            &RevisionLease {
                accepted_scope: false,
                request: &request,
            },
        )
        .unwrap();
    let fresh = store.task_in_plan_by_id(&next.plan, "b").unwrap().unwrap();
    assert_ne!(fresh.id, retired.id);
    assert_eq!(fresh.status, "queued");
    assert_eq!(
        store
            .task_in_plan_by_id(&next.plan, &retired.id)
            .unwrap()
            .unwrap()
            .status,
        "superseded"
    );
    let event = store
        .events_since(&conversation, 0, 1000)
        .unwrap()
        .into_iter()
        .rfind(|e| e.kind == "graph_task" && e.payload["spec"]["id"] == "b")
        .unwrap();
    assert_eq!(event.payload["id"], fresh.id);
}

#[test]
fn rejected_revision_reviews_are_counted_since_the_last_applied_one() {
    let (_dir, store, conversation, _run, tasks) = fixture();
    let plan = tasks[0].plan_id.clone();
    let job = |key: &str, status: &str, error: Option<&str>| {
        store
            .db()
            .execute(
                "INSERT INTO plan_revision_jobs(id,conversation_id,plan_id,request_key,proposal,status,error) VALUES(?1,?2,?3,?4,'{}',?5,?6)",
                rusqlite::params![crate::id(), conversation, plan, key, status, error],
            )
            .unwrap();
    };
    assert_eq!(store.rejected_revisions_in_a_row(&plan).unwrap(), 0);
    job("a", "rejected", Some("revision review rejected: - x"));
    job("b", "rejected", Some("stale plan revision"));
    job("c", "rejected", Some("revision review rejected: - y"));
    // Only review rejections count; a stale or malformed revision is not one.
    assert_eq!(store.rejected_revisions_in_a_row(&plan).unwrap(), 2);
    job("d", "applied", None);
    assert_eq!(store.rejected_revisions_in_a_row(&plan).unwrap(), 0);
    job("e", "rejected", Some("revision review rejected: - z"));
    assert_eq!(store.rejected_revisions_in_a_row(&plan).unwrap(), 1);
}

#[test]
fn an_accepted_plan_keeps_approved_tasks_whose_contracts_did_not_change() {
    let (dir, store, conversation, run, mut first) = fixture();
    let project = dir.path().join("project");
    std::fs::create_dir(&project).unwrap();
    store
        .db()
        .execute(
            "UPDATE conversations SET project=?2 WHERE id=?1",
            params![conversation, project.to_str().unwrap()],
        )
        .unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&project)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(project.join("input.txt"), "source").unwrap();
    let revision =
        crate::lean::git::commit_all(&project, crate::lean::git::CommitPurpose::TestFixture)
            .unwrap();
    store.queue_plan(&conversation, &first[0].plan_id).unwrap();
    for task in &mut first {
        task.status = "approved".into();
        task.round = 3;
        task.report = Some(format!("{} inspected", task.spec["id"]));
        store.update_task(task).unwrap();
        store
            .db()
            .execute(
                "INSERT INTO task_source_revisions VALUES(?1,0,?2)",
                params![task.id, revision],
            )
            .unwrap();
    }
    std::thread::sleep(std::time::Duration::from_millis(3));
    let mut changed = first[1].spec.clone();
    changed["goal"] = json!("Inspect B again");
    let second = store
        .add_plan(&conversation, &[first[0].spec.clone(), changed])
        .unwrap();
    let plan = second[0].plan_id.clone();
    store.bind_plan_scope(&conversation, &plan, &run).unwrap();
    store.queue_plan(&conversation, &plan).unwrap();

    let tasks = store.plan(&plan).unwrap();
    assert_eq!(tasks[0].status, "approved");
    assert_eq!(tasks[0].round, 3);
    assert_eq!(tasks[0].report.as_deref(), Some("\"a\" inspected"));
    assert_eq!(
        tasks[0].feedback.as_ref().unwrap()["carried_from"],
        first[0].id.as_str()
    );
    assert_eq!(tasks[1].status, "queued");
    let notice = store
        .events_since(&conversation, 0, 1000)
        .unwrap()
        .into_iter()
        .rfind(|e| e.kind == "notice")
        .unwrap();
    let text = notice.payload["text"].as_str().unwrap().to_owned();
    assert!(text.contains("kept the approved results of a"), "{text}");
    assert!(text.contains("b (contract fields changed)"), "{text}");

    // Kept again, the result still names the task that produced it.
    std::thread::sleep(std::time::Duration::from_millis(3));
    let third = store
        .add_plan(&conversation, &[first[0].spec.clone()])
        .unwrap();
    store
        .bind_plan_scope(&conversation, &third[0].plan_id, &run)
        .unwrap();
    store.queue_plan(&conversation, &third[0].plan_id).unwrap();
    let kept = &store.plan(&third[0].plan_id).unwrap()[0];
    assert_eq!(kept.status, "approved");
    assert_eq!(
        kept.feedback.as_ref().unwrap()["carried_from"],
        first[0].id.as_str()
    );
}

#[test]
fn approved_work_answered_other_requirements_runs_again() {
    let (_dir, store, conversation, _, mut first) = fixture();
    store.queue_plan(&conversation, &first[0].plan_id).unwrap();
    first[0].status = "approved".into();
    store.update_task(&first[0]).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(3));
    let other = store.create_scope(&conversation, "Other behavior").unwrap();
    let second = store
        .add_plan(&conversation, &[first[0].spec.clone()])
        .unwrap();
    let plan = second[0].plan_id.clone();
    store
        .bind_plan_scope(&conversation, &plan, &other.id)
        .unwrap();
    store.queue_plan(&conversation, &plan).unwrap();

    assert_eq!(store.plan(&plan).unwrap()[0].status, "queued");
    let notice = store
        .events_since(&conversation, 0, 1000)
        .unwrap()
        .into_iter()
        .rfind(|e| e.kind == "notice")
        .unwrap();
    assert!(
        notice.payload["text"]
            .as_str()
            .unwrap()
            .contains("retained for compatibility review")
    );
}

#[test]
fn changed_requirements_recheck_the_original_report_without_repeating_the_worker() {
    let (_dir, store, conversation, _, mut first) = fixture();
    store.queue_plan(&conversation, &first[0].plan_id).unwrap();
    first[0].status = "approved".into();
    first[0].report = Some("All sixteen findings and evidence".into());
    first[0].round = 2;
    store.update_task(&first[0]).unwrap();
    store.test_completion(&first[0], first[0].report.as_deref().unwrap());
    let other = store
        .create_scope(&conversation, "Assess extra acceptance criteria")
        .unwrap();
    let second = store
        .add_plan(&conversation, &[first[0].spec.clone()])
        .unwrap();
    store
        .bind_plan_scope(&conversation, &second[0].plan_id, &other.id)
        .unwrap();
    store.queue_plan(&conversation, &second[0].plan_id).unwrap();
    let task = store.task_by_id(&second[0].id).unwrap().unwrap();
    assert_eq!(task.status, "queued");
    assert!(task.verdict.is_none());
    assert_eq!(task.feedback.as_ref().unwrap()["resume_role"], "reviewer");
    assert_eq!(
        store.completed_task_output(&task).unwrap()["report"],
        "All sixteen findings and evidence"
    );
    assert_eq!(
        store
            .task_by_id(&first[0].id)
            .unwrap()
            .unwrap()
            .report
            .as_deref(),
        Some("All sixteen findings and evidence")
    );
}

#[test]
fn a_changed_project_input_outside_legacy_scope_invalidates_a_report() {
    let (directory, store, conversation, run, mut first) = fixture();
    let project = directory.path().join("project");
    std::fs::create_dir(&project).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&project)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(project.join("input.txt"), "initial source").unwrap();
    let revision =
        crate::lean::git::commit_all(&project, crate::lean::git::CommitPurpose::TestFixture)
            .unwrap();
    store
        .db()
        .execute(
            "UPDATE conversations SET project=?2 WHERE id=?1",
            params![conversation, project.to_str().unwrap()],
        )
        .unwrap();
    store.queue_plan(&conversation, &first[0].plan_id).unwrap();
    first[0].spec["scope"] = json!(["different-file.txt"]);
    first[0].status = "approved".into();
    first[0].report = Some("Existing source was inspected".into());
    store.update_task(&first[0]).unwrap();
    store
        .db()
        .execute(
            "INSERT INTO task_source_revisions VALUES(?1,0,?2)",
            params![first[0].id, revision],
        )
        .unwrap();
    std::fs::write(project.join("input.txt"), "changed source").unwrap();
    let mut current_spec = first[0].spec.clone();
    current_spec.as_object_mut().unwrap().remove("scope");
    let second = store.add_plan(&conversation, &[current_spec]).unwrap();
    store
        .bind_plan_scope(&conversation, &second[0].plan_id, &run)
        .unwrap();
    store.queue_plan(&conversation, &second[0].plan_id).unwrap();
    let task = store.task_by_id(&second[0].id).unwrap().unwrap();
    assert_eq!(task.status, "queued");
    assert_eq!(task.feedback.as_ref().unwrap()["resume_role"], "reviewer");
    let events = store.events_since(&conversation, 0, 1000).unwrap();
    assert!(events.iter().any(|e| {
        e.kind == "task_reassessment_required"
            && e.payload["changed_paths"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p == "input.txt")
    }));
    assert_eq!(crate::lean::git::head(&project).unwrap(), revision);
}

#[path = "plan_revision/continuations.rs"]
mod continuations;

#[test]
fn adding_independent_analysis_preserves_a_coordinating_hold_and_its_generation() {
    let (dir, store, conversation, _, mut baseline) = fixture();
    baseline[0].status = status::COORDINATING.into();
    baseline[1].status = status::APPROVED.into();
    for task in &baseline {
        store.update_task(task).unwrap();
    }
    let mut specs: Vec<TaskContract> = baseline
        .iter()
        .map(|task| serde_json::from_value(task.spec.clone()).unwrap())
        .collect();
    let mut analysis = specs[1].clone();
    analysis.id = "construction".into();
    analysis.title = "Read-only construction".into();
    analysis.goal = "Read existing code and describe the missing construction".into();
    analysis.depends_on = vec![specs[1].id.clone()];
    specs.push(analysis.clone());
    let revision = PlanRevision {
        scope: None,
        plan: baseline[0].plan_id.clone(),
        base_revision: 0,
        reason: "Provide concrete reviewed guidance without releasing the held writer".into(),
        tasks: vec![analysis],
        retire: vec![],
        redo: vec![],
        replacements: Default::default(),
        finding_actions: Vec::new(),
    };
    let (request, _) = store
        .reserve_revision_job(&conversation, "construction", &revision)
        .unwrap();
    store
        .apply_plan_revision(
            &conversation,
            &revision,
            &baseline,
            &specs,
            &BTreeSet::new(),
            &RevisionLease {
                accepted_scope: false,
                request: &request,
            },
        )
        .unwrap();
    let current = store.plan(&revision.plan).unwrap();
    let held = current.iter().find(|t| t.id == baseline[0].id).unwrap();
    assert_eq!(held.status, status::COORDINATING);
    assert_eq!(held.input_generation, baseline[0].input_generation);
    assert_eq!(held.spec, baseline[0].spec);
    store.assert_task_inputs(held).unwrap();
    assert_eq!(
        current
            .iter()
            .find(|t| t.id == baseline[1].id)
            .unwrap()
            .status,
        status::APPROVED
    );
    assert_eq!(
        current
            .iter()
            .find(|t| t.spec["id"] == "construction")
            .unwrap()
            .status,
        status::QUEUED
    );
    drop(store);
    let reopened = Store::open(&dir.path().join("core.db")).unwrap();
    assert_eq!(
        reopened.task_by_id(&held.id).unwrap().unwrap().status,
        status::COORDINATING
    );
}

#[path = "plan_revision/source_reuse.rs"]
mod source_reuse;

#[path = "plan_revision/carry_cost.rs"]
mod carry_cost;
#[test]
fn options_carry_preserves_unchanged_and_reassesses_changed_owner_contracts() {
    for changed_owner in [false, true] {
        let (dir, store, conversation, scope, baseline) = fixture();
        let project = dir.path().join("options-project");
        std::fs::create_dir(&project).unwrap();
        crate::lean::git::ok(&project, &["init", "-q"]).unwrap();
        std::fs::write(project.join("input"), "owner input").unwrap();
        crate::lean::git::commit_all(&project, crate::lean::git::CommitPurpose::TestFixture)
            .unwrap();
        let revision = crate::lean::git::head(&project).unwrap();
        store
            .db()
            .execute(
                "UPDATE conversations SET project=?2 WHERE id=?1",
                params![conversation, project.to_str().unwrap()],
            )
            .unwrap();
        let mut writer: TaskContract = serde_json::from_value(baseline[0].spec.clone()).unwrap();
        writer.change_kind = crate::lean::tasks::ChangeKind::Code;
        let specs = crate::lean::tasks::with_options(vec![writer.clone()]);
        let mut first = store
            .add_plan(
                &conversation,
                &specs
                    .iter()
                    .map(|task| serde_json::to_value(task).unwrap())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        store
            .bind_plan_scope(&conversation, &first[0].plan_id, &scope)
            .unwrap();
        store.queue_plan(&conversation, &first[0].plan_id).unwrap();
        for task in &mut first {
            task.round = 1;
            task.status = status::APPROVED.into();
            task.report = Some("Preserved result".into());
            store.update_task(task).unwrap();
            store.test_completion(task, "Preserved result");
            store
                .db()
                .execute(
                    "INSERT INTO task_source_revisions VALUES(?1,0,?2)",
                    params![task.id, revision],
                )
                .unwrap();
        }
        if changed_owner {
            writer.goal = "Changed semantic objective".into();
        }
        let current = crate::lean::tasks::with_options(vec![writer]);
        let second = store
            .add_plan(
                &conversation,
                &current
                    .iter()
                    .map(|task| serde_json::to_value(task).unwrap())
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        store
            .bind_plan_scope(&conversation, &second[0].plan_id, &scope)
            .unwrap();
        store.queue_plan(&conversation, &second[0].plan_id).unwrap();
        let carried = store.plan(&second[0].plan_id).unwrap();
        let options = carried
            .iter()
            .find(|task| task.spec["options_for"] == "a")
            .unwrap();
        assert_eq!(
            options.status,
            if changed_owner {
                status::QUEUED
            } else {
                status::APPROVED
            }
        );
        assert_eq!(options.report.as_deref(), Some("Preserved result"));
    }
}

#[test]
fn interruption_preserves_revision_job_disposition() {
    let (_dir, store, conversation, _scope, baseline) = fixture();
    let revision = PlanRevision {
        scope: None,
        plan: baseline[0].plan_id.clone(),
        base_revision: 0,
        reason: "keep".into(),
        tasks: vec![],
        retire: vec![],
        replacements: Default::default(),
        redo: vec![],
        finding_actions: Vec::new(),
    };
    let (request, fresh) = store
        .reserve_revision_job(&conversation, "durable", &revision)
        .unwrap();
    assert!(fresh);
    store.interrupt_revision_jobs().unwrap();
    assert_eq!(
        store.revision_job(&request).unwrap(),
        json!({
            "request": request,
            "state": "interrupted",
            "error": "daemon interrupted revision review",
        }),
        "the receipt does not repeat the proposal"
    );
    assert_eq!(
        store.retained_revision(&request).unwrap(),
        ("durable".into(), revision.clone())
    );
    assert!(
        store
            .pending_workflow_interruption("revision_job", &request)
            .unwrap()
            .is_some()
    );
    store.finish_revision_job(&request, &Ok(())).unwrap();
    assert_eq!(
        store.revision_job(&request).unwrap()["state"],
        "interrupted"
    );
    let (id, resumed) = store
        .reserve_revision_job(&conversation, "durable", &revision)
        .unwrap();
    assert_eq!(id, request);
    assert!(resumed);
    let reinterrupted = || {
        store.interrupt_revision_jobs().unwrap();
        let claim = store
            .pending_workflow_interruption("revision_job", &request)
            .unwrap()
            .expect("a re-interrupted revision job keeps a pending claim");
        assert_eq!(claim.request_key.as_deref(), Some("durable"));
        store
            .reserve_revision_job(&conversation, "durable", &revision)
            .unwrap();
        claim.origin_turn_id
    };
    assert_eq!(reinterrupted(), None);
    for _ in 0..8 {
        let turn = store
            .start_turn_with_assignment(
                &conversation,
                "plan-reviewer",
                "fixture",
                0,
                Some(&revision.plan),
                Some(WorkflowAssignment {
                    owner_kind: "revision_job".into(),
                    owner_id: request.clone(),
                    payload: None,
                    request_key: None,
                    binding: None,
                }),
                None,
            )
            .unwrap();
        assert_eq!(reinterrupted(), Some(turn.id.clone()));
        assert_eq!(reinterrupted(), Some(turn.id));
    }
    store
        .finish_revision_job(&request, &Err(crate::invalid("review rejected")))
        .unwrap();
    assert_eq!(store.revision_job(&request).unwrap()["state"], "rejected");
    assert!(
        !store
            .messages_after(&conversation, 0)
            .unwrap()
            .iter()
            .any(|message| message.text.contains("Plan revision interrupted"))
    );
}

#[test]
fn explicit_revision_cancellation_survives_shutdown_capture() {
    let (_dir, store, conversation, _scope, baseline) = fixture();
    let revision = PlanRevision {
        scope: None,
        plan: baseline[0].plan_id.clone(),
        base_revision: 0,
        reason: "keep".into(),
        tasks: vec![],
        retire: vec![],
        replacements: Default::default(),
        redo: vec![],
        finding_actions: Vec::new(),
    };
    let (request, _) = store
        .reserve_revision_job(&conversation, "explicit", &revision)
        .unwrap();
    store.record_explicit_cancellation(&conversation).unwrap();
    store.interrupt_revision_jobs().unwrap();
    assert_eq!(store.revision_job(&request).unwrap()["state"], "rejected");
    assert!(
        store
            .pending_workflow_interruption("revision_job", &request)
            .unwrap()
            .is_none()
    );
    store.finish_revision_job(&request, &Ok(())).unwrap();
    assert_eq!(store.revision_job(&request).unwrap()["state"], "rejected");
}
