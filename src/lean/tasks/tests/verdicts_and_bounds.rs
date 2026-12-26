use super::*;

#[test]
fn a_reviewer_owes_the_goal_the_assigned_criteria_and_the_kind_catalog_only() {
    let mut task: TaskContract = serde_json::from_value(serde_json::json!({
        "id": "t1", "title": "Revenue", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "g", "change_kind": "none", "kind": "analysis",
        "reviewer": {"summary": "f"}}))
    .unwrap();
    task.acceptance_criteria = vec![AcceptanceCriterion {
        id: "C2".into(),
        text: "Assigned acceptance text".into(),
    }];
    let ids: Vec<String> = obligations_for(&task, crate::lean::risks::default_for_task(&task))
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    let catalog: Vec<String> = crate::lean::risks::default_for_kind(task.kind)
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert!(!catalog.is_empty());
    let mut expected = vec![GOAL_CHECK.to_owned(), "C2".to_owned()];
    expected.extend(catalog);
    assert_eq!(
        ids, expected,
        "no planner risks, common checks or checklist"
    );
}

#[test]
fn a_verdict_counts_only_with_every_obligation_accounted_for() {
    let task: TaskContract = serde_json::from_value(serde_json::json!({
        "id": "t1", "title": "Revenue", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "g", "change_kind": "none", "kind": "analysis"
    }))
    .unwrap();
    let obligations = obligations_for(&task, crate::lean::risks::default_for_task(&task));
    assert_eq!(obligations[0].0, GOAL_CHECK);
    let (first, second) = (&obligations[1], &obligations[2]);

    let mut skipped = verdict(true, json!([]));
    assert_eq!(unaccounted(&skipped, &obligations).len(), obligations.len());
    settle(&mut skipped, &obligations);
    assert!(!skipped.approved, "a skipped obligation never approves");

    let mut coverage = serde_json::Map::new();
    for (id, _) in &obligations {
        coverage.insert(
            id.clone(),
            serde_json::json!({"status": "ok", "note": "checked"}),
        );
    }
    coverage.insert(
        GOAL_CHECK.into(),
        serde_json::json!({"status": "n/a", "note": " "}),
    );
    let mut verdict = Verdict {
        resolved: Vec::new(),
        resolution_evidence: Default::default(),
        approved: true,
        findings: vec![],
        coverage,
    };
    let missing: Vec<&str> = unaccounted(&verdict, &obligations)
        .iter()
        .map(|(id, _)| id.as_str())
        .collect();
    assert_eq!(missing, [GOAL_CHECK], "n/a needs a reason");

    verdict.coverage[GOAL_CHECK] = serde_json::json!({"status": "N/A", "note": "no data"});
    verdict.coverage[&first.0] = serde_json::json!({"status": "issue", "note": "EUR + PLN"});
    verdict.coverage[&second.0] =
        serde_json::json!({"status": "blocked", "note": "no data to rerun"});
    settle(&mut verdict, &obligations);
    assert!(!verdict.approved);
    assert_eq!(
        findings_text(&verdict.findings),
        format!(
            "- check:{} [medium] {}: EUR + PLN ({})\n- check:{} [medium] could not be settled: {}: no data to rerun ({})",
            first.0, first.1, first.0, second.0, second.1, second.0
        )
    );
}

