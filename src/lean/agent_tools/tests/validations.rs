use super::*;

fn fixture() -> (tempfile::TempDir, Arc<Core>, String, Task) {
    fixture_with(
        json!({"id":"check","title":"Check","goal":"Verify results","kind":"testing","change_kind":"none","acceptance_criteria":[{"id":"C1","text":"The checks passed"}]}),
    )
}

fn fixture_with(spec: Value) -> (tempfile::TempDir, Arc<Core>, String, Task) {
    let (directory, core, conversation) = core();
    git::ok(
        directory.path(),
        &["init", "--quiet", "--initial-branch=main"],
    )
    .unwrap();
    std::fs::write(directory.path().join(".gitignore"), "state/\ntarget/\n").unwrap();
    std::fs::write(directory.path().join("source.txt"), "original\n").unwrap();
    std::fs::write(
        directory.path().join("check.sh"),
        "printf x >> \"$VALIDATION_COUNTER\"\nprintf 'all checks passed\\n'\n",
    )
    .unwrap();
    git::commit_all(directory.path(), git::CommitPurpose::TestFixture).unwrap();
    let task = core
        .store
        .add_plan(&conversation, &[spec])
        .unwrap()
        .remove(0);
    (directory, core, conversation, task)
}

fn start(
    core: &Core,
    conversation: &str,
    task: &Task,
    cwd: &Path,
    reviewer: bool,
) -> (String, store::Turn) {
    let (role, turn) = super::result_evidence::start(core, conversation, task, reviewer);
    core.store
        .record_run_context(&store::RunContext {
            turn_id: turn.id.clone(),
            conversation: conversation.into(),
            role: role.clone(),
            provider: "fixture".into(),
            profile: "test".into(),
            cwd: cwd.into(),
            add_dirs: vec![],
            provider_thread_id: None,
            provider_session_id: None,
        })
        .unwrap();
    (role, turn)
}

fn request() -> Value {
    json!({"command":["sh","check.sh"],"scope":"all fixture checks","environment":"local shell; shared counter; no external services"})
}

fn complete(
    core: &Arc<Core>,
    conversation: &str,
    role: &str,
    turn: &store::Turn,
    receipt: &Value,
    exit: i32,
    problems: &str,
) -> Value {
    core.agent_tool(conversation,role,&turn.id,"complete_validation",&json!({"validation":receipt["validation"]["id"],"exit_code":exit,"output":"all checks passed\n","problems":problems})).unwrap()
}

#[test]
fn review_history_shows_workers_findings_without_reviewer_coverage() {
    let (directory, core, conversation, mut task) = fixture();
    task.round = 1;
    task.report = Some("Completed work".into());
    task.verdict = Some(json!({
        "approved": false,
        "findings": [{"id":"finding-1", "issue":"Repair the result"}],
        "coverage": {"R001":{"status":"ok", "note":"review-only check"}}
    }));
    core.store.update_task(&task).unwrap();
    for reviewer in [false, true] {
        let (role, turn) = start(&core, &conversation, &task, directory.path(), reviewer);
        let result = core
            .agent_tool(
                &conversation,
                &role,
                &turn.id,
                "read_dependency_result",
                &json!({"dependency":"self", "view":"review", "round":1}),
            )
            .unwrap();
        let report = result["report"].as_str().unwrap();
        assert!(report.contains("Repair the result"));
        assert_eq!(report.contains("review-only check"), reviewer);
        assert_eq!(report.contains("coverage"), reviewer);
    }
}

