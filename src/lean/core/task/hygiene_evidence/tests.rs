use super::*;
use std::path::PathBuf;

struct Fixture {
    _dir: tempfile::TempDir,
    core: std::sync::Arc<Core>,
    conversation: String,
    task: Task,
    spec: TaskContract,
    worktree: PathBuf,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("project");
    std::fs::create_dir_all(project.join("src")).unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&project)
            .status()
            .unwrap()
            .success()
    );
    std::fs::write(project.join("src/lib.rs"), "pub fn value() -> u32 { 1 }\n").unwrap();
    std::fs::write(project.join(".gitignore"), "ignored.log\n").unwrap();
    let base = git::commit_all(&project, git::CommitPurpose::TestFixture).unwrap();
    let config = Config::from_toml(include_str!("../../../../../examples/antislop.toml")).unwrap();
    let core = Core::open(&dir.path().join("state"), config).unwrap();
    let conversation = core.start(&project).unwrap();
    let spec: TaskContract = serde_json::from_value(serde_json::json!({
        "id":"t2", "title":"Capture evidence", "goal":"Implement and verify",
        "kind":"implementation", "change_kind":"code",
        "acceptance_criteria":[{"id":"C1","text":"The behavior is verified"}]
    }))
    .unwrap();
    let mut task = core
        .store
        .add_plan(&conversation.id, &[serde_json::to_value(&spec).unwrap()])
        .unwrap()
        .remove(0);
    task.base = Some(base.clone());
    task.round = 1;
    core.store.update_task(&task).unwrap();
    let worktree = dir.path().join("worker");
    git::add_worktree(&project, &worktree, "antislop/hygiene-test", &base).unwrap();
    Fixture {
        _dir: dir,
        core,
        conversation: conversation.id,
        task,
        spec,
        worktree,
    }
}

#[test]
fn hygiene_evidence_phase_capture_binds_exact_result_and_reviewer() {
    let mut f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 2 }\n",
    )
    .unwrap();
    std::fs::write(f.worktree.join("scratch.tmp"), "temporary\n").unwrap();
    std::fs::write(
        f.worktree.join("tests").join("keep.rs"),
        "#[test] fn keep() {}\n",
    )
    .unwrap_err();
    std::fs::create_dir_all(f.worktree.join("tests")).unwrap();
    std::fs::write(f.worktree.join("tests/keep.rs"), "#[test] fn keep() {}\n").unwrap();
    std::fs::write(f.worktree.join("ignored.log"), "ignored\n").unwrap();
    pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let early = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "pre_commit", None)
        .unwrap();
    assert_eq!(early.len(), 1);
    assert!(early[0].result.is_none());
    assert!(early[0].reviewer_turn.is_none());
    let pending = f
        .core
        .store
        .task_review_section_text(&early[0].id, "inventory", None)
        .unwrap();
    assert!(pending.contains("scratch.tmp"), "{pending}");
    assert!(pending.contains("ignored.log"), "{pending}");
    assert!(pending.contains("intentional-test-or-fixture"), "{pending}");

    let result = git::commit_all_with_message(&f.worktree, "feat: capture evidence").unwrap();
    f.task.result = Some(result.clone());
    f.core.store.update_task(&f.task).unwrap();
    post_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let turn = f
        .core
        .store
        .start_turn(
            &f.conversation,
            &format!("reviewer:{}", f.task.id),
            "fixture",
            0,
            Some(&f.task.plan_id),
        )
        .unwrap();
    let mut inputs = TurnInputs::default();
    let prompt = remaining(
        &f.core,
        &f.task,
        &f.spec,
        &f.worktree,
        &turn.id,
        &mut inputs,
    )
    .unwrap();
    assert!(
        prompt.contains("Runtime-owned task-review hygiene bundle="),
        "{prompt}"
    );
    assert!(
        !prompt.contains("pub fn value"),
        "evidence body leaked into prompt"
    );
    // Required hygiene pages gate `review`: unread inputs refuse the tool,
    // and reading every page with input=next unlocks it.
    assert!(inputs.require_reads("review").is_err());
    loop {
        let page = inputs
            .read(&turn.id, &serde_json::json!({"input": "next"}))
            .unwrap();
        if page["all_required_complete"] == true {
            break;
        }
    }
    inputs.require_reads("review").unwrap();
    let bundle = f
        .core
        .store
        .task_review_bundle_for_turn(&turn.id)
        .unwrap()
        .unwrap();
    assert_eq!(bundle.result, result);
    assert_eq!(bundle.reviewer_turn, turn.id);
    assert!(
        bundle
            .captures
            .iter()
            .any(|row| row.phase == "baseline" && row.result.is_none())
    );
    assert!(bundle.captures.iter().any(|row| row.phase == "post_commit" && row.result.as_deref() == Some(result.as_str())));
    let paths = f
        .core
        .store
        .task_review_section_text(&early[0].id, "paths", None)
        .unwrap();
    assert!(paths.contains("src/lib.rs"), "{paths}");
    assert!(
        paths.contains("numstat") || paths.contains("added="),
        "{paths}"
    );

    let input = prompt
        .split("Runtime-owned task-review hygiene bundle=")
        .nth(1)
        .and_then(|tail| tail.split("input=").nth(1))
        .and_then(|tail| tail.split('.').next())
        .expect("exact hygiene input")
        .to_owned();
    let obligations = crate::lean::tasks::task_review_obligations_for_task(
        &f.task,
        &f.spec,
        &format!("reviewer:{}", f.task.id),
    )
    .unwrap();
    let coverage = obligations
        .into_iter()
        .map(|(id, _)| {
            let evidence = if id.starts_with('H') {
                input.clone()
            } else {
                String::new()
            };
            (
                id,
                serde_json::json!({"status":"ok", "note":"checked", "evidence":evidence}),
            )
        })
        .collect::<serde_json::Map<_, _>>();
    let verdict: crate::lean::tasks::Verdict = serde_json::from_value(serde_json::json!({
        "approved":true, "findings":[], "coverage":coverage
    }))
    .unwrap();
    f.core
        .check_review_evidence(&f.conversation, &turn.id, &f.task, &f.spec, &verdict)
        .unwrap();
    let mut missing = verdict.clone();
    missing.coverage.get_mut("H001").unwrap()["evidence"] = serde_json::json!("");
    let error = f
        .core
        .check_review_evidence(&f.conversation, &turn.id, &f.task, &f.spec, &missing)
        .unwrap_err();
    assert!(error.to_string().contains("missing evidence"), "{error}");

    let mut ordinary = verdict.clone();
    ordinary.coverage.get_mut("H001").unwrap()["note"] =
        serde_json::json!(format!("checked {input}"));
    ordinary.coverage.get_mut("H001").unwrap()["evidence"] =
        serde_json::json!("agent-evidence-not-proof");
    let error = f
        .core
        .check_review_evidence(&f.conversation, &turn.id, &f.task, &f.spec, &ordinary)
        .unwrap_err();
    assert!(
        error.to_string().contains("not a runtime review-input"),
        "{error}"
    );
}