#[test]
fn a_verdict_counts_only_with_the_pinned_selection_accounted_for() {
    let task: TaskContract = serde_json::from_value(serde_json::json!({
        "id": "t1", "title": "Revenue", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "g", "change_kind": "none", "kind": "analysis"
    }))
    .unwrap();
    let pinned = vec![
        (
            "R9001".to_owned(),
            "Custom edited risk. How to check: inspect".to_owned(),
        ),
        (
            "R086".to_owned(),
            "Edited problem. How to check: edited detection".to_owned(),
        ),
    ];
    let obligations = obligations_for(&task, &pinned);
    assert_eq!(
        obligations
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        ["goal", "C1", "R9001", "R086"]
    );
    // A verdict covering only the shipped defaults leaves the pinned
    // custom and edited checks unaccounted.
    let mut coverage = serde_json::Map::new();
    for (id, _) in obligations_for(&task, crate::lean::risks::default_for_task(&task)) {
        coverage.insert(id, serde_json::json!({"status": "ok", "note": "checked"}));
    }
    let mut verdict = Verdict {
        resolved: Vec::new(),
        resolution_evidence: Default::default(),
        approved: true,
        findings: vec![],
        coverage,
    };
    assert_eq!(
        unaccounted(&verdict, &obligations)
            .iter()
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>(),
        // R086 is also a shipped default, so only the custom id is missing.
        ["R9001"]
    );
    settle(&mut verdict, &obligations);
    assert!(!verdict.approved);
    // Complete pinned coverage settles as before; unknown extra ids
    // are counted nowhere.
    let mut coverage = serde_json::Map::new();
    for (id, _) in &obligations {
        coverage.insert(
            id.clone(),
            serde_json::json!({"status": "ok", "note": "checked"}),
        );
    }
    coverage.insert(
        "R999".into(),
        serde_json::json!({"status": "ok", "note": "extra"}),
    );
    let mut verdict = Verdict {
        resolved: Vec::new(),
        resolution_evidence: Default::default(),
        approved: true,
        findings: vec![],
        coverage,
    };
    assert!(unaccounted(&verdict, &obligations).is_empty());
    settle(&mut verdict, &obligations);
    assert!(verdict.approved && verdict.findings.is_empty());
    // The prompt carries the pinned ids and edited text, not defaults.
    let prompt = reviewer_prompt("/p", &task, "report", None, &pinned);
    assert!(prompt.contains("R9001: Custom edited risk"), "{prompt}");
    assert!(prompt.contains("R086: Edited problem"), "{prompt}");
    assert!(!prompt.contains("- R001:"), "{prompt}");
    // An explicit empty pin composes only goal and authored criteria.
    let empty = obligations_for(&task, Vec::<(String, String)>::new());
    assert_eq!(
        empty.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
        ["goal", "C1"]
    );
}

#[test]
fn an_issue_on_any_obligation_rejects_a_read_only_report_too() {
    let task: TaskContract = serde_json::from_value(serde_json::json!({
        "id": "t1", "title": "Audit", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "g", "change_kind": "none", "kind": "analysis"
    }))
    .unwrap();
    let obligations = obligations_for(&task, crate::lean::risks::default_for_task(&task));
    let risk = obligations[1].0.clone();
    let coverage = |status: &str| {
        let mut map = serde_json::Map::new();
        for (id, _) in &obligations {
            map.insert(
                id.clone(),
                serde_json::json!({"status": "ok", "note": "checked"}),
            );
        }
        map.insert(
            risk.clone(),
            serde_json::json!({"status": status, "note": "open in code"}),
        );
        map
    };
    let mut verdict = Verdict {
        resolved: Vec::new(),
        resolution_evidence: Default::default(),
        approved: true,
        findings: vec![],
        coverage: coverage("issue"),
    };
    settle(&mut verdict, &obligations);
    assert!(!verdict.approved);
    assert_eq!(verdict.findings[0]["where"], risk.as_str());
    let mut clean = Verdict {
        resolved: Vec::new(),
        resolution_evidence: Default::default(),
        approved: true,
        findings: vec![],
        coverage: coverage("ok"),
    };
    settle(&mut clean, &obligations);
    assert!(clean.approved && clean.findings.is_empty());
}

#[test]
fn repeated_findings_are_recognised_despite_reworded_notes() {
    let round = |note: &str| {
        vec![serde_json::json!({
            "severity": "high",
            "issue": format!("Consent subset is approved: {note}"),
            "where": "mod.rs:1110"
        })]
    };
    assert_eq!(
        findings_key(&round("seen in v8")),
        findings_key(&round("still open in v9, checked again"))
    );
    assert_ne!(
        findings_key(&round("x")),
        findings_key(&[serde_json::json!({"severity": "low", "issue": "Other", "where": "a"})])
    );
}