#[test]
fn a_successful_command_runs_once_and_is_reused_across_commits_worktrees_and_restart() {
    let (directory, core, conversation, task) = fixture();
    std::fs::write(directory.path().join("source.txt"), "uncommitted input\n").unwrap();
    let (role, turn) = start(&core, &conversation, &task, directory.path(), false);
    let receipt = core
        .agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &request(),
        )
        .unwrap();
    assert_eq!(receipt["action"], "run");
    let counter = directory.path().join("state/counter");
    let result = std::process::Command::new("sh")
        .arg("check.sh")
        .current_dir(directory.path())
        .env("VALIDATION_COUNTER", &counter)
        .output()
        .unwrap();
    assert!(result.status.success());
    let finished = complete(
        &core,
        &conversation,
        &role,
        &turn,
        &receipt,
        result.status.code().unwrap(),
        "",
    );
    assert_eq!(finished["validation"]["status"], "passed");
    let summaries = core
        .store
        .recent_validation_summaries(&conversation)
        .unwrap();
    assert_eq!(
        summaries,
        vec![json!({
            "id":receipt["validation"]["id"],"command":"sh check.sh","status":"passed"
        })]
    );
    assert!(
        serde_json::to_string(&summaries).unwrap().len()
            < serde_json::to_string(&finished["validation"]["spec"])
                .unwrap()
                .len()
    );
    core.store
        .finish_turn(&turn.id, store::TurnStatus::Done, None)
        .unwrap();
    git::commit_all(directory.path(), git::CommitPurpose::TestFixture).unwrap();
    let observer = tempfile::tempdir().unwrap();
    let checkout = observer.path().join("view");
    git::ok(
        directory.path(),
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "observer",
            checkout.to_str().unwrap(),
            "HEAD",
        ],
    )
    .unwrap();
    let (reviewer, review) = start(&core, &conversation, &task, &checkout, true);
    let one = core
        .agent_tool(
            &conversation,
            &reviewer,
            &review.id,
            "read_validations",
            &json!({"validation":summaries[0]["id"]}),
        )
        .unwrap();
    assert_eq!(one["validation"], finished["validation"]);
    for invalid in [
        json!({"validation":"unknown"}),
        json!({"validation":summaries[0]["id"],"cursor":"ignored"}),
    ] {
        assert!(
            core.agent_tool(
                &conversation,
                &reviewer,
                &review.id,
                "read_validations",
                &invalid
            )
            .is_err()
        );
    }
    let spec = &one["validation"]["spec"];
    let reused = core
        .agent_tool(
            &conversation,
            &reviewer,
            &review.id,
            "prepare_validation",
            spec,
        )
        .unwrap();
    assert_eq!(reused["action"], "reuse");
    assert_eq!(reused["validation"]["id"], receipt["validation"]["id"]);
    assert_eq!(std::fs::read(&counter).unwrap(), b"x");
    assert!(core.store.result_evidence(&review.id).unwrap().iter().any(|evidence|Some(evidence.id.as_str())==reused["validation"]["evidence"].as_str()));
    let evidence = core
        .agent_tool(
            &conversation,
            &reviewer,
            &review.id,
            "read_evidence",
            &json!({"evidence":reused["validation"]["evidence"]}),
        )
        .unwrap();
    assert!(
        evidence["text"]
            .as_str()
            .unwrap()
            .contains("all checks passed")
    );
    core.store
        .finish_turn(&review.id, store::TurnStatus::Done, None)
        .unwrap();
    let config = (*core.config_snapshot()).clone();
    drop(core);
    let reopened = Core::open(&directory.path().join("state"), config).unwrap();
    let (reviewer, review) = start(&reopened, &conversation, &task, &checkout, true);
    assert_eq!(
        reopened
            .agent_tool(
                &conversation,
                &reviewer,
                &review.id,
                "prepare_validation",
                &request()
            )
            .unwrap()["action"],
        "reuse"
    );
    reopened
        .store
        .finish_turn(&review.id, store::TurnStatus::Done, None)
        .unwrap();
    reopened.store.delete_session(&conversation).unwrap();
    assert!(
        reopened
            .store
            .validation(&conversation, receipt["validation"]["id"].as_str().unwrap())
            .is_err()
    );
}

#[test]
fn unchanged_head_does_not_hide_modified_or_untracked_files_or_different_commands_and_environments()
{
    let (directory, core, conversation, task) = fixture();
    let (role, turn) = start(&core, &conversation, &task, directory.path(), false);
    let original = core
        .agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &request(),
        )
        .unwrap();
    complete(&core, &conversation, &role, &turn, &original, 0, "");
    assert_eq!(
        core.agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &request()
        )
        .unwrap()["action"],
        "reuse"
    );
    let head = git::head(directory.path()).unwrap();
    std::fs::write(directory.path().join("source.txt"), "changed\n").unwrap();
    assert_eq!(
        core.agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &request()
        )
        .unwrap()["action"],
        "run"
    );
    std::fs::write(directory.path().join("source.txt"), "original\n").unwrap();
    std::fs::write(directory.path().join("new-source.txt"), "new input\n").unwrap();
    assert_eq!(
        core.agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &request()
        )
        .unwrap()["action"],
        "run"
    );
    std::fs::remove_file(directory.path().join("new-source.txt")).unwrap();
    for (field, value) in [
        ("command", json!(["sh", "check.sh", "--more"])),
        ("environment", json!("different toolchain or fixture")),
        ("scope", json!("additional coverage")),
    ] {
        let mut changed = request();
        changed[field] = value;
        assert_eq!(
            core.agent_tool(
                &conversation,
                &role,
                &turn.id,
                "prepare_validation",
                &changed
            )
            .unwrap()["action"],
            "run"
        );
    }
    assert_eq!(git::head(directory.path()).unwrap(), head);
    let mut outside = request();
    outside["directory"] = json!("..");
    assert!(
        core.agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &outside
        )
        .unwrap_err()
        .to_string()
        .contains("outside")
    );
}

#[test]
fn errors_code_changes_and_invalidations_cannot_be_reused_as_success() {
    let (directory, core, conversation, task) = fixture();
    let (role, turn) = start(&core, &conversation, &task, directory.path(), false);
    for (exit, problem) in [
        (1, "compiler error"),
        (0, "test runner reported errors despite exit zero"),
    ] {
        let run = core
            .agent_tool(
                &conversation,
                &role,
                &turn.id,
                "prepare_validation",
                &request(),
            )
            .unwrap();
        assert_eq!(run["action"], "run");
        assert_eq!(
            complete(&core, &conversation, &role, &turn, &run, exit, problem)["validation"]["status"],
            "failed"
        );
    }
    let run = core
        .agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &request(),
        )
        .unwrap();
    std::fs::write(
        directory.path().join("source.txt"),
        "changed during validation\n",
    )
    .unwrap();
    assert_eq!(
        complete(&core, &conversation, &role, &turn, &run, 0, "")["validation"]["status"],
        "changed"
    );
    let run = core
        .agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &request(),
        )
        .unwrap();
    let passed = complete(&core, &conversation, &role, &turn, &run, 0, "");
    core.agent_tool(&conversation,&role,&turn.id,"invalidate_validation",&json!({"validation":passed["validation"]["id"],"reason":"test discovery omitted a required target"})).unwrap();
    let new_run = core
        .agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &request(),
        )
        .unwrap();
    assert_eq!(new_run["action"], "run");
    complete(
        &core,
        &conversation,
        &role,
        &turn,
        &new_run,
        1,
        "new failure after the earlier success",
    );
    let retry = core
        .agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &request(),
        )
        .unwrap();
    assert_eq!(retry["action"], "run");
    assert_ne!(retry["validation"]["id"], new_run["validation"]["id"]);
}

