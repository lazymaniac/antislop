//! What those who take part in a code review say.

use super::*;
use crate::lean::code_review::{AgentWork, Step};

fn at_work(role: &str, step: Step) -> View {
    let work = AgentWork {
        step,
        place: "src/a.rs".into(),
        topics: vec!["tests".into(), "code quality".into()],
        list: 2,
        lists: 4,
        findings: 3,
    };
    let mut payload = serde_json::to_value(work).unwrap();
    payload["role"] = role.into();
    let mut view = View::default();
    view.apply(&json!({"seq": 1, "kind": "code_review_work", "payload": payload}));
    for (seq, kind) in [(2, "turn_queued"), (3, "turn_started")] {
        let turn = json!({"role": role, "provider": "codex"});
        view.apply(&json!({"seq": seq, "kind": kind, "turn_id": "t", "payload": turn}));
    }
    view
}

#[test]
fn a_reviewer_says_what_they_look_at_and_a_fact_checker_what_they_test() {
    let reviewer = at_work("code-reviewer:1", Step::Check);
    let said = says(&reviewer, "code-reviewer:1");
    for words in ["list 2 of 4", "tests", "code quality"] {
        assert!(said.contains(words), "{words:?} missing in {said:?}");
    }
    let verifier = at_work("code-verifier:1", Step::Confirm);
    let said = says(&verifier, "code-verifier:1");
    assert!(said.contains("3 problems were found here"), "{said}");
}