#[test]
fn bound_cuts_on_graphemes_within_a_byte_budget() {
    assert_eq!(bound("short", 10), "short");
    assert_eq!(bound("abcd", 4), "abcd");
    // The budget is bytes, counted before the mark is appended: at 3
    // there is no room for a whole cluster beside the mark, so the
    // first whole cluster stands for the cut instead of splitting one.
    assert_eq!(bound("abcd", 3), "a");
    // A cut never splits a multi-byte character.
    let text = "abąćęł cńódź efżó";
    let cut = bound(text, 5);
    assert_eq!(cut, "ab…");
    assert!(cut.len() <= 5 && cut.is_char_boundary(cut.len()));
}

#[test]
fn bound_answers_zero_one_and_oversized_clusters_whole() {
    // limit 0 is empty: never a mark paid over the budget.
    assert_eq!(bound("abcd", 0), "");
    // limit 1 keeps the first whole cluster instead of all content lost.
    assert_eq!(bound("abcd", 1), "a");
    assert_eq!(bound("abcd", 2), "a");
    // A combining sequence is one cluster: kept whole, never split.
    let composed = "e\u{301}xtra";
    assert_eq!(bound(composed, 3), "e\u{301}");
    assert_eq!(bound(composed, 2), "");
    assert_eq!(bound(composed, 6), "e\u{301}…");
    // A ZWJ family is one oversized cluster: where it fits no more than
    // the limit holds, the mark alone says the cut happened.
    let family = "👨‍👩‍👧‍👦🚀rest";
    assert!(
        family.graphemes(true).next().unwrap().len() > 24,
        "the family is one oversized cluster"
    );
    assert_eq!(bound(family, 3), CUT_MARK.to_string());
    assert_eq!(bound(family, 2), "");
}

#[test]
fn bound_never_splits_a_cluster_and_always_fits_the_budget() {
    let text = "aé–—👨‍👩‍👧‍👦🚀ż\u{301}end";
    let clusters: Vec<&str> = text.graphemes(true).collect();
    for limit in 0..=text.len() + 2 {
        let (cut, was_cut) = bound_cut(text, limit);
        assert_eq!(was_cut, text.len() > limit, "limit {limit}: {cut:?}");
        assert!(cut.len() <= limit, "limit {limit}: {cut:?}");
        let body = cut.strip_suffix(CUT_MARK).unwrap_or(&cut);
        let shown: Vec<&str> = body.graphemes(true).collect();
        assert!(
            clusters.starts_with(&shown),
            "limit {limit}: {cut:?} is not whole leading clusters of the text"
        );
    }
}

#[test]
fn findings_render_as_text() {
    let findings = vec![json!({"issue": "Preserve Ctrl+O."})];
    assert_eq!(findings_text(&findings), "- Preserve Ctrl+O.");
}

fn verdict(approved: bool, findings: serde_json::Value) -> Verdict {
    Verdict {
        resolved: Vec::new(),
        resolution_evidence: Default::default(),
        approved,
        findings: serde_json::from_value(findings).unwrap(),
        coverage: serde_json::Map::new(),
    }
}