#[test]
fn concurrent_agents_wait_and_interrupted_claims_are_recoverable_without_timeouts() {
    let (directory, core, conversation, task) = fixture();
    let (worker, first) = start(&core, &conversation, &task, directory.path(), false);
    let claimed = core
        .agent_tool(
            &conversation,
            &worker,
            &first.id,
            "prepare_validation",
            &request(),
        )
        .unwrap();
    let (reviewer, second) = start(&core, &conversation, &task, directory.path(), true);
    let waiting = core
        .agent_tool(
            &conversation,
            &reviewer,
            &second.id,
            "prepare_validation",
            &request(),
        )
        .unwrap();
    assert_eq!(waiting["action"], "wait");
    assert_eq!(waiting["validation"]["id"], claimed["validation"]["id"]);
    assert!(core.agent_tool(&conversation,&reviewer,&second.id,"complete_validation",&json!({"validation":claimed["validation"]["id"],"exit_code":0,"output":"fake","problems":""})).is_err());
    core.store
        .finish_turn(
            &first.id,
            store::TurnStatus::Interrupted,
            Some("daemon restart"),
        )
        .unwrap();
    assert_eq!(
        core.agent_tool(
            &conversation,
            &reviewer,
            &second.id,
            "prepare_validation",
            &request()
        )
        .unwrap()["action"],
        "run"
    );
    let other = core
        .store
        .create_conversation(directory.path().to_str().unwrap())
        .unwrap();
    assert!(
        core.store
            .validation(&other.id, claimed["validation"]["id"].as_str().unwrap())
            .is_err()
    );
}

#[test]
fn missing_raw_evidence_forces_fresh_execution_and_unversioned_results_are_not_cacheable() {
    let (directory, core, conversation, task) = fixture();
    let (role, turn) = start(&core, &conversation, &task, directory.path(), false);
    let run = core
        .agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &request(),
        )
        .unwrap();
    let finished = complete(&core, &conversation, &role, &turn, &run, 0, "");
    let evidence = core
        .store
        .evidence(
            &conversation,
            finished["validation"]["evidence"].as_str().unwrap(),
        )
        .unwrap();
    let path = core
        .store
        .content
        .path(&crate::lean::content::Reference {
            id: evidence.id,
            bytes: evidence.bytes,
        })
        .unwrap();
    std::fs::remove_file(path).unwrap();
    let fresh = core
        .agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &request(),
        )
        .unwrap();
    assert_eq!(fresh["action"], "run");
    assert!(
        fresh["prior_evidence_error"]
            .as_str()
            .unwrap()
            .contains("unavailable")
    );
    std::fs::remove_dir_all(directory.path().join(".git")).unwrap();
    let unversioned = core
        .agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &request(),
        )
        .unwrap();
    assert_eq!(
        complete(&core, &conversation, &role, &turn, &unversioned, 0, "")["validation"]["status"],
        "uncacheable"
    );
    assert_eq!(
        core.agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &request()
        )
        .unwrap()["action"],
        "run"
    );
}

#[test]
fn dirty_submodule_contents_do_not_reuse_an_unchanged_gitlink() {
    let (directory, core, conversation, task) = fixture();
    let child = directory.path().join("dependency");
    std::fs::create_dir(&child).unwrap();
    git::ok(&child, &["init", "--quiet", "--initial-branch=main"]).unwrap();
    std::fs::write(child.join("lib.txt"), "baseline\n").unwrap();
    git::commit_all(&child, git::CommitPurpose::TestFixture).unwrap();
    git::commit_all(directory.path(), git::CommitPurpose::TestFixture).unwrap();
    let (role, turn) = start(&core, &conversation, &task, directory.path(), false);
    let run = core
        .agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &request(),
        )
        .unwrap();
    assert!(!run["validation"]["tree"].is_null());
    assert_eq!(
        complete(&core, &conversation, &role, &turn, &run, 0, "")["validation"]["status"],
        "passed"
    );
    std::fs::write(child.join("lib.txt"), "uncommitted nested source\n").unwrap();
    let changed = core
        .agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &request(),
        )
        .unwrap();
    assert_eq!(changed["action"], "run");
    assert!(changed["validation"]["tree"].is_null());
    assert_eq!(
        complete(&core, &conversation, &role, &turn, &changed, 0, "")["validation"]["status"],
        "uncacheable"
    );
}

