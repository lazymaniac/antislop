//! What a review agent found, in its own details.

use super::*;
use crate::lean::tui::details::AgentFinding;
use crate::lean::tui::{Screen, Update};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

const ROLE: &str = "code-reviewer:1";

fn found(id: &str, line: usize, problem: &str) -> AgentFinding {
    serde_json::from_value(json!({
        "id": id, "number": line, "check": "R053", "origin": "judged", "severity": "high",
        "state": "open", "path": "src/part0/a.rs", "line": line, "marked": false,
        "outcome": null, "revision": 1, "problem": problem
    }))
    .unwrap()
}

/// The details of a reviewer whose findings the daemon answered with.
fn opened(result: std::result::Result<Vec<AgentFinding>, String>) -> App {
    let mut app = App::test_app();
    app.view = reviewing(&[ROLE]);
    app.open_details(ROLE.into());
    app.apply_update(Update::AgentFindings {
        conversation: app.active_conversation_key(),
        role: ROLE.into(),
        result,
    });
    app
}

fn two_findings() -> App {
    opened(Ok(vec![
        found("first", 4, "The last row is lost."),
        found("second", 9, "The file stays open."),
    ]))
}

fn press(app: &mut App, code: KeyCode) {
    app.key(KeyEvent::new(code, KeyModifiers::NONE));
}

#[test]
fn the_summary_says_what_the_agent_does_and_what_it_found() {
    for (width, height) in [(140, 45), (72, 60)] {
        let drawn = screen(&mut two_findings(), width, height);
        for words in [
            "Code reviewer 1",
            "Works on src/part0 (8 files)",
            "Looks at tests, code quality · list 2 of 4.",
            "2 findings",
            "src/part0/a.rs:4",
            "The last row is lost.",
            "The file stays open.",
        ] {
            assert!(drawn.contains(words), "{words:?} missing in\n{drawn}");
        }
    }
}

#[test]
fn enter_opens_the_selected_finding_in_the_code_review() {
    let mut app = two_findings();
    screen(&mut app, 140, 45);
    press(&mut app, KeyCode::Down);
    assert_eq!(
        app.details.as_ref().unwrap().found.selected(),
        Some("second")
    );

    press(&mut app, KeyCode::Enter);

    let review = app.review.as_ref().expect("the review screen is open");
    assert!(review.findings.waits_for("second"));
}

#[test]
fn a_reviewer_without_findings_says_so() {
    let mut app = opened(Ok(Vec::new()));
    let drawn = screen(&mut app, 140, 45);
    assert!(drawn.contains("No confirmed findings so far"), "{drawn}");
    press(&mut app, KeyCode::Enter);
    assert!(app.review.is_none());
    let drawn = screen(&mut opened(Err("the daemon is gone".into())), 140, 45);
    assert!(
        drawn.contains("cannot be read: the daemon is gone"),
        "{drawn}"
    );
}

#[test]
fn an_answer_for_another_agent_leaves_the_open_details_alone() {
    let mut app = two_findings();
    app.apply_update(Update::AgentFindings {
        conversation: app.active_conversation_key(),
        role: "code-reviewer:2".into(),
        result: Ok(Vec::new()),
    });
    assert_eq!(app.details.as_ref().unwrap().found.count(), 2);
    assert_ne!(app.navigation.screen, Screen::Graph);
}