#[test]
fn hygiene_review_admission_rejects_unsettled_or_uncited_h_coverage() {
    let mut f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 2 }\n",
    )
    .unwrap();
    pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let result = git::commit_all_with_message(&f.worktree, "feat: capture evidence").unwrap();
    f.task.result = Some(result);
    f.core.store.update_task(&f.task).unwrap();
    post_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let turn = f
        .core
        .store
        .start_turn(
            &f.conversation,
            &format!("reviewer:{}", f.task.id),
            "fixture",
            0,
            Some(&f.task.plan_id),
        )
        .unwrap();
    let mut inputs = TurnInputs::default();
    let prompt = remaining(
        &f.core,
        &f.task,
        &f.spec,
        &f.worktree,
        &turn.id,
        &mut inputs,
    )
    .unwrap();
    let input = prompt
        .split("Runtime-owned task-review hygiene bundle=")
        .nth(1)
        .and_then(|tail| tail.split("input=").nth(1))
        .and_then(|tail| tail.split('.').next())
        .unwrap()
        .to_owned();
    let obligations = crate::lean::tasks::task_review_obligations_for_task(
        &f.task,
        &f.spec,
        &format!("reviewer:{}", f.task.id),
    )
    .unwrap();
    let mut base = obligations
        .iter()
        .map(|(id, _)| {
            if id.starts_with('H') {
                (
                    id.clone(),
                    serde_json::json!({"status": "ok", "note": format!("inspected {input} diff {id} src/lib.rs:1"), "evidence": input}),
                )
            } else {
                (id.clone(), serde_json::json!({"status": "ok", "note": "checked"}))
            }
        })
        .collect::<serde_json::Map<_, _>>();
    let make = |coverage: serde_json::Map<String, serde_json::Value>,
                findings: Vec<serde_json::Value>| {
        serde_json::from_value::<crate::lean::tasks::Verdict>(serde_json::json!({
            "approved": true, "findings": findings, "coverage": coverage
        }))
        .unwrap()
    };
    let valid = make(base.clone(), vec![]);
    f.core
        .check_review_evidence(&f.conversation, &turn.id, &f.task, &f.spec, &valid)
        .unwrap();

    let mut missing = base.clone();
    missing.remove("H001");
    assert!(
        f.core
            .check_review_evidence(
                &f.conversation,
                &turn.id,
                &f.task,
                &f.spec,
                &make(missing, vec![])
            )
            .is_err()
    );

    let mut issue = base.clone();
    issue["H001"] = serde_json::json!({"status": "issue", "note": format!("inspected {input} diff H001 src/lib.rs:2"), "evidence": input});
    assert!(
        f.core
            .check_review_evidence(
                &f.conversation,
                &turn.id,
                &f.task,
                &f.spec,
                &make(issue.clone(), vec![])
            )
            .is_err(),
        "issue without a finding"
    );
    assert!(f.core.check_review_evidence(&f.conversation, &turn.id, &f.task, &f.spec, &make(issue.clone(), vec![serde_json::json!({"severity": "high", "check": "H001", "issue": "H001 qualified import", "where": "lib.rs"})])).is_err(), "issue without file:line/path");
    assert!(f.core.check_review_evidence(&f.conversation, &turn.id, &f.task, &f.spec, &make(issue.clone(), vec![serde_json::json!({"severity": "high", "check": "H001", "issue": "qualified import", "where": "src/lib.rs:2"})])).is_err(), "issue finding must name the H check");
    f.core.check_review_evidence(&f.conversation, &turn.id, &f.task, &f.spec, &make(issue, vec![serde_json::json!({"severity": "high", "check": "H001", "issue": "H001 unnecessary qualified import", "where": "src/lib.rs:2"})])).unwrap();

    let mut na = base.clone();
    na["H002"] = serde_json::json!({"status": "n/a", "note": format!("inspected {input}"), "evidence": input});
    assert!(
        f.core
            .check_review_evidence(
                &f.conversation,
                &turn.id,
                &f.task,
                &f.spec,
                &make(na, vec![])
            )
            .is_err(),
        "n/a without diff proof"
    );
    let mut na = base.clone();
    na["H002"] = serde_json::json!({"status": "n/a", "note": format!("inspected {input} diff no new code"), "evidence": input});
    f.core
        .check_review_evidence(
            &f.conversation,
            &turn.id,
            &f.task,
            &f.spec,
            &make(na, vec![]),
        )
        .unwrap();

    let mut uncited = base.clone();
    uncited["H003"] = serde_json::json!({"status": "ok", "note": "looked clean"});
    assert!(
        f.core
            .check_review_evidence(
                &f.conversation,
                &turn.id,
                &f.task,
                &f.spec,
                &make(uncited, vec![])
            )
            .is_err()
    );

    let mut blocked = base.clone();
    blocked["H004"] = serde_json::json!({"status": "blocked", "note": format!("inspected {input} diff H004 unreadable"), "evidence": input});
    let blocked_verdict = make(blocked, vec![]);
    f.core
        .check_review_evidence(
            &f.conversation,
            &turn.id,
            &f.task,
            &f.spec,
            &blocked_verdict,
        )
        .unwrap();
    let mut settled = blocked_verdict;
    crate::lean::tasks::settle(&mut settled, &obligations, false);
    assert!(!settled.approved, "blocked H004 must prevent approval");
    let _ = &mut base;
}

