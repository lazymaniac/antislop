use super::*;
use crate::config::Config;
use crate::lean::code_review::{
    Choices, FindingState, FixScope, NewFinding, Origin, Scope, Severity,
};
use crate::lean::store::{NewCodeReview, NewFix, NewReviewPart, PartDone, PartKind};
use crate::lean::tasks::{AgentSet, status};
use serde_json::json;
use std::slice;
use std::sync::Arc;
use tempfile::TempDir;

fn new_review() -> NewCodeReview {
    let part = NewReviewPart {
        reviewer: None,
        kind: PartKind::Judged,
        files: Vec::new(),
        checks: Vec::new(),
    };
    NewCodeReview {
        id: crate::id(),
        scope: Scope::Range {
            from: "a".into(),
            to: "b".into(),
        },
        snapshot: "abc123".into(),
        base: None,
        inventory: Vec::new(),
        limits: Default::default(),
        choices: Choices::for_scope(&Scope::Project),
        parts: vec![part],
        skipped: Vec::new(),
    }
}

/// A review of one marked finding in `conversation`; its id and the finding's.
fn marked_review(core: &Core, conversation: &str) -> (String, String) {
    let store = &core.store;
    let review = store.create_code_review(conversation, &new_review());
    let review = review.unwrap();
    let done = PartDone {
        findings: vec![finding()],
        ..PartDone::default()
    };
    store.finish_code_review_part(&review, 0, &done).unwrap();
    let found = store.code_review_findings(&review, (0, 0), 1).unwrap();
    let id = found[0].id.clone();
    let ids = slice::from_ref(&id);
    store.mark_code_review_findings(&review, ids, true).unwrap();
    (review, id)
}

fn finding() -> NewFinding {
    NewFinding {
        check: "R001".into(),
        origin: Origin::Judged,
        severity: Severity::High,
        state: FindingState::Open,
        path: None,
        line: None,
        end_line: None,
        function: None,
        problem: "Leaks a handle".into(),
        evidence: String::new(),
        suggestion: String::new(),
    }
}

fn task(id: &str, criterion: &str) -> TaskContract {
    let task = json!({"id": id, "title": id, "goal": id, "kind": "implementation",
        "change_kind": "code", "acceptance_criteria": [{"id": criterion, "text": "done"}]});
    serde_json::from_value(task).unwrap()
}

/// A session with a review that fixes finding F1 of it.
fn fix_session(core: &Core, project: &str) -> String {
    let session = core.store.create_conversation(project).unwrap().id;
    let (review, finding) = marked_review(core, &session);
    let scope = FixScope {
        request: "Fix F1".into(),
        summary: "Fix F1".into(),
    };
    let fix = NewFix {
        review: &review,
        conversation: &session,
        agents: AgentSet::default(),
        findings: &[&finding],
        scope: &scope,
        base: "main",
    };
    core.store.begin_fix(&fix).unwrap();
    session
}

/// Leaves the database the way it was while a fix had a session of its own.
const ONE_FIX_A_SESSION: &str = "ALTER TABLE code_review_fixes DROP COLUMN started;
    UPDATE code_review_findings SET outcome='left',
      outcome_note='the fix session was cancelled';";

#[test]
fn a_fix_of_an_older_database_keeps_its_rules_and_its_findings() {
    let directory = tempfile::tempdir().unwrap();
    let project = directory.path().to_string_lossy();
    let core = Core::open_example(&directory.path().join("state"));
    let session = fix_session(&core, &project);
    core.store.db().execute_batch(ONE_FIX_A_SESSION).unwrap();
    drop(core);

    let core = Core::open_example(&directory.path().join("state"));

    assert_eq!(core.store.fixed_finding_numbers(&session).unwrap(), [1]);
    let review = core.store.code_review(&session).unwrap().unwrap();
    let found = core.store.code_review_findings(&review.id, (0, 0), 1);
    assert_eq!(found.unwrap()[0].outcome_note, prompts::FIX_CANCELLED);
}

/// Approves a plan of the fix, which completes the session's goal.
fn complete_plan(core: &Core, session: &str) {
    let spec = serde_json::to_value(task("fix", "F1")).unwrap();
    for mut planned in core.store.add_plan(session, &[spec]).unwrap() {
        planned.status = status::APPROVED.into();
        core.store.update_task(&planned).unwrap();
    }
    let sql = "UPDATE session_workflow SET phase='implementation' WHERE conversation_id=?1";
    core.store.db().execute(sql, [session]).unwrap();
}

/// The user asks for more and confirms the scope of the new interview.
fn confirm_new_scope(core: &Core, session: &str) {
    let store = &core.store;
    let asked = store.add_message(session, "user", "Also add a retry flag");
    assert!(store.workflow(session).unwrap().interviewing());
    let upto = asked.unwrap().seq;
    store
        .interview_summary(session, "Add a retry flag", upto)
        .unwrap();
    store.confirm_scope_for_test(session);
}

fn core(directory: &TempDir) -> Arc<Core> {
    let config = Config::from_toml(crate::config::EXAMPLE_TOML);
    Core::open(&directory.path().join("state"), config.unwrap()).unwrap()
}

#[test]
fn a_goal_the_user_sets_after_the_fix_ends_its_rules() {
    let directory = tempfile::tempdir().unwrap();
    let core = core(&directory);
    let session = fix_session(&core, directory.path().to_str().unwrap());
    let plan = [task("fix", "F1"), task("retry", "C1")];
    let refused = core.check_fix_plan(&session, &plan, false);
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("code task `retry`"), "{refused}");

    complete_plan(&core, &session);
    confirm_new_scope(&core, &session);

    let other = [task("retry", "C1")];
    core.check_fix_plan(&session, &other, false).unwrap();
    assert_eq!(core.fix_planner_rules(&session).unwrap(), "");
}
