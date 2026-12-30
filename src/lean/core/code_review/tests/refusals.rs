//! When a review is not started, and that a refusal leaves nothing behind.

use super::*;
use crate::lean::code_review::FixCheck;
use crate::lean::tasks::AgentSet;
use std::fs;

pub(super) fn refused(fixture: &Fixture) -> String {
    let (dispatch, _) = recording(None);
    fixture.start(dispatch).unwrap_err().to_string()
}

#[test]
fn a_session_that_is_busy_reviewing_takes_no_second_start_and_keeps_its_rows() {
    let fixture = Fixture::new();
    let (review, _) = held_review(&fixture);
    assert_eq!(refused(&fixture), "a code review is already running");
    let core = &fixture.core;
    let again = core.continue_code_review(&review).unwrap_err().to_string();
    assert_eq!(again, "a code review is already running");
    let deleted = core
        .delete_session(&fixture.conversation, false)
        .unwrap_err();
    assert!(deleted.to_string().contains("stop this session"));

    core.stop_code_review(&review).unwrap();
    fixture.finished();
    let second = refused(&fixture);
    assert_eq!(second, "this session already holds a code review");
    assert!(!core.activity.review_running(&fixture.conversation));
}

#[test]
fn a_start_is_refused_while_a_plan_or_an_agent_review_runs() {
    let fixture = Fixture::new();
    let (core, conversation) = (&fixture.core, &fixture.conversation);
    core.activity.set_plan_running_for_test(conversation, true);
    assert_eq!(refused(&fixture), "a plan is running in this session");
    core.activity.set_plan_running_for_test(conversation, false);
    let mut agents = core.activity.agent_reviews.lock().unwrap();
    agents.insert(conversation.clone(), Arc::new(AtomicBool::new(false)));
    drop(agents);
    assert_eq!(refused(&fixture), "a review is running in this session");
    assert_nothing_stored(&fixture);
}

/// Marks every finding of the held review and previews their fix.
fn previewed_fix(fixture: &Fixture, review: &str) -> String {
    let found = fixture.findings(review).into_iter();
    let ids: Vec<String> = found.map(|finding| finding.id).collect();
    fixture
        .core
        .mark_review_findings(review, &ids, true)
        .unwrap();
    match fixture.core.preview_fix(&fixture.conversation).unwrap() {
        FixCheck::Shown(preview) => preview.token.clone(),
        FixCheck::Blocked(reason) => panic!("{reason}"),
    }
}

#[test]
fn a_fix_starts_beside_its_running_review_and_beside_no_other_work() {
    let fixture = Fixture::new();
    let (review, _) = held_review(&fixture);
    let (core, conversation) = (&fixture.core, &fixture.conversation);
    let token = previewed_fix(&fixture, &review);
    let fix = || core.fix_findings(conversation, &token, AgentSet::default());
    let refused = || fix().unwrap_err().to_string();
    let flag = || Arc::new(AtomicBool::new(false));

    core.activity.set_plan_running_for_test(conversation, true);
    assert_eq!(refused(), "a plan is running in this session");
    core.activity.set_plan_running_for_test(conversation, false);
    let answering = "an agent is still answering in this session; wait for it or cancel it";
    let busy = [
        (
            &core.activity.agent_reviews,
            "a review is running in this session",
        ),
        (&core.activity.running, answering),
        (&core.revisions.jobs, answering),
    ];
    for (work, reason) in busy {
        work.lock().unwrap().insert(conversation.clone(), flag());
        assert_eq!(refused(), reason);
        work.lock().unwrap().remove(conversation);
    }
    assert!(!core.store.has_current_fix(conversation).unwrap());

    assert_eq!(&fix().unwrap(), conversation);

    assert!(core.activity.review_running(conversation));
    assert!(core.store.fix_open(conversation).unwrap());
    core.cancel(conversation);
    fixture.finished();
}

#[test]
fn a_start_is_refused_while_the_runtime_stops_or_without_the_shown_commit() {
    let fixture = Fixture::new();
    let core = &fixture.core;
    fs::write(core.state.join("stopped"), []).unwrap();
    assert!(refused(&fixture).contains("switching or stopping"));
    fs::remove_file(core.state.join("stopped")).unwrap();
    let mut resolved = resolve(&fixture.project, &Scope::Project).unwrap();
    resolved.commit = "0".repeat(40);
    let gone = core.start_code_review(
        &fixture.conversation,
        &Scope::Project,
        &resolved,
        Choices::for_scope(&Scope::Project),
    );
    let gone = gone.unwrap_err().to_string();
    assert!(gone.contains("no longer exists"), "{gone}");
    assert_nothing_stored(&fixture);
}

fn assert_nothing_stored(fixture: &Fixture) {
    let core = &fixture.core;
    assert!(!core.activity.review_running(&fixture.conversation));
    let stored = core.store.code_review(&fixture.conversation).unwrap();
    assert_eq!(stored, None);
    let refs = git::ok(&fixture.project, &["for-each-ref", "refs/antislop"]);
    assert_eq!(refs.unwrap(), "");
}