#[test]
fn a_reviewer_is_shown_its_earlier_blocking_findings_by_runtime_id() {
    let task: TaskContract = serde_json::from_value(serde_json::json!({
        "id": "w", "title": "Writer", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "Do it", "change_kind": "code", "kind": "implementation",
        "reviewer": {"summary": "f"}}))
    .unwrap();
    let earlier = vec![
        serde_json::json!({"id": "goal:aaaa1111", "check": "goal", "severity": "medium", "issue": "map omits a file", "where": "x"}),
        serde_json::json!({"id": "goal:low00000", "check": "goal", "severity": "low", "issue": "typo", "where": "y"}),
    ];
    let prompt = reviewer_turn_prompt(ReviewerTurnPrompt {
        project: "/p",
        task: &task,
        report: "report",
        changes: None,
        fresh: false,
        upstream: "",
        earlier: &earlier,
        selected_risks: &crate::lean::risks::default_for_task(&task),
    });
    assert!(prompt.contains("- goal:aaaa1111 [goal, medium] map omits a file"));
    assert!(!prompt.contains("goal:low00000"));
    assert!(
        prompt.contains(crate::lean::prompts::EARLIER_FINDINGS_HEADING),
        "the heading stays synchronized with the constant prepare_prompt deduplicates on"
    );
    assert!(prompt.contains("Put fixed IDs in `resolved`"));
    assert!(prompt.contains("`resolution_evidence` with the same scenario"));
    assert!(prompt.contains("`carry_findings` for reproduced IDs"));
    assert!(prompt.contains("report new defects as new findings"));
    let first = reviewer_turn_prompt(ReviewerTurnPrompt {
        project: "/p",
        task: &task,
        report: "report",
        changes: None,
        fresh: true,
        upstream: "",
        earlier: &[],
        selected_risks: &crate::lean::risks::default_for_task(&task),
    });
    assert!(!first.contains("Put fixed IDs in `resolved`"));
    assert!(first.contains("List all measured violations of any assigned bound"));
    assert!(first.contains("You are the independent Task Reviewer"));
}

#[test]
fn an_options_reviewer_leaves_the_writers_tests_and_validation_to_the_writer() {
    let options: TaskContract = serde_json::from_value(serde_json::json!({
        "id": "w-options", "title": "Options for W", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "g", "change_kind": "none", "kind": "options",
        "options_for": "w", "reviewer": {"summary": "f"}}))
    .unwrap();
    let writer: TaskContract = serde_json::from_value(serde_json::json!({
        "id": "w", "title": "W", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "g", "change_kind": "code", "kind": "implementation",
        "reviewer": {"summary": "f"}}))
    .unwrap();
    // The kind-specific binding lands in the fresh prompt; the resumed
    // follow-up keeps only the re-verification order, never a silent reopen.
    let fresh = reviewer_prompt(
        "/p",
        &options,
        "report",
        None,
        &crate::lean::risks::default_for_task(&options),
    );
    assert!(fresh.contains(SELECTION_REVIEW), "{fresh}");
    let resumed = reviewer_followup(
        &options,
        "report",
        None,
        &crate::lean::risks::default_for_task(&options),
    );
    assert!(resumed.contains("Re-verify earlier findings"), "{resumed}");
    assert!(!resumed.contains(SELECTION_REVIEW), "{resumed}");
    assert!(
        !reviewer_prompt(
            "/p",
            &writer,
            "report",
            None,
            &crate::lean::risks::default_for_task(&writer)
        )
        .contains(SELECTION_REVIEW)
    );
}

#[test]
fn code_review_workers_and_reviewers_are_read_only_and_validate_findings_independently() {
    let review: TaskContract = serde_json::from_value(serde_json::json!({
        "id":"review", "title":"Review scope", "goal":"Review the named diff and report findings.",
        "change_kind":"none", "kind":"analysis"
    }))
    .unwrap();
    let mut review = review;
    review.reviewer.summary = Some(CODE_REVIEW_REVIEWER_SUMMARY.into());
    let worker = worker_prompt("/p", &review);
    assert!(worker.contains("Read-only code-review task"));
    assert!(worker.contains("do not modify, create, delete, or commit project files"));
    // The worker carries the full report contract, not just the review scope.
    assert!(worker.contains("prioritized confirmed findings"));
    assert!(worker.contains("complete.report"));
    assert!(worker.contains("no confirmed findings is valid"));
    let fresh = reviewer_prompt(
        "/p",
        &review,
        "Scope and candidate findings",
        None,
        &crate::lean::risks::default_for_task(&review),
    );
    let resumed = reviewer_followup(
        &review,
        "Updated report",
        None,
        &crate::lean::risks::default_for_task(&review),
    );
    // The consolidated CODE_REVIEW_REVIEW appears exactly once; the separate
    // CODE_REVIEW_RULES duplicate is gone.
    assert_eq!(fresh.matches("Consolidate duplicates").count(), 1);
    assert!(
        fresh.contains("Independently validate every candidate finding"),
        "{fresh}"
    );
    assert!(
        fresh.contains("separate confirmed findings from unresolved questions"),
        "{fresh}"
    );
    assert!(
        fresh.contains("An empty confirmed-findings list is valid"),
        "{fresh}"
    );
    assert!(fresh.contains("Read-only code-review task"), "{fresh}");
    // The resumed follow-up carries no duplicated rule constants.
    assert!(!resumed.contains("Independently validate every candidate finding"));
    assert!(resumed.contains("Re-verify earlier findings"), "{resumed}");
}

