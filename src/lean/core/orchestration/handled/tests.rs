use super::*;
use serde_json::json;

fn message(seq: u64, author: &str, text: &str) -> Message {
    serde_json::from_value(json!({
        "seq":seq,"conversation_id":"conversation","author":author,"text":text,"created_ms":0
    }))
    .unwrap()
}

fn told(history: &[Message], shown: Shown<'_>) -> String {
    let mut prompt = String::new();
    append_history(history, &shown, &mut prompt, &mut TurnInputs::default());
    prompt
}

/// The history block of the messages numbered `kept` alone.
fn only(history: &[Message], kept: &[u64]) -> String {
    let mut messages = history.to_vec();
    messages.retain(|message| kept.contains(&message.seq));
    told(&messages, Shown::default())
}

#[test]
fn a_scope_section_holds_the_messages_it_lists_by_number_and_the_requirements() {
    let history = [
        message(1, "user", "continue"),
        message(2, ORCHESTRATOR, "Ship the parser."),
        message(3, "user", "continue"),
        message(4, PLANNER, "continue"),
    ];
    let scope = "Plan scope:\nShip the parser.\n\nuser message 3:\ncontinue\n";
    let shown = Shown {
        scope: Some(scope),
        requirements: "Ship the parser.",
        ..Shown::default()
    };
    assert_eq!(told(&history, shown), only(&history, &[1, 4]));
}

#[test]
fn a_plan_document_holds_the_one_draft_it_renders() {
    let history = [
        message(1, PLANNER_DRAFT, "Plan."),
        message(2, PLANNER_DRAFT, "Plan.\n\nThen test."),
        message(3, PLANNER, "Plan.\n\nThen test."),
        message(4, PLANNER_DRAFT, "Another plan."),
    ];
    let document = "# Scope\n\nReq.\n\nPlan.\n\nThen test.\n\n### 1. Inspect [t1]".to_owned();
    let documents = [("plan".to_owned(), vec![1], document)];
    let shown = Shown {
        documents: &documents,
        ..Shown::default()
    };
    assert_eq!(told(&history, shown), only(&history, &[1, 3, 4]));
}

#[test]
fn a_retained_decision_and_recorded_results_hold_their_own_message() {
    let history = [
        message(1, "user", "Interview answer (q1)\nStaged"),
        message(2, RUNTIME, "Task results"),
        message(3, ORCHESTRATOR, "Interview answer (q1)\nStaged"),
        message(4, RUNTIME, "Task results"),
    ];
    let shown = Shown {
        decision: Some("Interview answer (q1)\nStaged"),
        report: Some(4),
        ..Shown::default()
    };
    assert_eq!(told(&history, shown), only(&history, &[2, 3]));
}