#[test]
fn structured_validation_checks_raw_test_totals_and_keeps_limitations_separate() {
    let (directory, core, conversation, task) = fixture();
    let (role, turn) = start(&core, &conversation, &task, directory.path(), false);
    let prepare = |command: Value| {
        core.agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &json!({"command":command,"scope":"targeted tests","environment":"fixture"}),
        )
    };
    assert!(prepare(json!(["/bin/sh", "-lc", "cargo test | tail"])).is_err());
    for (filter, totals, expected) in [
        ("match", "ok. 2 passed; 0 failed; 0 ignored", "passed"),
        ("typo", "ok. 0 passed; 0 failed; 0 ignored", "failed"),
        ("masked", "FAILED. 1 passed; 1 failed; 0 ignored", "failed"),
    ] {
        let receipt = prepare(json!(["./cargo.sh", "test", "--lib", filter])).unwrap();
        let finished = core
            .agent_tool(
                &conversation,
                &role,
                &turn.id,
                "complete_validation",
                &json!({"validation":receipt["validation"]["id"],"exit_code":0,
                "output":format!("test result: {totals}; 90 filtered out"),
                "problems":[],"limitations":["Only this filter was run"]}),
            )
            .unwrap();
        let validation = &finished["validation"];
        assert_eq!(validation["status"], expected);
        let stored = core
            .store
            .validation(&conversation, validation["id"].as_str().unwrap())
            .unwrap();
        let observation = stored.observation.unwrap();
        assert_eq!(observation.limitations, ["Only this filter was run"]);
        assert_eq!(
            observation.tests_executed,
            Some(if filter == "typo" { 0 } else { 2 })
        );
    }
}

#[test]
fn inspections_and_discovery_do_not_count_as_executed_tests() {
    let (directory, core, conversation, task) = fixture();
    let (role, turn) = start(&core, &conversation, &task, directory.path(), false);
    for (command, exit, kind) in [
        (
            json!(["git", "grep", "-e", "retired", "HEAD"]),
            1,
            "inspection",
        ),
        (
            json!(["./cargo.sh", "test", "--lib", "--", "--list"]),
            0,
            "discovery",
        ),
    ] {
        let receipt = core.agent_tool(&conversation,&role,&turn.id,"prepare_validation",
            &json!({"command":command,"scope":"Find retained tests or source","environment":"fixture","expected_exit_code":exit})).unwrap();
        assert_eq!(receipt["validation"]["spec"]["kind"], kind);
        let result = core.agent_tool(&conversation,&role,&turn.id,"complete_validation",
            &json!({"validation":receipt["validation"]["id"],"exit_code":exit,"output":"","problems":[],"tests_executed":0})).unwrap();
        assert_eq!(result["validation"]["status"], "passed");
        assert!(result["validation"]["observation"]["tests_executed"].is_null());
    }
    let abandoned = core
        .agent_tool(
            &conversation,
            &role,
            &turn.id,
            "prepare_validation",
            &json!({"command":["git","status"],"scope":"Inspect","environment":"fixture"}),
        )
        .unwrap();
    core.store
        .finish_turn(&turn.id, store::TurnStatus::Done, None)
        .unwrap();
    assert_eq!(
        core.store
            .validation(
                &conversation,
                abandoned["validation"]["id"].as_str().unwrap()
            )
            .unwrap()
            .status,
        "interrupted"
    );
}

#[test]
fn plan_witness_measures_exact_tree_and_libtest_filter() {
    let (directory, core, conversation, task) = fixture();
    let commit = git::head(directory.path()).unwrap();
    let measured = core
        .inspect_plan_witness(
            &conversation,
            PLANNER,
            &json!({"witness":{"kind":"search","commit":commit,"pattern":"original|printf",
            "paths":["source.txt","check.sh"],"expected":3,"expected_files":2}}),
        )
        .unwrap();
    assert_eq!(measured["matches"], 3);

    let (role, turn) = start(&core, &conversation, &task, directory.path(), false);
    let receipt = core.agent_tool(&conversation,&role,&turn.id,"prepare_validation",
        &json!({"command":["./cargo.sh","test","--lib","--","--list"],"scope":"All library tests","environment":"fixture"})).unwrap();
    let discovery = &receipt["validation"]["id"];
    core.agent_tool(&conversation,&role,&turn.id,"complete_validation",
        &json!({"validation":discovery,"exit_code":0,"problems":[],
            "output":"app::decision::tests::head: test\napp::decision_queue::tests::queued: test\n\n2 tests, 0 benchmarks"})).unwrap();
    let witness = json!({"kind":"test_filter","commit":commit,"discovery":discovery,
        "selector":"decision::tests","expected":1});
    assert_eq!(
        core.inspect_plan_witness(&conversation, PLANNER, &json!({"witness":witness}))
            .unwrap()["matches"],
        1
    );
    let mut false_claim = witness;
    false_claim["expected"] = json!(2);
    assert!(
        core.check_revision_witnesses(&conversation, &json!([false_claim]))
            .unwrap_err()
            .to_string()
            .contains("expected 2, measured 1")
    );
}