#[test]
fn on_demand_review_keeps_task_local_criteria_and_preserves_the_reviewed_source() {
    let task: TaskContract = serde_json::from_value(json!({
        "id":"send", "title":"Send", "goal":"Reject incompatible images", "kind":"implementation", "change_kind":"code",
        "acceptance_criteria":[{"id":"C4","text":"After a provider error the draft text and usable attachments remain recoverable"}]
    })).unwrap();
    // An explicit selection: an edited shipped id and a new id, in
    // order, with every other shipped risk (including R022, the first
    // implementation risk) removed.
    let selected = vec![
        (
            "R022".to_owned(),
            "Edited duplication problem How to check: Edited detection".to_owned(),
        ),
        (
            "R900".to_owned(),
            "New problem How to check: New detection".to_owned(),
        ),
    ];
    let prompt = code_review_prompt("/p", &task, "base", Some("result"), &[], &selected);
    assert!(prompt.contains("goal: The goal is met: Reject incompatible images"));
    assert!(prompt.contains(
        "C4: After a provider error the draft text and usable attachments remain recoverable"
    ));
    assert!(prompt.contains("- R022: Edited duplication problem How to check: Edited detection"));
    assert!(prompt.contains("- R900: New problem How to check: New detection"));
    assert!(prompt.find("- R022:").unwrap() < prompt.find("- R900:").unwrap());
    assert!(!prompt.contains("R026"), "{prompt}");
    // An empty selection still retains the goal and authored criteria.
    let empty = code_review_prompt("/p", &task, "base", Some("result"), &[], &[]);
    assert!(empty.contains("goal: The goal is met: Reject incompatible images"));
    assert!(empty.contains(
        "C4: After a provider error the draft text and usable attachments remain recoverable"
    ));
    assert!(prompt.contains(READ_ONLY_REVIEW));
    assert!(prompt.contains("You are an independent Code Reviewer"));
    assert!(prompt.contains("`git diff base result`"));
    assert!(prompt.contains("An empty `findings` list is valid when no defects are found"));
    // 100% consistent with schema::plain_review(): no task-review fields the
    // plain schema refuses, and no ask/wait path this role does not have.
    assert!(!prompt.contains("reproduction"));
    assert!(!prompt.contains("carry_findings"));
    assert!(!prompt.contains("`ask`"));
    assert!(!prompt.contains("wait_for_answer"));
}

#[test]
fn code_review_final_audit_has_valid_empty_and_finding_report_requirements() {
    let prompt = final_scope_audit_prompt(
        "/p",
        "Review src/lib.rs",
        "No findings were proposed.",
        "",
        &mut Default::default(),
    );
    for required in [
        "exact reviewed scope",
        "overall verdict",
        "triggering condition",
        "supporting evidence",
        "unresolved questions",
        "checks and outcomes",
        "limitations and coverage gaps",
        "A valid review may have no confirmed findings",
        "do not modify files",
        // The report vs findings contract is explicit: confirmed code defects
        // belong in the report, findings only review-execution gaps.
        "Do NOT put confirmed defects of the reviewed code here",
        "ONLY gaps in conducting the requested review itself",
    ] {
        assert!(prompt.contains(required), "missing {required}: {prompt}");
    }
    // The misleading shared ending ("Keep the same `where` while a problem
    // stays open") and the generic OUTSIDE sentence are gone.
    for excluded in [
        "Keep the same `where`",
        "the independence of the review",
        "<<<",
    ] {
        assert!(
            !prompt.contains(excluded),
            "unexpected {excluded}: {prompt}"
        );
    }
}