#[test]
fn hygiene_evidence_baseline_excludes_preexisting_untracked_whitespace() {
    let f = fixture();
    std::fs::write(f.worktree.join("user-notes.txt"), "already here \n").unwrap();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let rows = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "baseline", None)
        .unwrap();
    let paths = f
        .core
        .store
        .task_review_section_text(&rows[0].id, "paths", None)
        .unwrap();
    assert!(paths.contains("user-notes.txt"), "{paths}");
    assert!(paths.contains("origin=user-baseline"), "{paths}");
    let whitespace = f
        .core
        .store
        .task_review_section_text(&rows[0].id, "whitespace", None)
        .unwrap();
    assert!(
        whitespace.contains("preexisting_untracked_lines_excluded=1"),
        "{whitespace}"
    );
    assert!(!whitespace.contains("user-notes.txt:1:"), "{whitespace}");
}

#[test]
fn hygiene_evidence_remaining_reads_untracked_implementation_imports() {
    let mut f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 2 }\n",
    )
    .unwrap();
    pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let result = git::commit_all_with_message(&f.worktree, "feat: capture evidence").unwrap();
    f.task.result = Some(result.clone());
    f.core.store.update_task(&f.task).unwrap();
    post_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    std::fs::write(
        f.worktree.join("src/helper.rs"),
        "use std::fmt;\npub fn helper(value: &dyn fmt::Debug) -> String { format!(\"{value:?}\") }\n",
    )
    .unwrap();
    let turn = f
        .core
        .store
        .start_turn(
            &f.conversation,
            &format!("reviewer:{}", f.task.id),
            "fixture",
            0,
            Some(&f.task.plan_id),
        )
        .unwrap();
    let mut inputs = TurnInputs::default();
    remaining(
        &f.core,
        &f.task,
        &f.spec,
        &f.worktree,
        &turn.id,
        &mut inputs,
    )
    .unwrap();
    let rows = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "remaining", Some(&turn.id))
        .unwrap();
    let paths = f
        .core
        .store
        .task_review_section_text(&rows[0].id, "paths", None)
        .unwrap();
    assert!(paths.contains("src/helper.rs"), "{paths}");
    let imports = f
        .core
        .store
        .task_review_section_text(&rows[0].id, "imports", None)
        .unwrap();
    assert!(imports.contains("std::fmt"), "{imports}");
}

