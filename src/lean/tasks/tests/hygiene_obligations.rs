use super::*;

fn code_task(id: &str) -> TaskContract {
    serde_json::from_value(serde_json::json!({
        "id": id, "title": "T", "acceptance_criteria": [{"id": "C1", "text": "The task goal is verified"}],
        "goal": "g", "change_kind": "code", "kind": "implementation",
        "reviewer": {"summary": "f"}
    }))
    .unwrap()
}

fn ids(obligations: &[(String, String)]) -> Vec<&str> {
    obligations.iter().map(|(id, _)| id.as_str()).collect()
}

fn covered(task: &TaskContract, role: &str) -> Verdict {
    let obligations = task_review_obligations(task, role).unwrap();
    let coverage = obligations
        .iter()
        .map(|(id, _)| {
            (
                id.clone(),
                serde_json::json!({"status": "ok", "note": format!("inspected {id}")}),
            )
        })
        .collect();
    Verdict {
        resolved: Vec::new(),
        resolution_evidence: Default::default(),
        approved: true,
        findings: vec![],
        coverage,
    }
}

#[test]
fn independent_code_review_appends_h001_to_h004_exactly_once_after_authored_checks() {
    let task = code_task("t1");
    let authored_obligations = obligations(&task);
    let authored: Vec<String> = authored_obligations
        .iter()
        .map(|(id, _)| id.clone())
        .collect();
    let reviewed = task_review_obligations(&task, "reviewer:t1").unwrap();
    let mut expected = authored.clone();
    expected.extend([
        "H001".to_owned(),
        "H002".to_owned(),
        "H003".to_owned(),
        "H004".to_owned(),
    ]);
    assert_eq!(
        reviewed
            .iter()
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>(),
        expected
    );
    assert!(task_review_applies(&task, "reviewer:t1"));
    assert!(reviewer_prompt("/p", &task, "report", None).contains("H001"));
    assert!(reviewer_prompt("/p", &task, "report", None).contains("H004"));
    assert!(reviewer_followup(&task, "report", None).contains("H002"));
    // The plain, user-requested review keeps the authored list only.
    assert!(!code_review_prompt("/p", &task, "base", Some("result"), &[]).contains("H001"));
}

#[test]
fn hygiene_checks_skip_options_report_only_batch_non_code_and_other_review_roles() {
    let base = code_task("t1");
    assert!(!task_review_applies(&base, "code-review:t1"));
    assert!(!task_review_applies(&base, "auditor"));
    assert!(!task_review_applies(&base, "plan-reviewer"));
    assert!(!task_review_applies(&base, "worker:t1"));

    let mut options = code_task("t1");
    options.kind = crate::config::WorkKind::Options;
    assert!(!task_review_applies(&options, "reviewer:t1"));

    let mut owned = code_task("t1");
    owned.options_for = Some("t1-options".into());
    assert!(!task_review_applies(&owned, "reviewer:t1"));

    let mut dependent = code_task("t1");
    dependent.depends_on = vec!["t1-options".into()];
    assert!(!task_review_applies(&dependent, "reviewer:t1"));
    let mut suffixed = code_task("t1");
    suffixed.depends_on = vec!["t1-options-2".into()];
    assert!(!task_review_applies(&suffixed, "reviewer:t1"));

    let mut report_only = code_task("t1");
    report_only.reviewer.summary = Some(crate::lean::tasks::CODE_REVIEW_REVIEWER_SUMMARY.into());
    assert!(!task_review_applies(&report_only, "reviewer:t1"));

    let mut batch = code_task("t1");
    batch.integration_batch = true;
    assert!(!task_review_applies(&batch, "reviewer:t1"));

    let mut non_code = code_task("t1");
    non_code.change_kind = ChangeKind::None;
    assert!(!task_review_applies(&non_code, "reviewer:t1"));

    for task in [
        &options,
        &owned,
        &dependent,
        &suffixed,
        &report_only,
        &batch,
        &non_code,
    ] {
        let reviewed = task_review_obligations(task, "reviewer:t1").unwrap();
        let authored = obligations(task);
        assert_eq!(ids(&reviewed), ids(&authored));
    }
}

#[test]
fn authored_hygiene_ids_are_reserved() {
    let mut task = code_task("t1");
    task.acceptance_criteria.push(AcceptanceCriterion {
        id: "H002".into(),
        text: "Authored whitespace check".into(),
    });
    assert!(task_review_obligations(&task, "reviewer:t1").is_err());
    assert!(validate(&[task]).is_err());
}

#[test]
fn settlement_accepts_clean_hygiene_and_rejects_an_h_issue_without_a_blocking_finding() {
    let task = code_task("t1");
    let mut clean = covered(&task, "reviewer:t1");
    let obligations = task_review_obligations(&task, "reviewer:t1").unwrap();
    settle(&mut clean, &obligations, false);
    assert!(clean.approved, "{:?}", clean.findings);

    let mut issue = covered(&task, "reviewer:t1");
    issue.coverage["H002"] = serde_json::json!({
        "status": "issue",
        "note": "src/lean/tasks/validation.rs:12 added a trailing tab on a changed line"
    });
    issue.findings.push(serde_json::json!({
        "check": "H002", "severity": "high",
        "issue": "H002: added line in src/lean/tasks/validation.rs:12 ends with a tab",
        "where": "src/lean/tasks/validation.rs:12"
    }));
    settle(&mut issue, &obligations, false);
    assert!(!issue.approved);

    let mut missing = covered(&task, "reviewer:t1");
    missing.coverage.remove("H003");
    settle(&mut missing, &obligations, false);
    assert!(!missing.approved, "a missing H entry never approves");
    assert!(missing.findings.iter().any(|finding| {
        finding["issue"]
            .as_str()
            .unwrap_or_default()
            .contains("H003")
    }));
}