#[test]
fn delivery_audit_prompt_has_three_sections_and_never_offers_the_reproduction_field() {
    let prompt = render_result_audit(
        "/p",
        "Deliver the request",
        "Results here",
        "",
        &mut Default::default(),
    );
    for required in [
        "You are the independent delivery auditor responsible for end-to-end integration and final verification",
        "Verify end-to-end integration across module boundaries",
        "do not modify, create, delete, or commit project files",
        "What to check:",
        "Missing or unusable inputs:",
        "What to return via `review`:",
        "read_plan_context",
        "read_task_contract",
        "read_dependency_result",
        "record_evidence",
    ] {
        assert!(prompt.contains(required), "missing {required}: {prompt}");
    }
    // The plain_review schema has no `reproduction` field and the prompt is
    // wrapped by TurnInputs blocks, so no delimiter or edit-ban repetition.
    for excluded in [
        "reproduction",
        "<<<",
        ">>>",
        "Review only:",
        "New messages:",
    ] {
        assert!(
            !prompt.contains(excluded),
            "unexpected {excluded}: {prompt}"
        );
    }
    assert_eq!(prompt.matches("do not modify").count(), 1, "{prompt}");
    // A re-audit injects exactly the one-line prior-audit handle.
    let reaudit = render_result_audit(
        "/p",
        "Deliver the request",
        "Results here",
        "Previous audit for this plan: read_audit audit_ref=audit:7. Verify whether earlier open findings are resolved on the current files; list only problems still open.\n\n",
        &mut Default::default(),
    );
    assert!(
        reaudit.contains("read_audit audit_ref=audit:7"),
        "{reaudit}"
    );
}

#[test]
fn no_plan_audit_prompt_names_no_plan_bound_tool() {
    let prompt = render_no_plan_audit("/p", "Audit this", &mut Default::default());
    for required in [
        "You are the independent auditor. No execution plan exists for this session",
        "do not modify, create, delete, or commit project files",
        "What to check:",
        "Missing or unusable inputs:",
        "What to return via `review`:",
    ] {
        assert!(prompt.contains(required), "missing {required}: {prompt}");
    }
    for excluded in [
        "read_plan_context",
        "read_task_contract",
        "read_dependency_result",
        "read_audit",
        "read_planning_result",
        "<<<",
    ] {
        assert!(
            !prompt.contains(excluded),
            "unexpected {excluded}: {prompt}"
        );
    }
}

#[test]
fn a_report_reviewer_checks_semantic_scope_and_disclosed_in_scope_gaps() {
    let audit: TaskContract = serde_json::from_value(serde_json::json!({
        "id": "audit", "title": "Audit", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "g", "change_kind": "none", "kind": "security_performance",
        "reviewer": {"summary": "f"}}))
    .unwrap();
    let fresh = reviewer_prompt(
        "/p",
        &audit,
        "report",
        None,
        &crate::lean::risks::default_for_task(&audit),
    );
    let resumed = reviewer_followup(
        &audit,
        "report",
        None,
        &crate::lean::risks::default_for_task(&audit),
    );
    assert!(fresh.contains(REPORT_REVIEW), "{fresh}");
    assert!(!fresh.contains(SELECTION_REVIEW), "{fresh}");
    assert!(resumed.contains("Re-verify earlier findings"), "{resumed}");
    assert!(!resumed.contains(SELECTION_REVIEW), "{resumed}");
}