#[test]
fn hygiene_evidence_pre_commit_reuses_a_completed_commit_but_not_new_edits() {
    let f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 6 }\n",
    )
    .unwrap();
    pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let result =
        git::commit_all_with_message(&f.worktree, "feat: capture restart evidence").unwrap();
    // Simulate a restart after the commit but before task.result was persisted.
    pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 7 }\n",
    )
    .unwrap();
    let error = pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap_err();
    assert!(error.to_string().contains("stale"), "{error}");
    assert_eq!(git::head(&f.worktree).unwrap(), result);
}

#[test]
fn hygiene_evidence_existing_remaining_rejects_a_changed_tree() {
    let mut f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 4 }\n",
    )
    .unwrap();
    pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let result = git::commit_all_with_message(&f.worktree, "feat: capture retry evidence").unwrap();
    f.task.result = Some(result.clone());
    f.core.store.update_task(&f.task).unwrap();
    post_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let turn = f
        .core
        .store
        .start_turn(
            &f.conversation,
            &format!("reviewer:{}", f.task.id),
            "fixture-stale",
            0,
            Some(&f.task.plan_id),
        )
        .unwrap();
    let mut inputs = TurnInputs::default();
    remaining(
        &f.core,
        &f.task,
        &f.spec,
        &f.worktree,
        &turn.id,
        &mut inputs,
    )
    .unwrap();
    // Repeating an unchanged reviewer preparation reuses the immutable bundle.
    remaining(
        &f.core,
        &f.task,
        &f.spec,
        &f.worktree,
        &turn.id,
        &mut TurnInputs::default(),
    )
    .unwrap();
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 5 }\n",
    )
    .unwrap();
    let error = remaining(
        &f.core,
        &f.task,
        &f.spec,
        &f.worktree,
        &turn.id,
        &mut TurnInputs::default(),
    )
    .unwrap_err();
    assert!(error.to_string().contains("stale"), "{error}");
}

#[test]
fn hygiene_evidence_early_capture_does_not_require_future_result() {
    let f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let rows = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "baseline", None)
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].result.is_none());
    let manifest = f
        .core
        .store
        .content
        .read(&crate::lean::content::Reference {
            id: rows[0].content_id.clone(),
            bytes: rows[0].content_bytes,
        })
        .unwrap();
    assert!(manifest.contains("result=absent"), "{manifest}");
}

#[test]
fn hygiene_evidence_binary_and_whitespace_are_explicit() {
    let f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 2 } \n \n",
    )
    .unwrap();
    std::fs::write(f.worktree.join("src/blob.rs"), [0xff, 0, 0xfe, 0xfd]).unwrap();
    pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let rows = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "pre_commit", None)
        .unwrap();
    let capture = &rows[0];
    let paths = f
        .core
        .store
        .task_review_section_text(&capture.id, "paths", None)
        .unwrap();
    assert!(paths.contains("src/blob.rs"), "{paths}");
    assert!(paths.contains("binary=true"), "{paths}");
    let imports = f
        .core
        .store
        .task_review_section_text(&capture.id, "imports", None)
        .unwrap();
    assert!(imports.contains("binary:"), "{imports}");
    let whitespace = f
        .core
        .store
        .task_review_section_text(&capture.id, "whitespace", None)
        .unwrap();
    assert!(whitespace.contains("trailing=true"), "{whitespace}");
    assert!(whitespace.contains("binary:"), "{whitespace}");
}