#[test]
fn approved_transfer_requires_passing_evidence_at_its_destination() {
    let (directory, core, conversation, source) = fixture();
    let (role, first) = start(&core, &conversation, &source, directory.path(), true);
    let failed = core.agent_tool(&conversation,&role,&first.id,"prepare_validation",
        &json!({"command":["git","grep","missing"],"scope":"Find configuration","environment":"fixture"})).unwrap();
    let failed_id = &failed["validation"]["id"];
    core.agent_tool(
        &conversation,
        &role,
        &first.id,
        "complete_validation",
        &json!({"validation":failed_id,"exit_code":1,"problems":[],"output":"No matches"}),
    )
    .unwrap();
    let source_checks = checks_for(&source);
    let review = core.agent_tool(&conversation, &role, &first.id, "review",
        &json!({"report":"Missing configuration","checks":with_issue(&source_checks, "goal"),"findings":[{
            "check":"goal","severity":"medium","issue":"Configuration absent",
            "where":"source.txt","reproduction":{"scenario":"find configuration","validation":failed_id}
        }]})).unwrap();
    let finding = &review["result"]["verdict"]["findings"][0]["id"];
    core.store
        .finish_turn(&first.id, store::TurnStatus::Done, None)
        .unwrap();

    let baseline = core.store.plan(&source.plan_id).unwrap();
    let revision: store::PlanRevision = serde_json::from_value(json!({
        "plan":source.plan_id,"base_revision":0,"reason":"Assign the proof to the implementing task",
        "retire":[],"tasks":[{"id":"receiver","title":"Receive proof","goal":"Check the configured path",
            "kind":"testing","change_kind":"none","acceptance_criteria":[{"id":"C2","text":"The configured path is found"}]}],
        "finding_actions":[{"source_task":source.id,"source_generation":source.input_generation,
            "review_turn":first.id,"finding":finding,"reason":"The new task owns the scenario",
            "destination":{"task":"receiver","criterion":"C2"}}]
    })).unwrap();
    let candidate = revision.merge(&baseline).unwrap();
    core.store
        .check_finding_actions(&conversation, &revision, &baseline, &candidate)
        .unwrap();
    let (request, _) = core
        .store
        .reserve_revision_job(&conversation, "transfer-example", &revision)
        .unwrap();
    core.store
        .apply_plan_revision(
            &conversation,
            &revision,
            &baseline,
            &candidate,
            &Default::default(),
            &store::RevisionLease {
                accepted_scope: false,
                request: &request,
            },
        )
        .unwrap();
    let (_, reconsider) = start(&core, &conversation, &source, directory.path(), true);
    let reconsidered = core
        .agent_tool(
            &conversation,
            &role,
            &reconsider.id,
            "review",
            &json!({"report":"Transferred by review","checks":source_checks}),
        )
        .unwrap();
    assert_eq!(reconsidered["result"]["verdict"]["approved"], true);

    let target = core
        .store
        .task_in_plan_by_id(&source.plan_id, "receiver")
        .unwrap()
        .unwrap();
    let (reviewer, turn) = start(&core, &conversation, &target, directory.path(), true);
    let mut verdict = json!({"report":"Configured path found","checks":checks_for(&target)});
    assert!(
        core.agent_tool(&conversation, &reviewer, &turn.id, "review", &verdict)
            .unwrap_err()
            .to_string()
            .contains("checks.C2.validation")
    );
    let passed = core.agent_tool(&conversation,&reviewer,&turn.id,"prepare_validation",
        &json!({"command":["git","grep","original","HEAD"],"scope":"Find configured path","environment":"fixture"})).unwrap();
    let validation = &passed["validation"]["id"];
    core.agent_tool(&conversation,&reviewer,&turn.id,"complete_validation",
        &json!({"validation":validation,"exit_code":0,"problems":[],"output":"HEAD:source.txt:original"})).unwrap();
    verdict["checks"]["C2"]["validation"] = validation.clone();
    assert_eq!(
        core.agent_tool(&conversation, &reviewer, &turn.id, "review", &verdict)
            .unwrap()["result"]["verdict"]["approved"],
        true
    );
}

fn checks_for(task: &Task) -> serde_json::Map<String, Value> {
    let spec = serde_json::from_value(task.spec.clone()).unwrap();
    tasks::obligations(&spec)
        .into_iter()
        .map(|(id, _)| (id, json!({"status":"ok","note":"Checked in fixture"})))
        .collect()
}

/// The checks with `check` unsettled, as a blocking finding requires.
fn with_issue(
    checks: &serde_json::Map<String, Value>,
    check: &str,
) -> serde_json::Map<String, Value> {
    let mut checks = checks.clone();
    checks.insert(
        check.into(),
        json!({"status":"issue","note":"A blocking finding is open"}),
    );
    checks
}

fn code_task() -> Value {
    json!({"id":"check","title":"Check","goal":"Repair resume","kind":"implementation","change_kind":"code","acceptance_criteria":[{"id":"C1","text":"Resume works"}]})
}

