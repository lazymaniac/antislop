use super::*;

fn plan(output: &str, delivery: Option<&str>) -> Value {
    json!({"tasks":[{"id":"report","title":"Analysis report","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Deliver the report only","kind":"analysis","change_kind":"artifact","outputs":[output],"delivery":delivery}]})
}

#[test]
fn explicit_ignored_reports_are_valid_without_code_gates() {
    for output in [
        ".antislop/continuation-plan-review.md",
        ".antislop/reports/analysis.md",
        ".reports/analysis.md",
        "report.md",
        "results/uniswap-fee-gas-beneficiaries-20261101-v1/final-validation.json",
        "reports/audit.json",
        "artifacts/measurements.json",
        "report.json",
        "testdata/semantic_research/results.json",
        "results/next_economic_test_20261101/validation.log",
        ".antislop/reports/validation.log",
        ".antislop/reports/findings.json",
        ".antislop/config.toml",
        "dist/bundle.bin",
        "data/output.parquet",
        "src/report.md",
        "package.json",
    ] {
        let mut tasks = submitted(plan(output, Some("untracked"))).unwrap();
        for _ in 0..3 {
            tasks = with_options(with_required_agents(tasks));
            assert_eq!(tasks.len(), 1);
            validate(&tasks).unwrap();
        }
        assert_eq!(tasks[0].outputs, [output]);
        let worker = worker_turn_prompt("project", &tasks[0], None, "");
        let reviewer = reviewer_prompt(
            "project",
            &tasks[0],
            "Report",
            None,
            &crate::lean::risks::default_for_task(&tasks[0]),
        );
        assert!(worker.contains("Only declared artifact outputs reach the reviewer"));
        assert!(reviewer.contains(output));
        assert!(reviewer.contains("Inspect declared artifact outputs directly"));
    }
}

#[test]
fn artifact_paths_still_reject_traversal_metadata_and_runtime_internals() {
    for output in [
        "/tmp/report.md",
        "../report.md",
        ".antislop/../report.md",
        "./.antislop/report.md",
        ".antislop//report.md",
        ".git/report.md",
        ".GIT/report.md",
        "nested/.git/report.md",
        ".antislop/worktrees/report.md",
        ".antislop/sessions/report.md",
        ".antislop/content/report.md",
        ".ANTISLOP/WORKTREES/report.md",
        ".antislop/*.md",
        ".antislop/daemon.log",
        ".antislop/core.db",
    ] {
        assert!(
            submitted(plan(output, Some("untracked"))).is_err(),
            "{output}"
        );
    }
    let error = submitted(plan(".antislop/report.md", None))
        .unwrap_err()
        .to_string();
    assert!(error.contains("delivery=untracked"), "{error}");
}

/// Only the closure rule that the task can satisfy reaches its reviewer.
#[test]
fn reviewer_rules_match_whether_the_task_can_change_the_tree() {
    let task = |change_kind: &str, kind: &str| -> TaskContract {
        serde_json::from_value(json!({"id":"t","title":"Task","goal":"Work","kind":kind,"change_kind":change_kind,"acceptance_criteria":[{"id":"C1","text":"Verified"}]})).unwrap()
    };
    let rerun = "keep it open until the same scenario has new evidence showing it passes";
    let report = "once the updated report corrects the finding, list its id in `resolved`";
    let report_prompt = reviewer_prompt(
        "project",
        &task("none", "analysis"),
        "Report",
        None,
        &crate::lean::risks::default_for_task(&task("none", "analysis")),
    );
    assert!(
        report_prompt.contains(report) && !report_prompt.contains(rerun),
        "{report_prompt}"
    );
    let delivery_prompt = reviewer_prompt(
        "project",
        &task("code", "implementation"),
        "Report",
        None,
        &crate::lean::risks::default_for_task(&task("code", "implementation")),
    );
    assert!(
        delivery_prompt.contains(rerun) && !delivery_prompt.contains(report),
        "{delivery_prompt}"
    );
    // Resumed follow-up turns omit duplicated rule constants.
    for followup in [
        reviewer_followup(
            &task("none", "analysis"),
            "Report",
            None,
            &crate::lean::risks::default_for_task(&task("none", "analysis")),
        ),
        reviewer_followup(
            &task("code", "implementation"),
            "Report",
            None,
            &crate::lean::risks::default_for_task(&task("code", "implementation")),
        ),
    ] {
        assert!(
            !followup.contains(rerun) && !followup.contains(report),
            "{followup}"
        );
    }
}