#[test]
fn hygiene_evidence_overflow_is_recorded_as_blocked_not_truncated() {
    let f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    std::fs::write(
        f.worktree.join("large.txt"),
        "x".repeat(MAX_REVIEW_SECTION_BYTES + 128),
    )
    .unwrap();
    let error = pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap_err();
    assert!(error.to_string().contains("exceeds"), "{error}");
    let rows = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "pre_commit", None)
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, "blocked");
    let diff = f
        .core
        .store
        .task_review_section_text(&rows[0].id, "diff", None)
        .unwrap();
    assert!(diff.contains("overflow"), "{diff}");
    assert!(diff.contains("no prefix was accepted"), "{diff}");
    let imports = f
        .core
        .store
        .task_review_section_text(&rows[0].id, "imports", None)
        .unwrap();
    assert!(imports.contains("overflow"), "{imports}");
    assert!(
        !diff.contains(&"x".repeat(1024)),
        "overflow body was retained"
    );
}

#[test]
fn hygiene_evidence_non_utf8_output_is_not_lossy() {
    let f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    std::fs::write(f.worktree.join("src/non_utf8.rs"), [0xff, 0xfe, 0xfd]).unwrap();
    let error = pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap_err();
    assert!(error.to_string().contains("non-UTF-8"), "{error}");
    let rows = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "pre_commit", None)
        .unwrap();
    assert_eq!(rows[0].status, "blocked");
    let diff = f
        .core
        .store
        .task_review_section_text(&rows[0].id, "diff", None)
        .unwrap();
    assert!(diff.contains("non_utf8"), "{diff}");
}

#[test]
fn hygiene_evidence_missing_base_blocks_before_reconstructing() {
    let mut f = fixture();
    f.task.base = None;
    f.core.store.update_task(&f.task).unwrap();
    std::fs::write(f.worktree.join("user-edit.txt"), "preserve me\n").unwrap();
    let error = baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap_err();
    assert!(
        error.to_string().contains("missing recorded base"),
        "{error}"
    );
    let rows = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "baseline", None)
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, "blocked");
    assert!(rows[0].result.is_none());
}

#[test]
fn hygiene_evidence_rename_preserves_both_nul_delimited_paths() {
    let mut f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let status = std::process::Command::new("git")
        .arg("-C")
        .arg(&f.worktree)
        .args(["mv", "src/lib.rs", "src/renamed.rs"])
        .status()
        .unwrap();
    assert!(status.success());
    pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let rows = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "pre_commit", None)
        .unwrap();
    let paths = f
        .core
        .store
        .task_review_section_text(&rows[0].id, "paths", None)
        .unwrap();
    assert!(paths.contains("src/lib.rs"), "{paths}");
    assert!(paths.contains("src/renamed.rs"), "{paths}");
    assert!(paths.contains("status=R100"), "{paths}");
    assert!(paths.contains("side=old"), "{paths}");
    assert!(paths.contains("side=new"), "{paths}");
    assert!(!paths.contains("path=\"\""), "{paths}");
    let inventory = f
        .core
        .store
        .task_review_section_text(&rows[0].id, "inventory", None)
        .unwrap();
    assert!(inventory.contains("src/lib.rs"), "{inventory}");
    assert!(inventory.contains("src/renamed.rs"), "{inventory}");
    assert!(!inventory.contains("status=ol "), "{inventory}");

    let result =
        git::commit_all_with_message(&f.worktree, "feat: rename evidence fixture").unwrap();
    f.task.result = Some(result);
    f.core.store.update_task(&f.task).unwrap();
    post_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
}

#[test]
fn hygiene_evidence_copy_records_keep_old_and_new_sides() {
    let names = parse_name_status(b"C100\0src/old.rs\0src/new.rs\0").unwrap();
    assert_eq!(names.len(), 2);
    assert_eq!(names[0].side, "old");
    assert_eq!(names[1].side, "new");
    assert!(names.iter().all(|fact| fact.status == "C100"));
    let counts = parse_numstat(b"0\t0\t\0src/old.rs\0src/new.rs\0").unwrap();
    assert_eq!(counts.len(), 2);
    assert_eq!(counts[0].side, "old");
    assert_eq!(counts[1].side, "new");
    assert!(counts.iter().all(|fact| fact.added.as_deref() == Some("0")));
}