#[test]
fn a_reproduced_finding_requires_a_new_matching_validation_on_the_reviewed_tree() {
    let (directory, core, conversation, task) = fixture_with(code_task());
    let checks = checks_for(&task);
    let open = with_issue(&checks, "goal");
    let (reviewer, first) = start(&core, &conversation, &task, directory.path(), true);
    let observe = |turn: &store::Turn, exit, command: Value| {
        let receipt = core
            .agent_tool(
                &conversation,
                &reviewer,
                &turn.id,
                "prepare_validation",
                &json!({"command":command,"scope":"Scenario","environment":"Fixture environment"}),
            )
            .unwrap();
        let result = core.agent_tool(&conversation, &reviewer, &turn.id, "complete_validation",
            &json!({"validation":receipt["validation"]["id"],"exit_code":exit,"problems":[],"output":"Observed the fixture"})).unwrap();
        result["validation"]["id"].as_str().unwrap().to_owned()
    };
    let failing = observe(&first, 101, json!(["sh", "check.sh"]));
    let review = core.agent_tool(&conversation, &reviewer, &first.id, "review",
        &json!({"report":"Reproduced","checks":open,"findings":[{
          "check":"goal","severity":"medium","issue":"Cannot resume",
          "where":"source.txt","reproduction":{"scenario":"resume-after-error","validation":failing}
        }]})).unwrap();
    assert_eq!(review["result"]["verdict"]["approved"], false);
    let finding = review["result"]["verdict"]["findings"][0]["id"]
        .as_str()
        .unwrap();
    core.store
        .finish_turn(&first.id, store::TurnStatus::Done, None)
        .unwrap();
    let (_, second) = start(&core, &conversation, &task, directory.path(), true);
    let previous = core
        .agent_tool(
            &conversation,
            &reviewer,
            &second.id,
            "read_dependency_result",
            &json!({"source":"previous_review"}),
        )
        .unwrap();
    assert!(previous["report"].as_str().unwrap().contains(finding));
    assert!(previous["report"].as_str().unwrap().contains("coverage"));
    let (worker, worker_turn) = start(&core, &conversation, &task, directory.path(), false);
    let worker_previous = core
        .agent_tool(
            &conversation,
            &worker,
            &worker_turn.id,
            "read_dependency_result",
            &json!({"source":"previous_review"}),
        )
        .unwrap();
    let worker_report = worker_previous["report"].as_str().unwrap();
    assert!(worker_report.contains(finding));
    assert!(!worker_report.contains("coverage"));
    core.store
        .finish_turn(&worker_turn.id, store::TurnStatus::Done, None)
        .unwrap();
    let contradictory = core
        .agent_tool(
            &conversation,
            &reviewer,
            &second.id,
            "review",
            &json!({"report":"Still open","checks":checks,"carry_findings":[{"id":finding}]}),
        )
        .unwrap_err();
    assert!(
        contradictory
            .to_string()
            .contains("mark the check issue while the finding blocks"),
        "{contradictory}"
    );
    let carried = core.agent_tool(&conversation,&reviewer,&second.id,"review",
        &json!({"report":"Still open","checks":open,"carry_findings":[{"id":finding,"where":"source.txt line 2"}]})).unwrap();
    assert_eq!(carried["result"]["verdict"]["findings"][0]["id"], finding);
    assert_eq!(
        carried["result"]["verdict"]["findings"][0]["where"],
        "source.txt line 2"
    );
    assert_eq!(carried["result"]["verdict"]["approved"], false);
    core.store
        .finish_turn(&second.id, store::TurnStatus::Done, None)
        .unwrap();
    let (_, second) = start(&core, &conversation, &task, directory.path(), true);
    let mut verdict = json!({"report":"Fixed","checks":checks,"findings":[],"resolved":[finding]});
    assert!(
        core.agent_tool(&conversation, &reviewer, &second.id, "review", &verdict)
            .is_err()
    );
    let wrong_command = observe(&second, 0, json!(["sh", "different.sh"]));
    verdict["resolution_evidence"] =
        json!({(finding):{"scenario":"resume-after-error","validation":wrong_command}});
    assert!(
        core.agent_tool(&conversation, &reviewer, &second.id, "review", &verdict)
            .is_err()
    );
    let wrong_tree = observe(&second, 0, json!(["sh", "check.sh"]));
    std::fs::write(directory.path().join("source.txt"), "fixed\n").unwrap();
    verdict["resolution_evidence"][finding]["validation"] = json!(wrong_tree);
    assert!(
        core.agent_tool(&conversation, &reviewer, &second.id, "review", &verdict)
            .is_err()
    );
    let passing = observe(&second, 0, json!(["sh", "check.sh"]));
    verdict["resolution_evidence"][finding]["validation"] = json!(passing);
    let result = core
        .agent_tool(&conversation, &reviewer, &second.id, "review", &verdict)
        .unwrap();
    assert_eq!(result["result"]["verdict"]["approved"], true);
}

