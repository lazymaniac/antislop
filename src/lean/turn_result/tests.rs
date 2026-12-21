#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::tasks::TaskContract;
    use serde_json::json;

    fn task() -> TaskContract {
        serde_json::from_value(
            json!({"id":"local","title":"API","acceptance_criteria":[{"id":"C1","text":"The task goal is verified"}],"goal":"Define API","change_kind": "code", "kind":"implementation"}),
        )
        .unwrap()
    }

    #[test]
    fn a_reviewer_is_shown_the_recorded_selection() {
        let selection = Selection {
            user_summary: String::new(),
            alternatives: vec![],
            selected: "A".into(),
            ranking: vec!["B".into(), "A".into()],
            decisive_criterion: "Migration cost".into(),
            ranking_override: Some("The leading variant cannot ship this release".into()),
            rationale: "cheapest".into(),
        };
        let shown = report_with_deliverables("prose", Some(&selection));
        assert!(shown.starts_with("prose"));
        for expected in ["selected: A", "cheapest", "Migration cost", "cannot ship this release"] {
            assert!(shown.contains(expected), "{shown}");
        }
        assert_eq!(report_with_deliverables("prose", None), "prose");
        let compact = report_with_deliverables(&selection.rationale, Some(&selection));
        assert_eq!(compact.matches(&selection.rationale).count(), 1);
        assert!(!compact.contains("```json"));
        let evidence_report = format!("{}\n\nMCP execution evidence (read_evidence; immutable records):\n- test: evidence-id", selection.rationale);
        let shown = report_with_deliverables(&evidence_report, Some(&selection));
        assert_eq!(shown.matches(&selection.rationale).count(), 1);
        assert!(shown.contains("evidence-id"));
    }

    #[test]
    fn completion_requires_a_summary_and_the_worker_role() {
        let result: TurnResult =
            serde_json::from_value(json!({"type":"completed","summary":"API","report":"Defined","commit_message":"feat(api): define the public API"}))
                .unwrap();
        result.validate_task(&task(), false).unwrap();
        assert!(result.validate_task(&task(), true).is_err());
        let result: TurnResult =
            serde_json::from_value(json!({"type":"completed","summary":" ","report":"Defined","commit_message":"feat(api): define the public API"}))
                .unwrap();
        assert!(result.validate_task(&task(), false).is_err());
        assert!(serde_json::from_value::<TurnResult>(json!({"text":"done"})).is_err());
    }

    #[test]
    fn delivery_completion_requires_a_single_line_conventional_subject() {
        for subject in [
            "",
            "record task result",
            "chore: record task result\nfeat: another line",
            "unknown: change behavior",
            "feat:   ",
            "feat(api: add pagination cursor",
            "feat(api:): add pagination cursor",
            "feat(api)): add pagination cursor",
            "feat(api): add cursor\nsummary",
        ] {
            let result = task_tool_result(
                "complete",
                &json!({"summary":"Changed API","report":"Added cursor support","commit_message":subject}),
            )
            .unwrap();
            assert!(result.validate_task(&task(), false).is_err(), "accepted {subject:?}");
        }
        for subject in [
            "feat: add pagination cursor",
            "fix(parser): reject unterminated strings",
        ] {
            let result = task_tool_result(
                "complete",
                &json!({"summary":"Changed behavior","report":"Implemented the change","commit_message":subject}),
            )
            .unwrap();
            result.validate_task(&task(), false).unwrap();
            assert_eq!(subject.lines().count(), 1);
        }
    }

    #[test]
    fn completion_rejects_removed_output_fields() {
        assert!(serde_json::from_value::<TurnResult>(
            json!({"type":"completed","summary":"API","report":"Defined","outputs":{"api":"x"}}),
        ).is_err());
    }

    #[test]
    fn review_must_account_for_each_selected_local_risk() {
        let result: TurnResult = serde_json::from_value(
            json!({"type":"review","report":"Reviewed","verdict":{"approved":true,"findings":[]}}),
        )
        .unwrap();
        assert!(result.validate_task(&task(), true).is_err());
    }

    #[test]
    fn a_selection_names_one_of_its_distinct_alternatives() {
        let args = json!({"selected": "A", "ranking":["A","B"], "decisive_criterion":"Compatibility", "rationale": "Preserves contracts", "user_summary": "Reuse preserves behavior with less flexibility", "alternatives": [
            {"id": "A", "approach": "Reuse", "tradeoffs": "Less flexibility"},
            {"id": "B", "approach": "Replace", "tradeoffs": "Changes contracts"}]});
        let TurnResult::Completed {
            summary, selection, ..
        } = task_tool_result("select", &args).unwrap()
        else {
            panic!("a selection completes the task");
        };
        assert_eq!(summary, "Reuse preserves behavior with less flexibility");
        assert!(selection.is_some());
        let mut unknown = args.clone();
        unknown["selected"] = json!("C");
        assert!(task_tool_result("select", &unknown).is_err());
        let mut duplicate = args.clone();
        duplicate["alternatives"][1]["id"] = json!("A");
        assert!(task_tool_result("select", &duplicate).is_err());
        let mut single = args;
        single["alternatives"].as_array_mut().unwrap().pop();
        single["ranking"] = json!(["A"]);
        assert!(task_tool_result("select", &single).is_ok());
        single["alternatives"] = json!([]);
        assert!(task_tool_result("select", &single).is_err());
    }

    #[test]
    fn a_selection_rejects_unexplained_rank_overrides_and_incomplete_rankings() {
        let mut args = json!({"selected":"B","ranking":["A","B"],"decisive_criterion":"Blast radius",
            "rationale":"Keep changes local", "user_summary":"Keep changes local", "alternatives":[
                {"id":"A","approach":"Replace the route","tradeoffs":"Global change"},
                {"id":"B","approach":"Keep the route","tradeoffs":"Narrow change"}]});
        assert!(task_tool_result("select", &args).unwrap_err().to_string().contains("ranking_override"));
        args["ranking_override"] = json!("A scores better broadly, but only B preserves the public route.");
        let TurnResult::Completed { selection: Some(selection), .. } = task_tool_result("select", &args).unwrap() else { panic!("missing selection") };
        assert_eq!(selection.chosen().unwrap().id, "B");
        for invalid in [json!([]), json!(["A"]), json!(["A","A"]), json!(["A","C"]), json!(["B","A"])] {
            args["ranking"] = invalid;
            assert!(task_tool_result("select", &args).is_err());
        }
        args["ranking"] = json!(["A","B"]);
        args.as_object_mut().unwrap().remove("decisive_criterion");
        assert!(task_tool_result("select", &args).is_err());
    }

    #[test]
    fn selection_rejects_unknown_fields_at_each_level() {
        let current = json!({"alternatives":[{"id":"A","approach":"a","tradeoffs":"t"}],
            "selected":"A","rationale":"r"});
        let legacy = serde_json::from_value::<Selection>(current.clone()).unwrap();
        assert!(legacy.user_summary.is_empty() && legacy.ranking.is_empty());
        assert!(task_tool_result("select", &current).unwrap_err().to_string().contains("ranking"));
        let mut incomplete = current.clone();
        incomplete["ranking"] = json!(["A"]);
        incomplete["decisive_criterion"] = json!("Compatibility");
        assert!(task_tool_result("select", &incomplete).unwrap_err().to_string().contains("user_summary"));
        let mut outer = current.clone();
        outer["criteria"] = json!(["c"]);
        assert!(serde_json::from_value::<Selection>(outer).is_err());
        let mut nested = current;
        nested["alternatives"][0]["eligible"] = json!(true);
        assert!(serde_json::from_value::<Selection>(nested).is_err());
    }

    #[test]
    fn the_runtime_derives_the_verdict_and_stable_finding_ids() {
        let ok = json!({"status": "ok", "note": "checked"});
        let args = json!({"report": "Reviewed", "checks": {"goal": ok}, "findings": []});
        let TurnResult::Review { verdict, .. } = task_tool_result("review", &args).unwrap() else {
            panic!("a review");
        };
        assert!(verdict.approved);
        assert!(verdict.resolved.is_empty());
        let mut fixed = args.clone();
        fixed["resolved"] = json!(["goal:1234abcd"]);
        let TurnResult::Review { verdict, .. } = task_tool_result("review", &fixed).unwrap() else {
            panic!("a review");
        };
        assert_eq!(verdict.resolved, ["goal:1234abcd"]);
        let finding =
            json!({"check": "goal", "severity": "medium", "issue": "wrong", "where": "src/a.rs:1"});
        let mut blocked = args.clone();
        blocked["findings"] = json!([finding.clone(), finding]);
        let TurnResult::Review { verdict, .. } = task_tool_result("review", &blocked).unwrap()
        else {
            panic!("a review");
        };
        assert!(!verdict.approved);
        let ids: Vec<_> = verdict.findings.iter().map(|f| f["id"].clone()).collect();
        assert!(ids[0].as_str().unwrap().starts_with("goal:"));
        assert_ne!(ids[0], ids[1]);
        let again = task_tool_result("review", &blocked).unwrap();
        let TurnResult::Review { verdict: same, .. } = again else {
            panic!("a review")
        };
        assert_eq!(
            same.findings[0]["id"], ids[0],
            "the same finding keeps its id"
        );
        let mut open = args;
        open["checks"]["goal"] = json!({"status": "blocked", "note": "no data"});
        let TurnResult::Review { verdict, .. } = task_tool_result("review", &open).unwrap() else {
            panic!("a review");
        };
        assert!(!verdict.approved, "an unsettled check does not approve");
    }

    #[test]
    fn optional_options_advice_cannot_accidentally_create_a_blocking_check() {
        let mut spec = task();
        spec.kind = crate::config::WorkKind::Options;
        spec.change_kind = crate::lean::tasks::ChangeKind::None;
        let checks: serde_json::Map<String, serde_json::Value> = crate::lean::tasks::obligations(&spec)
            .into_iter().map(|(id, _)| (id, json!({"status":"ok","note":"Selection satisfies this obligation"}))).collect();
        let mut args = json!({"report":"Chosen approach is feasible; a regression test can confirm its premise.","checks":checks,"findings":[{"check":"goal","severity":"low","issue":"Optional test recommendation","where":"rationale"}]});
        let accepted = task_tool_result("review", &args).unwrap();
        accepted.validate_task(&spec, true).unwrap();
        assert!(matches!(accepted, TurnResult::Review { verdict, .. } if verdict.approved));
        args["checks"]["goal"]["status"] = json!("issue");
        let ambiguous = task_tool_result("review", &args).unwrap();
        assert!(ambiguous.validate_task(&spec, true).unwrap_err().to_string().contains("all low"));
        args["findings"][0]["severity"] = json!("high");
        args["findings"][0]["issue"] = json!("The selected option cannot preserve drafts");
        let failure = task_tool_result("review", &args).unwrap();
        failure.validate_task(&spec, true).unwrap();
        assert!(matches!(failure, TurnResult::Review { verdict, .. } if !verdict.approved));
    }

    #[test]
    fn the_runtime_names_a_question_by_its_content() {
        let args = json!({"context": "Scope decides the work.", "question": "Which scope?",
            "options": [{"label": "Small", "description": "Sooner"}, {"label": "Full"}]});
        let TurnResult::Question { question } = tool_result("ask_user", &args).unwrap() else {
            panic!("a question");
        };
        let TurnResult::Question { question: again } = tool_result("ask_user", &args).unwrap()
        else {
            panic!("a question");
        };
        assert_eq!(question.id, again.id, "the same question keeps its id");
        let mut other = args.clone();
        other["question"] = json!("Which other scope?");
        let TurnResult::Question { question: other } = tool_result("ask_user", &other).unwrap()
        else {
            panic!("a question");
        };
        assert_ne!(question.id, other.id);
        let mut single = args;
        single["options"].as_array_mut().unwrap().pop();
        assert!(tool_result("ask_user", &single).is_err());
    }

    #[test]
    fn a_plain_review_is_approved_unless_a_finding_blocks() {
        let low = json!({"severity": "low", "issue": "naming", "where": "t2"});
        let args = json!({"report": "Checked the plan", "findings": [low]});
        let TurnResult::Review { verdict, .. } = tool_result("review", &args).unwrap() else {
            panic!("a review");
        };
        assert!(verdict.approved && verdict.coverage.is_empty());
        assert!(
            verdict.findings[0]["id"]
                .as_str()
                .unwrap()
                .starts_with("finding:")
        );
        let mut blocked = args;
        blocked["findings"][0]["severity"] = json!("high");
        let encoded = tool_result("review", &blocked).unwrap().encode().unwrap();
        assert!(!TurnResult::review_verdict(&encoded).unwrap().approved);
        assert!(TurnResult::review_verdict("Plan review: approved.").is_none());
    }

    #[test]
    fn review_reports_survive_verdict_parsing_for_result_presentation() {
        let encoded = tool_result(
            "review",
            &json!({"report":"Scope: src/lib.rs. Verdict: no confirmed findings.","findings":[]}),
        )
        .unwrap()
        .encode()
        .unwrap();
        assert_eq!(
            TurnResult::parse_turn_review(&encoded).unwrap().0.as_str(),
            "Scope: src/lib.rs. Verdict: no confirmed findings."
        );
    }

    #[test]
    fn hygiene_coverage_requires_citations_and_blocks_unsettled_h_checks() {
        let spec = task();
        let obligations =
            crate::lean::tasks::task_review_obligations(&spec, "reviewer:local").unwrap();
        assert!(obligations.iter().any(|(id, _)| id == "H001"));
        let checks: serde_json::Map<String, serde_json::Value> = obligations
            .iter()
            .map(|(id, _)| {
                if id.starts_with('H') {
                    (
                        id.clone(),
                        json!({"status": "ok", "note": format!("inspected input-1 diff {id} src/lib.rs:1"), "evidence": "input-1"}),
                    )
                } else {
                    (id.clone(), json!({"status": "ok", "note": "checked"}))
                }
            })
            .collect();
        let valid = task_tool_result(
            "review",
            &json!({"report": "Reviewed", "checks": checks.clone(), "findings": []}),
        )
        .unwrap();
        valid
            .validate_task_with_obligations(&spec, true, &obligations)
            .unwrap();

        let mut missing = checks.clone();
        missing.remove("H001");
        let result = task_tool_result(
            "review",
            &json!({"report": "Reviewed", "checks": missing, "findings": []}),
        )
        .unwrap();
        assert!(result
            .validate_task_with_obligations(&spec, true, &obligations)
            .is_err());

        let mut unknown = checks.clone();
        unknown.insert("X9".into(), json!({"status": "ok", "note": "invented"}));
        let result = task_tool_result(
            "review",
            &json!({"report": "Reviewed", "checks": unknown, "findings": []}),
        )
        .unwrap();
        assert!(result
            .validate_task_with_obligations(&spec, true, &obligations)
            .is_err());

        let mut empty_note = checks.clone();
        empty_note["H002"] = json!({"status": "ok", "note": "", "evidence": "input-1"});
        // The tool itself refuses an empty note; either refusal is a rejection.
        assert!(task_tool_result(
            "review",
            &json!({"report": "Reviewed", "checks": empty_note, "findings": []}),
        )
        .is_err());

        let mut no_citation = checks.clone();
        no_citation["H003"] = json!({"status": "ok", "note": "looked clean"});
        let result = task_tool_result(
            "review",
            &json!({"report": "Reviewed", "checks": no_citation, "findings": []}),
        )
        .unwrap();
        assert!(result
            .validate_task_with_obligations(&spec, true, &obligations)
            .is_err());

        let mut invalid_na = checks.clone();
        invalid_na["H004"] =
            json!({"status": "n/a", "note": "input-1 checked", "evidence": "input-1"});
        let result = task_tool_result(
            "review",
            &json!({"report": "Reviewed", "checks": invalid_na, "findings": []}),
        )
        .unwrap();
        assert!(result
            .validate_task_with_obligations(&spec, true, &obligations)
            .is_err());

        let mut valid_na = checks.clone();
        valid_na["H004"] = json!({"status": "n/a", "note": "input-1 diff shows no new code", "evidence": "input-1"});
        let result = task_tool_result(
            "review",
            &json!({"report": "Reviewed", "checks": valid_na, "findings": []}),
        )
        .unwrap();
        result
            .validate_task_with_obligations(&spec, true, &obligations)
            .unwrap();

        let mut issue_no_finding = checks.clone();
        issue_no_finding["H001"] =
            json!({"status": "issue", "note": "input-1 diff src/lib.rs:2", "evidence": "input-1"});
        let result = task_tool_result(
            "review",
            &json!({"report": "Reviewed", "checks": issue_no_finding, "findings": []}),
        )
        .unwrap();
        assert!(result
            .validate_task_with_obligations(&spec, true, &obligations)
            .is_err());

        let mut issue = checks.clone();
        issue["H001"] =
            json!({"status": "issue", "note": "input-1 diff src/lib.rs:2", "evidence": "input-1"});
        let result = task_tool_result(
            "review",
            &json!({"report": "Reviewed", "checks": issue, "findings": [{"check": "H001", "severity": "high", "issue": "H001 unnecessary qualified import", "where": "src/lib.rs:2"}]}),
        )
        .unwrap();
        result
            .validate_task_with_obligations(&spec, true, &obligations)
            .unwrap();
        assert!(!matches!(result, TurnResult::Review { verdict, .. } if verdict.approved));

        let mut blocked = checks.clone();
        blocked["H002"] =
            json!({"status": "blocked", "note": "input-1 diff unreadable", "evidence": "input-1"});
        let result = task_tool_result(
            "review",
            &json!({"report": "Reviewed", "checks": blocked, "findings": []}),
        )
        .unwrap();
        result
            .validate_task_with_obligations(&spec, true, &obligations)
            .unwrap();
        assert!(!matches!(result, TurnResult::Review { verdict, .. } if verdict.approved));
    }

    #[test]
    fn an_answer_carries_the_comments_it_settled_and_a_plain_one_stays_text() {
        let plain = tool_result("finish_turn", &json!({"text": "Done"})).unwrap();
        assert_eq!(plain.encode().unwrap(), "Done");
        let settled = tool_result(
            "finish_turn",
            &json!({"text": "Revised", "addressed": [{"id": 3, "how": "split t1"}]}),
        )
        .unwrap();
        let decoded = TurnResult::decode(&settled.encode().unwrap());
        assert_eq!(decoded.addressed(), Some(&[3][..]));
        assert_eq!(decoded.text(), "Revised");
        assert!(tool_result("finish_turn", &json!({"text": " "})).is_err());
    }
}
