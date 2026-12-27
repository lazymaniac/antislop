//! The slot of a job: what starts while the job gives it up is not lost.

use super::Fixture;
use crate::lean::*;
use std::thread;
use std::time::Duration;

const REVIEW: &str = "review";

#[test]
fn a_start_made_while_a_job_ends_waits_and_then_gets_the_slot() {
    let fixture = Fixture::new();
    let core = &fixture.core;
    let reserve = || core.reserve_code_review(&fixture.conversation, REVIEW);
    let job = reserve().unwrap();
    thread::scope(|scope| {
        let mut next = None;
        let freed = job.free_unless(|| {
            let started = scope.spawn(reserve);
            thread::sleep(Duration::from_millis(200));
            assert!(!started.is_finished(), "it did not wait for the decision");
            next = Some(started);
            Ok(false)
        });
        assert!(freed.unwrap());
        assert!(next.unwrap().join().unwrap().is_ok());
    });
}

#[test]
fn a_job_keeps_its_slot_while_work_waits_or_cannot_be_read() {
    let fixture = Fixture::new();
    let core = &fixture.core;
    let reserve = || core.reserve_code_review(&fixture.conversation, REVIEW);
    let job = reserve().unwrap();

    assert!(!job.free_unless(|| Ok(true)).unwrap());
    let unreadable = job.free_unless(|| Err(Error::Invalid("unreadable".into())));

    assert!(unreadable.is_err());
    assert!(reserve().is_err());
}

/// As when the poll takes the slot just before a review is continued.
#[test]
fn parts_join_a_job_that_runs_none() {
    let fixture = Fixture::new();
    let core = &fixture.core;
    let claim = || core.claim_code_review(&fixture.conversation, REVIEW);
    let job = core.reserve_code_review(&fixture.conversation, REVIEW);
    let job = job.unwrap();

    let parts = claim().unwrap();

    assert!(Arc::ptr_eq(&parts, &job));
    assert!(claim().is_err(), "one thread at a time runs parts");
    drop(parts);
    assert!(claim().is_ok());
}

#[test]
fn parts_do_not_join_a_job_while_a_plan_runs() {
    let fixture = Fixture::new();
    let core = &fixture.core;
    let job = core.reserve_code_review(&fixture.conversation, REVIEW);
    let job = job.unwrap();
    core.activity
        .set_plan_running_for_test(&fixture.conversation, true);

    let refused = core.claim_code_review(&fixture.conversation, REVIEW);

    let reason = refused.err().unwrap().to_string();
    assert_eq!(reason, "a plan is running in this session");
    assert!(!job.runs_parts());
}
