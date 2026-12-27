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

#[test]
fn of_drafts_of_one_length_a_document_holds_the_latest() {
    let history = [
        message(1, PLANNER_DRAFT, "Plan."),
        message(2, PLANNER_DRAFT, "Plan."),
    ];
    let documents = [("plan".to_owned(), vec![1], "Plan.".to_owned())];
    let shown = Shown {
        documents: &documents,
        ..Shown::default()
    };
    assert_eq!(told(&history, shown), only(&history, &[1]));
}

/// The scope entry of `message`, spelled out apart from the production rule.
fn entry(message: &Message) -> String {
    let (author, seq, text) = (&message.author, message.seq, &message.text);
    format!("\n{author} message {seq}:\n{text}\n")
}

/// Holds `history` against a search of `scope` for each complete entry.
fn assert_as_searched(history: &[Message], scope: &str, requirements: &str) {
    let searched = |message: &&Message| {
        scope.contains(&entry(message))
            || message.author == ORCHESTRATOR
                && message.text == requirements
                && scope.contains(requirements)
    };
    let kept = history.iter().filter(|message| !searched(message));
    let kept = kept.map(|message| message.seq).collect::<Vec<_>>();
    let shown = Shown {
        scope: Some(scope),
        requirements,
        ..Shown::default()
    };
    let expected = only(history, &kept);
    assert_eq!(told(history, shown), expected, "{requirements:?} {scope:?}");
}

#[test]
fn the_scope_omits_what_a_search_for_each_complete_entry_finds() {
    let history = [
        message(1, "user", "continue"),
        message(2, ORCHESTRATOR, "Ship the parser."),
        message(3, "user", "continue"),
        message(4, "user", ""),
        message(5, PLANNER, "continue"),
        message(6, ORCHESTRATOR, "Two lines\n\nand a blank one.\n"),
        message(7, "user", "As before:\nuser message 1:\ncontinue"),
        message(8, RUNTIME, ""),
        message(9, ORCHESTRATOR, "Zażółć\n🦀"),
    ];
    let entries = history.iter().map(entry).collect::<Vec<_>>();
    let scope = format!("Plan scope:\nShip the parser.\n{}", entries.concat());
    let cuts = scope.char_indices().map(|(cut, _)| cut);
    let parts = cuts.flat_map(|cut| [&scope[..cut], &scope[cut..]]);
    for part in parts.chain(entries.iter().map(String::as_str)) {
        for requirements in ["Ship the parser.", "continue", "", "absent"] {
            assert_as_searched(&history, part, requirements);
        }
    }
}

/// Scope texts that read like an entry of message 7, and the messages each
/// one leaves in the history.
const LOOKALIKES: [(&str, &[u64]); 8] = [
    ("\nuser message 9:\nShip it.\n", &[7, 8]),
    ("\nuser message 07:\nShip it.\n", &[7, 8]),
    ("\nuser message 99999999999999999999:\nShip it.\n", &[7, 8]),
    ("\nuser message 7:\nShip it.", &[7, 8]),
    ("\nuser message 7:\nShip", &[7, 8]),
    ("\nuser message 7:", &[7, 8]),
    (
        "\nuser message 7:\nShip it later.\n\nuser message 7:\nShip it.\n",
        &[8],
    ),
    (
        "\nuser message 99999999999999999999:\n\nuser message 7:\nShip it.\n",
        &[8],
    ),
];

#[test]
fn text_that_only_looks_like_a_scope_entry_omits_nothing() {
    let history = [
        message(7, "user", "Ship it."),
        message(8, "user", "Quoted:\nuser message 7:\nShip it later."),
    ];
    let quoting = entry(&history[1]);
    let quoted: (&str, &[u64]) = (&quoting, &[7]);
    for (scope, kept) in LOOKALIKES.into_iter().chain([quoted]) {
        let shown = Shown {
            scope: Some(scope),
            requirements: "absent",
            ..Shown::default()
        };
        assert_eq!(told(&history, shown), only(&history, kept), "{scope:?}");
    }
}