#[test]
fn hygiene_evidence_deleted_implementation_is_not_a_read_error() {
    let mut f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    std::fs::remove_file(f.worktree.join("src/lib.rs")).unwrap();
    pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let result =
        git::commit_all_with_message(&f.worktree, "feat: delete evidence fixture").unwrap();
    f.task.result = Some(result);
    f.core.store.update_task(&f.task).unwrap();
    post_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let rows = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "post_commit", None)
        .unwrap();
    let paths = f
        .core
        .store
        .task_review_section_text(&rows[0].id, "paths", None)
        .unwrap();
    assert!(paths.contains("status=D"), "{paths}");
    let imports = f
        .core
        .store
        .task_review_section_text(&rows[0].id, "imports", None)
        .unwrap();
    assert!(!imports.contains("error:"), "{imports}");
}

#[test]
fn hygiene_evidence_reviewer_retry_binds_independent_bundles() {
    let mut f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 3 }\n",
    )
    .unwrap();
    pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let result = git::commit_all_with_message(&f.worktree, "feat: capture retry evidence").unwrap();
    f.task.result = Some(result.clone());
    f.core.store.update_task(&f.task).unwrap();
    post_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();

    let mut turns = Vec::new();
    for _ in 0..2 {
        let turn = f
            .core
            .store
            .start_turn(
                &f.conversation,
                &format!("reviewer:{}", f.task.id),
                "fixture-retry",
                0,
                Some(&f.task.plan_id),
            )
            .unwrap();
        let mut inputs = TurnInputs::default();
        remaining(
            &f.core,
            &f.task,
            &f.spec,
            &f.worktree,
            &turn.id,
            &mut inputs,
        )
        .unwrap();
        let bundle = f
            .core
            .store
            .task_review_bundle_for_turn(&turn.id)
            .unwrap()
            .unwrap();
        assert_eq!(bundle.result, result);
        assert_eq!(bundle.reviewer_turn, turn.id);
        turns.push(turn.id);
    }
    let early = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "baseline", None)
        .unwrap();
    let bindings: i64 = f
        .core
        .store
        .db()
        .query_row(
            "SELECT count(*) FROM task_review_evidence_bundles WHERE capture_id=?1",
            [&early[0].id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        bindings, 2,
        "early capture must be shareable by exact turns"
    );
    let remaining: i64 = f
        .core
        .store
        .db()
        .query_row(
            "SELECT count(*) FROM task_review_evidence
             WHERE task_id=?1 AND kind='capture' AND phase='remaining'",
            [&f.task.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 2);
    for turn in turns {
        assert!(
            f.core
                .store
                .task_review_bundle_for_turn(&turn)
                .unwrap()
                .is_some()
        );
    }

    f.core
        .store
        .db()
        .execute(
            "DELETE FROM task_review_evidence_retention WHERE task_id=?1",
            [&f.task.id],
        )
        .unwrap();
    let removed = f
        .core
        .store
        .prune_obsolete_task_review_evidence(&f.task.id, 1)
        .unwrap();
    assert!(
        removed >= 5,
        "obsolete captures were not collected: {removed}"
    );
    let left: i64 = f
        .core
        .store
        .db()
        .query_row(
            "SELECT count(*) FROM task_review_evidence WHERE task_id=?1",
            [&f.task.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(left, 0, "obsolete manifests/sections remain");
}

#[test]
fn hygiene_evidence_retention_survives_generation_pruning() {
    let f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    f.core
        .store
        .retain_task_review_generation(&f.task.id, 0, "history-reference")
        .unwrap();
    let removed = f
        .core
        .store
        .prune_obsolete_task_review_evidence(&f.task.id, 1)
        .unwrap();
    assert_eq!(removed, 0);
    assert_eq!(
        f.core
            .store
            .task_review_capture_for_phase(&f.task.id, 0, 1, "baseline", None)
            .unwrap()
            .len(),
        1
    );
    f.core
        .store
        .db()
        .execute(
            "DELETE FROM task_review_evidence_retention WHERE task_id=?1 AND input_generation=0",
            [&f.task.id],
        )
        .unwrap();
    let removed = f
        .core
        .store
        .prune_obsolete_task_review_evidence(&f.task.id, 1)
        .unwrap();
    assert_eq!(removed, 1);
    assert!(
        f.core
            .store
            .task_review_capture_for_phase(&f.task.id, 0, 1, "baseline", None)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn hygiene_evidence_resumed_dirty_round_cannot_invent_baseline() {
    let mut f = fixture();
    f.task.round = 2;
    f.task.status = "working".into();
    f.task.report = Some("prior worker activity".into());
    f.core.store.update_task(&f.task).unwrap();
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 9 } \n",
    )
    .unwrap();
    let error = baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap_err();
    assert!(
        error.to_string().contains("missing baseline provenance"),
        "{error}"
    );
    let rows = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 2, "baseline", None)
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, "blocked");
    assert!(rows[0].result.is_none());
}

#[test]
fn hygiene_evidence_interrupted_turn_without_inputs_still_blocks_dirty_baseline() {
    let mut f = fixture();
    f.core
        .store
        .start_turn(
            &f.conversation,
            &format!("worker:{}", f.task.id),
            "fixture",
            0,
            Some(&f.task.plan_id),
        )
        .unwrap();
    f.task.report = None;
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 9 }\n",
    )
    .unwrap();
    let error = baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap_err();
    assert!(
        error.to_string().contains("missing baseline provenance"),
        "{error}"
    );
}