#[test]
fn a_later_report_round_preserves_the_severity_of_new_in_scope_defects() {
    let audit: TaskContract = serde_json::from_value(serde_json::json!({
        "id": "audit", "title": "Audit", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal": "g", "change_kind": "none", "kind": "security_performance",
        "reviewer": {"summary": "f"}}))
    .unwrap();
    let earlier =
        [serde_json::json!({"id": "f1", "check": "R1", "severity": "medium", "issue": "x"})];
    let first = reviewer_turn_prompt(ReviewerTurnPrompt {
        project: "/p",
        task: &audit,
        report: "report",
        changes: None,
        fresh: true,
        upstream: "",
        earlier: &[],
        selected_risks: &crate::lean::risks::default_for_task(&audit),
    });
    assert!(
        first.contains("Keep new in-scope defects at their actual severity"),
        "{first}"
    );
    let later = reviewer_turn_prompt(ReviewerTurnPrompt {
        project: "/p",
        task: &audit,
        report: "report",
        changes: None,
        fresh: true,
        upstream: "",
        earlier: &earlier,
        selected_risks: &crate::lean::risks::default_for_task(&audit),
    });
    assert!(
        later.contains("Keep new in-scope defects at their actual severity"),
        "{later}"
    );
    let resumed = reviewer_turn_prompt(ReviewerTurnPrompt {
        project: "/p",
        task: &audit,
        report: "report",
        changes: None,
        fresh: false,
        upstream: "",
        earlier: &earlier,
        selected_risks: &crate::lean::risks::default_for_task(&audit),
    });
    assert!(resumed.contains("Re-verify earlier findings"), "{resumed}");
    let mut writer = audit.clone();
    writer.change_kind = crate::lean::tasks::ChangeKind::Code;
    let prompt = reviewer_turn_prompt(ReviewerTurnPrompt {
        project: "/p",
        task: &writer,
        report: "report",
        changes: None,
        fresh: true,
        upstream: "",
        earlier: &earlier,
        selected_risks: &crate::lean::risks::default_for_task(&writer),
    });
    assert!(
        prompt.contains("Keep new in-scope defects at their actual severity"),
        "{prompt}"
    );
}

#[test]
fn the_reviewer_prompt_shows_artifact_outputs_only_for_artifact_tasks() {
    let artifact: TaskContract = serde_json::from_value(serde_json::json!({
        "id": "docs", "title": "Docs", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}], "goal": "g", "change_kind": "artifact",
        "outputs": ["dist/report.md"], "delivery": "untracked", "kind": "writing",
        "reviewer": {"summary": "f"}}))
    .unwrap();
    let code: TaskContract = serde_json::from_value(serde_json::json!({
        "id": "t1", "title": "Code", "acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}], "goal": "g", "change_kind": "code", "kind": "implementation",
        "reviewer": {"summary": "f"}}))
    .unwrap();
    let prompt = reviewer_prompt(
        "/p",
        &artifact,
        "report",
        None,
        &crate::lean::risks::default_for_task(&artifact),
    );
    assert!(prompt.contains("Task: Docs (id: docs)"), "{prompt}");
    assert!(
        prompt.contains("Artifact outputs: dist/report.md"),
        "{prompt}"
    );
    assert!(
        prompt.contains(" Inspect declared artifact outputs directly."),
        "{prompt}"
    );
    let plain = reviewer_prompt(
        "/p",
        &code,
        "report",
        None,
        &crate::lean::risks::default_for_task(&code),
    );
    assert!(plain.contains("Task: Code (id: t1)"), "{plain}");
    assert!(!plain.contains("Artifact outputs"), "{plain}");
    assert!(
        !plain.contains("Inspect declared artifact outputs directly"),
        "{plain}"
    );
}

#[test]
fn the_reviewer_check_comments_arrive_as_one_untrusted_block() {
    let comments = crate::lean::tasks::check_comments_text(&[(
        "C1".to_owned(),
        "also verify the retry path".to_owned(),
    )]);
    assert!(
        comments.starts_with("User comments on your checks (address each in that check's `note`):"),
        "{comments}"
    );
    assert!(
        comments.contains("BEGIN ANTISLOP_REFERENCE_DATA"),
        "{comments}"
    );
    assert!(
        comments.contains("- on C1: also verify the retry path"),
        "{comments}"
    );
    assert!(
        crate::lean::tasks::check_comments_text(&[]).is_empty(),
        "no comments produce no block"
    );
}