/// A task without delivery never changes the reviewed tree, so the same
/// reproduction always fails again; the corrected report closes it.
#[test]
fn a_report_task_closes_a_reproduced_finding_through_resolved() {
    let (directory, core, conversation, task) = fixture();
    let checks = checks_for(&task);
    let (reviewer, first) = start(&core, &conversation, &task, directory.path(), true);
    let receipt = core
        .agent_tool(&conversation, &reviewer, &first.id, "prepare_validation",
            &json!({"command":["git","grep","missing"],"scope":"Report claim","environment":"fixture"}))
        .unwrap();
    let failing = &receipt["validation"]["id"];
    core.agent_tool(
        &conversation,
        &reviewer,
        &first.id,
        "complete_validation",
        &json!({"validation":failing,"exit_code":1,"problems":[],"output":"No matches"}),
    )
    .unwrap();
    let review = core.agent_tool(&conversation, &reviewer, &first.id, "review",
        &json!({"report":"The report misstates the source","checks":with_issue(&checks, "goal"),"findings":[{
          "check":"goal","severity":"medium","issue":"The report claims source.txt names the setting",
          "where":"report section 2","reproduction":{"scenario":"find-setting","validation":failing}
        }]})).unwrap();
    assert_eq!(review["result"]["verdict"]["approved"], false);
    let finding = review["result"]["verdict"]["findings"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    core.store
        .finish_turn(&first.id, store::TurnStatus::Done, None)
        .unwrap();

    let (_, second) = start(&core, &conversation, &task, directory.path(), true);
    let silent = core
        .agent_tool(
            &conversation,
            &reviewer,
            &second.id,
            "review",
            &json!({"report":"Report corrected","checks":checks}),
        )
        .unwrap_err();
    assert!(
        silent
            .to_string()
            .contains("list it in resolved once the updated report corrects it"),
        "{silent}"
    );
    let resolved = core
        .agent_tool(
            &conversation,
            &reviewer,
            &second.id,
            "review",
            &json!({"report":"Report corrected","checks":checks,"resolved":[finding]}),
        )
        .unwrap();
    assert_eq!(resolved["result"]["verdict"]["approved"], true);
}

#[test]
fn invalidated_reproduction_can_be_replaced_or_resolved_with_corrected_command() {
    let (directory, core, conversation, task) = fixture_with(code_task());
    let checks = checks_for(&task);
    let open = with_issue(&checks, "goal");
    let (reviewer, first) = start(&core, &conversation, &task, directory.path(), true);
    let observe = |turn: &store::Turn, exit, command: Value, env: &str| {
        let receipt = core
            .agent_tool(
                &conversation,
                &reviewer,
                &turn.id,
                "prepare_validation",
                &json!({"command":command,"scope":"Scenario","environment":env}),
            )
            .unwrap();
        if receipt["action"] == "reuse" {
            return receipt["validation"]["id"].as_str().unwrap().to_owned();
        }
        let result = core
            .agent_tool(
                &conversation,
                &reviewer,
                &turn.id,
                "complete_validation",
                &json!({"validation":receipt["validation"]["id"],"exit_code":exit,"problems":[],"output":"Observed"}),
            )
            .unwrap();
        result["validation"]["id"].as_str().unwrap().to_owned()
    };
    let broken_repro = observe(&first, 1, json!(["sh", "broken_assert.sh"]), "HEAD r1");
    let review = core
        .agent_tool(
            &conversation,
            &reviewer,
            &first.id,
            "review",
            &json!({"report":"Reproduced","checks":open,"findings":[{
              "check":"goal","severity":"medium","issue":"Generator rows dropped",
              "where":"source.txt","reproduction":{"scenario":"gen-drop","validation":broken_repro}
            }]}),
        )
        .unwrap();
    let finding = review["result"]["verdict"]["findings"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    core.store
        .finish_turn(&first.id, store::TurnStatus::Done, None)
        .unwrap();

    // A worker may not invalidate a reviewer's failed reproduction.
    let (worker, worker_turn) = start(&core, &conversation, &task, directory.path(), false);
    let denied = core
        .agent_tool(
            &conversation,
            &worker,
            &worker_turn.id,
            "invalidate_validation",
            &json!({"validation":broken_repro,"reason":"worker trying to bypass"}),
        )
        .unwrap_err();
    assert!(
        denied.to_string().contains(
            "only a task reviewer or the producing turn may invalidate a failed validation"
        ),
        "{denied}"
    );
    core.store
        .finish_turn(&worker_turn.id, store::TurnStatus::Done, None)
        .unwrap();

    // Without invalidating the broken reproduction, a different command is rejected with guidance.
    let (_, second) = start(&core, &conversation, &task, directory.path(), true);
    let corrected_pass = observe(&second, 0, json!(["sh", "fixed_assert.sh"]), "HEAD r2");
    let rejected = core
        .agent_tool(
            &conversation,
            &reviewer,
            &second.id,
            "review",
            &json!({
                "report":"Fixed",
                "checks":checks,
                "resolved":[finding],
                "resolution_evidence":{(finding.as_str()):{"scenario":"gen-drop","validation":corrected_pass}}
            }),
        )
        .unwrap_err();
    assert!(
        rejected.to_string().contains("invalidate_validation"),
        "{rejected}"
    );

    // Once the reviewer invalidates the defective reproduction, it can be replaced with a
    // newer failing reproduction for the same finding ID and scenario...
    core.agent_tool(
        &conversation,
        &reviewer,
        &second.id,
        "invalidate_validation",
        &json!({"validation":broken_repro,"reason":"assertion compared tuples to lists"}),
    )
    .unwrap();
    let corrected_fail = observe(&second, 1, json!(["sh", "fixed_assert_fail.sh"]), "HEAD r2");
    let replaced = core
        .agent_tool(
            &conversation,
            &reviewer,
            &second.id,
            "review",
            &json!({"report":"Still failing with corrected repro","checks":open,"findings":[{
              "check":"goal","severity":"medium","issue":"Generator rows dropped",
              "where":"source.txt","reproduction":{"scenario":"gen-drop","validation":corrected_fail}
            }]}),
        )
        .unwrap();
    assert_eq!(replaced["result"]["verdict"]["approved"], false);
    assert_eq!(replaced["result"]["verdict"]["findings"][0]["id"], finding);
    core.store
        .finish_turn(&second.id, store::TurnStatus::Done, None)
        .unwrap();

    // ...or resolved with a newer passing validation for the same scenario once invalidated.
    let (_, third) = start(&core, &conversation, &task, directory.path(), true);
    core.agent_tool(
        &conversation,
        &reviewer,
        &third.id,
        "invalidate_validation",
        &json!({"validation":corrected_fail,"reason":"superseded by corrected harness check"}),
    )
    .unwrap();
    std::fs::write(directory.path().join("source.txt"), "fixed\n").unwrap();
    let final_pass = observe(&third, 0, json!(["sh", "fixed_assert_v2.sh"]), "HEAD r3");
    let approved = core
        .agent_tool(
            &conversation,
            &reviewer,
            &third.id,
            "review",
            &json!({
                "report":"Fixed and verified",
                "checks":checks,
                "resolved":[finding],
                "resolution_evidence":{(finding.as_str()):{"scenario":"gen-drop","validation":final_pass}}
            }),
        )
        .unwrap();
    assert_eq!(approved["result"]["verdict"]["approved"], true);
}

#[test]
fn reproduced_finding_allows_updated_environment_and_reused_reverted_tree() {
    let (directory, core, conversation, task) = fixture_with(code_task());
    let checks = checks_for(&task);
    let open = with_issue(&checks, "goal");
    let original = std::fs::read_to_string(directory.path().join("source.txt")).unwrap();

    // Turn 1: passing run on the initial tree T0.
    let (reviewer, t0_turn) = start(&core, &conversation, &task, directory.path(), true);
    let receipt = core
        .agent_tool(
            &conversation,
            &reviewer,
            &t0_turn.id,
            "prepare_validation",
            &json!({"command":["sh","check.sh"],"scope":"Scenario","environment":"HEAD t0"}),
        )
        .unwrap();
    let t0_pass = receipt["validation"]["id"].as_str().unwrap().to_owned();
    core.agent_tool(
        &conversation,
        &reviewer,
        &t0_turn.id,
        "complete_validation",
        &json!({"validation":t0_pass,"exit_code":0,"problems":[],"output":"OK"}),
    )
    .unwrap();
    core.store
        .finish_turn(&t0_turn.id, store::TurnStatus::Done, None)
        .unwrap();

    // Turn 2: broken edit on tree T1; reviewer reproduces with environment "HEAD t1".
    std::fs::write(directory.path().join("source.txt"), "broken\n").unwrap();
    let (_, t1_turn) = start(&core, &conversation, &task, directory.path(), true);
    let receipt = core
        .agent_tool(
            &conversation,
            &reviewer,
            &t1_turn.id,
            "prepare_validation",
            &json!({"command":["sh","check.sh"],"scope":"Scenario","environment":"HEAD t1"}),
        )
        .unwrap();
    let t1_fail = receipt["validation"]["id"].as_str().unwrap().to_owned();
    core.agent_tool(
        &conversation,
        &reviewer,
        &t1_turn.id,
        "complete_validation",
        &json!({"validation":t1_fail,"exit_code":1,"problems":[],"output":"FAIL"}),
    )
    .unwrap();
    let review = core
        .agent_tool(
            &conversation,
            &reviewer,
            &t1_turn.id,
            "review",
            &json!({"report":"Broken","checks":open,"findings":[{
              "check":"goal","severity":"medium","issue":"Regression",
              "where":"source.txt","reproduction":{"scenario":"regression","validation":t1_fail}
            }]}),
        )
        .unwrap();
    let finding = review["result"]["verdict"]["findings"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    core.store
        .finish_turn(&t1_turn.id, store::TurnStatus::Done, None)
        .unwrap();

    // Turn 3: code reverts to T0. prepare_validation reuses t0_pass (whose rowid < t1_fail),
    // and its environment string ("HEAD t0") differs from t1_fail ("HEAD t1").
    // Since passing.tree != earlier.tree, the reused passing run cleanly resolves the finding.
    std::fs::write(directory.path().join("source.txt"), &original).unwrap();
    let (_, t2_turn) = start(&core, &conversation, &task, directory.path(), true);
    let reused = core
        .agent_tool(
            &conversation,
            &reviewer,
            &t2_turn.id,
            "prepare_validation",
            &json!({"command":["sh","check.sh"],"scope":"Scenario","environment":"HEAD t0"}),
        )
        .unwrap();
    assert_eq!(reused["action"], "reuse");
    assert_eq!(reused["validation"]["id"], t0_pass);
    let approved = core
        .agent_tool(
            &conversation,
            &reviewer,
            &t2_turn.id,
            "review",
            &json!({
                "report":"Reverted and verified",
                "checks":checks,
                "resolved":[finding],
                "resolution_evidence":{(finding.as_str()):{"scenario":"regression","validation":t0_pass}}
            }),
        )
        .unwrap();
    assert_eq!(approved["result"]["verdict"]["approved"], true);
}

#[test]
fn the_prepare_validation_command_description_matches_the_inline_shell_rule() {
    // The runtime rejects `sh -c`-style commands in prepare_validation; the
    // schema description must direct a direct executable with argv instead.
    let description = crate::lean::prompts::VALIDATION_COMMAND_DESCRIPTION;
    assert!(
        description.starts_with("Direct executable"),
        "{description}"
    );
    assert!(
        description.contains("Never wrap in an inline shell"),
        "{description}"
    );
    for excluded in ["shell executable", "-c when", "use a shell"] {
        assert!(!description.contains(excluded), "{description}");
    }
}