#[test]
fn hygiene_evidence_manual_baseline_carries_valid_earlier_provenance() {
    let mut f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let earlier = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "baseline", None)
        .unwrap();
    f.task.round = 2;
    f.task.result = None;
    f.core.store.update_task(&f.task).unwrap();
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 8 }\n",
    )
    .unwrap();
    manual_baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let carried = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 2, "baseline", None)
        .unwrap();
    assert_eq!(carried.len(), 1);
    assert!(carried[0].result.is_none());
    let mapping: (String, i64, i64) = f
        .core
        .store
        .db()
        .query_row(
            "SELECT source_capture_id,source_round,target_round FROM task_review_evidence_carry
             WHERE target_capture_id=?1",
            [&carried[0].id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(mapping, (earlier[0].id.clone(), 1, 2));
    let source_body = f
        .core
        .store
        .task_review_section_text(&earlier[0].id, "inventory", None)
        .unwrap();
    let carried_body = f
        .core
        .store
        .task_review_section_text(&carried[0].id, "inventory", None)
        .unwrap();
    assert_eq!(source_body, carried_body);
    let content_ids: (String, String) = f
        .core
        .store
        .db()
        .query_row(
            "SELECT
               (SELECT content_id FROM task_review_evidence WHERE parent_id=?1 AND label='inventory'),
               (SELECT content_id FROM task_review_evidence WHERE parent_id=?2 AND label='inventory')",
            rusqlite::params![earlier[0].id, carried[0].id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        content_ids.0, content_ids.1,
        "carry must share immutable bodies"
    );
    assert!(
        f.core
            .store
            .task_review_capture_for_phase(&f.task.id, 0, 2, "pre_commit", None)
            .unwrap()
            .is_empty(),
        "baseline carry alone must not start a manual snapshot"
    );
}

#[test]
fn hygiene_evidence_manual_baseline_without_provenance_blocks_dirty_recovery() {
    let mut f = fixture();
    f.task.round = 2;
    f.task.result = None;
    f.core.store.update_task(&f.task).unwrap();
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 8 }\n",
    )
    .unwrap();
    let error = manual_baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap_err();
    assert!(
        error.to_string().contains("missing manual baseline"),
        "{error}"
    );
    assert!(
        f.core
            .store
            .task_review_capture_for_phase(&f.task.id, 0, 2, "pre_commit", None)
            .unwrap()
            .is_empty(),
        "manual mutation must not start without current-round provenance"
    );
}

#[test]
fn hygiene_evidence_manual_baseline_rejects_changed_checkout_identity() {
    let mut f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    f.task.round = 2;
    f.task.result = None;
    f.core.store.update_task(&f.task).unwrap();
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 8 }\n",
    )
    .unwrap();
    git::commit_all(&f.worktree, git::CommitPurpose::TestFixture).unwrap();
    let error = manual_baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap_err();
    assert!(
        error.to_string().contains("checkout identity changed"),
        "{error}"
    );
    assert!(
        f.core
            .store
            .task_review_capture_for_phase(&f.task.id, 0, 2, "pre_commit", None)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn hygiene_evidence_tracked_baseline_lines_are_not_new_whitespace() {
    let f = fixture();
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 1 } \npub fn other() -> u32 { 2 }\n",
    )
    .unwrap();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let rows = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "baseline", None)
        .unwrap();
    let paths = f
        .core
        .store
        .task_review_section_text(&rows[0].id, "paths", None)
        .unwrap();
    assert!(paths.contains("src/lib.rs"), "{paths}");
    assert!(paths.contains("origin=user-baseline"), "{paths}");

    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 1 } \npub fn other() -> u32 { 3 }\n",
    )
    .unwrap();
    pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let rows = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "pre_commit", None)
        .unwrap();
    let whitespace = f
        .core
        .store
        .task_review_section_text(&rows[0].id, "whitespace", None)
        .unwrap();
    assert!(!whitespace.contains("src/lib.rs:1:"), "{whitespace}");
    assert!(
        whitespace.contains("preexisting_tracked_lines_excluded=1"),
        "{whitespace}"
    );
}