/// A verdict whose hygiene notes name the concrete inspected evidence for
/// each check, including the allowed exceptions: a genuine name conflict
/// (H001), binary-only/pre-existing whitespace (H002), intentional files
/// (H003), and self-explanatory new code (H004).
fn clean_with_exceptions(task: &TaskContract, role: &str) -> Verdict {
    let mut verdict = covered(task, role);
    verdict.coverage["H001"] = serde_json::json!({"status": "ok", "note":
        "src/lib.rs:7 uses crate::other::Value only where the local Value type conflicts; other imports are plain"});
    verdict.coverage["H002"] = serde_json::json!({"status": "ok", "note":
        "added text lines clean; the only trailing whitespace is on a pre-existing line and in assets/logo.bin (binary)"});
    verdict.coverage["H003"] = serde_json::json!({"status": "ok", "note":
        "no scratch files in the commit or checkout; tests/fixtures/sample.json and src/lib.rs are intentional"});
    verdict.coverage["H004"] = serde_json::json!({"status": "ok", "note":
        "new parse_value reads from its names and structure alone; no explanatory comments added or needed"});
    verdict
}

#[test]
fn settlement_accepts_concrete_clean_and_exception_hygiene_coverage() {
    let task = code_task("t1");
    let obligations = task_review_obligations(&task, "reviewer:t1").unwrap();
    let mut clean = clean_with_exceptions(&task, "reviewer:t1");
    settle(&mut clean, &obligations, false);
    assert!(
        clean.approved,
        "clean/exception coverage must approve: {:?}",
        clean.findings
    );
}

#[test]
fn settlement_rejects_each_hygiene_violation_with_a_linked_location() {
    let task = code_task("t1");
    let obligations = task_review_obligations(&task, "reviewer:t1").unwrap();
    let violations: [(&str, &str, &str, &str); 4] = [
        (
            "H001",
            "src/lib.rs:12",
            "added an unnecessary fully qualified import crate::other::Value where Value is already in scope",
            "src/lib.rs:12",
        ),
        (
            "H002",
            "src/lib.rs:4",
            "added a line ending with a trailing space",
            "src/lib.rs:4",
        ),
        (
            "H003",
            "debug-scratch.rs",
            "left task-created scratch file debug-scratch.rs in the worker checkout",
            "debug-scratch.rs",
        ),
        (
            "H004",
            "src/lib.rs:20",
            "new parse_value only makes sense with its explanatory comment; the code itself is not self-explanatory",
            "src/lib.rs:20",
        ),
    ];
    for (id, where_, issue, note_where) in violations {
        let mut verdict = clean_with_exceptions(&task, "reviewer:t1");
        verdict.coverage[id] = serde_json::json!({"status": "issue", "note": format!("{id}: {issue} at {note_where}")});
        verdict.findings.push(serde_json::json!({
            "id": format!("finding-{id}"), "check": id, "severity": "high",
            "issue": format!("{id}: {issue}"), "where": where_
        }));
        settle(&mut verdict, &obligations, false);
        assert!(!verdict.approved, "{id} violation must not approve");
        assert!(
            verdict
                .findings
                .iter()
                .any(|finding| finding["check"] == id),
            "{id} finding must be retained"
        );
    }
}

#[test]
fn settlement_accepts_a_reasoned_na_and_rejects_an_empty_one() {
    let task = code_task("t1");
    let obligations = task_review_obligations(&task, "reviewer:t1").unwrap();
    let mut na = clean_with_exceptions(&task, "reviewer:t1");
    na.coverage["H002"] = serde_json::json!({"status": "n/a", "note": "change touches only the binary assets/logo.bin; no text lines were added"});
    settle(&mut na, &obligations, false);
    assert!(na.approved, "reasoned n/a must approve: {:?}", na.findings);
    let mut empty_na = clean_with_exceptions(&task, "reviewer:t1");
    empty_na.coverage["H003"] = serde_json::json!({"status": "n/a", "note": "  "});
    settle(&mut empty_na, &obligations, false);
    assert!(!empty_na.approved, "empty n/a note leaves H003 unaccounted");
}

#[test]
fn settlement_rejects_blocked_and_empty_note_hygiene_coverage() {
    let task = code_task("t1");
    let obligations = task_review_obligations(&task, "reviewer:t1").unwrap();
    let mut blocked = covered(&task, "reviewer:t1");
    blocked.coverage["H001"] = serde_json::json!({
        "status": "blocked",
        "note": "could not inspect the worker checkout"
    });
    settle(&mut blocked, &obligations, false);
    assert!(!blocked.approved);

    let mut empty = covered(&task, "reviewer:t1");
    empty.coverage["H004"] = serde_json::json!({"status": "ok", "note": " "});
    settle(&mut empty, &obligations, false);
    assert!(!empty.approved, "an empty note leaves H004 unaccounted");
}
