use super::*;
use serde_json::json;

fn code_task() -> TaskContract {
    serde_json::from_value(json!({
        "id": "t1",
        "title": "Write code",
        "goal": "Implement the requested behavior",
        "kind": "implementation",
        "change_kind": "code",
        "acceptance_criteria": [{"id": "C1", "text": "The behavior is verified"}],
    }))
    .unwrap()
}

fn obligation_ids(obligations: &[(String, String)]) -> Vec<&str> {
    obligations.iter().map(|(id, _)| id.as_str()).collect()
}

fn assert_authored_only(task: &TaskContract, role: &str) {
    assert_eq!(
        task_review_obligations(task, role).unwrap(),
        obligations(task),
        "role {role} must not acquire hygiene obligations"
    );
}

fn hygiene() -> Vec<(String, String)> {
    let task = code_task();
    let authored_len = obligations(&task).len();
    let mut reviewed = task_review_obligations(&task, "reviewer:t1").unwrap();
    reviewed.split_off(authored_len)
}

#[test]
fn task_review_obligations_preserve_order_and_state_the_complete_contract() {
    let task = code_task();
    let authored = obligations(&task);
    let reviewed = task_review_obligations(&task, "reviewer:t1").unwrap();

    assert_eq!(&reviewed[..authored.len()], authored.as_slice());
    assert_eq!(reviewed.len(), authored.len() + 4);
    assert_eq!(
        obligation_ids(&reviewed[authored.len()..]),
        ["H001", "H002", "H003", "H004"]
    );

    let hygiene = &reviewed[authored.len()..];
    for required in [
        "minimal imports",
        "actual imports/diff",
        "unnecessary fully qualified imports",
        "real naming conflict or ambiguity",
        "style-only qualified import",
        "preserving existing style",
        "avoiding unrelated import rewrites",
        "do not excuse",
    ] {
        assert!(hygiene[0].1.contains(required), "H001 lacks {required:?}");
    }
    for required in [
        "clean whitespace",
        "added/changed text lines",
        "spaces/tabs on otherwise empty lines",
        "trailing spaces/tabs",
        "binary files",
        "unrelated pre-existing violations",
    ] {
        assert!(hygiene[1].1.contains(required), "H002 lacks {required:?}");
    }
    for required in [
        "cleanup",
        "task-created scratch/helper artifacts",
        "one-off scripts",
        "temporary files",
        "logs",
        "caches",
        "delivered commit",
        "worker worktree",
        "intentional source",
        "tests",
        "fixtures",
        "declared outputs",
        "required project files",
        "user/baseline files",
    ] {
        assert!(hygiene[2].1.contains(required), "H003 lacks {required:?}");
    }
    for required in [
        "clarity/comments",
        "self-explanatory",
        "must not depend on comments",
        "do not add or require explanatory comments",
        "do not delete unrelated existing comments",
    ] {
        assert!(hygiene[3].1.contains(required), "H004 lacks {required:?}");
    }

    for (id, text) in hygiene {
        for required in [
            "every H status",
            "nonempty evidence-backed note/citation",
            "runtime bundle",
            "diff/range",
            "file:line/path",
            "review-input ID",
            "evidence ID",
            "missing, unreadable, or stale evidence is `blocked`",
            "status `issue`",
            "H-linked blocking finding",
            "file/location",
            "prevents approval",
        ] {
            assert!(text.contains(required), "{id} lacks {required:?}");
        }
    }
}

#[test]
fn task_review_obligations_applicability_is_limited_to_independent_code_reviews() {
    let base = code_task();
    assert!(task_review_applies(&base, "reviewer:t1"));

    for role in [
        "worker:t1",
        "reviewer:other",
        "plan-reviewer",
        "auditor",
        "code-review",
        "code-review:t1",
    ] {
        assert!(!task_review_applies(&base, role), "role {role}");
        assert_authored_only(&base, role);
    }

    let mut integration = base.clone();
    integration.integration_batch = true;
    assert_authored_only(&integration, "reviewer:t1");

    let mut report_only = base.clone();
    report_only.reviewer.summary = Some(CODE_REVIEW_REVIEWER_SUMMARY.into());
    assert_authored_only(&report_only, "reviewer:t1");

    for change_kind in [ChangeKind::None, ChangeKind::Artifact] {
        let mut task = base.clone();
        task.change_kind = change_kind;
        assert_authored_only(&task, "reviewer:t1");
    }

    let mut selection = base.clone();
    selection.kind = WorkKind::Options;
    selection.change_kind = ChangeKind::None;
    selection.options_for = Some("t1".into());
    assert_authored_only(&selection, "reviewer:t1");

    let mut options_code = base.clone();
    options_code.kind = WorkKind::Options;
    // Isolate the WorkKind::Options exclusion from options_for and dependencies.
    assert_authored_only(&options_code, "reviewer:t1");

    for dependency in ["t1-options", "t1-options-2"] {
        let mut dependent = base.clone();
        dependent.depends_on = vec![dependency.into()];
        assert!(!task_review_applies(&dependent, "reviewer:t1"));
        assert_authored_only(&dependent, "reviewer:t1");
        // The existing binding still identifies this as OPTIONS_REVIEW; the
        // new constructor deliberately does not add hygiene checks to it.
        assert!(reviewer_prompt("/p", &dependent, "report", None).contains(OPTIONS_REVIEW));
    }

    let mut options_dependent = base.clone();
    options_dependent.options_for = Some("t1-options".into());
    assert_authored_only(&options_dependent, "reviewer:t1");
}

