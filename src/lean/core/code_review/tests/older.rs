//! A review that an older version started and this one goes on with.

use super::{Fixture, passed, wait_until};
use crate::lean::core::code_review::desks::Desk;
use crate::lean::core::code_review::job::Job;
use crate::lean::core::code_review::size;
use crate::lean::store::{PartKind, ReviewPart};
use crate::lean::*;
use std::sync::mpsc;
use std::time::Duration;

const RULE: &str = "size:trailing_spaces";

#[test]
fn a_size_rule_the_review_does_not_hold_leaves_no_finding() {
    let fixture = Fixture::new();
    let (sender, measured) = mpsc::channel();
    let dispatch = move |job: &Job, part: &ReviewPart, _: &Desk| {
        let mut parts = job.review.parts.iter();
        let mut older = parts
            .find(|part| part.kind == PartKind::Size)
            .unwrap()
            .clone();
        let known = size::run(job, &older)?;
        older.checks.retain(|check| check != RULE);
        // Only the first answer is read.
        let _ = sender.send((known, size::run(job, &older)?));
        Ok(passed(part))
    };
    fixture.start(Arc::new(dispatch)).unwrap();

    let (known, older) = measured.recv_timeout(Duration::from_secs(120)).unwrap();

    assert_eq!(known.findings[0].check, RULE);
    assert_eq!(older.findings, []);
    assert!(older.results.iter().all(|result| result.check != RULE));
    wait_until(|| !fixture.core.activity.review_running(&fixture.conversation));
}