#[test]
fn hygiene_evidence_new_whitespace_on_baseline_file_is_still_reported() {
    let f = fixture();
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 1 } \n",
    )
    .unwrap();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    std::fs::write(
        f.worktree.join("src/lib.rs"),
        "pub fn value() -> u32 { 1 } \npub fn other() -> u32 { 2 } \n",
    )
    .unwrap();
    pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let rows = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "pre_commit", None)
        .unwrap();
    let whitespace = f
        .core
        .store
        .task_review_section_text(&rows[0].id, "whitespace", None)
        .unwrap();
    assert!(whitespace.contains("src/lib.rs:2:"), "{whitespace}");
}

#[test]
fn hygiene_evidence_scratch_and_delimiter_paths_keep_distinct_provenance() {
    let f = fixture();
    std::fs::write(
        f.worktree.join("user path_hex=notes.txt"),
        "already here \n",
    )
    .unwrap();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    std::fs::write(f.worktree.join("scratch.py"), "print('temporary')\n").unwrap();
    pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let rows = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "pre_commit", None)
        .unwrap();
    let paths = f
        .core
        .store
        .task_review_section_text(&rows[0].id, "paths", None)
        .unwrap();
    assert!(paths.contains("path=\"scratch.py\""), "{paths}");
    assert!(
        paths.contains("origin=task-created-scratch-candidate"),
        "{paths}"
    );
    assert!(
        paths.contains("path=\"user path_hex=notes.txt\""),
        "{paths}"
    );
    assert!(paths.contains("origin=user-baseline"), "{paths}");
    let whitespace = f
        .core
        .store
        .task_review_section_text(&rows[0].id, "whitespace", None)
        .unwrap();
    assert!(
        !whitespace.contains("user path_hex=notes.txt:1:"),
        "{whitespace}"
    );
}

#[test]
fn hygiene_evidence_reads_do_not_prevent_obsolete_gc() {
    let f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    pre_commit(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let rows = f
        .core
        .store
        .task_review_capture_for_phase(&f.task.id, 0, 1, "baseline", None)
        .unwrap();
    f.core
        .store
        .task_review_section_text(&rows[0].id, "inventory", None)
        .unwrap();
    let removed = f
        .core
        .store
        .prune_obsolete_task_review_evidence(&f.task.id, 1)
        .unwrap();
    assert!(
        removed >= 2,
        "obsolete captures were not collected: {removed}"
    );
    let left: i64 = f
        .core
        .store
        .db()
        .query_row(
            "SELECT count(*) FROM task_review_evidence WHERE task_id=?1",
            [&f.task.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(left, 0, "obsolete manifests/sections remain");
    let retained: i64 = f
        .core
        .store
        .db()
        .query_row(
            "SELECT count(*) FROM task_review_evidence_retention WHERE task_id=?1",
            [&f.task.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(retained, 0, "reads must not create retention rows");
}

#[test]
fn hygiene_evidence_carried_baselines_are_collected_with_their_source() {
    let mut f = fixture();
    baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    f.task.round = 2;
    f.core.store.update_task(&f.task).unwrap();
    manual_baseline(&f.core, &f.task, &f.spec, &f.worktree).unwrap();
    let removed = f
        .core
        .store
        .prune_obsolete_task_review_evidence(&f.task.id, 1)
        .unwrap();
    assert!(
        removed >= 2,
        "carried captures were not collected: {removed}"
    );
    for table in ["task_review_evidence", "task_review_evidence_carry"] {
        let left: i64 = f
            .core
            .store
            .db()
            .query_row(
                &format!("SELECT count(*) FROM {table} WHERE task_id=?1"),
                [&f.task.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(left, 0, "{table} retains obsolete rows");
    }
}

#[test]
fn hygiene_evidence_imports_propagate_blocking_path_states() {
    let f = fixture();
    for (status, reason) in [
        ("overflow", "overflow: import input too large"),
        ("denied_read", "denied-read: permission denied"),
    ] {
        let paths = error_section("paths", status, reason);
        let imports = imports_section(&f.worktree, None, &paths);
        assert_eq!(imports.status, status, "{imports:?}");
        assert!(imports.error.as_deref().unwrap().contains(reason));
        assert!(!imports.body.starts_with("empty:"), "{imports:?}");
    }
}