#[test]
fn reserved_hygiene_rejects_new_authored_acceptance_criterion_ids() {
    for id in HYGIENE_OBLIGATION_IDS {
        let plan = json!({"tasks": [{
            "id": "t1",
            "title": "Write code",
            "goal": "Implement the requested behavior",
            "kind": "implementation",
            "change_kind": "code",
            "acceptance_criteria": [{"id": id, "text": "Authored collision"}],
        }]});
        let error = super::submitted(plan).unwrap_err();
        let message = error.to_string();
        assert!(message.contains(id), "{message}");
        assert!(message.contains("reserved"), "{message}");
    }
}

fn assert_legacy_collision_blocked(task: &TaskContract, role: &str, id: &str) {
    let result = task_review_obligations(task, role);
    let message = result.as_ref().unwrap_err().to_string();
    assert!(message.contains(id), "{message}");
    assert!(message.contains("contract revision"), "{message}");
    assert!(message.contains("blocked"), "{message}");
    // Model the future consumer's safe path: an error prevents both a
    // duplicate coverage insertion and an approved verdict. No admission
    // wiring is added by this task; t4 adds the runtime approval guard.
    let verdict = result.map(|items| {
        let mut coverage = serde_json::Map::new();
        for (obligation_id, _) in items {
            let previous = coverage.insert(
                obligation_id.clone(),
                json!({"status": "ok", "note": "runtime bundle evidence-1"}),
            );
            assert!(previous.is_none(), "duplicate coverage key {obligation_id}");
        }
        Verdict {
            approved: true,
            findings: vec![],
            coverage,
            resolved: vec![],
            resolution_evidence: Default::default(),
        }
    });
    assert!(
        verdict.is_err(),
        "legacy collision {id} yielded a verdict for role {role}"
    );
}

fn assert_legacy_collision_blocked_for_roles(task: &TaskContract, id: &str) {
    for role in [
        "reviewer:t1",
        "worker:t1",
        "reviewer:other",
        "plan-reviewer",
        "auditor",
        "code-review",
        "code-review:t1",
    ] {
        assert_legacy_collision_blocked(task, role, id);
    }
}

#[test]
fn reserved_hygiene_legacy_collisions_fail_closed_before_a_verdict_can_be_built() {
    for id in HYGIENE_OBLIGATION_IDS {
        let mut task = code_task();
        task.acceptance_criteria.push(AcceptanceCriterion {
            id: id.into(),
            text: "Legacy authored collision".into(),
        });
        assert_legacy_collision_blocked_for_roles(&task, id);

        let mut integration = task.clone();
        integration.integration_batch = true;
        assert_legacy_collision_blocked_for_roles(&integration, id);

        let mut report_only = task.clone();
        report_only.reviewer.summary = Some(CODE_REVIEW_REVIEWER_SUMMARY.into());
        assert_legacy_collision_blocked_for_roles(&report_only, id);

        let mut options = task.clone();
        options.kind = WorkKind::Options;
        options.change_kind = ChangeKind::None;
        options.options_for = Some("t1".into());
        assert_legacy_collision_blocked_for_roles(&options, id);

        let mut options_selected = task.clone();
        options_selected.options_for = Some("t1-options".into());
        assert_legacy_collision_blocked_for_roles(&options_selected, id);

        let mut options_dependent = task.clone();
        options_dependent.depends_on = vec!["t1-options".into()];
        assert_legacy_collision_blocked_for_roles(&options_dependent, id);
    }
}

#[test]
fn reserved_hygiene_h001_allows_only_a_genuine_name_conflict() {
    let text = &hygiene()[0].1;
    assert!(text.contains("allow one only for a real naming conflict or ambiguity"));
    assert!(text.contains("style-only qualified import"));
    assert!(text.contains("preserving existing style"));
    assert!(text.contains("avoiding unrelated import rewrites"));
    assert!(text.contains("do not excuse"));
}

#[test]
fn hygiene_obligations_appear_in_initial_and_followup_reviewer_prompts_only() {
    let task = code_task();
    for prompt in [
        reviewer_prompt("/p", &task, "report", None),
        reviewer_followup(&task, "updated report", None),
        reviewer_turn_prompt("/p", &task, "report", None, true, "", &[]),
        reviewer_turn_prompt("/p", &task, "report", None, false, "", &[]),
    ] {
        for id in HYGIENE_OBLIGATION_IDS {
            assert!(
                prompt.contains(&format!("- {id}: ")),
                "{id} missing from prompt"
            );
        }
    }
    let mut options = code_task();
    options.kind = WorkKind::Options;
    for prompt in [
        reviewer_prompt("/p", &options, "report", None),
        reviewer_followup(&options, "report", None),
    ] {
        assert!(!prompt.contains("- H001:"), "options review gained hygiene");
    }
    let mut report_only = code_task();
    report_only.reviewer.summary = Some(CODE_REVIEW_REVIEWER_SUMMARY.into());
    assert!(!reviewer_prompt("/p", &report_only, "report", None).contains("- H001:"));
    let mut non_code = code_task();
    non_code.change_kind = ChangeKind::None;
    assert!(!reviewer_prompt("/p", &non_code, "report", None).contains("- H001:"));
    // Plain code-review keeps authored obligations only.
    assert!(!code_review_prompt("/p", &task, "base", None, &[]).contains("- H001:"));
}

#[test]
fn reserved_hygiene_leaves_authored_and_commit_message_validation_unchanged() {
    let task = code_task();
    let authored = obligations(&task);
    assert!(
        !obligation_ids(&authored)
            .iter()
            .any(|id| is_hygiene_obligation_id(id))
    );
    assert_authored_only(&task, "code-review:t1");
    assert!(
        crate::lean::turn_result::validate_worker_commit_subject("feat: clean delivery").is_ok()
    );
    assert!(crate::lean::turn_result::validate_worker_commit_subject("not conventional").is_err());
}
