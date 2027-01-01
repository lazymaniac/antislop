use super::*;
use crate::lean::code_review::Severity;
use crate::lean::code_review::rounds::tests::finding;

const PATH: &str = "a.rs";

fn holding(text: &str) -> Version {
    let file = File {
        blob: text.into(),
        text: Some(text.into()),
    };
    Version {
        files: HashMap::from([(PATH.into(), file)]),
        sizes: Vec::new(),
    }
}

/// Where a finding on `old();` is when the fix starts from a session branch that
/// left `main` at `fork`, while the working tree still has the line.
fn beside_session_work(fork: &str) -> Freshness {
    let versions = Versions {
        reviewed: holding("old();\n"),
        fork: Some(holding(fork)),
        start: holding("new();\n"),
        work: holding("old();\n"),
    };
    versions.freshness(&finding(1, Severity::Low, PATH))
}

#[test]
fn code_that_an_earlier_fix_of_the_session_changed_is_outdated() {
    let changed = Freshness::Outdated { reason: CHANGED };
    assert_eq!(beside_session_work("old();\n"), changed);
}

#[test]
fn code_that_was_never_on_main_stays_out_of_a_fix_from_a_session_branch() {
    assert_eq!(beside_session_work("other();\n"), Freshness::NotOnMain);
}
